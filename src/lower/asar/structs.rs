//! asar's `struct`/`endstruct`, and the `name.field` and `name[n]` references to them.

use super::*;

impl Lowerer<'_> {
    /// `name[index].member` of a struct: the member's address plus `index` objects.
    pub(super) fn expand_struct_index(&self, text: &str) -> Option<String> {
        if self.asar.structs.is_empty() || !text.contains('[') {
            return None;
        }
        let bytes = text.as_bytes();
        let is_name = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'.';
        let mut out = String::new();
        let mut last = 0;
        let mut i = 0;
        let mut changed = false;
        while i < bytes.len() {
            if bytes[i] == b'[' {
                let mut s = i;
                while s > last && is_name(bytes[s - 1]) {
                    s -= 1;
                }
                let key = &text[s..i];
                if let Some(&(_, _, object)) = self.asar.structs.get(key) {
                    // The matching bracket.
                    let mut depth = 0;
                    let mut close = None;
                    for (j, b) in bytes.iter().enumerate().skip(i) {
                        match b {
                            b'[' => depth += 1,
                            b']' => {
                                depth -= 1;
                                if depth == 0 {
                                    close = Some(j);
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(close) = close {
                        let mut end = close + 1;
                        while end < bytes.len() && is_name(bytes[end]) {
                            end += 1;
                        }
                        let member = &text[close + 1..end];
                        let index = &text[i + 1..close];
                        out.push_str(&text[last..s]);
                        out.push_str(&format!("{key}{member}+({index})*{object}"));
                        last = end;
                        i = end;
                        changed = true;
                        continue;
                    }
                }
            }
            i += 1;
        }
        out.push_str(&text[last..]);
        changed.then_some(out)
    }

    /// A name for a place in a struct: a constant, known at once.
    pub(super) fn struct_label(
        &mut self,
        ctx: &mut Ctx,
        line: usize,
        name: &str,
        value: i64,
        current: &str,
    ) {
        self.flush(ctx, current);
        let loc = self.line_loc(ctx.id, line);
        let name = format!("{}{name}", self.asar_prefix());
        self.names.consts.insert(name.clone(), value);
        self.names.known.insert(name.clone());
        let item = Item::Assign(
            name,
            Expr::Num {
                value,
                digits: None,
            },
        );
        self.stmts.push(Stmt { loc, item });
    }

    /// `struct`, `endstruct`, and what goes between them. True if the statement was one of those.
    pub(super) fn asar_struct_line(
        &mut self,
        ctx: &mut Ctx,
        raw: &str,
        line: usize,
        current: &str,
    ) -> bool {
        let loc = self.line_loc(ctx.id, line);
        let (word, rest) = keyword(raw);
        if word == "struct" && self.asar.cur_struct.is_none() {
            let words: Vec<&str> = rest.split_whitespace().collect();
            let Some(name) = words.first().map(|n| n.to_string()) else {
                self.error("E0003", "a struct needs a name", Some(loc));
                return true;
            };
            let (key, parent, pos) = if words
                .get(1)
                .is_some_and(|w| w.eq_ignore_ascii_case("extends"))
            {
                let parent = words.get(2).copied().unwrap_or("").to_string();
                match self.asar.structs.get(&parent) {
                    Some(&(end, _, _)) => (format!("{parent}.{name}"), Some(parent), end),
                    None => {
                        self.error("E0003", format!("there is no struct `{parent}`"), Some(loc));
                        return true;
                    }
                }
            } else {
                let base = rest[name.len()..].trim();
                let base = if base.is_empty() {
                    self.asar.struct_pos
                } else {
                    self.asar_eval(ctx.id, line, base).unwrap_or(0)
                };
                (name, None, base)
            };
            self.struct_label(ctx, line, &key, pos, current);
            let opened = self.line_loc(ctx.id, line);
            self.asar.cur_struct = Some(AsarStruct {
                opened,
                key,
                parent,
                base: pos,
                pos,
            });
            return true;
        }
        if self.asar.cur_struct.is_none() {
            return false;
        }
        if word == "endstruct" {
            let align = rest
                .to_ascii_lowercase()
                .strip_prefix("align")
                .map(|a| a.trim().to_string());
            let align = match align {
                Some(a) => self.asar_eval(ctx.id, line, &a).unwrap_or(1).max(1),
                None => 1,
            };
            if let Some(s) = self.asar.cur_struct.take() {
                let size = align * ((s.pos - s.base + align - 1) / align);
                if let Some(parent) = &s.parent
                    && let Some(entry) = self.asar.structs.get_mut(parent)
                    && entry.2 < entry.1 + size
                {
                    entry.2 = entry.1 + size;
                }
                self.asar.structs.insert(s.key, (s.pos, size, size));
            }
            return true;
        }
        // A member: `.name`, `.name:`, then perhaps `skip N`.
        let (label, after) = match raw.strip_prefix('.') {
            Some(body) => {
                let end = body
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
                    .unwrap_or(body.len());
                let after = body[end..].trim_start();
                (
                    Some(body[..end].to_string()),
                    after.strip_prefix(':').unwrap_or(after).trim(),
                )
            }
            None => (None, raw.trim()),
        };
        if let Some(label) = label {
            let (key, pos) = {
                let s = self.asar.cur_struct.as_ref().expect("in a struct");
                (s.key.clone(), s.pos)
            };
            self.struct_label(ctx, line, &format!("{key}.{label}"), pos, current);
        }
        let (word, rest) = keyword(after);
        if word == "skip" {
            let amount = self.asar_eval(ctx.id, line, rest).unwrap_or(0);
            if let Some(s) = self.asar.cur_struct.as_mut() {
                s.pos += amount;
            }
        } else if !after.is_empty() {
            self.error(
                "E0003",
                "only labels and `skip` go inside a struct",
                Some(loc),
            );
        }
        true
    }

    /// Where a `struct` that has been opened and not closed was opened.
    pub(in crate::lower) fn asar_open_struct(&self) -> Option<Loc> {
        self.asar.cur_struct.as_ref().map(|s| s.opened)
    }

    /// `(size, size with extensions)` of the struct `key`.
    pub(in crate::lower) fn asar_struct_sizes(&self, key: &str) -> Option<(i64, i64)> {
        self.asar
            .structs
            .get(key)
            .map(|&(_, size, object)| (size, object))
    }
}
