//! The asar, WLA-DX and Merlin 32 versions of the examples: each assembles to the bytes of the native
//! program. (The real `asar`, `wla-65816`, `wlalink` and `merlin32` were checked to give the same bytes
//! from the same files; this keeps our readers equal to them.)

use assert_cmd::Command;
use std::path::{Path, PathBuf};

fn build(source: &Path, dialect: Option<&str>, config: Option<&Path>) -> Vec<u8> {
    let out = std::env::temp_dir().join(format!(
        "as65c816-exd-{}-{}.bin",
        std::process::id(),
        source.file_name().unwrap().to_string_lossy()
    ));
    let mut command = Command::cargo_bin("as65c816").unwrap();
    command.arg("build").arg(source).arg("--no-project");
    if let Some(dialect) = dialect {
        command.args(["--dialect", dialect]);
    }
    if let Some(config) = config {
        command.arg("--config").arg(config);
    }
    let result = command.arg("-o").arg(&out).output().unwrap();
    assert!(
        result.status.success(),
        "{}: {}",
        source.display(),
        String::from_utf8_lossy(&result.stderr)
    );
    let bytes = std::fs::read(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    bytes
}

fn example(folder: &str, file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join(folder)
        .join(file)
}

/// Every example that has all three: the Merlin program is the whole program, with nothing before
/// it (the native one may start with the direct page's zeros) and nothing after; the WLA-DX ROM is
/// the program padded out to the size of its bank.
#[test]
fn the_asar_wla_and_merlin_examples_are_the_native_program() {
    for (folder, stem) in [
        ("banner", "banner"),
        ("rainbow", "rainbow"),
        ("rotozoom", "rotozoom"),
        ("3dcube", "3dcube"),
        ("3dsolid", "3dsolid"),
    ] {
        let native = build(
            &example(folder, &format!("{stem}-as65c816.s")),
            None,
            Some(&example(folder, &format!("{stem}.toml"))),
        );
        let merlin = build(
            &example(folder, &format!("{stem}-merlin.s")),
            Some("merlin"),
            None,
        );
        let wla = build(
            &example(folder, &format!("{stem}-wla.s")),
            Some("wla"),
            None,
        );
        assert!(native.ends_with(&merlin), "{stem}: Merlin differs");
        let asar = example(folder, &format!("{stem}-asar.asm"));
        let asar = build(&asar, Some("asar"), None);
        assert!(asar.ends_with(&merlin), "{stem}: asar differs");
        assert!(wla.starts_with(&merlin), "{stem}: WLA-DX differs");
        assert!(
            wla[merlin.len()..].iter().all(|b| *b == 0),
            "{stem}: WLA-DX has more than the program"
        );
    }
}
