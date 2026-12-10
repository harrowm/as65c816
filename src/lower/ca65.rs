//! The front end for ca65's text-level language: `.define` (with parameters), the pseudo-functions
//! that work on token lists and strings (`.ident`, `.sprintf`, `.xmatch`, `.blank`, ...), and the
//! keyword operators (`.and`, `.not`, ...). All of it is done on the tokens of one line before the
//! line is parsed: the line becomes ordinary text, which is then parsed and lowered as usual.

use super::*;

/// A token of a line being rewritten.
#[derive(Clone, Debug)]
pub(super) struct Tk {
    kind: SyntaxKind,
    text: String,
}

impl Tk {
    fn new(kind: SyntaxKind, text: impl Into<String>) -> Tk {
        Tk {
            kind,
            text: text.into(),
        }
    }
}

/// A `.define`: a name for some tokens, with parameters if it was written `name(a, b)`.
pub(super) struct Define {
    params: Option<Vec<String>>,
    body: Vec<Tk>,
}

/// The state of ca65's dialect while reading: its `.define`s and unnamed labels.
#[derive(Default)]
pub(super) struct Ca65State {
    /// ca65's `.define`s.
    pub(super) defines: Defines,
    /// ca65's unnamed labels (`:`) defined so far.
    pub(super) anon_count: usize,
}

pub(super) type Defines = Rc<HashMap<String, Rc<Define>>>;

/// What reading a line came to.
pub(super) enum Rewrite {
    /// The line is these tokens instead.
    Text(String),
    /// The line calls a macro.
    Invoke(String, Vec<String>),
    /// A label, then a call of a macro.
    LabelInvoke(String, String, Vec<String>),
    /// The line was wrong (and has been reported), or does nothing.
    Skip,
}

/// Defines and functions nested deeper than this are an error.
const MAX_DEPTH: usize = 64;

/// The pseudo-functions done here.
pub(crate) const FUNCTIONS: &[&str] = &[
    "ident",
    "concat",
    "string",
    "sprintf",
    "left",
    "right",
    "mid",
    "tcount",
    "blank",
    "xmatch",
    "match",
    "defined",
    "def",
    "const",
    "strlen",
    "strat",
    "lobyte",
    "hibyte",
    "bankbyte",
    "loword",
    "hiword",
    "max",
    "min",
    "sizeof",
    "bank",
    "addrsize",
    "ismnemonic",
    "ismnem",
    "definedmacro",
    "ref",
    "referenced",
];

/// The pseudo-variables: a dot word that stands for a number and takes no arguments.
const VARIABLES: &[&str] = &["version", "time", "cpu", "asize", "isize"];

/// A keyword operator, as the symbols the expression parser knows.
pub(crate) fn operator(name: &str) -> Option<&'static str> {
    Some(match name {
        "and" => " && ",
        "or" => " || ",
        // (`.not` binds loosest in ca65; this binds tighter than `&&`, which is what is meant in
        // every use that matters.)
        "not" => " 0 == ",
        "bitand" => " & ",
        "bitor" => " | ",
        "bitxor" => " ^ ",
        "bitnot" => " ~",
        "mod" => " % ",
        "shl" => " << ",
        "shr" => " >> ",
        _ => return None,
    })
}

/// Does this line use something that only the text-level language reads (so that the parser
/// cannot be expected to make sense of it as written)?
pub(super) fn is_text_level(text: &str) -> bool {
    let toks = tokens(text);
    let words: Vec<&Tk> = toks.iter().filter(|t| !is_space(t)).collect();
    // `::name`; or a word that is not an instruction, first on the line: a call of a macro (which
    // may be defined later, and may take arguments no instruction would).
    if toks
        .windows(2)
        .any(|w| w[0].kind == SyntaxKind::Colon && w[1].kind == SyntaxKind::Colon)
        || has_anonymous(&toks)
        || words.first().is_some_and(|t| {
            t.kind == SyntaxKind::Ident
                && words.get(1).is_none_or(|n| n.kind != SyntaxKind::Colon)
                && m65c816_isa::names::lookup(&t.text).is_none()
        })
    {
        return true;
    }
    toks.iter().any(|t| match t.kind {
        SyntaxKind::DotIdent => {
            let n = t.text[1..].to_ascii_lowercase();
            FUNCTIONS.contains(&n.as_str())
                || VARIABLES.contains(&n.as_str())
                || operator(&n).is_some()
        }
        SyntaxKind::Error => t.text == "{",
        _ => false,
    })
}

/// Remove `/* ... */` comments (ca65's `c_comments` feature), keeping the line breaks in them so
/// that lines still count the same. Text in strings and in `;` comments is left alone.
pub(super) fn strip_c_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let (mut in_string, mut in_line) = (false, false);
    while let Some(c) = chars.next() {
        if in_line {
            in_line = c != '\n';
        } else if in_string {
            in_string = c != '"' && c != '\n';
        } else if c == ';' {
            in_line = true;
        } else if c == '"' {
            in_string = true;
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            let mut previous = ' ';
            for d in chars.by_ref() {
                if d == '\n' {
                    out.push('\n');
                }
                if previous == '*' && d == '/' {
                    break;
                }
                previous = d;
            }
            out.push(' ');
            continue;
        }
        out.push(c);
    }
    out
}

/// Does this line have a `:` that stands alone, or `:+` and the like?
fn has_anonymous(toks: &[Tk]) -> bool {
    toks.windows(3).any(|w| {
        w[0].kind != SyntaxKind::Ident
            && w[1].kind == SyntaxKind::Colon
            && matches!(w[2].kind, SyntaxKind::Plus | SyntaxKind::Minus)
    }) || toks.windows(2).take(1).any(|w| {
        w[0].kind == SyntaxKind::Colon && matches!(w[1].kind, SyntaxKind::Plus | SyntaxKind::Minus)
    }) || toks
        .iter()
        .find(|t| !is_space(t))
        .is_some_and(|t| t.kind == SyntaxKind::Colon)
}

fn tokens(text: &str) -> Vec<Tk> {
    lex(text)
        .into_iter()
        .filter(|t| !matches!(t.kind, SyntaxKind::Comment | SyntaxKind::Newline))
        .map(|t| Tk::new(t.kind, t.text))
        .collect()
}

fn render(tokens: &[Tk]) -> String {
    tokens.iter().map(|t| t.text.as_str()).collect()
}

fn is_space(t: &Tk) -> bool {
    t.kind == SyntaxKind::Whitespace
}

fn trimmed(tokens: &[Tk]) -> &[Tk] {
    let start = tokens
        .iter()
        .position(|t| !is_space(t))
        .unwrap_or(tokens.len());
    let end = tokens
        .iter()
        .rposition(|t| !is_space(t))
        .map_or(start, |i| i + 1);
    &tokens[start..end]
}

fn words(tokens: &[Tk]) -> Vec<&Tk> {
    tokens.iter().filter(|t| !is_space(t)).collect()
}

fn is_text(t: &Tk, text: &str) -> bool {
    t.text == text
}

/// Split at the commas that are not inside brackets or braces. Braces around a whole part are
/// removed.
fn split_commas(tokens: &[Tk]) -> Vec<Vec<Tk>> {
    let mut parts: Vec<Vec<Tk>> = vec![Vec::new()];
    let mut depth = 0i32;
    for t in tokens {
        match t.kind {
            SyntaxKind::LParen | SyntaxKind::LBracket => depth += 1,
            SyntaxKind::RParen | SyntaxKind::RBracket => depth -= 1,
            SyntaxKind::Error if t.text == "{" => depth += 1,
            SyntaxKind::Error if t.text == "}" => depth -= 1,
            SyntaxKind::Comma if depth == 0 => {
                parts.push(Vec::new());
                continue;
            }
            _ => {}
        }
        parts.last_mut().expect("one part").push(t.clone());
    }
    parts.into_iter().map(|p| unbrace(&p)).collect()
}

/// `{a, b}` is `a, b`: the braces only keep it together.
fn unbrace(part: &[Tk]) -> Vec<Tk> {
    let part = trimmed(part);
    let (Some(first), Some(last)) = (part.first(), part.last()) else {
        return Vec::new();
    };
    if is_text(first, "{") && is_text(last, "}") && part.len() >= 2 {
        // Do the first brace and the last belong together?
        let mut depth = 0;
        for (i, t) in part.iter().enumerate() {
            if is_text(t, "{") {
                depth += 1;
            } else if is_text(t, "}") {
                depth -= 1;
                if depth == 0 && i + 1 != part.len() {
                    return part.to_vec();
                }
            }
        }
        return trimmed(&part[1..part.len() - 1]).to_vec();
    }
    part.to_vec()
}

/// The arguments of `name(...)`, if the tokens from `start` are an opening parenthesis; and where
/// the call ends.
fn call_args(input: &[Tk], start: usize) -> Option<(Vec<Vec<Tk>>, usize)> {
    let mut i = start;
    while input.get(i).is_some_and(is_space) {
        i += 1;
    }
    if input.get(i)?.kind != SyntaxKind::LParen {
        return None;
    }
    let open = i + 1;
    let mut depth = 1;
    let mut j = open;
    while j < input.len() {
        match input[j].kind {
            SyntaxKind::LParen => depth += 1,
            SyntaxKind::RParen => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        j += 1;
    }
    if depth != 0 {
        return None;
    }
    let inner = &input[open..j];
    let args = if trimmed(inner).is_empty() {
        vec![Vec::new()]
    } else {
        split_commas(inner)
    };
    Some((args, j + 1))
}

/// The tokens of a string's text.
fn unquote(arg: &[Tk]) -> Option<String> {
    let w = words(arg);
    match w.as_slice() {
        [t] if t.kind == SyntaxKind::Str => {
            let inner = t.text.get(1..t.text.len() - 1)?;
            Some(unescape_simple(inner))
        }
        _ => None,
    }
}

fn unescape_simple(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn string_token(text: &str) -> Tk {
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
    Tk::new(SyntaxKind::Str, format!("\"{escaped}\""))
}

fn number_tokens(value: i64) -> Vec<Tk> {
    if value < 0 {
        vec![
            Tk::new(SyntaxKind::LParen, "("),
            Tk::new(SyntaxKind::Minus, "-"),
            Tk::new(SyntaxKind::Number, value.unsigned_abs().to_string()),
            Tk::new(SyntaxKind::RParen, ")"),
        ]
    } else {
        vec![Tk::new(SyntaxKind::Number, value.to_string())]
    }
}

fn truth(value: bool) -> Vec<Tk> {
    number_tokens(i64::from(value))
}

/// Do these two tokens match for `.xmatch`?
fn same_token(a: &Tk, b: &Tk) -> bool {
    a.kind == b.kind
        && (a.text == b.text
            || (a.kind == SyntaxKind::Ident
                && a.text.len() == 1
                && a.text.eq_ignore_ascii_case(&b.text)))
}

/// One argument of `.sprintf`.
enum Printf {
    Text(String),
    Number(i64),
}

fn format_printf(format: &str, args: &[Printf]) -> Result<String, String> {
    let mut out = String::new();
    let mut chars = format.chars().peekable();
    let mut next = args.iter();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut zero = false;
        let mut left = false;
        let mut width = 0usize;
        loop {
            match chars.peek() {
                Some('0') if width == 0 => {
                    zero = true;
                    chars.next();
                }
                Some('-') => {
                    left = true;
                    chars.next();
                }
                Some(d) if d.is_ascii_digit() => {
                    width = width * 10 + d.to_digit(10).unwrap_or(0) as usize;
                    chars.next();
                }
                _ => break,
            }
        }
        let Some(conv) = chars.next() else {
            return Err("`.sprintf`: the format ends after `%`".into());
        };
        let body = match conv {
            '%' => {
                out.push('%');
                continue;
            }
            's' => match next.next() {
                Some(Printf::Text(s)) => s.clone(),
                _ => return Err("`.sprintf`: `%s` needs a string".into()),
            },
            'd' | 'i' | 'u' | 'x' | 'X' | 'c' => match next.next() {
                Some(Printf::Number(n)) => match conv {
                    'x' => format!("{n:x}"),
                    'X' => format!("{n:X}"),
                    'c' => u32::try_from(*n)
                        .ok()
                        .and_then(char::from_u32)
                        .map(String::from)
                        .unwrap_or_default(),
                    _ => n.to_string(),
                },
                _ => return Err(format!("`.sprintf`: `%{conv}` needs a number")),
            },
            other => return Err(format!("`.sprintf`: `%{other}` is not supported")),
        };
        let pad = width.saturating_sub(body.chars().count());
        if left {
            out.push_str(&body);
            out.push_str(&" ".repeat(pad));
        } else {
            out.push_str(&(if zero { "0" } else { " " }).repeat(pad));
            out.push_str(&body);
        }
    }
    if next.next().is_some() {
        return Err("`.sprintf` has more arguments than its format uses".into());
    }
    Ok(out)
}

impl Lowerer<'_> {
    /// The value of an expression written as text, if it is known now. Says nothing if not.
    pub(super) fn ca_value(&mut self, text: &str) -> Option<i64> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        self.mute += 1;
        let saved = std::mem::replace(&mut self.cache.raw, false);
        let parsed = self.cache.parse(&format!(".db {text}\n"));
        self.cache.raw = saved;
        let found = if parsed.errors.is_empty() {
            let syntax = parsed.syntax();
            syntax
                .descendants()
                .find(|n| n.kind() == SyntaxKind::Directive)
                .and_then(|d| d.children().next())
        } else {
            None
        };
        let loc = Loc {
            file: FileId(0),
            range: TextRange::default(),
        };
        let value = found.and_then(|node| {
            let expr = self.expr(&node, loc)?;
            let env = Env {
                symbols: &self.names.consts,
                pc: 0,
                lenient: false,
                funcs: None,
            };
            expr.eval(&env, &mut false).ok()
        });
        self.mute -= 1;
        value
    }

    fn ca_number(&mut self, arg: &[Tk], what: &str) -> Result<i64, String> {
        self.ca_value(&render(arg))
            .ok_or_else(|| format!("`{what}` needs a number known at this point"))
    }

    /// Replace the defines, pseudo-functions and keyword operators in `input`.
    pub(super) fn ca_expand(
        &mut self,
        input: &[Tk],
        defs: &Defines,
        depth: usize,
    ) -> Result<Vec<Tk>, String> {
        if depth > MAX_DEPTH {
            return Err(
                "defines or functions nest too deeply (does a `.define` use itself?)".into(),
            );
        }
        let mut out: Vec<Tk> = Vec::new();
        let mut i = 0;
        while i < input.len() {
            let t = &input[i];
            match t.kind {
                SyntaxKind::Ident if defs.contains_key(&t.text) => {
                    let def = Rc::clone(&defs[&t.text]);
                    match &def.params {
                        None => {
                            out.extend(self.ca_expand(&def.body, defs, depth + 1)?);
                            i += 1;
                        }
                        Some(params) => {
                            let (args, next) = define_args(input, i + 1, params.len(), &t.text)?;
                            let mut body: Vec<Tk> = Vec::new();
                            for b in &def.body {
                                match params.iter().position(|p| *p == b.text) {
                                    Some(k) if b.kind == SyntaxKind::Ident => {
                                        body.extend(args[k].iter().cloned());
                                    }
                                    _ => body.push(b.clone()),
                                }
                            }
                            out.extend(self.ca_expand(&body, defs, depth + 1)?);
                            i = next;
                        }
                    }
                }
                SyntaxKind::DotIdent => {
                    let name = t.text[1..].to_ascii_lowercase();
                    if FUNCTIONS.contains(&name.as_str())
                        && let Some((args, next)) = call_args(input, i + 1)
                    {
                        let mut done = Vec::new();
                        for a in &args {
                            done.push(self.ca_expand(a, defs, depth + 1)?);
                        }
                        out.extend(self.ca_function(&name, done)?);
                        i = next;
                    } else if let Some(op) = operator(&name) {
                        out.extend(tokens(op));
                        i += 1;
                    } else if VARIABLES.contains(&name.as_str()) {
                        out.extend(number_tokens(self.ca_variable(&name)));
                        i += 1;
                    } else {
                        out.push(t.clone());
                        i += 1;
                    }
                }
                _ => {
                    out.push(t.clone());
                    i += 1;
                }
            }
        }
        if depth == 0 {
            // `::name` is the name in the global scope: here, just the name.
            let mut k = 0;
            while k + 1 < out.len() {
                if out[k].kind == SyntaxKind::Colon
                    && out[k + 1].kind == SyntaxKind::Colon
                    && (k == 0 || !matches!(out[k - 1].kind, SyntaxKind::Ident))
                {
                    out.drain(k..k + 2);
                } else {
                    k += 1;
                }
            }
        }
        if depth == 0 {
            self.ca_anonymous(&mut out);
        }
        Ok(out)
    }

    /// ca65's unnamed labels: a `:` that stands alone is a label; `:+`, `:++`, `:-`... name the
    /// next, the one after, the last, ... of them.
    fn ca_anonymous(&mut self, out: &mut Vec<Tk>) {
        let mut k = 0;
        let mut at_start = true;
        while k < out.len() {
            if out[k].kind == SyntaxKind::Colon {
                let sign = out.get(k + 1).map(|t| t.kind);
                let glued = k > 0 && out[k - 1].kind == SyntaxKind::Ident;
                if matches!(sign, Some(SyntaxKind::Plus | SyntaxKind::Minus)) && !glued {
                    let sign = sign.unwrap_or(SyntaxKind::Plus);
                    let mut run = 0;
                    while out.get(k + 1 + run).is_some_and(|t| t.kind == sign) {
                        run += 1;
                    }
                    let target = if sign == SyntaxKind::Plus {
                        self.ca65.anon_count + run
                    } else {
                        (self.ca65.anon_count + 1).saturating_sub(run)
                    };
                    out.splice(
                        k..k + 1 + run,
                        [Tk::new(SyntaxKind::Ident, format!("__anon{target}"))],
                    );
                } else if at_start && !matches!(sign, Some(SyntaxKind::Eq)) {
                    self.ca65.anon_count += 1;
                    let name = format!("__anon{}", self.ca65.anon_count);
                    out.splice(
                        k..=k,
                        [
                            Tk::new(SyntaxKind::Ident, name),
                            Tk::new(SyntaxKind::Colon, ":"),
                        ],
                    );
                    k += 1;
                }
            }
            at_start = at_start && is_space(&out[k]);
            k += 1;
        }
    }

    fn ca_function(&mut self, name: &str, args: Vec<Vec<Tk>>) -> Result<Vec<Tk>, String> {
        let need = |n: usize| -> Result<(), String> {
            if args.len() == n {
                Ok(())
            } else {
                Err(format!(
                    "`.{name}` takes {n} argument(s), not {}",
                    args.len()
                ))
            }
        };
        match name {
            "ident" => {
                need(1)?;
                let text = unquote(&args[0]).unwrap_or_else(|| render(trimmed(&args[0])));
                if text.is_empty() {
                    return Err("`.ident` needs a name".into());
                }
                Ok(vec![Tk::new(SyntaxKind::Ident, text)])
            }
            "string" => {
                need(1)?;
                if let Some(s) = unquote(&args[0]) {
                    return Ok(vec![string_token(&s)]);
                }
                let text: String = words(&args[0]).iter().map(|t| t.text.as_str()).collect();
                Ok(vec![string_token(&text)])
            }
            "concat" => {
                let mut text = String::new();
                for a in &args {
                    text.push_str(
                        &unquote(a).ok_or_else(|| "`.concat` needs strings".to_string())?,
                    );
                }
                Ok(vec![string_token(&text)])
            }
            "sprintf" => {
                let format = args
                    .first()
                    .and_then(|a| unquote(a))
                    .ok_or_else(|| "`.sprintf` needs a format string first".to_string())?;
                let mut values = Vec::new();
                for a in &args[1..] {
                    values.push(match unquote(a) {
                        Some(s) => Printf::Text(s),
                        None => Printf::Number(self.ca_number(a, ".sprintf")?),
                    });
                }
                Ok(vec![string_token(&format_printf(&format, &values)?)])
            }
            "strlen" => {
                need(1)?;
                let s = unquote(&args[0]).ok_or_else(|| "`.strlen` needs a string".to_string())?;
                Ok(number_tokens(s.chars().count() as i64))
            }
            "strat" => {
                need(2)?;
                let s = unquote(&args[0]).ok_or_else(|| "`.strat` needs a string".to_string())?;
                let at = usize::try_from(self.ca_number(&args[1], ".strat")?)
                    .map_err(|_| "`.strat` needs an index of 0 or more".to_string())?;
                let c = s
                    .chars()
                    .nth(at)
                    .ok_or_else(|| format!("`.strat`: the string has no character {at}"))?;
                Ok(number_tokens(i64::from(u32::from(c))))
            }
            "tcount" => {
                need(1)?;
                Ok(number_tokens(words(&args[0]).len() as i64))
            }
            "blank" => {
                need(1)?;
                Ok(truth(words(&args[0]).is_empty()))
            }
            "xmatch" | "match" => {
                need(2)?;
                let (a, b) = (words(&args[0]), words(&args[1]));
                let same = a.len() == b.len()
                    && a.iter().zip(&b).all(|(x, y)| {
                        if name == "xmatch" {
                            same_token(x, y)
                        } else {
                            x.kind == y.kind
                        }
                    });
                Ok(truth(same))
            }
            "defined" | "def" => {
                need(1)?;
                let text: String = words(&args[0])
                    .iter()
                    .map(|t| t.text.as_str())
                    .collect::<String>()
                    .trim_start_matches(':')
                    .to_string();
                Ok(truth(self.names.known.contains(&self.scoped(&text))))
            }
            "const" => {
                need(1)?;
                Ok(truth(self.ca_value(&render(&args[0])).is_some()))
            }
            "left" | "right" => {
                need(2)?;
                let n = usize::try_from(self.ca_number(&args[0], &format!(".{name}"))?)
                    .map_err(|_| format!("`.{name}` needs a count of 0 or more"))?;
                let count = words(&args[1]).len();
                let (from, len) = if name == "left" {
                    (0, n)
                } else {
                    (count.saturating_sub(n), n)
                };
                Ok(pick(&args[1], from, len))
            }
            "mid" => {
                need(3)?;
                let from = usize::try_from(self.ca_number(&args[0], ".mid")?)
                    .map_err(|_| "`.mid` needs a start of 0 or more".to_string())?;
                let len = usize::try_from(self.ca_number(&args[1], ".mid")?)
                    .map_err(|_| "`.mid` needs a count of 0 or more".to_string())?;
                Ok(pick(&args[2], from, len))
            }
            "lobyte" | "hibyte" | "bankbyte" => {
                need(1)?;
                let op = match name {
                    "lobyte" => "<",
                    "hibyte" => ">",
                    _ => "^",
                };
                let mut out = tokens(&format!("{op}("));
                out.extend(args[0].iter().cloned());
                out.push(Tk::new(SyntaxKind::RParen, ")"));
                Ok(out)
            }
            "loword" | "hiword" => {
                need(1)?;
                let mut out = tokens(if name == "loword" { "((" } else { "(((" });
                out.extend(args[0].iter().cloned());
                out.extend(tokens(if name == "loword" {
                    ") & $ffff)"
                } else {
                    ") >> 16) & $ffff)"
                }));
                Ok(out)
            }
            "max" | "min" => {
                need(2)?;
                // Whichever is larger (or smaller): a + (b - a) * (b > a), with each written out.
                let (a, b) = (render(&args[0]), render(&args[1]));
                let cmp = if name == "max" { ">" } else { "<" };
                Ok(tokens(&format!(
                    "(({a}) + ((({b}) - ({a})) * (({b}) {cmp} ({a}))))"
                )))
            }
            "sizeof" => {
                need(1)?;
                let text: String = words(&args[0]).iter().map(|t| t.text.as_str()).collect();
                let size = format!("{text}::size");
                if self.names.known.contains(&self.scoped(&size)) {
                    Ok(tokens(&size))
                } else {
                    Err(format!(
                        "`.sizeof`: `{text}` is not a struct (only structs have a size here)"
                    ))
                }
            }
            "bank" => {
                need(1)?;
                let mut out = tokens("^(");
                out.extend(args[0].iter().cloned());
                out.push(Tk::new(SyntaxKind::RParen, ")"));
                Ok(out)
            }
            // How many bytes an address takes: one for a value below $100, three above $FFFF, and
            // two otherwise (and for anything not known yet).
            "addrsize" => {
                need(1)?;
                let size = match self.ca_value(&render(&args[0])) {
                    Some(v) if (0..0x100).contains(&v) => 1,
                    Some(v) if v > 0xFFFF => 3,
                    _ => 2,
                };
                Ok(number_tokens(size))
            }
            "ismnemonic" | "ismnem" => {
                need(1)?;
                let text: String = words(&args[0]).iter().map(|t| t.text.as_str()).collect();
                Ok(truth(self.machine.arch.has_mnemonic(&text)))
            }
            "ref" | "referenced" => {
                need(1)?;
                let text: String = words(&args[0]).iter().map(|t| t.text.as_str()).collect();
                Ok(truth(self.was_referenced(&text)))
            }
            "definedmacro" => {
                need(1)?;
                let text: String = words(&args[0]).iter().map(|t| t.text.as_str()).collect();
                Ok(truth(self.macros.contains_key(&text.to_ascii_lowercase())))
            }
            _ => Err(format!("`.{name}` is not supported")),
        }
    }

    /// Has an expression before this point used the name? (ca65 answers `.referenced` the same
    /// way: only for what has been seen so far.)
    pub(super) fn was_referenced(&mut self, name: &str) -> bool {
        let scoped = self.scoped(name);
        let resolved = self.in_scope_ref(&scoped);
        resolved
            .split('\u{2}')
            .any(|part| self.names.used.contains(part))
    }

    /// The value of a pseudo-variable.
    fn ca_variable(&self, name: &str) -> i64 {
        match name {
            // What ca65 2.18 gives for these.
            "version" => 0x0320,
            "time" => std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0)),
            "asize" => self.machine.asize,
            "isize" => self.machine.isize,
            _ => match self.machine.cpu {
                CpuLevel::Nmos6502 => 0x02,
                CpuLevel::Cmos65C02 => 0x1a,
                _ => 0x3a,
            },
        }
    }

    /// Define or remove a name made with `.define`/`.undef`. Returns whether the line was one.
    pub(super) fn ca_define_line(&mut self, text: &str, directive: &str, loc: Loc) {
        let toks = tokens(text);
        let Some(first) = toks.iter().position(|t| !is_space(t)) else {
            return;
        };
        let rest = &toks[first + 1..];
        let result = (|| -> Result<(), String> {
            let start = rest.iter().position(|t| !is_space(t));
            let Some(start) = start else {
                return Err(format!("`{directive}` needs a name"));
            };
            let empty: Defines = Rc::new(HashMap::new());
            // The name: a word, or `.ident(...)`.
            let (name, after) = if rest[start].kind == SyntaxKind::DotIdent {
                let (args, next) = call_args(rest, start + 1)
                    .ok_or_else(|| format!("`{directive}` needs a name"))?;
                let mut done = Vec::new();
                for a in &args {
                    done.push(self.ca_expand(a, &empty, 1)?);
                }
                let made = self.ca_function(&rest[start].text[1..].to_ascii_lowercase(), done)?;
                (made[0].text.clone(), next)
            } else if rest[start].kind == SyntaxKind::Ident {
                (rest[start].text.clone(), start + 1)
            } else {
                return Err(format!("`{directive}` needs a name"));
            };
            if directive != ".define" {
                Rc::make_mut(&mut self.ca65.defines).remove(&name);
                return Ok(());
            }
            let mut params = None;
            let mut body_from = after;
            if rest
                .get(after)
                .is_some_and(|t| t.kind == SyntaxKind::LParen)
            {
                let close = rest[after..]
                    .iter()
                    .position(|t| t.kind == SyntaxKind::RParen)
                    .ok_or_else(|| "`.define` has no `)` after its parameters".to_string())?
                    + after;
                params = Some(
                    rest[after + 1..close]
                        .iter()
                        .filter(|t| t.kind == SyntaxKind::Ident)
                        .map(|t| t.text.clone())
                        .collect::<Vec<_>>(),
                );
                body_from = close + 1;
            }
            let body = trimmed(&rest[body_from..]).to_vec();
            if params.is_none() && body.len() == 1 && body[0].kind == SyntaxKind::Eq {
                self.names.eq_aliases.insert(name.to_ascii_lowercase());
                return Ok(());
            }
            Rc::make_mut(&mut self.ca65.defines).insert(name, Rc::new(Define { params, body }));
            Ok(())
        })();
        if let Err(message) = result {
            self.error("E0003", message, Some(loc));
        }
    }

    /// Does this line use a name made with `.define`?
    pub(super) fn ca_uses_define(&self, text: &str) -> bool {
        !self.ca65.defines.is_empty()
            && tokens(text)
                .iter()
                .any(|t| t.kind == SyntaxKind::Ident && self.ca65.defines.contains_key(&t.text))
    }

    /// Read a line the ca65 way: substitute the defines, do the functions and operators.
    pub(super) fn ca_rewrite(&mut self, text: &str, directive: Option<&str>, loc: Loc) -> Rewrite {
        let toks = tokens(text);
        // `.segment "NAME": zeropage`: the name is what matters here.
        if directive == Some(".segment")
            && let Some(colon) = toks.iter().position(|t| t.kind == SyntaxKind::Colon)
        {
            return Rewrite::Text(render(&toks[..colon]));
        }
        let defs: Defines = if matches!(directive, Some(".ifdef" | ".ifndef")) {
            Rc::new(HashMap::new())
        } else {
            Rc::clone(&self.ca65.defines)
        };
        let special = |t: &Tk| match t.kind {
            SyntaxKind::Ident => defs.contains_key(&t.text),
            SyntaxKind::DotIdent => {
                let n = t.text[1..].to_ascii_lowercase();
                FUNCTIONS.contains(&n.as_str())
                    || VARIABLES.contains(&n.as_str())
                    || operator(&n).is_some()
                    || matches!(
                        n.as_str(),
                        "ifblank" | "ifnblank" | "ifconst" | "ifref" | "ifnref"
                    )
            }
            SyntaxKind::Error => t.text == "{",
            _ => false,
        };
        let first_words: Vec<&Tk> = toks.iter().filter(|t| !is_space(t)).take(3).collect();
        let named = |t: &Tk| {
            t.kind == SyntaxKind::Ident && self.macros.contains_key(&t.text.to_ascii_lowercase())
        };
        let calls_macro = first_words.first().is_some_and(|t| named(t))
            || matches!(first_words.as_slice(),
                [_, colon, m] if colon.kind == SyntaxKind::Colon && named(m));
        let colons = toks
            .windows(2)
            .any(|w| w[0].kind == SyntaxKind::Colon && w[1].kind == SyntaxKind::Colon)
            || has_anonymous(&toks);
        if !colons && !calls_macro && !toks.iter().any(special) {
            return Rewrite::Skip;
        }
        let run = |this: &mut Self| -> Result<Rewrite, String> {
            // `.ifblank`, `.ifnblank` and `.ifconst` are `.if` of what they find.
            let first = toks.iter().position(|t| !is_space(t));
            if let Some(f) = first
                && toks[f].kind == SyntaxKind::DotIdent
            {
                let n = toks[f].text[1..].to_ascii_lowercase();
                if matches!(
                    n.as_str(),
                    "ifblank" | "ifnblank" | "ifconst" | "ifref" | "ifnref"
                ) {
                    let rest = this.ca_expand(&toks[f + 1..], &defs, 0)?;
                    let value = match n.as_str() {
                        "ifblank" => words(&rest).is_empty(),
                        "ifnblank" => !words(&rest).is_empty(),
                        "ifref" | "ifnref" => {
                            let name: String =
                                words(&rest).iter().map(|t| t.text.as_str()).collect();
                            this.was_referenced(&name) == (n == "ifref")
                        }
                        _ => this.ca_value(&render(&rest)).is_some(),
                    };
                    return Ok(Rewrite::Text(format!(".if {}", i32::from(value))));
                }
            }
            let out = this.ca_expand(&toks, &defs, 0)?;
            let w: Vec<usize> = out
                .iter()
                .enumerate()
                .filter(|(_, t)| !is_space(t))
                .map(|(i, _)| i)
                .take(3)
                .collect();
            let is_macro = |this: &Self, i: usize| {
                out[i].kind == SyntaxKind::Ident
                    && this.macros.contains_key(&out[i].text.to_ascii_lowercase())
            };
            if let Some(&k) = w.first()
                && is_macro(this, k)
                && w.get(1).is_none_or(|&n| out[n].kind != SyntaxKind::Colon)
            {
                let args = Lowerer::split_args(&render(&out[k + 1..]));
                return Ok(Rewrite::Invoke(out[k].text.clone(), args));
            }
            if let [a, b, c] = w.as_slice()
                && out[*a].kind == SyntaxKind::Ident
                && out[*b].kind == SyntaxKind::Colon
                && is_macro(this, *c)
            {
                let args = Lowerer::split_args(&render(&out[*c + 1..]));
                return Ok(Rewrite::LabelInvoke(
                    format!("{}:", out[*a].text),
                    out[*c].text.clone(),
                    args,
                ));
            }
            // `name .set 1` (and `=`) need the name at the start of the line.
            let second = out.iter().filter(|t| !is_space(t)).nth(1);
            let assigns = second.is_some_and(|t| {
                matches!(t.kind, SyntaxKind::Eq | SyntaxKind::ColonEq)
                    || t.text.eq_ignore_ascii_case(".set")
            });
            let text = render(&out);
            Ok(Rewrite::Text(if assigns {
                text.trim_start().to_string()
            } else {
                text
            }))
        };
        match run(self) {
            Ok(rewrite) => rewrite,
            Err(message) => {
                self.error("E0003", message, Some(loc));
                Rewrite::Skip
            }
        }
    }
}

/// `count` of the tokens (not counting spaces) from the `from`th.
fn pick(list: &[Tk], from: usize, count: usize) -> Vec<Tk> {
    let mut seen = 0;
    let mut out = Vec::new();
    for t in trimmed(list) {
        if is_space(t) {
            if !out.is_empty() && seen < from + count {
                out.push(t.clone());
            }
            continue;
        }
        if seen >= from && seen < from + count {
            out.push(t.clone());
        }
        seen += 1;
    }
    while out.last().is_some_and(is_space) {
        out.pop();
    }
    out
}

/// The arguments of a use of a `.define` with parameters: in parentheses if there are any, else
/// separated by commas up to the end of the line.
fn define_args(
    input: &[Tk],
    start: usize,
    count: usize,
    name: &str,
) -> Result<(Vec<Vec<Tk>>, usize), String> {
    let wrong = |found: usize| format!("`{name}` takes {count} argument(s), not {found}");
    if let Some((args, next)) = call_args(input, start) {
        let args = if count == 0 && args.len() == 1 && args[0].is_empty() {
            Vec::new()
        } else {
            args
        };
        if args.len() != count {
            return Err(wrong(args.len()));
        }
        return Ok((args, next));
    }
    if count == 0 {
        return Ok((Vec::new(), start));
    }
    let rest = &input[start..];
    if trimmed(rest).is_empty() {
        return Err(wrong(0));
    }
    let args = split_commas(rest);
    if args.len() != count {
        return Err(wrong(args.len()));
    }
    Ok((args, input.len()))
}
