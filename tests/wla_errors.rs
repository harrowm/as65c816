//! WLA-DX input that is wrong, or rarely used: each is an error with a message (never a panic), or
//! builds to what the real `wla-65816` and `wlalink` build.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

const MAP: &str = ".MEMORYMAP\nSLOTSIZE $8000\nDEFAULTSLOT 0\nSLOT 0 $8000\n.ENDME\n.ROMBANKSIZE $8000\n.ROMBANKS 4\n.BANK 0 SLOT 0\n.ORG 0\n";

fn build(source: &str) -> Result<Vec<u8>, Vec<String>> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    loader.insert("two.bin", [0xAA, 0xBB]);
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Wla;
    let assembly = assemble("t.s", &loader, &mut sink, &options);
    let errors: Vec<String> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    if errors.is_empty() {
        Ok(assembly.rom.expect("a ROM"))
    } else {
        Err(errors)
    }
}

fn refused(body: &str, says: &str) {
    let source = format!("{MAP}.SECTION \"s\" FORCE\n{body}\n.ENDS\n");
    match build(&source) {
        Err(errors) => assert!(
            errors.iter().any(|e| e.contains(says)),
            "{body}: wanted `{says}`, got {errors:?}"
        ),
        Ok(_) => panic!("{body}: built, but should be refused"),
    }
}

fn bytes(body: &str, n: usize) -> Vec<u8> {
    let source = format!("{MAP}.SECTION \"s\" FORCE\n{body}\n.ENDS\n");
    let rom = build(&source).unwrap_or_else(|e| panic!("{body}: {e:?}"));
    rom[..n].to_vec()
}

#[test]
fn incbin_is_checked() {
    refused(".INCBIN", "needs a file name");
    refused(".INCBIN \"two.bin\" BOGUS 1", "does not take");
    refused(".INCBIN \"nothing.bin\"", "nothing.bin");
    refused(".INCBIN \"two.bin\" SKIP 5", "has only 2 byte");
    assert_eq!(bytes(".INCBIN \"two.bin\" SKIP 1", 2), [0xBB, 0]);
}

#[test]
fn sections_need_a_quoted_name() {
    let r = build(&format!("{MAP}.SECTION foo\n.ENDS\n"));
    assert!(r.is_err_and(|e| e.iter().any(|m| m.contains("needs a name in quotes"))));
    let r = build(&format!("{MAP}.SECTION \"foo\n.ENDS\n"));
    assert!(r.is_err_and(|e| e.iter().any(|m| m.contains("no closing quote"))));
}

#[test]
fn data_directives_check_their_arguments() {
    refused(".DSB 1 2 3", "takes a count and a value");
    refused(".DSB 3", "takes a count and a value");
    refused(".DSW 2", "takes a count and a value");
    refused(".DSW 1 2 3", "takes a count and a value");
    refused(".DATA 1", "needs a `.table` first");
    refused(".TABLE", "table");
    refused(".INVOKE nothing", "not a macro");
    refused(".DBM nothing, 1", "not a macro");
    refused(".FUNCTION", "needs `name(parameters) body`");
}

#[test]
fn a_macro_that_calls_itself_is_stopped() {
    let source = format!("{MAP}.MACRO m\nm\n.ENDM\n.SECTION \"s\" FORCE\nm\n.ENDS\n");
    let r = build(&source);
    assert!(r.is_err_and(|e| e.iter().any(|m| m.contains("nested more than 32 deep"))));
}

#[test]
fn a_block_field_that_is_not_one_is_refused() {
    let r = build(".MEMORYMAP\nBOGUS 1\n.ENDME\n");
    assert!(r.is_err_and(|e| e.iter().any(|m| m.contains("not allowed in `.MEMORYMAP`"))));
    let r = build(&format!("{MAP}.SNESHEADER\nBOGUS 1\n.ENDSNES\n"));
    assert!(r.is_err_and(|e| e.iter().any(|m| m.contains("is not a field of this block"))));
}

#[test]
fn every_section_keyword_is_read() {
    for keyword in [
        "SEMISUBFREE",
        "SUPERFREE",
        "SEMISUPERFREE",
        "OVERWRITE",
        "RETURNORG",
        "BANK 1",
        "SLOT 0",
        "BASE 1",
        "ALIGN 4",
        "OFFSET 2",
        "PRIORITY 3",
        "ORG 4",
        "ORGA $8004",
        "BANKS 1/2",
    ] {
        let source = format!("{MAP}.SECTION \"s\" {keyword}\n.db 1\n.ENDS\n");
        // (Whether it builds depends on the keyword; it must not panic and must say why if not.)
        let _ = build(&source);
    }
}

#[test]
fn the_rom_maps_and_speeds_are_read() {
    for map in [".EXHIROM", ".HIROM", ".LOROM", ".SLOWROM", ".FASTROM"] {
        let source = format!(
            "{MAP}{map}\n.SNESHEADER\nID \"AB\"\nNAME \"T\"\nFASTROM\nEXHIROM\nSLOWROM\n.ENDSNES\n.SECTION \"s\" FORCE\n.db 1\n.ENDS\n"
        );
        let _ = build(&source);
    }
}

#[test]
fn slot_and_base_are_directives_in_code() {
    let source = format!("{MAP}.SLOT 0\n.BASE 0\n.SECTION \"s\" FORCE\n.db 7\n.ENDS\n");
    assert_eq!(build(&source).unwrap()[0], 7);
}

#[test]
fn sizeof_the_data_directives() {
    assert_eq!(
        bytes(
            ".DB 1\n.DW 2\n.DL 3\n.DD 4\n.DSB 2, 9\n.DSW 1, 5\n.DSL 1, 5\n.DSD 1, 5",
            8
        ),
        [1, 2, 0, 3, 0, 0, 4, 0]
    );
}

#[test]
fn a_string_define_passed_by_name_to_a_macro() {
    let source = format!(
        "{MAP}.DEFINE S \"ab\"\n.MACRO m\n.db \\1\n.ENDM\n.SECTION \"s\" FORCE\nm S\n.ENDS\n"
    );
    let rom = build(&source).unwrap();
    assert_eq!(&rom[..2], b"ab");
}

fn built(body: &str) -> Vec<u8> {
    build(&format!("{MAP}{body}")).unwrap_or_else(|e| panic!("{body}: {e:?}"))
}

#[test]
fn struct_members_of_every_size_and_instances_of_them() {
    let r = built(
        ".STRUCT s\nma DB\nmb DW\nmc DL\nmd DD\nme DSB 2\nmf DSW 1\nmg DSL 1\nmh DSD 1\n.ENDST\n.SECTION \"x\" FORCE\n.DSTRUCT i INSTANCEOF s VALUES\nma .db 1\nmb .dw 2\n.ENDST\n.db _sizeof_s\n.ENDS\n",
    );
    // a(1) b(2) c(3) d(4) e(2) f(2) g(3) h(4) = 21 bytes
    assert_eq!(r[0], 1);
    assert_eq!(&r[1..3], [2, 0]);
    assert_eq!(r[21], 21);
}

#[test]
fn a_struct_inside_a_struct_and_a_dstruct_without_instanceof() {
    let r = built(
        ".STRUCT inner\nx DB\ny DB\n.ENDST\n.STRUCT outer\nfirst INSTANCEOF inner\nz DB\n.ENDST\n.SECTION \"x\" FORCE\n.db _sizeof_outer\n.ENDS\n",
    );
    assert_eq!(r[0], 3);
    let source = format!(
        "{MAP}.STRUCT t\na DB\n.ENDST\n.SECTION \"x\" FORCE\n.DSTRUCT v VALUES\na .db 1\n.ENDST\n.ENDS\n"
    );
    assert!(build(&source).is_err());
    let source =
        format!("{MAP}.SECTION \"x\" FORCE\n.DSTRUCT v INSTANCEOF nothing VALUES\n.ENDST\n.ENDS\n");
    assert!(build(&source).is_err_and(|e| e.iter().any(|m| m.contains("is not a struct"))));
}

#[test]
fn substring_takes_part_of_a_string_define() {
    let r = built(
        ".DEFINE S \"ABCDEFG\"\n.SECTION \"x\" FORCE\n.db substring(S, 2, 3)\n.db substring(\"xyz\", 1, 1)\n.ENDS\n",
    );
    assert_eq!(&r[..4], b"CDEy");
    let source = format!("{MAP}.SECTION \"x\" FORCE\n.db substring(1, 2)\n.ENDS\n");
    assert!(build(&source).is_err());
}

#[test]
fn a_bank_or_org_inside_a_section_and_slots_that_do_not_exist() {
    let source = format!("{MAP}.SECTION \"x\" FORCE\n.BANK 1\n.ENDS\n");
    assert!(
        build(&source).is_err_and(|e| e.iter().any(|m| m.contains("not allowed inside a section")))
    );
    let source = format!("{MAP}.SECTION \"x\" FORCE\n.ORG 4\n.ENDS\n");
    assert!(
        build(&source).is_err_and(|e| e.iter().any(|m| m.contains("not allowed inside a section")))
    );
    let source = format!("{MAP}.SLOT 5\n.SECTION \"x\" FORCE\n.db 1\n.ENDS\n");
    assert!(build(&source).is_err_and(|e| e.iter().any(|m| m.contains("slot 5 does not exist"))));
    let source = format!("{MAP}.SECTION \"x\" SLOT 6\n.db 1\n.ENDS\n");
    assert!(build(&source).is_err_and(|e| e.iter().any(|m| m.contains("slot 6 does not exist"))));
}

#[test]
fn an_org_before_its_slot_and_a_section_that_starts_before_its_slot() {
    let source = ".MEMORYMAP\nSLOTSIZE $8000\nDEFAULTSLOT 0\nSLOT 0 $8000\n.ENDME\n.ROMBANKSIZE $8000\n.ROMBANKS 2\n.BANK 0 SLOT 0\n.ORGA $10\n.SECTION \"x\" FORCE ORGA $10\n.db 1\n.ENDS\n";
    assert!(build(source).is_err());
}

#[test]
fn macro_options_are_read() {
    let r = built(
        ".MACRO m ISOLATED\n.db 5\n.ENDM\n.MACRO n ISOLATEUNNAMED\n.db 6\n.ENDM\n.MACRO o CHILDLABELS\n.db 7\n.ENDM\n.SECTION \"x\" FORCE\nm\nn\no\n.ENDS\n",
    );
    assert_eq!(&r[..3], [5, 6, 7]);
}

#[test]
fn braces_formats_and_parentheses_across_lines() {
    let r = built(
        ".DEFINE N 3\n.SECTION \"x\" FORCE\n.define V{%.1d{N}} 9\n.db V3\n.dw ((1 +\n 2))\n.db \"a(b\"\n.ENDS\n",
    );
    assert_eq!(r[0], 9);
    assert_eq!(&r[1..3], [3, 0]);
}

#[test]
fn macro_driven_data_and_nested_repeats() {
    // Bytes from the real tools.
    let r = built(
        ".macro m\n.redefine _out \\1 + \\2\n.endm\n.SECTION \"x\" FORCE\n.dbm m, 1\n.dwm m, 3, \"ab\"\n.dlm m, 5\n.repeat 2\n.repeat 2\n.db 7\n.endr\n.endr\n.printt \"x\\n\"\n.print 1\n.ENDS\n",
    );
    assert_eq!(
        &r[..16],
        [1, 3, 0, 0x62, 0, 0x64, 0, 5, 0, 0, 7, 7, 7, 7, 0, 0]
    );
}

#[test]
fn assert_actions_invoke_and_base() {
    let r = build(
        ".MEMORYMAP\nSLOTSIZE $8000\nDEFAULTSLOT 0\nSLOT 0 $8000\n.ENDME\n.ROMBANKSIZE $8000\n.ROMBANKS 4\n.BANK 0 SLOT 0\n.ORG 0\n.SECTION \"x\" FORCE\n.ASSERT 1 == 1, warning\n.ASSERT 1 == 1, ldwarning\n.assert 1 == 1\n.db 1\n.ENDS\n.macro q\n.db \\1\n.endm\n.SECTION \"y\" FORCE\nq(3)\n.INVOKE q, 4\n.dw 1 + 2\n.ENDS\n.BASE $10\n.BANK 0 SLOT 0\n.ORG 8\n.SECTION \"z\" FORCE\n.db bank(z_l)\nz_l: .db base(z_l)\n.ENDS\n",
    )
    .unwrap();
    assert_eq!(&r[..14], [1, 3, 4, 3, 0, 0, 0, 0, 0x10, 0x10, 0, 0, 0, 0]);
}

#[test]
fn a_failed_assert_stops_the_build() {
    let source = format!("{MAP}.SECTION \"x\" FORCE\n.ASSERT 1 == 2, error\n.ENDS\n");
    assert!(build(&source).is_err());
    let source = format!("{MAP}.SECTION \"x\" FORCE\n.FAIL \"stop\"\n.ENDS\n");
    assert!(build(&source).is_err());
}

fn linked(first: &str, others: &[(&str, &str)]) -> Result<Vec<u8>, Vec<String>> {
    let mut loader = MemoryLoader::new();
    loader.insert("a.s", format!("{MAP}{first}").as_bytes());
    let mut options = Options::default();
    options.language.dialect = Dialect::Wla;
    for (name, text) in others {
        loader.insert(*name, text.as_bytes());
        options.inputs.objects.push((*name).to_string());
    }
    let mut sink = Diagnostics::new();
    let assembly = assemble("a.s", &loader, &mut sink, &options);
    let errors: Vec<String> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    if errors.is_empty() {
        Ok(assembly.rom.expect("a ROM"))
    } else {
        Err(errors)
    }
}

#[test]
fn exports_that_name_later_definitions_and_fractions_reach_every_file() {
    // `LATER` is defined after the export that uses it; `HALF` has a fraction: the linker works
    // both out, so a file read before the one that defines them still sees their values.
    let r = linked(
        ".SECTION \"a\" FORCE\n.db LATER, acos(LATER - 14.9) * 100, HALF * 4\n.ENDS\n",
        &[(
            "b.s",
            ".DEFINE LATER = BASE + 1\n.DEFINE BASE 14\n.DEFINE HALF = 0.5\n.EXPORT LATER, HALF\n",
        )],
    );
    assert_eq!(&r.unwrap()[..3], [15, 147, 2]);
}

#[test]
fn an_object_that_does_not_exist_is_an_error() {
    let r = linked(".SECTION \"a\" FORCE\n.db 1\n.ENDS\n", &[]);
    assert!(r.is_ok());
    let mut loader = MemoryLoader::new();
    loader.insert(
        "a.s",
        format!("{MAP}.SECTION \"a\" FORCE\n.db 1\n.ENDS\n").as_bytes(),
    );
    let mut options = Options::default();
    options.language.dialect = Dialect::Wla;
    options.inputs.objects.push("missing.s".to_string());
    let mut sink = Diagnostics::new();
    let _ = assemble("a.s", &loader, &mut sink, &options);
    assert!(sink.iter().any(|d| d.severity == Severity::Error));
}

#[test]
fn struct_and_enum_sizes_of_every_kind() {
    // Bytes from the real tools.
    let r = built(
        ".STRUCT s\nmx DSB 3\nmy DSW 3\nmz DSL 3\nmw DSD 3\nmq DB\n.ENDST\n.ENUM $10 DESC\nea DB\neb DW\n.ENDE\n.ENUM $20\nec DL\ned DD\nee DSB 2\nef DB\n.ENDE\n.STRUCT t SIZE 40\nta DB\n.ENDST\n.SECTION \"x\" FORCE\n.db _sizeof_s, s.my, s.mz, s.mw, s.mq\n.db ea, eb, ec, ed, ee, ef\n.db _sizeof_t\n.ENDS\n",
    );
    assert_eq!(
        &r[..12],
        [
            0x1F, 3, 9, 0x12, 0x1E, 0x0F, 0x0D, 0x20, 0x23, 0x27, 0x29, 0x28
        ]
    );
}

#[test]
fn braces_are_only_read_as_part_of_a_name() {
    // The real tools refuse a brace group that is not attached to a name.
    refused(".db {1+1}", "only read as part of a name");
    refused(".db 5+{1}", "only read as part of a name");
    let r = built(".DEFINE N 3\n.DEFINE V3 9\n.SECTION \"x\" FORCE\n.db V{N}, 1+V{N}\n.ENDS\n");
    assert_eq!(&r[..2], [9, 10]);
}
