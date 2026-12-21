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
fn a_width_that_differs_by_path_fails_the_build() {
    let dir = Scratch::new("warn");
    let source = dir.file("w.s", " rep #$20\nl: lda #1\n sep #$20\n bra l\n");
    let assert = as65c816().arg("build").arg(&source).assert().failure();
    assert!(stderr_of(&assert).contains("E0040"));
}

const GAME: &str = ".org $8000\nreset: sei\n clc\n xce\nloop: bra loop\n.org $FFFC\n.dw reset, 0\n";

#[test]
fn builds_a_lorom_with_header_checksum_and_vectors() {
    let dir = Scratch::new("snes");
    let source = dir.file("game.s", GAME);
    as65c816()
        .arg("build")
        .arg(&source)
        .args(["--format", "snes", "--title", "MY GAME", "--fast"])
        .assert()
        .success();
    let rom = std::fs::read(dir.0.join("game.sfc")).unwrap();
    assert_eq!(rom.len(), 0x8000);
    assert_eq!(&rom[..4], &[0x78, 0x18, 0xFB, 0x80]);
    assert_eq!(&rom[0x7FC0..0x7FC7], b"MY GAME");
    assert_eq!(rom[0x7FC0 + 0x15], 0x30);
    assert_eq!(&rom[0x7FFC..0x7FFE], &[0x00, 0x80]); // the reset vector
    let sum = |bytes: &[u8]| {
        bytes
            .iter()
            .fold(0u16, |s, &b| s.wrapping_add(u16::from(b)))
    };
    let mut check = rom.clone();
    check[0x7FDC..0x7FE0].copy_from_slice(&[0xFF, 0xFF, 0, 0]);
    assert_eq!(u16::from_le_bytes([rom[0x7FDE], rom[0x7FDF]]), sum(&check));
}

#[test]
fn the_header_can_say_what_coprocessor_the_cartridge_has() {
    let dir = Scratch::new("sa1");
    let source = dir.file("game.s", GAME);
    as65c816()
        .arg("build")
        .arg(&source)
        .args([
            "--format",
            "snes",
            "--chipset",
            "sa1-ram",
            "--map-byte",
            "0x23",
            "--ram-kib",
            "8",
        ])
        .assert()
        .success();
    let rom = std::fs::read(dir.0.join("game.sfc")).unwrap();
    assert_eq!(&rom[0x7FD5..0x7FD7], &[0x23, 0x34]);
    assert_eq!(rom[0x7FD8], 3);
    let bad = as65c816()
        .arg("build")
        .arg(&source)
        .args(["--format", "snes", "--chipset", "toaster"])
        .assert()
        .failure();
    assert!(stderr_of(&bad).contains("not a chipset name"));
}

#[test]
fn the_title_defaults_to_the_file_name_and_hirom_is_available() {
    let dir = Scratch::new("hirom");
    let source = dir.file("demo.s", ".org $C00000\n nop\n");
    as65c816()
        .arg("build")
        .arg(&source)
        .args(["--format", "snes", "--map", "hirom"])
        .assert()
        .success();
    let rom = std::fs::read(dir.0.join("demo.sfc")).unwrap();
    assert_eq!(rom.len(), 0x10000);
    assert_eq!(&rom[0xFFC0..0xFFC4], b"DEMO");
    assert_eq!(rom[0xFFC0 + 0x15], 0x21);
    // Spaces in the name stay; anything that is not printable ASCII is left out.
    let source = dir.file("my g\u{e4}me 2.s", ".org $C00000\n nop\n");
    as65c816()
        .arg("build")
        .arg(&source)
        .args(["--format", "snes", "--map", "hirom"])
        .assert()
        .success();
    let rom = std::fs::read(dir.0.join("my g\u{e4}me 2.sfc")).unwrap();
    assert_eq!(&rom[0xFFC0..0xFFC0 + 21], b"MY GME 2             ");
}

#[test]
fn a_bad_snes_title_or_address_is_refused() {
    let dir = Scratch::new("snes-bad");
    let source = dir.file("g.s", GAME);
    let assert = as65c816()
        .arg("build")
        .arg(&source)
        .args(["--format", "snes", "--title", "THIS TITLE IS FAR TOO LONG"])
        .assert()
        .code(1);
    assert!(stderr_of(&assert).contains("21 printable ASCII"));
    let source = dir.file("low.s", ".org $2000\n nop\n");
    let assert = as65c816()
        .arg("build")
        .arg(&source)
        .args(["--format", "snes"])
        .assert()
        .code(1);
    assert!(stderr_of(&assert).contains("not ROM"));
}

#[test]
fn writes_intel_hex() {
    let dir = Scratch::new("ihex");
    let source = dir.file("h.s", ".org $30\n .db 2,$33,$7A\n");
    as65c816()
        .arg("build")
        .arg(&source)
        .args(["--format", "ihex"])
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(dir.0.join("h.hex")).unwrap(),
        ":020000040000FA\n:0300300002337A1E\n:00000001FF\n"
    );
}

#[test]
fn writes_symbols_and_a_listing() {
    let dir = Scratch::new("syms");
    let source = dir.file("game.s", GAME);
    let sym = dir.0.join("game.sym");
    let lst = dir.0.join("game.lst");
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("--symbols")
        .arg(&sym)
        .arg("--listing")
        .arg(&lst)
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(&sym).unwrap(),
        "[labels]\n00:8000 reset\n00:8003 loop\n"
    );
    let listing = std::fs::read_to_string(&lst).unwrap();
    assert!(
        listing.contains("008000  78 ") && listing.contains("loop: bra loop"),
        "{listing}"
    );
    // The other symbol format.
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("--symbols")
        .arg(&sym)
        .args(["--symbol-format", "plain"])
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(&sym).unwrap(),
        "reset = $008000\nloop = $008003\n"
    );
}

#[test]
fn unwritable_symbol_and_listing_files_are_reported() {
    let dir = Scratch::new("nosym");
    let source = dir.file("g.s", GAME);
    let missing = dir.0.join("no/such/dir/x");
    for flag in ["--symbols", "--listing"] {
        let assert = as65c816()
            .arg("build")
            .arg(&source)
            .arg(flag)
            .arg(&missing)
            .assert()
            .code(2);
        assert!(stderr_of(&assert).contains("cannot write"));
    }
}

#[test]
fn a_config_file_places_segments() {
    let dir = Scratch::new("config");
    let source = dir.file(
        "p.s",
        ".segment CODE\nstart: lda msg\n rts\n.segment DATA\nmsg: .db 5,6\n",
    );
    let config = dir.file(
        "layout.toml",
        "[[area]]\nname='ROM'\nstart=0x8000\nsize=0x100\n[[segment]]\nname='CODE'\narea='ROM'\n[[segment]]\nname='DATA'\narea='ROM'\n",
    );
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("--config")
        .arg(&config)
        .assert()
        .success();
    assert_eq!(
        std::fs::read(dir.0.join("p.bin")).unwrap(),
        [0xAD, 0x04, 0x80, 0x60, 5, 6]
    );
    // Without it, both segments start at 0 and so land on each other: refused.
    let assert = as65c816()
        .arg("build")
        .arg(&source)
        .args(["--error-format", "short"])
        .assert()
        .code(1);
    assert!(stderr_of(&assert).contains("E0018"));
}

#[test]
fn a_bad_or_missing_config_is_a_usage_error() {
    let dir = Scratch::new("badconfig");
    let source = dir.file("p.s", " nop\n");
    let bad = dir.file("bad.toml", "[[area]]\nname='A'\n");
    let assert = as65c816()
        .arg("build")
        .arg(&source)
        .arg("--config")
        .arg(&bad)
        .assert()
        .code(2);
    assert!(stderr_of(&assert).contains("bad.toml"));
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("--config")
        .arg(dir.0.join("nope.toml"))
        .assert()
        .code(2);
}

#[test]
fn disassembles_a_6502_program_with_a_symbol_file_and_it_assembles_back() {
    // Issue #38: $C2 and $E2 are data here, not REP and SEP, and the names are applied.
    let dir = Scratch::new("disasm6502");
    let bin = dir.0.join("p.bin");
    let bytes = [
        0xA2, 0xC2, 0xA0, 0xE2, 0xD0, 0xFA, 0x20, 0x0C, 0x04, 0x4C, 0x00, 0x04, 0x60,
    ];
    std::fs::write(&bin, bytes).unwrap();
    let sym = dir.file("p.sym", "0400 Start\n040C Done ; the rts\n");
    let out = as65c816()
        .arg("disasm")
        .arg(&bin)
        .args(["--arch", "6502", "--origin", "0x400", "--symbols"])
        .arg(&sym)
        .assert()
        .success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(
        text.starts_with(".p02\n.org $0400\nStart:\n    ldx #$c2\n    ldy #$e2\n"),
        "{text}"
    );
    assert!(
        text.contains("jsr Done") && text.contains("jmp Start") && text.contains("bne Start"),
        "{text}"
    );
    let source = dir.file("p.s", &text);
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(dir.0.join("again.bin"))
        .assert()
        .success();
    assert_eq!(std::fs::read(dir.0.join("again.bin")).unwrap(), bytes);
    let bad = dir.file("bad.sym", "0400\n");
    let assert = as65c816()
        .arg("disasm")
        .arg(&bin)
        .arg("--symbols")
        .arg(&bad)
        .assert()
        .failure();
    assert!(stderr_of(&assert).contains("expected `ADDRESS NAME`"));
}

#[test]
fn disassembles_with_a_map_and_entry_points_and_it_assembles_back() {
    // Issue #38: a string and two words in the middle of code, and code only a call reaches.
    let dir = Scratch::new("disasmmap");
    let bin = dir.0.join("p.bin");
    let bytes = [
        0x20, 0x10, 0x80, 0x4C, 0x13, 0x80, 0x48, 0x65, 0x6C, 0x6C, 0x6F, 0x00, 0x34, 0x12, 0x78,
        0x56, 0xA9, 0x01, 0x60, 0x60,
    ];
    std::fs::write(&bin, bytes).unwrap();
    let map = dir.file("p.map", "8006-800B string\n800C-800F words ; a table\n");
    let sym = dir.file("p.sym", "8010 Sub\n8013 End\n");
    for entry in [&["--entry", "0x8000"][..], &[][..]] {
        let out = as65c816()
            .arg("disasm")
            .arg(&bin)
            .args(["--origin", "0x8000", "--map"])
            .arg(&map)
            .arg("--symbols")
            .arg(&sym)
            .args(entry)
            .assert()
            .success();
        let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
        assert!(
            text.contains(".db \"Hello\", $00") && text.contains(".dw $1234, $5678"),
            "{text}"
        );
        let source = dir.file("p.s", &text);
        as65c816()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(dir.0.join("again.bin"))
            .assert()
            .success();
        assert_eq!(std::fs::read(dir.0.join("again.bin")).unwrap(), bytes);
    }
    // An entry outside the bytes, and a bad map, are refused.
    let assert = as65c816()
        .arg("disasm")
        .arg(&bin)
        .args(["--origin", "0x8000", "--entry", "0x9000"])
        .assert()
        .failure();
    assert!(stderr_of(&assert).contains("--entry $9000 is outside the bytes"));
    let bad = dir.file("bad.map", "8000-8fff stuff\n");
    let assert = as65c816()
        .arg("disasm")
        .arg(&bin)
        .arg("--map")
        .arg(&bad)
        .assert()
        .failure();
    assert!(stderr_of(&assert).contains("not one of code"));
}

#[test]
fn disassembles_a_binary_and_the_result_assembles_back() {
    let dir = Scratch::new("disasm");
    let bin = dir.0.join("p.bin");
    std::fs::write(&bin, [0x18, 0xFB, 0xC2, 0x30, 0xA9, 0x34, 0x12, 0x60]).unwrap();
    let out = as65c816()
        .arg("disasm")
        .arg(&bin)
        .args(["--origin", "$8000", "--annotate"])
        .assert()
        .success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.starts_with(".org $008000\n    clc"), "{text}");
    assert!(
        text.contains("lda #$1234") && text.contains("; 008004: A9 34 12"),
        "{text}"
    );
    let source = dir.file("p.s", &text);
    as65c816()
        .arg("build")
        .arg(&source)
        .args(["-o"])
        .arg(dir.0.join("again.bin"))
        .assert()
        .success();
    assert_eq!(
        std::fs::read(dir.0.join("again.bin")).unwrap(),
        std::fs::read(&bin).unwrap()
    );
}

#[test]
fn disasm_options_and_errors() {
    let dir = Scratch::new("disasm2");
    let bin = dir.0.join("p.bin");
    std::fs::write(&bin, [0xEA, 0xA9, 0x01, 0x02, 0xEA]).unwrap();
    let outfile = dir.0.join("o.s");
    as65c816()
        .arg("disasm")
        .arg(&bin)
        .args([
            "--skip",
            "1",
            "--length",
            "3",
            "--m16",
            "--x16",
            "--no-track",
            "-o",
        ])
        .arg(&outfile)
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(&outfile).unwrap(),
        ".org $000000\n.a16\n.i16\n    lda #$0201\n"
    );
    as65c816()
        .arg("disasm")
        .arg(dir.0.join("nope"))
        .assert()
        .code(2);
    as65c816()
        .arg("disasm")
        .arg(&bin)
        .args(["--origin", "x"])
        .assert()
        .code(2);
    as65c816()
        .arg("disasm")
        .arg(&bin)
        .args(["--origin", "$1000000"])
        .assert()
        .code(2);
    as65c816()
        .arg("disasm")
        .arg(&bin)
        .arg("-o")
        .arg(dir.0.join("no/dir/x"))
        .assert()
        .code(2);
}

#[test]
fn fmt_prints_checks_and_rewrites() {
    let dir = Scratch::new("fmt");
    let messy = dir.file("a.s", " LDA   #1 ;x\n");
    let tidy = dir.file("b.s", "    nop\n");
    let out = as65c816().arg("fmt").arg(&messy).assert().success();
    assert_eq!(
        String::from_utf8(out.get_output().stdout.clone()).unwrap(),
        "    lda #1                      ;x\n"
    );
    // --check: 1 for a file that would change, 0 for one that would not; nothing is written.
    as65c816()
        .args(["fmt", "--check"])
        .arg(&tidy)
        .assert()
        .success();
    let assert = as65c816()
        .args(["fmt", "--check"])
        .arg(&messy)
        .arg(&tidy)
        .assert()
        .code(1);
    // It names the file that would change, and not the one that would not.
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("would reformat") && stderr.contains("a.s"),
        "{stderr}"
    );
    assert!(!stderr.contains("b.s"), "{stderr}");
    assert_eq!(std::fs::read_to_string(&messy).unwrap(), " LDA   #1 ;x\n");
    // --write rewrites in place, and for several files.
    as65c816()
        .args(["fmt", "--write"])
        .arg(&messy)
        .arg(&tidy)
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(&messy).unwrap(),
        "    lda #1                      ;x\n"
    );
    as65c816()
        .args(["fmt", "--check"])
        .arg(&messy)
        .assert()
        .success();
    // Printing several files at once is ambiguous; a missing file is an I/O error.
    as65c816()
        .arg("fmt")
        .arg(&messy)
        .arg(&tidy)
        .assert()
        .code(2);
    as65c816()
        .arg("fmt")
        .arg(dir.0.join("nope.s"))
        .assert()
        .code(2);
    as65c816()
        .args(["fmt", "--check", "--write"])
        .arg(&tidy)
        .assert()
        .code(2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = dir.file("c.s", " LDA #1\n");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o444)).unwrap();
        let assert = as65c816().args(["fmt", "--write"]).arg(&locked).assert();
        // (running as root would be allowed to write; either way it must not crash)
        let code = assert.get_output().status.code();
        assert!(matches!(code, Some(0 | 2)));
    }
}

fn frame(body: &str) -> String {
    format!("Content-Length: {}\r\n\r\n{body}", body.len())
}

#[test]
fn the_lsp_command_speaks_the_protocol_on_stdio() {
    let input = [
        frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#),
        frame(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#),
        frame(r#"{"jsonrpc":"2.0","id":2,"method":"shutdown"}"#),
        frame(r#"{"jsonrpc":"2.0","method":"exit"}"#),
    ]
    .concat();
    let assert = as65c816().arg("lsp").write_stdin(input).assert().success();
    let out = String::from_utf8(assert.get_output().stdout.clone()).unwrap();
    assert!(out.contains("documentFormattingProvider"), "{out}");
    assert!(out.contains(r#""id":2"#), "{out}");
}

#[test]
fn the_lsp_command_fails_cleanly_on_a_broken_handshake() {
    let assert = as65c816()
        .arg("lsp")
        .write_stdin("not the protocol\r\n\r\n")
        .assert()
        .code(1);
    assert!(stderr_of(&assert).contains("language server"));
}

#[test]
fn a_project_file_gives_the_defaults() {
    let dir = Scratch::new("project");
    dir.file(
        "as65c816.toml",
        "cpu='6502'\ninclude=['inc']\n[defines]\nSIZE=3\n",
    );
    dir.file("inc/data.s", " .db SIZE\n");
    let source = dir.file("src/main.s", " .org $1000\n.include \"data.s\"\n");
    // The include directory and the define come from the project file, relative to it.
    as65c816().arg("build").arg(&source).assert().success();
    assert_eq!(fs::read(dir.0.join("src/main.bin")).unwrap(), [3]);
    // A flag overrides the define, and adds to the include path.
    as65c816()
        .arg("build")
        .arg(&source)
        .args(["-D", "SIZE=9"])
        .assert()
        .success();
    assert_eq!(fs::read(dir.0.join("src/main.bin")).unwrap(), [9]);
    // The project's CPU applies (6502 has no `xce`), a flag overrides it, and `--no-project`
    // ignores the file altogether.
    let wide = dir.file("src/wide.s", " xce\n");
    let assert = as65c816().arg("build").arg(&wide).assert().code(1);
    assert!(
        stderr_of(&assert).contains("E0013"),
        "{}",
        stderr_of(&assert)
    );
    as65c816()
        .arg("build")
        .arg(&wide)
        .args(["--cpu", "65c816"])
        .assert()
        .success();
    as65c816()
        .arg("build")
        .arg(&wide)
        .arg("--no-project")
        .assert()
        .success();
    // A project file that is wrong stops the build and says where.
    dir.file("as65c816.toml", "cpu='z80'\n");
    let assert = as65c816().arg("build").arg(&source).assert().code(2);
    assert!(
        stderr_of(&assert).contains("as65c816.toml"),
        "{}",
        stderr_of(&assert)
    );
}

const LAYOUT: &str = "\
[[area]]
name = 'ROM'
start = 0x8000
size = 0x100
[[segment]]
name = 'CODE'
area = 'ROM'
[[segment]]
name = 'DATA'
area = 'ROM'
";

#[test]
fn separate_files_build_to_objects_and_link_to_the_same_image() {
    let dir = Scratch::new("link");
    dir.file("layout.toml", LAYOUT);
    let main = dir.file(
        "main.s",
        ".import util, table\n.export start\n.segment \"CODE\"\nstart: jsr util\n lda table\n bra start\n",
    );
    let lib = dir.file(
        "lib.s",
        ".export util, table\n.segment \"CODE\"\nutil: rts\n.segment \"DATA\"\ntable: .db 7\n",
    );
    let whole = dir.file(
        "whole.s",
        ".segment \"CODE\"\nstart: jsr util\n lda table\n bra start\nutil: rts\n.segment \"DATA\"\ntable: .db 7\n",
    );
    for source in [&main, &lib] {
        as65c816()
            .arg("build")
            .arg(source)
            .arg("--object")
            .assert()
            .success();
    }
    assert_eq!(&fs::read(dir.0.join("main.o")).unwrap()[..4], b"A65O");
    let linked = dir.0.join("linked.bin");
    as65c816()
        .arg("link")
        .arg(dir.0.join("main.o"))
        .arg(dir.0.join("lib.o"))
        .args(["--config"])
        .arg(dir.0.join("layout.toml"))
        .arg("-o")
        .arg(&linked)
        .arg("--symbols")
        .arg(dir.0.join("syms.txt"))
        .args(["--symbol-format", "plain"])
        .assert()
        .success();
    as65c816()
        .arg("build")
        .arg(&whole)
        .arg("--config")
        .arg(dir.0.join("layout.toml"))
        .assert()
        .success();
    assert_eq!(
        fs::read(&linked).unwrap(),
        fs::read(dir.0.join("whole.bin")).unwrap()
    );
    let symbols = fs::read_to_string(dir.0.join("syms.txt")).unwrap();
    assert!(
        symbols.contains("start") && symbols.contains("table"),
        "{symbols}"
    );

    // A project file's layout does for `link`, and `build --object` ignores it.
    dir.file("as65c816.toml", LAYOUT);
    as65c816()
        .arg("build")
        .arg(&main)
        .arg("--object")
        .assert()
        .success();
    as65c816()
        .arg("link")
        .arg(dir.0.join("main.o"))
        .arg(dir.0.join("lib.o"))
        .arg("-o")
        .arg(dir.0.join("again.bin"))
        .assert()
        .success();
    assert_eq!(
        fs::read(dir.0.join("again.bin")).unwrap(),
        fs::read(&linked).unwrap()
    );
}

#[test]
fn linking_says_what_is_wrong() {
    let dir = Scratch::new("link-bad");
    let main = dir.file("main.s", ".import ghost\n.segment \"CODE\"\n jsr ghost\n");
    as65c816()
        .arg("build")
        .arg(&main)
        .arg("--object")
        .assert()
        .success();
    let object = dir.0.join("main.o");
    // No layout anywhere: a usage error. With one, the missing name is a link error.
    let assert = as65c816().arg("link").arg(&object).assert().code(2);
    assert!(
        stderr_of(&assert).contains("memory layout"),
        "{}",
        stderr_of(&assert)
    );
    let layout = dir.file("layout.toml", LAYOUT);
    let assert = as65c816()
        .arg("link")
        .arg(&object)
        .arg("--config")
        .arg(&layout)
        .assert()
        .code(1);
    assert!(
        stderr_of(&assert).contains("`ghost` is imported"),
        "{}",
        stderr_of(&assert)
    );
    // Something that is not an object file; a file that is not there.
    let junk = dir.file("junk.o", "this is not an object");
    let assert = as65c816()
        .arg("link")
        .arg(&junk)
        .arg("--config")
        .arg(&layout)
        .assert()
        .code(2);
    assert!(
        stderr_of(&assert).contains("junk.o"),
        "{}",
        stderr_of(&assert)
    );
    as65c816()
        .arg("link")
        .arg(dir.0.join("nope.o"))
        .arg("--config")
        .arg(&layout)
        .assert()
        .code(2);
    // An object cannot be made with a layout given.
    as65c816()
        .arg("build")
        .arg(&main)
        .args(["--object", "--config"])
        .arg(&layout)
        .assert()
        .failure();
}

#[test]
fn a_layout_with_filled_areas_links_to_a_full_rom_bank() {
    let dir = Scratch::new("link-fill");
    let layout = dir.file(
        "layout.toml",
        &LAYOUT.replace("size = 0x100\n", "size = 0x100\nfill = true\n"),
    );
    let main = dir.file("main.s", ".segment \"CODE\"\n nop\n");
    as65c816()
        .arg("build")
        .arg(&main)
        .arg("--object")
        .assert()
        .success();
    as65c816()
        .arg("link")
        .arg(dir.0.join("main.o"))
        .arg("--config")
        .arg(&layout)
        .args(["--fill", "255"])
        .assert()
        .success();
    let rom = fs::read(dir.0.join("main.bin")).unwrap();
    assert_eq!((rom.len(), rom[0], rom[1]), (0x100, 0xEA, 0xFF));
}

#[test]
fn builds_and_links_an_omf_load_file() {
    let dir = Scratch::new("omf");
    let main = dir.file(
        "main.s",
        ".segment CODE\n.import msg\n.export start\nstart: lda msg\n jsl start\n rts\n",
    );
    let lib = dir.file("lib.s", ".segment DATA\n.export msg\nmsg: .db 5,6\n");
    // One step, one file.
    let single = dir.file("one.s", ".segment CODE\nstart: jsr start\n");
    as65c816()
        .arg("build")
        .arg(&single)
        .args(["--omf", "--omf-load-name", "ONE"])
        .assert()
        .success();
    let file = std::fs::read(dir.0.join("one.s16")).unwrap();
    assert_eq!(&file[0x2C..0x2C + 10], b"ONE       ");
    assert_eq!(&file[0x37..0x3B], b"CODE");
    // Two objects, linked, with options.
    for source in [&main, &lib] {
        as65c816()
            .arg("build")
            .arg(source)
            .arg("--object")
            .assert()
            .success();
    }
    as65c816()
        .arg("link")
        .arg(dir.0.join("main.o"))
        .arg(dir.0.join("lib.o"))
        .args(["--omf", "--omf-compress", "super", "--omf-version", "2.1"])
        .args(["--omf-segment", "DATA=data,private", "--omf-entry", "start"])
        .args(["--omf-stack", "$800", "-o"])
        .arg(dir.0.join("prog.s16"))
        .assert()
        .success();
    let file = std::fs::read(dir.0.join("prog.s16")).unwrap();
    // Three segments: CODE, DATA, and the stack.
    let mut at = 0;
    let mut kinds = Vec::new();
    while at < file.len() {
        let count = u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        kinds.push(u16::from_le_bytes(
            file[at + 0x14..at + 0x16].try_into().unwrap(),
        ));
        at += count;
    }
    assert_eq!(kinds, [0x0000, 0x4001, 0x0012]);
    // The OMF options need --omf, and a layout does not go with it.
    as65c816()
        .arg("link")
        .arg(dir.0.join("lib.o"))
        .args(["--omf-compress", "super"])
        .assert()
        .failure();
    // A link error is reported and nothing is written.
    let missing = dir.0.join("missing.s16");
    let assert = as65c816()
        .arg("link")
        .arg(dir.0.join("main.o"))
        .arg("--omf")
        .arg("-o")
        .arg(&missing)
        .assert()
        .code(1);
    assert!(stderr_of(&assert).contains("imported"));
    assert!(!missing.exists());
}

#[test]
fn link_and_build_report_unreadable_inputs_and_write_the_asar_rom() {
    let dir = Scratch::new("link-errors");
    // An object that is not one, and one that is not there.
    let junk = dir.file("junk.o", "not an object");
    as65c816()
        .arg("link")
        .arg(&junk)
        .arg("--omf")
        .assert()
        .code(2);
    as65c816()
        .arg("link")
        .arg(dir.0.join("absent.o"))
        .arg("--omf")
        .assert()
        .code(2);
    // No layout: a usage error. A broken one: the same.
    let source = dir.file("a.s", ".segment CODE\nnop\n");
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("--object")
        .assert()
        .success();
    as65c816()
        .arg("link")
        .arg(dir.0.join("a.o"))
        .arg("--no-project")
        .assert()
        .code(2);
    let broken = dir.file("broken.toml", "[[area");
    as65c816()
        .arg("link")
        .arg(dir.0.join("a.o"))
        .arg("--config")
        .arg(&broken)
        .assert()
        .code(2);
    // ca65-style sizing is a flag; asar's dialect writes its ROM next to the source.
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("--ca65-sizing")
        .assert()
        .success();
    let asar_source = dir.file("p.asm", "lorom\norg $008000\ndb 1,2,3\n");
    as65c816()
        .arg("build")
        .arg(&asar_source)
        .arg("--asar")
        .assert()
        .success();
    let rom = std::fs::read(dir.0.join("p.bin")).unwrap();
    assert_eq!(&rom[..3], [1, 2, 3]);
    // An unwritable output of any of them is a failure, not a panic.
    as65c816()
        .arg("build")
        .arg(&asar_source)
        .arg("--asar")
        .arg("-o")
        .arg(dir.0.join("no/such/dir/p.bin"))
        .assert()
        .failure();
    as65c816()
        .arg("link")
        .arg(dir.0.join("a.o"))
        .arg("--omf")
        .arg("-o")
        .arg(dir.0.join("no/such/dir/a.s16"))
        .assert()
        .failure();
}

#[test]
fn builds_for_another_cpu_by_flag_or_project_file() {
    let dir = Scratch::new("arch");
    let source = dir.file("snd.s", " mov a,#$12\n bne *\n");
    as65c816()
        .arg("build")
        .arg(&source)
        .args(["--arch", "spc700", "--no-project", "-o"])
        .arg(dir.0.join("a.bin"))
        .assert()
        .success();
    assert_eq!(
        std::fs::read(dir.0.join("a.bin")).unwrap(),
        [0xE8, 0x12, 0xD0, 0xFE]
    );
    // The same from a project file; the command line can still say otherwise.
    dir.file("as65c816.toml", "arch = \"spc700\"\n");
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(dir.0.join("b.bin"))
        .assert()
        .success();
    assert_eq!(
        std::fs::read(dir.0.join("b.bin")).unwrap(),
        [0xE8, 0x12, 0xD0, 0xFE]
    );
    as65c816()
        .arg("build")
        .arg(&source)
        .args(["--arch", "65816", "-o"])
        .arg(dir.0.join("c.bin"))
        .assert()
        .failure();
}

#[test]
fn a_load_file_that_cannot_be_made_is_an_error() {
    let dir = Scratch::new("omf-fail");
    let single = dir.file("one.s", ".segment CODE\nstart: jsr start\n");
    let out = as65c816()
        .arg("build")
        .arg(&single)
        .args(["--omf", "--omf-entry", "nosuchlabel"])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("could not make a load file"), "{stderr}");
    assert!(!dir.0.join("one.s16").exists());
}

#[test]
fn an_entry_that_is_a_label_but_not_exported_says_to_export_it() {
    let dir = Scratch::new("omf-entry");
    let source = dir.file("one.s", ".segment CODE\nstart: rts\n");
    let out = as65c816()
        .arg("build")
        .arg(&source)
        .args(["--omf", "--omf-entry", "start"])
        .assert()
        .failure();
    assert!(
        stderr_of(&out).contains(".export start"),
        "{}",
        stderr_of(&out)
    );
    let exported = dir.file("two.s", ".export start\n.segment CODE\nstart: rts\n");
    as65c816()
        .arg("build")
        .arg(&exported)
        .args(["--omf", "--omf-entry", "start"])
        .assert()
        .success();
}

#[test]
fn dotless_is_the_default_and_can_be_turned_off() {
    let dir = Scratch::new("dotless");
    let source = dir.file("d.s", "  byte 1, 2\n");
    as65c816().arg("build").arg(&source).assert().success();
    as65c816()
        .args(["build", "--no-dotless"])
        .arg(&source)
        .assert()
        .failure();
    dir.file("as65c816.toml", "dotless = false\n");
    as65c816().arg("build").arg(&source).assert().failure();
}

#[test]
fn fmt_converts_between_the_dotted_and_dotless_spellings() {
    let dir = Scratch::new("fmt-dotless");
    let source = dir.file("f.s", ".if 1 .and 1\n  .byte .strlen(\"ab\")\n.endif\n");
    let out = as65c816()
        .args(["fmt", "--to-dotless"])
        .arg(&source)
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("if 1 and 1") && text.contains("byte strlen(\"ab\")"),
        "{text}"
    );
    let back = dir.file("g.s", &text);
    let out = as65c816()
        .args(["fmt", "--to-dotted"])
        .arg(&back)
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains(".if 1 .and 1"), "{text}");
}

#[test]
fn the_listing_can_show_cycles() {
    let dir = Scratch::new("cycles");
    let source = dir.file(
        "c.s",
        ".setcpu \"65816\"\nstart:\n lda #1\n bne start\n rts\n",
    );
    let listing = dir.file("c.lst", "");
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("--listing")
        .arg(&listing)
        .arg("--cycles")
        .assert()
        .success();
    let text = std::fs::read_to_string(&listing).unwrap();
    assert!(
        text.contains("[2]") && text.contains("[2-3]") && text.contains("[6]"),
        "{text}"
    );
}

#[test]
fn a_test_may_call_a_routine_placed_right_after_its_endtest() {
    // The routine's first instruction shares the `.endtest` address (issue #45).
    let dir = Scratch::new("unit_call");
    let source = dir.file(
        "t.s",
        ".setcpu \"65816\"\n.org $8000\n.test \"calls\", wide\n lda #1\n sta $02\n jsr Rand\n.expect a, 3\n.endtest\nRand:\n lda $02\n asl a\n eor $02\n sta $02\n rts\n",
    );
    let out = as65c816().arg("test").arg(&source).assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.contains("ok   calls"), "{text}");
}

#[test]
fn unit_tests_run_on_the_cpu_model() {
    let dir = Scratch::new("unit");
    let source = dir.file(
        "t.s",
        ".setcpu \"65816\"\n.org $8000\n.test \"adds\"\n clc\n lda #2\n adc #3\n.expect a, 5\n.expect carry, 0\n.endtest\n.test \"stores\"\n lda #$7F\n sta $10\n.expect mem, $10, $7F\n.endtest\n.test \"fails\"\n lda #1\n.expect a, 2\n.endtest\n",
    );
    let out = as65c816().arg("test").arg(&source).assert().code(1);
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(
        text.contains("ok   adds") && text.contains("ok   stores"),
        "{text}"
    );
    assert!(
        text.contains("FAIL fails") && text.contains("expected a = 2, got 1"),
        "{text}"
    );
    assert!(text.contains("2 passed, 1 failed"), "{text}");
    let good = dir.file(
        "g.s",
        ".setcpu \"65816\"\n.org $8000\n.test \"x\"\n ldx #4\n.expect x, 4\n.endtest\n",
    );
    as65c816().arg("test").arg(&good).assert().success();
}

#[test]
fn a_wide_test_starts_with_16_bit_registers() {
    // Issue #39: no `rep #$30` to begin every test; the immediates are sized to match too.
    let dir = Scratch::new("unitwide");
    let source = dir.file(
        "w.s",
        ".setcpu \"65816\"\n.org $8000\n.test \"wide\", wide\n lda #$1234\n ldx #$4000\n.expect a, $1234\n.expect x, $4000\n.expect p, 0\n.endtest\n.test \"narrow\"\n lda #$12\n.expect a, $12\n.expect p, $30\n.endtest\n",
    );
    let out = as65c816().arg("test").arg(&source).assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.contains("2 passed, 0 failed"), "{text}");
    let bad = dir.file(
        "b.s",
        ".setcpu \"65816\"\n.org $8000\n.test \"t\", huge\n.endtest\n",
    );
    let assert = as65c816().arg("test").arg(&bad).assert().failure();
    assert!(stderr_of(&assert).contains("`.test` is `.test"));
}

#[test]
fn wide_mode_is_a_flag_and_a_project_setting() {
    let dir = Scratch::new("widemode");
    let source = dir.file(
        "w.s",
        ".org $8000\n clc\n xce\n rep #$30\n sep #$20\n rts\n",
    );
    as65c816().arg("build").arg(&source).assert().success();
    let assert = as65c816()
        .arg("build")
        .arg(&source)
        .arg("--wide")
        .assert()
        .failure();
    assert!(stderr_of(&assert).contains("E0041"));
    // A `.test` in a wide program starts wide too.
    let tests = dir.file(
        "t.s",
        ".org $8000\n.test \"t\"\n lda #$1234\n.expect a, $1234\n.endtest\n",
    );
    as65c816()
        .arg("test")
        .arg(&tests)
        .arg("--wide")
        .assert()
        .success();
    let other = Scratch::new("widemode2");
    other.file("as65c816.toml", "width = 16\n");
    let source = other.file("w.s", ".org $8000\n clc\n xce\n sep #$30\n rts\n");
    let assert = as65c816().arg("build").arg(&source).assert().failure();
    assert!(stderr_of(&assert).contains("E0041"));
}

#[test]
fn unit_tests_check_every_register_and_report_runaways() {
    let dir = Scratch::new("unit2");
    let source = dir.file(
        "r.s",
        ".setcpu \"65816\"\n.org $8000\n.test \"regs\"\n ldx #1\n ldy #2\n sec\n lda #0\n.expect x, 1\n.expect y, 2\n.expect s, $01FF\n.expect d, 0\n.expect dbr, 0\n.expect pbr, 0\n.expect carry, 1\n.expect zero, 1\n.expect p, $33\n.expect pc, $8007\n.expect mem16, $8000, $01A2\n.endtest\n.test \"loops\"\nforever: bra forever\n.endtest\n.test \"wrong memory\"\n.expect mem, $8000, 0\n.endtest\n",
    );
    let out = as65c816().arg("test").arg(&source).assert().code(1);
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.contains("ok   regs"), "{text}");
    assert!(text.contains("did not reach `.endtest`"), "{text}");
    assert!(text.contains("expected mem($8000) = 0, got 162"), "{text}");
}

#[test]
fn fmt_leaves_alone_what_is_between_fmt_off_and_fmt_on() {
    let dir = Scratch::new("fmtoff");
    let source = dir.file(
        "t.s",
        "start:\n lda   #1\n; fmt: off\ntable:   .byte  1,2,   3\n    .byte 4 ,5\n\n\n   .word   $1234\n; fmt: on\n lda   #2\n",
    );
    let out = as65c816().arg("fmt").arg(&source).assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert_eq!(
        text,
        "start:\n    lda #1\n; fmt: off\ntable:   .byte  1,2,   3\n    .byte 4 ,5\n\n\n   .word   $1234\n; fmt: on\n    lda #2\n"
    );
}

#[test]
fn fmt_indents_the_inside_of_blocks() {
    let dir = Scratch::new("fmtnest");
    let source = dir.file(
        "n.s",
        ".repeat 4, i\n.if i < 2\n.byte i\n.else\n.byte 9\n.endif\n.endrepeat\n lda #1\n",
    );
    let out = as65c816().arg("fmt").arg(&source).assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert_eq!(
        text,
        "    .repeat 4, i\n        .if i < 2\n            .byte i\n        .else\n            .byte 9\n        .endif\n    .endrepeat\n    lda #1\n"
    );
}

#[test]
fn fmt_diff_shows_the_change_and_writes_nothing() {
    let dir = Scratch::new("fmtdiff");
    let messy = dir.file("a.s", " LDA   #1 ;x\n nop\n");
    let assert = as65c816()
        .args(["fmt", "--diff"])
        .arg(&messy)
        .assert()
        .code(1);
    let out = String::from_utf8(assert.get_output().stdout.clone()).unwrap();
    assert!(out.contains("--- ") && out.contains("(formatted)"), "{out}");
    assert!(
        out.contains("- LDA   #1 ;x") && out.contains("+    lda #1"),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(&messy).unwrap(),
        " LDA   #1 ;x\n nop\n"
    );
    // A file that is formatted has no diff, and exits 0.
    let tidy = dir.file("b.s", "    nop\n");
    let assert = as65c816()
        .args(["fmt", "--diff"])
        .arg(&tidy)
        .assert()
        .success();
    assert!(assert.get_output().stdout.is_empty());
}

#[test]
fn fmt_check_says_how_much_of_the_file_changes() {
    let dir = Scratch::new("fmtpct");
    let messy = dir.file("a.s", " LDA #1\n nop\n nop\n nop\n");
    let assert = as65c816()
        .args(["fmt", "--check"])
        .arg(&messy)
        .assert()
        .code(1);
    assert!(
        stderr_of(&assert).contains("100% of its lines"),
        "{}",
        stderr_of(&assert)
    );
}

#[test]
fn fmt_write_refuses_to_change_most_of_a_long_file_without_force() {
    let dir = Scratch::new("fmtguard");
    // Thirty untidy lines: all of them change.
    let source = dir.file("big.s", &" nop\n".repeat(30));
    let assert = as65c816()
        .args(["fmt", "--write"])
        .arg(&source)
        .assert()
        .code(1);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("100%") && stderr.contains("--force"),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        " nop\n".repeat(30)
    );
    // A higher limit, or --force, goes ahead.
    as65c816()
        .args(["fmt", "--write", "--max-change", "100"])
        .arg(&source)
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        "    nop\n".repeat(30)
    );
    let again = dir.file("again.s", &" nop\n".repeat(30));
    as65c816()
        .args(["fmt", "--write", "--force"])
        .arg(&again)
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(&again).unwrap(),
        "    nop\n".repeat(30)
    );
    // A change to a small share of a long file is fine.
    let mostly = dir.file("mostly.s", &format!("{} LDA #1\n", "    nop\n".repeat(40)));
    as65c816()
        .args(["fmt", "--write"])
        .arg(&mostly)
        .assert()
        .success();
}

#[test]
fn omf_build_writes_symbols_as_segment_and_offset() {
    let dir = Scratch::new("omf-symbols");
    let source = dir.file(
        "p.s",
        ".segment CODE\nStart:\n    lda #1\nLoop:\n    bra Loop\n.segment DATA\nTable:\n    .byte 1, 2\nTail:\n    .byte 3\n",
    );
    let symbols = dir.0.join("p.sym");
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("--omf")
        .arg("--symbols")
        .arg(&symbols)
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(&symbols).unwrap(),
        "CODE:0000 Start\nCODE:0002 Loop\nDATA:0000 Table\nDATA:0002 Tail\n"
    );
    // Another format has no addresses to give, and the segment format needs `--omf`.
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("--omf")
        .arg("--symbols")
        .arg(&symbols)
        .args(["--symbol-format", "plain"])
        .assert()
        .code(2);
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("--object")
        .arg("--symbols")
        .arg(&symbols)
        .args(["--symbol-format", "segment"])
        .assert()
        .code(2);
    // `link --omf` has no labels to list, and says so instead of ignoring the option.
    as65c816()
        .arg("build")
        .arg(&source)
        .arg("--object")
        .assert()
        .success();
    as65c816()
        .arg("link")
        .arg(dir.0.join("p.o"))
        .arg("--omf")
        .arg("--symbols")
        .arg(&symbols)
        .assert()
        .code(2);
}
