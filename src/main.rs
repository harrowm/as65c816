//! The `as65c816` command line.

mod disk_cmd;

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use as65c816::diag::Diagnostics;
use as65c816::disasm::{DisasmOptions, Guide, Map as CodeMap, Symbols, disassemble_with};
use as65c816::format::format_source;
use as65c816::ihex::IntelHex;
use as65c816::listing::{
    Bsnes, Plain, SymbolFormat, labels_of, listing_with, segment_labels_of, write_segment_symbols,
};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::report::{render, render_snippet};
use as65c816::snes::{MapMode, SnesRom};
use as65c816::source::FsLoader;
use as65c816::{Assembly, Options, assemble};
use clap::{Args, Parser, Subcommand, ValueEnum};
use m65c816_isa::level::CpuLevel;

#[derive(Parser)]
#[command(version, about = "A fully featured assembler for the 65C816")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum Cpu {
    #[value(name = "6502")]
    Nmos6502,
    #[value(name = "65c02")]
    Cmos65C02,
    #[value(name = "65c816")]
    W65C816,
}

impl From<Cpu> for CpuLevel {
    fn from(cpu: Cpu) -> CpuLevel {
        match cpu {
            Cpu::Nmos6502 => CpuLevel::Nmos6502,
            Cpu::Cmos65C02 => CpuLevel::Cmos65C02,
            Cpu::W65C816 => CpuLevel::W65C816,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum ArchName {
    #[value(name = "65816")]
    W65816,
    /// The NMOS 6502 (a BBC Micro, an Apple II...): no REP or SEP.
    #[value(name = "6502")]
    Nmos6502,
    /// The 65C02.
    #[value(name = "65c02")]
    Cmos65C02,
    Spc700,
    Superfx,
}

impl From<ArchName> for as65c816::arch::Arch {
    fn from(arch: ArchName) -> Self {
        match arch {
            ArchName::W65816 | ArchName::Nmos6502 | ArchName::Cmos65C02 => {
                as65c816::arch::Arch::W65816
            }
            ArchName::Spc700 => as65c816::arch::Arch::Spc700,
            ArchName::Superfx => as65c816::arch::Arch::SuperFx,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    /// The bytes from the lowest to the highest address.
    Bin,
    /// A SNES cartridge image, with header and checksum.
    Snes,
    /// Intel HEX text.
    Ihex,
}

#[derive(Clone, Copy, ValueEnum)]
enum Map {
    Lorom,
    Hirom,
}

#[derive(Clone, Copy, ValueEnum)]
enum SymbolKind {
    /// `[labels]` and `BB:AAAA name`, for bsnes, Mesen and no$sns.
    Bsnes,
    /// `name = $ADDRESS`, which can be `.include`d.
    Plain,
    /// `SEGMENT:OFFSET name`, for an `--omf` build (the loader decides the address).
    Segment,
}

#[derive(Clone, Copy, ValueEnum)]
enum ErrorFormat {
    Human,
    Short,
}

#[derive(Subcommand)]
enum Command {
    /// Assemble a source file.
    Build(BuildArgs),
    /// Run the program's `.test` blocks on the CPU model.
    Test(BuildArgs),
    /// Join object files into an image, as a memory layout says.
    Link(LinkArgs),
    /// Disassemble a binary into source that assembles back to the same bytes.
    Disasm(DisasmArgs),
    /// Format source files in the one house style.
    Fmt(FmtArgs),
    /// Make a ProDOS disk image and put programs, folders and Finder icons on it.
    Disk(disk_cmd::DiskArgs),
    /// Run the language server on standard input and output.
    Lsp,
}

#[derive(Args)]
struct FmtArgs {
    /// The files to format.
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// Do not write anything; exit 1 if any file would change.
    #[arg(long, conflicts_with_all = ["write", "diff"])]
    check: bool,
    /// Do not write anything; show what would change, and exit 1 if any file would.
    #[arg(long, conflicts_with = "write")]
    diff: bool,
    /// With `--write`: refuse to rewrite a file when more than this percent of its lines would
    /// change (the first format of an old file may touch most of it: look at `--diff` first). Files
    /// shorter than 20 lines are always written.
    #[arg(long, default_value_t = 30.0, value_name = "PERCENT")]
    max_change: f64,
    /// With `--write`: rewrite the file whatever share of it changes.
    #[arg(long)]
    force: bool,
    /// Rewrite the files in place (default: print the result; one file only).
    #[arg(short, long)]
    write: bool,
    /// The files are dotless: format them and keep them dotless.
    #[arg(long, conflicts_with_all = ["to_dotless", "to_dotted"])]
    dotless: bool,
    /// Also rewrite the directives, functions and operators without their dots.
    #[arg(long, conflicts_with = "to_dotted")]
    to_dotless: bool,
    /// Also rewrite a dotless file with the dots in (the ca65 spelling).
    #[arg(long)]
    to_dotted: bool,
    /// With `--to-dotless` or `--to-dotted`: change only the spelling, and leave the layout.
    #[arg(long)]
    spelling_only: bool,
}

#[derive(Args)]
struct DisasmArgs {
    input: PathBuf,
    /// The address of the first byte (decimal, `$hex` or `0xhex`).
    #[arg(long, default_value = "0", value_parser = parse_address)]
    origin: u32,
    /// Skip this many bytes at the start of the file (a header, say).
    #[arg(long, default_value = "0", value_parser = parse_address)]
    skip: u32,
    /// Stop after this many bytes.
    #[arg(long, value_parser = parse_address)]
    length: Option<u32>,
    /// Start with the accumulator 16 bits wide.
    #[arg(long)]
    m16: bool,
    /// Start with the index registers 16 bits wide.
    #[arg(long)]
    x16: bool,
    /// Do not follow REP and SEP.
    #[arg(long)]
    no_track: bool,
    /// Add `; address: bytes` comments.
    #[arg(long)]
    annotate: bool,
    /// The CPU the bytes are for (default 65816).
    #[arg(long, value_enum)]
    arch: Option<ArchName>,
    /// Names for addresses, one `ADDRESS NAME` per line (hex, or `BB:AAAA`): labels where code
    /// starts at them, and names in `jsr`, `jmp`, `jsl`, `jml` and branch operands.
    #[arg(long)]
    symbols: Option<PathBuf>,
    /// Which ranges are code and which data, one `START-END KIND` per line (hex, both ends
    /// included; KIND is code, bytes, words or string). Data is written as `.db` / `.dw`.
    #[arg(long)]
    map: Option<PathBuf>,
    /// Where code starts (repeatable). With any, only what is reached from them by following
    /// branches, jumps and calls, and what `--map` says is code, is decoded; the rest is data.
    #[arg(long, value_parser = parse_address)]
    entry: Vec<u32>,
    /// Write the source here (default: standard output).
    #[arg(short, long)]
    output: Option<PathBuf>,
}

fn parse_address(text: &str) -> Result<u32, String> {
    let parsed = match text.strip_prefix("0x").or_else(|| text.strip_prefix('$')) {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => text.parse(),
    };
    parsed
        .ok()
        .filter(|a| *a <= 0xFF_FFFF)
        .ok_or_else(|| format!("`{text}` is not an address (0..$FFFFFF)"))
}

#[derive(Args)]
struct BuildArgs {
    input: PathBuf,
    /// More source files of the same program (WLA-DX: the other object files), read after the
    /// first, each with its own macros and defines, into one layout.
    more: Vec<PathBuf>,
    /// Where to write the result (default: the input with the format's extension).
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// A directory to search for `.include` and `.incbin` files (repeatable).
    #[arg(short = 'I', long = "include")]
    include: Vec<String>,
    /// Refuse instructions the CPU does not have (default: the project file's, else 65c816).
    #[arg(long, value_enum)]
    cpu: Option<Cpu>,
    /// The CPU the code is for: 65816 (the default), spc700 (the SNES sound CPU) or superfx.
    /// `.arch` in the source changes it as it goes.
    #[arg(long, value_enum)]
    arch: Option<ArchName>,
    /// Ignore any `as65c816.toml` project file.
    #[arg(long)]
    no_project: bool,
    /// WLA-DX: the input is a link file (what `wlalink` reads). Its objects and libraries are the
    /// sources of the same names (`main.o` is `main.s`), in its order; its `[definitions]`,
    /// `[header]`, `[footer]`, `[sections]` and `[ramsections]` are acted on.
    #[arg(long)]
    linkfile: bool,
    /// With `--linkfile`: leave out the sections that nothing refers to (`wlalink -d`).
    #[arg(long, requires = "linkfile")]
    discard_unused: bool,
    #[arg(skip)]
    plan: Option<as65c816::wla_link::LinkPlan>,
    /// Size operands the way ca65 does: by value alone (`lda $0012` is direct page, not absolute
    /// because it was written with four digits), and a label in a `--config` segment is an address
    /// within its bank (`jsr label` stays a `jsr` even above $FFFF).
    #[arg(long)]
    ca65_sizing: bool,
    /// Warn about every label that nothing uses (W0043) and every variable that is only written to
    /// (W0044). Labels with an `@` are always checked.
    #[arg(long)]
    warn_unused: bool,
    /// 16-bit-only program: every routine starts with 16-bit A, X and Y, and `sep`, `.a8` and
    /// `.i8` are errors (E0041). `.require any` opens an exception.
    #[arg(long)]
    wide: bool,
    /// Let native syntax use the ROM-patching directives too (`.freespace`, `.pushpc`, `.lorom`,
    /// `.base` ...), which are otherwise asar's.
    #[arg(long)]
    rom_directives: bool,
    /// Read asar's dialect: instructions may start in column 0 (a label needs its colon) and
    /// directives have no leading dot. Partial: see the README.
    #[arg(long)]
    asar: bool,
    /// The language of the source: `native` (default: ca65 and our additions), `ca65` (strictly
    /// ca65's: dotted directives, none of our additions), `asar`, `wla` (WLA-DX) or `merlin` (Merlin 32). `--asar` is
    /// `--dialect asar`.
    #[arg(long, value_parser = clap::value_parser!(as65c816::Dialect))]
    dialect: Option<as65c816::Dialect>,
    /// Only the dotted spelling of directives, functions and operators (`.if`, `.strlen(s)`): by
    /// default the dot is optional (`if`, `strlen(s)`, `and`), and a reserved word wanted as a name
    /// is written `r#name`. Also `dotless = false` in the project file.
    #[arg(long)]
    no_dotless: bool,
    /// Make a relocatable object file for `link`, instead of an image.
    #[arg(long, conflicts_with_all = ["config", "omf"])]
    object: bool,
    /// With `--object`: a name that is used but never defined is an import, as with ca65's `-U`
    /// (the linker may know it, like `__SEGMENT_LOAD__`).
    #[arg(short = 'U', long)]
    auto_import: bool,
    #[command(flatten)]
    out: OutputArgs,
    #[command(flatten)]
    omf: OmfArgs,
    /// Define a constant before assembling: `-D NAME` (as 1) or `-D NAME=VALUE` (repeatable).
    #[arg(short = 'D', long = "define", value_parser = parse_define)]
    define: Vec<(String, i64)>,
    /// How to show errors: `human` (the source line, underlined) or `short` (one line each).
    #[arg(long, value_enum, default_value = "human")]
    error_format: ErrorFormat,
    /// A TOML memory layout: where `.segment`s go (see the README).
    #[arg(long)]
    config: Option<PathBuf>,
    /// Write a symbol file of the labels.
    #[arg(long)]
    symbols: Option<PathBuf>,
    /// The symbol file format (default `bsnes`; `segment` with `--omf`).
    #[arg(long, value_enum)]
    symbol_format: Option<SymbolKind>,
    /// Write a listing (address, bytes, source line).
    #[arg(long)]
    listing: Option<PathBuf>,
    /// In the listing, show the cycles each instruction takes: `[2]`, or `[3-4]` (the fewest to
    /// the most) where it depends on a branch, a page crossing or the direct page register.
    #[arg(long, requires = "listing")]
    cycles: bool,
}

/// Apple IIgs OMF load files (for `build` and `link`).
#[derive(Args)]
struct OmfArgs {
    /// Write an Apple IIgs OMF load file: the loader places each segment, so addresses are
    /// relocations and no memory layout is needed.
    #[arg(long, conflicts_with = "config")]
    omf: bool,
    /// OMF: how relocations are written.
    #[arg(long, value_enum, default_value = "none", requires = "omf")]
    omf_compress: OmfCompress,
    /// OMF: segment header version.
    #[arg(long, value_enum, default_value = "2.0", requires = "omf")]
    omf_version: OmfVersion,
    /// OMF: describe a segment, `NAME=kind,attribute,...` (repeatable). Kinds: code, data,
    /// jump-table, pathname, init, dp-stack. Attributes: bank-relative, skip, reloadable,
    /// absolute-bank, no-special-memory, position-independent, private, dynamic;
    /// `align=none|page|bank`, `org=ADDRESS`, `load-name=NAME`.
    #[arg(long = "omf-segment", requires = "omf", value_parser = as65c816::omf::SegmentSpec::parse)]
    omf_segments: Vec<(String, as65c816::omf::SegmentSpec)>,
    /// OMF: add a direct page and stack segment of this many bytes.
    #[arg(long, requires = "omf", value_parser = parse_address)]
    omf_stack: Option<u32>,
    /// OMF: the name where the program starts (default: the start of the first segment).
    #[arg(long, requires = "omf")]
    omf_entry: Option<String>,
    /// OMF: the load name of the segments (up to 10 characters).
    #[arg(long, requires = "omf", default_value = "")]
    omf_load_name: String,
    /// OMF: write the file as Merlin 32 does (fixed 10-character names, SUPER relocations).
    #[arg(long, requires = "omf")]
    omf_merlin: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum OmfCompress {
    /// RELOC and INTERSEG records: every loader reads them.
    None,
    /// cRELOC and cINTERSEG.
    Compact,
    /// SUPER records (GS/OS 5 and later).
    Super,
}

#[derive(Clone, Copy, ValueEnum)]
enum OmfVersion {
    #[value(name = "2.0")]
    V20,
    #[value(name = "2.1")]
    V21,
}

impl OmfArgs {
    fn options(&self) -> as65c816::omf::OmfOptions {
        use as65c816::omf::{Compress, OmfOptions, Version};
        OmfOptions {
            version: match self.omf_version {
                OmfVersion::V20 => Version::V20,
                OmfVersion::V21 => Version::V21,
            },
            compress: match self.omf_compress {
                OmfCompress::None => Compress::None,
                OmfCompress::Compact => Compress::Compact,
                OmfCompress::Super => Compress::Super,
            },
            segments: self.omf_segments.iter().cloned().collect(),
            stack: self.omf_stack,
            entry: self.omf_entry.clone(),
            load_name: self.omf_load_name.clone(),
            merlin: self.omf_merlin,
        }
    }
}

/// Join `objects` into an OMF load file at `output`.
fn write_omf(objects: &[as65c816::object::Object], args: &OmfArgs, output: &Path) -> ExitCode {
    match as65c816::omf::link_omf(objects, &args.options()) {
        Ok(bytes) => match write_file(output, &bytes) {
            Ok(()) => ExitCode::SUCCESS,
            Err(code) => code,
        },
        Err(errors) => {
            for e in &errors {
                eprintln!("error: {e}");
            }
            eprintln!(
                "error: could not make a load file ({} error{})",
                errors.len(),
                if errors.len() == 1 { "" } else { "s" }
            );
            ExitCode::from(1)
        }
    }
}

/// How the finished image is written (for `build` and `link`).
#[derive(Args)]
struct OutputArgs {
    /// The byte that fills gaps (between `.org` regions, or after a ROM's code).
    #[arg(long, default_value = "0", value_parser = parse_byte)]
    fill: u8,
    /// The output file format.
    #[arg(long, value_enum, default_value = "bin")]
    format: Format,
    /// SNES: the memory map (default lorom).
    #[arg(long, value_enum, default_value = "lorom")]
    map: Map,
    /// SNES: the internal title, up to 21 ASCII characters (default: the input's name).
    #[arg(long)]
    title: Option<String>,
    /// SNES: set the FastROM bit in the header.
    #[arg(long)]
    fast: bool,
    /// SNES: the destination code in the header.
    #[arg(long, default_value = "1")]
    region: u8,
    /// SNES: the ROM version in the header.
    #[arg(long = "rom-version", default_value = "0")]
    rom_version: u8,
    /// SNES: the chipset in the header, a byte or a name (none, ram, ram-battery, dsp, super-fx,
    /// super-fx-ram, sa1, sa1-ram, sa1-ram-battery...).
    #[arg(long, value_parser = parse_chipset)]
    chipset: Option<u8>,
    /// SNES: the cartridge RAM in KiB (rounded up to a power of two).
    #[arg(long, default_value = "0")]
    ram_kib: u32,
    /// SNES: the whole map-mode byte, when it is not the plain LoROM/HiROM one (`0x23` for the SA-1).
    #[arg(long, value_parser = parse_byte)]
    map_byte: Option<u8>,
    /// SNES: the Super FX expansion RAM size code.
    #[arg(long, default_value = "0", value_parser = parse_byte)]
    expansion_ram: u8,
}

#[derive(Args)]
struct LinkArgs {
    /// The object files (from `build --object`), in the order their sections are joined.
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// Where to write the result (default: the first input with the format's extension).
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// A TOML memory layout (default: the `[[area]]`/`[[segment]]` of `as65c816.toml`).
    #[arg(long)]
    config: Option<PathBuf>,
    /// Ignore any `as65c816.toml` project file.
    #[arg(long)]
    no_project: bool,
    #[command(flatten)]
    out: OutputArgs,
    #[command(flatten)]
    omf: OmfArgs,
    /// Write a symbol file of the exported names.
    #[arg(long)]
    symbols: Option<PathBuf>,
    /// The symbol file format (default `bsnes`; `segment` with `--omf`).
    #[arg(long, value_enum)]
    symbol_format: Option<SymbolKind>,
}

fn parse_byte(text: &str) -> Result<u8, String> {
    let parsed = match text.strip_prefix("0x").or_else(|| text.strip_prefix('$')) {
        Some(hex) => u8::from_str_radix(hex, 16),
        None => text.parse(),
    };
    parsed.map_err(|_| format!("`{text}` is not a byte (0..255, or 0x00..0xff)"))
}

fn parse_chipset(text: &str) -> Result<u8, String> {
    as65c816::snes::chipset::named(text)
        .map_or_else(|| parse_byte(text), Ok)
        .map_err(|_| {
            format!(
                "`{text}` is not a chipset name (none, ram, dsp, super-fx, sa1-ram...) or a byte"
            )
        })
}

fn parse_define(text: &str) -> Result<(String, i64), String> {
    let (name, value) = text.split_once('=').unwrap_or((text, "1"));
    let valid = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid {
        return Err(format!("`{name}` is not a name"));
    }
    let number = match value.strip_prefix('$').or_else(|| value.strip_prefix("0x")) {
        Some(hex) => i64::from_str_radix(hex, 16),
        None => value.parse(),
    };
    number
        .map(|n| (name.to_string(), n))
        .map_err(|_| format!("`{value}` is not a number"))
}

/// With `--linkfile`: the input is a link file, so the sources, definitions and the rest come from
/// it.
fn prepare_linkfile(args: &mut BuildArgs) -> Result<(), ExitCode> {
    if !args.linkfile {
        return Ok(());
    }
    let fail = |message: String| {
        eprintln!("error: {message}");
        ExitCode::from(2)
    };
    let text = std::fs::read_to_string(&args.input)
        .map_err(|e| fail(format!("cannot read `{}`: {e}", args.input.display())))?;
    let mut plan = as65c816::wla_link::LinkPlan::parse(&text)
        .map_err(|e| fail(format!("{}: {e}", args.input.display())))?;
    if let Some(group) = plan.unsupported.first() {
        return Err(fail(format!(
            "{}: `{group}` is not acted on here",
            args.input.display()
        )));
    }
    plan.discard_unused = args.discard_unused;
    let mut sources = Vec::new();
    for file in plan
        .objects
        .iter()
        .chain(plan.libraries.iter().map(|l| &l.file))
    {
        let source =
            as65c816::wla_link::source_for(file, |c| Path::new(c).is_file()).ok_or_else(|| {
                fail(format!(
                    "no source for `{file}` (looked for `.s` and `.asm`)"
                ))
            })?;
        sources.push(PathBuf::from(source));
    }
    if sources.is_empty() {
        return Err(fail(format!("{} lists no files", args.input.display())));
    }
    for (name, value) in &plan.definitions {
        let (name, value) = parse_define(&format!("{name}={value}")).map_err(&fail)?;
        if !args.define.iter().any(|(n, _)| *n == name) {
            args.define.push((name, value));
        }
    }
    if args.output.is_none() {
        args.output = Some(args.input.with_extension("rom"));
    }
    let mut sources = sources.into_iter();
    args.input = sources.next().expect("a source was found");
    args.more = sources.collect();
    args.plan = Some(plan);
    Ok(())
}

/// With a link file: its header goes before the program and its footer after.
fn with_header_and_footer(args: &BuildArgs, mut bytes: Vec<u8>) -> Result<Vec<u8>, ExitCode> {
    let Some(plan) = &args.plan else {
        return Ok(bytes);
    };
    let read = |names: &[String]| -> Result<Vec<u8>, ExitCode> {
        let mut all = Vec::new();
        for name in names {
            match std::fs::read(name) {
                Ok(part) => all.extend(part),
                Err(e) => {
                    eprintln!("error: cannot read `{name}`: {e}");
                    return Err(ExitCode::from(2));
                }
            }
        }
        Ok(all)
    };
    let (head, foot) = (read(&plan.header)?, read(&plan.footer)?);
    bytes.splice(0..0, head);
    bytes.extend(foot);
    Ok(bytes)
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Build(mut args) => match prepare_linkfile(&mut args) {
            Ok(()) => build(&args),
            Err(code) => code,
        },
        Command::Test(mut args) => match prepare_linkfile(&mut args) {
            Ok(()) => test(&args),
            Err(code) => code,
        },
        Command::Link(args) => link(&args),
        Command::Disasm(args) => disasm(&args),
        Command::Fmt(args) => fmt(&args),
        Command::Disk(args) => disk_cmd::disk(args),
        Command::Lsp => lsp(),
    }
}

fn show_diagnostics(diagnostics: &Diagnostics, assembly: &Assembly, how: ErrorFormat) {
    for diagnostic in diagnostics.iter() {
        match how {
            ErrorFormat::Short => eprintln!("{}", render(diagnostic, &assembly.files)),
            ErrorFormat::Human => {
                let styled = std::io::stderr().is_terminal();
                eprintln!("{}\n", render_snippet(diagnostic, &assembly.files, styled));
            }
        }
    }
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), ExitCode> {
    std::fs::write(path, bytes).map_err(|e| {
        eprintln!("error: cannot write `{}`: {e}", path.display());
        ExitCode::from(2)
    })
}

/// The output format the flags ask for. `input` names the SNES title when none is given.
fn make_format(out: &OutputArgs, input: &Path) -> Box<dyn OutputFormat> {
    match out.format {
        Format::Bin => Box::new(RawBinary { fill: out.fill }),
        Format::Ihex => Box::new(IntelHex),
        Format::Snes => {
            let title = out.title.clone().unwrap_or_else(|| {
                let stem = input
                    .file_stem()
                    .map_or(String::new(), |s| s.to_string_lossy().to_uppercase());
                stem.chars()
                    .filter(|c| c.is_ascii_graphic() || *c == ' ')
                    .take(21)
                    .collect()
            });
            let map = match out.map {
                Map::Lorom => MapMode::LoRom,
                Map::Hirom => MapMode::HiRom,
            };
            let mut rom = SnesRom::new(map, &title);
            rom.fast = out.fast;
            rom.region = out.region;
            rom.version = out.rom_version;
            rom.fill = out.fill;
            rom.chipset = out.chipset.unwrap_or(0);
            rom.ram_kib = out.ram_kib;
            rom.map_byte = out.map_byte;
            rom.expansion_ram = out.expansion_ram;
            Box::new(rom)
        }
    }
}

fn link(args: &LinkArgs) -> ExitCode {
    let mut objects = Vec::new();
    for path in &args.inputs {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => {
                eprintln!("error: cannot read `{}`: {e}", path.display());
                return ExitCode::from(2);
            }
        };
        match as65c816::object::Object::from_bytes(&bytes) {
            Ok(object) => objects.push(object),
            Err(e) => {
                eprintln!("error: {}: {e}", path.display());
                return ExitCode::from(2);
            }
        }
    }
    if args.omf.omf {
        if args.symbols.is_some() {
            eprintln!("error: `link --omf` cannot write `--symbols`; use `build --omf --symbols`");
            return ExitCode::from(2);
        }
        let output = args
            .output
            .clone()
            .unwrap_or_else(|| args.inputs[0].with_extension("s16"));
        return write_omf(&objects, &args.omf, &output);
    }
    let layout = if let Some(path) = &args.config {
        match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| as65c816::config::parse_layout(&text))
        {
            Ok(layout) => Some(layout),
            Err(e) => {
                eprintln!("error: {}: {e}", path.display());
                return ExitCode::from(2);
            }
        }
    } else if args.no_project {
        None
    } else {
        match as65c816::project::Project::find(&args.inputs[0]) {
            Ok(project) => project.and_then(|p| p.layout),
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(2);
            }
        }
    };
    let Some(layout) = layout else {
        eprintln!(
            "error: linking needs a memory layout: give `--config layout.toml`, or `[[area]]` and `[[segment]]` in as65c816.toml"
        );
        return ExitCode::from(2);
    };
    let linked = match as65c816::link::link(&objects, &layout) {
        Ok(linked) => linked,
        Err(errors) => {
            for e in &errors {
                eprintln!("error: {e}");
            }
            eprintln!(
                "error: could not link ({} error{})",
                errors.len(),
                if errors.len() == 1 { "" } else { "s" }
            );
            return ExitCode::from(1);
        }
    };
    let format = make_format(&args.out, &args.inputs[0]);
    let mut bytes = Vec::new();
    let flat = match args.out.format {
        // ld65-style: the areas marked `fill`, one after another.
        Format::Bin => layout.flatten(&linked.image, args.out.fill),
        _ => None,
    };
    if let Some(flat) = flat {
        bytes = flat;
    } else if let Err(e) = format.write(&linked.image, &mut bytes) {
        eprintln!("error: {e}");
        return ExitCode::from(1);
    }
    let output = args
        .output
        .clone()
        .unwrap_or_else(|| args.inputs[0].with_extension(format.extension()));
    if let Err(code) = write_file(&output, &bytes) {
        return code;
    }
    if let Some(path) = &args.symbols {
        let symbols: &dyn SymbolFormat = match args.symbol_format.unwrap_or(SymbolKind::Bsnes) {
            SymbolKind::Bsnes => &Bsnes,
            SymbolKind::Plain => &Plain,
            SymbolKind::Segment => {
                eprintln!("error: `--symbol-format segment` is for `build --omf`");
                return ExitCode::from(2);
            }
        };
        let mut labels: Vec<(String, u32)> = linked
            .symbols
            .iter()
            .filter_map(|(name, address)| Some((name.clone(), u32::try_from(*address).ok()?)))
            .collect();
        labels.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
        let mut text = Vec::new();
        symbols
            .write(&labels, &mut text)
            .expect("writing to a Vec cannot fail");
        if let Err(code) = write_file(path, &text) {
            return code;
        }
    }
    ExitCode::SUCCESS
}

fn test(args: &BuildArgs) -> ExitCode {
    // Assemble as `build` does, then run the tests instead of writing the output.
    let assembly = match assemble_args(args) {
        Ok(assembly) => assembly,
        Err(code) => return code,
    };
    let outcomes = as65c816::testrun::run(&assembly);
    let mut failed = 0;
    for o in &outcomes {
        if o.failures.is_empty() {
            println!("ok   {} ({} cycles)", o.name, o.cycles);
        } else {
            failed += 1;
            println!("FAIL {}", o.name);
            for f in &o.failures {
                println!("       {f}");
            }
        }
    }
    println!("{} passed, {failed} failed", outcomes.len() - failed);
    if outcomes.is_empty() {
        eprintln!("warning: no `.test` blocks in `{}`", args.input.display());
    }
    ExitCode::from(u8::from(failed > 0))
}

/// Assemble as the command line says (the project file, `-D`, the layout...), showing diagnostics.
fn assemble_args(args: &BuildArgs) -> Result<as65c816::asm::Assembly, ExitCode> {
    // The project file (as65c816.toml, in the source's directory or above) gives the defaults;
    // the command line adds to or overrides them.
    let project = if args.no_project {
        None
    } else {
        match as65c816::project::Project::find(&args.input) {
            Ok(project) => project,
            Err(e) => {
                eprintln!("error: {e}");
                return Err(ExitCode::from(2));
            }
        }
    };
    let mut options = project
        .as_ref()
        .map_or_else(Options::default, |p| p.options());
    let mut include_dirs = project.map_or_else(Vec::new, |p| p.include);
    include_dirs.extend(args.include.iter().cloned());
    let loader = FsLoader { include_dirs };
    let mut diagnostics = Diagnostics::new();
    if let Some(cpu) = args.cpu {
        options.language.cpu = cpu.into();
    }
    if let Some(arch) = args.arch {
        options.language.arch = arch.into();
    }
    for (name, value) in &args.define {
        // The command line wins over the project file.
        options.inputs.defines.retain(|(n, _)| n != name);
        options.inputs.defines.push((name.clone(), *value));
    }
    options.inputs.link.clone_from(&args.plan);
    options.inputs.objects = args
        .more
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    if args.ca65_sizing {
        options.checks.width_hints = false;
        options.linking.bank_relative_labels = true;
        options.checks.linear_widths = true;
    }
    options.checks.warn_unused |= args.warn_unused;
    options.checks.wide |= args.wide;
    options.language.rom_directives = args.rom_directives;
    options.language.dialect = match (args.dialect, args.asar) {
        (Some(dialect), false) => dialect,
        (None, true) | (Some(as65c816::Dialect::Asar), true) => as65c816::Dialect::Asar,
        (None, false) => as65c816::Dialect::Native,
        (Some(_), true) => {
            eprintln!("error: --asar and --dialect name different dialects");
            std::process::exit(2);
        }
    };
    if args.no_dotless {
        options.language.dotless = false;
    }
    options.linking.auto_import = args.auto_import;
    if args.object || args.omf.omf {
        // The layout is the linker's business (or the loader's).
        options.linking.object = true;
        options.linking.layout = None;
    }
    if let Some(path) = &args.config {
        let parsed = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| as65c816::config::parse_layout(&text));
        match parsed {
            Ok(layout) => options.linking.layout = Some(layout),
            Err(e) => {
                eprintln!("error: {}: {e}", path.display());
                return Err(ExitCode::from(2));
            }
        }
    }
    let assembly = assemble(
        &args.input.to_string_lossy(),
        &loader,
        &mut diagnostics,
        &options,
    );
    show_diagnostics(&diagnostics, &assembly, args.error_format);
    if !assembly.succeeded() {
        let n = assembly.errors;
        eprintln!(
            "error: could not assemble `{}` ({n} error{})",
            args.input.display(),
            if n == 1 { "" } else { "s" }
        );
        return Err(ExitCode::from(1));
    }

    Ok(assembly)
}

fn build(args: &BuildArgs) -> ExitCode {
    let assembly = match assemble_args(args) {
        Ok(assembly) => assembly,
        Err(code) => return code,
    };
    if args.omf.omf
        && let Some(object) = &assembly.object
    {
        let output = args
            .output
            .clone()
            .unwrap_or_else(|| args.input.with_extension("s16"));
        let mut object = object.clone();
        object.name = args.input.to_string_lossy().into_owned();
        let code = write_omf(&[object], &args.omf, &output);
        if code != ExitCode::SUCCESS {
            return code;
        }
    } else if let Some(object) = &assembly.object {
        let output = args
            .output
            .clone()
            .unwrap_or_else(|| args.input.with_extension("o"));
        if let Err(code) = write_file(&output, &object.to_bytes()) {
            return code;
        }
    } else if let Some(rom) = &assembly.rom {
        // asar's dialect patches a ROM file: that is the output.
        let output = args
            .output
            .clone()
            .unwrap_or_else(|| args.input.with_extension("bin"));
        let rom = match with_header_and_footer(args, rom.clone()) {
            Ok(rom) => rom,
            Err(code) => return code,
        };
        if let Err(code) = write_file(&output, &rom) {
            return code;
        }
    } else {
        let format = make_format(&args.out, &args.input);
        let mut bytes = Vec::new();
        if let Err(e) = format.write(&assembly.image, &mut bytes) {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
        let bytes = match with_header_and_footer(args, bytes) {
            Ok(bytes) => bytes,
            Err(code) => return code,
        };
        let output = args
            .output
            .clone()
            .unwrap_or_else(|| args.input.with_extension(format.extension()));
        if let Err(code) = write_file(&output, &bytes) {
            return code;
        }
    }

    if let Some(path) = &args.symbols {
        let mut text = Vec::new();
        if args.omf.omf {
            if args
                .symbol_format
                .is_some_and(|f| !matches!(f, SymbolKind::Segment))
            {
                eprintln!("error: with `--omf`, `--symbols` writes `--symbol-format segment` only");
                return ExitCode::from(2);
            }
            write_segment_symbols(&segment_labels_of(&assembly), &mut text)
                .expect("writing to a Vec cannot fail");
        } else {
            let symbols: &dyn SymbolFormat = match args.symbol_format.unwrap_or(SymbolKind::Bsnes) {
                SymbolKind::Bsnes => &Bsnes,
                SymbolKind::Plain => &Plain,
                SymbolKind::Segment => {
                    eprintln!("error: `--symbol-format segment` needs `--omf`");
                    return ExitCode::from(2);
                }
            };
            symbols
                .write(&labels_of(&assembly), &mut text)
                .expect("writing to a Vec cannot fail");
        }
        if let Err(code) = write_file(path, &text) {
            return code;
        }
    }
    if let Some(path) = &args.listing
        && let Err(code) = write_file(path, listing_with(&assembly, args.cycles).as_bytes())
    {
        return code;
    }
    ExitCode::SUCCESS
}

fn disasm(args: &DisasmArgs) -> ExitCode {
    let data = match std::fs::read(&args.input) {
        Ok(data) => data,
        Err(e) => {
            eprintln!("error: cannot read `{}`: {e}", args.input.display());
            return ExitCode::from(2);
        }
    };
    let skip = (args.skip as usize).min(data.len());
    let end = args
        .length
        .map_or(data.len(), |n| (skip + n as usize).min(data.len()));
    let options = DisasmOptions {
        origin: args.origin,
        m8: !args.m16,
        x8: !args.x16,
        track: !args.no_track,
        annotate: args.annotate,
        arch: args.arch.map_or_else(Default::default, Into::into),
        cpu: match args.arch {
            Some(ArchName::Nmos6502) => m65c816_isa::level::CpuLevel::Nmos6502,
            Some(ArchName::Cmos65C02) => m65c816_isa::level::CpuLevel::Cmos65C02,
            _ => m65c816_isa::level::CpuLevel::W65C816,
        },
    };
    let symbols = match &args.symbols {
        None => Symbols::default(),
        Some(path) => {
            let text = match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(e) => {
                    eprintln!("error: cannot read `{}`: {e}", path.display());
                    return ExitCode::from(2);
                }
            };
            match Symbols::parse(&text, args.origin) {
                Ok(symbols) => symbols,
                Err(e) => {
                    eprintln!("error: {}: {e}", path.display());
                    return ExitCode::from(2);
                }
            }
        }
    };
    let map = match &args.map {
        None => CodeMap::default(),
        Some(path) => {
            let text = match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(e) => {
                    eprintln!("error: cannot read `{}`: {e}", path.display());
                    return ExitCode::from(2);
                }
            };
            match CodeMap::parse(&text, args.origin) {
                Ok(map) => map,
                Err(e) => {
                    eprintln!("error: {}: {e}", path.display());
                    return ExitCode::from(2);
                }
            }
        }
    };
    let size = (end - skip) as u32;
    for &entry in &args.entry {
        let at = if entry <= 0xFFFF {
            (args.origin & 0xFF_0000) | entry
        } else {
            entry
        };
        if at.wrapping_sub(args.origin) & 0xFF_FFFF >= size {
            eprintln!(
                "error: --entry ${entry:X} is outside the bytes (${:X} to ${:X})",
                args.origin,
                args.origin.wrapping_add(size.saturating_sub(1)) & 0xFF_FFFF
            );
            return ExitCode::from(2);
        }
    }
    let guide = Guide {
        symbols,
        map,
        entries: args.entry.clone(),
    };
    let text = disassemble_with(&data[skip..end], &options, &guide);
    match &args.output {
        Some(path) => match write_file(path, text.as_bytes()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(code) => code,
        },
        None => {
            print!("{text}");
            ExitCode::SUCCESS
        }
    }
}

fn fmt(args: &FmtArgs) -> ExitCode {
    if !args.check && !args.write && !args.diff && args.files.len() > 1 {
        eprintln!("error: to format several files, use --write or --check");
        return ExitCode::from(2);
    }
    let mut changed = 0;
    for path in &args.files {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) => {
                eprintln!("error: cannot read `{}`: {e}", path.display());
                return ExitCode::from(2);
            }
        };
        let formatted = if args.dotless {
            as65c816::dialect::dotted_to_dotless_aligned(
                &format_source(&as65c816::dialect::dotless_to_dotted(&text)),
                as65c816::format::COMMENT_COLUMN,
            )
        } else if args.to_dotless && args.spelling_only {
            as65c816::dialect::dotted_to_dotless(&text)
        } else if args.to_dotted && args.spelling_only {
            as65c816::dialect::dotless_to_dotted(&text)
        } else if args.to_dotless {
            as65c816::dialect::dotted_to_dotless_aligned(
                &format_source(&text),
                as65c816::format::COMMENT_COLUMN,
            )
        } else if args.to_dotted {
            format_source(&as65c816::dialect::dotless_to_dotted(&text))
        } else {
            format_source(&text)
        };
        let ops = as65c816::linediff::diff(&text, &formatted);
        let percent = as65c816::linediff::percent_changed(&text, &ops);
        if formatted != text {
            changed += 1;
        }
        if args.check {
            if formatted != text {
                eprintln!(
                    "would reformat `{}` ({percent:.0}% of its lines)",
                    path.display()
                );
            }
        } else if args.diff {
            let shown = path.display().to_string();
            print!(
                "{}",
                as65c816::linediff::unified(&ops, &shown, &format!("{shown} (formatted)"), 3)
            );
        } else if args.write {
            if formatted != text {
                // (A short file is quick to look over: the guard is for files of 20 lines or more.)
                if percent > args.max_change && !args.force && text.lines().count() >= 20 {
                    eprintln!(
                        "error: formatting `{}` would change {percent:.0}% of its lines (more than {:.0}%): \
                         look at `fmt --diff`, then use `--force` to go ahead",
                        path.display(),
                        args.max_change
                    );
                    return ExitCode::from(1);
                }
                if let Err(code) = write_file(path, formatted.as_bytes()) {
                    return code;
                }
                eprintln!(
                    "formatted `{}` ({percent:.0}% of its lines)",
                    path.display()
                );
            }
        } else {
            print!("{formatted}");
        }
    }
    if (args.check || args.diff) && changed > 0 {
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn lsp() -> ExitCode {
    let (connection, threads) = lsp_server::Connection::stdio();
    let result = as65c816::lsp::serve(&connection);
    drop(connection);
    let _ = threads.join();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: language server: {e}");
            ExitCode::from(1)
        }
    }
}
