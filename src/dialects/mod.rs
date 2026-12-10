//! The assembler languages this program reads. Everything after lowering (passes, layout, linking,
//! output) works on the same items whatever language the text was in; a dialect only decides how
//! text is read and which directives lower to what. Code that has to behave differently for a
//! dialect asks the `Dialect` a question (`is_asar`, `starts_at_bank_origin`) rather than testing a
//! flag, so a new dialect means a new variant and the questions it answers differently.

/// The language a source file is written in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Dialect {
    /// This assembler's own syntax: ca65's plus our additions (dotless directives, `.assume`,
    /// `.test`, `struct`/`repeat` spellings).
    #[default]
    Native,
    /// Strictly ca65's: dotted directives only, and none of our additions.
    Ca65,
    /// WLA-DX's (the 65816 assembler `wla-65816`). Being built: see `plan_wla.md`.
    Wla,
    /// asar's: labels need their colon, directives have no dot, `!defines`, free space, patching.
    Asar,
}

impl std::str::FromStr for Dialect {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        match name.to_ascii_lowercase().as_str() {
            "native" => Ok(Dialect::Native),
            "ca65" => Ok(Dialect::Ca65),
            "asar" => Ok(Dialect::Asar),
            "wla" | "wla-dx" => Ok(Dialect::Wla),
            _ => Err(format!(
                "`{name}` is not a dialect: native, ca65, asar or wla"
            )),
        }
    }
}

impl Dialect {
    /// Read as asar reads (the source is patched into a ROM, with its own text pre-processing).
    pub fn is_asar(self) -> bool {
        self == Dialect::Asar
    }

    /// The `dotless` spelling of directives is on offer (native syntax only).
    pub fn has_dotless_spelling(self) -> bool {
        self == Dialect::Native
    }

    /// Read as ca65 reads, with the ca65 rules for macros, scopes and expressions (the native
    /// syntax and strict ca65, not asar).
    pub fn shares_native_semantics(self) -> bool {
        self != Dialect::Asar
    }

    /// ca65's macros: a call may leave out its last arguments, `@local` in an argument is the
    /// caller's, `.paramcount`, and `.define`d names and ca65's functions expand inside bodies.
    pub fn has_native_macro_rules(self) -> bool {
        self.shares_native_semantics()
    }

    /// The text put in front of a directive when one is written out in source (`.db`): ca65 has a
    /// dot, asar none.
    pub fn directive_prefix(self) -> &'static str {
        match self {
            Dialect::Native | Dialect::Ca65 | Dialect::Wla => ".",
            Dialect::Asar => "",
        }
    }

    /// asar's pseudo-opcodes: `inx #3` is three `inx`, `asl #2`, and the long branches.
    pub fn has_pseudo_opcodes(self) -> bool {
        self == Dialect::Asar
    }

    /// A string in data takes the width of the data, and goes through a `table` (`'a' = $01`).
    pub fn strings_have_widths_and_tables(self) -> bool {
        self == Dialect::Asar
    }

    /// `ifdef` / `if defined(...)` also see the text defines.
    pub fn ifdef_sees_text_defines(self) -> bool {
        self == Dialect::Asar
    }

    /// asar's functions that read files and the ROM (`filesize()`, `read1()`, `readfile1()` ...).
    pub fn has_rom_functions(self) -> bool {
        self == Dialect::Asar
    }

    /// Native rules for floating point in an expression (`sin`, `pi`; results cut toward zero
    /// unless a whole number give or take rounding), in place of asar's.
    pub fn has_native_float_math(self) -> bool {
        self.shares_native_semantics()
    }

    /// The differences in how a line is read into a syntax tree.
    pub fn parser_rules(self) -> ParserRules {
        let asar = self == Dialect::Asar;
        ParserRules {
            anonymous_labels: asar || self == Dialect::Wla,
            sub_labels: asar,
            bare_directives: asar,
            hash_labels: asar,
            colonless_labels: !asar,
            any_name_calls: asar,
            size_prefixes: self != Dialect::Wla,
            expr: self.expr_rules(),
        }
    }
}

/// How a dialect's text is read into a syntax tree: the parser asks these, one at a time, where
/// the languages differ.
#[derive(Clone, Copy, Debug)]
pub struct ParserRules {
    /// `+`, `--` alone on a line are anonymous labels, and `+`/`-` runs in an operand name them.
    pub anonymous_labels: bool,
    /// `.sub` and `..deeper` labels, and `a.b.c` as one name.
    pub sub_labels: bool,
    /// Directives written without a dot (`org`, `namespace`, `global`...).
    pub bare_directives: bool,
    /// `#name:` labels.
    pub hash_labels: bool,
    /// A name at the start of a line, with no colon, is a label (and `name = v` is an assignment
    /// wherever it is).
    pub colonless_labels: bool,
    /// Any name followed by `(` in an expression is a call (asar's user functions).
    pub any_name_calls: bool,
    /// A `<`, `>` or `!` in front of an operand forces its size (direct page, long, absolute); in
    /// WLA-DX they are the low byte, high byte and `not` of an expression.
    pub size_prefixes: bool,
    /// The operators of expressions: which there are, how tightly they bind and what they mean.
    pub expr: ExprRules,
}

mod directives;
mod expr_rules;
mod profile;

pub use directives::{DIRECTIVES, DirectiveGroup, directive_group};
pub use expr_rules::{BinaryOp, ExprRules, Prefix};
pub use profile::{Operands, Placement, Profile, Sizing};
