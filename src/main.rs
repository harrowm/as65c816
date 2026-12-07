//! The `as65c816` command line.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use as65c816::diag::Diagnostics;
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::report::render;
use as65c816::source::FsLoader;
use as65c816::{Options, assemble};
use clap::{Parser, Subcommand, ValueEnum};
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

#[derive(Subcommand)]
enum Command {
    /// Assemble a source file into a raw binary.
    Build {
        input: PathBuf,
        /// Where to write the result (default: the input with a `.bin` extension).
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// A directory to search for `.include` and `.incbin` files (repeatable).
        #[arg(short = 'I', long = "include")]
        include: Vec<String>,
        /// Refuse instructions the CPU does not have.
        #[arg(long, value_enum, default_value = "65c816")]
        cpu: Cpu,
        /// The byte that fills gaps between `.org` regions.
        #[arg(long, default_value = "0", value_parser = parse_byte)]
        fill: u8,
    },
}

fn parse_byte(text: &str) -> Result<u8, String> {
    let parsed = match text.strip_prefix("0x").or_else(|| text.strip_prefix('$')) {
        Some(hex) => u8::from_str_radix(hex, 16),
        None => text.parse(),
    };
    parsed.map_err(|_| format!("`{text}` is not a byte (0..255, or 0x00..0xff)"))
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Build {
            input,
            output,
            include,
            cpu,
            fill,
        } => build(&input, output, include, cpu.into(), fill),
    }
}

fn build(
    input: &Path,
    output: Option<PathBuf>,
    include: Vec<String>,
    cpu: CpuLevel,
    fill: u8,
) -> ExitCode {
    let loader = FsLoader {
        include_dirs: include,
    };
    let mut diagnostics = Diagnostics::new();
    let mut options = Options::default();
    options.cpu = cpu;
    let assembly = assemble(
        &input.to_string_lossy(),
        &loader,
        &mut diagnostics,
        &options,
    );
    for diagnostic in diagnostics.iter() {
        eprintln!("{}", render(diagnostic, &assembly.files));
    }
    if !assembly.succeeded() {
        let n = assembly.errors;
        eprintln!(
            "error: could not assemble `{}` ({n} error{})",
            input.display(),
            if n == 1 { "" } else { "s" }
        );
        return ExitCode::from(1);
    }
    let output = output.unwrap_or_else(|| input.with_extension("bin"));
    let mut bytes = Vec::new();
    let format = RawBinary { fill };
    format
        .write(&assembly.image, &mut bytes)
        .expect("writing to a Vec cannot fail");
    if let Err(e) = std::fs::write(&output, &bytes) {
        eprintln!("error: cannot write `{}`: {e}", output.display());
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
}
