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
    options.linking.object = true;
    options.linking.auto_import = true;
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

#[test]
fn scopes_and_procs_qualify_the_names_inside_them() {
    let out = bytes(
        &[
            "VAL = 1",
            ".scope Outer",
            "  VAL = 3",
            "  .proc Inner",
            "    lda #VAL",
            "    jsr helper",
            "    bra @here",
            "@here:",
            "    rts",
            "  .endproc",
            "helper: rts",
            "  .scope",
            "    lda #VAL",
            "    lda #::VAL",
            "  .endscope",
            ".endscope",
            "  jsr Outer::Inner",
            "  lda #VAL",
            "  jmp Outer::helper",
            "",
        ]
        .join("\n"),
    );
    assert_eq!(
        out,
        [
            0xA9, 3, 0x20, 8, 0, 0x80, 0, 0x60, 0x60, // Inner and helper
            0xA9, 3, 0xA9, 1, // the unnamed scope: Outer's VAL, then the top one
            0x20, 0, 0, 0xA9, 1, 0x4C, 8, 0
        ]
    );
}

#[test]
fn a_name_found_in_an_outer_scope_is_used_from_the_inner_one() {
    let out = bytes(".scope Alpha\nx = 7\n.scope Beta\n lda #x\n.endscope\n.endscope\n");
    assert_eq!(out, [0xA9, 7]);
}

#[test]
fn scope_mistakes() {
    assert_eq!(codes(".endscope\n"), ["E0003"]);
    assert_eq!(codes(".endproc\n"), ["E0003"]);
    assert_eq!(codes(".proc\n.endproc\n"), ["E0003"]);
}

#[test]
fn enums_take_names_in_any_layout() {
    let out = bytes(
        ".enum Colour\n  red\n  green = 5\n  blue\n  cyan ; names need no colon\n.endenum\n\
         .byte Colour::red, Colour::green, Colour::blue, Colour::cyan, Colour::count\n",
    );
    assert_eq!(out, [0, 5, 6, 7, 4]);
}

#[test]
fn strat_is_a_character_of_a_string() {
    // The high bit set on each letter, the way a text-mode Apple II wants it.
    let out = bytes(
        ".macro high s\n\
         .repeat .strlen(s), i\n\
         .byte .strat(s, i) | $80\n\
         .endrepeat\n\
         .endmacro\n\
         high .concat(\"AB\", \" \", .sprintf(\"V%d\", 3))\n",
    );
    assert_eq!(out, [0xC1, 0xC2, 0xA0, 0xD6, 0xB3]);
    for bad in [
        " .db .strat(\"AB\", 2)\n",
        " .db .strat(\"AB\", -1)\n",
        " .db .strat(1, 0)\n",
        " .db .strat(\"AB\")\n",
    ] {
        assert_eq!(codes(bad).first(), Some(&"E0003"), "{bad:?}");
    }
}

#[test]
fn scopes_with_set_values_cheap_locals_and_unnamed_labels() {
    let out = bytes(
        &[
            ".scope S",
            "n .set 1",
            "  lda #n",
            "n .set 2",
            "  lda #n",
            "::top: nop",
            "@here: bra @here",
            "  bne :+",
            "  nop",
            ":",
            ".endscope",
            "  jmp top",
            "  jmp S::n",
            "",
        ]
        .join("\n"),
    );
    // The last `n` is 2, `top` is the `nop` after the two loads, and `jmp S::n` reads that 2.
    assert_eq!(
        out,
        [
            0xA9, 1, 0xA9, 2, 0xEA, 0x80, 0xFE, 0xD0, 1, 0xEA, 0x4C, 4, 0, 0x4C, 2, 0
        ]
    );
}

#[test]
fn the_other_names_and_shapes_of_data() {
    assert_eq!(
        bytes(".addr $1234\n.dword $01020304\n.byt 7\n.dbyt $1234, 5\n"),
        [0x34, 0x12, 4, 3, 2, 1, 7, 0x12, 0x34, 0, 5]
    );
    assert_eq!(bytes(".asciiz \"hi\", 1\n"), [b'h', b'i', 1, 0]);
    assert_eq!(
        bytes(".lobytes $1234, $5678\n.hibytes $1234, $5678\n.bankbytes $123456\n"),
        [0x34, 0x78, 0x12, 0x56, 0x12]
    );
}

#[test]
fn messages_and_directives_that_change_nothing() {
    assert_eq!(
        bytes(
            ".out \"hello\"\n.warning \"careful\"\n.list on\n.debuginfo off\n.fopt comment, \"x\"\n.byte 1\n"
        ),
        [1]
    );
    assert_eq!(codes(".fatal \"stop\"\n"), ["E0023"]);
}

#[test]
fn cpu_and_segment_stacks_and_cpu_tests() {
    // `.ifp816` is true on the 65816, and `.pushcpu`/`.popcpu` bring the CPU back.
    assert_eq!(
        bytes(
            ".p816\n.ifp816\n.byte 1\n.endif\n.ifp02\n.byte 2\n.endif\n.pushcpu\n.p02\n.ifp02\n.byte 3\n.endif\n.popcpu\n.ifp816\n.byte 4\n.endif\n"
        ),
        [1, 3, 4]
    );
    assert_eq!(
        bytes(".ifpsweet16\n.byte 9\n.else\n.byte 8\n.endif\n.psc02\n.ifpc02\n.byte 7\n.endif\n"),
        [8, 7]
    );
    assert_eq!(
        bytes(".code\n.org $100\n.byte 1\n.pushseg\n.data\n.org $200\n.byte 2\n.popseg\n.byte 3\n"),
        bytes(".code\n.org $100\n.byte 1\n.byte 3\n.data\n.org $200\n.byte 2\n")
    );
    assert_eq!(codes(".popcpu\n"), ["E0003"]);
    assert_eq!(codes(".popseg\n"), ["E0003"]);
    assert_eq!(codes(".pce02\n"), ["E0003"]);
    assert_eq!(codes(".case off\n"), ["E0003"]);
    assert!(codes(".case on\n").is_empty());
}

#[test]
fn macros_can_be_deleted_and_have_short_names() {
    assert_eq!(bytes(".mac two\n.byte 2\n.endmac\ntwo\n"), [2]);
    assert_eq!(
        bytes(
            ".macro one\n.byte 1\n.endmacro\n.delmacro one\n.macro one\n.byte 5\n.endmacro\none\n"
        ),
        [5]
    );
    assert_eq!(codes(".delmac nothing\n"), ["E0003"]);
}

#[test]
fn charmaps_change_what_strings_hold() {
    assert_eq!(
        bytes(
            ".charmap 65, 1\n.byte \"AB\"\n.pushcharmap\n.charmap 66, 9\n.byte \"AB\"\n.popcharmap\n.byte \"AB\"\n"
        ),
        [1, 66, 1, 9, 1, 66]
    );
    assert_eq!(codes(".charmap 65, 300\n"), ["E0003"]);
    assert_eq!(codes(".popcharmap\n"), ["E0003"]);
}

#[test]
fn more_functions_and_pseudo_variables() {
    // Checked against ca65 2.18: the same values come out of both.
    assert_eq!(
        bytes(".p816\n.word .cpu, .version\n.p02\n.word .cpu\n.pc02\n.word .cpu\n"),
        [0x3a, 0, 0x20, 3, 2, 0, 0x1a, 0]
    );
    assert_eq!(
        bytes(".macro mm p,q,r\n.byte .paramcount\n.endmacro\nmm 1,2\nmm\nmm 1,2,3\n"),
        [2, 0, 3]
    );
    assert_eq!(
        bytes(
            ".struct S\nma .word\nmb .byte\n.endstruct\n.byte .sizeof(S)\n.byte .max(3,9),.min(3,9)\n.macro mm\n.endmacro\n.byte .ismnemonic(lda),.ismnemonic(foo),.definedmacro(mm),.definedmacro(zz)\n"
        ),
        [3, 9, 3, 1, 0, 1, 0]
    );
    assert_eq!(
        bytes(".byte .addrsize($12), .addrsize($1234), .addrsize($123456), .bank($123456)\n"),
        [1, 2, 3, 0x12]
    );
    assert!(codes(".byte .sizeof(nothing)\n").contains(&"E0003"));
    assert!(bytes(".dword .time\n").len() == 4);
}

#[test]
fn tags_and_unions_in_structs() {
    assert_eq!(
        bytes(
            ".struct P\nx .word\ny .word\n.endstruct\n.struct Q\nid .byte\npos .tag P\n.union\nw .word\nl .long\n.endunion\nlast .byte\n.endstruct\n.byte Q::pos, Q::w, Q::l, Q::last, Q::size\n.tag Q\n"
        ),
        [1, 5, 5, 8, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    assert!(codes(".struct Q\n.endunion\n.endstruct\n").contains(&"E0003"));
    assert!(codes(".struct Q\n.union\nw .word\n.endstruct\n").contains(&"E0003"));
    assert!(codes(".struct Q\nm .tag Nothing\n.endstruct\n").contains(&"E0003"));
    assert!(codes(".tag Nothing\n").contains(&"E0003"));
}

#[test]
fn macro_packages_and_the_end_of_the_source() {
    // The bytes are what ca65 2.19 gives for the same lines (a `jeq` back to a label in range is
    // two bytes there, and always five here: the long form is the one that is right everywhere).
    assert_eq!(
        bytes(
            ".setcpu \"6502\"\n.macpack generic\n.macpack cpu\n.org $1000\ns:\nadd #1\nsub $10, x\nbgt s\nble s\nbnz s\nbze s\n.byte CPU_65816 & $ff\n"
        ),
        [
            0x18, 0x69, 1, 0x38, 0xf5, 0x10, 0xf0, 2, 0xb0, 0xf6, 0xf0, 0xf4, 0x90, 0xf2, 0xd0,
            0xf0, 0xf0, 0xee, 0x2a
        ]
    );
    assert_eq!(
        bytes(".setcpu \"6502\"\n.macpack longbranch\n.org $1000\njne far\nfar = $1200\n"),
        [0xf0, 3, 0x4c, 0, 0x12]
    );
    assert_eq!(
        bytes(".macpack cbm\nscrcode \"Hello\"\n"),
        [0x08, 0x45, 0x4c, 0x4c, 0x4f]
    );
    assert_eq!(bytes(".byte 1\n.end\n.byte 2\n"), [1]);
    assert_eq!(codes(".macpack nothing\n"), ["E0004"]);
}

#[test]
fn register_widths_and_references_are_followed_in_order() {
    // The same lines through ca65 2.19 gave these bytes.
    let source = ".setcpu \"65816\"\n.org $1000\n.smart\n.byte .asize, .isize\n  rep #$30\n.byte .asize, .isize\n  sep #$20\n.byte .asize, .isize\n.a16\n.i8\n.byte .asize, .isize\n.a8\n.byte .asize\nlbl: .byte 1\n.byte .referenced(lbl)\n  jmp lbl\n.byte .referenced(lbl), .ref(lbl), .referenced(nothing)\n.ifref lbl\n.byte 9\n.endif\n.ifnref other\n.byte 8\n.endif\n";
    assert_eq!(
        bytes(source),
        [
            0x08, 0x08, 0xc2, 0x30, 0x10, 0x10, 0xe2, 0x20, 0x08, 0x10, 0x10, 0x08, 0x08, 0x01,
            0x00, 0x4c, 0x0d, 0x10, 0x01, 0x01, 0x00, 0x09, 0x08
        ]
    );
}

#[test]
fn an_instruction_in_the_first_column_gets_a_helpful_message() {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", b"lda #1\n");
    let mut sink = Diagnostics::new();
    assemble("main.s", &loader, &mut sink, &Options::default());
    let text: Vec<String> = sink.iter().map(|d| d.message.clone()).collect();
    assert!(
        text.iter()
            .any(|m| m.contains("`lda` starts the line") && m.contains("indent")),
        "{text:?}"
    );
}

#[test]
fn math_functions_in_native_expressions() {
    // A quarter turn in 4 steps, scaled; `i` is a `.repeat` counter.
    assert_eq!(
        bytes(".repeat 5, i\n.byte round(sin(i * 3.14159265 / 8) * 100)\n.endrepeat\n"),
        [0, 38, 71, 92, 100]
    );
    assert_eq!(
        bytes(
            ".byte sqrt(81), pow(2, 5), floor(2.7), ceil(2.1), round(2.5)\n.byte log2(1024), log10(1000), atan(1) * 4 * 10\n"
        ),
        [9, 32, 2, 3, 3, 10, 3, 31]
    );
    // Equates are known; the operators have their usual priority; an exact whole number is kept.
    assert_eq!(
        bytes("TURN = 256\n.word cos(0) * TURN, sin(3.14159265 / 2) * TURN\n"),
        [0, 1, 0, 1]
    );
    assert_eq!(bytes(".byte 2 + 3 * 4.0\n"), [14]);
    // A name that is not a constant leaves it to the ordinary integer arithmetic.
    assert_eq!(bytes("lbl: .byte 1\n.byte lbl + 2\n"), [1, 2]);
}

#[test]
fn math_functions_need_numbers_they_know() {
    assert!(!codes(".byte sin(nothing)\n").is_empty());
    assert!(!codes(".byte sqrt(1, 2)\n").is_empty());
}

#[test]
fn cycles_between_two_labels() {
    // lda #1 (2), sta $10 (3, or 4 with the direct page off a page), rts (6) between the labels.
    let source = ".setcpu \"65816\"\nstart:\n lda #1\n sta $10\n rts\nfinish:\n.byte cycles(start, finish), cycles_max(start, finish)\n";
    assert_eq!(bytes(source), [0xA9, 1, 0x85, 0x10, 0x60, 11, 12]);
    // 16-bit accumulator: the immediate takes one more.
    let wide =
        ".setcpu \"65816\"\n rep #$20\nstart:\n lda #1\nfinish:\n.byte cycles(start, finish)\n";
    assert_eq!(bytes(wide), [0xC2, 0x20, 0xA9, 1, 0, 3]);
}

#[test]
fn cycles_of_one_label_run_to_its_return() {
    // lda #1 (2), sta $10 (3, or 4), rts (6): the return is counted, and no end label is needed.
    let source = ".setcpu \"65816\"\nstart:\n lda #1\n sta $10\n rts\n nop\n.byte cycles(start), cycles_max(start)\n";
    assert_eq!(bytes(source), [0xA9, 1, 0x85, 0x10, 0x60, 0xEA, 11, 12]);
    // The next routine ends at its own return, not the first one.
    let two = ".setcpu \"65816\"\na:\n rts\nb:\n nop\n rtl\n.byte cycles(a), cycles(b)\n";
    assert_eq!(bytes(two), [0x60, 0xEA, 0x6B, 6, 8]);
    assert!(!codes(".byte cycles(1)\n").is_empty());
}

#[test]
fn a_cycle_budget_can_be_asserted() {
    let ok = ".setcpu \"65816\"\nstart:\n nop\n nop\nfinish:\n.assert cycles(start, finish) <= 4, error, \"too slow\"\n";
    assert!(codes(ok).is_empty());
    let over = ok.replace("<= 4", "<= 3");
    assert!(!codes(&over).is_empty());
    assert!(!codes(".byte cycles(1, 2)\n").is_empty());
}

#[test]
fn assume_dp_and_dbr_size_and_encode_addresses() {
    let head = ".setcpu \"65816\"\n";
    // In the direct page: the offset, two bytes. Outside it: absolute, even below $100.
    assert_eq!(
        bytes(&format!(
            "{head}.assume dp, $4300\n lda $4310\n lda $2100\n lda $10\n"
        )),
        [0xA5, 0x10, 0xAD, 0x00, 0x21, 0xAD, 0x10, 0x00]
    );
    // In the data bank: the low 16 bits as an absolute address; elsewhere, long.
    assert_eq!(
        bytes(&format!(
            "{head}.assume dbr, $80\n lda $802100\n lda $812100\n"
        )),
        [0xAD, 0x00, 0x21, 0xAF, 0x00, 0x21, 0x81]
    );
    // Jumps use the program bank, so the data bank is no help to them; `.assume off` stops it.
    assert_eq!(
        bytes(&format!("{head}.assume dp, $4300\n.assume off\n lda $10\n")),
        [0xA5, 0x10]
    );
    assert!(!codes(&format!("{head}.assume foo, 1\n")).is_empty());
}

#[test]
fn the_snes_package_names_registers_and_does_dma() {
    let source = ".setcpu \"65816\"\n.macpack snes\n.a8\n.i16\n lda #$0F\n sta INIDISP\n snes_dma_to_vram 0, $808000, $0100\n";
    let out = bytes(source);
    assert_eq!(&out[..5], [0xA9, 0x0F, 0x8D, 0x00, 0x21]);
    // lda #1 / sta $4300 / lda #$18 / sta $4301 / ldx #$8000 / stx $4302 / lda #$80 / sta $4304 /
    // ldx #$100 / stx $4305 / lda #1 / sta $420B
    assert_eq!(
        &out[5..],
        [
            0xA9, 1, 0x8D, 0x00, 0x43, 0xA9, 0x18, 0x8D, 0x01, 0x43, 0xA2, 0x00, 0x80, 0x8E, 0x02,
            0x43, 0xA9, 0x80, 0x8D, 0x04, 0x43, 0xA2, 0x00, 0x01, 0x8E, 0x05, 0x43, 0xA9, 1, 0x8D,
            0x0B, 0x42
        ]
    );
    let wait = bytes(".setcpu \"65816\"\n.macpack snes\n snes_wait_vblank\n snes_wait_vblank\n");
    assert_eq!(
        wait,
        [0xAD, 0x10, 0x42, 0x10, 0xFB, 0xAD, 0x10, 0x42, 0x10, 0xFB]
    );
}

#[test]
fn the_iigs_package_makes_tool_and_gsos_calls() {
    let source = ".setcpu \"65816\"\n.macpack iigs\n.i16\n tool _TLStartUp\n gsos GS_Quit, $001234\n push_long $123456\n";
    assert_eq!(
        bytes(source),
        [
            0xA2, 0x01, 0x02, 0x22, 0x00, 0x00, 0xE1, 0x22, 0xA8, 0x00, 0xE1, 0x29, 0x20, 0x34,
            0x12, 0x00, 0x00, 0xF4, 0x12, 0x00, 0xF4, 0x56, 0x34
        ]
    );
}

#[test]
fn every_iigs_tool_set_has_its_standard_calls() {
    let source = ".setcpu \"65816\"\n.macpack iigs\n.word _QDStartUp, _WindShutDown, _MenuVersion, _ResourceStatus, _TLBootInit\n";
    assert_eq!(
        bytes(source),
        [0x04, 0x02, 0x0E, 0x03, 0x0F, 0x04, 0x1E, 0x06, 0x01, 0x01]
    );
}

#[test]
fn the_iigs_package_has_the_common_toolbox_and_gsos_calls() {
    let source = ".setcpu \"65816\"\n.macpack iigs\n.word _NewHandle, _NewWindow, _DrawString, _ReadChar, _SysBeep, _TaskMaster, _FixMul, GS_Open, GS_Quit, GS_DWrite\n";
    assert_eq!(
        bytes(source),
        [
            0x02, 0x09, 0x0E, 0x09, 0x04, 0xA5, 0x0C, 0x22, 0x03, 0x2C, 0x0E, 0x1D, 0x0B, 0x0F,
            0x10, 0x20, 0x29, 0x20, 0x30, 0x20
        ]
    );
}

#[test]
fn the_iigs_package_names_the_hardware_the_examples_use() {
    let source = ".setcpu \"65816\"\n.macpack iigs\n.dword NEWVIDEO, SHADOW, RDVBLBAR, KBD, KBDSTRB, SHR_BASE, SHR_SCB, SHR_PAL, SPKR\n";
    let longs = [
        0xE0C029u32,
        0xE0C035,
        0xE0C019,
        0xE0C000,
        0xE0C010,
        0xE12000,
        0xE19D00,
        0xE19E00,
        0xE0C030,
    ];
    let expected: Vec<u8> = longs.iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(bytes(source), expected);
}

#[test]
fn macro_arguments_split_at_commas_whatever_odd_characters_they_hold() {
    for odd in ["?", "\\", "`", "$"] {
        let source = format!(".macro m a, b\n .byte b\n.endmacro\n m {odd}, 5\n");
        assert_eq!(bytes(&source), [5], "argument {odd}");
    }
}

#[test]
fn addrsize_is_one_two_or_three_bytes_by_the_value() {
    assert_eq!(bytes(".byte .addrsize($FF), .addrsize($100)"), [1, 2]);
    assert_eq!(bytes(".byte .addrsize($FFFF), .addrsize($10000)"), [2, 3]);
    assert_eq!(bytes(".byte .addrsize(0), .addrsize(-1)"), [1, 2]);
}

#[test]
fn time_is_the_time_now() {
    // Seconds since 1970: later than the end of 2023, and not absurdly far on.
    assert!(codes(".assert .time > 1700000000, error, \"too early\"\n").is_empty());
    assert!(codes(".assert .time < 4000000000, error, \"too late\"\n").is_empty());
}
