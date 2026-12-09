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

    /// A macro call: the body, with `\1`... (or the `ARGS` names) and `\@` replaced, read as if it
    /// were written here.
    pub(super) fn wla_call_macro(
        &mut self,
        plain: &mut Plain,
        line: usize,
        name: &str,
        args: &str,
        current: &str,
    ) {
        let Some((params, body)) = self.wla.macros.get(name).cloned() else {
            return;
        };
        if self.wla.macro_depth >= 32 {
            self.wla_error(
                plain.id,
                line,
                format!("macro `{name}` calls itself too deeply"),
            );
            return;
        }
        let values = split_arguments(args);
        // `\@` is how many times *this* macro has been called before.
        let counter = self.wla.macro_calls.entry(name.to_string()).or_default();
        let call = *counter;
        *counter += 1;
        self.wla.macro_depth += 1;
        for (_, text) in &body {
            let mut text = text.replace("\\@", &call.to_string());
            for k in (1..=values.len().min(9)).rev() {
                // `:\1` is the bank of the whole argument (`:(a+1)`), not of its first name.
                let grouped = format!(":({})", values[k - 1]);
                if !values[k - 1].bytes().all(is_word) {
                    text = text.replace(&format!(":\\{k}"), &grouped);
                }
                text = text.replace(&format!("\\{k}"), &values[k - 1]);
            }
            if !params.is_empty() {
                let from: Vec<String> = params.clone();
                text = replace_plain_words(&text, &from, &values);
            }
            self.wla_statement(plain, line, &text, current);
        }
        self.wla.macro_depth -= 1;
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

/// `replace_words` without the parentheses.
pub(super) fn replace_plain_words(text: &str, from: &[String], to: &[String]) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        match from.iter().position(|f| f == word).and_then(|i| to.get(i)) {
            Some(value) => out.push_str(value),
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

/// `bank(x)` and `bankbyte(x)` are the bank (byte) of `x`: the same as `:(x)`.
pub(super) fn replace_bank_calls(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::new();
    let mut i = 0;
    while i < text.len() {
        let rest = &lower[i..];
        let name = ["bankbyte(", "bank("]
            .into_iter()
            .find(|n| rest.starts_with(n));
        match name {
            Some(n) if i == 0 || !is_word(text.as_bytes()[i - 1]) => {
                out.push_str(":(");
                i += n.len();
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
