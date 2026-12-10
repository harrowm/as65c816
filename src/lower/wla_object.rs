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

impl Lowerer<'_> {
    /// Start reading another object file.
    pub(super) fn next_object(&mut self, defines: &[(String, i64)]) {
        // An export that named things defined further down the file is a number now.
        for name in std::mem::take(&mut self.wla.pending_exports) {
            if let Some(text) = self.wla.text_defines.get(&name).cloned()
                && !text.contains('.')
                && let Some(value) = self.wla_quiet_value(FileId(0), 0, &text)
            {
                self.wla.exports.insert(name, value);
            }
        }
        let linked = std::mem::take(&mut self.wla.linked);
        self.wla.next_object();
        self.wla.text_defines.extend(linked.clone());
        self.wla.linked = linked;
        // The defines of the file before are its own: only the command line's and the exported
        // ones are known here. (Labels stay known: they are the program's.)
        self.consts.clear();
        self.alias.clear();
        for (name, value) in defines {
            self.consts.insert(name.clone(), *value);
        }
        for (name, value) in &self.wla.exports {
            self.consts.insert(name.clone(), *value);
        }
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
                self.wla_global(plain, line, name, &value.to_string());
            } else if let Some(text) = self.wla.text_defines.get(name).cloned()
                && !text.starts_with('"')
            {
                // A define that is not a number yet (it names what the other files define): the
                // program's symbol is that expression.
                self.wla.pending_exports.push(name.to_string());
                self.wla_global(plain, line, name, &text);
            }
        }
    }
}

/// What the linker works out from all the files before any of them is read: the order they are
/// read in, and the exported numbers with a fraction.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct LinkPlan {
    /// Indices into the files given, in reading order.
    pub(super) order: Vec<usize>,
    /// Every exported fraction, as `(name, text)`.
    pub(super) fractions: Vec<(String, String)>,
}

/// Whether a file puts anything in the image (a section or data), rather than only defining.
fn places_anything(source: &str) -> bool {
    let text = source.to_ascii_lowercase();
    [".section", ".ramsection", ".db", ".dw", ".dl"]
        .iter()
        .any(|d| text.contains(d))
}

/// Plan the link of `sources` (the text of each file, the entry first). Files that only define
/// things are read first, so that what they export is known to the files that use it; otherwise
/// the order given is kept. With a single file there is nothing to plan.
pub(super) fn plan_link(sources: &[&str]) -> LinkPlan {
    let mut order: Vec<usize> = (0..sources.len()).collect();
    let mut fractions = Vec::new();
    if sources.len() > 1 {
        for text in sources {
            fractions.extend(exported_fractions(text));
        }
        order.sort_by_key(|&i| places_anything(sources[i]));
    }
    LinkPlan { order, fractions }
}

/// The numbers with a fraction that a file defines and exports (`.DEFINE X = 5.51` and
/// `.EXPORT X`): the linker works them out, so every file sees them as that number.
pub(super) fn exported_fractions(source: &str) -> Vec<(String, String)> {
    let mut exported: Vec<String> = Vec::new();
    let mut defined: Vec<(String, String)> = Vec::new();
    for line in source.lines() {
        let line = line.split(';').next().unwrap_or("").trim();
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix(".export") {
            exported.extend(
                rest.split(',')
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty()),
            );
        } else if lower.starts_with(".define ") {
            let rest = line[".define ".len()..].trim();
            let (name, value) = rest
                .split_once(|c: char| c == '=' || c.is_whitespace())
                .unwrap_or((rest, ""));
            let value = value.trim().trim_start_matches('=').trim();
            let fraction = value.contains('.')
                && value
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '.' || c == '-')
                && value.chars().any(|c| c.is_ascii_digit());
            if fraction {
                defined.push((name.to_string(), value.to_string()));
            }
        }
    }
    defined
        .into_iter()
        .filter(|(name, _)| exported.iter().any(|e| e.eq_ignore_ascii_case(name)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_that_only_define_are_read_first_and_the_rest_keep_their_order() {
        let defs = ".define A = 1.5\n.export A\n";
        let code = ".section \"s\" free\n.db 1\n.ends\n";
        let plan = plan_link(&[code, code, defs]);
        assert_eq!(plan.order, vec![2, 0, 1]);
        assert_eq!(plan.fractions, vec![("A".to_string(), "1.5".to_string())]);
        // One file: nothing to plan, nothing shared.
        assert_eq!(plan_link(&[defs]).order, vec![0]);
        assert!(plan_link(&[defs]).fractions.is_empty());
    }

    #[test]
    fn exported_numbers_with_a_fraction_are_found() {
        let source = ".define A = 5.51\n.define B 2\n.define C = 0.5 ; x\n.export A, B\n";
        assert_eq!(
            exported_fractions(source),
            vec![("A".to_string(), "5.51".to_string())]
        );
        assert!(exported_fractions(".define A = 1.5\n").is_empty());
    }
}
