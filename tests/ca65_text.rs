//! ca65's text-level language: `.define` with parameters, pseudo-functions, keyword operators,
//! `.exitmacro`, and macro arguments in braces.

use as65c816::diag::Diagnostics;
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn build(source: &str) -> (Vec<u8>, Vec<&'static str>) {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("main.s", &loader, &mut sink, &Options::default());
    let mut out = Vec::new();
    if assembly.succeeded() {
        RawBinary { fill: 0 }
            .write(&assembly.image, &mut out)
            .unwrap();
    }
    let codes = sink
        .iter()
        .filter(|d| d.severity == as65c816::diag::Severity::Error)
        .map(|d| d.code)
        .collect();
    (out, codes)
}

fn bytes(source: &str) -> Vec<u8> {
    let (out, codes) = build(source);
    assert!(codes.is_empty(), "{codes:?}");
    out
}

fn codes(source: &str) -> Vec<&'static str> {
    build(source).1
}

#[test]
fn define_with_parameters() {
    assert_eq!(
        bytes(".define add(a, b) ((a)+(b))\n .db add(1, 2), add 3, 4"),
        [3, 7]
    );
    // Undefining ends it.
    assert_eq!(codes(".define x 1\n.undef x\n .db x\n"), ["E0011"]);
}

#[test]
fn defines_that_use_each_other_and_themselves() {
    assert_eq!(bytes(".define a b\n.define b 7\n .db a"), [7]);
    assert_eq!(codes(".define a a\n .db a\n"), ["E0003"]);
}

#[test]
fn keyword_operators() {
    assert_eq!(
        bytes(".if 1 .and (2 .shl 1) = 4\n .db 1\n.else\n .db 2\n.endif"),
        [1]
    );
    assert_eq!(bytes(".if .not 0\n .db 1\n.endif"), [1]);
    assert_eq!(bytes(" .db 6 .bitand 3, 6 .bitor 1, 7 .mod 4"), [2, 7, 3]);
}

#[test]
fn string_and_token_functions() {
    assert_eq!(
        bytes("x1 = 5\n .db .ident(.concat(\"x\", .string(1)))"),
        [5]
    );
    assert_eq!(
        bytes(".define n .ident(.sprintf(\"v%02d\", 7))\nv07 = 9\n .db n"),
        [9]
    );
    assert_eq!(bytes(" .db .tcount({a, b, c}), .strlen(\"four\")"), [5, 4]);
    assert_eq!(
        bytes(" .db .xmatch({hi:x}, {hi:x}), .xmatch({a}, {x})"),
        [1, 0]
    );
    assert_eq!(
        bytes(" .db .match({1}, {2}), .blank({}), .blank({x})"),
        [1, 1, 0]
    );
    assert_eq!(
        bytes("q = 3\n .db .defined(q), .defined(nothere), .const(q+1)"),
        [1, 0, 1]
    );
    assert_eq!(
        bytes(" .dw .loword($123456), .hiword($123456)\n .db .lobyte($1234)"),
        [0x56, 0x34, 0x12, 0x00, 0x34]
    );
}

#[test]
fn conditionals_on_blankness_and_constness() {
    assert_eq!(
        bytes(".ifblank\n .db 1\n.endif\n.ifnblank 3\n .db 2\n.endif"),
        [1, 2]
    );
    assert_eq!(
        bytes(".ifconst 4+4\n .db 1\n.endif\n.ifconst nope\n .db 2\n.endif"),
        [1]
    );
}

#[test]
fn macros_take_braced_arguments_and_fewer_arguments() {
    assert_eq!(
        bytes(
            ".macro m a, b\n.ifblank b\n .db a\n.else\n .db a, b\n.endif\n.endmacro\n m {1}\n m {2}, 3\n"
        ),
        [1, 2, 3]
    );
    assert_eq!(
        bytes(
            ".macro cnt x\n.if .tcount({x}) = 3\n .db 1\n.else\n .db 0\n.endif\n.endmac\n cnt {hi:x}\n cnt {a}\n"
        ),
        [1, 0]
    );
}

#[test]
fn exitmacro_stops_the_expansion() {
    assert_eq!(
        bytes(".macro m a\n .db 1\n.if a\n.exitmacro\n.endif\n .db 2\n.endmacro\n m 0\n m 1\n"),
        [1, 2, 1]
    );
}

#[test]
fn global_scope_prefix_is_ignored() {
    assert_eq!(
        bytes("::k = 4\n .db ::k\n.ifndef ::z\n .db 1\n.endif"),
        [4, 1]
    );
}

#[test]
fn repeat_with_a_counter() {
    assert_eq!(bytes(".repeat 3, i\n .db i\n.endrepeat"), [0, 1, 2]);
}

#[test]
fn unnamed_labels() {
    // `:+` is the next `:`, `:-` the last, and `:++` the one after the next.
    assert_eq!(
        bytes(" bra :+\n nop\n: bra :++\n nop\n: nop\n: bra :-\n"),
        [0x80, 0x01, 0xEA, 0x80, 0x02, 0xEA, 0xEA, 0x80, 0xFE]
    );
}

#[test]
fn operators_have_ca65_precedence() {
    // Shifts, `&` and `*` bind tighter than `+`, `-` and `|`; comparisons are looser still.
    assert_eq!(bytes(" .db 1 << 2 + 1, 6 & 3 | 8, 2 + 3 * 4"), [5, 10, 14]);
    assert_eq!(bytes(" .db 1 + 1 = 2"), [1]);
}
