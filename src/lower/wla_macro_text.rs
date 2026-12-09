//! WLA-DX macro text: how a macro's arguments are written, told apart and put into its body.
//!
//! Pure text, with no state of the lowerer, so it is tested on its own. A macro is expanded where
//! it is called (see `wla_call.rs`); this module is the part that is only about characters.

/// What an argument is, as `\?1` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ArgKind {
    Number,
    String,
    Label,
    /// Something with a name in it that is worked out later (`label + 1`).
    Pending,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Arg {
    /// The text as written, without a leading `#` or `&`.
    pub text: String,
    pub kind: ArgKind,
    /// The value, for a number.
    pub value: Option<i64>,
    /// It was written with a leading `#`.
    pub immediate: bool,
}

/// Marks an immediate argument that has been put into a line, so that a macro called with it
/// again still sees it as immediate. Removed from every line that is not a macro call.
pub(super) const IMMEDIATE: char = '\u{5}';

impl Arg {
    /// The constant `\?n` stands for.
    pub(super) fn type_name(&self) -> &'static str {
        match (self.kind, self.immediate) {
            (ArgKind::Number, true) => "ARG_IMMEDIATE",
            (ArgKind::Number, false) => "ARG_NUMBER",
            (ArgKind::String, _) => "ARG_STRING",
            (ArgKind::Label, _) => "ARG_LABEL",
            (ArgKind::Pending, _) => "ARG_PENDING_CALCULATION",
        }
    }
}

/// `a, b, c` or `a b c`: split at the commas outside quotes and brackets; with no comma, at the
/// spaces. (`marker + 2, "OK"` is two arguments, `HI "YO"` is two.)
pub(super) fn split_call(text: &str) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let pieces = |sep: &dyn Fn(char) -> bool| {
        let (mut out, mut cur) = (Vec::new(), String::new());
        let (mut depth, mut quote) = (0i32, false);
        for c in text.chars() {
            match c {
                '"' => {
                    quote = !quote;
                    cur.push(c);
                }
                '(' | '[' if !quote => {
                    depth += 1;
                    cur.push(c);
                }
                ')' | ']' if !quote => {
                    depth -= 1;
                    cur.push(c);
                }
                c if !quote && depth == 0 && sep(c) => {
                    if !cur.trim().is_empty() {
                        out.push(cur.trim().to_string());
                    }
                    cur.clear();
                }
                c => cur.push(c),
            }
        }
        if !cur.trim().is_empty() {
            out.push(cur.trim().to_string());
        }
        out
    };
    let by_comma = pieces(&|c| c == ',');
    // A comma at the top level means the arguments are separated by commas.
    let has_comma = {
        let (mut depth, mut quote) = (0i32, false);
        text.chars().any(|c| {
            match c {
                '"' => quote = !quote,
                '(' | '[' if !quote => depth += 1,
                ')' | ']' if !quote => depth -= 1,
                _ => {}
            }
            c == ',' && !quote && depth == 0
        })
    };
    if has_comma {
        by_comma
    } else {
        pieces(&|c| c.is_whitespace())
    }
}

/// `name(args)` as the text of a call: the name and what is inside the parentheses, when the
/// arguments are wrapped.
pub(super) fn wrapped_call(text: &str) -> Option<(&str, &str)> {
    let text = text.trim();
    let open = text.find('(')?;
    // (`name (x)` is a call with one argument that is in parentheses, not a wrapped call.)
    let name = &text[..open];
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
        || !text.ends_with(')')
    {
        return None;
    }
    Some((name, &text[open + 1..text.len() - 1]))
}

/// Does the text need parentheses around it when it goes into a calculation?
pub(super) fn is_compound(text: &str) -> bool {
    let t = text.trim();
    !(t.is_empty()
        || t.starts_with('"')
        || t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'%' | b'.' | b'@')))
}

/// The pieces a body line is made of, for [`expand_line`].
pub(super) struct Call<'a> {
    pub name: &'a str,
    /// How many times the macro was called before this call (`\@`).
    pub index: usize,
    pub file: &'a str,
    pub args: &'a [Arg],
    /// The names given with `ARGS` (or in parentheses), in order.
    pub params: &'a [String],
}

/// What a name stands for, for `?n`: the number or text of the definition an argument names.
pub(super) type DefinitionValue<'a> = dyn Fn(&str) -> Option<String> + 'a;

/// A body line with the call's arguments put in: `\1`..`\9`, the `ARGS` names, `\@`, `\.`, `\!`,
/// `\?n`, `?n` and `NARGS`. A number goes in as its value; a calculation with names in it goes in
/// in parentheses (so `:\1` is the bank of the whole thing); a string goes in without its quotes
/// when it is already inside quotes. `{...}` is left for the caller to work out.
pub(super) fn expand_line(line: &str, call: &Call, definition: &DefinitionValue) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut quote = false;
    let mut i = 0;
    let arg_text = |k: usize, quote: bool| -> Option<String> {
        let a = call.args.get(k.checked_sub(1)?)?;
        Some(render(a, quote))
    };
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '\\' {
            match next {
                Some('\\') | Some('"') | Some('n') | Some('r') | Some('t') | Some('0') => {
                    out.push(c);
                    out.push(next.expect("matched"));
                    i += 2;
                    continue;
                }
                Some('@') => {
                    out.push_str(&call.index.to_string());
                    i += 2;
                    continue;
                }
                Some('.') => {
                    out.push_str(call.name);
                    i += 2;
                    continue;
                }
                Some('!') => {
                    out.push_str(call.file);
                    i += 2;
                    continue;
                }
                Some('?') => {
                    let (k, used) = number_at(&chars, i + 2);
                    if used > 0
                        && let Some(a) = call.args.get(k.wrapping_sub(1))
                    {
                        out.push_str(a.type_name());
                        i += 2 + used;
                        continue;
                    }
                }
                Some(d) if d.is_ascii_digit() => {
                    let (k, used) = number_at(&chars, i + 1);
                    // (A string joined to a word, as in `label_\2`, loses its quotes, as in a string.)
                    let glued = out
                        .chars()
                        .last()
                        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
                    if let Some(text) = arg_text(k, quote || glued) {
                        out.push_str(&text);
                        i += 1 + used;
                        continue;
                    }
                }
                _ => {}
            }
        } else if c == '"' && !is_escaped(&chars, i) {
            quote = !quote;
        } else if !quote && c == '?' && next.is_some_and(|d| d.is_ascii_digit()) {
            let (k, used) = number_at(&chars, i + 1);
            if let Some(a) = call.args.get(k.wrapping_sub(1)) {
                out.push_str(&definition(&a.text).unwrap_or_else(|| a.text.clone()));
                i += 1 + used;
                continue;
            }
        } else if !quote && (c.is_ascii_alphabetic() || c == '_') {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let after_dot = start > 0 && chars[start - 1] == '.';
            let before_word = start > 0 && (chars[start - 1] == '\\' || chars[start - 1] == '?');
            if !after_dot && !before_word {
                if word == "NARGS" {
                    out.push_str(&call.args.len().to_string());
                    continue;
                }
                if let Some(k) = call.params.iter().position(|p| *p == word)
                    && let Some(a) = call.args.get(k)
                {
                    // `name.length` of a string argument.
                    if a.kind == ArgKind::String
                        && chars[i..].starts_with(&['.', 'l', 'e', 'n', 'g', 't', 'h'])
                    {
                        out.push_str(&string_body(&a.text).len().to_string());
                        i += 7;
                        continue;
                    }
                    out.push_str(&render_named(a));
                    continue;
                }
            }
            out.push_str(&word);
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn is_escaped(chars: &[char], i: usize) -> bool {
    i > 0 && chars[i - 1] == '\\'
}

/// The number written at `at`, and how many characters it takes.
fn number_at(chars: &[char], at: usize) -> (usize, usize) {
    let mut n = 0usize;
    let mut used = 0;
    while let Some(d) = chars.get(at + used).and_then(|c| c.to_digit(10)) {
        n = n * 10 + d as usize;
        used += 1;
    }
    (n, used)
}

/// A string argument without its quotes.
pub(super) fn string_body(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text)
}

/// An argument as `\n` puts it into a line.
fn render(a: &Arg, in_quote: bool) -> String {
    let text = match (a.kind, a.value) {
        (ArgKind::Number, Some(v)) => v.to_string(),
        (ArgKind::String, _) if in_quote => string_body(&a.text).to_string(),
        (ArgKind::Pending, _) if is_compound(&a.text) => format!("({})", a.text),
        _ => a.text.clone(),
    };
    if a.immediate {
        format!("{IMMEDIATE}{text}")
    } else {
        text
    }
}

/// An argument as its `ARGS` name puts it into a line: a definition, so a calculation is
/// grouped and a string keeps its quotes.
fn render_named(a: &Arg) -> String {
    match (a.kind, a.value) {
        (ArgKind::Number, Some(v)) => v.to_string(),
        (ArgKind::Pending, _) | (ArgKind::Number, None) if is_compound(&a.text) => {
            format!("({})", a.text)
        }
        _ => a.text.clone(),
    }
}

/// How much of its labels a macro keeps to itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Isolation {
    /// `_local` labels.
    pub local: bool,
    /// Unnamed labels (`__`, `-`, `+`).
    pub unnamed: bool,
    /// The child labels (`@child`) and the label they belong to.
    pub children: bool,
}

/// A macro as it was defined.
#[derive(Clone, Debug, Default)]
pub(super) struct Macro {
    pub params: Vec<String>,
    /// The lines of the body, as written (with their indentation), and where they were.
    pub body: Vec<(usize, String)>,
    pub isolation: Isolation,
}

/// The header of `.MACRO`: `name`, `name ARGS a, b`, `name(a, b)`, each with the keywords
/// `ISOLATED`, `ISOLATELOCAL`, `ISOLATEUNNAMED` and `CHILDLABELS` after.
pub(super) fn parse_header(text: &str) -> Result<(String, Macro), String> {
    let text = text.trim();
    let end = text
        .find(|c: char| c.is_whitespace() || c == '(')
        .unwrap_or(text.len());
    let name = text[..end].to_string();
    if name.is_empty() {
        return Err("a macro needs a name".to_string());
    }
    let mut mac = Macro::default();
    let mut rest = text[end..].trim_start();
    if let Some(inner) = rest.strip_prefix('(') {
        let close = inner.find(')').ok_or("the parameter list has no `)`")?;
        mac.params = inner[..close]
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
        rest = inner[close + 1..].trim_start();
    }
    let mut in_args = false;
    for word in rest
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|w| !w.is_empty())
    {
        match word.to_ascii_lowercase().as_str() {
            "args" => in_args = true,
            "isolated" => {
                mac.isolation = Isolation {
                    local: true,
                    unnamed: true,
                    children: true,
                }
            }
            "isolatelocal" => mac.isolation.local = true,
            "isolateunnamed" => mac.isolation.unnamed = true,
            "childlabels" => {}
            _ if in_args => mac.params.push(word.to_string()),
            other => return Err(format!("`{other}` is not part of a macro header")),
        }
    }
    Ok((name, mac))
}

/// `a{1+2}b` with each `{...}` worked out by `value` and written as a number.
pub(super) fn replace_braces(
    text: &str,
    value: &mut dyn FnMut(&str) -> Option<i64>,
) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    let mut quote = false;
    while let Some(at) = rest.find(['{', '"']) {
        out.push_str(&rest[..at]);
        if rest.as_bytes()[at] == b'"' {
            quote = !quote;
            out.push('"');
            rest = &rest[at + 1..];
            continue;
        }
        if quote {
            // (Inside a string a brace is just a character.)
            out.push('{');
            rest = &rest[at + 1..];
            continue;
        }
        let inner = &rest[at + 1..];
        let close = inner
            .find('}')
            .ok_or_else(|| "a `{` has no `}`".to_string())?;
        let expr = &inner[..close];
        match value(expr) {
            Some(v) => out.push_str(&v.to_string()),
            None => return Err(format!("`{{{expr}}}` is not a number known here")),
        }
        rest = &inner[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The text of a statement with the immediate markers taken out.
pub(super) fn strip_immediate(text: &str) -> String {
    text.replace(IMMEDIATE, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arg(text: &str, kind: ArgKind, value: Option<i64>) -> Arg {
        Arg {
            text: text.to_string(),
            kind,
            value,
            immediate: false,
        }
    }

    fn call<'a>(args: &'a [Arg], params: &'a [String]) -> Call<'a> {
        Call {
            name: "m",
            index: 3,
            file: "f.s",
            args,
            params,
        }
    }

    fn none(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn arguments_split_at_commas_or_at_spaces() {
        assert_eq!(split_call("1, 2+3 , \"a b\""), ["1", "2+3", "\"a b\""]);
        assert_eq!(split_call("HI \"YO\""), ["HI", "\"YO\""]);
        assert_eq!(split_call("marker + 2, f(1, 2)"), ["marker + 2", "f(1, 2)"]);
        assert!(split_call("  ").is_empty());
    }

    #[test]
    fn a_wrapped_call_gives_its_name_and_arguments() {
        assert_eq!(wrapped_call("f(1,2)"), Some(("f", "1,2")));
        assert_eq!(wrapped_call("f()"), Some(("f", "")));
        assert_eq!(wrapped_call("f 1"), None);
        assert_eq!(wrapped_call("f (1)"), None);
        assert_eq!(wrapped_call("1+(2)"), None);
    }

    #[test]
    fn numbers_go_in_as_values_and_calculations_in_parentheses() {
        let args = [
            arg("$10", ArgKind::Number, Some(16)),
            arg("L+1", ArgKind::Pending, None),
            arg("L", ArgKind::Label, None),
        ];
        let c = call(&args, &[]);
        assert_eq!(
            expand_line(".db \\1, :\\2, \\3", &c, &none),
            ".db 16, :(L+1), L"
        );
    }

    #[test]
    fn strings_lose_their_quotes_only_inside_quotes() {
        let args = [arg("\"YO\"", ArgKind::String, None)];
        let c = call(&args, &[]);
        assert_eq!(
            expand_line(".db \"\\1\", \\1", &c, &none),
            ".db \"YO\", \"YO\""
        );
    }

    #[test]
    fn the_counter_the_macro_name_the_types_and_nargs_are_filled_in() {
        let mut imm = arg("5", ArgKind::Number, Some(5));
        imm.immediate = true;
        let args = [imm, arg("\"s\"", ArgKind::String, None)];
        let c = call(&args, &[]);
        assert_eq!(
            expand_line("a\\@ \\. \\!  \\?1 \\?2 NARGS \"NARGS\"", &c, &none),
            "a3 m f.s  ARG_IMMEDIATE ARG_STRING 2 \"NARGS\""
        );
        assert_eq!(expand_line("x \\1", &c, &none), format!("x {IMMEDIATE}5"));
        assert_eq!(strip_immediate(&format!("x {IMMEDIATE}5")), "x 5");
    }

    #[test]
    fn named_arguments_are_whole_words_and_a_strings_length_is_known() {
        let args = [
            arg("1+2", ArgKind::Number, None),
            arg("\"OK\"", ArgKind::String, None),
        ];
        let params = ["v".to_string(), "text".to_string()];
        let c = call(&args, &params);
        assert_eq!(
            expand_line(".db v*2, text.length, text, vv, .v", &c, &none),
            ".db (1+2)*2, 2, \"OK\", vv, .v"
        );
    }

    #[test]
    fn headers_give_names_parameters_and_isolation() {
        let (n, m) = parse_header("t ARGS a, b").unwrap();
        assert_eq!(
            (n.as_str(), m.params.as_slice()),
            ("t", ["a".to_string(), "b".to_string()].as_slice())
        );
        let (_, m) = parse_header("f( v1, v2 ) isolatelocal").unwrap();
        assert_eq!(m.params, ["v1", "v2"]);
        assert!(m.isolation.local && !m.isolation.unnamed && !m.isolation.children);
        let (n, m) = parse_header(".dot ISOLATED").unwrap();
        assert_eq!(n, ".dot");
        assert!(m.isolation.local && m.isolation.unnamed && m.isolation.children);
        let (_, m) = parse_header("e()").unwrap();
        assert!(m.params.is_empty());
        assert!(parse_header("").is_err());
        assert!(parse_header("x nonsense").is_err());
        assert!(parse_header("x(").is_err());
    }

    #[test]
    fn braces_are_worked_out_and_quotes_are_left_alone() {
        let mut value = |e: &str| e.parse::<i64>().ok().or_else(|| (e == "1+1").then_some(2));
        assert_eq!(replace_braces("L_{1+1}x{7}", &mut value).unwrap(), "L_2x7");
        assert_eq!(
            replace_braces("\"{no}\" {3}", &mut value).unwrap(),
            "\"{no}\" 3"
        );
        assert!(replace_braces("a{", &mut value).is_err());
        assert!(replace_braces("a{x}", &mut value).is_err());
    }

    #[test]
    fn a_question_mark_gives_the_value_of_the_definition_an_argument_names() {
        let args = [arg("FIVE", ArgKind::Label, None)];
        let c = call(&args, &[]);
        let value = |n: &str| (n == "FIVE").then(|| "5".to_string());
        assert_eq!(expand_line(".db ?1-1, \\1", &c, &value), ".db 5-1, FIVE");
        assert_eq!(expand_line("?1", &call(&[], &[]), &value), "?1");
    }
}
