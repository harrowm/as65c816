//! Merlin 32: files that include each other, and lines the converter cannot read.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

fn build(files: &[(&str, &str)]) -> (Vec<u8>, Vec<String>) {
    let mut loader = MemoryLoader::new();
    for (name, text) in files {
        loader.insert(*name, text.as_bytes());
    }
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Merlin;
    let out = assemble("t.s", &loader, &mut sink, &options);
    let errors = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    let mut bytes = Vec::new();
    RawBinary { fill: 0 }.write(&out.image, &mut bytes).unwrap();
    (bytes, errors)
}

#[test]
fn put_and_use_read_a_file_with_s_added() {
    // From the real merlin32: both read `inc.s`, and the lines of the file are in the program.
    let (bytes, errors) = build(&[
        ("t.s", " ORG $8000\n PUT inc\n USE inc.s\n DB 1\n"),
        ("inc.s", " DB 7\n"),
    ]);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(bytes, [7, 7, 1]);
}

#[test]
fn a_line_that_cannot_be_read_is_an_error_naming_it() {
    for (line, shown) in [
        (" LDA #", "LDA #"),
        (" DB 1+", "1+"),
        (" ORG 1+", "1+"),
        (" LDA (", "LDA ("),
        (" REV", "REV"),
    ] {
        let (_, errors) = build(&[("t.s", &format!(" ORG $8000\n{line}\n"))]);
        assert!(
            errors
                .iter()
                .any(|e| e.contains("Merlin: cannot read") && e.contains(shown)),
            "{line:?}: {errors:?}"
        );
    }
}

#[test]
fn an_unknown_name_is_a_macro_call_and_so_an_undefined_macro() {
    let (_, errors) = build(&[("t.s", " ORG $8000\n FOO 1;2\n")]);
    assert!(!errors.is_empty());
}

#[test]
fn a_link_script_joins_files_with_private_labels_and_ent_ext() {
    // Bytes from running the real merlin32 on this script: each file's own `TMP` stays its own,
    // `NEXT` is seen by the other file through ENT/EXT.
    let (bytes, errors) = build(&[
        (
            "t.s",
            " TYP $06\n DSK out\n ORG $8000\n ASM a.s\n ASM b.s\n",
        ),
        (
            "a.s",
            " ORG $8000\nSTART JSR NEXT\n LDA TMP\n RTS\nTMP DB 5\n ENT START\n EXT NEXT\n",
        ),
        ("b.s", "TMP DB 9\nNEXT LDA TMP\n RTS\n ENT NEXT\n"),
    ]);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        bytes,
        [
            0x20, 0x09, 0x80, 0xAD, 0x07, 0x80, 0x60, 0x05, 0x09, 0xAD, 0x08, 0x80, 0x60
        ]
    );
}

/// The OMF file a link script makes, written as Merlin does.
fn omf_of(files: &[(&str, &str)]) -> String {
    let mut loader = MemoryLoader::new();
    for (name, text) in files {
        loader.insert(*name, text.as_bytes());
    }
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Merlin;
    options.linking.object = true;
    let out = assemble("t.s", &loader, &mut sink, &options);
    let object = out.object.expect("an object");
    let options = as65c816::omf::OmfOptions {
        merlin: true,
        ..Default::default()
    };
    let bytes = as65c816::omf::link_omf(&[object], &options).expect("a load file");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn a_link_script_for_an_omf_file_makes_the_segments_merlin_makes() {
    // Hex from the real merlin32 for this script: one segment to a file, named by SNA, with a
    // SUPER record for the `JSR` that goes from one segment into the other.
    let hex = omf_of(&[
        (
            "t.s",
            " TYP $B3\n DSK out\n ASM a.s\n SNA outa\n ASM b.s\n SNA outb\n",
        ),
        (
            "a.s",
            " REL\n EXT NEXT\nMAIN JSR NEXT\n LDA #1\n RTS\n ENT MAIN\n",
        ),
        ("b.s", " REL\n ENT NEXT\nNEXT LDX #2\n RTS\n"),
    ]);
    assert_eq!(
        hex,
        "540000000000000006000000000a04020000010000100000000000000000000000000100000000002c004000\
         202020202020202020206f757461202020202020f206000000200000a90160f7030000000f00010049000000\
         0000000003000000000a04020000010000100000000000000000000000000200000000002c00400020202020\
         2020202020206f757462202020202020f203000000a2026000"
    );
}

#[test]
fn omf_segments_without_a_name_or_with_a_long_one() {
    // Also from the real merlin32: no SNA is ten blanks, and a longer name has a length byte.
    let files = |link: &'static str| {
        [
            ("t.s", link),
            ("a.s", " REL\n EXT FAR\n JSR FAR\n RTS\n"),
            ("b.s", " REL\n ENT FAR\nFAR NOP\n RTL\n"),
        ]
    };
    let unnamed = omf_of(&files(" TYP $B3\n ASM a.s\n ASM b.s\n"));
    assert!(
        unnamed.contains("2020202020202020202020202020202020202020f2"),
        "{unnamed}"
    );
    assert_eq!(unnamed.len(), 308);
    let long = omf_of(&files(
        " TYP $B3\n ASM a.s\n SNA aaaaaaaaaaaaaaaaaaa\n ASM b.s\n SNA x\n",
    ));
    assert!(long.contains(&format!("13{}", "61".repeat(19))), "{long}");
}

#[test]
fn a_link_script_gives_a_segment_its_kind_alignment_and_load_name() {
    // Hex from the real merlin32: `KND` is the whole kind word, `LNA` the load name, `ALI` writes
    // 1 for a page and 2 for a bank, and `DS` changes nothing.
    let hex = omf_of(&[
        (
            "t.s",
            " TYP $B3\n ASM a.s\n SNA seg1\n LNA lib\n KND $4000\n ALI PAGE\n DS 9\n ASM b.s\n SNA seg2\n ALI BANK\n",
        ),
        ("a.s", " REL\n EXT FAR\n JSR FAR\n RTS\n"),
        ("b.s", " REL\n ENT FAR\nFAR NOP\n RTL\n"),
    ]);
    assert_eq!(
        hex,
        "520000000000000004000000000a04020000010000400000000000000100000000000100000000002c004000\
         6c69622020202020202073656731202020202020f20400000020000060f7030000000f000100480000000000\
         000002000000000a04020000010000100000000000000200000000000200000000002c004000202020202020\
         2020202073656732202020202020f202000000ea6b00"
    );
}

#[test]
fn a_bad_kind_or_alignment_in_a_link_script_is_an_error() {
    for line in [" KND $0003", " ALI SIDEWAYS"] {
        let text = format!(" TYP $B3\n ASM a.s\n{line}\n");
        let (_, errors) = build(&[("t.s", &text), ("a.s", " NOP\n")]);
        assert!(errors.iter().any(|e| e.contains(line.trim())), "{errors:?}");
    }
}

#[test]
fn pea_of_another_segments_bank_or_low_byte_is_written_as_merlin_writes_it() {
    let pea = |operand: &str| {
        let text = format!(" REL\n EXT FAR\n PEA {operand}\n RTS\n");
        omf_of(&[
            ("t.s", " TYP $B3\n ASM a.s\n SNA a\n ASM b.s\n SNA b\n"),
            ("a.s", text.as_str()),
            ("b.s", " REL\n ENT FAR\nFAR NOP\n RTL\n"),
        ])
    };
    // (Real merlin32: the bank is a one byte relocation; the low byte is the whole address.)
    assert!(pea("^FAR").contains("f4000060f601f00100020000"));
    assert!(pea("<FAR").contains("f4000060f7030000000f0001"));
}

#[test]
fn a_link_script_naming_a_missing_file_is_an_error() {
    let (_, errors) = build(&[("t.s", " TYP $06\n ASM nope.s\n")]);
    assert!(errors.iter().any(|e| e.contains("nope")), "{errors:?}");
}

#[test]
fn a_library_used_twice_is_read_once_and_keeps_only_macros_and_equates() {
    // Real merlin32 gave 01 05 for this (the `DB 7` and `DB 9` of the library are not kept).
    let (bytes, errors) = build(&[
        ("t.s", " ORG $8000\n USE inc\n USE inc\n M\n DB X\n"),
        ("inc.s", "X = 5\n DB 7\nM MAC\n DB 1\n <<<\n DB 9\n"),
    ]);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(bytes, [1, 5]);
}

#[test]
fn a_fin_with_no_if_is_ignored() {
    let (bytes, errors) = build(&[("t.s", " ORG $8000\n FIN\n DB 1\n")]);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(bytes, [1]);
}

fn errors_of(text: &str) -> Vec<String> {
    build(&[("t.s", text), ("t2.s", " PUT t2\n")]).1
}

#[test]
fn runaway_expansion_is_stopped_with_a_message() {
    // A macro that calls itself, files that include themselves, a loop with too many lines.
    assert!(!errors_of("M MAC\n M\n <<<\n ORG $8000\n M\n").is_empty());
    let (_, e) = build(&[("t.s", " PUT t2\n"), ("t2.s", " PUT t2\n")]);
    assert!(e.iter().any(|m| m.contains("deeply")), "{e:?}");
    let (_, e) = build(&[("t.s", &format!(" LUP 30000\n{} --^\n", " NOP\n".repeat(20)))]);
    assert!(e.iter().any(|m| m.contains("too big")), "{e:?}");
}

#[test]
fn a_huge_loop_count_makes_no_lines_and_a_missing_include_is_an_error() {
    // Real merlin32 wrote nothing for a count over 32767.
    let (bytes, e) = build(&[("t.s", " ORG $8000\n LUP 40000\n NOP\n --^\n DB 1\n")]);
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(bytes, [1]);
    let (_, e) = build(&[("t.s", " PUT nowhere\n")]);
    assert!(e.iter().any(|m| m.contains("nowhere")), "{e:?}");
}

#[test]
fn macro_arguments_can_be_strings_followed_by_a_comment_and_a_loop_can_sit_in_a_macro() {
    let (bytes, e) = build(&[(
        "t.s",
        " ORG $8000\nM MAC\n ASC ]1\n LUP 2\n DB ]2\n --^\n <<<\n M \"ab\";3 ; a comment\n",
    )]);
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(bytes, [0xE1, 0xE2, 3, 3]);
}
