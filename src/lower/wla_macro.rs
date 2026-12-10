//! WLA-DX macros and functions: text that is expanded where it is called (`\1`, `ARGS` names,
//! `\@`, `.FUNCTION`), before the native parser sees it.

use super::wla::{Plain, is_word};
use super::*;

impl Lowerer<'_> {
    /// Expand calls of `.FUNCTION`s in a statement (a call may use another function).
    pub(super) fn wla_expand_functions(&self, stmt: &str) -> String {
        let mut text = self.wla.ascii.replace_calls(&replace_bank_calls(stmt));
        for _ in 0..16 {
            let Some(next) = self.wla_expand_once(&text) else {
                break;
            };
            text = next;
        }
        self.wla_substrings(text)
    }

    /// `substring("ABCDEFG", 2, 3)` is the string `"CDE"`: innermost first, so that the string
    /// can itself be a `substring`.
    fn wla_substrings(&self, mut text: String) -> String {
        for _ in 0..16 {
            let lower = text.to_ascii_lowercase();
            let Some(at) = lower.find("substring(") else {
                break;
            };
            let args_at = at + "substring(".len();
            let Some(rest) = text[args_at..].strip_prefix('"') else {
                break;
            };
            let Some(q) = rest.find('"') else { break };
            let literal = &rest[..q];
            let after = &rest[q + 1..];
            let Some(close) = after.find(')') else { break };
            let numbers: Vec<&str> = after[..close]
                .trim_start()
                .trim_start_matches(',')
                .split(',')
                .collect();
            let mode = self.math_mode();
            let value = |t: &str| crate::expr::eval_float(t.trim(), mode).map(|v| v as usize);
            let [Some(start), Some(count)] = [
                numbers.first().and_then(|t| value(t)),
                numbers.get(1).and_then(|t| value(t)),
            ] else {
                break;
            };
            let cut: String = literal.chars().skip(start).take(count).collect();
            let end = args_at + 1 + q + 1 + close + 1;
            text = format!("{}\"{cut}\"{}", &text[..at], &text[end..]);
        }
        text
    }

    pub(super) fn wla_expand_once(&self, text: &str) -> Option<String> {
        let bytes = text.as_bytes();
        let mut i = 0;
        let mut quote = false;
        while i < bytes.len() {
            let c = bytes[i];
            if c == b'"' {
                quote = !quote;
            }
            if !quote
                && (c.is_ascii_alphabetic() || c == b'_')
                && (i == 0 || !is_word(bytes[i - 1]))
            {
                let end = text[i..]
                    .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                    .map_or(text.len(), |n| i + n);
                if bytes.get(end) == Some(&b'(')
                    && let Some((params, body)) = self.wla.functions.get(&text[i..end])
                {
                    // The arguments, split at the commas that are not inside parentheses.
                    let mut depth = 0;
                    let mut args = Vec::new();
                    let mut from = end + 1;
                    let mut close = None;
                    for (j, b) in text[end..].bytes().enumerate() {
                        let j = end + j;
                        match b {
                            b'(' => depth += 1,
                            b')' => {
                                depth -= 1;
                                if depth == 0 {
                                    args.push(text[from..j].trim().to_string());
                                    close = Some(j);
                                    break;
                                }
                            }
                            b',' if depth == 1 => {
                                args.push(text[from..j].trim().to_string());
                                from = j + 1;
                            }
                            _ => {}
                        }
                    }
                    if let Some(close) = close {
                        if params.is_empty() && args == [String::new()] {
                            args.clear();
                        }
                        if args.len() == params.len() {
                            let mut body = body.clone();
                            // Whole words only, so that a parameter `n` leaves `name` alone.
                            body = replace_words(&body, params, &args);
                            // (Straight after the mnemonic it is a value in parentheses, not an
                            // indirect operand.)
                            let head = &text[..i];
                            let lead = if head.trim_end().len() < head.len()
                                && head
                                    .trim_end()
                                    .chars()
                                    .last()
                                    .is_some_and(|c| c.is_ascii_alphanumeric())
                            {
                                "0+"
                            } else {
                                ""
                            };
                            return Some(format!("{head}{lead}({body}){}", &text[close + 1..]));
                        }
                    }
                }
                i = end;
                continue;
            }
            i += 1;
        }
        None
    }
    /// A line of a macro's body: read like any other, but the macro is open in the native text.
    pub(super) fn wla_statement_text(&mut self, plain: &mut Plain, line: usize, text: &str) {
        self.wla_statement(plain, line, text, "");
    }
}

/// `text` with each whole word that is one of `from` replaced by the matching `to`, in
/// parentheses.
pub(super) fn replace_words(text: &str, from: &[String], to: &[String]) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        match from.iter().position(|f| f == word) {
            Some(i) => out.push_str(&format!("({})", to[i])),
            None => out.push_str(word),
        }
        word.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// The arguments of a macro call: split at the commas that are not inside quotes or parentheses.
pub(super) fn split_arguments(args: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut depth, mut quote, mut current) = (0i32, false, String::new());
    for c in args.chars() {
        match c {
            '"' => {
                quote = !quote;
                current.push(c);
            }
            '(' if !quote => {
                depth += 1;
                current.push(c);
            }
            ')' if !quote => {
                depth -= 1;
                current.push(c);
            }
            ',' if !quote && depth == 0 => {
                out.push(std::mem::take(&mut current).trim().to_string())
            }
            c => current.push(c),
        }
    }
    if !current.trim().is_empty() || !out.is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

/// A call with no arguments that the assembler answers (`slot()`, `accu()`...), at the start of
/// `rest`, in any case and with spaces inside the parentheses: the name the native parser reads it
/// by, and how much of the text it took.
fn state_call(rest: &str) -> Option<(&'static str, usize)> {
    const CALLS: [(&str, &str); 7] = [
        ("orga", "wla_orga"),
        ("slot", "wla_slot"),
        ("base", "wla_base"),
        ("org", "wla_org"),
        ("accu", "wla_accu"),
        ("index", "wla_index"),
        ("align", "wla_align"),
    ];
    for (word, native) in CALLS {
        let Some(head) = rest
            .get(..word.len())
            .filter(|h| h.eq_ignore_ascii_case(word))
        else {
            continue;
        };
        let after = rest[head.len()..]
            .trim_start()
            .strip_prefix('(')?
            .trim_start();
        if let Some(tail) = after.strip_prefix(')') {
            return Some((native, rest.len() - tail.len()));
        }
    }
    // `get("section.alignment")`
    let head = rest.get(..3).filter(|h| h.eq_ignore_ascii_case("get"))?;
    let tail = rest[head.len()..]
        .trim_start()
        .strip_prefix('(')?
        .trim_start();
    let key = "\"section.alignment\"";
    let tail = tail
        .get(..key.len())
        .filter(|k| k.eq_ignore_ascii_case(key))
        .map(|k| &tail[k.len()..])?;
    let tail = tail.trim_start().strip_prefix(')')?;
    Some(("wla_section_alignment", rest.len() - tail.len()))
}

/// `bank(x)` and `bankbyte(x)` are the bank (byte) of `x`: the same as `:(x)`; `bankbyte()` is the
/// bank here. The calls with no arguments that the assembler answers become host functions.
pub(super) fn replace_bank_calls(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::new();
    let mut i = 0;
    let mut quote = false;
    while i < text.len() {
        let rest = &lower[i..];
        let at_word = i == 0 || !is_word(text.as_bytes()[i - 1]);
        if text.as_bytes()[i] == b'"' {
            quote = !quote;
        }
        if !quote && at_word {
            if let Some((native, used)) = state_call(&text[i..]) {
                out.push_str(native);
                out.push_str("()");
                i += used;
                continue;
            }
            // `base(label)`: the base where the label is (`base()` is answered above).
            if rest.starts_with("base(") {
                out.push_str("wla_base(");
                i += "base(".len();
                continue;
            }
            // `lobyte(x)` and `hibyte(x)` are `<(x)` and `>(x)`.
            if let Some((word, native)) = [("lobyte(", "<("), ("hibyte(", ">(")]
                .into_iter()
                .find(|(w, _)| rest.starts_with(w))
            {
                out.push_str(native);
                i += word.len();
                continue;
            }
            let name = ["bankbyte(", "bank("]
                .into_iter()
                .find(|n| rest.starts_with(n));
            if let Some(n) = name {
                let after = text[i + n.len()..].trim_start();
                if let Some(rest) = after.strip_prefix(')') {
                    // `bankbyte()`: the bank the code here is in.
                    out.push_str(":*");
                    i = text.len() - rest.len();
                } else {
                    out.push_str(":(");
                    i += n.len();
                }
                continue;
            }
        }
        let ch = text[i..].chars().next().expect("in range");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_with_no_arguments_are_host_functions_in_any_case_and_with_spaces() {
        assert_eq!(replace_bank_calls("AcCu( ) == 8"), "wla_accu() == 8");
        assert_eq!(
            replace_bank_calls("InDeX()+align ( )"),
            "wla_index()+wla_align()"
        );
        assert_eq!(
            replace_bank_calls("get(\"section.alignment\")"),
            "wla_section_alignment()"
        );
        assert_eq!(
            replace_bank_calls("slot()+base()+org()"),
            "wla_slot()+wla_base()+wla_org()"
        );
        assert_eq!(replace_bank_calls("bankbyte()"), ":*");
        assert_eq!(replace_bank_calls("bank(x)"), ":(x)");
        assert_eq!(replace_bank_calls("lobyte(1)+HiByte(2)"), "<(1)+>(2)");
        assert_eq!(replace_bank_calls("base(x)"), "wla_base(x)");
    }

    #[test]
    fn a_longer_name_a_string_and_a_call_with_arguments_are_left_alone() {
        assert_eq!(replace_bank_calls("read_align()"), "read_align()");
        assert_eq!(replace_bank_calls("\"accu()\""), "\"accu()\"");
        assert_eq!(replace_bank_calls("align(2)"), "align(2)");
        assert_eq!(replace_bank_calls("get(\"other\")"), "get(\"other\")");
        assert_eq!(replace_bank_calls("index"), "index");
    }
}
