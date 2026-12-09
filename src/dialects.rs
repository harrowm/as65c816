//! The assembler languages this program reads. Everything after lowering (passes, layout, linking,
//! output) works on the same items whatever language the text was in; a dialect only decides how
//! text is read and which directives lower to what. Code that has to behave differently for a
//! dialect asks the `Dialect` a question (`is_asar`, `starts_at_bank_origin`) rather than testing a
//! flag, so a new dialect means a new variant and the questions it answers differently.

/// The language a source file is written in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Dialect {
    /// This assembler's own syntax, a superset of ca65's (dotted or dotless directives).
    #[default]
    Native,
    /// asar's: labels need their colon, directives have no dot, `!defines`, free space, patching.
    Asar,
}

impl Dialect {
    /// Read as asar reads (the source is patched into a ROM, with its own text pre-processing).
    pub fn is_asar(self) -> bool {
        self == Dialect::Asar
    }

    /// Where an address counts from before any `org`: asar's ROM starts at bank 0 `$8000`, an
    /// object or flat image at 0.
    pub fn default_origin(self) -> u32 {
        match self {
            Dialect::Native => 0,
            Dialect::Asar => 0x8000,
        }
    }
}
