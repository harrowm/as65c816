//! asar's text is rewritten before it is parsed (defines are substituted, macros expanded). A
//! message about it points at the line the user wrote, not at the rewritten text.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::report::{render, render_snippet};
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

fn first_error(source: &str) -> (String, String) {
    let mut loader = MemoryLoader::new();
    loader.insert("t.asm", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Asar;
    options.inputs.rom = Some(vec![0; 0x8000]);
    let assembly = assemble("t.asm", &loader, &mut sink, &options);
    let diagnostic = sink
        .iter()
        .find(|d| d.severity == Severity::Error)
        .expect("an error");
    (
        render(diagnostic, &assembly.files),
        render_snippet(diagnostic, &assembly.files, false),
    )
}

#[test]
fn an_error_in_a_line_with_a_define_shows_the_line_as_written() {
    let (line, snippet) = first_error("lorom\norg $008000\n!target = nowhere\n  jmp !target\n");
    assert!(line.starts_with("t.asm:4:1: "), "{line}");
    assert!(snippet.contains("jmp !target"), "{snippet}");
    assert!(!snippet.contains("jmp nowhere"), "{snippet}");
    assert!(snippet.contains("t.asm:4:1"), "{snippet}");
}

#[test]
fn an_error_in_a_macro_call_shows_the_file_and_line_of_the_call() {
    let (line, _) = first_error("lorom\norg $008000\nmacro go()\n  jmp missing\nendmacro\n%go()\n");
    assert!(line.starts_with("t.asm:"), "{line}");
    assert!(!line.contains("::"), "{line}");
}

#[test]
fn a_line_that_was_not_rewritten_keeps_its_column() {
    let (line, _) = first_error("lorom\norg $008000\n  jmp missing\n");
    assert!(line.starts_with("t.asm:3:3: "), "{line}"); // the statement, after its indent
}
