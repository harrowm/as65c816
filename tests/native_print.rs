//! Native `.print` and `.warn`: the same messages asar's `print` and `warn` give, in native syntax.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

/// The notes and warnings an assembly gives, as `(severity, text)`.
fn messages(source: &str) -> Vec<(Severity, String)> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.rom_directives = true;
    assemble("t.s", &loader, &mut sink, &options);
    sink.iter()
        .filter(|d| matches!(d.severity, Severity::Note | Severity::Warning))
        .map(|d| (d.severity, d.message.clone()))
        .collect()
}

#[test]
fn print_is_a_note_with_strings_and_numbers() {
    let m = messages(".print \"sum \", 3+4, \" done\"\n nop\n");
    assert_eq!(m, [(Severity::Note, "sum 7 done".to_string())]);
}

#[test]
fn warn_is_a_warning_and_a_label_is_its_address() {
    let m = messages(".org $8000\n nop\nhere: nop\n.warn \"at \", here\n");
    assert_eq!(m, [(Severity::Warning, "at 32769".to_string())]);
}

#[test]
fn the_message_is_given_once_not_once_a_pass() {
    // A forward reference makes the assembler run more than one pass.
    let m = messages(".print \"x=\", later\n jmp later\nlater: nop\n");
    assert_eq!(m.len(), 1, "{m:?}");
}

#[test]
fn a_message_that_cannot_be_read_is_an_error() {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", b".print \"unclosed\n");
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.rom_directives = true;
    assemble("t.s", &loader, &mut sink, &options);
    assert!(sink.iter().any(|d| d.severity == Severity::Error));
}

/// The errors an assembly gives, as text.
fn errors(source: &str) -> Vec<String> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    assemble("t.s", &loader, &mut sink, &Options::default());
    sink.iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect()
}

#[test]
fn a_name_that_is_not_defined_is_not_defined_in_native_syntax() {
    // (Only asar has text defines, so `defined()` of an unknown name is false.)
    let found = errors(" .if defined(nothing)\n .error \"wrong\"\n .endif\n");
    assert!(found.is_empty(), "{found:?}");
}
