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
            _ => Err(format!("`{name}` is not a dialect: native, ca65 or asar")),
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
    pub fn is_ca65_family(self) -> bool {
        self != Dialect::Asar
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
        self.is_ca65_family()
    }

    /// The text put in front of a directive when one is written out in source (`.db`): ca65 has a
    /// dot, asar none.
    pub fn directive_prefix(self) -> &'static str {
        match self {
            Dialect::Native | Dialect::Ca65 => ".",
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
        self.is_ca65_family()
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
            Dialect::Asar => &[
                DirectiveGroup::Base,
                DirectiveGroup::Ours,
                DirectiveGroup::Rom,
            ],
        }
    }
}

/// What the back end (passes, widths, layout, output) does differently. A dialect supplies one with
/// [`Dialect::profile`], and `Options::profile` can replace it, so a test or a user can switch one
/// behaviour without taking on a whole dialect. Nothing below the lowerer sees a `Dialect`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    /// The program is patched into an existing ROM file through its memory map, with free space and
    /// bank checks, rather than laid out as an image or an object.
    pub patch_rom: bool,
    /// The M and X widths are worked out from the flow of the program. (Where they are not, an
    /// immediate is as wide as it is written: see `size_by_spelling`.)
    pub track_widths: bool,
    /// How an operand is sized follows how it is written: `$12` is a byte and `$0012` a word, a name
    /// is a word or more, and an immediate is as wide as its digits, whatever M and X say.
    pub size_by_spelling: bool,
    /// A value too big for its field is an error (otherwise its low bytes are kept, with a warning).
    pub oversize_is_error: bool,
    /// `per $1234` takes the number as the operand itself, not as a place to go to.
    pub per_literal_is_operand: bool,
    /// Where an address counts from before any `org`.
    pub default_origin: u32,
}

impl Dialect {
    /// The back end's behaviour for this dialect.
    pub fn profile(self) -> Profile {
        match self {
            Dialect::Native | Dialect::Ca65 => Profile {
                patch_rom: false,
                track_widths: true,
                size_by_spelling: false,
                oversize_is_error: true,
                per_literal_is_operand: false,
                default_origin: 0,
            },
            Dialect::Asar => Profile {
                patch_rom: true,
                track_widths: false,
                size_by_spelling: true,
                oversize_is_error: false,
                per_literal_is_operand: true,
                default_origin: 0x8000,
            },
        }
    }
}
