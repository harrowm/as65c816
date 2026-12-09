//! WLA-DX `.DEFINE`/`.REDEFINE`: text defines are substituted where they are used, numeric ones
//! become native constants.

use super::wla::{Plain, split_word};
use super::*;

impl Lowerer<'_> {
    /// Replace the names of text defines (`.DEFINE NAME "abc"`) where they appear as words.
    pub(super) fn wla_substitute(&self, stmt: &str) -> String {
        let mut out = String::new();
        let mut word = String::new();
        let mut quote = false;
        let dotted = &self.wla.types.dotted;
        let flush = |word: &mut String, out: &mut String, defs: &HashMap<String, String>| {
            match defs.get(word.as_str()) {
                Some(value) => out.push_str(value),
                None if dotted.contains(word.as_str()) => out.push_str(&word.replace('.', "__")),
                // A size suffix after a dotted name: `a.b.w`.
                None if word.len() > 2
                    && word.as_bytes()[word.len() - 2] == b'.'
                    && matches!(
                        word.as_bytes()[word.len() - 1].to_ascii_lowercase(),
                        b'b' | b'w' | b'l'
                    )
                    && dotted.contains(&word[..word.len() - 2]) =>
                {
                    out.push_str(&word[..word.len() - 2].replace('.', "__"));
                    out.push_str(&word[word.len() - 2..]);
                }
                // `CADDR` is the address of the statement, as `*` is in native syntax.
                None if word.eq_ignore_ascii_case("caddr") => out.push('*'),
                None => out.push_str(word),
            }
            word.clear();
        };
        for c in stmt.chars() {
            if c == '"' {
                flush(&mut word, &mut out, &self.wla.text_defines);
                quote = !quote;
                out.push(c);
            } else if quote {
                out.push(c);
            } else if c.is_ascii_alphanumeric() || c == '_' || (c == '.' && !word.is_empty()) {
                word.push(c);
            } else {
                flush(&mut word, &mut out, &self.wla.text_defines);
                out.push(c);
            }
        }
        flush(&mut word, &mut out, &self.wla.text_defines);
        out
    }

    pub(super) fn wla_define(
        &mut self,
        plain: &mut Plain,
        line: usize,
        args: &str,
        current: &str,
        redefine: bool,
    ) {
        let (name, value) = split_word(args);
        let value = value.strip_prefix('=').unwrap_or(value).trim();
        if value.starts_with('"') {
            // A string: replaced where its name is used.
            self.wla
                .text_defines
                .insert(name.to_string(), value.to_string());
            return;
        }
        let value = if value.is_empty() { "0" } else { value };
        if redefine {
            // A symbol that may be given a new value: each use sees the latest one.
            self.wla_plain(plain, line, &format!("{name} := {value}"));
        } else {
            self.wla_item_assign(plain, line, name, value, current);
        }
    }

    pub(super) fn wla_item_assign(
        &mut self,
        plain: &mut Plain,
        line: usize,
        name: &str,
        value: &str,
        _current: &str,
    ) {
        self.wla_plain(plain, line, &format!("{name} = {value}"));
    }
}
