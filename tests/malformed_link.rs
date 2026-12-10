//! Bad input to the linker and the other CPUs: errors with messages, never a panic.
//! (asar, ca65 and WLA-DX text is in `malformed.rs` and `wla_errors.rs`.)

use as65c816::arch::Arch;
use as65c816::diag::{Diagnostics, Severity};
use as65c816::layout::{Area, Layout};
use as65c816::object::Object;
use as65c816::omf::{OmfOptions, link_omf};
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

fn object(source: &str) -> Object {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Ca65;
    options.linking.object = true;
    let assembly = assemble("t.s", &loader, &mut sink, &options);
    assert!(
        assembly.succeeded(),
        "{:?}",
        sink.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    assembly.object.expect("an object")
}

fn layout() -> Layout {
    Layout {
        areas: vec![Area {
            name: "ROM".into(),
            start: 0x8000,
            size: 0x100,
            fill: false,
            define: false,
        }],
        segments: vec![("CODE".into(), "ROM".into())],
        ..Layout::default()
    }
}

#[test]
fn object_files_that_are_cut_short_or_damaged_are_errors_not_panics() {
    let good = object(".export a\n.segment \"CODE\"\na: .byte 1, 2\n  lda a\n").to_bytes();
    assert!(Object::from_bytes(&good).is_ok());
    // Every prefix of a good file.
    for n in 0..good.len() {
        assert!(
            Object::from_bytes(&good[..n]).is_err(),
            "prefix of {n} bytes was accepted"
        );
    }
    // One byte changed, at every place and to a few values (it may still be a valid object; it
    // must not panic or run away).
    for i in 0..good.len() {
        for v in [0u8, 0x7F, 0xFF] {
            let mut bad = good.clone();
            bad[i] = v;
            let _ = Object::from_bytes(&bad);
        }
    }
    assert!(Object::from_bytes(b"").is_err());
    assert!(Object::from_bytes(b"not an object").is_err());
}

#[test]
fn linking_wrong_objects_says_why() {
    let layout = layout();
    let twice = object(".export a\n.segment \"CODE\"\na: nop\n");
    let err = as65c816::link::link(&[twice.clone(), twice], &layout).unwrap_err();
    assert!(err.iter().any(|e| e.contains("a")), "{err:?}");

    let needs = object(".import missing\n.segment \"CODE\"\n  jmp missing\n");
    let err = as65c816::link::link(&[needs], &layout).unwrap_err();
    assert!(err.iter().any(|e| e.contains("missing")), "{err:?}");

    let elsewhere = object(".segment \"NOWHERE\"\n  nop\n");
    let err = as65c816::link::link(&[elsewhere], &layout).unwrap_err();
    assert!(err.iter().any(|e| e.contains("NOWHERE")), "{err:?}");

    let big = object(".segment \"CODE\"\n.res 512\n");
    assert!(as65c816::link::link(&[big], &layout).is_err());
}

#[test]
fn omf_refuses_what_it_cannot_make() {
    let none: Vec<Object> = Vec::new();
    let r = link_omf(&none, &OmfOptions::default());
    assert_eq!(
        r,
        Err(vec!["there are no object files to link".to_string()])
    );
    let needs = object(".import missing\n.segment \"CODE\"\n  jmp missing\n");
    let err = link_omf(&[needs], &OmfOptions::default()).unwrap_err();
    assert!(err.iter().any(|e| e.contains("missing")), "{err:?}");
}

fn errors(arch: Arch, source: &str) -> Vec<String> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Asar;
    options.language.arch = arch;
    options.inputs.rom = Some(vec![0u8; 0x8000]);
    assemble("t.s", &loader, &mut sink, &options);
    sink.iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect()
}

fn refused(arch: Arch, body: &str, says: &str) {
    let found = errors(arch, &format!("lorom\norg $8000\n{body}\n"));
    assert!(
        found.iter().any(|e| e.contains(says)),
        "{body:?}: wanted `{says}`, got {found:?}"
    );
}

#[test]
fn malformed_spc700_is_refused() {
    for (body, says) in [
        ("mov a,", "is not an instruction"),
        ("mov a,#", "not an expression"),
        ("mov", "is not an instruction"),
        ("mov a,(x", "not an expression"),
        ("bbs $10", "is not an instruction"),
        ("call", "is not an instruction"),
        ("nosuch a", "is not an instruction"),
        ("bra nowhere", "undefined symbol"),
        ("mov a,x+", "not an expression"),
        ("movw ya,#1", "only allowed in an instruction"),
    ] {
        refused(Arch::Spc700, body, says);
    }
}

#[test]
fn malformed_super_fx_is_refused() {
    for (body, says) in [
        ("ibt r0,", "is not an instruction"),
        ("ibt r16,#1", "is not an instruction"),
        ("iwt r0,#", "needs a number"),
        ("ibt r0,#", "needs a number"),
        ("nosuch", "is not an instruction"),
        ("bra nowhere", "undefined symbol"),
        ("lms r0,($1)", "must be even"),
        ("move r0", "is not an instruction"),
        ("from", "is not an instruction"),
        ("sms (1),r0", "must be even"),
    ] {
        refused(Arch::SuperFx, body, says);
    }
}

#[test]
fn an_spc700_immediate_too_big_for_a_byte_is_a_warning_as_in_asar() {
    // (Real asar assembles `mov a,#$100` as `E8 00` with a warning, so this is not an error.)
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", b"lorom\norg $8000\narch spc700\nmov a,#$100\n");
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Asar;
    options.inputs.rom = Some(vec![0u8; 0x8000]);
    let assembly = assemble("t.s", &loader, &mut sink, &options);
    assert!(assembly.succeeded());
    assert!(
        sink.iter()
            .any(|d| d.severity == Severity::Warning && d.message.contains("does not fit"))
    );
}
