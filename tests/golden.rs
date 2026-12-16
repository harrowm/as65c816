//! A safety net for restructuring: every example is built (native, ca65-style and asar), and a
//! hash of what comes out is compared with the one recorded in `tests/golden/examples.txt`. A
//! refactor must not change any of them. After a change that should (a new instruction, say),
//! regenerate with `GOLDEN_UPDATE=1 cargo test --test golden` and read the diff.

use std::fmt::Write as _;
use std::path::Path;

use assert_cmd::Command;

/// FNV-1a: stable across Rust versions, unlike `DefaultHasher`.
fn fnv(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn build(source: &Path, config: Option<&Path>, asar: bool, dialect: Option<&str>) -> String {
    let out = std::env::temp_dir().join(format!(
        "as65c816-golden-{}-{}.bin",
        std::process::id(),
        source.file_name().unwrap().to_string_lossy()
    ));
    let mut command = Command::cargo_bin("as65c816").unwrap();
    command.arg("build").arg(source).arg("--no-project");
    if let Some(config) = config {
        command.arg("--config").arg(config);
    }
    if asar {
        command.arg("--asar");
    }
    if let Some(dialect) = dialect {
        command.args(["--dialect", dialect]);
    }
    let result = command.arg("-o").arg(&out).output().unwrap();
    if !result.status.success() {
        // A source that does not build on its own (needs a linker script of another tool) is
        // recorded as such, so a change that makes it build, or stops it, shows up too.
        eprintln!(
            "{}: {}",
            source.display(),
            String::from_utf8_lossy(&result.stderr)
        );
        return "does-not-build".to_string();
    }
    let bytes = std::fs::read(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    format!("{:016x} {} bytes", fnv(&bytes), bytes.len())
}

fn current() -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut folders: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .map(|e| e.path())
        .collect();
    folders.sort();
    let mut report = String::new();
    for folder in folders {
        let mut files: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect();
        files.sort();
        for file in files {
            let name = file.file_name().unwrap().to_string_lossy().to_string();
            let folder_name = folder.file_name().unwrap().to_string_lossy().to_string();
            let config = ["toml"]
                .iter()
                .map(|ext| {
                    let stem = name.split('-').next().unwrap();
                    folder.join(format!("{stem}.{ext}"))
                })
                .find(|p| p.exists());
            let asar = name.ends_with("-asar.asm");
            // (The WLA-DX and Merlin versions carry their own memory map, and no layout file.)
            let dialect = [("-wla.s", "wla"), ("-merlin.s", "merlin")]
                .iter()
                .find(|(suffix, _)| name.ends_with(suffix))
                .map(|(_, d)| *d);
            let config = config.filter(|_| dialect.is_none());
            if !(asar || name.ends_with(".s")) {
                continue;
            }
            let result = build(&file, config.as_deref(), asar, dialect);
            writeln!(report, "{folder_name}/{name}: {result}").unwrap();
        }
    }
    report
}

#[test]
fn every_example_builds_to_what_was_recorded() {
    let recorded = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/examples.txt");
    let now = current();
    if std::env::var_os("GOLDEN_UPDATE").is_some() {
        std::fs::write(&recorded, &now).unwrap();
        return;
    }
    let before = std::fs::read_to_string(&recorded).expect("run with GOLDEN_UPDATE=1 first");
    assert_eq!(
        now, before,
        "an example no longer builds to what was recorded"
    );
}
