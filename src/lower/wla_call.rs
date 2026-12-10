//! Calling a WLA-DX macro: the arguments, the counter, the label scopes it keeps to itself, and
//! `.INVOKE`. The text work is in `wla_macro_text.rs`; this is the part that needs the lowerer
//! (to tell a number from a label, to flush what has been read, to keep scopes).

use super::wla::{Plain, is_word};
use super::wla_labels::{Keep, Labels};
use super::wla_macro_text::{
    Arg, ArgKind, Call, IMMEDIATE, expand_line, replace_braces, split_call, wrapped_call,
};
use super::*;

/// What an isolated macro put aside: the labels, which parts, and the unnamed-label counts.
pub(super) struct Isolated(Labels, Keep, Option<(HashMap<String, usize>, String)>);

impl Lowerer<'_> {
    /// `ARG_NUMBER` and the others, which `\?1` stands for, are defined the first time they are
    /// needed.
    fn wla_arg_constants(&mut self, plain: &mut Plain, line: usize) {
        if self.wla.arg_constants {
            return;
        }
        self.wla.arg_constants = true;
        for (i, name) in [
            "ARG_IMMEDIATE",
            "ARG_NUMBER",
            "ARG_LABEL",
            "ARG_STRING",
            "ARG_PENDING_CALCULATION",
        ]
        .iter()
        .enumerate()
        {
            self.wla_plain(plain, line, &format!("{name} := {}", i + 1));
        }
    }

    /// The value of a constant that is known now (one that may be set again is the last value).
    pub(super) fn wla_constant(&self, name: &str) -> Option<i64> {
        let internal = self.names.alias.get(name).map_or(name, String::as_str);
        self.names.consts.get(internal).copied()
    }

    /// What an argument is: a `#number`, a string, a name (a constant is a number, a text define a
    /// string, anything else a label), a calculation known now (a number) or one that is not.
    fn wla_classify(&mut self, id: FileId, line: usize, text: &str) -> Arg {
        let mut t = text.trim();
        let mut immediate = false;
        if let Some(rest) = t.strip_prefix(IMMEDIATE) {
            immediate = true;
            t = rest;
        }
        if let Some(rest) = t.strip_prefix('#') {
            immediate = true;
            t = rest.trim_start();
        }
        let arg = |kind, value| Arg {
            text: t.to_string(),
            kind,
            value,
            immediate,
        };
        // `&NAME`: the definition's name, not its value.
        if let Some(name) = t.strip_prefix('&') {
            return Arg {
                text: name.to_string(),
                kind: ArgKind::Label,
                value: None,
                immediate,
            };
        }
        if t.starts_with('"') {
            return arg(ArgKind::String, None);
        }
        let word = !t.is_empty() && t.bytes().all(is_word) && !t.as_bytes()[0].is_ascii_digit();
        if word {
            if let Some(v) = self.wla_constant(t) {
                return arg(ArgKind::Number, Some(v));
            }
            if let Some(v) = self.wla.text_defines.get(t) {
                if v.starts_with('"') {
                    return Arg {
                        text: v.clone(),
                        kind: ArgKind::String,
                        value: None,
                        immediate,
                    };
                }
                // A symbol standing for a changed define: an address.
                return arg(ArgKind::Label, None);
            }
            return arg(ArgKind::Label, None);
        }
        // A number with a fraction stays as written: what it is part of is worked out in floating
        // point where it lands.
        let fraction = t
            .as_bytes()
            .windows(3)
            .any(|w| w[0].is_ascii_digit() && w[1] == b'.' && w[2].is_ascii_digit());
        if fraction && self.wla_quiet_value(id, line, t).is_some() {
            return arg(ArgKind::Number, None);
        }
        match self.wla_quiet_value(id, line, t) {
            Some(v) => arg(ArgKind::Number, Some(v)),
            None => arg(ArgKind::Pending, None),
        }
    }

    /// Put a macro's own label scopes in place; the returned state puts them back.
    fn wla_isolate(
        &mut self,
        plain: &mut Plain,
        current: &str,
        mac: &super::wla_macro_text::Macro,
    ) -> Option<Isolated> {
        let iso = mac.isolation;
        if !(iso.local || iso.unnamed || iso.children) {
            return None;
        }
        // What came before is read under the old scopes.
        self.wla_flush(plain, current);
        self.wla.scopes_made += 1;
        let fresh = self.wla.scopes_made;
        let keep = Keep {
            local: iso.local,
            unnamed: iso.unnamed,
            children: iso.children,
        };
        let labels = self.wla.labels.isolate(fresh, keep);
        // `-` and `+` are counted by the native reader: it is given a set of its own.
        let anon = iso.unnamed.then(|| {
            (
                std::mem::take(&mut self.shared.anonymous),
                std::mem::replace(&mut self.shared.anon_prefix, format!("m{fresh}:")),
            )
        });
        Some(Isolated(labels, keep, anon))
    }

    fn wla_restore(&mut self, plain: &mut Plain, current: &str, saved: Option<Isolated>) {
        let Some(Isolated(labels, keep, anon)) = saved else {
            return;
        };
        // What the macro wrote is read under its scopes.
        self.wla_flush(plain, current);
        self.wla.labels.restore(labels, keep);
        if let Some((map, prefix)) = anon {
            self.shared.anonymous = map;
            self.shared.anon_prefix = prefix;
        }
    }

    /// A macro call: the body, with the arguments put in, read as if it were written here.
    pub(super) fn wla_call_macro(
        &mut self,
        plain: &mut Plain,
        line: usize,
        name: &str,
        args: &str,
        current: &str,
    ) {
        let id = plain.id;
        let Some(mac) = self.wla.macros.get(name).cloned() else {
            return;
        };
        if self.wla.macro_depth >= super::expansion::MAX_NESTING {
            self.wla_error(
                id,
                line,
                super::expansion::too_deep(name, super::expansion::MAX_NESTING),
            );
            return;
        }
        self.wla_arg_constants(plain, line);
        let arguments: Vec<Arg> = split_call(args)
            .iter()
            .map(|a| self.wla_classify(id, line, a))
            .collect();
        // `\@` is how many times *this* macro has been called before.
        let counter = self.wla.macro_calls.entry(name.to_string()).or_default();
        let index = *counter;
        *counter += 1;
        let file = self.files[id.0 as usize].name.clone();
        let shown = name.trim_start_matches('.');
        let saved = self.wla_isolate(plain, current, &mac);
        self.wla.macro_depth += 1;
        for (_, text) in &mac.body {
            let call = Call {
                name: shown,
                index,
                file: &file,
                args: &arguments,
                params: &mac.params,
            };
            let definition = |n: &str| -> Option<String> {
                self.wla_constant(n)
                    .map(|v| v.to_string())
                    .or_else(|| self.wla.text_defines.get(n).cloned())
            };
            let expanded = expand_line(text, &call, &definition);
            let expanded = {
                let mut value = |e: &str| self.wla_quiet_value(id, line, e);
                replace_braces(&expanded, &mut value)
            };
            match expanded {
                Ok(text) => self.wla_statement(plain, line, &text, current),
                Err(message) => self.wla_error(id, line, message),
            }
        }
        self.wla.macro_depth -= 1;
        self.wla_restore(plain, current, saved);
    }

    /// `.INVOKE name, args`, `.INVOKE name(args)`, `.INVOKE "name"`: a call by name.
    pub(super) fn wla_invoke(&mut self, plain: &mut Plain, line: usize, args: &str, current: &str) {
        let args = args.trim();
        let (target, rest) = match wrapped_call(args) {
            Some((n, inner)) => (n.to_string(), inner.to_string()),
            None => {
                let end = args
                    .find(|c: char| c == ',' || c.is_whitespace())
                    .unwrap_or(args.len());
                (
                    args[..end].to_string(),
                    args[end..].trim_start_matches([',', ' ', '\t']).to_string(),
                )
            }
        };
        let name = target.trim().trim_matches('"').to_string();
        if self.wla.macros.contains_key(&name) {
            self.wla_call_macro(plain, line, &name, &rest, current);
        } else {
            self.wla_error(
                plain.id,
                line,
                format!("`.INVOKE` of `{name}`, which is not a macro"),
            );
        }
    }
}
