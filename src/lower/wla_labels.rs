//! How WLA-DX's kinds of label become plain names for the native parser.
//!
//! * `name` is global; `@child` belongs to the last global label, `@@grandchild` to the last
//!   `@child`, and `Parent@Child` names one from anywhere.
//! * `_name` is local: to the section or isolated macro it is in.
//! * `__` is an unnamed label, `_b` the nearest one before and `_f` the next.
//!
//! Pure text and counters, so it is tested on its own. The names it makes are ordinary
//! identifiers, so the native scoping rules are never in play.

use std::collections::HashSet;

#[derive(Clone, Debug, Default)]
pub(super) struct Labels {
    /// The last global label (the parent of `@child` and `_local`).
    global: String,
    /// The last `@child` (the parent of `@@grandchild`).
    cheap: String,
    local_scope: usize,
    unnamed_scope: usize,
    unnamed: usize,
    /// The `_names` that are labels somewhere in the program, so that a use can be told from a
    /// define of that name (`_out`, `_sizeof_x`).
    pub(super) local_names: HashSet<String>,
}

/// Which parts of a label scope a macro keeps to itself.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Keep {
    pub local: bool,
    pub unnamed: bool,
    pub children: bool,
}

const CHILD: &str = "__c_";

impl Labels {
    /// The native name for a label being defined (and the scope it leaves behind).
    pub(super) fn define(&mut self, name: &str) -> String {
        if name == "__" {
            self.unnamed += 1;
            return format!("wla_un{}_{}", self.unnamed_scope, self.unnamed);
        }
        if let Some(rest) = name.strip_prefix("@@") {
            return format!("{}{CHILD}{}{CHILD}{rest}", self.global, self.cheap);
        }
        if let Some(rest) = name.strip_prefix('@') {
            self.cheap = rest.to_string();
            return format!("{}{CHILD}{rest}", self.global);
        }
        if self.local_names.contains(name) {
            return self.local(name);
        }
        // (`+` and `-` labels are not parents of anything.)
        if name.bytes().all(|b| b == b'+') || name.bytes().all(|b| b == b'-') {
            return name.to_string();
        }
        self.global = name.to_string();
        self.cheap.clear();
        name.to_string()
    }

    fn local(&self, name: &str) -> String {
        // (WLA-DX: a `_name` belongs to its section or isolated macro, and not to the global label
        // before it: the same `_name` twice in one section is a mistake.)
        format!("wla_l{}_{name}", self.local_scope)
    }

    /// The native name for a word that refers to a label, if it is one of the kinds that are
    /// written differently (`@child`, `Parent@Child`, `_local`, `_b`, `_f`).
    pub(super) fn reference(&self, word: &str) -> Option<String> {
        match word {
            "_b" => return Some(format!("wla_un{}_{}", self.unnamed_scope, self.unnamed)),
            "_f" => return Some(format!("wla_un{}_{}", self.unnamed_scope, self.unnamed + 1)),
            _ => {}
        }
        if let Some(rest) = word.strip_prefix("@@") {
            return Some(format!("{}{CHILD}{}{CHILD}{rest}", self.global, self.cheap));
        }
        if let Some(rest) = word.strip_prefix('@') {
            return Some(format!("{}{CHILD}{rest}", self.global));
        }
        if word.contains('@') {
            return Some(word.replace('@', CHILD));
        }
        self.local_names.contains(word).then(|| self.local(word))
    }

    /// A new object file: its scopes are not any of the earlier ones'.
    pub(super) fn new_object(&mut self, id: usize) {
        self.local_scope = id;
        self.unnamed_scope = id;
    }

    /// A new section: its `_labels` are its own.
    pub(super) fn new_local_scope(&mut self, id: usize) {
        self.local_scope = id;
    }

    /// An isolated macro starts: the parts it keeps are fresh. The returned value puts them back.
    pub(super) fn isolate(&mut self, id: usize, keep: Keep) -> Labels {
        let saved = self.clone();
        if keep.children {
            self.global = format!("wla_m{id}");
            self.cheap.clear();
        }
        if keep.local {
            self.local_scope = id;
        }
        if keep.unnamed {
            self.unnamed_scope = id;
            self.unnamed = 0;
        }
        saved
    }

    pub(super) fn restore(&mut self, saved: Labels, keep: Keep) {
        if keep.children {
            self.global = saved.global;
            self.cheap = saved.cheap;
        }
        if keep.local {
            self.local_scope = saved.local_scope;
        }
        if keep.unnamed {
            self.unnamed_scope = saved.unnamed_scope;
            self.unnamed = saved.unnamed;
        }
    }
}

/// The `_name` a line defines at its start, if it is a local label.
pub(super) fn local_label_name(stmt: &str) -> Option<String> {
    if stmt.starts_with(char::is_whitespace) || !stmt.starts_with('_') || stmt.starts_with("__") {
        return None;
    }
    let end = stmt
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(stmt.len());
    let name = &stmt[..end];
    let after = &stmt[end..];
    (name.len() > 1
        && (after.is_empty() || after.starts_with(':') || after.starts_with(char::is_whitespace)))
    .then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels() -> Labels {
        let mut l = Labels::default();
        l.local_names.insert("_x".to_string());
        l
    }

    #[test]
    fn children_belong_to_the_last_global_and_grandchildren_to_the_last_child() {
        let mut l = labels();
        assert_eq!(l.define("Main"), "Main");
        assert_eq!(l.define("@a"), "Main__c_a");
        assert_eq!(l.define("@@b"), "Main__c_a__c_b");
        assert_eq!(l.reference("@a").unwrap(), "Main__c_a");
        assert_eq!(l.reference("Main@a").unwrap(), "Main__c_a");
        assert_eq!(l.reference("Main@a@b").unwrap(), "Main__c_a__c_b");
        assert_eq!(l.define("Other"), "Other");
        assert_eq!(l.reference("@a").unwrap(), "Other__c_a");
        assert_eq!(l.reference("plain"), None);
    }

    #[test]
    fn a_plus_or_minus_label_is_not_the_parent_of_the_locals_after_it() {
        let mut l = labels();
        l.define("G");
        let first = l.define("_x");
        assert_eq!(l.define("+"), "+");
        assert_eq!(l.define("--"), "--");
        assert_eq!(l.reference("_x").unwrap(), first);
    }

    #[test]
    fn locals_are_local_to_their_scope_not_to_the_global_label_before_them() {
        let mut l = labels();
        l.define("G");
        let first = l.define("_x");
        assert_eq!(l.reference("_x").unwrap(), first);
        l.define("H");
        assert_eq!(l.reference("_x").unwrap(), first);
        l.new_local_scope(2);
        assert_ne!(l.reference("_x").unwrap(), first);
        assert_eq!(l.reference("_y"), None);
    }

    #[test]
    fn unnamed_labels_count_and_look_back_and_forward() {
        let mut l = labels();
        let one = l.define("__");
        assert_eq!(l.reference("_b").unwrap(), one);
        let ahead = l.reference("_f").unwrap();
        assert_eq!(l.define("__"), ahead);
    }

    #[test]
    fn an_isolated_macro_has_scopes_of_its_own_and_puts_the_old_ones_back() {
        let mut l = labels();
        l.define("Main");
        l.define("@a");
        let before = l.define("__");
        let keep = Keep {
            local: true,
            unnamed: true,
            children: true,
        };
        let saved = l.isolate(7, keep);
        let inside = l.define("__");
        assert_ne!(inside, before);
        assert_eq!(l.reference("@a").unwrap(), "wla_m7__c_a");
        l.restore(saved, keep);
        assert_eq!(l.reference("_b").unwrap(), before);
        assert_eq!(l.reference("@a").unwrap(), "Main__c_a");
        // Only what was asked for is kept apart.
        let saved = l.isolate(
            8,
            Keep {
                local: true,
                ..Keep::default()
            },
        );
        assert_eq!(l.reference("@a").unwrap(), "Main__c_a");
        l.restore(
            saved,
            Keep {
                local: true,
                ..Keep::default()
            },
        );
    }

    #[test]
    fn a_local_label_is_found_at_the_start_of_a_line() {
        assert_eq!(local_label_name("_hello: .db 0").as_deref(), Some("_hello"));
        assert_eq!(local_label_name("_hello nop").as_deref(), Some("_hello"));
        assert_eq!(local_label_name("_hello").as_deref(), Some("_hello"));
        assert_eq!(local_label_name("  _hello:"), None);
        assert_eq!(local_label_name("__"), None);
        assert_eq!(local_label_name("_"), None);
        assert_eq!(local_label_name("_a+1"), None);
    }
}
