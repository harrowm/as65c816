//! Merlin 32: files that include each other, and lines the converter cannot read.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

fn build(files: &[(&str, &str)]) -> (Vec<u8>, Vec<String>) {
    let mut loader = MemoryLoader::new();
    for (name, text) in files {
        loader.insert(*name, text.as_bytes());
    }
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Merlin;
    let out = assemble("t.s", &loader, &mut sink, &options);
    let errors = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    let mut bytes = Vec::new();
    RawBinary { fill: 0 }.write(&out.image, &mut bytes).unwrap();
    (bytes, errors)
}

#[test]
fn put_and_use_read_a_file_with_s_added() {
    // From the real merlin32: both read `inc.s`, and the lines of the file are in the program.
    let (bytes, errors) = build(&[
        ("t.s", " ORG $8000\n PUT inc\n USE inc.s\n DB 1\n"),
        ("inc.s", " DB 7\n"),
    ]);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(bytes, [7, 7, 1]);
}

#[test]
fn a_line_that_cannot_be_read_is_an_error_naming_it() {
    for (line, shown) in [
        (" LDA #", "LDA #"),
        (" DB 1+", "1+"),
        (" ORG 1+", "1+"),
        (" LDA (", "LDA ("),
        (" ASC", "ASC"),
    ] {
        let (_, errors) = build(&[("t.s", &format!(" ORG $8000\n{line}\n"))]);
        assert!(
            errors
                .iter()
                .any(|e| e.contains("Merlin: cannot read") && e.contains(shown)),
            "{line:?}: {errors:?}"
        );
    }
}

#[test]
fn an_unknown_name_is_a_macro_call_and_so_an_undefined_macro() {
    let (_, errors) = build(&[("t.s", " ORG $8000\n FOO 1;2\n")]);
    assert!(!errors.is_empty());
}
