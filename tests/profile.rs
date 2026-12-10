//! The back end's switches (`dialects::Profile`): a dialect gives a set, `Options::profile`
//! replaces it, and each switch changes one behaviour.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

fn run(source: &str, options: &Options) -> (Vec<u8>, Vec<String>) {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("t.s", &loader, &mut sink, options);
    let errors = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    let mut out = Vec::new();
    if assembly.succeeded() {
        RawBinary { fill: 0 }
            .write(&assembly.image, &mut out)
            .unwrap();
    }
    (out, errors)
}

#[test]
fn a_dialect_gives_a_profile_and_options_can_replace_it() {
    let native = Dialect::Native.profile();
    let asar = Dialect::Asar.profile();
    assert_ne!(native, asar);
    assert!(
        native.sizing.track_widths
            && !native.placement.patch_rom
            && native.placement.default_origin == 0
    );
    assert!(
        asar.sizing.size_by_spelling
            && asar.placement.patch_rom
            && asar.placement.default_origin == 0x8000
    );
    let mut options = Options::default();
    assert_eq!(options.profile(), native);
    let mut changed = native;
    changed.placement.default_origin = 0x1234;
    options.language.profile = Some(changed);
    assert_eq!(options.profile(), changed);
}

#[test]
fn the_oversize_switch_decides_between_an_error_and_the_low_bytes() {
    // (A value too big for the field of an instruction of another CPU.)
    let mut options = Options::default();
    let (_, errors) = run(".arch spc700\n mov a,#$1234\n", &options);
    assert!(
        errors.iter().any(|m| m.contains("does not fit")),
        "{errors:?}"
    );
    let mut profile = Dialect::Native.profile();
    profile.sizing.oversize_is_error = false;
    options.language.profile = Some(profile);
    let (out, errors) = run(".arch spc700\n mov a,#$1234\n", &options);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(out, [0xE8, 0x34]);
}

#[test]
fn the_size_by_spelling_switch_makes_an_immediate_as_wide_as_it_is_written() {
    let mut options = Options::default();
    // Native: the accumulator is 8 bits here, so `#$1234` does not fit.
    let (_, errors) = run(" lda #$1234\n", &options);
    assert!(!errors.is_empty());
    let mut profile = Dialect::Native.profile();
    profile.sizing.size_by_spelling = true;
    options.language.profile = Some(profile);
    let (out, errors) = run(" lda #$1234\n", &options);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(out, [0xA9, 0x34, 0x12]);
}

#[test]
fn the_default_origin_switch_moves_where_code_starts() {
    let mut options = Options::default();
    let mut profile = Dialect::Native.profile();
    profile.placement.default_origin = 0x8000;
    options.language.profile = Some(profile);
    let (out, errors) = run("start: jmp start\n", &options);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(out, [0x4C, 0x00, 0x80]);
}

#[test]
fn linear_widths_follow_rep_and_sep_in_the_order_written() {
    // `bra` skips the `rep`: by the flow of the program A is 8 bits at `lda`; read in the order
    // written it is 16.
    let source = ".p816\n.org $8000\n  sep #$20\n  bra over\n  rep #$20\nover:\n  lda #1\n";
    let flow = Options::default();
    let (bytes, errors) = run(source, &flow);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(&bytes[bytes.len() - 2..], &[0xA9, 0x01]);

    let mut linear = Options::default();
    let mut profile = linear.language.dialect.profile();
    profile.sizing.linear_widths = true;
    linear.language.profile = Some(profile);
    let (bytes, errors) = run(source, &linear);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(&bytes[bytes.len() - 3..], &[0xA9, 0x01, 0x00]);
    assert!(Dialect::Wla.profile().sizing.linear_widths);
    assert!(!Dialect::Native.profile().sizing.linear_widths);
}
