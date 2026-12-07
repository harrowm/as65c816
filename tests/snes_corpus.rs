//! A real 65816 program: gilyon's `snes-tests` CPU test ROM (`cputest`), a 256 KiB LoROM image made
//! of ~68,000 lines of generated test code, a font and a header.
//!
//! It is assembled here with a memory layout equivalent to the project's ld65 `lorom.cfg`, and the
//! ROM must be byte-for-byte what ca65/ld65 make of the same source. The source is not part of this
//! repository: it is read from `$SNES_TESTS_DIR` (the repository root) or the sibling `m65c816`
//! checkout. Skipped (with a message) if it, ca65/ld65 or python3 is missing, unless
//! `REQUIRE_CORPUS=1`.

use std::path::{Path, PathBuf};
use std::process::Command;

use as65c816::diag::Diagnostics;
use as65c816::layout::{Area, Layout, Placement};
use as65c816::source::FsLoader;
use as65c816::{Options, assemble};

fn corpus() -> Option<PathBuf> {
    let dir = std::env::var_os("SNES_TESTS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../m65c816/testdata/snes-tests")
        })
        .join("cputest");
    let have = dir.join("main.asm").exists()
        && ["ca65", "ld65", "python3"]
            .iter()
            .all(|t| Command::new(t).arg("--version").output().is_ok());
    assert!(
        have || std::env::var_os("REQUIRE_CORPUS").is_none_or(|v| v.is_empty()),
        "REQUIRE_CORPUS is set but {dir:?}, ca65/ld65 or python3 is missing"
    );
    if !have {
        eprintln!("skipping: the snes-tests sources, ca65/ld65 or python3 are not available");
        return None;
    }
    Some(dir)
}

/// `lorom.cfg`: ROM and seven more 32 KiB banks (each padded out), plus zero page and BSS.
fn lorom() -> Layout {
    let mut areas = vec![
        area("ZEROPAGE", 0, 0x100, false),
        area("BSS", 0x200, 0x1800, false),
        area("ROM", 0x8000, 0x8000, true),
    ];
    let mut segments = vec![
        ("ZEROPAGE".to_string(), "ZEROPAGE".to_string()),
        ("BSS".into(), "BSS".into()),
        ("CODE".into(), "ROM".into()),
        ("RODATA".into(), "ROM".into()),
        ("TEST_DATA".into(), "ROM".into()),
        ("HEADER".into(), "ROM".into()),
        ("ROMINFO".into(), "ROM".into()),
        ("VECTORS".into(), "ROM".into()),
    ];
    let mut placements = std::collections::HashMap::new();
    let rule = |start, align| Placement { start, align };
    placements.insert("BSS".to_string(), rule(None, Some(0x100)));
    placements.insert("CODE".into(), rule(None, Some(0x8000)));
    placements.insert("TEST_DATA".into(), rule(Some(0xFFA0), None));
    placements.insert("HEADER".into(), rule(Some(0xFFC0), None));
    placements.insert("ROMINFO".into(), rule(Some(0xFFD5), None));
    placements.insert("VECTORS".into(), rule(Some(0xFFE0), None));
    for bank in 1..=7u32 {
        let name = format!("BANK{bank}");
        areas.push(area(&name, bank * 0x10000 + 0x8000, 0x8000, true));
        placements.insert(name.clone(), rule(None, Some(0x8000)));
        segments.push((name.clone(), name));
    }
    Layout {
        areas,
        segments,
        placements,
    }
}

fn area(name: &str, start: u32, size: u32, fill: bool) -> Area {
    Area {
        name: name.into(),
        start,
        size,
        fill,
    }
}

#[test]
fn the_cpu_test_rom_matches_ca65_and_ld65() {
    let Some(dir) = corpus() else { return };
    // Work in a copy: the generated tables are made here, and nothing is written to the checkout.
    let work = std::env::temp_dir().join(format!("as65c816-snes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        let generated = name.starts_with("tests") || name.ends_with(".o") || name.ends_with(".sfc");
        if path.is_file() && !generated {
            std::fs::copy(&path, work.join(&name)).unwrap();
        }
    }
    let run = |command: &mut Command| {
        let out = command.current_dir(&work).output().unwrap();
        assert!(
            out.status.success(),
            "{command:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(Command::new("python3").arg("make_cpu_tests.py"));
    run(Command::new("ca65").args(["main.asm", "-o", "a.o"]));
    run(Command::new("ld65").args(["-C", "lorom.cfg", "-o", "a.sfc", "a.o", "-Ln", "a.lbl"]));
    let theirs = std::fs::read(work.join("a.sfc")).unwrap();

    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.layout = Some(lorom());
    options.width_hints = false; // ca65 sizes by value,
    options.bank_relative_labels = true; // and its linker drops the bank of a 16-bit operand
    let assembly = assemble(
        work.join("main.asm").to_str().unwrap(),
        &FsLoader::default(),
        &mut sink,
        &options,
    );
    let messages: Vec<_> = sink
        .iter()
        .take(10)
        .map(|d| as65c816::report::render(d, &assembly.files))
        .collect();
    assert!(assembly.succeeded(), "{messages:?}");

    // The file is the areas that are padded out, one after another.
    let layout = lorom();
    let mut mine = Vec::new();
    for area in layout.areas.iter().filter(|a| a.fill) {
        let mut bank = vec![0u8; area.size as usize];
        for segment in assembly.image.segments() {
            let (start, end) = (u64::from(area.start), u64::from(area.start + area.size));
            if segment.address as u64 >= start && segment.end() <= end {
                let at = (u64::from(segment.address) - start) as usize;
                bank[at..at + segment.bytes.len()].copy_from_slice(&segment.bytes);
            }
        }
        mine.extend(bank);
    }
    // For looking at a difference: `SNES_DUMP=/some/dir cargo test --test snes_corpus`.
    if let Some(out) = std::env::var_os("SNES_DUMP") {
        std::fs::write(Path::new(&out).join("mine.sfc"), &mine).unwrap();
        std::fs::write(Path::new(&out).join("theirs.sfc"), &theirs).unwrap();
        std::fs::copy(work.join("a.lbl"), Path::new(&out).join("theirs.lbl")).unwrap();
        let mut symbols: Vec<_> = assembly.symbols.iter().collect();
        symbols.sort_by_key(|(_, address)| **address);
        let text: String = symbols
            .iter()
            .map(|(name, address)| format!("{address:06X} {name}\n"))
            .collect();
        std::fs::write(Path::new(&out).join("mine.lbl"), text).unwrap();
    }
    let _ = std::fs::remove_dir_all(&work);
    assert_eq!(mine.len(), theirs.len());
    let first = mine.iter().zip(&theirs).position(|(a, b)| a != b);
    assert!(
        first.is_none(),
        "{} bytes differ from ca65's ROM (first at {:#08x})",
        mine.iter().zip(&theirs).filter(|(a, b)| a != b).count(),
        first.unwrap_or(0)
    );
}
