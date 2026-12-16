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
    /// WLA-DX's (the 65816 assembler `wla-65816`). See `docs/wla.md`.
    Wla,
    /// asar's: labels need their colon, directives have no dot, `!defines`, free space, patching.
    Asar,
    /// Merlin 32's (Brutal Deluxe): the Apple IIgs assembler. Columns, `:local` labels, `]variables`,
    /// no operator precedence. See `docs/merlin.md`.
    Merlin,
}

impl std::str::FromStr for Dialect {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        match name.to_ascii_lowercase().as_str() {
            "native" => Ok(Dialect::Native),
            "ca65" => Ok(Dialect::Ca65),
            "asar" => Ok(Dialect::Asar),
            "wla" | "wla-dx" => Ok(Dialect::Wla),
            "merlin" | "merlin32" => Ok(Dialect::Merlin),
            _ => Err(format!(
                "`{name}` is not a dialect: native, ca65, asar, wla or merlin"
            )),
        }
    }
}

impl Dialect {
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
            call_names: self.call_names(),
            size_prefixes: !matches!(self, Dialect::Wla | Dialect::Asar),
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
    /// Which names are calls when `any_name_calls` is not set.
    pub call_names: CallNames,
    /// A `<`, `>` or `!` in front of an operand forces its size (direct page, long, absolute); in
    /// WLA-DX they are the low byte, high byte and `not` of an expression.
    pub size_prefixes: bool,
    /// The operators of expressions: which there are, how tightly they bind and what they mean.
    pub expr: ExprRules,
}

mod directives;
mod expr_rules;
mod functions;
mod profile;
mod spelling;

pub use directives::{DIRECTIVES, DirectiveGroup, directive_group};
pub use expr_rules::{BinaryOp, ExprRules, Prefix};
pub use functions::{ASAR_FUNCTIONS, CallNames};
pub use profile::{Operands, Placement, Profile, Sizing};
pub use spelling::WLA_INTERNAL_ONLY;
