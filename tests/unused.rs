//! W0043 (a name nothing uses) and W0044 (a variable that is only written to).

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn warnings(source: &str, all: bool) -> Vec<(&'static str, String)> {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.warn_unused = all;
    assemble("main.s", &loader, &mut sink, &options);
    sink.iter()
        .filter(|d| d.severity == Severity::Warning && matches!(d.code, "W0043" | "W0044"))
        .map(|d| (d.code, d.message.clone()))
        .collect()
}

const HEAD: &str = ".setcpu \"65816\"\n";

#[test]
fn an_unused_local_label_is_reported_by_default() {
    let src = format!("{HEAD}start:\n lda #1\n@dead: rts\n");
    let found = warnings(&src, false);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "W0043");
    assert!(found[0].1.contains("@dead"), "{found:?}");
}

#[test]
fn a_used_local_label_is_quiet() {
    let src = format!("{HEAD}start:\n@loop: dex\n bne @loop\n rts\n");
    assert!(warnings(&src, true).is_empty());
}

#[test]
fn ordinary_labels_are_checked_only_when_asked() {
    let src = format!("{HEAD}start:\n rts\nhelper:\n rts\n");
    assert!(warnings(&src, false).is_empty());
    let found = warnings(&src, true);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("helper"));
}

#[test]
fn the_first_label_and_exports_are_entry_points() {
    let src = format!("{HEAD}.export api\nstart:\n rts\napi:\n rts\n");
    assert!(warnings(&src, true).is_empty());
}

#[test]
fn every_kind_of_mention_is_a_use() {
    let src = format!(
        "{HEAD}start:\n lda Buf+2\n lda #<Tab\n .word Ptr\n .assert cycles(Rt) > 0\n rts\n\
         Buf: .res 4\nTab: .byte 1\nPtr: .word 0\nRt:\n rts\n"
    );
    assert!(
        warnings(&src, true).is_empty(),
        "{:?}",
        warnings(&src, true)
    );
}

#[test]
fn a_variable_only_stored_to_is_write_only() {
    let src = format!(
        "{HEAD}start:\n lda #1\n sta Flag\n stz Other\n lda Other\n rts\nFlag: .res 2\nOther: .res 2\n"
    );
    let found = warnings(&src, true);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "W0044");
    assert!(found[0].1.contains("Flag"));
    assert!(warnings(&src, false).is_empty());
}

#[test]
fn taking_the_address_of_a_variable_makes_it_used() {
    let src = format!("{HEAD}start:\n sta Flag\n ldx #Flag\n rts\nFlag: .res 2\n");
    assert!(warnings(&src, true).is_empty());
}
