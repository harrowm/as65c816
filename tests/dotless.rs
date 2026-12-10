//! The dotless dialect (the default): directives, functions and operators without their leading
//! dot, and `r#name` for a reserved word used as a name.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn build(source: &str, dotless: bool) -> (Vec<u8>, Vec<String>) {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dotless = dotless;
    let assembly = assemble("main.s", &loader, &mut sink, &options);
    let mut out = Vec::new();
    if assembly.succeeded() {
        RawBinary { fill: 0 }
            .write(&assembly.image, &mut out)
            .unwrap();
    }
    let errors = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    (out, errors)
}

fn bytes(source: &str) -> Vec<u8> {
    let (out, errors) = build(source, true);
    assert!(errors.is_empty(), "{errors:?}");
    out
}

#[test]
fn a_program_without_dots_is_the_program_with_them() {
    let plain = "macro twice v\n  byte v, v\nendmacro\nrepeat 2, i\n  twice i + 1\nendrepeat\nif 1 and not 0\n  word strlen(\"abc\")\nelse\n  byte 9\nendif\n";
    let dotted = ".macro twice v\n  .byte v, v\n.endmacro\n.repeat 2, i\n  twice i + 1\n.endrepeat\n.if 1 .and .not 0\n  .word .strlen(\"abc\")\n.else\n  .byte 9\n.endif\n";
    assert_eq!(bytes(plain), [1, 1, 2, 2, 3, 0]);
    assert_eq!(build(dotted, false).0, bytes(plain));
    // Both spellings work with the dialect on.
    assert_eq!(bytes(dotted), bytes(plain));
}

#[test]
fn names_that_look_like_keywords_are_still_names() {
    // In no keyword position: these are labels, assignments and operands.
    assert_eq!(
        bytes("size = 3\ndata: byte size\n  jmp data\n  lda #size\n"),
        [3, 0x4c, 0, 0, 0xa9, 3]
    );
}

#[test]
fn a_reserved_word_as_a_name_takes_the_escape() {
    // Without it `fill` is the directive; with `r#` it is the macro of that name.
    assert_eq!(
        bytes("macro r#fill a\n  byte a + 1\nendmacro\n  r#fill 4\n"),
        [5]
    );
    assert_eq!(bytes("r#word = 7\n  byte r#word\n"), [7]);
}

#[test]
fn the_dialect_can_be_turned_off() {
    // Without the dialect `byte` is just a name, so this is not a program.
    let (_, errors) = build("  byte 1\n", false);
    assert!(!errors.is_empty());
}

#[test]
fn members_in_structs_and_set() {
    assert_eq!(
        bytes("struct P\npx word\npy byte\nendstruct\nn set 2\nbyte sizeof(P), n\n"),
        [3, 2]
    );
}

#[test]
fn instructions_with_a_keywords_name_are_still_instructions() {
    // `and` is the instruction at the start of a statement, and an operator inside one.
    assert_eq!(bytes("  and #1 and 3\n"), [0x29, 1]);
}

#[test]
fn a_directive_without_its_dot_says_how_to_fix_it() {
    let (_, errors) = build("  byte 1\n", false);
    assert!(
        errors
            .iter()
            .any(|e| e.contains("write `.byte`") && e.contains("--no-dotless")),
        "{errors:?}"
    );
}
