//! Which directives exist and which family each belongs to (ca65's, ours, ROM patching), and which
//! families a dialect reads.

use super::Dialect;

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
    (".require", DirectiveGroup::Ours),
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
            Dialect::Wla | Dialect::Merlin => &[DirectiveGroup::Base],
            Dialect::Asar => &[
                DirectiveGroup::Base,
                DirectiveGroup::Ours,
                DirectiveGroup::Rom,
            ],
        }
    }
}
