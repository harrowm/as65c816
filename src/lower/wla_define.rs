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
        let labels = &self.wla.labels;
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
                // The length of a string define.
                None if word
                    .strip_suffix(".length")
                    .is_some_and(|n| defs.get(n).is_some_and(|v| v.starts_with('"'))) =>
                {
                    let n = word.strip_suffix(".length").expect("checked");
                    let len = defs[n].trim_matches('"').len();
                    out.push_str(&len.to_string());
                }
                // `@child`, `Parent@Child`, `_local`, `_b` and `_f`.
                None if labels.reference(word).is_some() => {
                    out.push_str(&labels.reference(word).expect("checked"))
                }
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
            } else if c.is_ascii_alphanumeric()
                || c == '_'
                || ((c == '.' || c == '@') && !word.is_empty())
                || (c == '@' && word.is_empty())
            {
                word.push(c);
            } else {
                flush(&mut word, &mut out, &self.wla.text_defines);
                out.push(c);
            }
        }
        flush(&mut word, &mut out, &self.wla.text_defines);
        out
    }

    /// `.DEFINE NAME value` and `.REDEFINE`. A string is replaced where its name is used; a number
    /// known now is a constant that may be set again; anything else (an address, which is only
    /// known after layout) is text, put in where the name is used.
    pub(super) fn wla_define(
        &mut self,
        plain: &mut Plain,
        line: usize,
        args: &str,
        current: &str,
        _redefine: bool,
    ) {
        let id = plain.id;
        let (name, value) = split_word(args);
        let value = value.strip_prefix('=').unwrap_or(value).trim();
        let value = self.wla_expand_functions(&self.wla_substitute(value));
        let value = value.trim();
        if value.starts_with('"') {
            self.wla
                .text_defines
                .insert(name.to_string(), value.to_string());
            return;
        }
        let value = if value.is_empty() { "0" } else { value };
        // A number with a fraction is no integer constant: it is put in where it is used.
        let fraction = value.contains('.')
            && value
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.' || c == '-')
            && value.chars().any(|c| c.is_ascii_digit());
        let quiet = if fraction {
            None
        } else {
            self.wla_quiet_value(id, line, value)
        };
        match quiet {
            Some(known) => {
                // (A name the link gave, or another file exported, is already a symbol.)
                let given = self.names.consts.contains_key(name);
                self.wla.text_defines.remove(name);
                // (What came before is read first, to see whether it used the name.)
                if self.wla.if_depth == 0 {
                    self.wla_flush(plain, current);
                }
                if !(given && self.names.consts.get(name) == Some(&known)) {
                    self.wla_plain(plain, line, &format!("{name} := {known}"));
                }
                // Something used the name before it was defined: it was a symbol then, and is
                // this value now.
                if !given && self.names.used.contains(name) && !self.names.alias.contains_key(name)
                {
                    self.wla_global(plain, line, name, &known.to_string());
                }
                // (Read now, so that an expression made from it before the next flush knows it.)
                if self.wla.if_depth == 0 {
                    self.wla_flush(plain, current);
                }
            }
            // The state of the assembler where the define is (`.DEFINE w accu()`): kept as the
            // value it has there.
            None if [
                "wla_accu",
                "wla_index",
                "wla_align",
                "wla_section_alignment",
            ]
            .iter()
            .any(|f| value.contains(f)) =>
            {
                self.wla.fresh_defines += 1;
                let fresh = format!("wla_def{}_{name}", self.wla.fresh_defines);
                if let Some(expr) = self.wla_expr(id, line, value) {
                    self.wla_item(plain, line, Item::Assign(fresh.clone(), expr), current);
                }
                self.wla.text_defines.insert(name.to_string(), fresh);
            }
            None => {
                // Not a number yet (an address, `CADDR`): the name stands for the text, which is
                // worked out where the name is used, as the real tool does.
                let text = if super::wla_macro_text::is_compound(value) {
                    format!("({value})")
                } else {
                    value.to_string()
                };
                self.wla.text_defines.insert(name.to_string(), text);
            }
        }
    }

    /// The value of a number written in text if it is known now, without a word if it is not (a
    /// string, a name that is not a constant, the program counter).
    pub(super) fn wla_quiet_value(&mut self, id: FileId, line: usize, text: &str) -> Option<i64> {
        if text.contains('"') {
            return None;
        }
        let expr = self.wla_expr(id, line, text)?;
        if expr.uses_pc() {
            return None;
        }
        let env = Env {
            symbols: &self.names.consts,
            pc: 0,
            lenient: false,
            funcs: None,
        };
        expr.eval(&env, &mut false).ok()
    }
}
