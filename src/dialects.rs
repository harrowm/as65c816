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

    /// asar's `!defines` exist from the start (`!assembler`, `-D name=text`).
    pub fn has_text_defines(self) -> bool {
        self == Dialect::Asar
    }

    /// Names follow asar's rules: `.sub` labels, `?macro` labels, namespaces, `a.b.c` members.
    pub fn has_asar_name_scoping(self) -> bool {
        self == Dialect::Asar
    }

    /// ca65's macros: a call may leave out its last arguments, `@local` in an argument is the
    /// caller's, `.paramcount`, and `.define`d names and ca65's functions expand inside bodies.
    pub fn has_ca65_macro_rules(self) -> bool {
        self == Dialect::Native
    }

    /// The text put in front of a directive when one is written out in source (`.db`): ca65 has a
    /// dot, asar none.
    pub fn directive_prefix(self) -> &'static str {
        match self {
            Dialect::Native => ".",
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
    pub fn has_asar_functions(self) -> bool {
        self == Dialect::Asar
    }

    /// Native rules for floating point in an expression (`sin`, `pi`; results cut toward zero
    /// unless a whole number give or take rounding), in place of asar's.
    pub fn has_ca65_float_math(self) -> bool {
        self == Dialect::Native
    }

    /// The differences in how a line is read into a syntax tree.
    pub fn parser_rules(self) -> ParserRules {
        let asar = self == Dialect::Asar;
        ParserRules {
            anonymous_labels: asar,
            sub_labels: asar,
            bare_directives: asar,
            hash_labels: asar,
            colonless_labels: !asar,
            any_name_calls: asar,
            bank_prefix: asar,
            ca65_precedence: !asar,
        }
    }
}

/// How a dialect's text is read into a syntax tree: the parser asks these, one at a time, where
/// the languages differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    /// `:label` in an operand is the bank of the label.
    pub bank_prefix: bool,
    /// ca65's operator levels (`+ - |` looser than `* / & ^`), not asar's C-like ones.
    pub ca65_precedence: bool,
}
