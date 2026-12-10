//! W0043 (a name nothing uses) and W0044 (a variable that is only written to).

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn warnings(source: &str, all: bool) -> Vec<(&'static str, String)> {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.checks.warn_unused = all;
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

fn assumption_warnings(source: &str) -> Vec<String> {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    assemble("main.s", &loader, &mut sink, &Options::default());
    sink.iter()
        .filter(|d| d.code == "W0045")
        .map(|d| d.message.clone())
        .collect()
}

#[test]
fn tcd_that_disagrees_with_assume_dp_is_reported() {
    let src = format!("{HEAD}.assume dp, $4300\n rep #$20\n lda #$4200\n tcd\n rts\n");
    let found = assumption_warnings(&src);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("$4200") && found[0].contains("$4300"),
        "{found:?}"
    );
}

#[test]
fn tcd_that_agrees_with_assume_dp_is_quiet() {
    let src = format!("{HEAD}.assume dp, $4300\n rep #$20\n lda #$4300\n tcd\n rts\n");
    assert!(assumption_warnings(&src).is_empty());
    // And a value that is not known stays quiet too.
    let src = format!("{HEAD}.assume dp, $4300\n rep #$20\n lda $10\n tcd\n rts\n");
    assert!(assumption_warnings(&src).is_empty());
}

#[test]
fn plb_that_disagrees_with_assume_dbr_is_reported() {
    let src = format!("{HEAD}.assume dbr, $80\n sep #$20\n lda #$7E\n pha\n plb\n rts\n");
    let found = assumption_warnings(&src);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("$7E") && found[0].contains("$80"),
        "{found:?}"
    );
    let ok = src.replace("#$7E", "#$80");
    assert!(assumption_warnings(&ok).is_empty());
}

#[test]
fn a_label_forgets_what_the_accumulator_held() {
    let src = format!("{HEAD}.assume dp, $4300\n rep #$20\n lda #$4200\nagain:\n tcd\n rts\n");
    assert!(assumption_warnings(&src).is_empty());
}
