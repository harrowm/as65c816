//! Apple IIgs OMF load files. A small loader, written from the format description and kept apart
//! from the writer, reads the file back and places the segments where the layout of the normal
//! linker puts them: the bytes must come out the same.

use std::collections::HashMap;

use as65c816::diag::{Diagnostics, Severity};
use as65c816::layout::{Area, Layout};
use as65c816::link::link;
use as65c816::object::Object;
use as65c816::omf::{Compress, OmfOptions, SegmentSpec, Version, link_omf};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn object(name: &str, source: &str) -> Object {
    let mut loader = MemoryLoader::new();
    loader.insert(name, source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.linking.object = true;
    let assembly = assemble(name, &loader, &mut sink, &options);
    let errors: Vec<_> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    assert!(errors.is_empty(), "{name}: {errors:?}");
    assembly.object.expect("an object")
}

fn u16_at(d: &[u8], at: usize) -> usize {
    usize::from(d[at]) | usize::from(d[at + 1]) << 8
}

fn u32_at(d: &[u8], at: usize) -> usize {
    u16_at(d, at) | u16_at(d, at + 2) << 16
}

#[derive(Debug)]
struct Reloc {
    width: usize,
    shift: i8,
    at: usize,
    /// The segment it refers to (1-based; 0 for the one it is in) and the offset in that.
    seg: usize,
    value: usize,
}

#[derive(Debug)]
struct Loaded {
    number: usize,
    kind: u16,
    entry: usize,
    length: usize,
    align: usize,
    org: usize,
    name: String,
    load_name: String,
    data: Vec<u8>,
    relocs: Vec<Reloc>,
    records: Vec<u8>,
}

/// Read every segment of a load file, checking the header against itself.
fn read(file: &[u8]) -> Vec<Loaded> {
    let mut segs = Vec::new();
    let mut at = 0;
    while at < file.len() {
        let h = &file[at..];
        let bytecnt = u32_at(h, 0);
        assert!(at + bytecnt <= file.len(), "segment runs past the end");
        assert_eq!(h[0x0D], 0, "LABLEN");
        assert_eq!(h[0x0E], 4, "NUMLEN");
        assert_eq!(h[0x0F], 2, "VERSION");
        assert_eq!(u32_at(h, 0x10), 0x10000, "BANKSIZE");
        assert_eq!(h[0x20], 0, "NUMSEX");
        let disp_name = u16_at(h, 0x28);
        let disp_data = u16_at(h, 0x2A);
        assert!(
            disp_name == 0x2C || disp_name == 0x30,
            "DISPNAME {disp_name:#x}"
        );
        let load_name = String::from_utf8(h[disp_name..disp_name + 10].to_vec()).unwrap();
        let name_len = usize::from(h[disp_name + 10]);
        let name =
            String::from_utf8(h[disp_name + 11..disp_name + 11 + name_len].to_vec()).unwrap();
        assert_eq!(disp_data, disp_name + 11 + name_len, "DISPDATA");
        let mut seg = Loaded {
            number: u16_at(h, 0x22),
            kind: u16_at(h, 0x14) as u16,
            entry: u32_at(h, 0x24),
            length: u32_at(h, 0x08),
            align: u32_at(h, 0x1C),
            org: u32_at(h, 0x18),
            name,
            load_name,
            data: Vec::new(),
            relocs: Vec::new(),
            records: Vec::new(),
        };
        let body = &h[disp_data..bytecnt];
        let mut i = 0;
        loop {
            let op = body[i];
            seg.records.push(op);
            i += 1;
            match op {
                0x00 => break,
                1..=0xDF => panic!("object-file record in a load file"),
                0xF1 => {
                    let n = u32_at(body, i);
                    i += 4;
                    seg.data.resize(seg.data.len() + n, 0);
                }
                0xF2 => {
                    let n = u32_at(body, i);
                    seg.data.extend_from_slice(&body[i + 4..i + 4 + n]);
                    i += 4 + n;
                }
                0xE2 => {
                    seg.relocs.push(Reloc {
                        width: usize::from(body[i]),
                        shift: body[i + 1] as i8,
                        at: u32_at(body, i + 2),
                        seg: 0,
                        value: u32_at(body, i + 6),
                    });
                    i += 10;
                }
                0xE3 => {
                    assert_eq!(u16_at(body, i + 6), 1, "file number");
                    seg.relocs.push(Reloc {
                        width: usize::from(body[i]),
                        shift: body[i + 1] as i8,
                        at: u32_at(body, i + 2),
                        seg: u16_at(body, i + 8),
                        value: u32_at(body, i + 10),
                    });
                    i += 14;
                }
                0xF5 => {
                    seg.relocs.push(Reloc {
                        width: usize::from(body[i]),
                        shift: body[i + 1] as i8,
                        at: u16_at(body, i + 2),
                        seg: 0,
                        value: u16_at(body, i + 4),
                    });
                    i += 6;
                }
                0xF6 => {
                    seg.relocs.push(Reloc {
                        width: usize::from(body[i]),
                        shift: body[i + 1] as i8,
                        at: u16_at(body, i + 2),
                        seg: usize::from(body[i + 4]),
                        value: u16_at(body, i + 5),
                    });
                    i += 7;
                }
                0xF7 => {
                    let n = u32_at(body, i);
                    let ty = body[i + 4];
                    let mut j = i + 5;
                    let end = i + 4 + n;
                    let (width, shift, file_seg) = match ty {
                        0 => (2, 0, Some(0)),
                        1 => (3, 0, Some(0)),
                        2..=13 => (3, 0, None),
                        14..=25 => (2, 0, Some(usize::from(ty) - 13)),
                        26..=37 => (2, -16, Some(usize::from(ty) - 25)),
                        _ => panic!("SUPER type {ty}"),
                    };
                    assert!(
                        ty != 3 && ty < 14 || ty >= 14,
                        "other files are not used here"
                    );
                    let mut page = 0;
                    while j < end {
                        let b = body[j];
                        j += 1;
                        if b & 0x80 != 0 {
                            page += usize::from(b & 0x7F);
                            continue;
                        }
                        for _ in 0..=usize::from(b) {
                            let at = page * 256 + usize::from(body[j]);
                            j += 1;
                            // The value is in the data, which is already read.
                            let value =
                                usize::from(seg.data[at]) | usize::from(seg.data[at + 1]) << 8;
                            let target = file_seg.unwrap_or_else(|| usize::from(seg.data[at + 2]));
                            seg.relocs.push(Reloc {
                                width,
                                shift,
                                at,
                                seg: target,
                                value,
                            });
                        }
                        page += 1;
                    }
                    assert_eq!(j, end);
                    i = end;
                }
                other => panic!("record ${other:02X}"),
            }
        }
        assert_eq!(i, body.len(), "bytes after END");
        // Anything that is not a patch in a reloc record has been read already; LENGTH is the size.
        assert_eq!(seg.data.len(), seg.length, "LENGTH");
        segs.push(seg);
        at += bytecnt;
    }
    segs
}

/// What a loader would leave in memory with segment n (from 1) at `bases[n-1]`.
fn load(segs: &[Loaded], bases: &[usize]) -> HashMap<usize, u8> {
    let mut memory = HashMap::new();
    for (index, seg) in segs.iter().enumerate() {
        let mut data = seg.data.clone();
        for r in &seg.relocs {
            let target = if r.seg == 0 { seg.number } else { r.seg };
            let address = bases[target - 1] + r.value;
            let shifted = if r.shift < 0 {
                address >> -r.shift
            } else {
                address << r.shift
            };
            for b in 0..r.width {
                data[r.at + b] = (shifted >> (8 * b)) as u8;
            }
        }
        for (i, byte) in data.into_iter().enumerate() {
            memory.insert(bases[index] + i, byte);
        }
    }
    memory
}

fn layout(bases: &[(&str, u32)]) -> Layout {
    Layout {
        areas: bases
            .iter()
            .map(|(name, start)| Area {
                name: format!("A{name}"),
                start: *start,
                size: 0x10000 - (start & 0xFFFF),
                ..Default::default()
            })
            .collect(),
        segments: bases
            .iter()
            .map(|(name, _)| (name.to_string(), format!("A{name}")))
            .collect(),
        ..Default::default()
    }
}

/// Link `objects` both ways and compare what is in memory.
fn same_as_linker(objects: &[Object], bases: &[(&str, u32)], options: &OmfOptions) -> Vec<Loaded> {
    let file = link_omf(objects, options).unwrap_or_else(|e| panic!("{e:?}"));
    let segs = read(&file);
    let linked = link(objects, &layout(bases)).unwrap_or_else(|e| panic!("{e:?}"));
    let addresses: Vec<usize> = bases.iter().map(|(_, a)| *a as usize).collect();
    let memory = load(&segs, &addresses);
    let mut compared = 0;
    for seg in linked.image.segments() {
        for (i, byte) in seg.bytes.iter().enumerate() {
            let at = seg.address as usize + i;
            assert_eq!(
                memory.get(&at),
                Some(byte),
                "byte at ${at:06X} ({:?})",
                options.compress
            );
            compared += 1;
        }
    }
    assert_eq!(compared, memory.len(), "the same bytes are placed");
    segs
}

fn all_modes(objects: &[Object], bases: &[(&str, u32)]) {
    for compress in [Compress::None, Compress::Compact, Compress::Super] {
        for version in [Version::V20, Version::V21] {
            let options = OmfOptions {
                compress,
                version,
                ..Default::default()
            };
            same_as_linker(objects, bases, &options);
        }
    }
}

const MAIN: &str = "\
.i16
.segment \"CODE\"
.export start
.import util, table
start: jsr util
 lda table
 lda #<table
 lda #>table
 lda #^table
 ldx #table
 jsl util
 bra start
 .word start, table
 .dl table, start
 .byte <table, >table, ^table
 .word table + 3, start + 1
";

const LIB: &str = "\
.export util, table
.segment \"CODE\"
util: nop
 rts
.segment \"DATA\"
table: .db 1, 2, 3
";

#[test]
fn a_program_in_two_files_loads_to_the_bytes_the_linker_makes() {
    let objects = [object("main.s", MAIN), object("lib.s", LIB)];
    all_modes(&objects, &[("CODE", 0x2000), ("DATA", 0x3400)]);
}

#[test]
fn the_header_says_what_it_should() {
    let objects = [object("main.s", MAIN), object("lib.s", LIB)];
    let options = OmfOptions {
        load_name: "MYPROG".into(),
        entry: Some("start".into()),
        ..Default::default()
    };
    let segs = same_as_linker(&objects, &[("CODE", 0x2000), ("DATA", 0x3400)], &options);
    assert_eq!(segs.len(), 2);
    assert_eq!(
        (segs[0].name.as_str(), segs[0].number, segs[0].kind),
        ("CODE", 1, 0)
    );
    assert_eq!(
        (segs[1].name.as_str(), segs[1].number, segs[1].kind),
        ("DATA", 2, 1)
    );
    assert_eq!(segs[0].load_name, "MYPROG    ");
    assert_eq!(segs[0].entry, 0);
    assert_eq!((segs[0].align, segs[0].org), (0, 0));
    assert_eq!(segs[1].data, [1, 2, 3]);
}

#[test]
fn the_entry_is_where_the_name_is() {
    let source = ".segment \"CODE\"\n nop\n nop\nmain: rts\n.export main\n";
    let objects = [object("a.s", source)];
    let options = OmfOptions {
        entry: Some("main".into()),
        ..Default::default()
    };
    let segs = same_as_linker(&objects, &[("CODE", 0x1000)], &options);
    assert_eq!(segs[0].entry, 2);
    let options = OmfOptions {
        entry: Some("nowhere".into()),
        ..Default::default()
    };
    assert!(link_omf(&objects, &options).unwrap_err()[0].contains("nowhere"));
}

#[test]
fn a_single_segment_uses_plain_relocs_by_default_and_none_to_itself_cross_segment() {
    let source = ".segment \"CODE\"\n.export a\na: jsr a\n jsl a\n";
    let objects = [object("a.s", source)];
    let file = link_omf(&objects, &OmfOptions::default()).unwrap();
    let segs = read(&file);
    // jsr (2 bytes) and jsl (3 bytes), each a RELOC to this segment.
    assert_eq!(segs[0].records, [0xF2, 0xE2, 0xE2, 0x00]);
    assert_eq!(segs[0].relocs.len(), 2);
    assert!(segs[0].relocs.iter().all(|r| r.seg == 0));
}

#[test]
fn compressed_records_are_smaller() {
    let objects = [object("main.s", MAIN), object("lib.s", LIB)];
    let size = |compress| {
        link_omf(
            &objects,
            &OmfOptions {
                compress,
                ..Default::default()
            },
        )
        .unwrap()
        .len()
    };
    let (plain, compact, sup) = (
        size(Compress::None),
        size(Compress::Compact),
        size(Compress::Super),
    );
    assert!(compact < plain, "{compact} < {plain}");
    assert!(sup < compact, "{sup} < {compact}");
}

#[test]
fn super_records_cross_pages_and_long_gaps() {
    // Patches on the first page, a gap of a few pages, many on one page, then a gap past 127 pages.
    let mut source = String::from(".segment \"CODE\"\n.export a\na: .word a, a\n .ds 700\n");
    for _ in 0..100 {
        source.push_str(" .word a\n");
    }
    source.push_str(" .ds 40000\n .word a\n .dl a\n");
    let objects = [object("big.s", &source)];
    for compress in [Compress::None, Compress::Compact, Compress::Super] {
        let options = OmfOptions {
            compress,
            ..Default::default()
        };
        let segs = same_as_linker(&objects, &[("CODE", 0x0100)], &options);
        assert_eq!(segs[0].relocs.len(), 2 + 100 + 2);
        if compress == Compress::Super {
            // Every one of them fits a SUPER record: no loose RELOC is left.
            assert!(segs[0].records.contains(&0xF7), "{:?}", segs[0].records);
            assert!(!segs[0].records.contains(&0xE2), "{:?}", segs[0].records);
        }
    }
}

#[test]
fn a_reference_to_a_far_segment_over_64k_offsets_falls_back_to_the_long_records() {
    // An offset past $FFFF is possible in a segment bigger than a bank only; here, a patch past it
    // cannot happen, so check the other limit: a segment number past 12 in the 2-byte forms.
    let mut source = String::new();
    for n in 0..14 {
        source.push_str(&format!(
            ".segment \"S{n}\"\n.export l{n}\nl{n}: .byte {n}\n"
        ));
    }
    source.push_str(".segment \"S0\"\n lda l13\n lda l12\n lda l1\n .dl l13\n .byte ^l13\n .dl l1\n .dl l12\n .word ^l1\n .word ^l12\n .word ^l13\n");
    let objects = [object("many.s", &source)];
    let bases: Vec<(String, u32)> = (0..14)
        .map(|n| (format!("S{n}"), 0x02_0000 + n * 0x1_0000 + 0x40 * n))
        .collect();
    let bases: Vec<(&str, u32)> = bases.iter().map(|(n, a)| (n.as_str(), *a)).collect();
    all_modes(&objects, &bases);
}

#[test]
fn numbers_and_differences_are_not_relocated() {
    let source = "\
.segment \"CODE\"
.export top
top: nop
 .word end - top, 5
 beq top
end: rts
";
    let objects = [object("a.s", source)];
    let file = link_omf(&objects, &OmfOptions::default()).unwrap();
    let segs = read(&file);
    // The word is a plain number (the difference of two labels), and the branch is relative.
    assert!(segs[0].relocs.is_empty(), "{:?}", segs[0].relocs);
    assert_eq!(&segs[0].data[1..5], [7, 0, 5, 0]);
}

#[test]
fn what_cannot_be_relocated_is_an_error_naming_the_line() {
    let two = ".segment \"CODE\"\n.export a, b\na: nop\nb: nop\n.word a + b\n";
    let errors = link_omf(&[object("two.s", two)], &OmfOptions::default()).unwrap_err();
    assert!(
        errors[0].contains("two.s:5") && errors[0].contains("cannot be relocated"),
        "{errors:?}"
    );
    let times = ".segment \"CODE\"\na: nop\n.word a * 2\n";
    assert!(link_omf(&[object("t.s", times)], &OmfOptions::default()).is_err());
    let branch = ".segment \"CODE\"\n beq other\n.segment \"DATA\"\nother: nop\n";
    let errors = link_omf(&[object("b.s", branch)], &OmfOptions::default()).unwrap_err();
    assert!(errors[0].contains("two segments"), "{errors:?}");
    let missing = ".import gone\n.segment \"CODE\"\n jsr gone\n";
    let errors = link_omf(&[object("m.s", missing)], &OmfOptions::default()).unwrap_err();
    assert!(
        errors[0].contains("imported") && errors[0].contains("gone"),
        "{errors:?}"
    );
}

#[test]
fn segment_options_set_kind_attributes_alignment_and_names() {
    let objects = [object("main.s", MAIN), object("lib.s", LIB)];
    let mut options = OmfOptions {
        version: Version::V21,
        ..Default::default()
    };
    for text in [
        "CODE=code,dynamic,bank-relative,align=bank,load-name=OTHER",
        "DATA=init,private,org=$2000,align=page",
    ] {
        let (name, spec) = SegmentSpec::parse(text).unwrap();
        options.segments.insert(name, spec);
    }
    let segs = same_as_linker(&objects, &[("CODE", 0x1000), ("DATA", 0x2000)], &options);
    assert_eq!(segs[0].kind, 0x8100);
    assert_eq!(segs[0].align, 0x10000);
    assert_eq!(segs[0].load_name, "OTHER     ");
    assert_eq!(segs[1].kind, 0x4010);
    assert_eq!((segs[1].org, segs[1].align), (0x2000, 0x100));
    // Version 2.1 only.
    options.version = Version::V20;
    let errors = link_omf(&objects, &options).unwrap_err();
    assert!(errors[0].contains("2.1"), "{errors:?}");
    // A description of a segment no file has.
    let (name, spec) = SegmentSpec::parse("NOPE=data").unwrap();
    let options = OmfOptions {
        segments: [(name, spec)].into(),
        ..Default::default()
    };
    assert!(link_omf(&objects, &options).is_err());
}

#[test]
fn segment_option_text_is_checked() {
    for bad in [
        "",
        "CODE",
        "=code",
        "CODE=wat",
        "CODE=org=zzz",
        "CODE=align=huge",
        "CODE=load-name=",
    ] {
        assert!(SegmentSpec::parse(bad).is_err(), "{bad}");
    }
    let (name, spec) = SegmentSpec::parse(
        "X=dp-stack,reloadable,absolute-bank,no-special-memory,position-independent,skip",
    )
    .unwrap();
    assert_eq!(name, "X");
    assert_eq!(spec.attrs, 0x0400 | 0x0800 | 0x1000 | 0x2000 | 0x0200);
}

#[test]
fn a_stack_segment_is_space_only() {
    let objects = [object("lib.s", LIB)];
    let options = OmfOptions {
        stack: Some(0x400),
        ..Default::default()
    };
    let file = link_omf(&objects, &options).unwrap();
    let segs = read(&file);
    let stack = segs.last().unwrap();
    assert_eq!(stack.kind, 0x12);
    assert_eq!((stack.number, stack.length), (3, 0x400));
    assert_eq!(stack.records, [0xF1, 0x00]);
    // The file does not carry the zeros.
    assert!(file.len() < 0x400);
}

#[test]
fn sections_with_an_alignment_ask_the_loader_for_it() {
    let source = ".segment \"CODE\"\n nop\n.align 256\nlbl: .word lbl\n";
    let objects = [object("a.s", source)];
    let file = link_omf(&objects, &OmfOptions::default());
    let segs = read(&file.unwrap());
    assert_eq!(segs[0].align, 0x100);
    assert_eq!(segs[0].data.len(), 0x102);
}

#[test]
fn damaged_inputs_are_errors_not_panics() {
    let objects = [object("main.s", MAIN)];
    let errors = link_omf(&objects, &OmfOptions::default()).unwrap_err();
    assert!(errors.iter().any(|e| e.contains("imported")));
    let options = OmfOptions {
        load_name: "ELEVEN CHARS".into(),
        ..Default::default()
    };
    assert!(link_omf(&[object("lib.s", LIB)], &options).is_err());
}

// --- expressions built by hand, so that every way of relocating (or not) is reached ---

use as65c816::expr::{BinOp, UnOp};
use as65c816::object::{AddrSize, Ex, Export, Import, Reloc as ObjReloc, RelocKind, Section};

fn sec(name: &str, len: usize, relocs: Vec<ObjReloc>) -> Section {
    Section {
        name: name.into(),
        align: 1,
        bytes: vec![0; len],
        relocs,
    }
}

fn reloc(offset: u32, size: u8, kind: RelocKind, value: Ex) -> ObjReloc {
    ObjReloc {
        offset,
        size,
        kind,
        value,
        at: String::new(),
    }
}

fn one(len: usize, relocs: Vec<ObjReloc>) -> Object {
    Object {
        name: "h.s".into(),
        sections: vec![sec("CODE", len, relocs), sec("OTHER", 4, vec![])],
        exports: vec![],
        imports: vec![],
    }
}

fn un(op: UnOp, e: Ex) -> Ex {
    Ex::Unary(op, Box::new(e))
}

fn bin(op: BinOp, a: Ex, b: Ex) -> Ex {
    Ex::Binary(op, Box::new(a), Box::new(b))
}

fn here(offset: i64) -> Ex {
    Ex::Section(0, offset)
}

/// The relocations that came out of one expression, or the errors.
fn relocated(size: u8, value: Ex) -> Result<Vec<Reloc2>, Vec<String>> {
    let object = one(8, vec![reloc(2, size, RelocKind::Value, value)]);
    let file = link_omf(&[object], &OmfOptions::default())?;
    Ok(read(&file)[0]
        .relocs
        .iter()
        .map(|r| Reloc2(r.width, r.shift, r.value, r.seg))
        .collect())
}

#[derive(Debug, PartialEq)]
struct Reloc2(usize, i8, usize, usize);

#[test]
fn an_address_can_be_shifted_masked_and_offset() {
    let sec = here(3);
    assert_eq!(relocated(2, sec.clone()).unwrap(), [Reloc2(2, 0, 3, 0)]);
    assert_eq!(
        relocated(2, un(UnOp::Plus, sec.clone())).unwrap(),
        [Reloc2(2, 0, 3, 0)]
    );
    assert_eq!(
        relocated(1, un(UnOp::Low, sec.clone())).unwrap(),
        [Reloc2(1, 0, 3, 0)]
    );
    assert_eq!(
        relocated(1, un(UnOp::High, sec.clone())).unwrap(),
        [Reloc2(1, -8, 3, 0)]
    );
    assert_eq!(
        relocated(1, un(UnOp::Bank, sec.clone())).unwrap(),
        [Reloc2(1, -16, 3, 0)]
    );
    // A bank byte in two bytes loses nothing.
    assert_eq!(
        relocated(2, un(UnOp::Bank, sec.clone())).unwrap(),
        [Reloc2(2, -16, 3, 0)]
    );
    assert_eq!(
        relocated(2, bin(BinOp::Shr, sec.clone(), Ex::Num(8))).unwrap(),
        [Reloc2(2, -8, 3, 0)]
    );
    assert_eq!(
        relocated(3, bin(BinOp::Shl, sec.clone(), Ex::Num(1))).unwrap(),
        [Reloc2(3, 1, 3, 0)]
    );
    assert_eq!(
        relocated(2, bin(BinOp::And, sec.clone(), Ex::Num(0xFFFF))).unwrap(),
        [Reloc2(2, 0, 3, 0)]
    );
    assert_eq!(
        relocated(1, bin(BinOp::And, Ex::Num(0xFF), sec.clone())).unwrap(),
        [Reloc2(1, 0, 3, 0)]
    );
    assert_eq!(
        relocated(3, bin(BinOp::And, sec.clone(), Ex::Num(0xFF_FFFF))).unwrap(),
        [Reloc2(3, 0, 3, 0)]
    );
    // Two masks: the narrower one counts.
    let both = bin(BinOp::And, un(UnOp::Low, sec.clone()), Ex::Num(0xFFFF));
    assert_eq!(relocated(1, both).unwrap(), [Reloc2(1, 0, 3, 0)]);
    assert_eq!(
        relocated(2, bin(BinOp::Add, Ex::Num(4), sec.clone())).unwrap(),
        [Reloc2(2, 0, 7, 0)]
    );
    assert_eq!(
        relocated(2, bin(BinOp::Sub, sec.clone(), Ex::Num(2))).unwrap(),
        [Reloc2(2, 0, 1, 0)]
    );
    // Numbers on both sides are folded, and so are two addresses of one segment.
    assert_eq!(
        relocated(
            2,
            bin(BinOp::Add, here(1), bin(BinOp::Add, Ex::Num(1), Ex::Num(1)))
        )
        .unwrap(),
        [Reloc2(2, 0, 3, 0)]
    );
    assert!(
        relocated(1, bin(BinOp::Sub, here(5), here(2)))
            .unwrap()
            .is_empty()
    );
    assert!(relocated(1, un(UnOp::Neg, Ex::Num(5))).unwrap().is_empty());
}

#[test]
fn expressions_that_cannot_be_relocated_are_refused() {
    let sec = here(3);
    let refused = |size, e| {
        let errors = relocated(size, e).unwrap_err();
        assert!(
            errors[0].contains("cannot be relocated")
                || errors[0].contains("outside")
                || errors[0].contains("too far"),
            "{errors:?}"
        );
    };
    refused(2, un(UnOp::Neg, sec.clone()));
    refused(2, un(UnOp::Not, sec.clone()));
    refused(2, bin(BinOp::Add, sec.clone(), here(1)));
    refused(2, bin(BinOp::Sub, Ex::Num(9), sec.clone()));
    refused(2, bin(BinOp::Mul, sec.clone(), Ex::Num(2)));
    refused(2, bin(BinOp::And, sec.clone(), Ex::Num(0xF0)));
    // Shifted, then offset or cut again: not a thing a loader does.
    refused(1, un(UnOp::High, un(UnOp::Low, sec.clone())));
    refused(
        2,
        bin(
            BinOp::Add,
            bin(BinOp::Shr, sec.clone(), Ex::Num(8)),
            Ex::Num(1),
        ),
    );
    refused(1, bin(BinOp::Shr, sec.clone(), Ex::Num(25)));
    refused(1, bin(BinOp::Shl, sec.clone(), Ex::Num(25)));
    refused(2, bin(BinOp::Shl, sec.clone(), Ex::Num(-1)));
    refused(2, bin(BinOp::Shr, sec.clone(), Ex::Num(-1)));
    // A number shifted by an address, and a low byte shifted again.
    refused(2, bin(BinOp::Shl, Ex::Num(1), sec.clone()));
    refused(2, bin(BinOp::Shr, Ex::Num(1), sec.clone()));
    refused(2, bin(BinOp::Shl, un(UnOp::Low, sec.clone()), Ex::Num(1)));
    refused(2, bin(BinOp::Shr, un(UnOp::Low, sec.clone()), Ex::Num(1)));
    // A number minus an address that is far enough in not to go below the start.
    refused(2, bin(BinOp::Sub, Ex::Num(2), here(10)));
    // A low byte is not two bytes.
    refused(2, un(UnOp::Low, sec.clone()));
    // Before the start of the segment.
    refused(2, bin(BinOp::Sub, sec.clone(), Ex::Num(5)));
    // Shifted past what the field holds.
    let mut far = sec.clone();
    for _ in 0..6 {
        far = bin(BinOp::Shr, far, Ex::Num(24));
    }
    refused(1, far);
    // Another segment's address minus this one's.
    refused(2, bin(BinOp::Sub, Ex::Section(1, 0), sec));
}

#[test]
fn numbers_are_range_checked_like_the_linker_does() {
    let check = |size, kind, value: i64| {
        let object = one(8, vec![reloc(2, size, kind, Ex::Num(value))]);
        link_omf(&[object], &OmfOptions::default())
    };
    assert!(check(1, RelocKind::Value, 255).is_ok());
    assert!(check(1, RelocKind::Value, -128).is_ok());
    assert!(check(1, RelocKind::Value, 256).unwrap_err()[0].contains("does not fit"));
    assert!(check(2, RelocKind::Address, 0x12_3456).is_ok());
    assert!(check(2, RelocKind::Address, -1).unwrap_err()[0].contains("does not fit"));
    assert!(check(1, RelocKind::Branch, 127).is_ok());
    assert!(check(1, RelocKind::Branch, 128).unwrap_err()[0].contains("bytes away"));
    // A name with no line says where it is in the object.
    assert!(check(1, RelocKind::Value, 999).unwrap_err()[0].contains("h.s (CODE +2)"));
}

#[test]
fn a_branch_to_an_address_in_another_segment_is_refused() {
    let object = one(8, vec![reloc(2, 1, RelocKind::Branch, Ex::Section(1, 0))]);
    let errors = link_omf(&[object], &OmfOptions::default()).unwrap_err();
    assert!(errors[0].contains("another segment"), "{errors:?}");
}

#[test]
fn names_that_clash_or_chase_each_other_are_errors() {
    let export = |name: &str, value: Ex| Export {
        name: name.into(),
        value,
        size: AddrSize::Absolute,
    };
    let mut a = one(8, vec![]);
    a.exports = vec![export("x", here(0))];
    let mut b = one(8, vec![]);
    b.name = "other.s".into();
    b.exports = vec![export("x", here(1))];
    let errors = link_omf(&[a, b], &OmfOptions::default()).unwrap_err();
    assert!(errors[0].contains("also exported"), "{errors:?}");

    let mut cycle = one(8, vec![]);
    cycle.exports = vec![
        export("p", Ex::Sym("q".into())),
        export("q", Ex::Sym("p".into())),
    ];
    let errors = link_omf(&[cycle], &OmfOptions::default()).unwrap_err();
    assert!(errors[0].contains("cannot work out"), "{errors:?}");

    // One that is defined in terms of another, in either order.
    let mut chain = one(
        8,
        vec![reloc(0, 2, RelocKind::Value, Ex::Sym("later".into()))],
    );
    chain.exports = vec![
        export("later", Ex::Sym("base".into())),
        export("base", here(6)),
    ];
    chain.imports = vec![Import {
        name: "later".into(),
        size: AddrSize::Absolute,
    }];
    let file = link_omf(&[chain], &OmfOptions::default()).unwrap();
    assert_eq!(read(&file)[0].relocs[0].value, 6);

    let mut number = one(8, vec![]);
    number.exports = vec![export("n", Ex::Num(5))];
    let options = OmfOptions {
        entry: Some("n".into()),
        ..Default::default()
    };
    assert!(link_omf(&[number], &options).unwrap_err()[0].contains("not an address"));
}

#[test]
fn a_segment_must_fit_a_bank_and_a_loader_alignment() {
    let big = one(0x1_0001, vec![]);
    assert!(link_omf(&[big], &OmfOptions::default()).unwrap_err()[0].contains("bank"));
    let mut odd = one(8, vec![]);
    odd.sections[0].align = 3;
    assert!(link_omf(&[odd], &OmfOptions::default()).unwrap_err()[0].contains("alignment"));
    let mut huge = one(8, vec![]);
    huge.sections[0].align = 0x2_0000;
    assert!(link_omf(&[huge], &OmfOptions::default()).is_err());
}

#[test]
fn offsets_past_what_a_short_record_holds_use_the_long_one() {
    // A reference to $12345 bytes into a segment (another one, bigger than a bank would hold) is
    // too big for cRELOC and SUPER: it is written long.
    let object = one(
        8,
        vec![reloc(2, 3, RelocKind::Value, Ex::Section(0, 0x12345))],
    );
    for compress in [Compress::Compact, Compress::Super] {
        let options = OmfOptions {
            compress,
            ..Default::default()
        };
        let segs = read(&link_omf(std::slice::from_ref(&object), &options).unwrap());
        assert_eq!(segs[0].records, [0xF2, 0xE2, 0x00]);
        assert_eq!(segs[0].relocs[0].value, 0x12345);
    }
    // And to another segment.
    let object = one(
        8,
        vec![reloc(2, 3, RelocKind::Value, Ex::Section(1, 0x12345))],
    );
    let options = OmfOptions {
        compress: Compress::Compact,
        ..Default::default()
    };
    let segs = read(&link_omf(&[object], &options).unwrap());
    assert_eq!(segs[0].records, [0xF2, 0xE3, 0x00]);
}

#[test]
fn every_segment_option_is_read() {
    for (text, kind) in [
        ("A=jump-table", 2u16),
        ("A=pathname", 4),
        ("A=code", 0),
        ("A=init", 0x10),
    ] {
        let (_, spec) = SegmentSpec::parse(text).unwrap();
        let options = OmfOptions {
            segments: [("CODE".to_string(), spec)].into(),
            ..Default::default()
        };
        let object = one(8, vec![]);
        let segs = read(&link_omf(&[object], &options).unwrap());
        assert_eq!(segs[0].kind, kind, "{text}");
    }
    let (_, spec) = SegmentSpec::parse("A=align=none,align=page").unwrap();
    assert_eq!(spec.align, Some(0x100));
    let (_, spec) = SegmentSpec::parse("A=align=none").unwrap();
    assert_eq!(spec.align, Some(0));
}

#[test]
fn block_move_banks_that_the_loader_decides_are_relocated() {
    let main = ".import table\n.segment \"CODE\"\nstart: mvn ^table,^start\n mvp $03,^table\n";
    let objects = [object("main.s", main), object("lib.s", LIB)];
    all_modes(&objects, &[("CODE", 0x02_2000), ("DATA", 0x05_3400)]);
}

#[test]
fn a_field_defined_later_keeps_its_offset_in_a_relocated_address_inside_a_proc_or_scope() {
    // `S::b` is not known on the first pass and is reached through the scope: it is still the
    // constant 2 added to the address of `Base`.
    let source = "\
.segment \"DATA\"
Base: .res $100
.segment \"CODE\"
proc P
 lda.l Base+S::b
 rts
endproc
scope Q
 lda.l Base+S::b
endscope
struct S
 a: word
 b: word
endstruct
";
    let objects = [object("p.s", source)];
    for compress in [Compress::None, Compress::Compact, Compress::Super] {
        let options = OmfOptions {
            compress,
            ..Default::default()
        };
        let segs = same_as_linker(&objects, &[("CODE", 0x2000), ("DATA", 0x3400)], &options);
        let memory = load(&segs, &[0x2000, 0x3400]);
        let code: Vec<u8> = (0x2000..0x2009).map(|a| memory[&a]).collect();
        assert_eq!(code, [0xAF, 0x02, 0x34, 0x00, 0x60, 0xAF, 0x02, 0x34, 0x00]);
    }
}
