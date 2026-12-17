//! Separate compilation: files assembled to objects and linked must come out as the same bytes as
//! the program assembled whole.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::layout::{Area, Layout};
use as65c816::link::{Linked, link};
use as65c816::object::{AddrSize, Object};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn rom() -> Layout {
    Layout {
        areas: vec![Area {
            name: "ROM".into(),
            start: 0x8000,
            size: 0x4000,
            ..Default::default()
        }],
        segments: vec![("CODE".into(), "ROM".into()), ("DATA".into(), "ROM".into())],
        ..Default::default()
    }
}

fn with_zeropage() -> Layout {
    let mut layout = rom();
    layout.areas.push(Area {
        name: "ZP".into(),
        start: 0,
        size: 0x100,
        ..Default::default()
    });
    layout.segments.push(("ZEROPAGE".into(), "ZP".into()));
    layout
}

/// Assemble one file to an object: the object, or the error codes.
fn object(name: &str, source: &str) -> Result<Object, Vec<&'static str>> {
    let mut loader = MemoryLoader::new();
    loader.insert(name, source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.linking.object = true;
    let assembly = assemble(name, &loader, &mut sink, &options);
    let codes: Vec<&'static str> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect();
    if codes.is_empty() {
        Ok(assembly.object.expect("an object"))
    } else {
        Err(codes)
    }
}

fn objects(files: &[(&str, &str)]) -> Vec<Object> {
    files
        .iter()
        .map(|(name, source)| object(name, source).unwrap_or_else(|e| panic!("{name}: {e:?}")))
        .collect()
}

/// The program assembled whole, as bytes from its first address.
fn whole(source: &str, layout: Layout) -> Vec<u8> {
    let mut loader = MemoryLoader::new();
    loader.insert("whole.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.linking.layout = Some(layout);
    let assembly = assemble("whole.s", &loader, &mut sink, &options);
    let messages: Vec<_> = sink.iter().map(|d| d.message.clone()).collect();
    assert!(assembly.succeeded(), "{messages:?}");
    flat(&assembly.image)
}

fn flat(image: &as65c816::output::Image) -> Vec<u8> {
    let mut out = Vec::new();
    RawBinary { fill: 0 }.write(image, &mut out).unwrap();
    out
}

fn linked(files: &[(&str, &str)], layout: Layout) -> Linked {
    link(&objects(files), &layout).unwrap_or_else(|e| panic!("{e:?}"))
}

#[test]
fn a_program_in_two_files_links_to_the_same_bytes_as_the_whole() {
    let main = "\
.i16
.segment \"CODE\"
.export start
.import util, table
start: jsr util
 lda table
 lda #<table
 ldx #table
 bra start
 .word start, table
 .dl table
";
    let lib = "\
.export util, table
.segment \"CODE\"
util: nop
 rts
.segment \"DATA\"
table: .db 1, 2, 3
";
    let whole_source = "\
.i16
.segment \"CODE\"
start: jsr util
 lda table
 lda #<table
 ldx #table
 bra start
 .word start, table
 .dl table
util: nop
 rts
.segment \"DATA\"
table: .db 1, 2, 3
";
    let result = linked(&[("main.s", main), ("lib.s", lib)], rom());
    assert_eq!(flat(&result.image), whole(whole_source, rom()));
    assert_eq!(result.symbols["start"], 0x8000);
    // main's CODE is 20 bytes (3+3+2+3+2+4+3), util's 2: DATA starts at +22.
    assert_eq!(result.symbols["table"], 0x8000 + 22);
}

#[test]
fn branches_across_sections_and_files_are_relocated() {
    let main = "\
.import far_away
.segment \"CODE\"
here: bne there
 beq far_away
 brl far_away
 nop
.segment \"DATA\"
there: nop
";
    let other = ".export far_away\n.segment \"CODE\"\nfar_away: rts\n";
    let result = linked(&[("main.s", main), ("other.s", other)], rom());
    // CODE: bne(2) beq(2) brl(3) nop(1) | rts(1) = 9 bytes; DATA at 0x8009.
    let whole_source = "\
.segment \"CODE\"
here: bne there
 beq far_away
 brl far_away
 nop
far_away: rts
.segment \"DATA\"
there: nop
";
    assert_eq!(flat(&result.image), whole(whole_source, rom()));
}

#[test]
fn a_branch_that_is_too_far_is_a_link_error_naming_the_line() {
    let main = ".import far_away\n.segment \"CODE\"\n beq far_away\n";
    let far = ".export far_away\n.segment \"CODE\"\n .ds 200\nfar_away: rts\n";
    let errors = link(&objects(&[("main.s", main), ("far.s", far)]), &rom()).unwrap_err();
    assert!(
        errors[0].contains("main.s:3") && errors[0].contains("bytes away"),
        "{errors:?}"
    );
}

#[test]
fn imports_are_sized_by_their_declaration() {
    let main = "\
.importzp counter
.import near
.import farvar: far
.import fn: far
.segment \"CODE\"
 lda counter
 lda near
 lda farvar
 jsl fn
 lda z:counter
 lda f:near
";
    let lib = "\
.exportzp counter
.export near, farvar, fn
counter = $12
.segment \"DATA\"
near: .db 0
farvar = $123456
fn = $7F8000
";
    let object = object("main.s", main).unwrap();
    let sizes: Vec<_> = object
        .imports
        .iter()
        .map(|i| (i.name.as_str(), i.size))
        .collect();
    assert_eq!(
        sizes,
        [
            ("counter", AddrSize::Zero),
            ("farvar", AddrSize::Far),
            ("fn", AddrSize::Far),
            ("near", AddrSize::Absolute)
        ]
    );
    // lda dp (2) + lda abs (3) + lda long (4) + jsl (4) + lda z: (2) + lda f: (4)
    assert_eq!(object.sections[0].bytes.len(), 2 + 3 + 4 + 4 + 2 + 4);
    let result = linked(&[("main.s", main), ("lib.s", lib)], rom());
    let code = &result.image.segments()[0].bytes;
    assert_eq!(code[..2], [0xA5, 0x12]); // lda $12
    assert_eq!(code[2..5], [0xAD, 0x13, 0x80]); // lda near: DATA follows the 19 bytes of CODE
    assert_eq!(code[5..9], [0xAF, 0x56, 0x34, 0x12]);
    assert_eq!(code[9..13], [0x22, 0x00, 0x80, 0x7F]);
}

#[test]
fn jsr_to_a_far_import_is_refused_like_jsr_to_a_far_label() {
    let source = ".import fn: far\n.segment \"CODE\"\n jsr fn\n";
    assert_eq!(object("m.s", source).unwrap_err(), ["E0014"]);
    // `jmp` becomes `jml`; `jsl` is as written.
    let source = ".import fn: far\n.segment \"CODE\"\n jmp fn\n jsl fn\n";
    assert_eq!(object("m.s", source).unwrap().sections[0].bytes.len(), 8);
}

#[test]
fn constants_made_of_labels_are_worked_out_by_the_linker() {
    let a = "\
.export size
.segment \"CODE\"
begin: nop
 nop
 nop
finish:
size = finish - begin
 .db size, <begin, >finish
 .word size + 1
";
    let result = linked(&[("a.s", a)], rom());
    let code = &result.image.segments()[0].bytes;
    assert_eq!(code[3..], [3, 0x00, 0x80, 4, 0]);
    assert_eq!(result.symbols["size"], 3);
}

#[test]
fn data_references_and_alignment() {
    let a = "\
.segment \"CODE\"
 .db 1
 .align 256
mark: .word mark
 .dl mark
 .faraddr mark
";
    let o = object("a.s", a).unwrap();
    assert_eq!(o.sections[0].align, 256);
    let result = linked(&[("a.s", a)], rom());
    let seg = &result.image.segments()[0];
    // The section is at 0x8000, which is a multiple of 256, so `mark` is at 0x8100.
    assert_eq!(
        seg.bytes[0x100..],
        [0x00, 0x81, 0x00, 0x81, 0x00, 0x00, 0x81, 0x00]
    );
    // A layout that cannot honour the alignment is an error, not a quiet misplacement.
    let mut layout = rom();
    layout.placements.insert(
        "CODE".into(),
        as65c816::layout::Placement {
            start: Some(0x8040),
            align: None,
        },
    );
    let errors = link(&objects(&[("a.s", a)]), &layout).unwrap_err();
    assert!(
        errors.iter().any(|e| e.contains("not a multiple of 256")),
        "{errors:?}"
    );
}

#[test]
fn the_zeropage_section_is_direct_page() {
    let a = "\
.segment \"ZEROPAGE\"
counter: .res 2
.segment \"CODE\"
 lda counter
 inc counter
";
    let o = object("a.s", a).unwrap();
    assert_eq!(o.sections[0].bytes.len(), 2 + 2); // direct page operands
    assert_eq!(o.sections[1].bytes.len(), 2); // the two reserved bytes
    let result = linked(&[("a.s", a)], with_zeropage());
    let code = result.image.segments().last().unwrap();
    assert_eq!(code.bytes, [0xA5, 0x00, 0xE6, 0x00]);
}

#[test]
fn mistakes_in_an_object_are_reported() {
    let code = |source: &str| object("m.s", source).unwrap_err();
    assert_eq!(code(".org $8000\n nop\n"), ["E0021"]);
    assert_eq!(code(".export nowhere\n"), ["E0011"]);
    assert_eq!(code(".import x\nx: nop\n"), ["E0010"]);
    assert_eq!(code(".import x\n .mvn x, 1\n").len(), 1);
    assert_eq!(code(".export a: huge\n"), ["E0003"]);
    assert_eq!(code(".export\n"), ["E0003"]);
    assert_eq!(code(".export a b\n"), ["E0003"]);
    // A layout and an object together make no sense.
    let mut loader = MemoryLoader::new();
    loader.insert("m.s", b" nop\n".as_slice());
    let mut options = Options::default();
    options.linking.object = true;
    options.linking.layout = Some(rom());
    let mut sink = Diagnostics::new();
    assert!(!assemble("m.s", &loader, &mut sink, &options).succeeded());
}

#[test]
fn a_global_is_an_export_if_defined_and_an_import_if_not() {
    let a = ".global here, elsewhere\n.segment \"CODE\"\nhere: jsr elsewhere\n";
    let b = ".global elsewhere\n.segment \"CODE\"\nelsewhere: rts\n";
    let (oa, ob) = (object("a.s", a).unwrap(), object("b.s", b).unwrap());
    assert_eq!(oa.exports.len(), 1);
    assert_eq!(oa.imports.len(), 1);
    assert_eq!((ob.exports.len(), ob.imports.len()), (1, 0));
    let result = link(&[oa, ob], &rom()).unwrap();
    assert_eq!(result.symbols["elsewhere"], 0x8003);
}

#[test]
fn unresolved_and_duplicate_names_are_link_errors() {
    let a = ".import ghost\n.segment \"CODE\"\n jsr ghost\n";
    let errors = link(&objects(&[("a.s", a)]), &rom()).unwrap_err();
    assert!(
        errors.iter().any(|e| e.contains("`ghost` is imported")),
        "{errors:?}"
    );
    let x = ".export same\n.segment \"CODE\"\nsame: nop\n";
    let errors = link(&objects(&[("x.s", x), ("y.s", x)]), &rom()).unwrap_err();
    assert!(
        errors.iter().any(|e| e.contains("also exported by x.s")),
        "{errors:?}"
    );
}

#[test]
fn objects_survive_being_written_and_read() {
    let a = ".import u\n.export s\n.segment \"CODE\"\ns: jsr u\n .dw s\n";
    let o = object("a.s", a).unwrap();
    assert_eq!(Object::from_bytes(&o.to_bytes()).unwrap(), o);
}

#[test]
fn global_imports_take_their_size_from_the_directive() {
    let size = |source: &str| object("a.s", source).unwrap().imports[0].size;
    assert_eq!(size(".global g\n lda g\n"), AddrSize::Absolute);
    assert_eq!(size(".globalzp g\n lda g\n"), AddrSize::Zero);
    assert_eq!(size(".global g: zp\n lda g\n"), AddrSize::Zero);
    assert_eq!(size(".global g: far\n lda g\n"), AddrSize::Far);
}

#[test]
fn a_linkage_directive_must_be_complete() {
    for source in [
        ".export",
        ".import",
        ".global",
        ".export a,",
        ".export a:",
        ".export a: zp,",
        ".export a: wide",
        ".export a b",
        ".export : zp",
    ] {
        assert!(object("a.s", source).is_err(), "{source}");
    }
    assert!(object("a.s", ".export a: zp, b: far, c\na=1\nb=2\nc=3\n").is_ok());
}

#[test]
fn each_kind_of_operand_leaves_its_own_kind_of_hole() {
    use as65c816::object::RelocKind;
    let kinds = |source: &str| -> Vec<(RelocKind, u8, u32)> {
        let object = object("a.s", source).unwrap();
        object.sections[0]
            .relocs
            .iter()
            .map(|r| (r.kind, r.size, r.offset))
            .collect()
    };
    // An absolute address, a direct-page one, a branch, and an immediate (a low and a wide one).
    let source = ".import far_away: abs\n.importzp zp\n.segment \"CODE\"\nhere:\n lda far_away\n lda zp\n bne far_away\n lda #<far_away\n rep #$20\n lda #far_away\n";
    let got = kinds(source);
    assert_eq!(got.len(), 5, "{got:?}");
    assert_eq!(got[0], (RelocKind::Address, 2, 1));
    assert_eq!(got[1], (RelocKind::Value, 1, 4));
    assert_eq!(got[2].0, RelocKind::Branch);
    assert_eq!(got[3], (RelocKind::Value, 1, 8));
    assert_eq!(got[4].0, RelocKind::Value);
    assert_eq!(got[4].1, 2);
}

#[test]
fn a_block_move_takes_its_banks_from_the_linker() {
    // Constant banks need nothing; a `^label` is a one-byte hole, the destination's first.
    assert!(object("a.s", ".segment \"CODE\"\n mvn $12,$34\n").is_ok());
    let main = ".import table\n.segment \"CODE\"\n mvn ^table,$02\n mvp $03,^table\n mvn ^table,^here\nhere:\n";
    let lib = ".export table\n.segment \"DATA\"\ntable: .db 1\n";
    let mut layout = rom();
    layout.areas.push(Area {
        name: "BANK5".into(),
        start: 0x05_8000,
        size: 0x100,
        ..Default::default()
    });
    layout.segments[1].1 = "BANK5".into();
    let result = linked(&[("main.s", main), ("lib.s", lib)], layout);
    let code = result
        .image
        .segments()
        .iter()
        .find(|s| s.address == 0x8000)
        .unwrap();
    // `mvn src,dst` is written opcode, destination, source.
    assert_eq!(
        code.bytes,
        [0x54, 0x02, 0x05, 0x44, 0x05, 0x03, 0x54, 0x00, 0x05]
    );
}

#[test]
fn sections_of_two_alignments_need_their_least_common_multiple() {
    // 4 and 6 are both met by 12 and by nothing smaller that is a multiple of each.
    let a = ".segment \"CODE\"\n .db 1\n .align 4\n .db 2\n";
    let b = ".segment \"CODE\"\n .db 1\n .align 6\n .db 2\n";
    let at = |start| {
        let mut layout = rom();
        layout.placements.insert(
            "CODE".into(),
            as65c816::layout::Placement {
                start: Some(start),
                align: None,
            },
        );
        link(&objects(&[("a.s", a), ("b.s", b)]), &layout)
    };
    // $800A is a multiple of 6 but not of 12: refused. $8004 is a multiple of 12: fine.
    let errors = at(0x800A).unwrap_err();
    assert!(
        errors.iter().any(|e| e.contains("multiple of 12")),
        "{errors:?}"
    );
    assert!(at(0x8004).is_ok());
}

#[test]
fn an_export_or_import_must_name_something_and_finish_what_it_starts() {
    for source in [
        ".export\n",
        ".import\n",
        ".export a,\na: nop\n",
        ".export a:\na: nop\n",
        ".export :far\n",
    ] {
        let codes = object("bad.s", source).unwrap_err();
        assert!(!codes.is_empty(), "{source:?} was accepted");
    }
    // A name, a name with a size, and a list of them are fine.
    for source in [
        ".export a\na: nop\n",
        ".export a: far\na: nop\n",
        ".export a, b: zeropage\na: nop\nb: nop\n",
    ] {
        assert!(object("ok.s", source).is_ok(), "{source:?}");
    }
}
