use std::fs;
use std::path::PathBuf;

use assert_cmd::Command;

fn as65c816() -> Command {
    Command::cargo_bin("as65c816").unwrap()
}

/// A scratch directory under the system temp dir, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("as65c816-cli-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stderr_of(assert: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(assert.get_output().stderr.clone()).unwrap()
}

#[test]
fn reports_its_version() {
    let out = as65c816().arg("--version").assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.contains(env!("CARGO_PKG_VERSION")), "{text}");
}

#[test]
fn builds_a_binary_next_to_the_source_by_default() {
    let dir = Scratch::new("default");
    let source = dir.file("prog.s", ".org $8000\n lda #$12\n sta $10\n rts\n");
    as65c816().arg("build").arg(&source).assert().success();
    assert_eq!(
        fs::read(dir.0.join("prog.bin")).unwrap(),
        [0xA9, 0x12, 0x85, 0x10, 0x60]
    );
}

#[test]
fn output_include_dirs_cpu_and_fill_options() {
    let dir = Scratch::new("options");
    let source = dir.file(
        "main.s",
        ".org $8000\n .include \"defs.s\"\n.org $8003\n .db 2\n",
    );
    dir.file("inc/defs.s", " .db 1\n");
    let out = dir.0.join("out/result.rom");
    fs::create_dir_all(out.parent().unwrap()).unwrap();
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&out)
        .arg("-I")
        .arg(dir.0.join("inc"))
        .args(["--fill", "0xEE", "--cpu", "65c02"])
        .assert()
        .success();
    assert_eq!(fs::read(&out).unwrap(), [1, 0xEE, 0xEE, 2]);
}

#[test]
fn errors_are_reported_with_locations_and_a_failure_status() {
    let dir = Scratch::new("errors");
    let source = dir.file("bad.s", "nop\n lda nowhere\n");
    let assert = as65c816()
        .args(["build", "--error-format", "short"])
        .arg(&source)
        .assert()
        .code(1);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("bad.s:2:2: error[E0011]: undefined symbol `nowhere`"),
        "{stderr}"
    );
    assert!(stderr.contains("could not assemble"), "{stderr}");
    assert!(stderr.contains("(1 error)"), "{stderr}");
    assert!(!dir.0.join("bad.bin").exists());
}

#[test]
fn several_errors_are_counted_in_the_plural() {
    let dir = Scratch::new("plural");
    let source = dir.file("bad.s", " lda a1\n lda a2\n");
    let assert = as65c816().arg("build").arg(&source).assert().code(1);
    assert!(stderr_of(&assert).contains("(2 errors)"));
}

#[test]
fn cpu_flag_refuses_unavailable_instructions() {
    let dir = Scratch::new("cpu");
    let source = dir.file("p.s", " phx\n");
    let assert = as65c816()
        .arg("build")
        .arg(&source)
        .args(["--cpu", "6502"])
        .assert()
        .code(1);
    assert!(stderr_of(&assert).contains("E0013"));
}

#[test]
fn a_missing_input_file_is_an_error() {
    let dir = Scratch::new("missing");
    let assert = as65c816()
        .arg("build")
        .arg(dir.0.join("nope.s"))
        .assert()
        .code(1);
    assert!(stderr_of(&assert).contains("E0004"));
}

#[test]
fn an_unwritable_output_is_a_distinct_failure() {
    let dir = Scratch::new("unwritable");
    let source = dir.file("p.s", " nop\n");
    let bad = dir.0.join("no_such_dir/out.bin");
    let assert = as65c816()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(bad)
        .assert()
        .code(2);
    assert!(stderr_of(&assert).contains("cannot write"));
}

#[test]
fn a_bad_fill_value_is_a_usage_error() {
    as65c816()
        .args(["build", "x.s", "--fill", "300"])
        .assert()
        .code(2);
    as65c816()
        .args(["build", "x.s", "--fill", "zz"])
        .assert()
        .code(2);
    as65c816()
        .args(["build", "x.s", "--fill", "$ff"])
        .assert()
        .code(1); // valid; the file is missing
}

#[test]
fn the_default_error_format_shows_the_source_line() {
    let dir = Scratch::new("human");
    let source = dir.file("bad.s", "nop\n lda nowhere\n");
    let assert = as65c816().arg("build").arg(&source).assert().code(1);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("error[E0011]: undefined symbol `nowhere`"),
        "{stderr}"
    );
    assert!(
        stderr.contains("lda nowhere") && stderr.contains("^^^^^^^^^^^"),
        "{stderr}"
    );
    assert!(stderr.contains("bad.s:2:2"), "{stderr}");
}

#[test]
fn defines_reach_the_source() {
    let dir = Scratch::new("defines");
    let source = dir.file("d.s", ".ifdef DEBUG\n.db BANK\n.else\n.db 0\n.endif\n");
    as65c816()
        .arg("build")
        .arg(&source)
        .args(["-D", "DEBUG", "-D", "BANK=0x7e"])
        .assert()
        .success();
    assert_eq!(std::fs::read(dir.0.join("d.bin")).unwrap(), [0x7E]);
    as65c816().arg("build").arg(&source).assert().success();
    assert_eq!(std::fs::read(dir.0.join("d.bin")).unwrap(), [0]);
    for bad in ["1x", "=3", "A=zz", "A-B"] {
        as65c816()
            .arg("build")
            .arg(&source)
            .args(["-D", bad])
            .assert()
            .code(2);
    }
}

#[test]
fn warnings_do_not_fail_the_build() {
    let dir = Scratch::new("warn");
    let source = dir.file("w.s", " rep #$20\nl: nop\n sep #$20\n bra l\n");
    let assert = as65c816().arg("build").arg(&source).assert().success();
    assert!(stderr_of(&assert).contains("W0001"));
}
