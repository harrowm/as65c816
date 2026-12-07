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
    /// `` ;`+ ``: the test patches a ROM that already has content.
    patch: bool,
    /// `#2`: assemble this many times, each patching the last one's ROM.
    runs: usize,
}

fn header(text: &str) -> Expect {
    let mut bytes = BTreeMap::new();
    let (mut errors, mut patch, mut runs) = (false, false, 1);
    let mut pos = 0usize;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(";`") {
            for word in rest.split_whitespace() {
                if let Some(n) = word.strip_prefix('#').and_then(|n| n.parse().ok()) {
                    runs = n;
                }
                if word.starts_with("errE") {
                    errors = true;
                }
                if word == "+" && rest.starts_with('+') {
                    patch = true;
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
    Expect {
        bytes,
        errors,
        patch,
        runs,
    }
}

/// `Ok` if the test passes, else why not.
fn run(path: &Path, dummy: &[u8]) -> Result<(), String> {
    let text = std::fs::read(path).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&text);
    let expect = header(&text);
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.asar = true;
    // What asar's own runner gives every test: defines, and a directory of standard includes.
    for (name, value) in [
        ("stddefined", "1"),
        ("stddefined2", "1"),
        ("stddefined3", ""),
        ("stddefined4", "1"),
        ("stddefined5", " $60,$50,$40 "),
        ("cmddefined", ""),
        ("cmddefined2", ""),
        ("cmddefined3", " 16,240,224 "),
    ] {
        options.text_defines.push((name.into(), value.into()));
    }
    if expect.patch {
        options.rom = Some(dummy.to_vec());
    }
    let loader = FsLoader {
        include_dirs: vec![
            path.parent()
                .map(|p| p.join("stdinclude").to_string_lossy().to_string())
                .unwrap_or_default(),
        ],
    };
    let mut assembly = assemble(
        path.to_str().unwrap(),
        &loader,
        &mut sink,
        &options,
    );
    for _ in 1..expect.runs {
        if !assembly.succeeded() {
            break;
        }
        options.rom = assembly.rom.take();
        sink = Diagnostics::new();
        assembly = assemble(
            path.to_str().unwrap(),
            &loader,
            &mut sink,
            &options,
        );
    }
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
    let rom = assembly.rom.unwrap_or_default();
    if let Some(at) =
        std::env::var_os("ASAR_DUMP").and_then(|v| usize::from_str_radix(v.to_str()?, 16).ok())
    {
        eprintln!("{:02X?}", rom.get(at..at + 32));
    }
    // The ROM must be what the header says, as far as the header goes (asar's own rule).
    let mut want = if expect.patch {
        dummy.to_vec()
    } else {
        Vec::new()
    };
    for (at, byte) in &expect.bytes {
        if want.len() <= *at {
            want.resize(at + 1, 0);
        }
        want[*at] = *byte;
    }
    for (i, w) in want.iter().enumerate() {
        let got = rom.get(i).copied().unwrap_or(0);
        // The checksum bytes of the header are asar's to fix up.
        let checksum = (0x7FDC..=0x7FDF).contains(&i) && (*w == 0 || dummy.get(i) == Some(w));
        if got != *w && !checksum {
            return Err(format!("byte at {i:#x}: expected {w:02X}, got {got:02X}"));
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
    let dummy = std::fs::read(dir.join("../dummy_rom.sfc")).unwrap_or_default();
    let (mut passed, mut regressions, mut fresh) = (BTreeSet::new(), Vec::new(), Vec::new());
    for path in &names {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if let Some(only) = std::env::var_os("ASAR_ONLY")
            && !name.contains(only.to_str().unwrap_or(""))
        {
            continue;
        }
        match run(path, &dummy) {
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
