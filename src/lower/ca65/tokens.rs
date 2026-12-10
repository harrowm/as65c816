//! The tokens of a line being rewritten, and what is done with lists of them.

use super::*;

/// A token of a line being rewritten.
#[derive(Clone, Debug)]
pub(in crate::lower) struct Tk {
    pub(in crate::lower) kind: SyntaxKind,
    pub(in crate::lower) text: String,
}

impl Tk {
    pub(super) fn new(kind: SyntaxKind, text: impl Into<String>) -> Tk {
        Tk {
            kind,
            text: text.into(),
        }
    }
}

/// Does this line have a `:` that stands alone, or `:+` and the like?
pub(super) fn has_anonymous(toks: &[Tk]) -> bool {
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

pub(super) fn tokens(text: &str) -> Vec<Tk> {
    lex(text)
        .into_iter()
        .filter(|t| !matches!(t.kind, SyntaxKind::Comment | SyntaxKind::Newline))
        .map(|t| Tk::new(t.kind, t.text))
        .collect()
}

pub(super) fn render(tokens: &[Tk]) -> String {
    tokens.iter().map(|t| t.text.as_str()).collect()
}

pub(super) fn is_space(t: &Tk) -> bool {
    t.kind == SyntaxKind::Whitespace
}

pub(super) fn trimmed(tokens: &[Tk]) -> &[Tk] {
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

pub(super) fn words(tokens: &[Tk]) -> Vec<&Tk> {
    tokens.iter().filter(|t| !is_space(t)).collect()
}

pub(super) fn is_text(t: &Tk, text: &str) -> bool {
    t.text == text
}

/// Split at the commas that are not inside brackets or braces. Braces around a whole part are
/// removed.
pub(super) fn split_commas(tokens: &[Tk]) -> Vec<Vec<Tk>> {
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
pub(super) fn unbrace(part: &[Tk]) -> Vec<Tk> {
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
pub(super) fn call_args(input: &[Tk], start: usize) -> Option<(Vec<Vec<Tk>>, usize)> {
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
pub(super) fn unquote(arg: &[Tk]) -> Option<String> {
    let w = words(arg);
    match w.as_slice() {
        [t] if t.kind == SyntaxKind::Str => {
            let inner = t.text.get(1..t.text.len() - 1)?;
            Some(unescape_simple(inner))
        }
        _ => None,
    }
}

pub(super) fn unescape_simple(text: &str) -> String {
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

pub(super) fn string_token(text: &str) -> Tk {
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
    Tk::new(SyntaxKind::Str, format!("\"{escaped}\""))
}

pub(super) fn number_tokens(value: i64) -> Vec<Tk> {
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

pub(super) fn truth(value: bool) -> Vec<Tk> {
    number_tokens(i64::from(value))
}

/// Do these two tokens match for `.xmatch`?
pub(super) fn same_token(a: &Tk, b: &Tk) -> bool {
    a.kind == b.kind
        && (a.text == b.text
            || (a.kind == SyntaxKind::Ident
                && a.text.len() == 1
                && a.text.eq_ignore_ascii_case(&b.text)))
}

/// One argument of `.sprintf`.
pub(super) enum Printf {
    Text(String),
    Number(i64),
}

pub(super) fn format_printf(format: &str, args: &[Printf]) -> Result<String, String> {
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

/// `count` of the tokens (not counting spaces) from the `from`th.
pub(super) fn pick(list: &[Tk], from: usize, count: usize) -> Vec<Tk> {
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
pub(super) fn define_args(
    input: &[Tk],
    start: usize,
    count: usize,
    name: &str,
) -> Result<(Vec<Vec<Tk>>, usize), String> {
    let wrong =
        |found: usize| expansion::arity_message(&format!("`{name}`"), &count.to_string(), found);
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
