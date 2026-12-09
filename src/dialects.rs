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

    /// The `dotless` spelling of directives is on offer (native syntax only).
    pub fn has_dotless_spelling(self) -> bool {
        self == Dialect::Native
    }

    /// The program is patched into an existing ROM file through its memory map, with free space
    /// and bank checks, rather than laid out as an image or an object.
    pub fn patches_rom(self) -> bool {
        self == Dialect::Asar
    }

    /// The assembler works out the M and X widths from the flow of the program. (Where it does
    /// not, an immediate is as wide as it is written: see `sizes_by_spelling`.)
    pub fn tracks_register_widths(self) -> bool {
        self == Dialect::Native
    }

    /// How an operand is sized follows how it is written: `$12` is a byte and `$0012` a word, a
    /// name is a word or more, and an immediate is as wide as its digits, whatever M and X say.
    pub fn sizes_by_spelling(self) -> bool {
        self == Dialect::Asar
    }

    /// A value too big for its field is an error (otherwise its low bytes are kept, with a
    /// warning).
    pub fn errors_on_oversize_values(self) -> bool {
        self == Dialect::Native
    }

    /// `per $1234` takes the number as the operand itself, not as a place to go to.
    pub fn per_takes_a_number_as_the_operand(self) -> bool {
        self == Dialect::Asar
    }
}
