//! Lowering: from the syntax trees of the entry file and everything it includes, to a flat list of
//! statements the assembler passes can run over. This is where `.include` and `.incbin` are
//! resolved (through the [`SourceLoader`]) and where every "this is not valid here" is reported.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rowan::{NodeOrToken, TextRange};

use crate::arch::Arch;
use crate::diag::{Diagnostic, DiagnosticSink, FileId, Span};
use crate::dialects::Dialect;
use crate::expr::{BinOp, Env, Expr, UnOp, parse_number, unescape};
use crate::lexer::lex;
use crate::opcodes_ext::Force;
use crate::parser::{Parse, ParseError};

use crate::source::SourceLoader;
use crate::syntax::{SyntaxKind, SyntaxNode, SyntaxToken};
use m65c816_isa::level::CpuLevel;
use m65c816_isa::names;

use crate::object::AddrSize;
use m65c816_isa::opcodes::{Mnemonic, Mode};

mod asar;
pub(crate) mod ca65;
mod frontend;
mod text;
mod wla;
mod wla_ascii;
mod wla_call;
mod wla_data;
mod wla_define;
mod wla_labels;
mod wla_macro;
mod wla_macro_text;
mod wla_math;
mod wla_object;
mod wla_size;
mod wla_table;
mod wla_types;

/// Text that has been parsed, so that reading it again (the next round, or the same macro text
/// again) does not repeat the work.
#[derive(Default)]
pub(crate) struct ParseCache {
    parsed: HashMap<String, Parse>,
    /// The same for text read as another CPU's (see `parser::parse_arch`).
    parsed_raw: HashMap<String, Parse>,
    /// Instructions' operands are kept as text: the CPU is not the 65816.
    pub raw: bool,
    /// The CPU a program starts as (`Options::arch`).
    pub arch: Arch,
    /// The language being read.
    pub dialect: Dialect,
    /// Native syntax with the dots left off (see `dialect`).
    pub dotless: bool,
    /// asar: the ROM being patched, for `read1()` and the like while reading.
    pub rom: Option<std::rc::Rc<[u8]>>,
    /// asar: text defines made before the program.
    pub text_defines: Vec<(String, String)>,
    /// ca65's `-U`: a name used but not defined is an import.
    pub auto_import: bool,
    /// The ROM-patching directives are on for native syntax too (`Options::rom_directives`).
    pub rom_directives: bool,
}

impl ParseCache {
    pub(crate) fn new(dialect: Dialect) -> Self {
        ParseCache {
            dialect,
            ..ParseCache::default()
        }
    }

    fn parse(&mut self, text: &str) -> Parse {
        let raw = self.raw;
        let map = if raw {
            &mut self.parsed_raw
        } else {
            &mut self.parsed
        };
        if let Some(found) = map.get(text) {
            return found.clone();
        }
        let parsed = crate::parser::parse_arch(text, self.dialect, raw);
        map.insert(text.to_string(), parsed.clone());
        parsed
    }
}

/// Includes nested deeper than this are an error (a cycle is caught earlier).
const MAX_INCLUDE_DEPTH: usize = 32;

/// The place a span is in the file the user wrote. In text a front end rewrote (`origin`), the
/// columns no longer match the original, so it is the whole of the same line there.
pub fn resolve_span(files: &[SourceFile], span: Span) -> Span {
    let Some(file) = files.get(span.file.0 as usize) else {
        return span;
    };
    let Some(origin) = file.origin else {
        return span;
    };
    let Some(original) = files.get(origin.0 as usize) else {
        return span;
    };
    let line = file.line_col(span.start).0 - 1;
    let start = original.line_start(line);
    let next = original.line_start(line + 1);
    let end = original.text[start..next]
        .trim_end_matches(['\n', '\r'])
        .len()
        + start;
    // A line whose text was not changed (only its indentation, which the rewriting drops) keeps
    // the exact place.
    let own_start = file.line_start(line);
    let own_end = file.line_start(line + 1);
    let own = file.text[own_start..own_end].trim_end_matches(['\n', '\r']);
    let written = &original.text[start..end];
    if !own.trim().is_empty() && own.trim() == written.trim() {
        let own_lead = own.len() - own.trim_start().len();
        let written_lead = written.len() - written.trim_start().len();
        let shift = |offset: u32| {
            let within = (offset as usize).saturating_sub(own_start + own_lead);
            let at = (start + written_lead + within).min(end);
            u32::try_from(at).unwrap_or(u32::MAX)
        };
        return Span {
            file: origin,
            start: shift(span.start),
            end: shift(span.end).max(shift(span.start)),
        };
    }
    Span {
        file: origin,
        start: u32::try_from(start).unwrap_or(u32::MAX),
        end: u32::try_from(end).unwrap_or(u32::MAX),
    }
}

/// A source file that was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
    /// The byte offset where each line starts, so that finding a line is a search, not a scan.
    line_starts: Vec<usize>,
    /// For text a front end made by rewriting the file `origin` (asar's defines and macros): the
    /// rewritten text keeps the line numbers of the original, so a place in it is shown as the
    /// same line of the original (see [`resolve_span`]).
    pub origin: Option<FileId>,
}

impl SourceFile {
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> Self {
        let text = text.into();
        let line_starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        SourceFile {
            name: name.into(),
            text,
            line_starts,
            origin: None,
        }
    }

    /// Text made from the file `origin` by a front end, with the same line numbers.
    pub fn derived(name: impl Into<String>, text: impl Into<String>, origin: FileId) -> Self {
        SourceFile {
            origin: Some(origin),
            ..SourceFile::new(name, text)
        }
    }

    /// The byte offset where the 0-based `line` starts (the end of the text if there is none).
    pub fn line_start(&self, line: usize) -> usize {
        self.line_starts
            .get(line)
            .copied()
            .unwrap_or(self.text.len())
    }

    /// The 1-based line and column (in characters) of a byte offset.
    pub fn line_col(&self, offset: u32) -> (usize, usize) {
        let offset = (offset as usize).min(self.text.len());
        let line = self.line_starts.partition_point(|&start| start <= offset);
        let line_start = self.line_starts[line - 1];
        (line, self.text[line_start..offset].chars().count() + 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Loc {
    pub file: FileId,
    pub range: TextRange,
}

impl Loc {
    pub fn span(self) -> Span {
        Span {
            file: self.file,
            start: self.range.start().into(),
            end: self.range.end().into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Index {
    X,
    Y,
    S,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndirectKind {
    /// `(e)`
    Plain,
    /// `(e,x)`
    X,
    /// `(e),y`
    Y,
    /// `(e,s),y`
    StackY,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Operand {
    None,
    Immediate(Expr),
    Plain {
        force: Option<Force>,
        expr: Expr,
        index: Option<Index>,
    },
    Indirect {
        expr: Expr,
        kind: IndirectKind,
    },
    IndirectLong {
        expr: Expr,
        y: bool,
    },
    BlockMove(Expr, Expr),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Instr {
    pub mnemonic: Mnemonic,
    /// Set by an alias that fixes the mode (`INA` is `INC A`).
    pub mode: Option<Mode>,
    /// From a `.b`/`.w`/`.l` suffix on the mnemonic.
    pub suffix: Option<Force>,
    pub operand: Operand,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DataItem {
    Value(Expr),
    Bytes(Vec<u8>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WidthChange {
    A8,
    A16,
    I8,
    I16,
}

/// What a `.export`, `.import` or `.global` says about its names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkKind {
    Export,
    Import,
    /// An export if this file defines it, else an import.
    Global,
}

/// A section as the source declares it (WLA-DX's `.SECTION`): see [`crate::placement`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SectionDecl {
    pub name: String,
    pub kind: crate::placement::Kind,
    /// `None`: the bank (or slot) in force when the section starts.
    pub bank: Option<u32>,
    pub slot: Option<u32>,
    /// `ORG` (an offset in the bank) or `ORGA` (a CPU address, when `org_is_address`).
    pub org: Option<Expr>,
    pub org_is_address: bool,
    /// `BASE`: the bank byte added for this section.
    pub base: Option<u32>,
    pub align: u32,
    pub offset: u32,
    pub priority: i32,
    /// `AFTER` or `APPENDTO`: the section this one follows.
    pub follows: Option<String>,
    /// A `.RAMSECTION`: it has addresses and no bytes.
    pub ram: bool,
    /// `RETURNORG`: when it ends, go back to where it started.
    pub return_org: bool,
}

/// What a memory-mapped ROM (WLA-DX's dialect) needs: the map, where code goes and the sections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SectionItem {
    /// `.MEMORYMAP` with `.ROMBANKS`: the slots and the banks.
    Map(crate::placement::MemoryMap),
    /// `.BANK n [SLOT m]`: code that follows (outside a section) is in this bank, from its start.
    Bank {
        bank: u32,
        slot: Option<u32>,
    },
    /// `.SLOT n`.
    Slot(u32),
    /// `.BASE n`: the byte added to the bank number in a label's bank byte.
    Base(u32),
    /// `.ORG` (an offset in the bank) or `.ORGA` (a CPU address in the slot).
    Org {
        org: Expr,
        is_address: bool,
    },
    Begin(SectionDecl),
    End,
    /// Bytes put in the finished ROM at a file offset (a SNES header field or vector), each
    /// evaluated at the end so that they may use labels.
    Patch {
        offset: u32,
        bytes: Vec<Expr>,
    },
    /// `.COMPUTESNESCHECKSUM`: the checksum and its complement go at this file offset (the
    /// complement first), computed from the finished ROM.
    Checksum {
        offset: u32,
    },
}

/// The items only asar's dialect makes: where code goes in a ROM and how it is mapped, free space,
/// and the settings that go with them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RomItem {
    /// asar's `base`: addresses count from here, but the bytes stay where they are.
    Base(Expr),
    /// asar's `pushpc` / `pullpc`: remember the position, and go back to it.
    BaseOff,
    /// asar's `freespace`/`freecode`/`freedata`: the code that follows goes where the ROM has room.
    FreeSpace {
        code: bool,
        align: bool,
        /// The block must fit in a bank (`incbin file -> label` need not).
        banks: bool,
    },
    /// `autoclean JML label` (opcode 0x5C), `JSL` (0x22) or `dl` (none): free the block the old
    /// ROM pointed to, and point at the new one.
    AutoClean(Option<u8>, Expr),
    /// asar's `skip n`: advance the address without writing.
    Skip(Expr),
    /// asar's `freespacebyte`: the byte that counts as empty, and that freed blocks are filled with.
    FreeSpaceByte(u8),
    /// `prot a, b`: the blocks that go with this one.
    Prot(Vec<Expr>),
    /// `autoclean address`: free the block at that address.
    FreeAt(Expr),
    PushPc,
    PullPc,
    /// asar's `pushbase` / `pullbase`: remember the address the program sees, and go back to it.
    PushBase,
    PullBase,
    /// asar's `lorom`, `hirom`, ...: how addresses map to the ROM file.
    Mapper(crate::rom::Mapper),
    /// asar's `check bankcross`: `None` (off), the full banks, or the half banks.
    BankCheck(Option<bool>),
    /// asar's `reset bytes` (false) and `reset freespaceuse` (true).
    ResetCounter(bool),
    /// asar's `optimize dp` (0 none, 1 ram, 2 always) and `optimize address` (0 default, 1 ram,
    /// 2 mirrors), `dpbase`, and `bank` (-1 auto, 0x100 noassume).
    OptimizeDp(u8),
    OptimizeAddress(u8),
    DpBase(i64),
    OptimizeBank(i64),
    /// asar's `pad`: fill (with a repeating pattern) until the address is reached.
    Pad(Expr, Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    /// `.export a, b: far`, `.importzp c`, ...: each name with its address size. Only an
    /// object file makes use of them.
    Link {
        kind: LinkKind,
        names: Vec<(String, AddrSize)>,
    },
    Label(String),
    Assign(String, Expr),
    Org(Expr),
    /// `assert`: an error (or, for ca65's `warning`, a warning) if the condition is false.
    Assert(Expr, String, bool),
    /// `.test "name"`: a unit test starts here (run by `as65c816 test`).
    /// `.assume dp, X` / `.assume dbr, X` / `.assume off`: what the direct page register and the
    /// data bank register hold, so that addresses are sized and encoded to match.
    Assume(String, Option<Expr>),
    TestStart(String),
    /// `.endtest`: the test's code ends here; the CPU stops when it gets to this address.
    TestEnd,
    /// `.expect reg, value` (or `.expect mem, address, value`): what a test checks at its end.
    Expect(String, Option<Expr>, Expr),
    /// asar's `warn` (a warning) and `print` (a note): text and numbers, shown on the last pass.
    Message {
        warn: bool,
        pieces: Vec<MessagePiece>,
    },
    /// The warnings that are switched off from here on (`warnings disable Wname`), by lower-case
    /// name.
    Warnings(Vec<String>),
    Segment(String),
    Data {
        width: u8,
        items: Vec<DataItem>,
    },
    /// `.align n[, fill]`: pad to a multiple of `n`.
    Align {
        boundary: Expr,
        fill: Option<Expr>,
    },
    Space {
        count: Expr,
        fill: Option<Expr>,
    },
    Width(WidthChange),
    /// `.p02` / `.pc02` / `.p816`: the instruction set from here on.
    Cpu(CpuLevel),
    /// An instruction of another CPU (`arch`): the ways it can be encoded, smallest first.
    Fields(Vec<Candidate>),
    /// Where this is, for a read-time `.if` that asked for `*`: the assembler notes the address
    /// and the next round of reading uses it.
    Probe(usize),
    Bytes(Vec<u8>),
    Instr(Instr),
    /// What patching a ROM needs (asar's dialect): see [`RomItem`].
    Rom(RomItem),
    /// What WLA-DX's dialect makes: banks, slots and sections.
    Section(SectionItem),
    /// WLA-DX's `.16BIT` (1) and `.24BIT` (2): an operand that is not given a size is at least
    /// this big (an absolute or a long address). `.8BIT` (0) goes back to sizing by value.
    OperandFloor(u8),
    /// An `.if` that only the assembler can decide (it depends on an address).
    Late(LateIf),
}

/// The parts of a conditional block that is decided on each pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LateIf {
    If(Expr),
    ElseIf(Expr),
    Else,
    End,
}

/// asar's `arch spc700-inline`: SPC code in the middle of a 65816 program, in blocks.
pub(crate) struct SpcInline {
    open: Option<String>,
    startpos: Expr,
    loc: Loc,
}

/// One encoding of an instruction of another CPU, with its operand expressions read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub bytes: Vec<u8>,
    pub fields: Vec<CandidateField>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CandidateField {
    pub expr: Expr,
    pub width: u8,
    pub kind: crate::arch::FieldKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stmt {
    pub loc: Loc,
    pub item: Item,
}

pub(crate) struct Lowered {
    pub files: Vec<SourceFile>,
    pub stmts: Vec<Stmt>,
    pub errors: usize,
}

/// Read `entry` and everything it includes. `defines` are `-D NAME=VALUE` constants.
pub(crate) fn lower(
    entry: &str,
    objects: &[String],
    loader: &dyn SourceLoader,
    sink: &mut dyn DiagnosticSink,
    defines: &[(String, i64)],
    probes: &HashMap<usize, i64>,
    cache: &mut ParseCache,
) -> Lowered {
    cache.raw = cache.arch != Arch::W65816;
    let mut lowerer = Lowerer {
        arch: cache.arch,
        loader,
        sink,
        files: Vec::new(),
        stmts: Vec::new(),
        errors: 0,
        stack: Vec::new(),
        consts: HashMap::new(),
        known: HashSet::new(),
        macros: HashMap::new(),
        conds: Vec::new(),
        scope: String::new(),
        scope_path: Vec::new(),
        anon_scopes: 0,
        probes,
        cache,
        probe_count: 0,
        mutables: HashMap::new(),
        alias: HashMap::new(),
        eq_aliases: HashSet::new(),
        expansions: 0,
        expansion_depth: 0,
        once: HashSet::new(),
        cpu: CpuLevel::W65C816,
        ended: false,
        used: HashSet::new(),
        asize: 8,
        isize: 8,
        in_macpack: false,
        segment: None,
        cpu_stack: Vec::new(),
        seg_stack: Vec::new(),
        macro_rest: Vec::new(),
        warn_stack: Vec::new(),
        warn_off: Vec::new(),
        referenced: Vec::new(),
        referenced_set: HashSet::new(),
        ca_defines: Rc::new(HashMap::new()),
        exit_macro: false,
        outer_scopes: Vec::new(),
        no_cpu: false,
        anon_count: 0,
        mute: 0,
        wla: wla::WlaState::default(),
        asar: asar::AsarState {
            anonymous: HashMap::new(),
            anon_prefix: String::new(),
            defines: HashMap::new(),
            macros: HashMap::new(),
            functions: HashMap::new(),
            fill_pattern: vec![0],
            pad_pattern: vec![0],
            math_pri: false,
            math_round: false,
            default_math_pri: false,
            default_math_round_off: false,
            ns_list: Vec::new(),
            ns_nested: false,
            ns_saved: Vec::new(),
            mapper: crate::rom::Mapper::default(),
            sublabels: Vec::new(),
            structs: HashMap::new(),
            char_table: HashMap::new(),
            xkas: false,
            macro_calls: 0,
            repeat_next: None,
            struct_pos: 0x8000,
            table_stack: Vec::new(),
            cur_struct: None,
            spc_blocks: Vec::new(),
            spc_inline: None,
            spc_count: 0,
        },
    };
    if lowerer.cache.dialect.has_text_defines() {
        // What asar defines for every program.
        lowerer
            .asar
            .defines
            .insert("assembler".into(), "asar".into());
        lowerer
            .asar
            .defines
            .insert("assembler_ver".into(), "10901".into());
        for (name, value) in lowerer.cache.text_defines.clone() {
            lowerer.asar.defines.insert(name, value);
        }
    }
    for (name, value) in defines {
        lowerer.consts.insert(name.clone(), *value);
        lowerer.known.insert(name.clone());
        // Entry is loaded first, so it will be file 0 (used only to locate a duplicate-define error).
        let loc = Loc {
            file: FileId(0),
            range: TextRange::default(),
        };
        let item = Item::Assign(
            name.clone(),
            Expr::Num {
                value: *value,
                digits: None,
            },
        );
        lowerer.stmts.push(Stmt { loc, item });
    }
    if !objects.is_empty() {
        for name in std::iter::once(entry).chain(objects.iter().map(String::as_str)) {
            if let Ok(loaded) = loader.load(name, None)
                && let Ok(text) = String::from_utf8(loaded.bytes)
            {
                lowerer
                    .wla
                    .linked
                    .extend(wla_object::exported_fractions(&text));
            }
        }
        let linked = lowerer.wla.linked.clone();
        lowerer.wla.text_defines.extend(linked);
    }
    // Files that only define things go first: what they export is known to the files that use it
    // (the linker works those out before it places anything).
    let mut order: Vec<&str> = std::iter::once(entry)
        .chain(objects.iter().map(String::as_str))
        .collect();
    if !objects.is_empty() {
        let places = |name: &str| {
            loader.load(name, None).is_ok_and(|l| {
                let text = String::from_utf8_lossy(&l.bytes).to_ascii_lowercase();
                [".section", ".ramsection", ".db", ".dw", ".dl"]
                    .iter()
                    .any(|d| text.contains(d))
            })
        };
        order.sort_by_key(|name| places(name));
    }
    for (i, name) in order.into_iter().enumerate() {
        if i > 0 {
            lowerer.next_object(defines);
        }
        lowerer.file(name, None, None);
    }
    lowerer.asar_spc_finish();
    if lowerer.cache.auto_import {
        let names: Vec<(String, AddrSize)> = lowerer
            .referenced
            .iter()
            .filter(|n| !lowerer.known.contains(*n) && !lowerer.consts.contains_key(*n))
            .map(|n| (n.clone(), AddrSize::Absolute))
            .collect();
        if !names.is_empty() {
            let loc = Loc {
                file: FileId(0),
                range: TextRange::default(),
            };
            lowerer.stmts.push(Stmt {
                loc,
                item: Item::Link {
                    kind: LinkKind::Import,
                    names,
                },
            });
        }
    }
    if !lowerer.warn_stack.is_empty() {
        lowerer.error("E0003", "`warnings push` without a `warnings pull`", None);
    }
    Lowered {
        files: lowerer.files,
        stmts: lowerer.stmts,
        errors: lowerer.errors,
    }
}

/// A macro, with its body cut up once, so that calling it is just putting the pieces together.
struct MacroDef {
    params: Vec<String>,
    /// The `.local` names.
    locals: Vec<String>,
    pieces: Vec<Piece>,
}

enum Piece {
    Text(String),
    /// The call's argument with this number.
    Param(usize),
    /// A `.local` name, which becomes a different symbol on each call.
    Local(usize),
}

impl MacroDef {
    fn new(params: Vec<String>, body: &str) -> Self {
        let tokens = lex(body);
        // `.local a, b` makes those names private to each call.
        let mut locals: Vec<String> = Vec::new();
        let mut in_local = false;
        for token in &tokens {
            match token.kind {
                SyntaxKind::DotIdent if token.text.eq_ignore_ascii_case(".local") => {
                    in_local = true;
                }
                SyntaxKind::Newline => in_local = false,
                SyntaxKind::Ident if in_local && !locals.iter().any(|l| l == token.text) => {
                    locals.push(token.text.to_string());
                }
                _ => {}
            }
        }
        let mut pieces: Vec<Piece> = Vec::new();
        let mut in_local = false;
        for token in &tokens {
            match token.kind {
                SyntaxKind::DotIdent if token.text.eq_ignore_ascii_case(".local") => {
                    in_local = true;
                    continue;
                }
                SyntaxKind::Newline => in_local = false,
                _ => {}
            }
            if in_local {
                continue; // the `.local` line itself
            }
            let special = (token.kind == SyntaxKind::Ident)
                .then(|| {
                    params
                        .iter()
                        .position(|p| p == token.text)
                        .map(Piece::Param)
                        .or_else(|| {
                            locals
                                .iter()
                                .position(|l| l == token.text)
                                .map(Piece::Local)
                        })
                })
                .flatten();
            match (special, pieces.last_mut()) {
                (Some(piece), _) => pieces.push(piece),
                (None, Some(Piece::Text(text))) => text.push_str(token.text),
                (None, _) => pieces.push(Piece::Text(token.text.to_string())),
            }
        }
        MacroDef {
            params,
            locals,
            pieces,
        }
    }
}

/// A macro or `.rept` body being collected.
struct Collect {
    /// `Some((name, params))` for a macro; `None` for `.rept`.
    macro_def: Option<(String, Vec<String>)>,
    count: i64,
    body: String,
    /// Nested `.rept`s inside a `.rept`.
    depth: usize,
    loc: Loc,
    /// `Some((is_enum, name))` for a `.struct` or `.enum`.
    block: Option<(bool, String)>,
    /// `.repeat n, i`: the name that stands for the count so far.
    counter: Option<String>,
}

/// One `.if` level.
struct Cond {
    /// Is the enclosing code being assembled?
    parent_active: bool,
    /// Has a branch of this `.if` already been taken?
    taken: bool,
    active: bool,
    seen_else: bool,
    /// Decided by the assembler (see [`LateIf`]): every branch is read.
    late: bool,
}

/// Macro expansions nested deeper than this are an error.
const MAX_EXPANSION_DEPTH: usize = 32;

struct Lowerer<'a> {
    /// What only asar's dialect uses (see [`asar::AsarState`]).
    asar: asar::AsarState,
    /// What only WLA-DX's dialect uses (see [`wla::WlaState`]).
    wla: wla::WlaState,
    loader: &'a dyn SourceLoader,
    sink: &'a mut dyn DiagnosticSink,
    files: Vec<SourceFile>,
    stmts: Vec<Stmt>,
    errors: usize,
    /// The names of the files being included, outermost first.
    stack: Vec<String>,
    /// Constants known while reading (`-D`, and `=` equates that need no labels): what `.if` can see.
    consts: HashMap<String, i64>,
    /// Every name defined so far (for `.ifdef`).
    known: HashSet<String>,
    macros: HashMap<String, Rc<MacroDef>>,
    conds: Vec<Cond>,
    /// The scope of `@local` names: the last global label, plus a suffix inside macro expansions.
    scope: String,
    /// ca65's `.scope` and `.proc`: the names of the ones that are open, outermost first, and how
    /// many unnamed ones there have been.
    scope_path: Vec<String>,
    anon_scopes: usize,
    /// Addresses found by the last round of assembling, for `.if` and friends that ask for `*`.
    probes: &'a HashMap<usize, i64>,
    cache: &'a mut ParseCache,
    probe_count: usize,
    /// Symbols that can be set again (`name .set v`, `name := v`): how many times so far.
    /// Each setting is its own symbol (`name#1`, `name#2`), and `alias` says which one a name means now.
    mutables: HashMap<String, usize>,
    alias: HashMap<String, String>,
    /// Words made to mean `=` by `.define word =`, as in `carry equ 1`.
    eq_aliases: HashSet<String>,
    expansions: usize,
    expansion_depth: usize,
    /// The CPU the instructions are for (`arch`).
    arch: Arch,
    /// Files that said `includeonce`.
    once: HashSet<String>,
    /// The CPU and segment now, and those saved by `.pushcpu` and `.pushseg`.
    cpu: CpuLevel,
    /// `.end` has been read.
    ended: bool,
    /// Names used in an expression so far (what `.referenced` asks).
    used: HashSet<String>,
    /// The register widths as ca65 follows them while reading: 8 or 16.
    asize: i64,
    isize: i64,
    /// A `.macpack` is being read.
    in_macpack: bool,
    segment: Option<String>,
    cpu_stack: Vec<CpuLevel>,
    seg_stack: Vec<Option<String>>,
    /// The extra arguments (`...`) of the macros being run.
    macro_rest: Vec<Vec<String>>,
    /// `warnings push` without `pull` yet.
    warn_stack: Vec<Vec<String>>,
    /// The warnings that are switched off now.
    warn_off: Vec<String>,
    /// Every name an expression used, in the order first used (for `auto_import`).
    referenced: Vec<String>,
    referenced_set: HashSet<String>,
    /// ca65's `.define`s.
    ca_defines: ca65::Defines,
    /// `.exitmacro` was read: the rest of this expansion is skipped.
    exit_macro: bool,
    /// The scopes macros were called in (see `scoped`).
    outer_scopes: Vec<String>,
    /// ca65's `.setcpu "none"`: macros may be named like instructions.
    no_cpu: bool,
    /// ca65's unnamed labels (`:`) defined so far.
    anon_count: usize,
    /// Errors are not reported while this is above 0.
    mute: u32,
}

/// An `spcblock` that is open: the CPU to go back to, the label at its end, where it began, and the
/// namespaces that were in force.
type SpcBlock = (Arch, String, Loc, (Vec<String>, bool));

/// One part of a `print` or `warn`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessagePiece {
    Text(String),
    /// A number: in this radix (2, 10 or 16; 0 is a decimal fraction), at least this many digits
    /// (or this many places).
    Number(Expr, u32, usize),
    /// asar's `bytes` (false) or `freespaceuse` (true): how much has been written so far.
    Counter(bool),
}

/// Is there a decimal point in a number of the text (`0.5`)?
fn has_decimal_point(text: &str) -> bool {
    text.as_bytes()
        .windows(3)
        .any(|w| w[0].is_ascii_digit() && w[1] == b'.' && w[2].is_ascii_digit())
}

fn is_expr(kind: SyntaxKind) -> bool {
    use SyntaxKind::*;
    matches!(
        kind,
        Literal | NameRef | Call | PcRef | StringLit | Unary | Binary | Paren | ErrorNode
    )
}

/// The first token child that is not whitespace, a comment or a newline.
/// A path without `.` and `x/..` parts, so that one file has one name.
fn normalize_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "." => {}
            ".." if parts.last().is_some_and(|p| *p != ".." && !p.is_empty()) => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// A directive's name as this assembler knows it: lower case, with the dot (asar writes `org`,
/// `incsrc`).
fn canonical_directive(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let name = lower.strip_prefix('.').unwrap_or(&lower);
    match name {
        "incsrc" => ".include".to_string(),
        // ca65's other names for the data directives.
        "addr" => ".word".to_string(),
        "byt" => ".byte".to_string(),
        "dword" => ".dd".to_string(),
        "mac" => ".macro".to_string(),
        "delmac" => ".delmacro".to_string(),
        "repeat" => ".rept".to_string(),
        "endrepeat" | "endrep" => ".endr".to_string(),
        "endmac" => ".endmacro".to_string(),
        "exitmac" => ".exitmacro".to_string(),
        _ => format!(".{name}"),
    }
}

/// `.paramcount` in a macro body: how many arguments the call gave.
fn replace_paramcount(text: &str, count: usize) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.to_ascii_lowercase().find(".paramcount") {
        out.push_str(&rest[..at]);
        out.push_str(&count.to_string());
        rest = &rest[at + ".paramcount".len()..];
    }
    out.push_str(rest);
    out
}

fn num(value: i64) -> Expr {
    Expr::Num {
        value,
        digits: None,
    }
}

fn first_significant(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .find(|t| !t.kind().is_trivia() && t.kind() != SyntaxKind::Newline)
}

fn token_of(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .find(|t| t.kind() == kind)
}

fn strip_quotes(text: &str) -> &str {
    text.get(1..text.len().saturating_sub(1)).unwrap_or("")
}

impl Lowerer<'_> {
    fn error(&mut self, code: &'static str, message: impl Into<String>, loc: Option<Loc>) {
        if self.mute > 0 {
            return;
        }
        let mut diagnostic = Diagnostic::error(code, message);
        if let Some(loc) = loc {
            diagnostic = diagnostic.with_span(loc.span());
        }
        self.errors += 1;
        self.sink.report(diagnostic);
    }

    fn file(&mut self, request: &str, including: Option<&str>, at: Option<Loc>) {
        if self.stack.len() >= MAX_INCLUDE_DEPTH {
            self.error(
                "E0005",
                format!("includes are nested more than {MAX_INCLUDE_DEPTH} deep"),
                at,
            );
            return;
        }
        let loaded = match self.loader.load(request, including) {
            Ok(loaded) => loaded,
            Err(e) => {
                self.error("E0004", e.to_string(), at);
                return;
            }
        };
        let key = normalize_path(&loaded.name);
        if self.once.contains(&key) {
            return;
        }
        if self.stack.contains(&loaded.name) {
            self.error("E0005", format!("`{}` includes itself", loaded.name), at);
            return;
        }
        let Ok(text) = String::from_utf8(loaded.bytes) else {
            self.error("E0004", format!("`{}` is not valid UTF-8", loaded.name), at);
            return;
        };
        let id = FileId(u32::try_from(self.files.len()).unwrap_or(u32::MAX));
        self.stack.push(loaded.name.clone());
        // The one place a dialect takes over reading a file: its front end gets the text and
        // lowers it into statements.
        frontend::for_dialect(self.cache.dialect).read(self, id, text, &loaded.name);
        self.stack.pop();
    }

    fn statement(&mut self, node: &SyntaxNode, loc: Loc, current: &str) -> Option<Item> {
        match node.kind() {
            SyntaxKind::Label
                if matches!(
                    first_significant(node)?.kind(),
                    SyntaxKind::Plus | SyntaxKind::Minus
                ) =>
            {
                let text: String = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .map(|t| t.text().to_string())
                    .filter(|t| t != ":")
                    .collect();
                let count = self.asar.anonymous.entry(text.clone()).or_insert(0);
                *count += 1;
                let name = format!("\u{1}{}{text}{count}", self.asar.anon_prefix);
                self.known.insert(name.clone());
                Some(Item::Label(name))
            }
            SyntaxKind::Label if self.cache.dialect.has_namespaced_names() => {
                let words: Vec<String> = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .filter(|t| matches!(t.kind(), SyntaxKind::Ident | SyntaxKind::DotIdent))
                    .map(|t| t.text().to_string())
                    .collect();
                let global = words.len() > 1 && words[0].eq_ignore_ascii_case("global");
                let plain = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .any(|t| t.kind() == SyntaxKind::Hash);
                let name = self.asar_define_label(words.last()?, global, plain);
                self.known.insert(name.clone());
                Some(Item::Label(name))
            }
            SyntaxKind::Label => {
                let name = first_significant(node)?.text().to_string();
                let qualified = self.in_scope(&name);
                if !name.starts_with('@') && !name.starts_with("__anon") {
                    self.scope = qualified.clone(); // `@local` names belong to the last global label
                }
                let name = self.scoped(&name);
                let name = self.in_scope(&name);
                self.known.insert(name.clone());
                Some(Item::Label(name))
            }
            SyntaxKind::Assign => {
                let mut words = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .filter(|t| t.kind() != SyntaxKind::Whitespace);
                let first = words.next()?;
                let name = if self.cache.dialect.has_namespaced_names() {
                    self.asar_define_label(first.text(), false, false)
                } else {
                    let scoped = self.scoped(first.text());
                    self.in_scope(&scoped)
                };
                let op = words.next()?;
                let mutable =
                    op.kind() == SyntaxKind::ColonEq || op.text().eq_ignore_ascii_case(".set");
                self.assign(name, &node.children().next()?, mutable, loc)
            }
            SyntaxKind::Instruction => {
                self.follow_widths(node);
                self.instruction(node, loc)
            }
            SyntaxKind::Directive => {
                let item = self.directive(node, loc, current);
                // What `.pushcpu` and `.pushseg` will save.
                match &item {
                    Some(Item::Cpu(level)) => self.cpu = *level,
                    Some(Item::Segment(name)) => self.segment = Some(name.clone()),
                    _ => {}
                }
                item
            }
            // An ErrorNode: already reported by the parser.
            _ => None,
        }
    }

    /// `name = value`, or (`mutable`) `name .set value`, which may be done again later.
    fn assign(
        &mut self,
        name: String,
        value: &SyntaxNode,
        mutable: bool,
        loc: Loc,
    ) -> Option<Item> {
        let value = self.expr(value, loc)?;
        if mutable {
            if self.known.contains(&name) && !self.mutables.contains_key(&name) {
                self.error(
                    "E0010",
                    format!("`{name}` is already defined, so it cannot be set again"),
                    Some(loc),
                );
                return None;
            }
            // The value has to be known now: what a later `.if` sees is the value at that point.
            let known = self.known_value(&value, loc)?;
            let count = self.mutables.entry(name.clone()).or_insert(0);
            *count += 1;
            let internal = format!("{name}#{count}");
            self.consts.insert(internal.clone(), known);
            self.known.insert(name.clone());
            self.known.insert(internal.clone());
            self.alias.insert(name, internal.clone());
            let value = Expr::Num {
                value: known,
                digits: None,
            };
            return Some(Item::Assign(internal, value));
        }
        self.known.insert(name.clone());
        let env = Env {
            symbols: &self.consts,
            pc: 0,
            lenient: false,
            funcs: None,
        };
        // (`here = *` is an address: not something `.if` may see.)
        if !value.uses_pc()
            && let Ok(known) = value.eval(&env, &mut false)
        {
            self.consts.insert(name.clone(), known);
        }
        Some(Item::Assign(name, value))
    }

    /// `.define NAME =`: from now on `label NAME value` means `label = value`.
    fn define(&mut self, node: &SyntaxNode, loc: Loc) {
        let words: Vec<_> = node
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() != SyntaxKind::Whitespace)
            .skip(1)
            .collect();
        match words.as_slice() {
            [name, op] if name.kind() == SyntaxKind::Ident && op.kind() == SyntaxKind::Eq => {
                self.eq_aliases.insert(name.text().to_ascii_lowercase());
            }
            _ => self.error(
                "E0003",
                "only `.define NAME =` is supported (a word that means `=`)",
                Some(loc),
            ),
        }
    }

    /// A name defined now, with the open `.scope`s in front of it (`Outer::Inner::name`). Cheap
    /// locals and the unnamed-label names are left alone, and a leading `::` means the outermost.
    fn in_scope(&self, name: &str) -> String {
        if let Some(bare) = name.strip_prefix("::") {
            return bare.to_string();
        }
        if self.scope_path.is_empty() || name.starts_with('@') || name.contains('\u{1}') {
            return name.to_string();
        }
        format!("{}::{name}", self.scope_path.join("::"))
    }

    /// What a name used now may mean: in the innermost `.scope`, in the one around it, and so on out
    /// to the top. A name already defined in one of them is that one; one that is not yet (it may
    /// come later) is each of them in turn, innermost first.
    fn in_scope_ref(&self, name: &str) -> String {
        if let Some(bare) = name.strip_prefix("::") {
            return bare.to_string();
        }
        if self.scope_path.is_empty() || name.starts_with('@') || name.contains('\u{1}') {
            return name.to_string();
        }
        let mut candidates: Vec<String> = (1..=self.scope_path.len())
            .rev()
            .map(|k| format!("{}::{name}", self.scope_path[..k].join("::")))
            .collect();
        candidates.push(name.to_string());
        if let Some(found) = candidates
            .iter()
            .find(|c| self.known.contains(*c) || self.alias.contains_key(*c))
        {
            return found.clone();
        }
        candidates.join("\u{2}")
    }

    /// `@local` names get the current scope in front, so they cannot clash across scopes.
    fn scoped(&self, name: &str) -> String {
        // `@__outerK_name`: a cheap local that a macro was given, in the scope of the call.
        if let Some(rest) = name.strip_prefix("@__outer")
            && let Some((k, bare)) = rest.split_once('_')
            && let Ok(k) = k.parse::<usize>()
            && let Some(scope) = self.outer_scopes.get(k)
        {
            return format!("{scope}@{bare}");
        }
        if name.starts_with('@') {
            format!("{}{}", self.scope, name)
        } else {
            name.to_string()
        }
    }

    // --- the line-by-line driver: conditionals, macros, repeats ---

    fn active(&self) -> bool {
        !self.ended && self.conds.last().is_none_or(|c| c.active)
    }

    /// Lower every line of a parsed file (or macro expansion).
    /// `errors` are the parser's complaints: each is reported only if its line is reached for real,
    /// not when it is in a skipped `.if` branch. (A macro body is reported where it is written, and
    /// again each time it is called.)
    fn run(&mut self, id: FileId, root: SyntaxNode, errors: Vec<ParseError>, current: &str) {
        let cond_base = self.conds.len();
        let mut collect: Option<Collect> = None;
        for line in root.children() {
            let orig_range = line.text_range();
            let mut loc = Loc {
                file: id,
                range: orig_range,
            };
            let mut line = line;
            let classify = |line: &SyntaxNode| {
                let label = line.children().find(|n| n.kind() == SyntaxKind::Label);
                let item = line.children().find(|n| {
                    matches!(
                        n.kind(),
                        SyntaxKind::Instruction | SyntaxKind::Directive | SyntaxKind::Assign
                    )
                });
                let directive = item
                    .as_ref()
                    .filter(|n| n.kind() == SyntaxKind::Directive)
                    .and_then(first_significant)
                    .map(|t| canonical_directive(t.text()));
                (label, item, directive)
            };
            let (mut label, mut item, mut directive_name) = classify(&line);
            // ca65: the text-level language, done before the line is read as a statement.
            let mut rewritten: Option<Vec<ParseError>> = None;
            let eligible = self.active()
                || (directive_name.as_deref() == Some(".elseif")
                    && self
                        .conds
                        .last()
                        .is_some_and(|c| c.parent_active && !c.taken));
            if self.cache.dialect.has_native_macro_rules() && collect.is_none() && eligible {
                let name = directive_name.as_deref();
                match name {
                    Some(d @ (".define" | ".undef" | ".undefine")) => {
                        let d = if d == ".undefine" { ".undef" } else { d };
                        self.ca_define_line(&line.text().to_string(), d, loc);
                        continue;
                    }
                    Some(".feature" | ".linecont" | ".smart") => continue,
                    Some(".exitmacro") => {
                        self.exit_macro = true;
                        break;
                    }
                    Some(".macro" | ".endmacro") => {}
                    _ => match self.ca_rewrite(&line.text().to_string(), name, loc) {
                        ca65::Rewrite::Skip => {}
                        ca65::Rewrite::Invoke(name, args) => {
                            self.invoke(&name, args, loc);
                            continue;
                        }
                        ca65::Rewrite::LabelInvoke(label, name, args) => {
                            let parsed = self.cache.parse(&format!("{label}\n"));
                            if let Some(node) = parsed.syntax().children().next()
                                && let (Some(l), _, _) = classify(&node)
                                && let Some(item) = self.statement(&l, loc, current)
                            {
                                self.stmts.push(Stmt { loc, item });
                            }
                            self.invoke(&name, args, loc);
                            continue;
                        }
                        ca65::Rewrite::Text(text) => {
                            let parsed = self.cache.parse(&format!("{text}\n"));
                            let Some(node) = parsed.syntax().children().next() else {
                                continue;
                            };
                            line = node;
                            rewritten = Some(parsed.errors);
                            (label, item, directive_name) = classify(&line);
                        }
                    },
                }
            }
            let rw = rewritten.is_some();
            let at = |range: TextRange| if rw { orig_range } else { range };
            // (ca65: a macro body is text until it is called, and may use `{}` and the like.)
            let in_body = collect.as_ref().is_some_and(|c| c.block.is_none())
                && self.cache.dialect.has_native_macro_rules()
                && (ca65::is_text_level(&line.text().to_string())
                    || self.ca_uses_define(&line.text().to_string()));
            if self.active() && !in_body {
                if let Some(found) = &rewritten {
                    for e in found {
                        self.error("E0001", e.message.clone(), Some(loc));
                    }
                } else {
                    for e in errors
                        .iter()
                        .filter(|e| line.text_range().contains_range(e.range))
                    {
                        self.error(
                            "E0001",
                            e.message.clone(),
                            Some(Loc {
                                file: id,
                                range: e.range,
                            }),
                        );
                    }
                }
            }
            loc.range = at(line.text_range());
            let directive = directive_name.as_deref();

            // Collecting the body of a macro or a `.rept`: keep the text, until its end.
            if let Some(c) = collect.as_mut() {
                let rept = c.macro_def.is_none() && c.block.is_none();
                match directive {
                    Some(".endstruct" | ".endenum") if c.block.is_some() => {
                        let done = collect.take().expect("collecting");
                        self.finish_block(done);
                        continue;
                    }
                    Some(".rept") if rept => c.depth += 1,
                    Some(".endr") if rept && c.depth > 0 => c.depth -= 1,
                    Some(".endr") if rept => {
                        let done = collect.take().expect("collecting");
                        self.repeat(done, current);
                        continue;
                    }
                    Some(".endm" | ".endmacro") if c.macro_def.is_some() => {
                        let done = collect.take().expect("collecting");
                        let (name, params) = done.macro_def.expect("macro");
                        if name.is_empty() {
                            continue; // refused when it started
                        }
                        self.macros.insert(
                            name.to_ascii_lowercase(),
                            Rc::new(MacroDef::new(params, &done.body)),
                        );
                        continue;
                    }
                    Some(".macro") => {
                        self.error(
                            "E0003",
                            "macros cannot be defined inside macros or repeats",
                            Some(loc),
                        );
                    }
                    _ => {}
                }
                c.body.push_str(&line.text().to_string());
                continue;
            }

            if let (Some(name), Some(node)) = (directive, item.as_ref())
                && matches!(
                    name,
                    ".if"
                        | ".ifdef"
                        | ".ifndef"
                        | ".ifblank"
                        | ".ifnblank"
                        | ".ifconst"
                        | ".ifp02"
                        | ".ifp02x"
                        | ".ifpc02"
                        | ".ifpsc02"
                        | ".ifp816"
                        | ".ifpce02"
                        | ".ifpdtv"
                        | ".ifpm740"
                        | ".ifp4510"
                        | ".ifp45gs02"
                        | ".ifp6280"
                        | ".ifpsweet16"
                        | ".ifpwc02"
                        | ".elseif"
                        | ".else"
                        | ".endif"
                )
            {
                self.conditional(name, node, loc);
                continue;
            }
            if !self.active() {
                continue;
            }
            if let (Some(label), Some(instr)) = (&label, &item)
                && instr.kind() == SyntaxKind::Instruction
                && first_significant(instr)
                    .is_some_and(|w| self.eq_aliases.contains(&w.text().to_ascii_lowercase()))
            {
                let loc = Loc {
                    file: id,
                    range: at(line.text_range()),
                };
                let value = instr
                    .children()
                    .find(|c| c.kind() == SyntaxKind::OperandPlain)
                    .and_then(|o| o.children().find(|c| is_expr(c.kind())));
                match (first_significant(label), value) {
                    (Some(name), Some(value)) => {
                        let name = self.scoped(name.text());
                        if let Some(item) = self.assign(name, &value, false, loc) {
                            self.stmts.push(Stmt { loc, item });
                        }
                    }
                    _ => self.error("E0003", "expected a value after this word", Some(loc)),
                }
                continue;
            }
            if let Some(label) = label {
                let label_loc = Loc {
                    file: id,
                    range: at(label.text_range()),
                };
                if let Some(item) = self.statement(&label, label_loc, current) {
                    self.stmts.push(Stmt {
                        loc: label_loc,
                        item,
                    });
                }
            }
            let Some(item) = item else { continue };
            let item_loc = Loc {
                file: id,
                range: at(item.text_range()),
            };
            match directive {
                Some(".macro") => collect = self.start_macro(&item, item_loc),
                Some(".rept") => collect = self.start_rept(&item, item_loc),
                Some(name @ (".struct" | ".enum")) => {
                    collect = self.start_block(name == ".enum", &item, item_loc);
                }
                Some(".endm" | ".endmacro" | ".endr" | ".endstruct" | ".endenum") => {
                    self.error(
                        "E0003",
                        "this has no matching `.macro`, `.rept`, `.struct` or `.enum`",
                        Some(item_loc),
                    );
                }
                _ => {
                    if let Some(statement) = self.statement(&item, item_loc, current) {
                        self.stmts.push(Stmt {
                            loc: item_loc,
                            item: statement,
                        });
                    }
                }
            }
        }
        if self.exit_macro {
            self.exit_macro = false;
            self.conds.truncate(cond_base);
            return;
        }
        if let Some(c) = collect {
            self.error(
                "E0003",
                "this `.macro` or `.rept` is never closed",
                Some(c.loc),
            );
        }
        if self.conds.len() > cond_base {
            let loc = Loc {
                file: id,
                range: root.text_range(),
            };
            self.error("E0003", "an `.if` is never closed with `.endif`", Some(loc));
            self.conds.truncate(cond_base);
        }
    }

    /// A collector for a `.macro`/`.rept` that was refused: it swallows the body up to its end
    /// so that the `.endm` is not reported a second time.
    fn discarded(macro_def: bool, loc: Loc) -> Collect {
        Collect {
            macro_def: macro_def.then(|| (String::new(), Vec::new())),
            count: 0,
            body: String::new(),
            depth: 0,
            loc,
            block: None,
            counter: None,
        }
    }

    fn start_block(&mut self, is_enum: bool, node: &SyntaxNode, loc: Loc) -> Option<Collect> {
        let name = node
            .children()
            .next()
            .filter(|n| n.kind() == SyntaxKind::NameRef)
            .and_then(|n| first_significant(&n))
            .map(|t| t.text().to_string());
        let Some(name) = name else {
            self.error(
                "E0003",
                "a name is needed: `.struct Name` or `.enum Name`",
                Some(loc),
            );
            let mut c = Self::discarded(false, loc);
            c.block = Some((is_enum, String::new()));
            return Some(c);
        };
        let mut c = Self::discarded(false, loc);
        c.block = Some((is_enum, name));
        Some(c)
    }

    /// Define the constants of a finished `.struct` (`Name::member` = offset, `Name::size`) or
    /// `.enum` (`Name::member` = value, `Name::count`).
    fn finish_block(&mut self, done: Collect) {
        let Some((is_enum, name)) = done.block else {
            return;
        };
        if name.is_empty() {
            return; // refused when it started
        }
        let id = FileId(u32::try_from(self.files.len()).unwrap_or(u32::MAX));
        let label = format!(
            "{} body (at line {})",
            if is_enum { ".enum" } else { ".struct" },
            {
                self.files[done.loc.file.0 as usize]
                    .line_col(done.loc.range.start().into())
                    .0
            }
        );
        // An `.enum` lists its members as ca65 does: one a line or several with commas between,
        // indented or not. Each becomes a line of its own, a bare name as a label.
        let body = if is_enum {
            let mut out = String::new();
            for line in done.body.lines() {
                let (code, comment) = line.split_once(';').unwrap_or((line, ""));
                for piece in code.split(',') {
                    let piece = piece.trim();
                    let bare = piece.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                    match piece {
                        "" => {}
                        _ if bare && !self.arch.has_mnemonic(piece) => {
                            out.push_str(&format!("{piece}:\n"));
                        }
                        _ => out.push_str(&format!(" {piece}\n")),
                    }
                }
                let _ = comment;
            }
            out
        } else {
            done.body.clone()
        };
        self.files.push(SourceFile::new(label, body.clone()));
        let parsed = self.cache.parse(&body);
        // Syntax errors in the body were reported when the file was read.
        let mut next = 0i64; // the next offset or value
        let mut members = 0i64;
        // Inside a `.union`: where it starts, and the largest member so far.
        let mut union: Option<(i64, i64)> = None;
        for line in parsed.syntax().children() {
            let loc = Loc {
                file: id,
                range: line.text_range(),
            };
            let errors_before = self.errors;
            let mut member: Option<String> = None;
            let mut value: Option<i64> = None;
            let mut size: Option<i64> = None;
            for node in line.children() {
                match node.kind() {
                    SyntaxKind::Label => {
                        member = first_significant(&node).map(|t| t.text().to_string());
                    }
                    SyntaxKind::Assign if is_enum => {
                        member = first_significant(&node).map(|t| t.text().to_string());
                        let expr = node.children().next().and_then(|n| self.expr(&n, loc));
                        value = expr.and_then(|e| self.known_value(&e, loc));
                        if value.is_none() {
                            member = None;
                        }
                    }
                    SyntaxKind::Directive if !is_enum => {
                        match first_significant(&node)
                            .map(|t| t.text().to_ascii_lowercase())
                            .as_deref()
                        {
                            Some(".union") => union = Some((next, 0)),
                            Some(".endunion") => match union.take() {
                                Some((start, widest)) => next = start + widest,
                                None => self.error(
                                    "E0003",
                                    "`.endunion` without a `.union`",
                                    Some(loc),
                                ),
                            },
                            _ => size = self.member_size(&node, loc),
                        }
                    }
                    SyntaxKind::ErrorNode => {}
                    _ => self.error(
                        "E0003",
                        if is_enum {
                            "an `.enum` holds only names, or `name = value`"
                        } else {
                            "a `.struct` holds only `name .ds N`, `.byte`, `.word` and `.long` members"
                        },
                        Some(loc),
                    ),
                }
            }
            if is_enum {
                let Some(member) = member else { continue };
                let at = value.unwrap_or(next);
                self.define_const(&format!("{name}::{member}"), at, loc);
                next = at + 1;
                members += 1;
            } else if let Some(size) = size {
                if let Some(member) = member {
                    self.define_const(&format!("{name}::{member}"), next, loc);
                }
                match union.as_mut() {
                    Some((_, widest)) => *widest = (*widest).max(size),
                    None => next += size,
                }
            } else if member.is_some() && self.errors == errors_before {
                self.error(
                    "E0003",
                    "a struct member needs a size: `name .ds N`",
                    Some(loc),
                );
            }
        }
        if union.is_some() {
            self.error(
                "E0003",
                "`.union` is never closed with `.endunion`",
                Some(done.loc),
            );
        }
        let (last, total) = if is_enum {
            ("count", members)
        } else {
            ("size", next)
        };
        self.define_const(&format!("{name}::{last}"), total, done.loc);
    }

    fn define_const(&mut self, name: &str, value: i64, loc: Loc) {
        self.known.insert(name.to_string());
        self.consts.insert(name.to_string(), value);
        let item = Item::Assign(
            name.to_string(),
            Expr::Num {
                value,
                digits: None,
            },
        );
        self.stmts.push(Stmt { loc, item });
    }

    /// The address to use for `*` in something evaluated while reading. It is not known yet, so
    /// leave a marker for the assembler to fill in, and use what the last round found (0 at first).
    fn read_time_pc(&mut self, expr: &Expr, loc: Loc) -> i64 {
        if !expr.uses_pc() {
            return 0;
        }
        let id = self.probe_count;
        self.probe_count += 1;
        self.stmts.push(Stmt {
            loc,
            item: Item::Probe(id),
        });
        self.probes.get(&id).copied().unwrap_or(0)
    }

    fn known_value(&mut self, expr: &Expr, loc: Loc) -> Option<i64> {
        let pc = self.read_time_pc(expr, loc);
        let rom = self.cache.rom.clone().unwrap_or_else(|| Vec::new().into());
        let mapper = self.asar.mapper;
        let funcs = move |name: &str, args: &[i64]| crate::rom::function(mapper, &rom, name, args);
        let env = Env {
            symbols: &self.consts,
            pc,
            lenient: false,
            funcs: Some(&funcs),
        };
        match expr.eval(&env, &mut false) {
            Ok(v) => Some(v),
            Err(e) => {
                self.error(
                    "E0019",
                    format!("{e} (a value here must be known while reading)"),
                    Some(loc),
                );
                None
            }
        }
    }

    /// The size in bytes of a struct member: `.ds N`, or `.byte`/`.word`/`.long` with an optional count.
    fn member_size(&mut self, node: &SyntaxNode, loc: Loc) -> Option<i64> {
        let name = first_significant(node)?.text().to_ascii_lowercase();
        if name == ".tag" {
            // `member .tag Other`: as much room as the struct `Other` takes.
            let other = node.children().next().map(|n| n.text().to_string());
            let size = other
                .as_deref()
                .map(str::trim)
                .and_then(|o| self.consts.get(&format!("{o}::size")).copied());
            if size.is_none() {
                self.error("E0003", "`.tag` needs the name of a struct", Some(loc));
            }
            return size;
        }
        let unit = match name.as_str() {
            ".ds" | ".space" | ".byte" | ".db" => 1,
            ".word" | ".dw" => 2,
            ".long" | ".dl" | ".faraddr" => 3,
            ".dd" => 4,
            _ => {
                self.error(
                    "E0003",
                    format!("`{name}` cannot be in a `.struct`"),
                    Some(loc),
                );
                return None;
            }
        };
        let count = match node.children().next() {
            Some(arg) => {
                let expr = self.expr(&arg, loc)?;
                self.known_value(&expr, loc)?
            }
            None if name == ".ds" || name == ".space" => {
                self.error("E0003", format!("`{name}` needs a size"), Some(loc));
                return None;
            }
            None => 1,
        };
        if !(0..=0x100_0000).contains(&count) {
            self.error(
                "E0012",
                format!("member count {count} is out of range"),
                Some(loc),
            );
            return None;
        }
        Some(count * unit)
    }

    fn start_macro(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Collect> {
        let args: Vec<SyntaxNode> = node.children().collect();
        let names: Option<Vec<String>> = args
            .iter()
            .map(|a| {
                (a.kind() == SyntaxKind::NameRef)
                    .then(|| first_significant(a).map(|t| t.text().to_string()))
                    .flatten()
            })
            .collect();
        let Some(mut names) = names.filter(|n| !n.is_empty()) else {
            self.error(
                "E0003",
                "`.macro` needs a name, then parameter names: `.macro name a, b`",
                Some(loc),
            );
            return Some(Self::discarded(true, loc));
        };
        let name = names.remove(0);
        if names::lookup(&name).is_some() && !self.no_cpu {
            // A package may offer a name that is an instruction here (`bge`): the instruction does
            // the same, so it is the one that stays.
            if self.in_macpack {
                return Some(Self::discarded(true, loc));
            }
            self.error(
                "E0003",
                format!("`{name}` is an instruction; choose another macro name"),
                Some(loc),
            );
            return Some(Self::discarded(true, loc));
        }
        Some(Collect {
            macro_def: Some((name, names)),
            count: 0,
            body: String::new(),
            depth: 0,
            loc,
            block: None,
            counter: None,
        })
    }

    fn start_rept(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Collect> {
        let Some(count) = self.const_eval(node.children().next().as_ref(), loc, ".rept") else {
            return Some(Self::discarded(false, loc));
        };
        if !(0..=65536).contains(&count) {
            self.error(
                "E0012",
                format!("`.rept` count {count} is out of range (0..65536)"),
                Some(loc),
            );
            return Some(Self::discarded(false, loc));
        }
        let counter = node
            .children()
            .nth(1)
            .and_then(|n| first_significant(&n))
            .filter(|t| t.kind() == SyntaxKind::Ident)
            .map(|t| t.text().to_string());
        Some(Collect {
            macro_def: None,
            count,
            body: String::new(),
            depth: 0,
            loc,
            block: None,
            counter,
        })
    }

    fn repeat(&mut self, collect: Collect, _current: &str) {
        for n in 0..collect.count {
            let body = match &collect.counter {
                None => collect.body.clone(),
                Some(name) => lex(&collect.body)
                    .iter()
                    .map(|t| {
                        if t.kind == SyntaxKind::Ident && t.text == name {
                            n.to_string()
                        } else {
                            t.text.to_string()
                        }
                    })
                    .collect(),
            };
            self.expand("rept", body, collect.loc);
        }
    }

    /// Evaluate an expression that must be known while reading the source (`.if`, `.rept`).
    fn const_eval(&mut self, node: Option<&SyntaxNode>, loc: Loc, what: &str) -> Option<i64> {
        let expr = self.expr(node?, loc)?;
        let pc = self.read_time_pc(&expr, loc);
        let env = Env {
            symbols: &self.consts,
            pc,
            lenient: false,
            funcs: None,
        };
        match expr.eval(&env, &mut false) {
            Ok(value) => Some(value),
            Err(crate::expr::EvalError::Undefined(name)) => {
                self.error(
                    "E0019",
                    format!("`{what}` needs a value known at this point, but `{name}` is not (use numbers, `=` equates and -D defines, not labels)"),
                    Some(loc),
                );
                None
            }
            Err(e) => {
                self.error("E0016", e.to_string(), Some(loc));
                None
            }
        }
    }

    /// The condition of an `.if` that is not known while reading (it names an address): the
    /// expression, to be decided by the assembler, if the dialect allows it.
    fn late_condition(&mut self, node: Option<&SyntaxNode>, loc: Loc) -> Option<Expr> {
        if !self.cache.dialect.profile().late_conditionals {
            return None;
        }
        let expr = self.expr(node?, loc)?;
        let pc = self.read_time_pc(&expr, loc);
        let env = Env {
            symbols: &self.consts,
            pc,
            lenient: false,
            funcs: None,
        };
        // (A name with no value yet, or a function only the assembler can answer.)
        matches!(
            expr.eval(&env, &mut false),
            Err(crate::expr::EvalError::Undefined(_) | crate::expr::EvalError::UnknownFunction(_))
        )
        .then_some(expr)
    }

    fn push_late(&mut self, item: LateIf, loc: Loc) {
        self.stmts.push(Stmt {
            loc,
            item: Item::Late(item),
        });
    }

    fn conditional(&mut self, name: &str, node: &SyntaxNode, loc: Loc) {
        let first_arg = node.children().next();
        match name {
            ".if" | ".ifdef" | ".ifndef" | ".ifblank" | ".ifnblank" | ".ifconst" | ".ifp02"
            | ".ifp02x" | ".ifpc02" | ".ifpsc02" | ".ifp816" | ".ifpce02" | ".ifpdtv"
            | ".ifpm740" | ".ifp4510" | ".ifp45gs02" | ".ifp6280" | ".ifpsweet16" | ".ifpwc02" => {
                let parent_active = self.active();
                let truth = if !parent_active {
                    false
                } else if name.starts_with(".ifp") {
                    // Is this the CPU now? (The 6502 family this assembler does not have are never.)
                    match name {
                        ".ifp02" => self.cpu == CpuLevel::Nmos6502,
                        ".ifpc02" | ".ifpsc02" => self.cpu == CpuLevel::Cmos65C02,
                        ".ifp816" => self.cpu == CpuLevel::W65C816,
                        _ => false,
                    }
                } else if name == ".if" {
                    if let Some(expr) = self.late_condition(first_arg.as_ref(), loc) {
                        self.push_late(LateIf::If(expr), loc);
                        self.conds.push(Cond {
                            parent_active,
                            taken: true,
                            active: true,
                            seen_else: false,
                            late: true,
                        });
                        return;
                    }
                    self.const_eval(first_arg.as_ref(), loc, ".if")
                        .is_some_and(|v| v != 0)
                } else {
                    if !matches!(name, ".ifdef" | ".ifndef") {
                        self.error(
                            "E0003",
                            format!("`{name}` is not supported here"),
                            Some(loc),
                        );
                        return;
                    }
                    let defined = first_arg
                        .as_ref()
                        .filter(|a| a.kind() == SyntaxKind::NameRef)
                        .and_then(first_significant)
                        .map(|t| self.known.contains(&self.scoped(t.text())));
                    match defined {
                        Some(d) => d == (name == ".ifdef"),
                        None => {
                            self.error("E0003", format!("`{name}` needs a name"), Some(loc));
                            false
                        }
                    }
                };
                self.conds.push(Cond {
                    parent_active,
                    taken: truth,
                    active: parent_active && truth,
                    seen_else: false,
                    late: false,
                });
            }
            ".elseif" | ".else" => {
                let Some(frame) = self.conds.last() else {
                    self.error(
                        "E0003",
                        format!("`{name}` without a matching `.if`"),
                        Some(loc),
                    );
                    return;
                };
                if frame.seen_else {
                    self.error("E0003", format!("`{name}` after `.else`"), Some(loc));
                    return;
                }
                let (parent_active, taken) = (frame.parent_active, frame.taken);
                if frame.late && parent_active {
                    if name == ".else" {
                        self.push_late(LateIf::Else, loc);
                        self.conds.last_mut().expect("checked").seen_else = true;
                    } else if let Some(expr) = self.late_condition(first_arg.as_ref(), loc) {
                        self.push_late(LateIf::ElseIf(expr), loc);
                    } else if let Some(v) = self.const_eval(first_arg.as_ref(), loc, ".elseif") {
                        // (Known while reading: the assembler gets it as a number.)
                        self.push_late(
                            LateIf::ElseIf(Expr::Num {
                                value: v,
                                digits: None,
                            }),
                            loc,
                        );
                    }
                    return;
                }
                let truth = if !parent_active || taken {
                    false
                } else if name == ".elseif" {
                    self.const_eval(first_arg.as_ref(), loc, ".elseif")
                        .is_some_and(|v| v != 0)
                } else {
                    true
                };
                let frame = self.conds.last_mut().expect("checked");
                frame.active = parent_active && truth;
                frame.taken |= truth;
                frame.seen_else = name == ".else";
            }
            _ => match self.conds.pop() {
                None => self.error("E0003", "`.endif` without a matching `.if`", Some(loc)),
                Some(frame) if frame.late && frame.parent_active => {
                    self.push_late(LateIf::End, loc);
                }
                Some(_) => {}
            },
        }
    }

    // --- macros ---

    /// Split macro arguments at top-level commas.
    fn split_args(text: &str) -> Vec<String> {
        let text = text.trim();
        if text.is_empty() {
            return Vec::new();
        }
        let (mut args, mut current, mut depth, mut quote) =
            (Vec::new(), String::new(), 0i32, None::<char>);
        for c in text.chars() {
            match (quote, c) {
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '(' | '[' | '{') => depth += 1,
                (None, ')' | ']' | '}') => depth -= 1,
                (None, ',') if depth == 0 => {
                    args.push(Self::unbrace(&current));
                    current.clear();
                    continue;
                }
                _ => {}
            }
            current.push(c);
        }
        args.push(Self::unbrace(&current));
        args
    }

    /// An argument written `{...}`: the braces only keep it in one piece (ca65).
    fn unbrace(arg: &str) -> String {
        let arg = arg.trim();
        if arg.starts_with('{') && arg.ends_with('}') {
            let mut depth = 0;
            for (i, c) in arg.char_indices() {
                match c {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 && i + 1 != arg.len() {
                            return arg.to_string();
                        }
                    }
                    _ => {}
                }
            }
            return arg[1..arg.len() - 1].trim().to_string();
        }
        arg.to_string()
    }

    /// Run a macro: substitute the arguments for the parameter names, and lower the result.
    fn invoke(&mut self, name: &str, args: Vec<String>, loc: Loc) {
        let def = Rc::clone(&self.macros[&name.to_ascii_lowercase()]);
        let mut args = args;
        let given = args.len();
        // ca65 lets a call leave out the last arguments.
        if self.cache.dialect.has_native_macro_rules() && args.len() < def.params.len() {
            args.resize(def.params.len(), String::new());
        }
        if args.len() != def.params.len() {
            self.error(
                "E0003",
                format!(
                    "macro `{name}` takes {} argument(s), not {}",
                    def.params.len(),
                    args.len()
                ),
                Some(loc),
            );
            return;
        }
        // A `@local` name in an argument means the caller's, not one inside the macro.
        if self.cache.dialect.has_native_macro_rules() && args.iter().any(|a| a.contains('@')) {
            let k = self.outer_scopes.len();
            self.outer_scopes.push(self.scope.clone());
            for arg in &mut args {
                if arg.contains('@') {
                    *arg = lex(arg)
                        .iter()
                        .map(|t| match (t.kind, t.text.strip_prefix('@')) {
                            (SyntaxKind::Ident, Some(bare)) if !bare.starts_with("__outer") => {
                                format!("@__outer{k}_{bare}")
                            }
                            _ => t.text.to_string(),
                        })
                        .collect();
                }
            }
        }
        let mut text = String::new();
        for piece in &def.pieces {
            match piece {
                Piece::Text(s) => text.push_str(s),
                Piece::Param(i) => text.push_str(&args[*i]),
                Piece::Local(i) => {
                    // (A `.local @name` stays a cheap local: it does not start a new scope.)
                    let name = &def.locals[*i];
                    let (at, bare) = match name.strip_prefix('@') {
                        Some(bare) => ("@", bare),
                        None => ("", name.as_str()),
                    };
                    text.push_str(&format!("{at}__local{}_{bare}", self.expansions));
                }
            }
        }
        if self.cache.dialect.has_native_macro_rules()
            && text.to_ascii_lowercase().contains(".paramcount")
        {
            text = replace_paramcount(&text, given);
        }
        self.expand(name, text, loc);
    }

    /// Parse `text` as a file of its own, and lower it in a fresh `@local` scope.
    fn expand(&mut self, label: &str, text: String, at: Loc) {
        if self.expansion_depth >= MAX_EXPANSION_DEPTH {
            self.error("E0005", format!("macros are nested more than {MAX_EXPANSION_DEPTH} deep (does `{label}` call itself?)"), Some(at));
            return;
        }
        let (line, _) = self.files[at.file.0 as usize].line_col(at.range.start().into());
        let name = format!(
            "{label} (expanded at {}:{line})",
            self.files[at.file.0 as usize].name
        );
        let id = FileId(u32::try_from(self.files.len()).unwrap_or(u32::MAX));
        self.files.push(SourceFile::new(name.clone(), text.clone()));
        let parsed = self.cache.parse(&text);
        let outer_scope = self.scope.clone();
        self.scope = format!("{outer_scope}~{}", self.expansions);
        self.expansions += 1;
        self.expansion_depth += 1;
        self.run(id, parsed.syntax(), parsed.errors, &name);
        self.expansion_depth -= 1;
        self.scope = outer_scope;
    }

    // --- instructions ---

    /// From here on the instructions are for `arch`.
    pub(super) fn set_arch(&mut self, arch: Arch) {
        self.arch = arch;
        self.cache.raw = arch != Arch::W65816;
    }

    /// An instruction of the SPC700 or the Super FX: its operand is text, which the CPU's module
    /// reads; what comes back is the ways to encode it, with the expressions read here.
    fn other_cpu(&mut self, node: &SyntaxNode, mnemonic: &str, loc: Loc) -> Option<Item> {
        let suffix = match token_of(node, SyntaxKind::DotIdent) {
            None => None,
            Some(t) => match t.text().to_ascii_lowercase().as_str() {
                ".b" => Some(1),
                ".w" => Some(2),
                other => {
                    self.error(
                        "E0003",
                        format!("unknown size suffix `{other}` (use .b or .w)"),
                        Some(loc),
                    );
                    return None;
                }
            },
        };
        let operand = node
            .children()
            .find(|c| c.kind() == SyntaxKind::OperandRaw)
            .map(|c| c.text().to_string())
            .unwrap_or_default();
        let templates = match crate::arch::encode(self.arch, mnemonic, suffix, operand.trim()) {
            Ok(templates) => templates,
            Err(message) => {
                self.error("E0014", message, Some(loc));
                return None;
            }
        };
        let mut candidates = Vec::new();
        for template in templates {
            let mut fields = Vec::new();
            for field in template.fields {
                fields.push(CandidateField {
                    expr: self.expr_text(&field.src, loc)?,
                    width: field.width,
                    kind: field.kind,
                });
            }
            candidates.push(Candidate {
                bytes: template.bytes,
                fields,
            });
        }
        Some(Item::Fields(candidates))
    }

    /// An expression written as text (the part of an operand that a CPU module cut out).
    fn expr_text(&mut self, text: &str, loc: Loc) -> Option<Expr> {
        let saved = std::mem::replace(&mut self.cache.raw, false);
        let dot = self.cache.dialect.directive_prefix();
        let parsed = self.cache.parse(&format!("{dot}db {text}\n"));
        self.cache.raw = saved;
        if !parsed.errors.is_empty() {
            self.error("E0003", format!("`{text}` is not an expression"), Some(loc));
            return None;
        }
        let syntax = parsed.syntax();
        let expr = syntax
            .descendants()
            .find(|n| n.kind() == SyntaxKind::Directive)?
            .children()
            .next()?;
        self.expr(&expr, loc)
    }

    /// `rep #$20` and `sep #$30`: the register widths that `.asize` and `.isize` report.
    fn follow_widths(&mut self, node: &SyntaxNode) {
        let Some(word) = first_significant(node) else {
            return;
        };
        let up = match word.text().to_ascii_lowercase().as_str() {
            "rep" => 16,
            "sep" => 8,
            _ => return,
        };
        let text = node.text().to_string();
        let Some(operand) = text.trim().get(3..).map(str::trim) else {
            return;
        };
        let Some(operand) = operand.strip_prefix('#') else {
            return;
        };
        let Some(bits) = self.ca_value(operand) else {
            return;
        };
        if bits & 0x20 != 0 {
            self.asize = up;
        }
        if bits & 0x10 != 0 {
            self.isize = up;
        }
    }

    fn instruction(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Item> {
        let name = first_significant(node)?;
        if self.macros.contains_key(&name.text().to_ascii_lowercase()) {
            let operand = node.children().find(|c| !is_expr(c.kind()));
            let args = operand.map_or_else(Vec::new, |o| Self::split_args(&o.text().to_string()));
            self.invoke(name.text(), args, loc);
            return None;
        }
        if self.arch != Arch::W65816 {
            return self.other_cpu(node, name.text(), loc);
        }
        let Some(resolved) = names::lookup(name.text()) else {
            let word = name.text().to_ascii_lowercase();
            let hint = if crate::dialect::DIRECTIVES.contains(&word.as_str()) && !self.cache.dotless
            {
                format!(
                    " (`{word}` is a directive: write `.{word}`, or drop `--no-dotless` / `dotless = false` to write it without the dot)"
                )
            } else {
                String::new()
            };
            self.error(
                "E0002",
                format!("unknown instruction `{}`{hint}", name.text()),
                Some(loc),
            );
            return None;
        };
        let suffix = match token_of(node, SyntaxKind::DotIdent) {
            None => None,
            Some(t) => match t.text().to_ascii_lowercase().as_str() {
                ".b" => Some(Force::Direct),
                ".w" => Some(Force::Absolute),
                ".l" => Some(Force::Long),
                other => {
                    self.error(
                        "E0003",
                        format!("unknown size suffix `{other}` (use .b, .w or .l)"),
                        Some(loc),
                    );
                    return None;
                }
            },
        };
        let operand = match node.children().find(|c| !is_expr(c.kind())) {
            None => Operand::None,
            Some(op) => self.operand(&op, loc)?,
        };
        // `brk`, `cop` and `wdm` take a signature byte, which ca65 writes without a `#`.
        let operand = match operand {
            Operand::Plain {
                force: None,
                expr,
                index: None,
            } if matches!(
                resolved.mnemonic,
                Mnemonic::BRK | Mnemonic::COP | Mnemonic::WDM
            ) =>
            {
                Operand::Immediate(expr)
            }
            // asar gives them the signature byte 0 when none is written.
            Operand::None
                if self.cache.dialect.has_pseudo_opcodes()
                    && matches!(
                        resolved.mnemonic,
                        Mnemonic::BRK | Mnemonic::COP | Mnemonic::WDM
                    ) =>
            {
                Operand::Immediate(Expr::Num {
                    value: 0,
                    digits: None,
                })
            }
            other => other,
        };
        // asar's pseudo-opcodes: `inx #3` is three `inx`.
        if self.cache.dialect.has_pseudo_opcodes()
            && let Operand::Immediate(count) = &operand
            && matches!(
                resolved.mnemonic,
                Mnemonic::INX
                    | Mnemonic::INY
                    | Mnemonic::DEX
                    | Mnemonic::DEY
                    | Mnemonic::ASL
                    | Mnemonic::LSR
                    | Mnemonic::ROL
                    | Mnemonic::ROR
                    | Mnemonic::NOP
                    | Mnemonic::INC
                    | Mnemonic::DEC
            )
        {
            let count = count.clone();
            let n = self.known_value(&count, loc)?;
            let one = Item::Instr(Instr {
                mnemonic: resolved.mnemonic,
                mode: resolved.mode,
                suffix,
                operand: Operand::None,
            });
            for _ in 1..n {
                self.stmts.push(Stmt {
                    loc,
                    item: one.clone(),
                });
            }
            return (n > 0).then_some(one);
        }
        Some(Item::Instr(Instr {
            mnemonic: resolved.mnemonic,
            mode: resolved.mode,
            suffix,
            operand,
        }))
    }

    fn index(&mut self, token: &SyntaxToken, loc: Loc) -> Option<Index> {
        match token.text().to_ascii_lowercase().as_str() {
            "x" => Some(Index::X),
            "y" => Some(Index::Y),
            "s" => Some(Index::S),
            other => {
                self.error(
                    "E0003",
                    format!("`{other}` is not an index register (use x, y or s)"),
                    Some(loc),
                );
                None
            }
        }
    }

    /// The identifier tokens (index registers) of an operand node, split at the closing bracket:
    /// those inside it, and those after it.
    fn registers(&mut self, node: &SyntaxNode, loc: Loc) -> Option<(Vec<Index>, Vec<Index>)> {
        let (mut inside, mut after) = (Vec::new(), Vec::new());
        let mut closed = false;
        for token in node
            .children_with_tokens()
            .filter_map(NodeOrToken::into_token)
        {
            match token.kind() {
                SyntaxKind::RParen | SyntaxKind::RBracket => closed = true,
                SyntaxKind::Ident => {
                    let index = self.index(&token, loc)?;
                    if closed {
                        after.push(index)
                    } else {
                        inside.push(index)
                    }
                }
                _ => {}
            }
        }
        Some((inside, after))
    }

    fn operand(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Operand> {
        use SyntaxKind::*;
        let exprs: Vec<SyntaxNode> = node.children().filter(|c| is_expr(c.kind())).collect();
        match node.kind() {
            OperandImmediate => Some(Operand::Immediate(self.expr(exprs.first()?, loc)?)),
            OperandBlockMove if exprs.len() > 2 => {
                self.error("E0003", "too many operands", Some(loc));
                None
            }
            OperandBlockMove => {
                let (a, b) = (
                    self.expr(exprs.first()?, loc)?,
                    self.expr(exprs.get(1)?, loc)?,
                );
                Some(Operand::BlockMove(a, b))
            }
            OperandPlain => {
                let prefix = node
                    .children()
                    .find(|c| c.kind() == SizePrefix)
                    .and_then(|p| first_significant(&p));
                let force = prefix.as_ref().map(|t| match (t.kind(), t.text()) {
                    (Lt, _) => Force::Direct,
                    (Bang, _) => Force::Absolute,
                    (Ident, "z" | "Z") => Force::Direct,
                    (Ident, "a" | "A") => Force::Absolute,
                    _ => Force::Long,
                });
                let mut expr = self.expr(exprs.first()?, loc)?;
                // `<x` is the low byte of x, as in ca65, and addresses direct page. (`z:x` only
                // says which mode, and leaves the value alone.)
                if prefix.is_some_and(|t| t.kind() == Lt) {
                    expr = Expr::Unary(UnOp::Low, Box::new(expr));
                }
                let (_, after) = self.registers_plain(node, loc)?;
                Some(Operand::Plain {
                    force,
                    expr,
                    index: after,
                })
            }
            OperandIndirect => {
                let expr = self.expr(exprs.first()?, loc)?;
                let (inside, after) = self.registers(node, loc)?;
                let kind = match (inside.as_slice(), after.as_slice()) {
                    ([], []) => IndirectKind::Plain,
                    ([Index::X], []) => IndirectKind::X,
                    ([], [Index::Y]) => IndirectKind::Y,
                    ([Index::S], [Index::Y]) => IndirectKind::StackY,
                    _ => {
                        self.error(
                            "E0003",
                            "not an addressing mode: use (e), (e,x), (e),y or (e,s),y",
                            Some(loc),
                        );
                        return None;
                    }
                };
                Some(Operand::Indirect { expr, kind })
            }
            OperandIndirectLong => {
                let expr = self.expr(exprs.first()?, loc)?;
                let (inside, after) = self.registers(node, loc)?;
                match (inside.as_slice(), after.as_slice()) {
                    ([], []) => Some(Operand::IndirectLong { expr, y: false }),
                    ([], [Index::Y]) => Some(Operand::IndirectLong { expr, y: true }),
                    _ => {
                        self.error(
                            "E0003",
                            "not an addressing mode: use [e] or [e],y",
                            Some(loc),
                        );
                        None
                    }
                }
            }
            _ => None,
        }
    }

    /// For a plain operand the index register, if any, is the identifier after the comma.
    fn registers_plain(
        &mut self,
        node: &SyntaxNode,
        loc: Loc,
    ) -> Option<(Vec<Index>, Option<Index>)> {
        let mut index = None;
        for token in node
            .children_with_tokens()
            .filter_map(NodeOrToken::into_token)
        {
            if token.kind() == SyntaxKind::Ident {
                index = Some(self.index(&token, loc)?);
            }
        }
        Some((Vec::new(), index))
    }

    // --- directives ---

    /// `.export a, b: far`: names, each with an optional `: zp`, `: abs` or `: far`.
    fn link_directive(&mut self, node: &SyntaxNode, name: &str, loc: Loc) -> Option<Item> {
        let (kind, default) = match name {
            ".export" => (LinkKind::Export, AddrSize::Absolute),
            ".exportzp" => (LinkKind::Export, AddrSize::Zero),
            ".import" => (LinkKind::Import, AddrSize::Absolute),
            ".importzp" => (LinkKind::Import, AddrSize::Zero),
            ".global" => (LinkKind::Global, AddrSize::Absolute),
            _ => (LinkKind::Global, AddrSize::Zero),
        };
        let mut names: Vec<(String, AddrSize)> = Vec::new();
        let mut state = 0; // 0 expect a name, 1 after a name, 2 expect a size, 3 after a size
        let tokens = node
            .children_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .filter(|t| t.kind() != SyntaxKind::Whitespace)
            .skip(1); // the directive itself
        for token in tokens {
            match (state, token.kind()) {
                (0, SyntaxKind::Ident) => {
                    names.push((token.text().to_string(), default));
                    state = 1;
                }
                (1, SyntaxKind::Colon) => state = 2,
                (2, SyntaxKind::Ident) => {
                    let size = match token.text().to_ascii_lowercase().as_str() {
                        "zp" | "zeropage" | "direct" => AddrSize::Zero,
                        "abs" | "absolute" | "near" => AddrSize::Absolute,
                        "far" | "long" => AddrSize::Far,
                        other => {
                            self.error(
                                "E0003",
                                format!("`{other}` is not an address size (use zp, abs or far)"),
                                Some(loc),
                            );
                            return None;
                        }
                    };
                    if let Some(last) = names.last_mut() {
                        last.1 = size;
                    }
                    state = 3;
                }
                (1 | 3, SyntaxKind::Comma) => state = 0,
                _ => {
                    self.error(
                        "E0003",
                        format!(
                            "`{name}` takes names, each with an optional `: zp`, `: abs` or `: far`"
                        ),
                        Some(loc),
                    );
                    return None;
                }
            }
        }
        if names.is_empty() || state == 0 || state == 2 {
            self.error(
                "E0003",
                format!("`{name}` takes names, each with an optional `: zp`, `: abs` or `: far`"),
                Some(loc),
            );
            return None;
        }
        for (n, _) in &names {
            self.known.insert(n.clone());
        }
        Some(Item::Link { kind, names })
    }

    fn directive(&mut self, node: &SyntaxNode, loc: Loc, current: &str) -> Option<Item> {
        let name = first_significant(node)?;
        let name = canonical_directive(name.text());
        let args: Vec<SyntaxNode> = node.children().collect();
        if let Some(group) = crate::dialects::directive_group(&name)
            && !self.cache.dialect.directive_groups().contains(&group)
            && !(group == crate::dialects::DirectiveGroup::Rom && self.cache.rom_directives)
        {
            self.error(
                "E0002",
                format!(
                    "`{name}` is a {} directive, which this syntax does not read{}",
                    group.describe(),
                    if group == crate::dialects::DirectiveGroup::Rom {
                        " (`--rom-directives` allows it)"
                    } else {
                        ""
                    }
                ),
                Some(loc),
            );
            return None;
        }
        if name == ".define" {
            self.define(node, loc);
            return None;
        }
        if name == ".arch" {
            let text = node.text().to_string();
            let wanted = text.trim_start().get(5..).unwrap_or("").trim();
            match Arch::parse(wanted) {
                Some(arch) => self.set_arch(arch),
                None => self.error(
                    "E0003",
                    format!("`.arch {wanted}`: the CPUs are 65816, spc700 and superfx"),
                    Some(loc),
                ),
            }
            return None;
        }
        // One file is one program, so there is nothing to link: these only say what other files
        // may see (`.export name: far`), and are accepted.
        if matches!(
            name.as_str(),
            ".export" | ".exportzp" | ".import" | ".importzp" | ".global" | ".globalzp"
        ) {
            return self.link_directive(node, &name, loc);
        }
        // How many arguments each directive takes.
        let (min, max) = match name.as_str() {
            ".org" | ".include" | ".segment" | ".error" | ".base" | ".pad" | ".fill" => (1, 1),
            ".namespace" | ".pushns" | ".pullns" | ".freespace" | ".freecode" | ".freedata" => {
                (0, usize::MAX)
            }
            ".scope" | ".proc" => (0, 1),
            ".endscope" | ".endproc" => (0, 0),
            ".prot" => (1, usize::MAX),
            ".freespacebyte" => (1, 1),
            ".autoclean" | ".autoclean_jml" | ".autoclean_jsl" | ".autoclean_dl" => (1, 1),
            ".fillbyte" | ".fillword" | ".filllong" | ".filldword" | ".padbyte" | ".padword"
            | ".padlong" | ".paddword" => (1, 1),
            ".assert" => (1, usize::MAX),
            ".assume" => (1, 2),
            ".test" => (1, 1),
            ".endtest" => (0, 0),
            ".expect" => (2, 3),
            ".pushpc" | ".pullpc" | ".warnings" | ".check" | ".asar" | ".optimize" | ".warn"
            | ".print" | ".pushbase" | ".pullbase" => (0, usize::MAX),
            ".a8" | ".a16" | ".i8" | ".i16" | ".p02" | ".pc02" | ".p816" | ".reloc"
            | ".zeropage" | ".code" | ".data" | ".rodata" | ".bss" => (0, 0),
            ".setcpu" | ".skip" => (1, 1),
            ".asciiz" | ".dbyt" | ".lobytes" | ".hibytes" | ".bankbytes" => (1, usize::MAX),
            ".pushcpu" | ".popcpu" | ".pushseg" | ".popseg" | ".psc02" | ".p02x" | ".p4510"
            | ".p45gs02" | ".p6280" | ".pce02" | ".pdtv" | ".pm740" | ".psweet16" | ".pwc02" => {
                (0, 0)
            }
            ".case" => (1, 1),
            ".tag" => (1, 1),
            ".macpack" => (1, 1),
            ".end" => (0, 0),
            ".charmap" => (2, 2),
            ".pushcharmap" | ".popcharmap" => (0, 0),
            ".delmacro" => (1, 1),
            ".out" | ".warning" | ".fatal" => (1, 1),
            // Listing and linker details that change no byte of the output here.
            ".list" | ".listbytes" | ".pagelen" | ".pagelength" | ".debuginfo" | ".autoimport"
            | ".fileopt" | ".fopt" | ".forceimport" | ".localchar" | ".condes" | ".constructor"
            | ".destructor" | ".interruptor" | ".referto" | ".refto" => (0, usize::MAX),
            ".smart" => (0, 1),
            ".ds" | ".space" | ".res" | ".align" => (1, 2),
            ".incbin" => (1, 3),
            ".db" | ".byte" | ".dw" | ".word" | ".dl" | ".long" | ".dd" | ".faraddr" => {
                (1, usize::MAX)
            }
            // asar's memory map directives: they say how addresses map to the ROM file, which is
            // the business of whoever reads the image.
            ".lorom" | ".hirom" | ".exlorom" | ".exhirom" | ".sfxrom" | ".norom" | ".fastrom"
            | ".fullsa1rom" => (0, 0),
            ".sa1rom" => (0, 4),
            _ if self.macros.contains_key(&name[1..]) => {
                let args = args
                    .iter()
                    .map(|a| a.text().to_string().trim().to_string())
                    .collect();
                self.invoke(&name[1..], args, loc);
                return None;
            }
            _ => {
                self.error("E0002", format!("unknown directive `{name}`"), Some(loc));
                return None;
            }
        };
        if !(min..=max).contains(&args.len()) {
            let wanted = if min == max {
                format!("{min}")
            } else if max == usize::MAX {
                format!("at least {min}")
            } else {
                format!("{min} to {max}")
            };
            self.error(
                "E0003",
                format!("`{name}` takes {wanted} argument(s), not {}", args.len()),
                Some(loc),
            );
            return None;
        }
        match name.as_str() {
            ".org" => Some(Item::Org(self.expr(&args[0], loc)?)),
            ".base"
                if args[0]
                    .text()
                    .to_string()
                    .trim()
                    .eq_ignore_ascii_case("off") =>
            {
                Some(Item::Rom(RomItem::BaseOff))
            }
            ".base" => Some(Item::Rom(RomItem::Base(self.expr(&args[0], loc)?))),
            ".freespace" | ".freecode" | ".freedata" => {
                let words: Vec<String> = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .filter(|t| {
                        !t.kind().is_trivia()
                            && t.kind() != SyntaxKind::Newline
                            && t.kind() != SyntaxKind::Comma
                    })
                    .skip(1)
                    .map(|t| t.text().to_ascii_lowercase())
                    .collect();
                let has = |w: &str| words.iter().any(|x| x == w);
                Some(Item::Rom(RomItem::FreeSpace {
                    code: name == ".freecode" || has("ram"),
                    align: has("align"),
                    banks: true,
                }))
            }
            ".freespacebyte" => {
                let value = self.expr(&args[0], loc)?;
                let value = self.known_value(&value, loc)?;
                Some(Item::Rom(RomItem::FreeSpaceByte(value as u8)))
            }
            ".prot" => {
                let labels: Option<Vec<Expr>> = args.iter().map(|a| self.expr(a, loc)).collect();
                Some(Item::Rom(RomItem::Prot(labels?)))
            }
            ".autoclean_jml" => Some(Item::Rom(RomItem::AutoClean(
                Some(0x5C),
                self.expr(&args[0], loc)?,
            ))),
            ".autoclean_jsl" => Some(Item::Rom(RomItem::AutoClean(
                Some(0x22),
                self.expr(&args[0], loc)?,
            ))),
            ".autoclean_dl" => Some(Item::Rom(RomItem::AutoClean(
                None,
                self.expr(&args[0], loc)?,
            ))),
            ".autoclean" => Some(Item::Rom(RomItem::FreeAt(self.expr(&args[0], loc)?))),
            ".pushpc" => Some(Item::Rom(RomItem::PushPc)),
            ".pullpc" => Some(Item::Rom(RomItem::PullPc)),
            ".pushbase" => Some(Item::Rom(RomItem::PushBase)),
            ".pullbase" => Some(Item::Rom(RomItem::PullBase)),
            ".warnings" | ".check" | ".asar" | ".optimize" | ".warn" | ".print" => None,
            ".scope" | ".proc" => {
                let given = args
                    .first()
                    .map(|a| a.text().to_string().trim().to_string());
                if name == ".proc" && given.is_none() {
                    self.error("E0003", "a `.proc` needs a name", Some(loc));
                }
                let label = given.as_ref().map(|g| {
                    let qualified = self.in_scope(g);
                    self.known.insert(qualified.clone());
                    qualified
                });
                let part = given.unwrap_or_else(|| {
                    self.anon_scopes += 1;
                    format!("__scope{}", self.anon_scopes)
                });
                self.scope_path.push(part);
                if name == ".proc" {
                    if let Some(label) = &label {
                        self.scope = label.clone(); // `@local` names belong to it
                    }
                    return label.map(Item::Label);
                }
                None
            }
            ".endscope" | ".endproc" => {
                if self.scope_path.pop().is_none() {
                    self.error(
                        "E0003",
                        format!("`{name}` without a `{}`", name.replace("end", "")),
                        Some(loc),
                    );
                }
                None
            }
            ".pushns" => {
                let saved = (std::mem::take(&mut self.asar.ns_list), self.asar.ns_nested);
                self.asar.ns_saved.push(saved);
                self.asar.ns_nested = false;
                None
            }
            ".pullns" => {
                match self.asar.ns_saved.pop() {
                    Some((list, nested)) => {
                        (self.asar.ns_list, self.asar.ns_nested) = (list, nested)
                    }
                    None => self.error("E0003", "`pullns` without a `pushns`", Some(loc)),
                }
                None
            }
            ".namespace" => {
                let words: Vec<String> = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .filter(|t| !t.kind().is_trivia() && t.kind() != SyntaxKind::Newline)
                    .skip(1)
                    .map(|t| t.text().trim_matches('"').to_string())
                    .collect();
                match words.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                    [] | ["off"] => {
                        if self.asar.ns_nested {
                            self.asar.ns_list.pop();
                        } else {
                            self.asar.ns_list.clear();
                        }
                    }
                    ["nested", flag] => self.asar.ns_nested = flag.eq_ignore_ascii_case("on"),
                    [name] => {
                        if !self.asar.ns_nested {
                            self.asar.ns_list.clear();
                        }
                        self.asar.ns_list.push((*name).to_string());
                    }
                    _ => self.error("E0003", "a `namespace` is `namespace name`, `namespace off` or `namespace nested on|off`", Some(loc)),
                }
                None
            }
            ".fillbyte" | ".fillword" | ".filllong" | ".filldword" | ".padbyte" | ".padword"
            | ".padlong" | ".paddword" => {
                let value = self.expr(&args[0], loc)?;
                let value = self.known_value(&value, loc)?;
                let width = match name.trim_start_matches(".fill").trim_start_matches(".pad") {
                    "byte" => 1,
                    "word" => 2,
                    "long" => 3,
                    _ => 4,
                };
                let bytes: Vec<u8> = (0..width).map(|i| (value >> (8 * i)) as u8).collect();
                if name.starts_with(".fill") {
                    self.asar.fill_pattern = bytes;
                } else {
                    self.asar.pad_pattern = bytes;
                }
                None
            }
            ".fill" => {
                let count = self.expr(&args[0], loc)?;
                let count = self.known_value(&count, loc)?;
                let pattern = self.asar.fill_pattern.clone();
                let bytes = (0..count.max(0) as usize)
                    .map(|i| pattern[i % pattern.len()])
                    .collect();
                Some(Item::Bytes(bytes))
            }
            ".pad" => {
                let target = self.expr(&args[0], loc)?;
                Some(Item::Rom(RomItem::Pad(
                    target,
                    self.asar.pad_pattern.clone(),
                )))
            }
            ".assert" => {
                let cond = self.expr(&args[0], loc)?;
                // ca65: `.assert cond, action[, "message"]`; asar: `assert cond[, "message"]`.
                let mut rest = &args[1..];
                let mut warning = false;
                if let Some(action) = rest.first().filter(|a| a.kind() == SyntaxKind::NameRef) {
                    let word = action.text().to_string().trim().to_ascii_lowercase();
                    warning = matches!(word.as_str(), "warning" | "ldwarning");
                    if !matches!(word.as_str(), "warning" | "ldwarning" | "error" | "lderror") {
                        self.error(
                            "E0003",
                            format!("`{word}` is not an `.assert` action (use warning or error)"),
                            Some(loc),
                        );
                        return None;
                    }
                    rest = &rest[1..];
                }
                let message = match rest.first() {
                    Some(n) if n.kind() == SyntaxKind::StringLit => self.string(n)?,
                    _ => String::new(),
                };
                Some(Item::Assert(cond, message, warning))
            }
            ".assume" => {
                let word = args[0].text().to_string().trim().to_ascii_lowercase();
                match (word.as_str(), args.len()) {
                    ("off", 1) => Some(Item::Assume(word, None)),
                    ("dp" | "dbr", 2) => {
                        let value = self.expr(&args[1], loc)?;
                        Some(Item::Assume(word, Some(value)))
                    }
                    _ => {
                        self.error(
                            "E0003",
                            "`.assume` is `.assume dp, address`, `.assume dbr, bank` or `.assume off`",
                            Some(loc),
                        );
                        None
                    }
                }
            }
            ".test" => {
                let title = self.string(&args[0])?;
                Some(Item::TestStart(title))
            }
            ".endtest" => Some(Item::TestEnd),
            ".expect" => {
                let word = args[0].text().to_string().trim().to_ascii_lowercase();
                let regs = [
                    "a", "x", "y", "s", "d", "p", "dbr", "pbr", "pc", "carry", "zero",
                ];
                if matches!(word.as_str(), "mem" | "mem16") && args.len() == 3 {
                    let at = self.expr(&args[1], loc)?;
                    let value = self.expr(&args[2], loc)?;
                    return Some(Item::Expect(word, Some(at), value));
                }
                if !regs.contains(&word.as_str()) || args.len() != 2 {
                    self.error(
                        "E0003",
                        "`.expect` is `.expect REG, value` (a, x, y, s, d, p, dbr, pbr, pc, carry, zero) or `.expect mem, address, value`",
                        Some(loc),
                    );
                    return None;
                }
                let value = self.expr(&args[1], loc)?;
                Some(Item::Expect(word, None, value))
            }
            ".reloc" => None,
            ".a8" | ".a16" | ".i8" | ".i16" => {
                match name.as_str() {
                    ".a8" => self.asize = 8,
                    ".a16" => self.asize = 16,
                    ".i8" => self.isize = 8,
                    _ => self.isize = 16,
                }
                Some(Item::Width(match name.as_str() {
                    ".a8" => WidthChange::A8,
                    ".a16" => WidthChange::A16,
                    ".i8" => WidthChange::I8,
                    _ => WidthChange::I16,
                }))
            }
            ".p02" => Some(Item::Cpu(CpuLevel::Nmos6502)),
            ".pc02" => Some(Item::Cpu(CpuLevel::Cmos65C02)),
            ".p816" => Some(Item::Cpu(CpuLevel::W65C816)),
            ".zeropage" | ".code" | ".data" | ".rodata" | ".bss" => {
                Some(Item::Segment(name[1..].to_ascii_uppercase()))
            }
            // ca65's `.setcpu "65816"` is `.p816`, `.p02` or `.pc02` by another name.
            ".setcpu" => {
                let cpu = self.string_arg(&args[0], loc, "a CPU name in quotes")?;
                // `.setcpu "none"`: no instructions, so that macros may take their names.
                self.no_cpu = cpu.eq_ignore_ascii_case("none");
                if self.no_cpu {
                    return None;
                }
                let level = match cpu.to_ascii_lowercase().as_str() {
                    "6502" => CpuLevel::Nmos6502,
                    "65c02" | "65sc02" => CpuLevel::Cmos65C02,
                    "65816" | "65c816" => CpuLevel::W65C816,
                    other => {
                        self.error(
                            "E0003",
                            format!(
                                "`{other}` is not a CPU this assembler has (6502, 65C02, 65816)"
                            ),
                            Some(loc),
                        );
                        return None;
                    }
                };
                Some(Item::Cpu(level))
            }
            // ca65's smart mode follows `rep` and `sep` to set the register widths, and so does
            // this assembler, always.
            ".smart" => None,
            // asar's `skip n`: move on without writing anything (the ROM keeps what it had there).
            ".skip" => Some(Item::Rom(RomItem::Skip(self.expr(&args[0], loc)?))),
            ".error" | ".fatal" => {
                let message = self.string_arg(&args[0], loc, "a message in quotes")?;
                self.error("E0023", message, Some(loc));
                None
            }
            ".pushcpu" => {
                self.cpu_stack.push(self.cpu);
                None
            }
            ".popcpu" => match self.cpu_stack.pop() {
                Some(level) => Some(Item::Cpu(level)),
                None => {
                    self.error("E0003", "`.popcpu` without a `.pushcpu`", Some(loc));
                    None
                }
            },
            ".pushseg" => {
                self.seg_stack.push(self.segment.clone());
                None
            }
            ".popseg" => match self.seg_stack.pop() {
                Some(Some(name)) => Some(Item::Segment(name)),
                Some(None) => None,
                None => {
                    self.error("E0003", "`.popseg` without a `.pushseg`", Some(loc));
                    None
                }
            },
            ".psc02" => Some(Item::Cpu(CpuLevel::Cmos65C02)),
            ".p02x" | ".p4510" | ".p45gs02" | ".p6280" | ".pce02" | ".pdtv" | ".pm740"
            | ".psweet16" | ".pwc02" => {
                self.error(
                    "E0003",
                    format!("`{name}` is a CPU this assembler does not have (6502, 65C02, 65816)"),
                    Some(loc),
                );
                None
            }
            // Names are case sensitive here; ca65's `.case off` is not offered.
            ".case" => {
                if args[0].text().to_string().trim().eq_ignore_ascii_case("on") {
                    None
                } else {
                    self.error(
                        "E0003",
                        "names are always case sensitive here: only `.case on` is accepted",
                        Some(loc),
                    );
                    None
                }
            }
            // `.charmap from, to`: what a character in a string stands for from now on.
            ".charmap" => {
                let from = self.expr(&args[0], loc)?;
                let to = self.expr(&args[1], loc)?;
                let (from, to) = (self.known_value(&from, loc)?, self.known_value(&to, loc)?);
                match u32::try_from(from).ok().and_then(char::from_u32) {
                    Some(c) if (0..256).contains(&to) => {
                        self.asar.char_table.insert(c, to);
                    }
                    _ => self.error(
                        "E0003",
                        "`.charmap` takes a character code and a byte (0 to 255)",
                        Some(loc),
                    ),
                }
                None
            }
            ".pushcharmap" => {
                self.asar.table_stack.push(self.asar.char_table.clone());
                None
            }
            ".popcharmap" => {
                match self.asar.table_stack.pop() {
                    Some(table) => self.asar.char_table = table,
                    None => {
                        self.error("E0003", "`.popcharmap` without a `.pushcharmap`", Some(loc))
                    }
                }
                None
            }
            // A package of macros: the cc65 files of that name, which are written in ca65's language.
            ".macpack" => {
                let package = args[0].text().to_string().trim().to_ascii_lowercase();
                let text = match package.as_str() {
                    "generic" => include_str!("lower/macpack/generic.mac"),
                    "longbranch" => include_str!("lower/macpack/longbranch.mac"),
                    "cpu" => include_str!("lower/macpack/cpu.mac"),
                    "cbm" => include_str!("lower/macpack/cbm.mac"),
                    "atari" => include_str!("lower/macpack/atari.mac"),
                    "apple2" => include_str!("lower/macpack/apple2.mac"),
                    "snes" => include_str!("lower/macpack/snes.mac"),
                    "iigs" => include_str!("lower/macpack/iigs.mac"),
                    _ => {
                        self.error(
                            "E0004",
                            format!("no macro package `{package}` (there are generic, longbranch, cpu, cbm, atari, apple2, snes and iigs)"),
                            Some(loc),
                        );
                        return None;
                    }
                };
                self.in_macpack = true;
                self.expand(&format!("macpack {package}"), text.to_string(), loc);
                self.in_macpack = false;
                None
            }
            // The rest of the file is not read.
            ".end" => {
                self.ended = true;
                None
            }
            // Room for a struct: as many zero bytes as it is big.
            ".tag" => {
                let other = args[0].text().to_string().trim().to_string();
                let Some(size) = self.consts.get(&format!("{other}::size")).copied() else {
                    self.error("E0003", "`.tag` needs the name of a struct", Some(loc));
                    return None;
                };
                Some(Item::Data {
                    width: 1,
                    items: vec![DataItem::Bytes(vec![0; usize::try_from(size).unwrap_or(0)])],
                })
            }
            ".delmacro" => {
                let key = args[0].text().to_string().trim().to_ascii_lowercase();
                if self.macros.remove(&key).is_none() {
                    self.error("E0003", format!("no macro `{key}` to delete"), Some(loc));
                }
                None
            }
            ".out" | ".warning" => {
                let message = self.string_arg(&args[0], loc, "a message in quotes")?;
                Some(Item::Message {
                    warn: name == ".warning",
                    pieces: vec![MessagePiece::Text(message)],
                })
            }
            ".list" | ".listbytes" | ".pagelen" | ".pagelength" | ".debuginfo" | ".autoimport"
            | ".fileopt" | ".fopt" | ".forceimport" | ".localchar" | ".condes" | ".constructor"
            | ".destructor" | ".interruptor" | ".referto" | ".refto" => None,
            // A string (or numbers) with a zero after it.
            ".asciiz" => {
                let mut items = Vec::new();
                for arg in &args {
                    if arg.kind() == SyntaxKind::StringLit {
                        items.push(DataItem::Bytes(self.string(arg)?.into_bytes()));
                    } else {
                        items.push(DataItem::Value(self.expr(arg, loc)?));
                    }
                }
                items.push(DataItem::Bytes(vec![0]));
                Some(Item::Data { width: 1, items })
            }
            // Words with the high byte first.
            ".dbyt" => {
                let mut items = Vec::new();
                for arg in &args {
                    let v = self.expr(arg, loc)?;
                    let lo = Expr::Binary(BinOp::And, Box::new(v.clone()), Box::new(num(0xFF)));
                    let hi = Expr::Binary(
                        BinOp::And,
                        Box::new(Expr::Binary(BinOp::Shr, Box::new(v), Box::new(num(8)))),
                        Box::new(num(0xFF)),
                    );
                    items.push(DataItem::Value(Expr::Binary(
                        BinOp::Or,
                        Box::new(Expr::Binary(BinOp::Shl, Box::new(lo), Box::new(num(8)))),
                        Box::new(hi),
                    )));
                }
                Some(Item::Data { width: 2, items })
            }
            // One byte of each value: the low, the high, or the bank.
            ".lobytes" | ".hibytes" | ".bankbytes" => {
                let shift = match name.as_str() {
                    ".lobytes" => 0,
                    ".hibytes" => 8,
                    _ => 16,
                };
                let mut items = Vec::new();
                for arg in &args {
                    let v = self.expr(arg, loc)?;
                    let shifted = Expr::Binary(BinOp::Shr, Box::new(v), Box::new(num(shift)));
                    items.push(DataItem::Value(Expr::Binary(
                        BinOp::And,
                        Box::new(shifted),
                        Box::new(num(0xFF)),
                    )));
                }
                Some(Item::Data { width: 1, items })
            }
            ".align" => {
                let boundary = self.expr(&args[0], loc)?;
                let fill = match args.get(1) {
                    Some(node) => Some(self.expr(node, loc)?),
                    None => None,
                };
                Some(Item::Align { boundary, fill })
            }
            ".ds" | ".space" | ".res" => {
                let count = self.expr(&args[0], loc)?;
                let fill = match args.get(1) {
                    Some(node) => Some(self.expr(node, loc)?),
                    None => None,
                };
                Some(Item::Space { count, fill })
            }
            ".fastrom" => None,
            ".sa1rom" if !args.is_empty() => {
                let mut banks = [0u8, 1, 2, 3];
                for (slot, arg) in banks.iter_mut().zip(&args) {
                    let e = self.expr(arg, loc)?;
                    *slot = u8::try_from(self.known_value(&e, loc)?).unwrap_or(0);
                }
                self.asar.mapper = crate::rom::Mapper::Sa1Rom(banks);
                Some(Item::Rom(RomItem::Mapper(self.asar.mapper)))
            }
            ".lorom" | ".hirom" | ".exlorom" | ".exhirom" | ".sa1rom" | ".sfxrom" | ".norom" => {
                crate::rom::Mapper::from_directive(&name[1..])
                    .inspect(|m| self.asar.mapper = *m)
                    .map(|m| Item::Rom(RomItem::Mapper(m)))
            }
            ".fullsa1rom" => {
                self.asar.mapper = crate::rom::Mapper::BigSa1Rom;
                Some(Item::Rom(RomItem::Mapper(self.asar.mapper)))
            }
            ".db" | ".byte" | ".dw" | ".word" | ".dl" | ".long" | ".dd" | ".faraddr" => {
                let width = match name.as_str() {
                    ".db" | ".byte" => 1,
                    ".dw" | ".word" => 2,
                    ".dd" => 4,
                    _ => 3,
                };
                let mut items = Vec::new();
                for arg in &args {
                    if arg.kind() == SyntaxKind::StringLit
                        && ((self.cache.dialect.strings_have_widths_and_tables() && width != 1)
                            || !self.asar.char_table.is_empty())
                    {
                        // Each character is a value (through the table), as wide as the data.
                        for c in self.string(arg)?.chars() {
                            let value = self
                                .asar
                                .char_table
                                .get(&c)
                                .copied()
                                .unwrap_or_else(|| i64::from(u32::from(c)));
                            items.push(DataItem::Value(Expr::Num {
                                value: value & ((1i64 << (8 * width)) - 1),
                                digits: None,
                            }));
                        }
                    } else if arg.kind() == SyntaxKind::StringLit {
                        if width != 1 {
                            self.error(
                                "E0003",
                                format!("a string is only allowed in .db, not `{name}`"),
                                Some(loc),
                            );
                            return None;
                        }
                        items.push(DataItem::Bytes(self.string(arg)?.into_bytes()));
                    } else {
                        items.push(DataItem::Value(self.expr(arg, loc)?));
                    }
                }
                Some(Item::Data { width, items })
            }
            ".segment" => {
                let name = if args[0].kind() == SyntaxKind::NameRef {
                    first_significant(&args[0]).map(|t| t.text().to_string())
                } else {
                    self.string_arg(&args[0], loc, "a segment name")
                };
                Some(Item::Segment(name?))
            }
            ".include" => {
                let file = self.string_arg(&args[0], loc, "a file name in quotes")?;
                self.file(&file, Some(current), Some(loc));
                None // the included file's statements were added in place
            }
            ".incbin" => {
                let file = self.string_arg(&args[0], loc, "a file name in quotes")?;
                let number =
                    |this: &mut Self, node: Option<&SyntaxNode>| -> Option<Option<usize>> {
                        let Some(node) = node else { return Some(None) };
                        match this.expr(node, loc)? {
                            Expr::Num { value, .. } if value >= 0 => Some(Some(value as usize)),
                            _ => {
                                this.error(
                                "E0003",
                                "an .incbin offset and length must be plain non-negative numbers",
                                Some(loc),
                            );
                                None
                            }
                        }
                    };
                let offset = number(self, args.get(1))?.unwrap_or(0);
                let length = number(self, args.get(2))?;
                let loaded = match self.loader.load(&file, Some(current)) {
                    Ok(loaded) => loaded,
                    Err(e) => {
                        self.error("E0004", e.to_string(), Some(loc));
                        return None;
                    }
                };
                let bytes = loaded.bytes;
                let end = length.map_or(bytes.len(), |l| offset.saturating_add(l));
                if offset > bytes.len() || end > bytes.len() {
                    self.error(
                        "E0004",
                        format!("`{}` has only {} byte(s)", loaded.name, bytes.len()),
                        Some(loc),
                    );
                    return None;
                }
                Some(Item::Bytes(bytes[offset..end].to_vec()))
            }
            _ => None,
        }
    }

    /// asar's `name(args)`: the functions that work at read time, or one the program defined.
    fn call(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Expr> {
        let name = first_significant(node)?.text().to_ascii_lowercase();
        let args: Vec<SyntaxNode> = node.children().collect();
        let number = |value: i64| {
            Some(Expr::Num {
                value,
                digits: None,
            })
        };
        let text_of = |this: &mut Self, n: &SyntaxNode| match n.kind() {
            SyntaxKind::StringLit => this.string(n),
            _ => Some(n.text().to_string()),
        };
        match (name.as_str(), args.len()) {
            // The cycles from one label to another, in the order the code is written: the fewest
            // (`cycles`) or the most (`cycles_max`). The assembler keeps a running total at every
            // label, in a symbol of its own.
            // With one label it runs to the first `rts`, `rtl` or `rti` after it, return included.
            ("cycles" | "cycles_max", 1) => {
                let (from, to) = if name == "cycles" {
                    ("cyc", "cycr")
                } else {
                    ("cycx", "cycrx")
                };
                let Expr::Name(label) = self.expr(&args[0], loc)? else {
                    self.error(
                        "E0003",
                        format!("`{name}` takes a label: `{name}(routine)`"),
                        Some(loc),
                    );
                    return None;
                };
                let hide = |prefix: &str| {
                    Expr::Name(
                        label
                            .split('\u{2}')
                            .map(|c| format!("\u{4}{prefix}:{c}"))
                            .collect::<Vec<_>>()
                            .join("\u{2}"),
                    )
                };
                Some(Expr::Binary(
                    BinOp::Sub,
                    Box::new(hide(to)),
                    Box::new(hide(from)),
                ))
            }
            ("cycles" | "cycles_max", 2) => {
                let prefix = if name == "cycles" { "cyc" } else { "cycx" };
                let mut ends = Vec::new();
                for a in &args {
                    let Expr::Name(label) = self.expr(a, loc)? else {
                        self.error(
                            "E0003",
                            format!("`{name}` takes two labels: `{name}(from, to)`"),
                            Some(loc),
                        );
                        return None;
                    };
                    let hidden: Vec<String> = label
                        .split('\u{2}')
                        .map(|c| format!("\u{4}{prefix}:{c}"))
                        .collect();
                    ends.push(Expr::Name(hidden.join("\u{2}")));
                }
                let to = ends.pop()?;
                let from = ends.pop()?;
                Some(Expr::Binary(BinOp::Sub, Box::new(to), Box::new(from)))
            }
            ("defined", 1) => {
                let wanted = text_of(self, &args[0])?;
                let truth = self.known.contains(&self.scoped(&wanted))
                    || (self.cache.dialect.ifdef_sees_text_defines()
                        && self
                            .asar
                            .defines
                            .contains_key(wanted.trim().trim_start_matches('!')));
                number(i64::from(truth))
            }
            ("stringsequal" | "stringsequalnocase", 2) => {
                let (a, b) = (text_of(self, &args[0])?, text_of(self, &args[1])?);
                let equal = if name == "stringsequal" {
                    a == b
                } else {
                    a.eq_ignore_ascii_case(&b)
                };
                number(i64::from(equal))
            }
            (
                "readfile1" | "readfile2" | "readfile3" | "readfile4" | "canreadfile1"
                | "canreadfile2" | "canreadfile3" | "canreadfile4" | "canreadfile" | "filesize"
                | "getfilestatus",
                1..=3,
            ) if self.cache.dialect.has_rom_functions() => {
                let file = text_of(self, &args[0])?;
                let mut numbers = Vec::new();
                for a in &args[1..] {
                    let e = self.expr(a, loc)?;
                    numbers.push(self.known_value(&e, loc)?);
                }
                let current = self.files[loc.file.0 as usize].name.clone();
                let bytes = self
                    .loader
                    .load(&file, Some(&current))
                    .ok()
                    .map(|l| l.bytes);
                let read = |width: usize, at: i64| -> Option<i64> {
                    let at = usize::try_from(at).ok()?;
                    let b = bytes.as_ref()?.get(at..at.checked_add(width)?)?;
                    Some(b.iter().rev().fold(0i64, |sum, b| sum << 8 | i64::from(*b)))
                };
                let width = name
                    .as_bytes()
                    .last()
                    .filter(|b| b.is_ascii_digit())
                    .map(|b| usize::from(b - b'0'));
                let value = match (name.as_str(), numbers.as_slice()) {
                    ("filesize", []) => bytes.as_ref().map_or(0, |b| b.len() as i64),
                    ("getfilestatus", []) => i64::from(bytes.is_none()),
                    ("canreadfile", [at, len]) => i64::from(bytes.as_ref().is_some_and(|b| {
                        usize::try_from(*at)
                            .ok()
                            .zip(usize::try_from(*len).ok())
                            .is_some_and(|(a, l)| a.saturating_add(l) <= b.len())
                    })),
                    (n, [at]) if n.starts_with("canreadfile") => {
                        i64::from(read(width?, *at).is_some())
                    }
                    (n, [at]) if n.starts_with("readfile") => match read(width?, *at) {
                        Some(v) => v,
                        None => {
                            self.error(
                                "E0004",
                                format!("cannot read from `{file}` at {at}"),
                                Some(loc),
                            );
                            return None;
                        }
                    },
                    (n, [at, default]) if n.starts_with("readfile") => {
                        read(width?, *at).unwrap_or(*default)
                    }
                    _ => {
                        self.error("E0003", format!("`{name}` is used wrongly"), Some(loc));
                        return None;
                    }
                };
                number(value)
            }
            ("bank", 1) => Some(Expr::Unary(UnOp::Bank, Box::new(self.expr(&args[0], loc)?))),
            ("pc", 0) => Some(Expr::Pc),
            ("sizeof" | "objectsize", 1) => {
                let key = text_of(self, &args[0])?;
                let key = key.trim();
                let Some(&(_, size, object)) = self.asar.structs.get(key) else {
                    self.error("E0003", format!("there is no struct `{key}`"), Some(loc));
                    return None;
                };
                number(if name == "sizeof" { size } else { object })
            }
            _ => {
                let texts: Vec<String> = args.iter().map(|a| a.text().to_string()).collect();
                let Some(body) = self.asar_function_text(&name, &texts) else {
                    // Something the evaluator knows, or a mistake it will report.
                    let args = args
                        .iter()
                        .map(|a| self.expr(a, loc))
                        .collect::<Option<Vec<_>>>()?;
                    return Some(Expr::Func(name, args));
                };
                let parsed = self.cache.parse(&format!("db {body}"));
                let syntax = parsed.syntax();
                let expr = syntax
                    .descendants()
                    .find(|n| n.kind() == SyntaxKind::Directive)?
                    .children()
                    .next()?;
                self.expr(&expr, loc)
            }
        }
    }

    fn string(&mut self, node: &SyntaxNode) -> Option<String> {
        let token = first_significant(node)?;
        Some(unescape(strip_quotes(token.text())))
    }

    fn string_arg(&mut self, node: &SyntaxNode, loc: Loc, what: &str) -> Option<String> {
        if node.kind() == SyntaxKind::StringLit {
            self.string(node)
        } else {
            self.error("E0003", format!("expected {what}"), Some(loc));
            None
        }
    }

    // --- expressions ---

    /// How asar is doing its math now: `math pri` and `math round`, as set or as the `asar 1.90`
    /// line made them the default.
    pub(super) fn math_mode(&self) -> crate::expr::MathMode {
        crate::expr::MathMode {
            pri: self.asar.math_pri || self.asar.default_math_pri,
            truncate: self.asar.math_round && !self.asar.default_math_round_off,
        }
    }

    /// The value of math that has to be worked out in floating point (a decimal, a function such as
    /// `sin`, or in asar a division with `math round` off); `None` for anything else. In the
    /// native syntax the operators have their usual priority, and a name that is a constant known
    /// by now (a `.repeat` counter, an `=` equate) has its value.
    pub(super) fn float_math(&self, text: &str) -> Option<f64> {
        if self.cache.dialect.has_native_float_math() {
            if !(has_decimal_point(text) || crate::expr::calls_native_math(text)) {
                return None;
            }
            let mode = crate::expr::MathMode {
                pri: true,
                truncate: false,
            };
            let lookup = |name: &str| {
                let name = self.scoped(name);
                let name = self.alias.get(&name).cloned().unwrap_or(name);
                self.consts.get(&name).map(|v| *v as f64)
            };
            return crate::expr::eval_float_with(text, mode, &lookup);
        }
        let mode = self.math_mode();
        let wanted = has_decimal_point(text)
            || crate::expr::calls_float_function(text)
            || !mode.pri
            || (!mode.truncate && text.contains('/'));
        if !wanted {
            return None;
        }
        crate::expr::eval_float(text, mode)
    }

    fn expr(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Expr> {
        use SyntaxKind::*;
        // asar does its math in floating point: a sum of decimals is worked out as one (and so is
        // a division, once `math round` is off: `7/2*2` is 7 there, and 6 with whole numbers).
        if matches!(node.kind(), Binary | Call | Paren | Unary) {
            let text = node.text().to_string();
            if let Some(f) = self.float_math(&text) {
                // A whole number (give or take rounding) is that; anything else is at least one
                // away from zero, so that it still counts as "not zero". (What a trig or log
                // function, or a division of whole numbers, gives is cut off like a C cast,
                // which is what a table of them wants.)
                let near = f.round();
                let value = if self.cache.dialect.has_native_float_math() {
                    // A result that is a whole number give or take rounding (`sin(pi/2) * 256`) is
                    // that number; any other is cut off toward zero (`round()` is there for more).
                    if (f - near).abs() < 1e-9 {
                        near as i64
                    } else {
                        f.trunc() as i64
                    }
                } else if (f - near).abs() < 1e-9 && !crate::expr::calls_float_function(&text) {
                    near as i64
                } else if crate::expr::calls_float_function(&text) || !has_decimal_point(&text) {
                    f.trunc() as i64
                } else {
                    f.trunc() as i64 + f.signum() as i64
                };
                return Some(Expr::Num {
                    value,
                    digits: None,
                });
            }
        }
        match node.kind() {
            Literal => {
                let token = first_significant(node)?;
                if token.kind() == Char {
                    let body = unescape(strip_quotes(token.text()));
                    let c = body.chars().next()?;
                    return Some(Expr::Num {
                        value: self
                            .asar
                            .char_table
                            .get(&c)
                            .copied()
                            .unwrap_or_else(|| i64::from(u32::from(c))),
                        digits: None,
                    });
                }
                // Where fractions are cut off (not rounded away from zero), `1.9` is 1.
                let cut = self.cache.dialect.has_native_float_math()
                    && token.text().contains('.')
                    && token.text().parse::<f64>().is_ok();
                match parse_number(token.text()) {
                    Some(_) if cut => Some(Expr::Num {
                        value: token.text().parse::<f64>().unwrap_or(0.0).trunc() as i64,
                        digits: None,
                    }),
                    Some((value, digits)) => Some(Expr::Num { value, digits }),
                    None => {
                        self.error(
                            "E0006",
                            format!("`{}` is not a valid number", token.text()),
                            Some(loc),
                        );
                        None
                    }
                }
            }
            NameRef
                if matches!(
                    first_significant(node)?.kind(),
                    SyntaxKind::Plus | SyntaxKind::Minus
                ) =>
            {
                // The nearest `-` before, or the next `+` after.
                let text: String = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .map(|t| t.text().to_string())
                    .collect();
                let defined = self.asar.anonymous.get(&text).copied().unwrap_or(0);
                let n = if text.starts_with('+') {
                    defined + 1
                } else {
                    defined
                };
                Some(Expr::Name(format!(
                    "\u{1}{}{text}{n}",
                    self.asar.anon_prefix
                )))
            }
            NameRef if self.cache.dialect.has_namespaced_names() => {
                let text: String = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .filter(|t| !t.kind().is_trivia())
                    .map(|t| t.text().to_string())
                    .collect();
                Some(Expr::Name(self.asar_ref(&text)))
            }
            NameRef => {
                let whole: String = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .filter(|t| !t.kind().is_trivia())
                    .map(|t| t.text().to_string())
                    .collect();
                let name = self.scoped(&whole);
                let name = self.in_scope_ref(&name);
                let name = self.alias.get(&name).cloned().unwrap_or(name);
                for part in name.split('\u{2}') {
                    self.used.insert(part.to_string());
                }
                if self.cache.auto_import
                    && !matches!(name.to_ascii_lowercase().as_str(), "a" | "x" | "y" | "s")
                    && self.referenced_set.insert(name.clone())
                {
                    self.referenced.push(name.clone());
                }
                Some(Expr::Name(name))
            }
            Call => self.call(node, loc),
            PcRef => Some(Expr::Pc),
            Paren => self.expr(&node.children().next()?, loc),
            Unary if first_significant(node)?.kind() == Bang => {
                // `!e` is 1 when `e` is 0.
                Some(Expr::Binary(
                    BinOp::Eq,
                    Box::new(self.expr(&node.children().next()?, loc)?),
                    Box::new(Expr::Num {
                        value: 0,
                        digits: None,
                    }),
                ))
            }
            Unary => {
                let rules = self.cache.dialect.expr_rules();
                let op = match rules.prefix_op(first_significant(node)?.kind()) {
                    Some(crate::dialects::Prefix::Op(op)) => op,
                    _ => UnOp::Bank,
                };
                Some(Expr::Unary(
                    op,
                    Box::new(self.expr(&node.children().next()?, loc)?),
                ))
            }
            Binary => {
                let op = self
                    .cache
                    .dialect
                    .expr_rules()
                    .binary_op(first_significant(node)?.kind())
                    .map_or(BinOp::LOr, |b| b.op);
                let mut operands = node.children();
                let left = self.expr(&operands.next()?, loc)?;
                let right = self.expr(&operands.next()?, loc)?;
                Some(Expr::Binary(op, Box::new(left), Box::new(right)))
            }
            OperandImmediate => {
                self.error(
                    "E0003",
                    "`#` is only allowed in an instruction or a macro call",
                    Some(loc),
                );
                None
            }
            StringLit => {
                self.error(
                    "E0003",
                    "a string is only allowed in .db, .include and .incbin",
                    Some(loc),
                );
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn line_starts_and_paths() {
        let file = SourceFile::new("f", "ab\ncd\n\nx");
        assert_eq!(file.line_start(0), 0);
        assert_eq!(file.line_start(1), 3);
        assert_eq!(file.line_start(2), 6);
        assert_eq!(file.line_start(3), 7);
        assert_eq!(file.line_start(9), 8);
        assert_eq!(normalize_path("a/./b/../c"), "a/c");
        assert_eq!(normalize_path("a/b/../../c"), "c");
        assert_eq!(normalize_path("../a"), "../a");
        assert_eq!(normalize_path("a/../../b"), "../b");
        assert_eq!(normalize_path("../../a"), "../../a");
        assert_eq!(normalize_path("/../a"), "/../a");
        assert_eq!(normalize_path("x"), "x");
        assert_eq!(canonical_directive("INCSRC"), ".include");
        assert_eq!(canonical_directive("incsrc"), ".include");
        assert_eq!(canonical_directive(".Org"), ".org");
        assert_eq!(canonical_directive("db"), ".db");
    }

    use super::*;

    #[test]
    fn line_and_column_of_an_offset() {
        let file = SourceFile::new("a.s", "ab\n\ncd é\nlast");
        assert_eq!(file.line_col(0), (1, 1));
        assert_eq!(file.line_col(1), (1, 2));
        assert_eq!(file.line_col(2), (1, 3)); // the newline itself is the end of line 1
        assert_eq!(file.line_col(3), (2, 1)); // an empty line
        assert_eq!(file.line_col(4), (3, 1));
        assert_eq!(file.line_col(9), (3, 5)); // after the two-byte `é`: columns count characters
        assert_eq!(file.line_col(10), (4, 1));
        assert_eq!(file.line_col(14), (4, 5)); // the end of the text
        assert_eq!(file.line_col(999), (4, 5)); // past the end: clamped
        assert_eq!(SourceFile::new("e.s", "").line_col(0), (1, 1));
    }

    #[test]
    fn split_args_respects_nesting() {
        let split = Lowerer::split_args;
        assert_eq!(split(""), Vec::<String>::new());
        assert_eq!(split(" a , b "), ["a", "b"]);
        assert_eq!(
            split("(1,2), [3,4], \"x,y\", ','"),
            ["(1,2)", "[3,4]", "\"x,y\"", "','"]
        );
    }
}
