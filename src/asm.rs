//! The assembler proper: layout passes and instruction selection.
//!
//! Addresses depend on instruction sizes and sizes depend on addresses (a forward reference may
//! turn out to be direct-page or absolute), so the program is laid out repeatedly. Each
//! instruction has a *floor*, the smallest operand class it may use, and floors only ever go up
//! (direct page, then absolute, then long; `BRA` then `BRL`). Sizes therefore grow
//! monotonically, which guarantees the passes settle. A last pass then emits bytes and reports
//! errors, with every symbol known.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use m65c816_isa::level::CpuLevel;
use m65c816_isa::opcodes::{Mnemonic, Mode, opcode_for};

use crate::arch::{Arch, FieldKind};
use crate::diag::{Diagnostic, DiagnosticSink, Diagnostics, Severity};
use crate::dialects::{Dialect, Profile};
use crate::encode::encode;
use crate::expr::{BinOp, Env, EvalError, Expr};
use crate::layout::Layout;
use crate::lower::{
    Candidate, DataItem, Index, IndirectKind, Instr, Item, LinkKind, Loc, Lowered, MessagePiece,
    Operand, ParseCache, RomItem, SourceFile, Stmt, lower,
};

mod label_banks;
mod late_if;
mod patch;
mod sections;
mod target;
use crate::object::{AddrSize, Ex, Export, Import, Object, Reloc, RelocKind, Section};
use crate::opcodes_ext::Force;
use crate::output::Image;
use crate::rom::Mapper;
use crate::source::SourceLoader;

/// The passes after which we give up on a layout that will not settle.
const MAX_PASSES: usize = 32;
/// How many times the long forms of `bra` are tried short again once the layout has settled.
const SHRINK_ROUNDS: usize = 3;

/// What `pushpc` saves: the address, the `base` shift, and the free space block being filled.
type SavedPc = (i64, i64, Option<(usize, i64)>);

/// What one pass learns about the free space for the next.
#[derive(Clone, Default, PartialEq)]
struct FreeState {
    pos: Vec<i64>,
    len: Vec<usize>,
    rom: Option<Vec<u8>>,
    /// The block each label is in (a label moves with its block, so this does not change).
    label_block: HashMap<String, usize>,
}

/// The settings a pass needs besides the program.
#[derive(Clone)]
struct Config {
    rom: Option<std::rc::Rc<[u8]>>,
    /// asar free space: where the blocks go, how long they were, and the ROM with them claimed.
    free: FreeState,
    cpu: CpuLevel,
    width_hints: bool,
    bank_relative: bool,
    linear_widths: bool,
    wide: bool,
    warn_unused: bool,
    object: bool,
    profile: Profile,
    /// Segments whose bytes stay out of the image (see `Layout::uninitialised`).
    uninitialised: std::rc::Rc<HashSet<String>>,
    /// Where the last pass's sections went (WLA-DX's dialect).
    placed: std::rc::Rc<Vec<crate::placement::Placed>>,
}

/// What to assemble for, by concern: the language of the source, what goes in besides the source,
/// how the result is linked, and which checks are on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Options {
    pub language: Language,
    pub inputs: Inputs,
    pub linking: Linking,
    pub checks: Checks,
}

/// The language the source is written in, and the CPU it is for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Language {
    /// Refuse instructions this CPU does not have.
    pub cpu: CpuLevel,
    /// The language the source is written in (see [`Dialect`]). Default native.
    pub dialect: Dialect,
    /// Replaces the back end's behaviour switches that the dialect would give (see [`Profile`]).
    pub profile: Option<Profile>,
    /// The dotless spelling of the native syntax (see [`crate::dialect`]): `if` and `strlen(s)` as
    /// well as `.if` and `.strlen(s)`. Default on; off makes a reserved word a plain name again.
    pub dotless: bool,
    /// The CPU the code is for until a `.arch` (or asar's `arch`) says otherwise. Default 65816.
    pub arch: Arch,
    /// Native syntax may also use the ROM-patching directives (`.freespace`, `.pushpc`, `.lorom` ...),
    /// which are asar's (see [`crate::dialects::DirectiveGroup::Rom`]). Default off.
    pub rom_directives: bool,
}

/// What goes in besides the source file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Inputs {
    /// Constants defined before the first line is read (`-D NAME=VALUE`).
    pub defines: Vec<(String, i64)>,
    /// asar's `!name` text defines given before the first line (`-D name=text`).
    pub text_defines: Vec<(String, String)>,
    /// The other source files of a program made of several (WLA-DX's object files), after the
    /// entry: read one after the other, each with state of its own, into one layout.
    pub objects: Vec<String>,
    /// asar's dialect patches a ROM: this is the file as it was, for `read1()` and the like.
    pub rom: Option<Vec<u8>>,
    /// WLA-DX: what the program's link file says (libraries' banks and slots, sections that move).
    pub link: Option<crate::wla_link::LinkPlan>,
}

/// How the result is laid out and linked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Linking {
    /// Where named segments (`.segment "CODE"`) go. Without one, `.segment` is an error.
    pub layout: Option<Layout>,
    /// Make a relocatable object ([`Assembly::object`]) instead of an image: each segment is a
    /// section from address 0, and anything that depends on an address not yet known is left for
    /// the linker. Cannot be combined with a layout. Default off.
    pub object: bool,
    /// With `object`: a name that is used but never defined is an import, as with ca65's `-U`
    /// (the linker may know it, as it does `__SEGMENT_LOAD__`). Default off.
    pub auto_import: bool,
    /// A label defined inside a layout segment is an address within the bank the code runs in
    /// (as in ca65, where the linker drops the bank byte): `jsr label` and `lda label` stay
    /// 16-bit even if the label is above $FFFF, instead of becoming `jsl` and a long address.
    /// `f:label`, `lda.l`, `jsl` and `jml` still take all 24 bits. Default off.
    pub bank_relative_labels: bool,
}

/// Which checks and sizing rules are on.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Checks {
    /// Treat the number of digits in a literal as a size: `lda $0012` is absolute and `$000012`
    /// long, even though both fit in a byte. Default on. Turn it off to size by value alone, as
    /// ca65 does.
    pub width_hints: bool,
    /// Follow `rep`, `sep` and `.a8`... in the order they are written, as ca65's smart mode does,
    /// instead of working out the widths on every path into every label (and refusing where they
    /// cannot be known). Default off: the paths are checked.
    pub linear_widths: bool,
    /// Warn about every label that nothing uses (W0043) and every variable that is only written
    /// (W0044), not only the `@local` labels. Default off.
    pub warn_unused: bool,
    /// Every routine starts with 16-bit A, X and Y, and `sep`, `.a8` and `.i8` are errors (E0041),
    /// as if the program began with `.require wide`. Default off.
    pub wide: bool,
}

impl Default for Language {
    fn default() -> Self {
        Language {
            cpu: CpuLevel::W65C816,
            dialect: Dialect::Native,
            profile: None,
            dotless: true,
            arch: Arch::default(),
            rom_directives: false,
        }
    }
}

impl Default for Checks {
    fn default() -> Self {
        Checks {
            width_hints: true,
            linear_widths: false,
            warn_unused: false,
            wide: false,
        }
    }
}

/// One thing the final pass produced: the bytes (if any) a statement placed at an address.
/// A label has no bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListEntry {
    pub(crate) loc: Loc,
    pub address: u32,
    pub bytes: Vec<u8>,
    /// For an instruction: the fewest and the most cycles it takes.
    pub cycles: Option<(u8, u8)>,
}

/// One check at the end of a unit test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expectation {
    /// A register name, or `mem` / `mem16`.
    pub what: String,
    pub address: Option<i64>,
    pub value: i64,
    pub(crate) loc: Loc,
}

/// A unit test (`.test` ... `.endtest`): code run on the CPU model from `start` until it reaches
/// `end`, then checked against its expectations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestCase {
    pub name: String,
    pub start: u32,
    pub end: u32,
    pub expects: Vec<Expectation>,
    /// Does it start with 16-bit A, X and Y?
    pub wide: bool,
    pub(crate) loc: Loc,
}

/// The result of assembling.
#[derive(Clone, Debug)]
pub struct Assembly {
    pub image: Image,
    pub symbols: BTreeMap<String, i64>,
    /// The symbols that are labels (addresses), as opposed to `=` constants.
    pub labels: BTreeSet<String>,
    /// What was assembled where, in source order: for listings.
    pub listing: Vec<ListEntry>,
    /// Every file that was read, indexed by [`crate::diag::FileId`].
    pub files: Vec<SourceFile>,
    /// How many errors were reported. If not 0, `image` is incomplete.
    pub errors: usize,
    /// With [`Options::object`]: what the linker needs (and `image` is empty).
    pub object: Option<Object>,
    /// With [`Options::object`]: each label's section name and offset in it.
    pub label_places: BTreeMap<String, (String, i64)>,
    /// With [`Options::asar`]: the ROM file, patched (`image` is empty).
    pub rom: Option<Vec<u8>>,
    /// The unit tests of the program.
    pub tests: Vec<TestCase>,
}

impl Assembly {
    pub fn succeeded(&self) -> bool {
        self.errors == 0
    }
}

/// How many times to read the program again because a `.if` asked where it is.
const MAX_ROUNDS: usize = 8;

impl Options {
    /// The back end's behaviour: what `profile` says, or else the dialect's own.
    pub fn profile(&self) -> Profile {
        self.language
            .profile
            .unwrap_or_else(|| self.language.dialect.profile())
    }
}

/// Assemble `entry` (and whatever it includes) read through `loader`, reporting to `sink`.
///
/// A `.if` (or `.rept`, ...) that mentions `*` needs the address before the code has been laid
/// out. So the program is read and laid out, the address at each such place is noted, and it is
/// all done again using those, until they stop changing. Only the last round is reported.
pub fn assemble(
    entry: &str,
    loader: &dyn SourceLoader,
    sink: &mut dyn DiagnosticSink,
    options: &Options,
) -> Assembly {
    let mut cache = ParseCache::new(options.language.dialect);
    cache.arch = options.language.arch;
    cache.rom_directives = options.language.rom_directives;
    cache.dotless = options.language.dotless;
    cache.rom = options.inputs.rom.as_deref().map(Into::into);
    cache.text_defines = options.inputs.text_defines.clone();
    cache.auto_import = options.linking.auto_import && options.linking.object;
    cache.plan = options.inputs.link.clone().map(std::rc::Rc::new);
    let mut diagnostics = Diagnostics::new();
    let (mut result, _, settled) = crate::fixpoint::settle(
        HashMap::<usize, i64>::new(),
        MAX_ROUNDS,
        |probes| {
            // (Only the last round is reported: each starts with an empty list.)
            diagnostics = Diagnostics::new();
            let (result, found) =
                assemble_once(entry, loader, &mut diagnostics, options, probes, &mut cache);
            // No addresses to find (reading failed): nothing to go round again for.
            (result, found.unwrap_or_else(|| probes.clone()))
        },
        |probes, found| probes == found,
    );
    if !settled {
        diagnostics.report(Diagnostic::error(
            "E0017",
            "a condition that depends on the current address (`*`) does not settle",
        ));
        result.errors += 1;
    }
    for d in diagnostics.into_vec() {
        sink.report(d);
    }
    result
}

/// One reading and laying out. The second result is the address found at each `*` that was
/// needed while reading (`None` if reading failed, so that there is nothing to go round again for).
fn assemble_once(
    entry: &str,
    loader: &dyn SourceLoader,
    sink: &mut dyn DiagnosticSink,
    options: &Options,
    probes: &HashMap<usize, i64>,
    cache: &mut ParseCache,
) -> (Assembly, Option<HashMap<usize, i64>>) {
    let lowered = lower(
        entry,
        &options.inputs.objects,
        loader,
        sink,
        &options.inputs.defines,
        probes,
        cache,
    );
    lay_out(entry, lowered, sink, options)
}

/// Lay out what was read: the passes, then the output.
fn lay_out(
    entry: &str,
    lowered: Lowered,
    sink: &mut dyn DiagnosticSink,
    options: &Options,
) -> (Assembly, Option<HashMap<usize, i64>>) {
    let mut result = Assembly {
        image: Image::new(),
        symbols: BTreeMap::new(),
        labels: BTreeSet::new(),
        listing: Vec::new(),
        files: lowered.files,
        errors: lowered.errors,
        object: None,
        label_places: BTreeMap::new(),
        rom: None,
        tests: Vec::new(),
    };
    if lowered.errors > 0 {
        return (result, None); // do not pile layout errors on top of syntax errors
    }

    if options.linking.object && options.linking.layout.is_some() {
        sink.report(Diagnostic::error(
            "E0003",
            "an object file is made without a memory layout: give the layout to the linker",
        ));
        result.errors += 1;
        return (result, None);
    }
    let config = Config {
        cpu: options.language.cpu,
        width_hints: options.checks.width_hints,
        bank_relative: options.linking.bank_relative_labels,
        linear_widths: options.checks.linear_widths || options.profile().sizing.linear_widths,
        wide: options.checks.wide,
        warn_unused: options.checks.warn_unused,
        object: options.linking.object,
        profile: options.profile(),
        rom: options.inputs.rom.as_deref().map(Into::into),
        free: FreeState::default(),
        uninitialised: std::rc::Rc::new(
            options
                .linking
                .layout
                .as_ref()
                .map(|l| l.uninitialised.clone())
                .unwrap_or_default(),
        ),
        placed: std::rc::Rc::new(Vec::new()),
    };
    let mut config = config;
    let stmts = lowered.stmts;
    let mut floors = vec![0u8; stmts.len()];
    let mut symbols: HashMap<String, i64> = HashMap::new();
    let layout = options.linking.layout.clone().unwrap_or_default();
    let mut sizes: HashMap<String, i64> = HashMap::new();
    let mut settled = false;
    let mut shrinks = 0;
    let mut tried: Option<usize> = None;
    'rounds: loop {
        for _ in 0..MAX_PASSES {
            let bases = options.linking.layout.as_ref().map(|l| l.bases(&sizes));
            let pass = Pass::run(&stmts, &symbols, &mut floors, config.clone(), false, bases);
            let mut free = FreeState {
                pos: Vec::new(),
                len: pass.free_len.clone(),
                rom: None,
                label_block: pass.label_block.clone(),
            };
            free.len.resize(pass.free_count, 0);
            if pass.profile.placement.patch_rom && pass.free_count + pass.free_events.len() > 0 {
                let original = options.inputs.rom.as_deref().unwrap_or(&[]);
                let plan = crate::freespace::plan(original, &pass.free_events, &free.len);
                free.pos = plan.pos;
                free.rom = Some(plan.rom);
            }
            let free_settled = free == config.free;
            let moved = free.pos != config.free.pos;
            config.free = free;
            let placed = std::rc::Rc::new(pass.sec.plan().unwrap_or_default());
            let placed_settled = placed == config.placed;
            config.placed = placed;
            settled = free_settled
                && placed_settled
                && pass.symbols == symbols
                && !pass.grew
                && pass.sizes == sizes;
            symbols = pass.symbols;
            sizes = pass.sizes;
            if moved {
                // Code that moved may be nearer or farther than it was: sizes start again.
                floors.iter_mut().for_each(|f| *f = 0);
            }
            if settled {
                break;
            }
        }
        if settled {
            // A `bra` that looked too far in an early pass (when the symbols it reads were older than
            // the code before it) keeps its long form, since floors only go up. Now that the symbols
            // are right, try each short again; those that do not fit grow back. Repeat while that
            // helps.
            let long: Vec<usize> = stmts
                .iter()
                .enumerate()
                .filter(|(i, stmt)| {
                    floors[*i] > 0
                        && matches!(&stmt.item, Item::Instr(instr)
                        if instr.mnemonic == Mnemonic::BRA && instr.suffix.is_none())
                })
                .map(|(i, _)| i)
                .collect();
            let helped = tried.is_none_or(|before| long.len() < before);
            if !long.is_empty() && helped && shrinks < SHRINK_ROUNDS {
                shrinks += 1;
                tried = Some(long.len());
                for i in long {
                    floors[i] = 0;
                }
                settled = false;
                continue 'rounds;
            }
        }
        break;
    }
    if !settled {
        sink.report(Diagnostic::error(
            "E0017",
            "the layout does not settle: a symbol depends on the size of the code that uses it",
        ));
        result.errors += 1;
        return (result, None);
    }

    let bases = options.linking.layout.as_ref().map(|l| l.bases(&sizes));
    let mut last = Pass::run(&stmts, &symbols, &mut floors, config, true, bases);
    for problem in layout.check(&last.sizes) {
        sink.report(Diagnostic::error("E0022", problem));
        result.errors += 1;
    }
    for diagnostic in last.diags {
        if diagnostic.severity == Severity::Error {
            result.errors += 1;
        }
        sink.report(diagnostic);
    }
    if last.grew {
        sink.report(Diagnostic::error(
            "E0017",
            "internal error: the final pass changed the layout",
        ));
        result.errors += 1;
    }
    if let Err(problems) = last.sec.plan() {
        for problem in problems {
            sink.report(Diagnostic::error("E0023", problem.to_string()));
            result.errors += 1;
        }
    }
    if last.sec.active() {
        result.rom = Some(last.sec.take_rom());
    }
    result.image = last.image;
    if let Some(mut object) = last.object_out {
        object.name = entry.to_string();
        for (section, index, loc) in last.reloc_sites {
            let file = &result.files[loc.file.0 as usize];
            let (line, _) = file.line_col(loc.range.start().into());
            object.sections[section].relocs[index].at = format!("{}:{line}", file.name);
        }
        for (name, &section) in &last.sec_of_label {
            if let (Some(sec), Some(&offset)) =
                (object.sections.get(section), last.symbols.get(name))
            {
                result
                    .label_places
                    .insert(name.clone(), (sec.name.clone(), offset));
            }
        }
        result.object = Some(object);
    }
    if options.profile().placement.patch_rom {
        result.rom = Some(std::mem::take(&mut last.rom));
    }
    // (The running cycle totals kept at each label are for `cycles()` only.)
    result.symbols = last
        .symbols
        .into_iter()
        .filter(|(name, _)| !name.starts_with('\u{4}'))
        .collect();
    result.labels = last.labels;
    result.listing = last.listing;
    result.tests = last.tests;
    (result, Some(last.probes))
}

/// The name to give a CPU level in "not available on the ..." errors. (The 65C816 has every
/// opcode, so it is never the one that refuses.)
fn cpu_name(level: CpuLevel) -> &'static str {
    if level == CpuLevel::Nmos6502 {
        "NMOS 6502"
    } else {
        "65C02"
    }
}

// ---------------------------------------------------------------------------------------------
// One pass over the program.

struct Pass<'a> {
    cpu: CpuLevel,
    width_hints: bool,
    bank_relative: bool,
    /// Labels defined inside a layout segment (see [`Options::bank_relative_labels`]).
    relocatable: HashSet<String>,
    /// The last pass emits bytes and reports errors; earlier ones tolerate undefined symbols.
    last: bool,
    /// The cycles of the instructions so far: the fewest and the most.
    cyc: (i64, i64),
    /// Labels still waiting for the `rts`, `rtl` or `rti` that ends their routine.
    open_ends: Vec<String>,
    /// The unit tests found (final pass).
    tests: Vec<TestCase>,
    /// `.assume`: the direct page register and the data bank register.
    /// What the accumulator holds, when the code just loaded it with a constant (to check an
    /// `.assume` against a `tcd` or a `pha` / `plb`), and the constant that was just pushed.
    known_a: Option<i64>,
    known_push: Option<i64>,
    known_a8: Option<i64>,
    /// `.require wide` is in force (or the whole program is `wide`).
    require_wide: bool,
    assume_dp: Option<i64>,
    assume_dbr: Option<i64>,
    /// The cycles of the instruction being placed, for its listing row.
    pending_cycles: Option<(u8, u8)>,
    /// asar's `bytes` and `freespaceuse` counters.
    counters: [i64; 2],
    symbols: HashMap<String, i64>,
    defined: HashSet<String>,
    floors: &'a mut Vec<u8>,
    grew: bool,
    diags: Vec<Diagnostic>,
    image: Image,
    pc: i64,
    /// The widths of M and X at each statement, from `widths::analyse`.
    widths: Vec<(bool, bool)>,
    labels: BTreeSet<String>,
    /// Every label of the program, known before the statements are read (for forward ones).
    all_labels: BTreeSet<String>,
    /// For a store, the names stored to later in the same straight run of code (a `stz` that
    /// clears two variables with one two-byte store, then the second one by name, is meant).
    stored_after: HashMap<usize, Vec<String>>,
    listing: Vec<ListEntry>,
    /// Segment bases for this pass, from the sizes found by the last one.
    bases: HashMap<String, i64>,
    /// Was a memory layout given? Without one, segments place themselves.
    has_layout: bool,
    /// Segments whose bytes are not written to the image.
    uninitialised: std::rc::Rc<HashSet<String>>,
    /// Bytes used so far in each segment.
    sizes: HashMap<String, i64>,
    segment: Option<String>,
    /// With no layout, a segment is placed by its own `.org` and starts at 0 (as ca65's do): where
    /// each one has got to, and the one in use.
    absolute_pcs: HashMap<String, i64>,
    absolute: Option<String>,
    /// The address at each `Item::Probe`.
    probes: HashMap<usize, i64>,
    /// Branches and jumps to a label, with the widths known where they were made.
    /// Making an object: the sections (in order of first use), the one in use, and what is known
    /// about names before the code is laid out.
    object: bool,
    /// What the back end does differently for the language that was read.
    profile: Profile,
    /// The least class (0 direct, 1 absolute, 2 long) of an operand with no size given.
    operand_floor: u8,
    /// Banks, slots and sections (WLA-DX's dialect).
    sec: sections::SectionState,
    /// The `.if`s decided on this pass that are open (see `late_if.rs`).
    late: Vec<late_if::Frame>,
    /// The statement being assembled (for the state functions `accu()` and `index()`).
    stmt_index: usize,
    /// The boundary of the last `.align` (WLA-DX's `align()`); 1 before any.
    align_state: i64,
    /// asar's `base`: how far the addresses the program sees are from where the bytes go. And
    /// the positions `pushpc` saved.
    shift: i64,
    pc_stack: Vec<SavedPc>,
    /// asar free space: the block being filled (its number and where its data starts), the
    /// events to carry out on the ROM, and the length of each block.
    free_in: FreeState,
    in_block: Option<(usize, i64)>,
    /// Where the last `prot` ended, so that another one carries on from it.
    prot_end: Option<i64>,
    base_stack: Vec<i64>,
    /// asar: `check bankcross`, and where the code since the last `org` began.
    bank_check: Option<bool>,
    /// asar's optimizer settings: dp (0 none, 1 ram, 2 always), address (0 default, 1 ram, 2
    /// mirrors), the dp base, the bank assumed for code (-1: the one it is in), and whether the
    /// free space block being filled is for code.
    opt_dp: u8,
    /// Warnings switched off (`warnings disable`), by lower-case name.
    warn_off: Vec<String>,
    opt_addr: u8,
    dp_base: i64,
    opt_bank: i64,
    block_code: bool,
    /// Whether the block must fit in a bank, and how many bytes went into one that need not.
    block_banks: bool,
    block_bytes: usize,
    label_block: HashMap<String, usize>,
    region_start: i64,
    /// Where the next byte goes in the image of a dialect that packs its bytes.
    packed_next: i64,
    free_events: Vec<(Mapper, crate::freespace::Event)>,
    free_len: Vec<usize>,
    free_count: usize,
    /// asar's `freespacebyte`.
    free_byte: u8,
    /// asar: the memory map, and the ROM being patched.
    mapper: Mapper,
    /// The ROM file as patched so far (only in the last pass), and as it was.
    rom: Vec<u8>,
    original: std::rc::Rc<[u8]>,
    secs: Vec<Section>,
    cur: usize,
    /// Which section each label is in.
    sec_of_label: HashMap<String, usize>,
    imports: HashMap<String, AddrSize>,
    /// `.export`ed names (and `.global`s this file defines) and the size they were written with.
    export_requests: Vec<(String, AddrSize, Loc)>,
    /// Constants that depend on an address: what they are made of.
    symex: HashMap<String, Ex>,
    object_out: Option<Object>,
    /// Where each relocation came from: (section, index in it, statement).
    reloc_sites: Vec<(usize, usize, Loc)>,
}

/// Why an instruction could not be selected.
enum Fail {
    /// Already reported (an undefined symbol, say).
    Reported,
    Error(&'static str, String),
}

fn fail<T>(code: &'static str, message: impl Into<String>) -> Result<T, Fail> {
    Err(Fail::Error(code, message.into()))
}

/// The instruction chosen for a statement.
struct Chosen {
    mnemonic: Mnemonic,
    mode: Mode,
    operand: i64,
    /// The operand class to remember as this instruction's floor.
    class: u8,
    /// False if the operand used a symbol not yet defined (so the value is a guess).
    known: bool,
}

type ModeList = [(Mode, u8)];

const PLAIN: &ModeList = &[(Mode::Direct, 1), (Mode::Absolute, 2), (Mode::Long, 3)];
const PLAIN_X: &ModeList = &[(Mode::DirectX, 1), (Mode::AbsoluteX, 2), (Mode::LongX, 3)];
const PLAIN_Y: &ModeList = &[(Mode::DirectY, 1), (Mode::AbsoluteY, 2)];
const PLAIN_S: &ModeList = &[(Mode::StackRelative, 1)];
const IND: &ModeList = &[(Mode::DirectIndirect, 1), (Mode::AbsoluteIndirect, 2)];
const IND_X: &ModeList = &[(Mode::DirectXIndirect, 1), (Mode::AbsoluteXIndirect, 2)];
const IND_Y: &ModeList = &[(Mode::DirectIndirectY, 1)];
const IND_S_Y: &ModeList = &[(Mode::StackRelativeIndirectY, 1)];
const LONG: &ModeList = &[
    (Mode::DirectIndirectLong, 1),
    (Mode::AbsoluteIndirectLong, 2),
];
const LONG_Y: &ModeList = &[(Mode::DirectIndirectLongY, 1)];

/// `JMP` has a long form under another name. (`JSR` has `JSL`, but is never turned into it: the
/// routine ends in `RTS`, which would pop two bytes where `JSL` pushed three.)
fn promote(mnemonic: Mnemonic) -> Option<Mnemonic> {
    (mnemonic == Mnemonic::JMP).then_some(Mnemonic::JML)
}

fn has(mnemonic: Mnemonic, mode: Mode) -> bool {
    opcode_for(mnemonic, mode).is_some()
}

impl<'a> Pass<'a> {
    fn run(
        stmts: &[Stmt],
        symbols_in: &HashMap<String, i64>,
        floors: &'a mut Vec<u8>,
        config: Config,
        last: bool,
        bases: Option<HashMap<String, i64>>,
    ) -> Pass<'a> {
        let Config {
            cpu,
            width_hints,
            bank_relative,
            linear_widths,
            wide,
            warn_unused,
            object,
            profile,
            rom,
            free,
            uninitialised,
            placed,
        } = config;
        let mut pass = Pass {
            cpu,
            width_hints,
            bank_relative,
            relocatable: HashSet::new(),
            last,
            counters: [0; 2],
            cyc: (0, 0),
            open_ends: Vec::new(),
            tests: Vec::new(),
            known_a: None,
            known_push: None,
            known_a8: None,
            require_wide: wide,
            assume_dp: None,
            assume_dbr: None,
            pending_cycles: None,
            has_layout: bases.is_some(),
            uninitialised,
            symbols: symbols_in.clone(),
            defined: HashSet::new(),
            floors,
            grew: false,
            diags: Vec::new(),
            image: Image::new(),
            pc: i64::from(profile.placement.default_origin),
            widths: Vec::new(),
            labels: BTreeSet::new(),
            all_labels: BTreeSet::new(),
            stored_after: HashMap::new(),
            listing: Vec::new(),
            bases: bases.unwrap_or_default(),
            sizes: HashMap::new(),
            segment: None,
            absolute_pcs: HashMap::new(),
            absolute: None,
            probes: HashMap::new(),
            object,
            profile,
            shift: 0,
            pc_stack: Vec::new(),
            free_in: free.clone(),
            in_block: None,
            prot_end: None,
            base_stack: Vec::new(),
            bank_check: Some(false),
            opt_dp: 0,
            warn_off: Vec::new(),
            opt_addr: 0,
            dp_base: 0,
            opt_bank: -1,
            block_code: false,
            block_banks: true,
            block_bytes: 0,
            label_block: HashMap::new(),
            region_start: i64::from(profile.placement.default_origin),
            packed_next: 0,
            free_events: Vec::new(),
            free_len: Vec::new(),
            free_count: 0,
            free_byte: 0,
            mapper: Mapper::default(),
            rom: free
                .rom
                .clone()
                .or_else(|| rom.as_ref().map(|r| r.to_vec()))
                .unwrap_or_default(),
            original: rom.unwrap_or_else(|| std::rc::Rc::from(Vec::new())),
            secs: Vec::new(),
            cur: 0,
            sec_of_label: HashMap::new(),
            imports: HashMap::new(),
            export_requests: Vec::new(),
            symex: HashMap::new(),
            object_out: None,
            reloc_sites: Vec::new(),
            operand_floor: 0,
            sec: sections::SectionState::new(placed),
            late: Vec::new(),
            stmt_index: 0,
            align_state: 1,
        };
        pass.all_labels = stmts
            .iter()
            .filter_map(|s| match &s.item {
                Item::Label(name) => Some(name.clone()),
                _ => None,
            })
            .collect();
        pass.stored_after = stores_after(stmts);
        pass.widths = vec![(true, true); stmts.len()];
        if profile.sizing.track_widths {
            let found = crate::widths::analyse(stmts, symbols_in, !linear_widths, cpu, wide);
            pass.widths = found.before;
            if last {
                for (i, code, message) in found.warnings {
                    pass.warning(code, message, stmts[i].loc);
                }
                for (i, code, message) in crate::unused::check(stmts, warn_unused, symbols_in) {
                    pass.warning(code, message, stmts[i].loc);
                }
                for (i, message) in found.forbidden {
                    pass.error("E0041", message, stmts[i].loc);
                }
                for (i, message) in found.errors {
                    // A width declared with `.a8`, `.i16` and so on that differs from the one that
                    // arrives is the programmer's say-so (ca65 takes it without a word), so the
                    // declared one is used and it is a warning. Two paths arriving with different
                    // widths and no declaration is a real ambiguity, so that stays an error.
                    if message.contains("` there says ") {
                        pass.warning("W0040", message, stmts[i].loc);
                    } else {
                        pass.error("E0040", message, stmts[i].loc);
                    }
                }
            }
        }
        if object {
            pass.prescan(stmts);
        }
        for (index, stmt) in stmts.iter().enumerate() {
            pass.stmt_index = index;
            if let Item::Late(part) = &stmt.item {
                pass.late_if(part, stmt.loc);
            } else if !pass.late_skipping() {
                pass.statement(index, stmt);
            }
        }
        pass.end_block();
        pass.leave_segment();
        pass.leave_absolute();
        if last && object {
            pass.finish_object();
        }
        pass
    }

    // --- making an object ---

    /// Before the first statement: which section every label is in, and what is imported and
    /// exported, so that code can refer to them ahead of their definition.
    fn prescan(&mut self, stmts: &[Stmt]) {
        let mut names = vec!["CODE".to_string()];
        let mut current = 0;
        let mut defined: HashSet<&str> = HashSet::new();
        for stmt in stmts {
            match &stmt.item {
                Item::Segment(name) => {
                    current = names.iter().position(|n| n == name).unwrap_or_else(|| {
                        names.push(name.clone());
                        names.len() - 1
                    });
                }
                Item::Label(name) => {
                    self.sec_of_label.insert(name.clone(), current);
                    defined.insert(name);
                }
                Item::Assign(name, _) => {
                    defined.insert(name);
                }
                _ => {}
            }
        }
        for stmt in stmts {
            let Item::Link { kind, names } = &stmt.item else {
                continue;
            };
            for (name, size) in names {
                let export = match kind {
                    LinkKind::Export => true,
                    LinkKind::Import => false,
                    LinkKind::Global => defined.contains(name.as_str()),
                };
                if export {
                    self.export_requests.push((name.clone(), *size, stmt.loc));
                } else {
                    self.imports.insert(name.clone(), *size);
                    // Its value is not known, but it is not undefined.
                    self.symbols.entry(name.clone()).or_insert(0);
                }
            }
        }
        self.secs = names
            .into_iter()
            .map(|name| Section {
                name,
                align: 1,
                bytes: Vec::new(),
                relocs: Vec::new(),
            })
            .collect();
    }

    /// Does this expression depend on an address the linker decides?
    fn mentions_address(&self, expr: &Expr) -> bool {
        expr.uses_pc()
            || expr.any_name(&|n| {
                let n = self.candidate(n);
                self.sec_of_label.contains_key(n)
                    || self.imports.contains_key(n)
                    || self.symex.contains_key(n)
            })
    }

    /// A name used inside a `.scope` before it is defined stands for several candidates, joined
    /// by `\u{2}` and innermost first (see `lookup`). The one the program defines is the name.
    fn candidate<'n>(&self, name: &'n str) -> &'n str {
        if !name.contains('\u{2}') {
            return name;
        }
        let mut all = name.split('\u{2}');
        let first = all.next().unwrap_or(name);
        std::iter::once(first)
            .chain(all)
            .find(|c| {
                self.symbols.contains_key(*c)
                    || self.sec_of_label.contains_key(*c)
                    || self.imports.contains_key(*c)
                    || self.symex.contains_key(*c)
            })
            .unwrap_or(first)
    }

    /// The address size an expression was written for, if it depends on an address: the
    /// widest of the names in it (a label is `abs`, or direct page in `ZEROPAGE`).
    fn address_class(&self, expr: &Expr) -> Option<u8> {
        if !self.object || !self.mentions_address(expr) {
            return None;
        }
        let class = std::cell::Cell::new(0u8);
        expr.any_name(&|n: &str| {
            let n = self.candidate(n);
            let c = if let Some(size) = self.imports.get(n) {
                *size as u8
            } else if let Some(&s) = self.sec_of_label.get(n) {
                u8::from(self.secs[s].name != "ZEROPAGE")
            } else {
                u8::from(self.symex.contains_key(n))
            };
            class.set(class.get().max(c));
            false
        });
        let class = class.get();
        Some(if expr.uses_pc() { class.max(1) } else { class })
    }

    /// An expression as the linker will see it.
    fn to_ex(&self, expr: &Expr) -> Ex {
        match expr {
            Expr::Num { value, .. } => Ex::Num(*value),
            Expr::Pc => Ex::Section(self.cur as u32, self.pc),
            Expr::Name(name) => {
                let name = self.candidate(name);
                if let Some(ex) = self.symex.get(name) {
                    ex.clone()
                } else if let Some(&section) = self.sec_of_label.get(name) {
                    Ex::Section(section as u32, self.symbols.get(name).copied().unwrap_or(0))
                } else if self.imports.contains_key(name) {
                    Ex::Sym(name.to_string())
                } else {
                    Ex::Num(self.symbols.get(name).copied().unwrap_or(0))
                }
            }
            Expr::Unary(op, e) => Ex::Unary(*op, Box::new(self.to_ex(e))),
            Expr::Binary(op, a, b) => {
                Ex::Binary(*op, Box::new(self.to_ex(a)), Box::new(self.to_ex(b)))
            }
            // Not something a linker could work out later.
            Expr::Func(..) => Ex::Num(self.eval_quiet(expr)),
        }
    }

    /// asar's functions that look at the ROM or the memory map.
    fn rom_function(&self, name: &str, args: &[i64]) -> Option<Result<i64, EvalError>> {
        if name == "realbase" && args.is_empty() {
            return Some(Ok(self.pc - self.shift));
        }
        match (name, args) {
            // The width of the accumulator or the index registers where the statement is.
            ("wla_accu" | "wla_index", []) => {
                let (m8, x8) = self
                    .widths
                    .get(self.stmt_index)
                    .copied()
                    .unwrap_or((true, true));
                let eight = if name == "wla_accu" { m8 } else { x8 };
                return Some(Ok(if eight { 8 } else { 16 }));
            }
            ("wla_align", []) => return Some(Ok(self.align_state)),
            ("wla_section_alignment", []) => return Some(Ok(self.sec.section_alignment())),
            _ => {}
        }
        if let ("wla_orga", []) = (name, args) {
            // The address of the slot offset: `org()` plus where the slot starts.
            return Some(Ok(self.label_pc() & 0xFFFF));
        }
        if let ("wla_org", []) = (name, args) {
            // The offset in the slot (what `.ORG n` takes), not the address.
            return Some(Ok(self.label_pc() - self.sec.slot_span().0));
        }
        if let ("wla_slot" | "wla_base", []) = (name, args) {
            let (slot, base) = self.sec.slot_and_base();
            return Some(Ok(i64::from(if name == "wla_slot" { slot } else { base })));
        }
        if let ("datasize", [label]) = (name, args) {
            // The distance to the next label above this one (there is none after the last).
            let label = label & 0xFF_FFFF;
            let next = self
                .symbols
                .values()
                .map(|v| v & 0xFF_FFFF)
                .filter(|v| *v > label)
                .min()
                .unwrap_or(0xFF_FFFF);
            return Some(Ok(next - label));
        }
        crate::rom::function(self.mapper, &self.original, name, args)
    }

    /// The value of an expression, 0 if it cannot be worked out.
    fn eval_quiet(&self, expr: &Expr) -> i64 {
        let env = Env {
            symbols: &self.symbols,
            pc: self.pc,
            lenient: true,
            funcs: None,
        };
        expr.eval(&env, &mut false).unwrap_or(0)
    }

    /// Leave a relocation for `value` at `offset` bytes from the current address.
    fn relocate(&mut self, offset: i64, size: u8, kind: RelocKind, value: Ex, loc: Loc) {
        if !self.last {
            return;
        }
        let at = u32::try_from(self.pc + offset).unwrap_or(u32::MAX);
        let relocs = &mut self.secs[self.cur].relocs;
        self.reloc_sites.push((self.cur, relocs.len(), loc));
        relocs.push(Reloc {
            offset: at,
            size,
            kind,
            value,
            at: String::new(),
        });
    }

    /// The object, once the last pass has seen everything.
    fn finish_object(&mut self) {
        let mut exports = Vec::new();
        for (name, size, loc) in std::mem::take(&mut self.export_requests) {
            let value = if let Some(ex) = self.symex.get(&name) {
                ex.clone()
            } else if let Some(&section) = self.sec_of_label.get(&name) {
                let offset = self.symbols.get(&name).copied().unwrap_or(0);
                Ex::Section(section as u32, offset)
            } else if self.defined.contains(&name) {
                Ex::Num(self.symbols.get(&name).copied().unwrap_or(0))
            } else {
                self.error(
                    "E0011",
                    format!("`{name}` is exported but not defined in this file"),
                    loc,
                );
                continue;
            };
            exports.push(Export { name, value, size });
        }
        let mut imports: Vec<Import> = self
            .imports
            .iter()
            .map(|(name, size)| Import {
                name: name.clone(),
                size: *size,
            })
            .collect();
        imports.sort_by(|a, b| a.name.cmp(&b.name));
        self.object_out = Some(Object {
            name: String::new(),
            sections: std::mem::take(&mut self.secs),
            exports,
            imports,
        });
    }

    /// Remember how much of the current segment is used, before leaving it.
    fn leave_segment(&mut self) {
        if let Some(name) = self.segment.take() {
            let base = self.bases[&name];
            self.sizes.insert(name, self.pc - base);
        }
    }

    /// Remember where the current absolute segment (one placed by `.org`) has got to.
    fn leave_absolute(&mut self) {
        if let Some(name) = self.absolute.take() {
            self.absolute_pcs.insert(name, self.pc);
        }
    }

    fn enter_segment(&mut self, name: &str, loc: Loc) {
        if self.object {
            // A section carries on from where it left off, counting from its own 0.
            if let Some(index) = self.secs.iter().position(|s| s.name == name) {
                self.cur = index;
                self.pc = self.secs[index].bytes.len() as i64;
            }
            return;
        }
        if !self.has_layout {
            // No layout: the segment's addresses come from its own `.org`s.
            self.leave_segment();
            self.leave_absolute();
            self.pc = self.absolute_pcs.get(name).copied().unwrap_or(0);
            self.absolute = Some(name.to_string());
            return;
        }
        let Some(&base) = self.bases.get(name) else {
            self.error(
                "E0020",
                format!("segment `{name}` is not in the memory layout (give one with --config)"),
                loc,
            );
            return;
        };
        self.leave_segment();
        self.leave_absolute();
        // Come back to where this segment left off.
        self.pc = base + self.sizes.get(name).copied().unwrap_or(0);
        self.segment = Some(name.to_string());
    }

    /// Whether the warning called `name` (lower case, as `warnings disable` names it) is on.
    fn warns(&self, name: &str) -> bool {
        !self.warn_off.iter().any(|w| w == name)
    }

    fn warning(&mut self, code: &'static str, message: impl Into<String>, loc: Loc) {
        self.diags
            .push(Diagnostic::warning(code, message).with_span(loc.span()));
    }

    fn error(&mut self, code: &'static str, message: impl Into<String>, loc: Loc) {
        self.diags
            .push(Diagnostic::error(code, message).with_span(loc.span()));
    }

    /// Evaluate; `None` if it failed (and was reported). The flag says "uses an undefined symbol".
    fn eval(&mut self, expr: &Expr, loc: Loc) -> Option<(i64, bool)> {
        let mut unresolved = false;
        let funcs = |name: &str, args: &[i64]| self.rom_function(name, args);
        let split = self.profile.placement.labels_split_bank;
        let env = Env {
            symbols: &self.symbols,
            pc: self.label_pc(),
            lenient: !self.last,
            funcs: Some(&funcs),
        };
        let rewritten;
        let expr = if split {
            rewritten = label_banks::rewrite(expr, &self.symbols, (self.pc, self.sec.slot_span()));
            &rewritten
        } else {
            expr
        };
        match expr.eval(&env, &mut unresolved) {
            Ok(value) => Some((value, unresolved)),
            Err(e @ EvalError::Undefined(_)) => {
                self.error("E0011", e.to_string(), loc);
                None
            }
            Err(e) => {
                self.error("E0016", e.to_string(), loc);
                None
            }
        }
    }

    /// The program counter as a label sees it: with its bank kept apart, the address in the slot.
    fn label_pc(&self) -> i64 {
        if self.profile.placement.labels_split_bank {
            self.pc & 0xFFFF
        } else {
            self.pc
        }
    }

    fn define(&mut self, name: &str, value: i64, loc: Loc) {
        if self.imports.contains_key(name) {
            self.error(
                "E0010",
                format!("`{name}` is imported, and so cannot be defined here"),
                loc,
            );
        }
        if !self.defined.insert(name.to_string()) {
            self.error("E0010", format!("`{name}` is already defined"), loc);
        }
        self.symbols.insert(name.to_string(), value);
    }

    /// The free space block being filled ends here: that is how long it is.
    fn end_block(&mut self) {
        if let Some((id, start)) = self.in_block.take() {
            if self.free_len.len() <= id {
                self.free_len.resize(id + 1, 0);
            }
            self.free_len[id] = if self.block_banks {
                usize::try_from(self.pc - start).unwrap_or(0)
            } else {
                self.block_bytes
            };
            self.block_banks = true;
        }
    }

    /// Place bytes at the current address and move on.
    fn emit(&mut self, bytes: &[u8], loc: Loc) {
        let mut advance = bytes.len() as i64;
        self.block_bytes += bytes.len();
        self.counters[0] += bytes.len() as i64;
        match self.target() {
            target::Target::Object => self.emit_object(bytes),
            target::Target::Banked => {
                self.emit_banked(bytes, loc);
                return;
            }
            target::Target::Patched => advance += self.emit_patched(bytes, loc),
            target::Target::Flat => self.emit_flat(bytes, loc),
        }
        if self.last && !bytes.is_empty() {
            let address = u32::try_from(self.pc).unwrap_or(u32::MAX);
            self.listing.push(ListEntry {
                loc,
                address,
                bytes: bytes.to_vec(),
                cycles: self.pending_cycles.take(),
            });
        }
        self.pc += advance;
        if self.profile.placement.patch_rom && self.bank_check.is_none() {
            self.region_start = self.pc; // nothing to cross while the check is off
        }
    }

    fn statement(&mut self, index: usize, stmt: &Stmt) {
        let loc = stmt.loc;
        match &stmt.item {
            Item::Label(name) => {
                if let Some((id, _)) = self.in_block {
                    self.label_block.insert(name.clone(), id);
                }
                if self.profile.placement.labels_split_bank {
                    self.define(name, self.pc & 0xFFFF, loc);
                    let slot = self.sec.slot_span();
                    let base = i64::from(self.sec.slot_and_base().1);
                    label_banks::define(&mut self.symbols, name, self.pc, slot, base);
                } else {
                    self.define(name, self.pc, loc);
                }
                // The cycles so far, for `cycles(from, to)`.
                self.symbols.insert(format!("\u{4}cyc:{name}"), self.cyc.0);
                self.symbols.insert(format!("\u{4}cycx:{name}"), self.cyc.1);
                self.open_ends.push(name.clone());
                (self.known_a, self.known_a8, self.known_push) = (None, None, None);
                self.labels.insert(name.clone());
                if self.segment.is_some() || self.object {
                    self.relocatable.insert(name.clone());
                }
                if self.last {
                    let address = u32::try_from(self.pc).unwrap_or(u32::MAX);
                    self.listing.push(ListEntry {
                        loc,
                        address,
                        bytes: Vec::new(),
                        cycles: None,
                    });
                }
            }
            Item::Assign(name, expr) => {
                if self.profile.placement.labels_split_bank {
                    if expr.uses_pc() {
                        // `name = * + 2` is an address here, like a label.
                        let slot = self.sec.slot_span();
                        let base = i64::from(self.sec.slot_and_base().1);
                        label_banks::define(&mut self.symbols, name, self.pc, slot, base);
                    } else {
                        label_banks::inherit(&mut self.symbols, name, expr);
                    }
                }
                if let Some((value, _)) = self.eval(expr, loc) {
                    self.define(name, value, loc);
                    // A constant made from an address stays an expression for the linker.
                    if self.object && self.mentions_address(expr) {
                        let ex = self.to_ex(expr);
                        self.symex.insert(name.clone(), ex);
                    }
                }
            }
            Item::Segment(name) => self.enter_segment(name, loc),
            Item::Link { .. } => {} // read ahead of time, for an object (see `prescan`)
            Item::Cpu(level) => self.cpu = *level,
            Item::Probe(id) => {
                self.probes.insert(*id, self.pc);
            }
            Item::Org(_) if self.object => self.error(
                "E0021",
                "`.org` cannot be used in an object file: the linker places sections; to put something at a fixed offset in the section, write `ds ADDR - *`",
                loc,
            ),
            Item::Org(_) if self.segment.is_some() => self.error(
                "E0021",
                "`.org` cannot be used inside a segment: the layout says where it goes",
                loc,
            ),
            Item::Rom(item) => self.rom_item(item, loc),
            Item::Section(item) => self.section_item(item, loc),
            Item::OperandFloor(class) => self.operand_floor = *class,
            Item::Late(_) => {}
            Item::Warnings(off) => self.warn_off.clone_from(off),
            Item::Message { warn, pieces } => {
                if self.last && (!warn || self.warns("wwarn_command")) {
                    let mut text = String::new();
                    for piece in pieces {
                        match piece {
                            MessagePiece::Text(t) => text.push_str(t),
                            MessagePiece::Counter(which) => {
                                text.push_str(&self.counters[usize::from(*which)].to_string());
                            }
                            MessagePiece::Number(expr, radix, digits) => {
                                // A number that cannot be worked out here (a function this
                                // assembler does not have) is shown as `?`, not an error.
                                let Some((value, _)) = self.peek(expr) else {
                                    text.push('?');
                                    continue;
                                };
                                text.push_str(&match radix {
                                    16 => format!("{value:0>digits$X}"),
                                    2 => format!("{value:0>digits$b}"),
                                    0 => format!("{:.digits$}", value as f64),
                                    _ => format!("{value:0>digits$}"),
                                });
                            }
                        }
                    }
                    let diagnostic = if *warn {
                        Diagnostic::warning("W0100", text)
                    } else {
                        Diagnostic::new(Severity::Note, "N0100", text)
                    };
                    self.diags.push(diagnostic.with_span(loc.span()));
                }
            }
            // (In an object, what depends on an address the linker decides cannot be checked here.)
            Item::Assert(cond, _, _) if self.object && self.mentions_address(cond) => {}
            Item::Assert(cond, message, warning) => {
                if let Some((value, unresolved)) = self.eval(cond, loc)
                    && !unresolved
                    && value == 0
                {
                    let message = if message.is_empty() {
                        "assertion failed"
                    } else {
                        message
                    };
                    if *warning {
                        self.warning("W0030", message.to_string(), loc);
                    } else {
                        self.error("E0030", message.to_string(), loc);
                    }
                }
            }
            Item::Assume(what, value) => {
                let value = value.as_ref().and_then(|e| self.eval(e, loc)).map(|(v, _)| v);
                match (what.as_str(), value) {
                    ("dp", v) => self.assume_dp = v,
                    ("dbr", v) => self.assume_dbr = v.map(|b| b & 0xFF),
                    _ => (self.assume_dp, self.assume_dbr) = (None, None),
                }
            }
            Item::Require(on) => self.require_wide = *on,
            Item::TestStart(name, wide) if self.last => {
                self.tests.push(TestCase {
                    name: name.clone(),
                    start: u32::try_from(self.pc).unwrap_or(0),
                    end: u32::MAX,
                    expects: Vec::new(),
                    wide: *wide || self.require_wide,
                    loc,
                });
            }
            Item::TestEnd if self.last => match self.tests.last_mut() {
                Some(t) if t.end == u32::MAX => t.end = u32::try_from(self.pc).unwrap_or(0),
                _ => self.error("E0003", "`.endtest` without a `.test`", loc),
            },
            Item::Expect(what, at, value) if self.last => {
                let address = at.as_ref().and_then(|e| self.eval(e, loc)).map(|(v, _)| v);
                let value = self.eval(value, loc).map_or(0, |(v, _)| v);
                match self.tests.last_mut() {
                    Some(t) if t.end == u32::MAX => t.expects.push(Expectation {
                        what: what.clone(),
                        address,
                        value,
                        loc,
                    }),
                    _ => self.error("E0003", "`.expect` is only inside a `.test`", loc),
                }
            }
            Item::TestStart(..) | Item::TestEnd | Item::Expect(..) => {}
            Item::Org(expr) => {
                self.end_block();
                if let Some((value, _)) = self.eval(expr, loc) {
                    if (0..=0xFF_FFFF).contains(&value) {
                        self.pc = value;
                        self.shift = 0;
                        self.region_start = value;
                    } else {
                        self.error(
                            "E0012",
                            format!("`.org` address {value} is outside 0..$FFFFFF"),
                            loc,
                        );
                    }
                }
            }
            // `.a8`, `.i16`...: the width analysis (`widths.rs`) reads them.
            Item::Width(_) => {}
            Item::Bytes(bytes) => self.emit(bytes, loc),
            Item::Data { width, items } => self.data(*width, items, loc),
            Item::Space { count, fill } => self.space(count, fill.as_ref(), loc),
            Item::Align { boundary, fill } => self.align(boundary, fill.as_ref(), loc),
            Item::Instr(instr) => self.instruction(index, instr, loc),
            Item::Fields(candidates) => self.fields(index, candidates, loc),
        }
    }

    /// An expression's value without reporting anything: for choosing between encodings, before
    /// the one chosen is evaluated (and any mistake in it reported) for real.
    fn peek(&self, expr: &Expr) -> Option<(i64, bool)> {
        let funcs = |name: &str, args: &[i64]| self.rom_function(name, args);
        let split = self.profile.placement.labels_split_bank;
        let env = Env {
            symbols: &self.symbols,
            pc: self.label_pc(),
            lenient: !self.last,
            funcs: Some(&funcs),
        };
        let mut unresolved = false;
        let rewritten;
        let expr = if split {
            rewritten = label_banks::rewrite(expr, &self.symbols, (self.pc, self.sec.slot_span()));
            &rewritten
        } else {
            expr
        };
        expr.eval(&env, &mut unresolved)
            .ok()
            .map(|value| (value, unresolved))
    }

    /// Is this operand a short one (a byte)? asar goes by how it is written: a number of up to
    /// two digits, anything with a name in it being a long one. Otherwise the value decides, and a
    /// value not known yet is taken to be short (it will grow if it must).
    fn is_short(&self, expr: &Expr) -> bool {
        // In an object an address is as wide as it was declared (`.importzp` is a byte).
        if let Some(class) = self.hints(expr).fixed_class {
            return class == 0;
        }
        let Some((value, unresolved)) = self.peek(expr) else {
            return true;
        };
        if self.profile.sizing.size_by_spelling {
            return !expr.any_name(&|_| true)
                && (0..=0xFF).contains(&value)
                && expr.literal_digits().is_none_or(|d| d <= 2);
        }
        unresolved || (0..=0xFF).contains(&value)
    }

    /// Does this field's value fit the form it belongs to? (One that is not known yet is taken to
    /// fit: it will be known in a later round, and the choice is made again.)
    fn field_fits(&self, field: &crate::lower::CandidateField) -> bool {
        match field.kind {
            FieldKind::Value if field.width == 1 => self.is_short(&field.expr),
            FieldKind::SignedByte => self.peek(&field.expr).is_none_or(|(value, unresolved)| {
                unresolved || (value & 0xFFFF) < 0x80 || (value & 0xFFFF) >= 0xFF80
            }),
            FieldKind::HalfAddress => self.peek(&field.expr).is_none_or(|(value, unresolved)| {
                unresolved || ((0..0x200).contains(&value) && value % 2 == 0)
            }),
            _ => true,
        }
    }

    /// An instruction of another CPU: the first encoding whose byte operands are bytes (and not
    /// before the one an earlier round needed), then its operands evaluated and written.
    fn fields(&mut self, index: usize, candidates: &[Candidate], loc: Loc) {
        let Some(last) = candidates.len().checked_sub(1) else {
            return;
        };
        let mut pick = usize::from(self.floors[index]).min(last);
        while pick < last && !candidates[pick].fields.iter().all(|f| self.field_fits(f)) {
            pick += 1;
        }
        if pick as u8 > self.floors[index] {
            self.floors[index] = pick as u8;
            self.grew = true;
        }
        let cand = &candidates[pick];
        let length: usize = cand.bytes.len()
            + cand
                .fields
                .iter()
                .map(|f| usize::from(f.width))
                .sum::<usize>();
        let next = self.label_pc() + length as i64;
        let mut bytes = cand.bytes.clone();
        for field in &cand.fields {
            let Some((value, unresolved)) = self.eval(&field.expr, loc) else {
                self.pc += length as i64;
                return;
            };
            let value = if self.profile.placement.labels_split_bank && field.width == 3 {
                value + label_banks::bank_to_add(&self.symbols, &field.expr)
            } else {
                value
            };
            let at = bytes.len();
            let bits = 8 * u32::from(field.width);
            let reloc = self.object && self.mentions_address(&field.expr);
            let word = match field.kind {
                FieldKind::Value => {
                    let fits = (-(1i64 << (bits - 1))..(1i64 << bits)).contains(&value);
                    // asar writes the low bytes of a value that is too big (and warns).
                    if !fits && !unresolved && self.profile.sizing.oversize_is_error && !reloc {
                        self.error(
                            "E0012",
                            format!("{value} does not fit in a {}-byte operand", field.width),
                            loc,
                        );
                    } else if !fits
                        && !unresolved
                        && self.last
                        && !reloc
                        && self.warns("wvalue_cut")
                    {
                        self.warning(
                            "W0101",
                            format!(
                                "${value:X} does not fit in {} byte(s): the low {} are used",
                                field.width,
                                if field.width == 1 { "byte" } else { "bytes" }
                            ),
                            loc,
                        );
                    }
                    if reloc {
                        let kind = if field.width == 2 {
                            RelocKind::Address
                        } else {
                            RelocKind::Value
                        };
                        let ex = self.to_ex(&field.expr);
                        self.relocate(at as i64, field.width, kind, ex, loc);
                        0
                    } else {
                        value
                    }
                }
                FieldKind::Rel { short_is_distance } => {
                    let external = reloc && self.external(&field.expr);
                    if external {
                        let end = Ex::Section(self.cur as u32, next);
                        let ex = Ex::Binary(
                            BinOp::Sub,
                            Box::new(self.to_ex(&field.expr)),
                            Box::new(end),
                        );
                        self.relocate(at as i64, 1, RelocKind::Branch, ex, loc);
                        0
                    } else {
                        let distance = if short_is_distance
                            && self.profile.sizing.size_by_spelling
                            && self.is_short(&field.expr)
                        {
                            value
                        } else {
                            value - next
                        };
                        if !unresolved && !(-128..=127).contains(&distance) {
                            self.error(
                                "E0015",
                                format!(
                                    "the branch target is {distance} bytes away but this reaches only -128..127"
                                ),
                                loc,
                            );
                        }
                        distance
                    }
                }
                FieldKind::SignedByte => value,
                FieldKind::HalfAddress => {
                    if !unresolved && !((0..0x200).contains(&value) && value % 2 == 0) {
                        self.error(
                            "E0012",
                            format!("${value:X} must be even and under $200 for the short form"),
                            loc,
                        );
                    }
                    value >> 1
                }
                FieldKind::MemBit(bit) => {
                    if reloc {
                        self.error(
                            "E0003",
                            "an address with a bit number must be a constant in an object file",
                            loc,
                        );
                    }
                    if !unresolved && !(0..0x2000).contains(&value) {
                        self.error(
                            "E0012",
                            format!(
                                "${value:X} is outside the 13 bits of address a bit instruction has"
                            ),
                            loc,
                        );
                    }
                    (value & 0x1FFF) | i64::from(bit) << 13
                }
            };
            bytes.extend((0..field.width).map(|i| (word >> (8 * i)) as u8));
        }
        self.emit(&bytes, loc);
    }

    /// What a [`RomItem`] does: where the program counter goes, free space, the ROM's map.
    fn rom_item(&mut self, item: &RomItem, loc: Loc) {
        match item {
            RomItem::Mapper(mapper) => self.mapper = *mapper,
            RomItem::BankCheck(check) => self.bank_check = *check,
            RomItem::ResetCounter(which) => self.counters[usize::from(*which)] = 0,
            RomItem::OptimizeDp(v) => self.opt_dp = *v,
            RomItem::OptimizeAddress(v) => self.opt_addr = *v,
            RomItem::DpBase(v) => self.dp_base = *v,
            RomItem::OptimizeBank(v) => self.opt_bank = *v,
            RomItem::Base(expr) => {
                if let Some((value, _)) = self.eval(expr, loc) {
                    self.shift += value - self.pc;
                    self.pc = value;
                    self.region_start = value;
                }
            }
            RomItem::BaseOff => {
                self.pc -= self.shift;
                self.shift = 0;
                self.region_start = self.pc;
            }
            RomItem::FreeSpace { code, align, banks } => {
                self.end_block();
                let id = self.free_count;
                self.free_count += 1;
                self.free_events.push((
                    self.mapper,
                    crate::freespace::Event::Alloc {
                        code: *code,
                        align: *align,
                        banks: *banks,
                        fill: self.free_byte,
                    },
                ));
                // asar counts the block's RATS tag (8 bytes) and the block itself.
                let used = self.free_in.len.get(id).copied().unwrap_or(0) as i64;
                self.counters[0] += 8;
                self.counters[1] += 8 + used;
                let pos = self.free_in.pos.get(id).copied().unwrap_or(0x8000);
                if pos < 0 {
                    if self.last {
                        self.error("E0018", "there is no free space for this block", loc);
                    }
                    self.pc = 0x8000;
                } else {
                    self.pc = pos;
                }
                self.shift = 0;
                self.region_start = self.pc;
                self.in_block = Some((id, self.pc));
                self.block_code = *code;
                self.block_banks = *banks;
                self.block_bytes = 0;
            }
            RomItem::FreeSpaceByte(byte) => self.free_byte = *byte,
            RomItem::Prot(labels) => {
                if self.prot_end == Some(self.pc) {
                    self.pc -= 5; // over the last one's STOP
                }
                self.emit(b"PROT", loc);
                self.emit(&[(labels.len() * 3) as u8], loc);
                for label in labels {
                    let value = self.eval(label, loc).map_or(0, |(v, _)| v);
                    self.emit(&(value as u32).to_le_bytes()[..3], loc);
                }
                self.emit(b"STOP\0", loc);
                self.prot_end = Some(self.pc);
            }
            RomItem::AutoClean(op, target) => {
                let Some((value, _)) = self.eval(target, loc) else {
                    return;
                };
                self.free_events.push((
                    self.mapper,
                    crate::freespace::Event::Clean {
                        at: self.pc - self.shift,
                        op: *op,
                        fill: self.free_byte,
                    },
                ));
                if let Some(op) = op {
                    self.emit(&[*op], loc);
                }
                self.emit(&(value as u32).to_le_bytes()[..3], loc);
            }
            RomItem::FreeAt(address) => {
                if let Some((value, _)) = self.eval(address, loc) {
                    self.free_events.push((
                        self.mapper,
                        crate::freespace::Event::Remove(value, self.free_byte),
                    ));
                }
            }
            RomItem::PushBase => self.base_stack.push(self.pc),
            RomItem::PullBase => match self.base_stack.pop() {
                Some(value) => {
                    self.shift += value - self.pc;
                    self.pc = value;
                    self.region_start = value;
                }
                None => self.error("E0003", "`pullbase` without a `pushbase`", loc),
            },
            RomItem::PushPc => {
                self.pc_stack.push((self.pc, self.shift, self.in_block));
                self.in_block = None;
            }
            RomItem::PullPc => match self.pc_stack.pop() {
                Some((pc, shift, block)) => {
                    self.end_block();
                    (self.pc, self.shift, self.in_block) = (pc, shift, block);
                    self.region_start = pc;
                }
                None => self.error("E0003", "`pullpc` without a `pushpc`", loc),
            },
            RomItem::Pad(target, pattern) => {
                if let Some((value, unresolved)) = self.eval(target, loc)
                    && !unresolved
                {
                    // A byte at a time, since writing may hop over the end of a bank.
                    let mut i = 0;
                    while self.pc < value && i < 0x100_0000 {
                        self.emit(&[pattern[i % pattern.len()]], loc);
                        i += 1;
                    }
                }
            }
            RomItem::Skip(count) => {
                if self.object {
                    self.error(
                        "E0003",
                        "`skip` needs a ROM to leave alone, not an object",
                        loc,
                    );
                } else if let Some((count, unresolved)) = self.eval(count, loc)
                    && !unresolved
                {
                    self.pc += count;
                }
            }
        }
    }

    fn data(&mut self, width: u8, items: &[DataItem], loc: Loc) {
        let bits = 8 * u32::from(width);
        let (min, max) = (-(1i64 << (bits - 1)), (1i64 << bits) - 1);
        let mut bytes = Vec::new();
        for item in items {
            match item {
                DataItem::Bytes(b) => bytes.extend_from_slice(b),
                DataItem::Value(expr) => {
                    let Some((value, unresolved)) = self.eval(expr, loc) else {
                        continue;
                    };
                    if self.object && self.mentions_address(expr) {
                        // An address: the linker fills it in.
                        let ex = self.to_ex(expr);
                        self.relocate(bytes.len() as i64, width, RelocKind::Value, ex, loc);
                        bytes.extend(std::iter::repeat_n(0u8, usize::from(width)));
                        continue;
                    }
                    let wraps = self.profile.sizing.named_data_wraps && expr.any_name(&|_| true);
                    // (asar, and Merlin, keep the low bytes of a data value that is too big.)
                    if !unresolved
                        && !wraps
                        && self.profile.sizing.oversize_is_error
                        && !(min..=max).contains(&value)
                    {
                        self.error(
                            "E0012",
                            format!("{value} does not fit in {width} byte(s)"),
                            loc,
                        );
                    }
                    let value = if self.profile.placement.labels_split_bank && width == 3 {
                        value + label_banks::bank_to_add(&self.symbols, expr)
                    } else {
                        value
                    };
                    bytes.extend_from_slice(&value.to_le_bytes()[..usize::from(width)]);
                }
            }
        }
        self.emit(&bytes, loc);
    }

    /// Pad with `fill` (0 if none) up to a multiple of `boundary`.
    fn align(&mut self, boundary: &Expr, fill: Option<&Expr>, loc: Loc) {
        let Some((boundary, unresolved)) = self.eval(boundary, loc) else {
            return;
        };
        if unresolved {
            return;
        }
        self.align_state = boundary;
        if !(1..=0x1_0000).contains(&boundary) {
            self.error(
                "E0012",
                format!("`.align` boundary {boundary} is out of range (1 to 65536)"),
                loc,
            );
            return;
        }
        if self.object {
            // The linker must put the section at a multiple of this.
            let section = &mut self.secs[self.cur];
            let wanted = u32::try_from(boundary).unwrap_or(1);
            let (mut a, mut b) = (section.align, wanted);
            while b != 0 {
                (a, b) = (b, a % b);
            }
            section.align = section.align / a * wanted;
        }
        let pad = (-self.pc).rem_euclid(boundary);
        let count = Expr::Num {
            value: pad,
            digits: None,
        };
        self.space(&count, fill, loc);
    }

    fn space(&mut self, count: &Expr, fill: Option<&Expr>, loc: Loc) {
        let Some((count, unresolved)) = self.eval(count, loc) else {
            return;
        };
        let fill = match fill {
            Some(expr) => match self.eval(expr, loc) {
                Some((value, _)) if (-128..=255).contains(&value) => value as u8,
                Some((value, _)) => {
                    self.error(
                        "E0012",
                        format!("fill value {value} does not fit in a byte"),
                        loc,
                    );
                    return;
                }
                None => return,
            },
            None => 0,
        };
        if unresolved {
            return; // a size that is not known yet: treated as empty until it is
        }
        if !(0..=0x100_0000).contains(&count) {
            self.error("E0012", format!("`.ds` count {count} is out of range"), loc);
            return;
        }
        self.emit(&vec![fill; count as usize], loc);
    }

    /// asar: the free space block an address is in, if any.
    fn block_of(&self, name: &str) -> Option<usize> {
        name.split('\u{2}')
            .find(|n| self.symbols.contains_key(*n))
            .and_then(|n| self.free_in.label_block.get(n).copied())
    }

    /// asar: how many bytes an address takes as an operand, from where it is and what the
    /// optimizer settings are (`getlenforlabel`). `None` is a label not seen yet.
    fn label_len(&self, label: Option<i64>, there: Option<usize>) -> u8 {
        let Some(label) = label else {
            return 2;
        };
        let (bank, word) = ((label >> 16) & 0xFF, label & 0xFFFF);
        let here = self.in_block.map(|(id, _)| id);
        let relaxed = if self.opt_bank >= 0 {
            self.opt_bank
        } else if here.is_none() {
            (self.pc >> 16) & 0xFF
        } else if self.block_code {
            0
        } else {
            0x40
        };
        let dp = (0..0x100).contains(&(word - self.dp_base));
        let dp_ok = (self.opt_dp == 1 && bank == 0x7E)
            || (self.opt_dp == 2 && (bank == 0x7E || bank & 0x40 == 0));
        let absolute = relaxed & 0x40 == 0
            && ((self.opt_addr >= 1 && bank == 0x7E && word < 0x2000)
                || (self.opt_addr == 2 && bank & 0x40 == 0 && word < 0x8000));
        if dp_ok && dp {
            1
        } else if absolute {
            2
        } else if self.opt_bank >= 0 {
            if there.is_some() || bank != self.opt_bank {
                3
            } else {
                2
            }
        } else if here.is_some() || there.is_some() {
            if here == there { 2 } else { 3 }
        } else if (label ^ self.pc) & 0xFF_0000 != 0 {
            3
        } else {
            2
        }
    }

    /// asar: the size class a name in an operand gives it.
    fn label_class(&self, expr: &Expr) -> Option<u8> {
        if !self.profile.sizing.size_by_spelling || expr.literal_digits().is_some() {
            return None;
        }
        let mut names = Vec::new();
        expr.names(&mut names);
        if names.is_empty() {
            return None;
        }
        let len = names
            .iter()
            .map(|n| self.label_len(crate::expr::lookup(&self.symbols, n), self.block_of(n)))
            .max()?;
        Some(len - 1)
    }

    /// What, besides its value, says how big an operand is.
    fn hints(&self, expr: &Expr) -> Hints {
        let label_class = self.label_class(expr);
        Hints {
            digits: expr.literal_digits().filter(|_| self.width_hints),
            bank_relative: self.bank_relative && expr.any_name(&|n| self.relocatable.contains(n)),
            fixed_class: self.address_class(expr).or(label_class),
            prefer_abs: self.profile.sizing.size_by_spelling
                && expr.literal_digits().is_none()
                && label_class.is_none(),
            code_bank: self
                .profile
                .sizing
                .size_by_spelling
                .then_some(self.pc >> 16),
            wrap_negative: self.profile.operands.negative_addresses_wrap,
            wrap_big: self.profile.operands.big_addresses_wrap,
        }
    }

    /// The register widths an instruction is encoded with. In asar's dialect an immediate that is
    /// written with more than two digits, or is over 255, is 16 bits whatever M and X say.
    fn immediate_widths(&self, index: usize, instr: &Instr, chosen: &Chosen) -> (bool, bool) {
        let (mut m8, mut x8) = self.widths[index];
        if self.profile.sizing.size_by_spelling
            && let Operand::Immediate(expr) = &instr.operand
        {
            // A number is as wide as it was written; anything with a name in it is 16 bits.
            let wide = match instr.suffix {
                // `adc.b #1` and `adc.w #1` say how wide the operand is.
                Some(force) => force != Force::Direct,
                None => {
                    expr.literal_digits().is_some_and(|d| d > 2)
                        || !(-128..=255).contains(&chosen.operand)
                        || expr.any_name(&|_| true)
                }
            };
            match chosen.mode {
                Mode::ImmediateM => m8 = !wide,
                Mode::ImmediateX => x8 = !wide,
                _ => {}
            }
        }
        if self.profile.sizing.suffix_sets_immediate
            && let Some(force) = instr.suffix
            && matches!(instr.operand, Operand::Immediate(_))
        {
            let wide = force != Force::Direct;
            match chosen.mode {
                Mode::ImmediateM => m8 = !wide,
                Mode::ImmediateX => x8 = !wide,
                _ => {}
            }
        }
        (m8, x8)
    }

    /// A constant, if the expression is one right now (nothing is reported if it is not).
    fn constant(&self, expr: &Expr) -> Option<i64> {
        let mut unresolved = false;
        let env = Env {
            symbols: &self.symbols,
            pc: self.pc,
            lenient: false,
            funcs: None,
        };
        expr.eval(&env, &mut unresolved)
            .ok()
            .filter(|_| !unresolved)
    }

    /// A 16-bit store (`sta` with M 16 bits; `stx`, `sty` with X 16 bits) to a label whose
    /// next label starts one byte on: the second byte lands on that variable (W0046).
    fn check_overlap(&mut self, index: usize, instr: &Instr, loc: Loc) {
        let (m8, x8) = self.widths[index];
        let wide = match instr.mnemonic {
            // (`stz` is left out: clearing a run of variables with one two-byte `stz` is common.)
            Mnemonic::STA => !m8,
            Mnemonic::STX | Mnemonic::STY => !x8,
            _ => false,
        };
        let Operand::Plain {
            expr: Expr::Name(name),
            index: None,
            ..
        } = &instr.operand
        else {
            return;
        };
        if !wide || !self.last || !self.all_labels.contains(name) {
            return;
        }
        let Some(&at) = self.symbols.get(name) else {
            return;
        };
        let next = self
            .all_labels
            .iter()
            .find(|other| *other != name && self.symbols.get(*other) == Some(&(at + 1)));
        if let Some(next) = next
            && !self
                .stored_after
                .get(&index)
                .is_some_and(|names| names.contains(next))
        {
            let message = format!(
                "`{}` stores two bytes at `{name}`, but `{next}` is the next byte: the second one lands on it",
                format!("{:?}", instr.mnemonic).to_ascii_lowercase()
            );
            self.warning("W0046", message, loc);
        }
    }

    /// Follow what the code puts in the direct page and data bank registers, in a straight line
    /// (`lda #$4300` `tcd`; `lda #$80` `pha` `plb`), and warn when it is not what `.assume` says.
    fn check_assumptions(&mut self, index: usize, instr: &Instr, loc: Loc) {
        self.check_overlap(index, instr, loc);
        let (m8, _) = self.widths[index];
        let push = self.known_push.take();
        match (instr.mnemonic, &instr.operand) {
            (Mnemonic::LDA, Operand::Immediate(e)) => {
                // (An 8-bit load leaves the other half of A as it was.)
                self.known_a = if m8 {
                    None
                } else {
                    self.constant(e).map(|v| v & 0xFFFF)
                };
                self.known_a8 = m8.then(|| self.constant(e).map(|v| v & 0xFF)).flatten();
            }
            (Mnemonic::TCD, _) => {
                if let (Some(a), Some(dp)) = (self.known_a, self.assume_dp)
                    && self.last
                    && a != dp
                {
                    self.warning(
                        "W0045",
                        format!("`tcd` sets the direct page to ${a:04X}, but `.assume dp` says ${dp:04X}"),
                        loc,
                    );
                }
            }
            (Mnemonic::PHA, _) => {
                self.known_push = if m8 { self.known_a8 } else { None };
            }
            (Mnemonic::PLB, _) => {
                if let (Some(v), Some(bank)) = (push, self.assume_dbr)
                    && self.last
                    && v != bank
                {
                    self.warning(
                        "W0045",
                        format!("`plb` sets the data bank to ${v:02X}, but `.assume dbr` says ${bank:02X}"),
                        loc,
                    );
                }
            }
            // These leave the accumulator alone.
            (
                Mnemonic::REP
                | Mnemonic::SEP
                | Mnemonic::CLC
                | Mnemonic::SEC
                | Mnemonic::CLI
                | Mnemonic::SEI
                | Mnemonic::NOP
                | Mnemonic::PHB
                | Mnemonic::PHD
                | Mnemonic::PHK
                | Mnemonic::PHP
                | Mnemonic::TAX
                | Mnemonic::TAY
                | Mnemonic::STA
                | Mnemonic::STX
                | Mnemonic::STY
                | Mnemonic::STZ,
                _,
            ) => {
                self.known_push = push;
            }
            _ => {
                self.known_a = None;
                self.known_a8 = None;
            }
        }
    }

    fn instruction(&mut self, index: usize, instr: &Instr, loc: Loc) {
        self.check_assumptions(index, instr, loc);
        // A bare `brk` is one byte on the 6502 and 65C02, as every assembler for them makes it.
        // (On the 65816 it is two: the opcode and a signature byte, which the CPU skips.)
        if instr.mnemonic == Mnemonic::BRK
            && matches!(instr.operand, Operand::None)
            && instr.mode.is_none()
            && self.cpu != CpuLevel::W65C816
        {
            self.emit(&[0x00], loc);
            return;
        }
        let floor = if instr.suffix.is_none() {
            self.floors[index].max(self.operand_floor)
        } else {
            self.floors[index]
        };
        let chosen = match self.select(instr, floor, loc) {
            Ok(chosen) => chosen,
            Err(Fail::Reported) => return,
            Err(Fail::Error(code, message)) => {
                self.error(code, message, loc);
                return;
            }
        };
        if chosen.class > self.floors[index] {
            self.floors[index] = chosen.class;
            self.grew = true;
        }
        let opcode = opcode_for(chosen.mnemonic, chosen.mode).expect("selected modes exist");
        if !self.cpu.has(opcode) {
            let name = cpu_name(self.cpu);
            self.error(
                "E0013",
                format!(
                    "`{}` in this form is not available on the {name}",
                    chosen.mnemonic
                ),
                loc,
            );
            return;
        }
        if self.profile.sizing.size_by_spelling
            && chosen.mode == Mode::Immediate8
            && let Operand::Immediate(expr) = &instr.operand
            && expr.literal_digits().is_some_and(|d| d > 2)
        {
            self.error(
                "E0012",
                "this operand is one byte: it cannot be written with more than two digits",
                loc,
            );
            return;
        }
        let reloc = self.reloc_expr(instr, chosen.mode);
        let (m8, x8) = self.immediate_widths(index, instr, &chosen);
        // A long operand that holds an address: the label is its 16-bit address, so the bank is added.
        let operand = match &instr.operand {
            Operand::Plain { expr, .. }
                if self.profile.placement.labels_split_bank
                    && m65c816_isa::opcodes::length(opcode, m8, x8) == 4 =>
            {
                chosen.operand + label_banks::bank_to_add(&self.symbols, expr)
            }
            _ => chosen.operand,
        };
        let encoded = match encode(
            chosen.mnemonic,
            chosen.mode,
            if reloc.is_some() {
                0
            } else if self.profile.sizing.size_by_spelling
                && matches!(chosen.mode, Mode::ImmediateM | Mode::ImmediateX)
                && let Operand::Immediate(expr) = &instr.operand
                && expr.any_name(&|_| true)
            {
                // asar keeps the low 16 bits of a computed immediate.
                operand & 0xFFFF
            } else {
                operand
            },
            m8,
            x8,
        ) {
            Ok(encoded) => encoded,
            Err(e) => {
                // A guess made while symbols are still unknown may not fit; only the last pass counts.
                if chosen.known {
                    self.error("E0012", e.to_string(), loc);
                }
                // Keep the layout stable: this instruction is as long as its opcode says.
                let len = m65c816_isa::opcodes::length(opcode, m8, x8);
                self.pc += i64::from(len);
                return;
            }
        };
        if let Some(expr) = reloc {
            // The operand is an address the linker decides: leave a hole, and say what goes in it.
            let size = (encoded.len() - 1) as u8;
            let mut ex = self.to_ex(&expr);
            let kind = match chosen.mode {
                Mode::Relative | Mode::RelativeLong => {
                    let next = Ex::Section(self.cur as u32, self.pc + encoded.len() as i64);
                    ex = Ex::Binary(BinOp::Sub, Box::new(ex), Box::new(next));
                    RelocKind::Branch
                }
                Mode::ImmediateM | Mode::ImmediateX | Mode::Immediate8 | Mode::Immediate16 => {
                    RelocKind::Value
                }
                _ if size == 2 => RelocKind::Address,
                _ => RelocKind::Value,
            };
            self.relocate(1, size, kind, ex, loc);
        }
        if self.object
            && let Operand::BlockMove(source, destination) = &instr.operand
        {
            // A bank the linker decides (`^Label`): a one-byte hole each, destination first.
            for (at, expr) in [(1, destination), (2, source)] {
                if self.mentions_address(expr) {
                    let ex = self.to_ex(expr);
                    self.relocate(at, 1, RelocKind::Value, ex, loc);
                }
            }
        }
        let time =
            crate::cycles::of_opcode(encoded.as_slice()[0], m8, x8, self.cpu != CpuLevel::W65C816);
        self.cyc.0 += i64::from(time.best);
        self.cyc.1 += i64::from(time.worst);
        if matches!(encoded.as_slice()[0], 0x60 | 0x6B | 0x40) {
            // A return: every label waiting for one ends its routine here (counting the return).
            for name in std::mem::take(&mut self.open_ends) {
                self.symbols.insert(format!("\u{4}cycr:{name}"), self.cyc.0);
                self.symbols
                    .insert(format!("\u{4}cycrx:{name}"), self.cyc.1);
            }
        }
        self.pending_cycles = Some((time.best, time.worst));
        self.emit(encoded.as_slice(), loc);
    }

    /// The operand of `instr` if it depends on an address the linker decides.
    fn reloc_expr(&self, instr: &Instr, mode: Mode) -> Option<Expr> {
        if !self.object {
            return None;
        }
        let expr = match &instr.operand {
            Operand::Immediate(e)
            | Operand::Plain { expr: e, .. }
            | Operand::Indirect { expr: e, .. }
            | Operand::IndirectLong { expr: e, .. } => e,
            _ => return None,
        };
        if !self.mentions_address(expr) {
            return None;
        }
        // A branch inside the section is a distance this assembler knows.
        if matches!(mode, Mode::Relative | Mode::RelativeLong) && !self.external(expr) {
            return None;
        }
        Some(expr.clone())
    }

    /// Does `expr` name something outside the section being assembled (another section, another
    /// file)?
    fn external(&self, expr: &Expr) -> bool {
        expr.any_name(&|n| {
            let n = self.candidate(n);
            self.imports.contains_key(n)
                || self.symex.contains_key(n)
                || self.sec_of_label.get(n).is_some_and(|s| *s != self.cur)
        })
    }

    // --- instruction selection ---

    /// `.assume`: an address inside the direct page is its offset from the register (a direct
    /// page operand); one in the data bank is its low 16 bits (an absolute operand). `plain` is a
    /// form that could also be absolute, so that an address outside the direct page is made so.
    fn assumed(
        &self,
        mn: Mnemonic,
        value: i64,
        unresolved: bool,
        force: Option<Force>,
        plain: bool,
    ) -> (i64, Option<Force>) {
        use Mnemonic::{JML, JMP, JSL, JSR, PEA};
        if unresolved || force.is_some() || matches!(mn, JMP | JSR | JML | JSL | PEA) {
            return (value, force);
        }
        if let Some(dp) = self.assume_dp {
            if (dp..dp + 0x100).contains(&value) {
                return (value - dp, Some(Force::Direct));
            }
            if plain && value <= 0xFF {
                return (value, Some(Force::Absolute));
            }
        }
        if let Some(bank) = self.assume_dbr
            && value > 0xFFFF
            && value >> 16 == bank
        {
            return (
                value & 0xFFFF,
                if plain { Some(Force::Absolute) } else { None },
            );
        }
        (value, force)
    }

    fn select(&mut self, instr: &Instr, floor: u8, loc: Loc) -> Result<Chosen, Fail> {
        let mn = instr.mnemonic;
        let chosen = |mode, operand, class, known| {
            Ok(Chosen {
                mnemonic: mn,
                mode,
                operand,
                class,
                known,
            })
        };
        let value_of = |this: &mut Self, expr: &Expr| this.eval(expr, loc).ok_or(Fail::Reported);

        match &instr.operand {
            Operand::None => {
                if let Some(mode) = instr.mode {
                    return chosen(mode, 0, floor, true);
                }
                for mode in [Mode::Implied, Mode::Accumulator] {
                    if has(mn, mode) {
                        return chosen(mode, 0, floor, true);
                    }
                }
                if matches!(mn, Mnemonic::BRK | Mnemonic::COP) {
                    return chosen(Mode::Immediate8, 0, floor, true);
                }
                fail("E0003", format!("`{mn}` needs an operand"))
            }
            Operand::Immediate(expr) => {
                let (value, unresolved) = value_of(self, expr)?;
                let modes = [
                    Mode::ImmediateM,
                    Mode::ImmediateX,
                    Mode::Immediate8,
                    Mode::Immediate16,
                ];
                match modes.into_iter().find(|&m| has(mn, m)) {
                    Some(mode) => chosen(mode, value, floor, !unresolved),
                    None => fail("E0014", format!("`{mn}` has no immediate form")),
                }
            }
            Operand::Plain { force, expr, index } => {
                let force = force.or(instr.suffix);
                if index.is_none() && force.is_none() {
                    if let Expr::Name(name) = expr
                        && name.eq_ignore_ascii_case("a")
                        && has(mn, Mode::Accumulator)
                    {
                        return chosen(Mode::Accumulator, 0, floor, true);
                    }
                    if has(mn, Mode::Relative) || has(mn, Mode::RelativeLong) {
                        let (target, unresolved) = value_of(self, expr)?;
                        if self.profile.operands.per_literal_is_operand
                            && mn == Mnemonic::PER
                            && expr.literal_digits().is_some()
                        {
                            // asar takes a number here as the operand itself, not a place to go.
                            return chosen(Mode::RelativeLong, target & 0xFFFF, floor, true);
                        }
                        if self.object && self.mentions_address(expr) && self.external(expr) {
                            // The distance is the linker's to work out: 8 bits, unless the long
                            // form is the only one (`brl`) or was asked for.
                            let long = !has(mn, Mode::Relative) || floor > 0;
                            let mode = if long {
                                Mode::RelativeLong
                            } else {
                                Mode::Relative
                            };
                            return chosen(mode, 0, u8::from(long), true);
                        }
                        if self.profile.operands.literal_branch_is_displacement
                            && !expr.any_name(&|_| true)
                            && !expr.uses_pc()
                        {
                            return if has(mn, Mode::Relative) {
                                chosen(Mode::Relative, target, 0, true)
                            } else {
                                chosen(Mode::RelativeLong, target & 0xFFFF, floor, true)
                            };
                        }
                        return self.branch(mn, target, unresolved, floor);
                    }
                    if has(mn, Mode::Immediate16) {
                        let (value, unresolved) = value_of(self, expr)?;
                        return chosen(Mode::Immediate16, value, floor, !unresolved);
                    }
                }
                let list = match index {
                    None => PLAIN,
                    Some(Index::X) => PLAIN_X,
                    Some(Index::Y) => PLAIN_Y,
                    Some(Index::S) => PLAIN_S,
                };
                let (value, unresolved) = value_of(self, expr)?;
                let (value, force) = self.assumed(mn, value, unresolved, force, true);
                sized(mn, list, value, !unresolved, self.hints(expr), force, floor)
            }
            Operand::Indirect { expr, kind } => {
                let list = match kind {
                    IndirectKind::Plain => IND,
                    IndirectKind::X => IND_X,
                    IndirectKind::Y => IND_Y,
                    IndirectKind::StackY => IND_S_Y,
                };
                let (value, unresolved) = value_of(self, expr)?;
                let (value, force) = self.assumed(mn, value, unresolved, instr.suffix, false);
                sized(mn, list, value, !unresolved, self.hints(expr), force, floor)
            }
            Operand::IndirectLong { expr, y } => {
                let list = if *y { LONG_Y } else { LONG };
                let (value, unresolved) = value_of(self, expr)?;
                let (value, force) = self.assumed(mn, value, unresolved, instr.suffix, false);
                sized(mn, list, value, !unresolved, self.hints(expr), force, floor)
            }
            Operand::BlockMove(source, destination) => {
                if !has(mn, Mode::BlockMove) {
                    return fail("E0014", format!("`{mn}` does not take two bank operands"));
                }
                let (source, s_unresolved) = value_of(self, source)?;
                let (destination, d_unresolved) = value_of(self, destination)?;
                let known = !(s_unresolved || d_unresolved);
                if known && !((0..=255).contains(&source) && (0..=255).contains(&destination)) {
                    return fail("E0012", "bank numbers must be 0..255");
                }
                // The first operand byte is the destination bank, the second the source.
                chosen(
                    Mode::BlockMove,
                    (destination & 0xFF) | ((source & 0xFF) << 8),
                    floor,
                    known,
                )
            }
        }
    }

    /// A branch to `target`: 8-bit displacement, or (for `BRA`) promoted to `BRL`.
    fn branch(
        &mut self,
        mn: Mnemonic,
        target: i64,
        unresolved: bool,
        floor: u8,
    ) -> Result<Chosen, Fail> {
        let pc = self.label_pc();
        if has(mn, Mode::Relative) && floor == 0 {
            let disp = wrap_in_bank(target - (pc + 2), target, pc + 2);
            if unresolved || (-128..=127).contains(&disp) {
                return Ok(Chosen {
                    mnemonic: mn,
                    mode: Mode::Relative,
                    operand: disp,
                    class: 0,
                    known: !unresolved,
                });
            }
            if mn != Mnemonic::BRA {
                return fail(
                    "E0015",
                    format!(
                        "the branch target is {disp} bytes away but `{mn}` reaches only -128..127; branch over a `brl` or `jmp` instead"
                    ),
                );
            }
        }
        let long = if mn == Mnemonic::BRA {
            Mnemonic::BRL
        } else {
            mn
        };
        let disp = wrap_in_bank(target - (pc + 3), target, pc + 3);
        if !unresolved && !(-32768..=32767).contains(&disp) {
            return fail(
                "E0015",
                format!("the branch target is {disp} bytes away, beyond a 16-bit displacement"),
            );
        }
        Ok(Chosen {
            mnemonic: long,
            mode: Mode::RelativeLong,
            operand: disp,
            class: 1,
            known: !unresolved,
        })
    }
}

/// The CPU adds a branch displacement to the program counter within the bank, so a target in the
/// same bank that is more than 32 KB away is reached by wrapping round. Where the plain
/// displacement is out of the 16-bit range, use the wrapped one. (A target in another bank is
/// never reachable, and keeps its plain displacement so that the range check reports it.)
fn wrap_in_bank(disp: i64, target: i64, next: i64) -> i64 {
    if (-32768..=32767).contains(&disp) || target >> 16 != next >> 16 {
        return disp;
    }
    (disp + 32768).rem_euclid(65536) - 32768
}

/// What besides its value says how big an operand is.
#[derive(Clone, Copy)]
struct Hints {
    /// The hex digits it was written with.
    digits: Option<u8>,
    /// It is an address within the current bank: only the low 16 bits are the operand.
    bank_relative: bool,
    /// In an object, an operand that depends on an address is as wide as that address was
    /// declared (0 direct page, 1 absolute, 2 long), whatever its value turns out to be.
    fixed_class: Option<u8>,
    /// asar gives a name (not a number written out) the absolute form, whatever its value.
    prefer_abs: bool,
    /// asar: the bank the code is in; an address there needs only two bytes.
    code_bank: Option<i64>,
    /// A negative value is its two's complement in the operand's width.
    wrap_negative: bool,
    /// An address past 24 bits keeps its low 24 bits.
    wrap_big: bool,
}

/// For each store to a bare name, the names stored to afterwards in the same run of code: up to the
/// next label, section change, branch, jump, call or return.
fn stores_after(stmts: &[Stmt]) -> HashMap<usize, Vec<String>> {
    use Mnemonic::*;
    let store = |item: &Item| match item {
        Item::Instr(Instr {
            mnemonic: STA | STZ | STX | STY,
            operand:
                Operand::Plain {
                    expr: Expr::Name(n),
                    index: None,
                    ..
                },
            ..
        }) => Some(n.clone()),
        _ => None,
    };
    let mut out = HashMap::new();
    for (i, stmt) in stmts.iter().enumerate() {
        if store(&stmt.item).is_none() {
            continue;
        }
        let mut later = Vec::new();
        for next in &stmts[i + 1..] {
            match &next.item {
                Item::Label(_) | Item::Segment(_) => break,
                Item::Instr(instr)
                    if matches!(
                        instr.mnemonic,
                        BRA | BRL
                            | BCC
                            | BCS
                            | BEQ
                            | BNE
                            | BMI
                            | BPL
                            | BVC
                            | BVS
                            | JMP
                            | JML
                            | JSR
                            | JSL
                            | RTS
                            | RTL
                            | RTI
                            | BRK
                            | COP
                            | STP
                    ) =>
                {
                    break;
                }
                item => later.extend(store(item)),
            }
        }
        out.insert(i, later);
    }
    out
}

/// Pick the smallest form in `list` that holds `value` (never below `floor`), promoting
/// `JMP`/`JSR` to `JML`/`JSL` when only the long form will do.
fn sized(
    mn: Mnemonic,
    list: &ModeList,
    value: i64,
    known: bool,
    hints: Hints,
    force: Option<Force>,
    floor: u8,
) -> Result<Chosen, Fail> {
    if known && value < 0 && hints.fixed_class.is_none() && !hints.wrap_negative {
        return fail("E0012", format!("an address cannot be negative ({value})"));
    }
    let value = if hints.wrap_big && value > 0xFF_FFFF {
        value & 0xFF_FFFF
    } else {
        value
    };
    if known && value > 0xFF_FFFF && hints.fixed_class.is_none() {
        return fail(
            "E0012",
            format!("${value:X} is outside the 24-bit address space"),
        );
    }
    // (How big a negative number is, when it wraps: by its magnitude.)
    let size_value = if hints.wrap_negative && value < 0 {
        -value
    } else {
        value
    };
    let need = if let Some(class) = hints.fixed_class {
        // A forced size wins; the linker checks that the value fits.
        if force.is_some() { 0 } else { class }
    } else if !known || size_value <= 0xFF {
        0
    } else if size_value <= 0xFFFF
        || (hints.bank_relative && force != Some(Force::Long))
        || (hints.prefer_abs && hints.code_bank == Some(value >> 16))
    {
        1
    } else {
        2
    };
    // `$0012` was written with four digits: the programmer asked for an absolute address.
    let hinted = match hints.digits {
        Some(0..=2) | None => u8::from(hints.prefer_abs),
        Some(3..=4) => 1,
        Some(_) => 2,
    };
    if let Some(force) = force
        && need > force.class()
    {
        return fail(
            "E0012",
            format!(
                "${value:X} does not fit in a {}-byte operand",
                force.class() + 1
            ),
        );
    }
    let attempt = |want: u8| {
        let find = |m: Mnemonic| {
            list.iter()
                .find(|&&(mode, bytes)| {
                    let class = bytes - 1;
                    has(m, mode)
                        && if force.is_some() {
                            class == want
                        } else {
                            class >= want
                        }
                })
                .map(|&(mode, bytes)| (m, mode, bytes - 1))
        };
        // `jmp` to `jml` changes nothing on the stack.
        find(mn).or_else(|| promote(mn).and_then(find))
    };
    let base = force.map_or(need.max(floor), Force::class);
    let found = if force.is_none() {
        attempt(base.max(hinted)).or_else(|| attempt(base))
    } else {
        attempt(base)
    };
    match found {
        Some((mnemonic, mode, class)) => Ok(Chosen {
            mnemonic,
            mode,
            // A bank-relative address in a 16-bit operand: the bank byte is dropped.
            operand: if (hints.bank_relative || hints.code_bank.is_some()) && class < 2 {
                value
                    & if class == 0 && hints.code_bank.is_some() {
                        0xFF
                    } else {
                        0xFFFF
                    }
            } else {
                value
            },
            class,
            known,
        }),
        None if mn == Mnemonic::JSR && need == 2 => fail(
            "E0014",
            format!(
                "`jsr` reaches only the current bank, and ${value:X} is in another one: use `jsl` \
                 (and end the routine with `rtl`), or write `jsr` with the 16-bit address"
            ),
        ),
        None => fail(
            "E0014",
            format!(
                "`{mn}` has no addressing mode that takes this operand (${value:X} needs {} byte(s))",
                need + 1
            ),
        ),
    }
}
