//! Listings, symbol files and output formats, through the library.

use as65c816::diag::Diagnostics;
use as65c816::listing::{Bsnes, Plain, SymbolFormat, labels_of, listing};
use as65c816::source::MemoryLoader;
use as65c816::{Assembly, Options, assemble};

fn build(source: &str) -> Assembly {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("main.s", &loader, &mut sink, &Options::default());
    assert!(
        assembly.succeeded(),
        "{:?}",
        sink.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    assembly
}

#[test]
fn the_listing_shows_address_bytes_and_source() {
    let assembly = build(".org $8000\nstart: lda #$12\n sta $2100\nend: rts\n");
    let text = listing(&assembly);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert!(
        lines[0].starts_with("008000  A9 12 ") && lines[0].ends_with("start: lda #$12"),
        "{text}"
    );
    assert!(
        lines[1].starts_with("008002  8D 00 21 ") && lines[1].ends_with(" sta $2100"),
        "{text}"
    );
    assert!(
        lines[2].starts_with("008005  60 ") && lines[2].ends_with("end: rts"),
        "{text}"
    );
}

#[test]
fn listing_columns_line_up_exactly() {
    // Address, two spaces, the bytes padded to the width of a full row (8 bytes: 23 characters),
    // two spaces, the source.
    let text = listing(&build(".org $8000\n nop\n lda #$12\n"));
    assert_eq!(
        text,
        format!(
            "008000  {:<23}   nop\n008001  {:<23}   lda #$12\n",
            "EA", "A9 12"
        )
    );
    // A full row of eight bytes (8 * 3 - 1 = 23 characters) is not padded further.
    let text = listing(&build(".org $8000\n .db 1,2,3,4,5,6,7,8\n"));
    assert_eq!(
        text,
        "008000  01 02 03 04 05 06 07 08   .db 1,2,3,4,5,6,7,8\n"
    );
}

#[test]
fn a_label_on_its_own_line_gets_a_row() {
    let assembly = build(".org $9000\nhere:\n nop\n");
    let text = listing(&assembly);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].starts_with("009000") && lines[0].ends_with("here:"));
    assert!(lines[1].starts_with("009000  EA"));
}

#[test]
fn long_data_continues_on_further_rows() {
    let assembly = build(".org $8000\n .db 1,2,3,4,5,6,7,8,9,10\n");
    let text = listing(&assembly);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].starts_with("008000  01 02 03 04 05 06 07 08  "));
    assert_eq!(lines[1], "008008  09 0A");
}

#[test]
fn symbol_files() {
    let assembly = build(
        ".org $018000\nconst = 5\nreset: nop\n@loop: bra @loop\nlater: rts\n.macro m\n@x: nop\n.endm\n m\n",
    );
    let labels = labels_of(&assembly);
    let names: Vec<&str> = labels.iter().map(|(n, _)| n.as_str()).collect();
    // Constants and macro-internal names are left out; locals are scoped by their label.
    assert_eq!(names, ["reset", "reset@loop", "later"]);
    let mut out = Vec::new();
    Bsnes.write(&labels, &mut out).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "[labels]\n01:8000 reset\n01:8001 reset@loop\n01:8003 later\n"
    );
    let mut out = Vec::new();
    Plain.write(&labels, &mut out).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "reset = $018000\nreset@loop = $018001\nlater = $018003\n"
    );
    assert_eq!((Bsnes.name(), Bsnes.extension()), ("bsnes", "sym"));
    assert_eq!((Plain.name(), Plain.extension()), ("plain", "inc"));
}
