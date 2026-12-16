//! What the back end does differently for a dialect: the `Profile`, grouped by concern.

use super::Dialect;

/// How the back end sizes operands and values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sizing {
    /// The M and X widths are worked out from the flow of the program. (Where they are not, an
    /// immediate is as wide as it is written: see `size_by_spelling`.)
    pub track_widths: bool,
    /// `rep`, `sep` and the width directives are followed in the order written, as ca65's smart mode
    /// does, instead of by the flow of the program.
    pub linear_widths: bool,
    /// How an operand is sized follows how it is written: `$12` is a byte and `$0012` a word, a name
    /// is a word or more, and an immediate is as wide as its digits, whatever M and X say.
    pub size_by_spelling: bool,
    /// `.b` and `.w` on an immediate say how wide it is (`adc.w #1` is 16 bits whatever M says).
    pub suffix_sets_immediate: bool,
    /// A value too big for its field is an error (otherwise its low bytes are kept, with a warning).
    pub oversize_is_error: bool,
    /// A data value with a name in it (an address the linker would cut to the width) is cut to
    /// the width of the data without an error; a bare number that does not fit is still one.
    pub named_data_wraps: bool,
}

/// How the back end reads an operand that is a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Operands {
    /// `per $1234` takes the number as the operand itself, not as a place to go to.
    pub per_literal_is_operand: bool,
    /// A branch (`bra`, `beq`, `brl`, `per`) to a number with no name in it takes the number as the
    /// displacement itself (`bra 5` is `80 05`), not as an address.
    pub literal_branch_is_displacement: bool,
    /// A negative address as an operand is its two's complement in the width of the operand
    /// (`lda -2` is `A5 FE`, `lda.w -2` is `AD FE FF`), not an error.
    pub negative_addresses_wrap: bool,
    /// An address past 24 bits keeps its low 24 bits (asar, WLA-DX); elsewhere it is an error.
    pub big_addresses_wrap: bool,
}

/// Where code and labels go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    /// The program is patched into an existing ROM file through its memory map, with free space and
    /// bank checks, rather than laid out as an image or an object.
    pub patch_rom: bool,
    /// A label is its 16-bit address in the slot, with its bank kept apart (`:label`): arithmetic on
    /// it never reaches the bank, and a 24-bit field that holds one gets the bank added on.
    pub labels_split_bank: bool,
    /// Code with no `.ORG` or `.BANK` in front of it (the start of the program, or after the end
    /// of a free section) is a free section of its own, placed in order, not an error.
    pub loose_code_is_free: bool,
    /// An `.if` that depends on an address (not known while reading) is decided by the assembler
    /// on each pass, instead of being an error.
    pub late_conditionals: bool,
    /// Where an address counts from before any `org`.
    pub default_origin: u32,
    /// The bytes of the program go into the image one after another, whatever `org` says: `org`
    /// changes the addresses the code is assembled for, and not where the bytes are (Merlin).
    pub packed: bool,
}

/// What the back end (passes, widths, layout, output) does differently. A dialect supplies one with
/// [`Dialect::profile`], and `Options::profile` can replace it, so a test or a user can switch one
/// behaviour without taking on a whole dialect. Nothing below the lowerer sees a `Dialect`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    pub sizing: Sizing,
    pub operands: Operands,
    pub placement: Placement,
}

impl Dialect {
    /// The back end's behaviour for this dialect.
    pub fn profile(self) -> Profile {
        match self {
            Dialect::Native | Dialect::Ca65 => Profile {
                sizing: Sizing {
                    track_widths: true,
                    linear_widths: false,
                    size_by_spelling: false,
                    suffix_sets_immediate: false,
                    oversize_is_error: true,
                    named_data_wraps: false,
                },
                operands: Operands {
                    per_literal_is_operand: false,
                    literal_branch_is_displacement: false,
                    negative_addresses_wrap: false,
                    big_addresses_wrap: false,
                },
                placement: Placement {
                    patch_rom: false,
                    labels_split_bank: false,
                    loose_code_is_free: false,
                    late_conditionals: false,
                    default_origin: 0,
                    packed: false,
                },
            },
            Dialect::Merlin => Profile {
                sizing: Sizing {
                    track_widths: false,
                    linear_widths: false,
                    size_by_spelling: false,
                    suffix_sets_immediate: true,
                    oversize_is_error: false,
                    named_data_wraps: true,
                },
                operands: Operands {
                    per_literal_is_operand: false,
                    literal_branch_is_displacement: false,
                    negative_addresses_wrap: true,
                    big_addresses_wrap: false,
                },
                placement: Placement {
                    patch_rom: false,
                    labels_split_bank: false,
                    loose_code_is_free: false,
                    late_conditionals: false,
                    default_origin: 0,
                    packed: true,
                },
            },
            Dialect::Wla => Profile {
                sizing: Sizing {
                    track_widths: true,
                    linear_widths: true,
                    size_by_spelling: false,
                    suffix_sets_immediate: true,
                    oversize_is_error: true,
                    named_data_wraps: true,
                },
                operands: Operands {
                    per_literal_is_operand: false,
                    literal_branch_is_displacement: true,
                    negative_addresses_wrap: true,
                    big_addresses_wrap: true,
                },
                placement: Placement {
                    patch_rom: false,
                    labels_split_bank: true,
                    loose_code_is_free: true,
                    late_conditionals: true,
                    default_origin: 0,
                    packed: false,
                },
            },
            Dialect::Asar => Profile {
                sizing: Sizing {
                    track_widths: false,
                    linear_widths: false,
                    size_by_spelling: true,
                    suffix_sets_immediate: false,
                    oversize_is_error: false,
                    named_data_wraps: false,
                },
                operands: Operands {
                    per_literal_is_operand: true,
                    literal_branch_is_displacement: false,
                    negative_addresses_wrap: false,
                    big_addresses_wrap: true,
                },
                placement: Placement {
                    patch_rom: true,
                    labels_split_bank: false,
                    loose_code_is_free: false,
                    late_conditionals: false,
                    default_origin: 0x8000,
                    packed: false,
                },
            },
        }
    }
}
