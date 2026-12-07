//! asar's own test suite (github.com/RPGHacker/asar, `tests/*.asm`). Each test says in `;``
//! comment lines what ROM bytes it must make; this assembles the file in asar's dialect and
//! compares.
//!
//! asar is a large language, and only part of it is supported, so `tests/asar_pass.txt` lists the
//! tests that must pass: a test on the list that fails is a regression, and one off the list that
//! passes is reported so it can be added (`ASAR_UPDATE=1` rewrites the list). The suite is read
//! from `$ASAR_TESTS_DIR` (the repository root); skipped if absent, unless `REQUIRE_CORPUS=1`.
//! `ASAR_VERBOSE=1` prints why each test fails.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::FsLoader;
use as65c816::{Options, assemble};

fn corpus() -> Option<PathBuf> {
    let dir = std::env::var_os("ASAR_TESTS_DIR").map(PathBuf::from)?;
    let tests = dir.join("tests");
    tests.is_dir().then_some(tests)
}

/// What a test's header asks for.
struct Expect {
    /// ROM file offset -> byte.
    bytes: BTreeMap<usize, u8>,
    errors: bool,
}

fn header(text: &str) -> Expect {
    let mut bytes = BTreeMap::new();
    let mut errors = false;
    let mut pos = 0usize;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(";`") {
            for word in rest.split_whitespace() {
                if word.starts_with("errE") {
                    errors = true;
                }
                let Ok(n) = usize::from_str_radix(word, 16) else {
                    continue;
                };
                match word.len() {
                    5 | 6 => pos = n,
                    2 => {
                        bytes.insert(pos, n as u8);
                        pos += 1;
                    }
                    _ => {}
                }
            }
        } else if !(line.starts_with(';') && line.as_bytes().get(2) == Some(&b'>')) {
            break;
        }
    }
    Expect { bytes, errors }
}

#[derive(Clone, Copy)]
enum Map {
    Lo,
    Hi,
}

/// The ROM file offset of a SNES address, as asar maps it.
fn offset(map: Map, address: u32) -> Option<usize> {
    let (bank, low) = ((address >> 16) as usize, (address & 0xFFFF) as usize);
    match map {
        Map::Lo => (low >= 0x8000 || (0x40..0x70).contains(&bank) || bank >= 0x70)
            .then_some(((bank & 0x7F) << 15) | (low & 0x7FFF)),
        Map::Hi => Some(((bank & 0x3F) << 16) | low),
    }
}

/// `Ok` if the test passes, else why not.
fn run(path: &Path) -> Result<(), String> {
    let text = std::fs::read(path).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&text);
    let expect = header(&text);
    let lower = text.to_ascii_lowercase();
    let map = if lower.lines().any(|l| l.trim().starts_with("hirom")) {
        Map::Hi
    } else {
        Map::Lo
    };
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.asar = true;
    let assembly = assemble(
        path.to_str().unwrap(),
        &FsLoader::default(),
        &mut sink,
        &options,
    );
    if expect.errors {
        return if assembly.succeeded() {
            Err("assembled, but should have been an error".into())
        } else {
            Ok(())
        };
    }
    if !assembly.succeeded() {
        let first = sink
            .iter()
            .find(|d| d.severity == Severity::Error)
            .map(|d| as65c816::report::render(d, &assembly.files))
            .unwrap_or_default();
        return Err(format!("error: {first}"));
    }
    let mut rom: BTreeMap<usize, u8> = BTreeMap::new();
    for segment in assembly.image.segments() {
        for (i, byte) in segment.bytes.iter().enumerate() {
            if let Some(at) = offset(map, segment.address + i as u32) {
                rom.insert(at, *byte);
            }
        }
    }
    for (at, want) in &expect.bytes {
        let got = rom.get(at).copied();
        if got != Some(*want) {
            return Err(format!(
                "byte at {at:#x}: expected {want:02X}, got {got:02X?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn asar_test_suite() {
    let Some(dir) = corpus() else {
        assert!(
            std::env::var_os("REQUIRE_CORPUS").is_none_or(|v| v.is_empty()),
            "ASAR_TESTS_DIR is not set"
        );
        eprintln!("skipped: set ASAR_TESTS_DIR to a checkout of RPGHacker/asar");
        return;
    };
    let list = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/asar_pass.txt");
    let required: BTreeSet<String> = std::fs::read_to_string(&list)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .filter(|l| !l.is_empty())
        .collect();
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "asm"))
        .collect();
    names.sort();
    let verbose = std::env::var_os("ASAR_VERBOSE").is_some();
    let (mut passed, mut regressions, mut fresh) = (BTreeSet::new(), Vec::new(), Vec::new());
    for path in &names {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        match run(path) {
            Ok(()) => {
                if !required.contains(&name) {
                    fresh.push(name.clone());
                }
                passed.insert(name);
            }
            Err(why) => {
                if verbose {
                    eprintln!("FAIL {name}: {why}");
                }
                if required.contains(&name) {
                    regressions.push(format!("{name}: {why}"));
                }
            }
        }
    }
    let refusals = names
        .iter()
        .filter(|p| header(&std::fs::read_to_string(p).unwrap_or_default()).errors)
        .filter(|p| passed.contains(p.file_name().unwrap().to_str().unwrap()))
        .count();
    eprintln!(
        "asar suite: {} of {} pass ({} of them only because an error was expected and we gave one)",
        passed.len(),
        names.len(),
        refusals
    );
    if !fresh.is_empty() {
        eprintln!("now passing, not yet on the list: {fresh:?}");
    }
    if std::env::var_os("ASAR_UPDATE").is_some() {
        let text: String = passed.iter().map(|n| format!("{n}\n")).collect();
        std::fs::write(&list, text).unwrap();
        return;
    }
    assert!(regressions.is_empty(), "regressions: {regressions:#?}");
}
