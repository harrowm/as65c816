//! WLA-DX's own 65816 test programs, built by the real `wla-65816` and `wlalink` and by this
//! assembler (`--dialect wla`), and the two ROMs compared byte for byte.
//!
//! The programs are GPL-2 and are not in this repository. Point `WLA_TESTS_DIR` at the checkout's
//! `tests/65816` directory (git clone https://github.com/vhelin/wla-dx); without it, or without
//! the tools on the `PATH`, the tests do nothing. `EXPECTED_FAILURES` lists the programs this
//! assembler does not match yet: the test fails if one of them starts to pass (so the list only
//! shrinks) or one that is not listed fails.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Programs that do not build to the same ROM yet, each with the reason.
const EXPECTED_FAILURES: &[(&str, &str)] = &[
    ("all_instructions_test", "not implemented yet"),
    ("asciitable_test", "not implemented yet"),
    ("bank_number", "not implemented yet"),
    ("base_test_1", "not implemented yet"),
    ("base_test_2", "not implemented yet"),
    ("base_test_3", "not implemented yet"),
    ("checksum_12mbit_lorom", "not implemented yet"),
    ("checksum_24mbit_lorom", "not implemented yet"),
    ("checksum_8mbit_hirom", "not implemented yet"),
    ("checksum_8mbit_lorom", "not implemented yet"),
    ("div_16bit", "not implemented yet"),
    ("dlm_test", "not implemented yet"),
    ("listfile_macro_test", "not implemented yet"),
    ("macro_section_label_test", "not implemented yet"),
    ("macro_test_1", "not implemented yet"),
    ("macro_test_2", "not implemented yet"),
    ("name_test", "not implemented yet"),
    ("nocashsns_symbol_file", "not implemented yet"),
    ("opcode_test", "not implemented yet"),
    ("operand_hint_test", "not implemented yet"),
    ("snes_expanded_header_test", "not implemented yet"),
    ("state_functions_test", "not implemented yet"),
    ("struct_test", "not implemented yet"),
    ("wdc_test", "not implemented yet"),
    (
        "base_test_4",
        "several object files (out of scope: one program per build)",
    ),
    (
        "calculation_test",
        "several object files (out of scope: one program per build)",
    ),
    (
        "function_test",
        "several object files (out of scope: one program per build)",
    ),
    (
        "sizeof_test",
        "several object files (out of scope: one program per build)",
    ),
];

fn corpus() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("WLA_TESTS_DIR")?);
    let tools = ["wla-65816", "wlalink"]
        .iter()
        .all(|t| Command::new(t).arg("-h").output().is_ok());
    (dir.is_dir() && tools).then_some(dir)
}

/// What a link file says: the object files, and the `[definitions]`.
struct LinkFile {
    objects: Vec<String>,
    definitions: Vec<(String, String)>,
}

fn link_file(path: &Path) -> LinkFile {
    let text = std::fs::read_to_string(path).unwrap();
    let mut group = String::new();
    let mut objects = Vec::new();
    let mut definitions = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with('[') {
            group = line.to_string();
        } else if group == "[objects]" {
            objects.push(line.to_string());
        } else if group == "[definitions]" {
            let mut words = line.split_whitespace();
            if let (Some(name), Some(value)) = (words.next(), words.next()) {
                definitions.push((name.to_string(), value.to_string()));
            }
        }
    }
    LinkFile {
        objects,
        definitions,
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().filter_map(Result::ok) {
        if entry.path().is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
}

/// The ROM the real tools make, or `None` if they refuse the program.
fn real_rom(dir: &Path, work: &Path) -> Option<Vec<u8>> {
    copy_dir(dir, work);
    let link = link_file(&work.join("linkfile"));
    for object in &link.objects {
        let source = object.replace(".o", ".s");
        let status = Command::new("wla-65816")
            .current_dir(work)
            .args(["-i", "-o", object, &source])
            .output()
            .ok()?;
        if !status.status.success() {
            return None;
        }
    }
    let status = Command::new("wlalink")
        .current_dir(work)
        .args(["-i", "-s", "linkfile", "result.rom"])
        .output()
        .ok()?;
    status
        .status
        .success()
        .then(|| std::fs::read(work.join("result.rom")).ok())?
}

/// The ROM this assembler makes, or why not.
fn our_rom(work: &Path) -> Result<Vec<u8>, String> {
    let link = link_file(&work.join("linkfile"));
    if link.objects.len() != 1 {
        return Err("more than one object file".into());
    }
    let main = link.objects[0].replace(".o", ".s");
    let out = work.join("ours.rom");
    let mut command = assert_cmd::Command::cargo_bin("as65c816").unwrap();
    command
        .current_dir(work)
        .args(["build", &main, "--no-project", "--dialect", "wla"]);
    for (name, value) in &link.definitions {
        command.args(["-D", &format!("{name}={value}")]);
    }
    let result = command.arg("-o").arg(&out).output().unwrap();
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr)
            .lines()
            .next()
            .unwrap_or("")
            .to_string());
    }
    std::fs::read(&out).map_err(|e| e.to_string())
}

fn programs(root: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.join("linkfile").exists())
        .collect();
    dirs.sort();
    dirs
}

#[test]
fn wla_dx_programs_build_to_the_same_rom() {
    let Some(root) = corpus() else { return };
    let mut wrong = Vec::new();
    let mut matched = Vec::new();
    for dir in programs(&root) {
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        let work = std::env::temp_dir().join(format!("as65c816-wla-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&work);
        let Some(expected) = real_rom(&dir, &work) else {
            // The real tools refuse it (a program written to fail): nothing to compare with.
            let _ = std::fs::remove_dir_all(&work);
            continue;
        };
        let ours = our_rom(&work);
        let _ = std::fs::remove_dir_all(&work);
        let same = ours.as_ref().is_ok_and(|rom| *rom == expected);
        let listed = EXPECTED_FAILURES.iter().any(|(n, _)| *n == name);
        match (same, listed) {
            (true, false) => matched.push(name),
            (false, true) => {}
            (true, true) => {
                wrong.push(format!("{name} matches now: take it off EXPECTED_FAILURES"))
            }
            (false, false) => wrong.push(format!(
                "{name}: {}",
                match ours {
                    Ok(rom) => format!(
                        "ROM differs ({} bytes, expected {})",
                        rom.len(),
                        expected.len()
                    ),
                    Err(e) => e,
                }
            )),
        }
    }
    assert!(wrong.is_empty(), "{} matched; {wrong:#?}", matched.len());
}

/// Which directives the programs use, counted: the survey, measured. Printed with `--nocapture`.
#[test]
fn wla_dx_programs_directive_survey() {
    let Some(root) = corpus() else { return };
    let mut totals = std::collections::BTreeMap::<String, usize>::new();
    for dir in programs(&root) {
        for file in std::fs::read_dir(&dir).unwrap().filter_map(Result::ok) {
            let path = file.path();
            if path.extension().is_some_and(|e| e == "s" || e == "i") {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                for line in text.lines() {
                    let code = line.split(';').next().unwrap_or("");
                    for word in code.split_whitespace() {
                        if word.starts_with('.')
                            && word.len() > 1
                            && word[1..]
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || c == '_')
                        {
                            *totals.entry(word.to_ascii_uppercase()).or_default() += 1;
                        }
                    }
                }
            }
        }
    }
    println!("{totals:#?}");
    assert!(!totals.is_empty());
}
