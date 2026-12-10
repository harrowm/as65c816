//! Strict ca65 (`Dialect::Ca65`): ca65's own directives and dotted spelling, and none of this
//! assembler's additions. Native syntax is ca65's plus those additions.

use std::path::Path;

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};
use assert_cmd::Command;

fn errors(source: &str, dialect: Dialect) -> Vec<String> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = dialect;
    let _ = assemble("t.s", &loader, &mut sink, &options);
    sink.iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect()
}

#[test]
fn our_directives_are_refused_in_strict_ca65_and_read_in_native() {
    for source in [
        ".assume dp, 0\n",
        ".test \"t\"\n.endtest\n",
        ".arch spc700\n",
        ".test \"u\"\n.expect a, 0\n.endtest\n",
    ] {
        assert!(
            errors(source, Dialect::Native).is_empty(),
            "{source:?} in native"
        );
        let found = errors(source, Dialect::Ca65);
        assert!(
            found
                .iter()
                .any(|m| m.contains("this assembler's directive")),
            "{source:?}: {found:?}"
        );
    }
}

#[test]
fn the_dotless_spelling_is_ours_and_strict_ca65_does_not_read_it() {
    let source = "x = 1\nif x\n .byte 1\nendif\n";
    assert!(errors(source, Dialect::Native).is_empty());
    assert!(!errors(source, Dialect::Ca65).is_empty());
    // The dotted spelling is ca65's own, and works in both.
    let dotted = "x = 1\n.if x\n .byte 1\n.endif\n";
    assert!(errors(dotted, Dialect::Native).is_empty());
    assert!(errors(dotted, Dialect::Ca65).is_empty());
}

#[test]
fn rom_directives_are_refused_in_strict_ca65_too() {
    let found = errors(".freespace\n", Dialect::Ca65);
    assert!(
        found.iter().any(|m| m.contains("ROM-patching")),
        "{found:?}"
    );
}

#[test]
fn every_ca65_example_builds_to_the_same_bytes_in_both_modes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut checked = 0;
    for folder in std::fs::read_dir(&root)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|f| f.path().is_dir())
    {
        for file in std::fs::read_dir(folder.path())
            .unwrap()
            .filter_map(Result::ok)
        {
            let path = file.path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if !name.ends_with("-ca65.s") {
                continue;
            }
            let stem = name.split('-').next().unwrap();
            let config = folder.path().join(format!("{stem}.toml"));
            let build = |dialect: &str| {
                let out = std::env::temp_dir().join(format!(
                    "as65c816-ca65-{}-{dialect}-{name}.bin",
                    std::process::id()
                ));
                let mut command = Command::cargo_bin("as65c816").unwrap();
                command
                    .args(["build"])
                    .arg(&path)
                    .args(["--no-project", "--dialect", dialect, "--config"])
                    .arg(&config)
                    .arg("-o")
                    .arg(&out);
                let result = command.output().unwrap();
                assert!(
                    result.status.success(),
                    "{name} as {dialect}: {}",
                    String::from_utf8_lossy(&result.stderr)
                );
                let bytes = std::fs::read(&out).unwrap();
                let _ = std::fs::remove_file(&out);
                bytes
            };
            assert_eq!(build("native"), build("ca65"), "{name}");
            checked += 1;
        }
    }
    assert!(checked >= 4, "only {checked} ca65 examples found");
}

#[test]
fn the_dialect_flag_names_a_dialect_and_agrees_with_asar() {
    let dir = std::env::temp_dir().join(format!("as65c816-dialect-flag-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("t.s");
    std::fs::write(&source, " nop\n").unwrap();
    let run = |args: &[&str]| {
        Command::cargo_bin("as65c816")
            .unwrap()
            .arg("build")
            .arg(&source)
            .arg("--no-project")
            .args(args)
            .arg("-o")
            .arg(dir.join("t.bin"))
            .output()
            .unwrap()
    };
    assert!(run(&["--dialect", "ca65"]).status.success());
    assert!(run(&["--dialect", "native"]).status.success());
    let clash_wla = run(&["--dialect", "wla", "--asar"]);
    assert_eq!(clash_wla.status.code(), Some(2));
    let bad = run(&["--dialect", "tasm"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("not a dialect"));
    let clash = run(&["--dialect", "ca65", "--asar"]);
    assert_eq!(clash.status.code(), Some(2));
    let _ = std::fs::remove_dir_all(&dir);
}
