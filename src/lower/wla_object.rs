//! A WLA-DX program of several object files: each is read with state of its own (its macros,
//! defines, types and local labels), into the one list the passes lay out. What crosses from one
//! to another is what the real linker lets cross: labels (every label is global), `.EXPORT`ed
//! defines, and the definitions given on the command line.

use super::wla::{Plain, WlaState};
use super::*;

impl WlaState {
    /// Start a new object file: everything is forgotten but the counts that keep names apart and
    /// what was exported.
    pub(super) fn next_object(&mut self) {
        let mut fresh = WlaState {
            scopes_made: self.scopes_made + 1,
            sections_opened: self.sections_opened,
            fresh_defines: self.fresh_defines,
            exports: std::mem::take(&mut self.exports),
            ..WlaState::default()
        };
        fresh.labels.new_object(fresh.scopes_made);
        *self = fresh;
    }
}

/// What one object file exports: numbers, and fractions (kept as text, as the linker keeps them).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct FileLink {
    pub(super) values: HashMap<String, i64>,
    pub(super) texts: HashMap<String, String>,
}

/// What every file exports, by file: the link phase's result, which the next reading is given so
/// that a file sees what the files after it export, as the linker lets it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct LinkSeed {
    pub(super) files: Vec<FileLink>,
}

impl LinkSeed {
    /// Nothing is exported by any file: there is nothing to share, so nothing to read again for.
    pub(super) fn exports_nothing(&self) -> bool {
        self.files
            .iter()
            .all(|f| f.values.is_empty() && f.texts.is_empty())
    }

    /// Reading again with `found` would give the same result as with `self`.
    pub(super) fn settled_by(&self, found: &LinkSeed) -> bool {
        self == found || (self.files.is_empty() && found.exports_nothing())
    }
}

/// What a link file says (shared by the files read).
pub(crate) type Plan = std::rc::Rc<crate::wla_link::LinkPlan>;

impl Lowerer<'_> {
    /// The object file is read: an export that named things defined further down the file is a
    /// number now. The result is everything the file exports.
    pub(super) fn finish_object(&mut self) -> FileLink {
        for name in std::mem::take(&mut self.wla.pending_exports) {
            if let Some(text) = self.wla.text_defines.get(&name).cloned()
                && !text.contains('.')
                && let Some(value) = self.wla_quiet_value(FileId(0), 0, &text)
            {
                self.wla.exports.insert(name.clone(), value);
                self.wla.own.values.insert(name, value);
            }
        }
        self.wla.own.clone()
    }

    /// Make known to file `index` what the other files export (from the link phase).
    pub(super) fn apply_link_seed(&mut self, index: usize, seed: &LinkSeed) {
        for (j, file) in seed.files.iter().enumerate().filter(|(j, _)| *j != index) {
            let _ = j;
            for (name, value) in &file.values {
                self.wla.exports.entry(name.clone()).or_insert(*value);
                self.names.consts.entry(name.clone()).or_insert(*value);
            }
            for (name, text) in &file.texts {
                self.wla.linked.insert(name.clone(), text.clone());
                self.wla.text_defines.insert(name.clone(), text.clone());
            }
        }
    }

    /// Start reading object file `index` (not the first).
    pub(super) fn next_object(&mut self, defines: &[(String, i64)], index: usize, seed: &LinkSeed) {
        let linked = std::mem::take(&mut self.wla.linked);
        self.wla.next_object();
        self.wla.text_defines.extend(linked.clone());
        self.wla.linked = linked;
        // The defines of the file before are its own: only the command line's and the exported
        // ones are known here. (Labels stay known: they are the program's.)
        self.names.consts.clear();
        self.names.alias.clear();
        for (name, value) in defines {
            self.names.consts.insert(name.clone(), *value);
        }
        for (name, value) in &self.wla.exports {
            self.names.consts.insert(name.clone(), *value);
        }
        self.apply_link_seed(index, seed);
        self.once.clear();
        // Each object starts with the registers 8 bits wide.
        for change in [WidthChange::A8, WidthChange::I8] {
            self.stmts.push(Stmt {
                loc: Loc {
                    file: FileId(0),
                    range: TextRange::default(),
                },
                item: Item::Width(change),
            });
        }
    }

    /// `wlalink -d`: sections that nothing refers to are left out.
    pub(super) fn discard_unused_sections(&mut self) {
        if self.cache.plan.as_ref().is_some_and(|p| p.discard_unused) {
            crate::unused::discard_unreferenced(&mut self.stmts);
        }
    }

    /// A file the link file lists as a library goes in its bank and slot (and `.BASE`).
    pub(super) fn library_place(&mut self, name: &str) {
        let Some(library) = self
            .cache
            .plan
            .as_ref()
            .and_then(|p| p.library_for(name))
            .cloned()
        else {
            return;
        };
        let loc = Loc {
            file: FileId(0),
            range: TextRange::default(),
        };
        let mut items = vec![Item::Section(SectionItem::Bank {
            bank: library.bank,
            slot: Some(library.slot),
        })];
        if let Some(base) = library.base {
            items.push(Item::Section(SectionItem::Base(base)));
        }
        for item in items {
            self.stmts.push(Stmt { loc, item });
        }
    }

    /// A symbol of the whole program with this value (once: a name is not made twice).
    pub(super) fn wla_global(&mut self, plain: &mut Plain, line: usize, name: &str, value: &str) {
        if self.wla.globals.insert(name.to_string()) {
            self.wla_plain(plain, line, &format!("{name} = {value}"));
        }
    }

    /// `.EXPORT a, b`: a define becomes a symbol of the whole program (labels already are).
    pub(super) fn wla_export(&mut self, plain: &mut Plain, line: usize, args: &str) {
        for name in args.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            // (`.EXPORT name: far`-style size words are not part of the name.)
            let name = name.split_whitespace().next().unwrap_or(name);
            if let Some(value) = self.wla_constant(name) {
                self.wla.exports.insert(name.to_string(), value);
                self.wla.own.values.insert(name.to_string(), value);
                self.wla_global(plain, line, name, &value.to_string());
            } else if let Some(text) = self.wla.text_defines.get(name).cloned()
                && !text.starts_with('"')
            {
                // A define that is not a number yet (it names what the other files define): the
                // program's symbol is that expression.
                if text.contains('.') {
                    self.wla.own.texts.insert(name.to_string(), text.clone());
                }
                self.wla.pending_exports.push(name.to_string());
                self.wla_global(plain, line, name, &text);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_with_nothing_exported_settles_at_once() {
        let none = LinkSeed {
            files: vec![FileLink::default(), FileLink::default()],
        };
        assert!(LinkSeed::default().settled_by(&none));
        let mut some = none.clone();
        some.files[1].values.insert("A".into(), 1);
        assert!(!LinkSeed::default().settled_by(&some));
        assert!(!none.settled_by(&some));
        assert!(some.settled_by(&some.clone()));
    }
}
