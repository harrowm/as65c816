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
                            return Some(format!("{}({body}){}", &text[..i], &text[close + 1..]));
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

/// `bank(x)` and `bankbyte(x)` are the bank (byte) of `x`: the same as `:(x)`.
pub(super) fn replace_bank_calls(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::new();
    let mut i = 0;
    'scan: while i < text.len() {
        let rest = &lower[i..];
        // `slot()` and `base()` (no arguments) are asked of the assembler.
        for (word, native) in [
            ("slot()", "wla_slot()"),
            ("base()", "wla_base()"),
            ("org()", "wla_org()"),
        ] {
            if rest.starts_with(word) && (i == 0 || !is_word(text.as_bytes()[i - 1])) {
                out.push_str(native);
                i += word.len();
                continue 'scan;
            }
        }
        let name = ["bankbyte(", "bank("]
            .into_iter()
            .find(|n| rest.starts_with(n));
        match name {
            Some(n) if i == 0 || !is_word(text.as_bytes()[i - 1]) => {
                let after = text[i + n.len()..].trim_start();
                if let Some(rest) = after.strip_prefix(')') {
                    // `bankbyte()`: the bank the code here is in.
                    out.push_str(":*");
                    i = text.len() - rest.len();
                } else {
                    out.push_str(":(");
                    i += n.len();
                }
            }
            _ => {
                let ch = text[i..].chars().next().expect("in range");
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out
}
