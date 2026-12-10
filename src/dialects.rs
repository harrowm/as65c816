//! The assembler languages this program reads. Everything after lowering (passes, layout, linking,
//! output) works on the same items whatever language the text was in; a dialect only decides how
//! text is read and which directives lower to what. Code that has to behave differently for a
//! dialect asks the `Dialect` a question (`is_asar`, `starts_at_bank_origin`) rather than testing a
//! flag, so a new dialect means a new variant and the questions it answers differently.

use crate::expr::{BinOp, UnOp};
use crate::syntax::SyntaxKind;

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

    /// asar's `!defines` exist from the start (`!assembler`, `-D name=text`).
    pub fn has_text_defines(self) -> bool {
        self == Dialect::Asar
    }

    /// Names follow asar's rules: `.sub` labels, `?macro` labels, namespaces, `a.b.c` members.
    pub fn has_namespaced_names(self) -> bool {
        self == Dialect::Asar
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

/// Which family a directive belongs to. A dialect switches families on, and a directive of a family
/// that is off is refused with a message that says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectiveGroup {
    /// ca65's: segments, scopes, data, linking, CPUs, messages. On everywhere.
    Base,
    /// This assembler's own additions to ca65: `.arch`, `.assume`, `.test`, `.expect`.
    Ours,
    /// Patching a ROM, from asar and the SNES: free space, `.pushpc`, `.base`, the memory maps,
    /// `.fillbyte`/`.padbyte`, namespaces, `.warnings`/`.check`/`.optimize`.
    Rom,
}

impl DirectiveGroup {
    /// What the group is called in a message.
    pub fn describe(self) -> &'static str {
        match self {
            DirectiveGroup::Base => "ca65",
            DirectiveGroup::Ours => "this assembler's",
            DirectiveGroup::Rom => "ROM-patching",
        }
    }
}

/// Every directive and its family (spelled with the dot, in lower case).
pub const DIRECTIVES: &[(&str, DirectiveGroup)] = &[
    (".arch", DirectiveGroup::Ours),
    (".assume", DirectiveGroup::Ours),
    (".test", DirectiveGroup::Ours),
    (".endtest", DirectiveGroup::Ours),
    (".expect", DirectiveGroup::Ours),
    (".base", DirectiveGroup::Rom),
    (".pad", DirectiveGroup::Rom),
    (".skip", DirectiveGroup::Rom),
    (".freespace", DirectiveGroup::Rom),
    (".freecode", DirectiveGroup::Rom),
    (".freedata", DirectiveGroup::Rom),
    (".freespacebyte", DirectiveGroup::Rom),
    (".prot", DirectiveGroup::Rom),
    (".autoclean", DirectiveGroup::Rom),
    (".autoclean_jml", DirectiveGroup::Rom),
    (".autoclean_jsl", DirectiveGroup::Rom),
    (".autoclean_dl", DirectiveGroup::Rom),
    (".pushpc", DirectiveGroup::Rom),
    (".pullpc", DirectiveGroup::Rom),
    (".pushbase", DirectiveGroup::Rom),
    (".pullbase", DirectiveGroup::Rom),
    (".warnings", DirectiveGroup::Rom),
    (".check", DirectiveGroup::Rom),
    (".asar", DirectiveGroup::Rom),
    (".optimize", DirectiveGroup::Rom),
    (".warn", DirectiveGroup::Rom),
    (".print", DirectiveGroup::Rom),
    (".namespace", DirectiveGroup::Rom),
    (".pushns", DirectiveGroup::Rom),
    (".pullns", DirectiveGroup::Rom),
    (".lorom", DirectiveGroup::Rom),
    (".hirom", DirectiveGroup::Rom),
    (".exlorom", DirectiveGroup::Rom),
    (".exhirom", DirectiveGroup::Rom),
    (".sfxrom", DirectiveGroup::Rom),
    (".norom", DirectiveGroup::Rom),
    (".fastrom", DirectiveGroup::Rom),
    (".sa1rom", DirectiveGroup::Rom),
    (".fullsa1rom", DirectiveGroup::Rom),
    (".fill", DirectiveGroup::Rom),
    (".fillbyte", DirectiveGroup::Rom),
    (".fillword", DirectiveGroup::Rom),
    (".filllong", DirectiveGroup::Rom),
    (".filldword", DirectiveGroup::Rom),
    (".padbyte", DirectiveGroup::Rom),
    (".padword", DirectiveGroup::Rom),
    (".padlong", DirectiveGroup::Rom),
    (".paddword", DirectiveGroup::Rom),
    (".org", DirectiveGroup::Base),
    (".include", DirectiveGroup::Base),
    (".segment", DirectiveGroup::Base),
    (".error", DirectiveGroup::Base),
    (".scope", DirectiveGroup::Base),
    (".proc", DirectiveGroup::Base),
    (".endscope", DirectiveGroup::Base),
    (".endproc", DirectiveGroup::Base),
    (".assert", DirectiveGroup::Base),
    (".a8", DirectiveGroup::Base),
    (".a16", DirectiveGroup::Base),
    (".i8", DirectiveGroup::Base),
    (".i16", DirectiveGroup::Base),
    (".p02", DirectiveGroup::Base),
    (".pc02", DirectiveGroup::Base),
    (".p816", DirectiveGroup::Base),
    (".reloc", DirectiveGroup::Base),
    (".zeropage", DirectiveGroup::Base),
    (".code", DirectiveGroup::Base),
    (".data", DirectiveGroup::Base),
    (".rodata", DirectiveGroup::Base),
    (".bss", DirectiveGroup::Base),
    (".setcpu", DirectiveGroup::Base),
    (".asciiz", DirectiveGroup::Base),
    (".dbyt", DirectiveGroup::Base),
    (".lobytes", DirectiveGroup::Base),
    (".hibytes", DirectiveGroup::Base),
    (".bankbytes", DirectiveGroup::Base),
    (".pushcpu", DirectiveGroup::Base),
    (".popcpu", DirectiveGroup::Base),
    (".pushseg", DirectiveGroup::Base),
    (".popseg", DirectiveGroup::Base),
    (".psc02", DirectiveGroup::Base),
    (".p02x", DirectiveGroup::Base),
    (".p4510", DirectiveGroup::Base),
    (".p45gs02", DirectiveGroup::Base),
    (".p6280", DirectiveGroup::Base),
    (".pce02", DirectiveGroup::Base),
    (".pdtv", DirectiveGroup::Base),
    (".pm740", DirectiveGroup::Base),
    (".psweet16", DirectiveGroup::Base),
    (".pwc02", DirectiveGroup::Base),
    (".case", DirectiveGroup::Base),
    (".tag", DirectiveGroup::Base),
    (".macpack", DirectiveGroup::Base),
    (".end", DirectiveGroup::Base),
    (".charmap", DirectiveGroup::Base),
    (".pushcharmap", DirectiveGroup::Base),
    (".popcharmap", DirectiveGroup::Base),
    (".delmacro", DirectiveGroup::Base),
    (".out", DirectiveGroup::Base),
    (".warning", DirectiveGroup::Base),
    (".fatal", DirectiveGroup::Base),
    (".list", DirectiveGroup::Base),
    (".listbytes", DirectiveGroup::Base),
    (".pagelen", DirectiveGroup::Base),
    (".pagelength", DirectiveGroup::Base),
    (".debuginfo", DirectiveGroup::Base),
    (".autoimport", DirectiveGroup::Base),
    (".fileopt", DirectiveGroup::Base),
    (".fopt", DirectiveGroup::Base),
    (".forceimport", DirectiveGroup::Base),
    (".localchar", DirectiveGroup::Base),
    (".condes", DirectiveGroup::Base),
    (".constructor", DirectiveGroup::Base),
    (".destructor", DirectiveGroup::Base),
    (".interruptor", DirectiveGroup::Base),
    (".referto", DirectiveGroup::Base),
    (".refto", DirectiveGroup::Base),
    (".smart", DirectiveGroup::Base),
    (".ds", DirectiveGroup::Base),
    (".space", DirectiveGroup::Base),
    (".res", DirectiveGroup::Base),
    (".align", DirectiveGroup::Base),
    (".incbin", DirectiveGroup::Base),
    (".db", DirectiveGroup::Base),
    (".byte", DirectiveGroup::Base),
    (".dw", DirectiveGroup::Base),
    (".word", DirectiveGroup::Base),
    (".dl", DirectiveGroup::Base),
    (".long", DirectiveGroup::Base),
    (".dd", DirectiveGroup::Base),
    (".faraddr", DirectiveGroup::Base),
    (".export", DirectiveGroup::Base),
    (".exportzp", DirectiveGroup::Base),
    (".import", DirectiveGroup::Base),
    (".importzp", DirectiveGroup::Base),
    (".global", DirectiveGroup::Base),
    (".globalzp", DirectiveGroup::Base),
    (".define", DirectiveGroup::Base),
];

/// The family of a directive, or `None` for a name that is not one (a macro, say).
pub fn directive_group(name: &str) -> Option<DirectiveGroup> {
    DIRECTIVES
        .iter()
        .find(|(directive, _)| *directive == name)
        .map(|&(_, group)| group)
}

impl Dialect {
    /// The directive families this dialect reads. (`Options::rom_directives` adds `Rom` to a
    /// native program.)
    pub fn directive_groups(self) -> &'static [DirectiveGroup] {
        match self {
            Dialect::Native => &[DirectiveGroup::Base, DirectiveGroup::Ours],
            Dialect::Ca65 => &[DirectiveGroup::Base],
            Dialect::Wla => &[DirectiveGroup::Base],
            Dialect::Asar => &[
                DirectiveGroup::Base,
                DirectiveGroup::Ours,
                DirectiveGroup::Rom,
            ],
        }
    }
}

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
                },
                placement: Placement {
                    patch_rom: false,
                    labels_split_bank: false,
                    loose_code_is_free: false,
                    late_conditionals: false,
                    default_origin: 0,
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
                },
                placement: Placement {
                    patch_rom: false,
                    labels_split_bank: true,
                    loose_code_is_free: true,
                    late_conditionals: true,
                    default_origin: 0,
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
                },
                placement: Placement {
                    patch_rom: true,
                    labels_split_bank: false,
                    loose_code_is_free: false,
                    late_conditionals: false,
                    default_origin: 0x8000,
                },
            },
        }
    }
}

/// One binary operator: the token that spells it, what it does, and its level (a higher level
/// binds tighter; all are left-associative).
#[derive(Clone, Copy, Debug)]
pub struct BinaryOp {
    pub token: SyntaxKind,
    pub op: BinOp,
    pub level: u8,
}

/// What a prefix operator does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prefix {
    Op(UnOp),
    /// `!e`: 1 when `e` is 0.
    LogicalNot,
}

/// The operators of a dialect's expressions as data: the parser reads the precedence from it and
/// the lowerer the meaning, so a language that spells `^` as power or `#` as modulo (WLA-DX) is a
/// table, not a branch.
#[derive(Clone, Copy, Debug)]
pub struct ExprRules {
    pub binary: &'static [BinaryOp],
    pub prefix: &'static [(SyntaxKind, Prefix)],
}

impl ExprRules {
    /// The operator a token spells in an infix position, if it is one.
    pub fn binary_op(&self, token: SyntaxKind) -> Option<BinaryOp> {
        self.binary.iter().find(|b| b.token == token).copied()
    }

    /// What a token means in a prefix position, if it is an operator there.
    pub fn prefix_op(&self, token: SyntaxKind) -> Option<Prefix> {
        self.prefix
            .iter()
            .find(|(t, _)| *t == token)
            .map(|&(_, p)| p)
    }
}

const fn bin(token: SyntaxKind, op: BinOp, level: u8) -> BinaryOp {
    BinaryOp { token, op, level }
}

/// ca65's: `+ - |` bind looser than `* / % & ^ << >>`, and comparisons looser still.
static CA65_BINARY: &[BinaryOp] = &[
    bin(SyntaxKind::OrOr, BinOp::LOr, 1),
    bin(SyntaxKind::AndAnd, BinOp::LAnd, 2),
    bin(SyntaxKind::Eq, BinOp::Eq, 3),
    bin(SyntaxKind::EqEq, BinOp::Eq, 3),
    bin(SyntaxKind::NotEq, BinOp::Ne, 3),
    bin(SyntaxKind::Lt, BinOp::Lt, 3),
    bin(SyntaxKind::Gt, BinOp::Gt, 3),
    bin(SyntaxKind::LtEq, BinOp::Le, 3),
    bin(SyntaxKind::GtEq, BinOp::Ge, 3),
    bin(SyntaxKind::Plus, BinOp::Add, 4),
    bin(SyntaxKind::Minus, BinOp::Sub, 4),
    bin(SyntaxKind::Pipe, BinOp::Or, 4),
    bin(SyntaxKind::Star, BinOp::Mul, 5),
    bin(SyntaxKind::Slash, BinOp::Div, 5),
    bin(SyntaxKind::Percent, BinOp::Mod, 5),
    bin(SyntaxKind::Amp, BinOp::And, 5),
    bin(SyntaxKind::Caret, BinOp::Xor, 5),
    bin(SyntaxKind::Shl, BinOp::Shl, 5),
    bin(SyntaxKind::Shr, BinOp::Shr, 5),
    bin(SyntaxKind::StarStar, BinOp::Pow, 6),
];

/// asar's: C-like levels.
static ASAR_BINARY: &[BinaryOp] = &[
    bin(SyntaxKind::OrOr, BinOp::LOr, 1),
    bin(SyntaxKind::AndAnd, BinOp::LAnd, 2),
    bin(SyntaxKind::Eq, BinOp::Eq, 3),
    bin(SyntaxKind::EqEq, BinOp::Eq, 3),
    bin(SyntaxKind::NotEq, BinOp::Ne, 3),
    bin(SyntaxKind::Lt, BinOp::Lt, 3),
    bin(SyntaxKind::Gt, BinOp::Gt, 3),
    bin(SyntaxKind::LtEq, BinOp::Le, 3),
    bin(SyntaxKind::GtEq, BinOp::Ge, 3),
    bin(SyntaxKind::Pipe, BinOp::Or, 4),
    bin(SyntaxKind::Caret, BinOp::Xor, 5),
    bin(SyntaxKind::Amp, BinOp::And, 6),
    bin(SyntaxKind::Shl, BinOp::Shl, 7),
    bin(SyntaxKind::Shr, BinOp::Shr, 7),
    bin(SyntaxKind::Plus, BinOp::Add, 8),
    bin(SyntaxKind::Minus, BinOp::Sub, 8),
    bin(SyntaxKind::Star, BinOp::Mul, 9),
    bin(SyntaxKind::Slash, BinOp::Div, 9),
    bin(SyntaxKind::Percent, BinOp::Mod, 9),
    bin(SyntaxKind::StarStar, BinOp::Pow, 10),
];

/// WLA-DX's (its manual's table): `^` is a power and `#` a modulo, both with `* /`; `~` is xor.
/// Shifts bind looser than `+ -`, then relational, equality, `&`, `~`, `|`, `&&`, `||`.
static WLA_BINARY: &[BinaryOp] = &[
    bin(SyntaxKind::OrOr, BinOp::LOr, 1),
    bin(SyntaxKind::AndAnd, BinOp::LAnd, 2),
    bin(SyntaxKind::Pipe, BinOp::Or, 3),
    bin(SyntaxKind::Tilde, BinOp::Xor, 4),
    bin(SyntaxKind::Amp, BinOp::And, 5),
    bin(SyntaxKind::EqEq, BinOp::Eq, 6),
    bin(SyntaxKind::NotEq, BinOp::Ne, 6),
    bin(SyntaxKind::Lt, BinOp::Lt, 7),
    bin(SyntaxKind::Gt, BinOp::Gt, 7),
    bin(SyntaxKind::LtEq, BinOp::Le, 7),
    bin(SyntaxKind::GtEq, BinOp::Ge, 7),
    bin(SyntaxKind::Shl, BinOp::Shl, 8),
    bin(SyntaxKind::Shr, BinOp::Shr, 8),
    bin(SyntaxKind::Plus, BinOp::Add, 9),
    bin(SyntaxKind::Minus, BinOp::Sub, 9),
    bin(SyntaxKind::Star, BinOp::Mul, 10),
    bin(SyntaxKind::Slash, BinOp::Div, 10),
    bin(SyntaxKind::Hash, BinOp::Mod, 10),
    bin(SyntaxKind::Caret, BinOp::Pow, 10),
];

static CA65_PREFIX: &[(SyntaxKind, Prefix)] = &[
    (SyntaxKind::Minus, Prefix::Op(UnOp::Neg)),
    (SyntaxKind::Plus, Prefix::Op(UnOp::Plus)),
    (SyntaxKind::Tilde, Prefix::Op(UnOp::Not)),
    (SyntaxKind::Lt, Prefix::Op(UnOp::Low)),
    (SyntaxKind::Gt, Prefix::Op(UnOp::High)),
    (SyntaxKind::Caret, Prefix::Op(UnOp::Bank)),
    (SyntaxKind::Bang, Prefix::LogicalNot),
];

/// asar's: ca65's, and `:label` is the bank of the label.
static ASAR_PREFIX: &[(SyntaxKind, Prefix)] = &[
    (SyntaxKind::Minus, Prefix::Op(UnOp::Neg)),
    (SyntaxKind::Plus, Prefix::Op(UnOp::Plus)),
    (SyntaxKind::Tilde, Prefix::Op(UnOp::Not)),
    (SyntaxKind::Lt, Prefix::Op(UnOp::Low)),
    (SyntaxKind::Gt, Prefix::Op(UnOp::High)),
    (SyntaxKind::Caret, Prefix::Op(UnOp::Bank)),
    (SyntaxKind::Bang, Prefix::LogicalNot),
    (SyntaxKind::Colon, Prefix::Op(UnOp::Bank)),
];

/// WLA-DX's: `<` low byte, `>` high byte, `:` bank; `~` is not, and `^` is only a power.
static WLA_PREFIX: &[(SyntaxKind, Prefix)] = &[
    (SyntaxKind::Minus, Prefix::Op(UnOp::Neg)),
    (SyntaxKind::Plus, Prefix::Op(UnOp::Plus)),
    (SyntaxKind::Tilde, Prefix::Op(UnOp::Not)),
    (SyntaxKind::Lt, Prefix::Op(UnOp::Low)),
    (SyntaxKind::Gt, Prefix::Op(UnOp::High)),
    (SyntaxKind::Colon, Prefix::Op(UnOp::Bank)),
    (SyntaxKind::Bang, Prefix::LogicalNot),
];

impl Dialect {
    /// The operators of this dialect's expressions.
    pub fn expr_rules(self) -> ExprRules {
        match self {
            Dialect::Native | Dialect::Ca65 => ExprRules {
                binary: CA65_BINARY,
                prefix: CA65_PREFIX,
            },
            Dialect::Asar => ExprRules {
                binary: ASAR_BINARY,
                prefix: ASAR_PREFIX,
            },
            Dialect::Wla => ExprRules {
                binary: WLA_BINARY,
                prefix: WLA_PREFIX,
            },
        }
    }
}
