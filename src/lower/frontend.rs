//! The front ends: how each dialect turns the text of a file into statements for the lowerer.
//!
//! A front end gets a file's text and leaves the statements it makes in the lowerer (and the file
//! in `Lowerer::files`, for spans). Everything after that, the passes, layout, linking and output,
//! is shared. Adding a dialect is adding an implementation here and a variant of
//! [`Dialect`](crate::dialects::Dialect), and then answering the `Dialect` and `Profile` questions
//! for it.

use super::*;

/// Reads a file of one dialect.
pub(super) trait Frontend {
    /// Read `text` (the file `name`, with id `id`) and lower it.
    fn read(&self, lowerer: &mut Lowerer, id: FileId, text: String, name: &str);
}

/// The front end for a dialect.
pub(super) fn for_dialect(dialect: Dialect) -> &'static dyn Frontend {
    match dialect {
        Dialect::Native | Dialect::Ca65 => &NativeFrontend,
        Dialect::Wla => &WlaFrontend,
        Dialect::Asar => &AsarFrontend,
    }
}

/// Native (ca65-style) syntax: the dotless spelling and C comments are put right as text, and the
/// file is parsed whole.
struct NativeFrontend;

impl Frontend for NativeFrontend {
    fn read(&self, lowerer: &mut Lowerer, id: FileId, mut text: String, name: &str) {
        if lowerer.cache.dotless {
            text = crate::dialect::dotless_to_dotted(&text);
        }
        if text.contains("/*") {
            // (ca65 needs `.feature c_comments` for this; without it `/*` is never valid anyway,
            // and the feature is switched on in the middle of a file, after its first comment.)
            text = ca65::strip_c_comments(&text);
        }
        lowerer
            .files
            .push(SourceFile::new(name.to_string(), text.clone()));
        let parsed = lowerer.cache.parse(&text);
        lowerer.run(id, parsed.syntax(), parsed.errors, name);
    }
}

/// asar's syntax: the text is worked on a line at a time (defines, macros, `if`/`while`/`for`,
/// `:` between statements), and what is left is parsed and lowered as usual.
struct AsarFrontend;

impl Frontend for AsarFrontend {
    fn read(&self, lowerer: &mut Lowerer, id: FileId, text: String, name: &str) {
        lowerer.files.push(SourceFile::new(name.to_string(), text));
        lowerer.asar_file(id, name);
    }
}

/// WLA-DX's syntax: read a statement at a time; its memory directives become section items and the
/// rest is passed on as native text.
struct WlaFrontend;

impl Frontend for WlaFrontend {
    fn read(&self, lowerer: &mut Lowerer, id: FileId, text: String, name: &str) {
        lowerer.files.push(SourceFile::new(name.to_string(), text));
        lowerer.wla_file(id, name);
    }
}
