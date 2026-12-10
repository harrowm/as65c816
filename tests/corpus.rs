//! Real programs: Klaus Dormann's 6502 tests, in the ca65 form of the `m65c816` test data.
//!
//! Each is assembled here and must give the same bytes as ca65/ld65 do, and must then pass when
//! run on the `m65c816` emulator. Between them they use macros, `.if`, mutable `.set` symbols,
//! `.define`, `.res`, segments placed by `.org`, `<`/`>` byte operators, and a `.if` that asks for
//! the current address (`*`), so they are a good check that the language is complete.
//!
//! The sources are GPL-licensed and are not part of this repository: they are read from
//! `$DORMANN_DIR`, or from the sibling `m65c816` checkout (`../m65c816/testdata/amb5l_ca65/ca65`).
//! Skipped (with a message) if they or ca65/ld65 are missing, unless `REQUIRE_CORPUS=1`.

use std::path::{Path, PathBuf};
use std::process::Command;

use as65c816::diag::Diagnostics;
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::{FsLoader, MemoryLoader};
use as65c816::{Assembly, Options, assemble};
use m65c816::{Cpu, RamBus};

fn corpus() -> Option<PathBuf> {
    let dir = std::env::var_os("DORMANN_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../m65c816/testdata/amb5l_ca65/ca65")
        });
    let have = dir.join("6502_functional_test.ca65").exists()
        && ["ca65", "ld65"]
            .iter()
            .all(|t| Command::new(t).arg("--version").output().is_ok());
    assert!(
        have || std::env::var_os("REQUIRE_CORPUS").is_none_or(|v| v.is_empty()),
        "REQUIRE_CORPUS is set but {dir:?} or ca65/ld65 is missing"
    );
    if !have {
        eprintln!("skipping: the Dormann sources or ca65/ld65 are not available");
        return None;
    }
    Some(dir)
}

/// Assemble `name.ca65` here, with free space filled with `$FF` as the ld65 configuration does.
fn ours(dir: &Path, name: &str) -> (Vec<u8>, Assembly) {
    let mut diagnostics = Diagnostics::new();
    let path = dir.join(format!("{name}.ca65"));
    // These are 6502 programs, as ca65 (which starts as a 6502) reads them: no register widths.
    let mut options = Options::default();
    options.language.cpu = m65c816_isa::level::CpuLevel::Nmos6502;
    let assembly = assemble(
        path.to_str().unwrap(),
        &FsLoader::default(),
        &mut diagnostics,
        &options,
    );
    let messages: Vec<_> = diagnostics.iter().map(|d| d.message.clone()).collect();
    assert!(assembly.succeeded(), "{name}: {messages:?}");
    let mut bytes = Vec::new();
    RawBinary { fill: 0xFF }
        .write(&assembly.image, &mut bytes)
        .unwrap();
    (bytes, assembly)
}

/// What ca65 and ld65 make of the same file, with the configuration shipped beside it.
fn ca65(dir: &Path, name: &str) -> Vec<u8> {
    let work = std::env::temp_dir().join(format!("as65c816-corpus-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    let object = work.join("a.o");
    let output = work.join("a.bin");
    let run = |command: &mut Command| {
        let out = command.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(Command::new("ca65")
        .arg(dir.join(format!("{name}.ca65")))
        .arg("-o")
        .arg(&object));
    run(Command::new("ld65")
        .arg(&object)
        .arg("-o")
        .arg(&output)
        .arg("-C")
        .arg(dir.join("example.cfg")));
    let bytes = std::fs::read(&output).unwrap();
    let _ = std::fs::remove_dir_all(&work);
    bytes
}

/// Run from `start` until the program traps (a branch or jump to itself): where it stopped.
fn run_to_trap(image: &[u8], start: u16) -> (u16, RamBus) {
    let mut bus = RamBus::new();
    bus.memory[..image.len()].copy_from_slice(image);
    let mut cpu = Cpu::new();
    cpu.regs.pc = start;
    loop {
        let pc = cpu.regs.pc;
        cpu.step(&mut bus);
        if cpu.regs.pc == pc {
            return (pc, bus);
        }
        assert!(cpu.cycles < 1_000_000_000, "the program did not finish");
    }
}

#[test]
fn dormann_functional_test_matches_ca65_and_passes() {
    let Some(dir) = corpus() else { return };
    let (mine, _) = ours(&dir, "6502_functional_test");
    assert_eq!(mine.len(), 0x10000);
    let theirs = ca65(&dir, "6502_functional_test");
    let differing = mine.iter().zip(&theirs).filter(|(a, b)| a != b).count();
    assert!(
        mine == theirs,
        "{differing} bytes differ from ca65's build (first at {:#06x})",
        mine.iter()
            .zip(&theirs)
            .position(|(a, b)| a != b)
            .unwrap_or(0)
    );
    // The trap it reaches when every test has passed (see the published listing).
    let (stopped, _) = run_to_trap(&mine, 0x0400);
    assert_eq!(stopped, 0x3469, "stuck at {stopped:#06x}");
}

#[test]
fn dormann_decimal_test_matches_ca65_and_passes() {
    let Some(dir) = corpus() else { return };
    let (mine, _) = ours(&dir, "6502_decimal_test");
    let theirs = ca65(&dir, "6502_decimal_test");
    // ld65 pads the memory areas out to 64 KB; here the image ends at its last byte.
    assert!(mine.len() <= theirs.len());
    assert_eq!(mine, theirs[..mine.len()]);
    assert!(theirs[mine.len()..].iter().all(|&b| b == 0xFF));
    // Built for the 6502 it checks NMOS decimal-mode flags, which the 65816 does not have. Built
    // for the 65816 (`cputype = 2`), it must pass on the emulator, leaving 0 in ERROR.
    let source = std::fs::read_to_string(dir.join("6502_decimal_test.ca65")).unwrap();
    assert!(source.contains("\ncputype = 0"));
    let mut files = MemoryLoader::new();
    files.insert("d.s", source.replacen("\ncputype = 0", "\ncputype = 2", 1));
    let mut diagnostics = Diagnostics::new();
    let assembly = assemble("d.s", &files, &mut diagnostics, &Options::default());
    assert!(assembly.succeeded());
    let mut image = Vec::new();
    RawBinary { fill: 0xFF }
        .write(&assembly.image, &mut image)
        .unwrap();
    let error = usize::try_from(assembly.symbols["ERROR"]).unwrap();
    let (_, bus) = run_to_trap(&image, 0x0400);
    assert_eq!(bus.memory[error], 0, "the decimal test reported a failure");
}
