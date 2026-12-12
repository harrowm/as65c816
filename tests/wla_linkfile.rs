//! `build --dialect wla --linkfile`: a WLA-DX link file read for its objects, libraries,
//! definitions, header and footer, and section rules. Every expected byte string here is what the
//! real `wla-65816` and `wlalink` made from the same files.

use std::path::PathBuf;
use std::process::Command;

const MAP: &str = ".MEMORYMAP\nSLOTSIZE $8000\nDEFAULTSLOT 0\nSLOT 0 $8000\n.ENDME\n.ROMBANKSIZE $8000\n.ROMBANKS 2\n";
const MAIN: &str =
    ".INCLUDE \"map.i\"\n.BANK 0 SLOT 0\n.ORG 0\n.SECTION \"main\" FORCE\n jsr used\n rts\n.ENDS\n";
const LIB: &str = ".SECTION \"used\" FREE\nused: .db $11, $22\n.ENDS\n.SECTION \"unused\" FREE\nunused: .db $33, $44, $55\n.ENDS\n";
const TWO: &str = ".INCLUDE \"map.i\"\n.BANK 0 SLOT 0\n.ORG 0\n.SECTION \"main\" FORCE\n jsr one\n rts\n.ENDS\n.SECTION \"one\" FREE\none: .db $11, $22\n.ENDS\n.SECTION \"two\" FREE\ntwo: .db $33\n.ENDS\n";

/// Build `link` in a fresh directory holding `files`; the first `len` bytes of the ROM as hex, or
/// the error text.
fn build(
    name: &str,
    files: &[(&str, &str)],
    link: &str,
    flags: &[&str],
    len: usize,
    skip: usize,
) -> String {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("as65c816-linkfile-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in files {
        std::fs::write(dir.join(file), text).unwrap();
    }
    std::fs::write(dir.join("link"), link).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_as65c816"))
        .current_dir(&dir)
        .args([
            "build",
            "--no-project",
            "--dialect",
            "wla",
            "--linkfile",
            "link",
        ])
        .args(flags)
        .args(["-o", "out.rom"])
        .output()
        .unwrap();
    let result = if out.status.success() {
        let rom = std::fs::read(dir.join("out.rom")).unwrap();
        rom[skip..skip + len]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    } else {
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn lib_files() -> Vec<(&'static str, &'static str)> {
    vec![("map.i", MAP), ("main.s", MAIN), ("lib.s", LIB)]
}

#[test]
fn a_library_is_placed_and_sorted_like_wlalink_does() {
    let link = "[objects]\nmain.o\n[libraries]\nbank 0 slot 0 lib.lib\n";
    assert_eq!(
        build("lib", &lib_files(), link, &[], 10, 0),
        "20078060334455112200"
    );
}

#[test]
fn discard_unused_leaves_out_what_nothing_refers_to() {
    let link = "[objects]\nmain.o\n[libraries]\nbank 0 slot 0 lib.lib\n";
    assert_eq!(
        build("d", &lib_files(), link, &["--discard-unused"], 7, 0),
        "20048060112200"
    );
}

#[test]
fn a_library_goes_in_the_bank_it_is_given() {
    let link = "[objects]\nmain.o\n[libraries]\nbank 1 slot 0 lib.lib\n";
    assert_eq!(build("b", &lib_files(), link, &[], 5, 0x8000), "3344551122");
}

#[test]
fn header_and_footer_files_go_around_the_program() {
    let mut files = vec![
        ("map.i", MAP),
        ("main.s", MAIN),
        ("lib.s", LIB),
        ("h.dat", "HDR1"),
        ("f.dat", "FT"),
    ];
    files.truncate(5);
    let link =
        "[header]\nh.dat\n[footer]\nf.dat\n[objects]\nmain.o\n[libraries]\nbank 0 slot 0 lib.lib\n";
    assert_eq!(
        build("hf", &files, link, &["--discard-unused"], 8, 0),
        "4844523120048060"
    );
}

#[test]
fn section_rules_move_sections() {
    let files = vec![("map.i", MAP), ("s.s", TWO)];
    for (rule, want) in [
        (
            "bank 0 slot 0 org $10 \"one\"",
            "201080603300000000000000000000001122",
        ),
        (
            "bank 0 slot 0 org $10 force \"one\"",
            "201080603300000000000000000000001122",
        ),
        (
            "bank 0 slot 0 orga $8010 \"two\"",
            "200480601122000000000000000000003300",
        ),
        (
            "bank 0 slot 0 org $10 priority 5 \"two\"",
            "200480601122000000000000000000003300",
        ),
        (
            "bank 0 slot 0 after \"main\" offset 4 \"two\"",
            "200480601122000033000000000000000000",
        ),
        (
            "bank 0 slot 0 appendto \"main\" \"two\"",
            "200580603311220000000000000000000000",
        ),
    ] {
        let link = format!("[objects]\ns.o\n[sections]\n{rule}\n");
        assert_eq!(build("sec", &files, &link, &[], 18, 0), want, "{rule}");
    }
}

#[test]
fn definitions_become_constants() {
    let files = vec![
        ("map.i", MAP),
        (
            "s.s",
            ".INCLUDE \"map.i\"\n.BANK 0 SLOT 0\n.ORG 0\n.SECTION \"m\" FORCE\n.db start, 2\n.ENDS\n",
        ),
    ];
    let link = "[objects]\ns.o\n[definitions]\nstart $15\n";
    assert_eq!(build("def", &files, link, &[], 2, 0), "1502");
}

#[test]
fn mistakes_are_said() {
    let files = vec![("map.i", MAP), ("s.s", TWO)];
    let e = build("e1", &files, "[objects]\nnone.o\n", &[], 1, 0);
    assert!(e.contains("no source for `none.o`"), "{e}");
    let e = build(
        "e2",
        &files,
        "[objects]\ns.o\n[sectionwriteorder]\nFORCE\n",
        &[],
        1,
        0,
    );
    assert!(e.contains("[sectionwriteorder]"), "{e}");
    let e = build("e3", &files, "[bogus]\ns.o\n", &[], 1, 0);
    assert!(e.contains("not a link file group"), "{e}");
    let e = build("e4", &files, "[objects]\n", &[], 1, 0);
    assert!(e.contains("lists no files"), "{e}");
}
