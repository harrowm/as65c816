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

    // What follows are the places where the common lowerer asks the dialect, rather than knowing
    // which one it is. Each default is the native syntax's behaviour.

    /// Before the first file is read.
    fn begin(&self, _lowerer: &mut Lowerer) {}

    /// After the last file is read: what must have been closed by now.
    fn finish(&self, _lowerer: &mut Lowerer) {}

    /// The item for a label definition.
    fn label(&self, lowerer: &mut Lowerer, node: &SyntaxNode) -> Option<Item> {
        lowerer.native_label(node)
    }

    /// The name an assignment (`name = value`) defines.
    fn assigned_name(&self, lowerer: &mut Lowerer, text: &str) -> String {
        lowerer.native_assigned_name(text)
    }

    /// The name a reference in an expression stands for, if this dialect says (else the native
    /// scoping applies).
    fn reference(&self, _lowerer: &mut Lowerer, _text: &str) -> Option<String> {
        None
    }

    /// A function the program defined, as the text to put in its place.
    fn function_text(&self, _lowerer: &Lowerer, _name: &str, _args: &[String]) -> Option<String> {
        None
    }

    /// `(size, size with extensions)` of the struct `key`.
    fn struct_sizes(&self, _lowerer: &Lowerer, _key: &str) -> Option<(i64, i64)> {
        None
    }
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

    fn begin(&self, lowerer: &mut Lowerer) {
        lowerer.asar_begin();
    }

    fn finish(&self, lowerer: &mut Lowerer) {
        lowerer.asar_finish();
    }

    fn label(&self, lowerer: &mut Lowerer, node: &SyntaxNode) -> Option<Item> {
        lowerer.asar_label(node)
    }

    fn assigned_name(&self, lowerer: &mut Lowerer, text: &str) -> String {
        lowerer.asar_define_label(text, false, false)
    }

    fn reference(&self, lowerer: &mut Lowerer, text: &str) -> Option<String> {
        Some(lowerer.asar_ref(text))
    }

    fn function_text(&self, lowerer: &Lowerer, name: &str, args: &[String]) -> Option<String> {
        lowerer.asar_function_text(name, args)
    }

    fn struct_sizes(&self, lowerer: &Lowerer, key: &str) -> Option<(i64, i64)> {
        lowerer.asar_struct_sizes(key)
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
