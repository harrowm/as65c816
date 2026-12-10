//! Segments and memory layouts.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::layout::{Area, Layout};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Assembly, Options, assemble};

fn layout(areas: &[(&str, u32, u32)], segments: &[(&str, &str)]) -> Layout {
    Layout {
        areas: areas
            .iter()
            .map(|(n, start, size)| Area {
                name: n.to_string(),
                start: *start,
                size: *size,
                fill: false,
                define: false,
            })
            .collect(),
        segments: segments
            .iter()
            .map(|(s, a)| (s.to_string(), a.to_string()))
            .collect(),
        placements: Default::default(),
        ..Default::default()
    }
}

fn run(source: &str, layout: Option<Layout>) -> (Assembly, Vec<(&'static str, String)>) {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.linking.layout = layout;
    let assembly = assemble("main.s", &loader, &mut sink, &options);
    let errors = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.code, d.message.clone()))
        .collect();
    (assembly, errors)
}

fn bytes(assembly: &Assembly) -> Vec<u8> {
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    out
}

fn rom() -> Layout {
    layout(
        &[("ROM", 0x8000, 0x100)],
        &[("CODE", "ROM"), ("DATA", "ROM")],
    )
}

#[test]
fn segments_are_placed_one_after_another_in_their_area() {
    let source = ".segment \"CODE\"\nstart: lda msg\n rts\n.segment \"DATA\"\nmsg: .db 1,2,3\n";
    let (assembly, errors) = run(source, Some(rom()));
    assert!(errors.is_empty(), "{errors:?}");
    // lda $8004 (absolute), rts, then the data right after.
    assert_eq!(bytes(&assembly), [0xAD, 0x04, 0x80, 0x60, 1, 2, 3]);
    assert_eq!(assembly.symbols["start"], 0x8000);
    assert_eq!(assembly.symbols["msg"], 0x8004);
}

#[test]
fn a_segment_can_be_left_and_returned_to() {
    let source =
        ".segment CODE\n nop\n.segment DATA\n.db 9\n.segment CODE\n rts\n.segment DATA\n.db 8\n";
    let (assembly, errors) = run(source, Some(rom()));
    assert!(errors.is_empty(), "{errors:?}");
    // CODE is nop, rts (2 bytes); DATA follows: 9, 8.
    assert_eq!(bytes(&assembly), [0xEA, 0x60, 9, 8]);
}

#[test]
fn areas_are_independent_and_the_gap_is_filled() {
    let l = layout(
        &[("ROM", 0x8000, 0x10), ("RAM", 0x8010, 0x10)],
        &[("CODE", "ROM"), ("DATA", "RAM")],
    );
    let (assembly, errors) = run(".segment CODE\n nop\n.segment DATA\n .db 7\n", Some(l));
    assert!(errors.is_empty(), "{errors:?}");
    let out = bytes(&assembly);
    assert_eq!(out.len(), 0x11);
    assert_eq!((out[0], out[0x10]), (0xEA, 7));
}

#[test]
fn sizes_and_bases_settle_together() {
    // DATA follows CODE. CODE's size decides where `data` is; where `data` is decides whether
    // `lda data` is a 2-byte direct-page or a 3-byte absolute instruction.
    let l = layout(&[("ROM", 0xF0, 0x200)], &[("CODE", "ROM"), ("DATA", "ROM")]);
    let source = ".segment CODE\n .ds 14\n lda data\n.segment DATA\ndata: .db 1\n";
    let (assembly, errors) = run(source, Some(l));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(assembly.symbols["data"], 0xF0 + 14 + 3);
    let out = bytes(&assembly);
    assert_eq!(&out[14..17], &[0xAD, 0x01, 0x01]);
}

#[test]
fn code_before_any_segment_still_uses_org() {
    let (assembly, errors) = run(".org $2000\n nop\n", Some(rom()));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(assembly.image.start(), Some(0x2000));
}

#[test]
fn segment_errors() {
    let code = |source: &str, l: Option<Layout>| -> Vec<&'static str> {
        run(source, l).1.iter().map(|e| e.0).collect()
    };
    // With no layout at all, a segment is placed by its own `.org` (see tests/compat.rs); but once
    // there is a layout, a segment missing from it is an error.
    assert!(code(".segment CODE\n nop\n", None).is_empty());
    assert_eq!(code(".segment NOPE\n nop\n", Some(rom())), ["E0020"]);
    assert_eq!(code(".segment CODE\n.org $9000\n", Some(rom())), ["E0021"]);
    assert_eq!(code(".segment CODE\n.ds $101\n", Some(rom())), ["E0022"]);
    let bad = layout(&[("ROM", 0, 16)], &[("CODE", "NOWHERE")]);
    assert_eq!(code(".segment CODE\n nop\n", Some(bad)), ["E0022", "E0020"]);
    assert_eq!(code(".segment\n", Some(rom())), ["E0003"]);
    assert_eq!(code(".segment 5\n", Some(rom())), ["E0003"]);
}

#[test]
fn an_overflow_names_the_area_and_the_amount() {
    let (_, errors) = run(".segment CODE\n.ds $108\n", Some(rom()));
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0].1.contains("area `ROM`") && errors[0].1.contains("over by 8"),
        "{errors:?}"
    );
}
