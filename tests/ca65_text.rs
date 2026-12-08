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

#[test]
fn more_keyword_operators() {
    // (`.and` and `.or` are the boolean operators; `.bitand` and `.bitor` work on the bits.)
    assert_eq!(
        bytes(" .db 6 .bitxor 3, (.bitnot 0) .and $FF, 8 .shr 2, 1 .or 0\n"),
        [5, 1, 2, 1]
    );
}

#[test]
fn c_comments_are_removed_but_not_inside_strings_or_after_semicolons() {
    assert_eq!(
        bytes(
            " .db 1 /* two\n lines */\n .db 2 ; /* not a comment start\n .db 3\n .byte \"a/*b\"\n"
        ),
        [1, 2, 3, b'a', b'/', b'*', b'b']
    );
}

#[test]
fn sprintf_formats() {
    let text = |format: &str, arg: &str| {
        build(&format!(".define s .sprintf({format}, {arg})\n .byte s\n"))
    };
    assert_eq!(text("\"%x\"", "255").0, b"ff");
    assert_eq!(text("\"%X\"", "255").0, b"FF");
    assert_eq!(text("\"%5d|\"", "42").0, b"   42|");
    assert_eq!(text("\"%-5d|\"", "42").0, b"42   |");
    assert_eq!(text("\"%05d\"", "42").0, b"00042");
    assert_eq!(text("\"%c\"", "65").0, b"A");
    assert_eq!(text("\"%s\"", "\"hi\"").0, b"hi");
    for (format, arg) in [
        ("%s", "3"),
        ("%d", "\"x\""),
        ("%q", "1"),
        ("%", "1"),
        ("none", "1"),
    ] {
        assert!(
            !text(&format!("\"{format}\""), arg).1.is_empty(),
            "{format}"
        );
    }
}

#[test]
fn string_escapes_and_functions_on_token_lists() {
    assert_eq!(bytes(" .byte \"a\\tb\"\n"), [b'a', 9, b'b']);
    assert_eq!(bytes(" .db .tcount({}), .tcount({a})\n"), [0, 1]);
    // .left and .right take tokens from the ends, .mid from the middle (commas count as tokens).
    assert_eq!(
        bytes("ab = 1\ncd = 2\n .db .left(1, {ab}), .right(1, {cd})\n"),
        [1, 2]
    );
    assert_eq!(bytes(" .db .mid(1, 1, {5 6 7})\n"), [6]);
    assert_eq!(
        bytes(" .db .bankbyte($123456), .hibyte($1234)\n"),
        [0x12, 0x12]
    );
    for bad in [
        " .db .left(-1, {a})\n",
        " .db .mid(-1, 1, {a})\n",
        " .db .mid(1, -1, {a})\n",
    ] {
        assert!(!codes(bad).is_empty(), "{bad}");
    }
}

#[test]
fn function_errors() {
    for bad in [
        " .db .strlen(1, 2)\n",
        " .db .strlen(5)\n",
        " .db .concat(1)\n",
        " .db .sprintf(5)\n",
        " .db .ident(\"\")\n",
        " .db .nonsense(1)\n",
        ".define f(a, b) a\n .db f(1)\n",
        ".define f(a) a\n .db f(1, 2, 3)\n",
        ".define f(a, b) a\n .db f\n",
        ".define f(a\n",
        " .db .const(\n",
    ] {
        assert!(!codes(bad).is_empty(), "{bad}");
    }
    assert_eq!(bytes(".define f() 1\n .db f\n"), [1]);
}

#[test]
fn defines_inside_function_arguments_and_directives() {
    assert_eq!(
        bytes(".define name x1\nx1 = 4\n .db .ident(.concat(\"x\", .string(1)))\n .db name\n"),
        [4, 4]
    );
    assert_eq!(bytes(".define two 2\n.ifndef three\n .db 2\n.endif\n"), [2]);
    assert_eq!(
        bytes(".define sz 3\n.macro m a\n .db a, sz\n.endmac\nlabel: m 7\n"),
        [7, 3]
    );
}

#[test]
fn unnamed_label_syntax_is_not_confused_with_address_size_prefixes() {
    // `z:-x+$12` is `z:` (direct page) and the expression `-x+$12`.
    assert_eq!(bytes("x = $10\n lda z:-x+$12\n"), [0xA5, 0x02]);
}

#[test]
fn auto_import_makes_unknown_names_imports_in_object_mode() {
    let mut loader = MemoryLoader::new();
    loader.insert(
        "main.s",
        " lda outside\n lda mine\nmine: nop\n asl a\n".as_bytes(),
    );
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.object = true;
    options.auto_import = true;
    let assembly = assemble("main.s", &loader, &mut sink, &options);
    assert!(assembly.succeeded());
    let object = assembly.object.expect("an object");
    let names: Vec<&str> = object.imports.iter().map(|i| i.name.as_str()).collect();
    // Only `outside`: `mine` is defined here and `a` is a register.
    assert_eq!(names, ["outside"]);
}

#[test]
fn local_labels_passed_to_a_macro_belong_to_the_caller() {
    // `@top` is the caller's, so the macro's `bra @top` reaches it; the macro's own `@skip` is not.
    assert_eq!(
        bytes(
            ".macro again target\n bra target\n bra @skip\n@skip: nop\n.endmacro\n\
             start:\n@top: nop\n again @top\n again @top\n"
        ),
        [
            0xEA, 0x80, 0xFD, 0x80, 0x00, 0xEA, 0x80, 0xF8, 0x80, 0x00, 0xEA
        ]
    );
}

#[test]
fn text_level_mistakes() {
    assert!(!codes(".define\n").is_empty());
    assert!(!codes(".macro m\n nop\n").is_empty());
    assert!(!codes(".undef\n").is_empty());
}
