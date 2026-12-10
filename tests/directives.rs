//! Conditionals, macros, repeats, local labels and defines.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Assembly, Options, assemble};

fn run(files: &[(&str, &str)], options: &Options) -> (Assembly, Diagnostics) {
    let mut loader = MemoryLoader::new();
    for (name, text) in files {
        loader.insert(*name, text.as_bytes());
    }
    let mut sink = Diagnostics::new();
    let assembly = assemble(files[0].0, &loader, &mut sink, options);
    (assembly, sink)
}

fn bytes_with(source: &str, options: &Options) -> Vec<u8> {
    let (assembly, diagnostics) = run(&[("main.s", source)], options);
    assert!(
        assembly.succeeded(),
        "{:?}",
        diagnostics
            .iter()
            .map(|d| (d.code, d.message.clone()))
            .collect::<Vec<_>>()
    );
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    out
}

fn bytes(source: &str) -> Vec<u8> {
    bytes_with(source, &Options::default())
}

fn codes(source: &str) -> Vec<&'static str> {
    let (_, sink) = run(&[("main.s", source)], &Options::default());
    sink.iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect()
}

#[test]
fn if_else_endif() {
    assert_eq!(bytes(".if 1\n.db 1\n.else\n.db 2\n.endif"), [1]);
    assert_eq!(bytes(".if 0\n.db 1\n.else\n.db 2\n.endif"), [2]);
    assert_eq!(bytes(".if 0\n.db 1\n.endif\n.db 9"), [9]);
    assert_eq!(
        bytes(".if 2-2\n.db 1\n.elseif 3\n.db 2\n.elseif 1\n.db 3\n.else\n.db 4\n.endif"),
        [2]
    );
    assert_eq!(
        bytes(".if 0\n.db 1\n.elseif 0\n.db 2\n.else\n.db 3\n.endif"),
        [3]
    );
    assert_eq!(bytes(".if 1\n.db 1\n.elseif 1\n.db 2\n.endif"), [1]); // only the first true branch
}

#[test]
fn conditionals_nest() {
    let source =
        ".if 1\n .if 0\n  .db 1\n .else\n  .db 2\n .endif\n.else\n .if 1\n  .db 3\n .endif\n.endif";
    assert_eq!(bytes(source), [2]);
    // Everything inside a false branch is skipped, including a nested `.else`.
    assert_eq!(
        bytes(".if 0\n .if 0\n .else\n  .db 1\n .endif\n.endif\n.db 9"),
        [9]
    );
}

#[test]
fn inactive_code_is_not_checked() {
    assert_eq!(
        bytes(".if 0\n foo bar\n .bogus\n lda nowhere\n.endif\n.db 1"),
        [1]
    );
}

#[test]
fn ifdef_and_ifndef() {
    assert_eq!(
        bytes("x = 1\n.ifdef x\n.db 1\n.endif\n.ifndef y\n.db 2\n.endif\n.ifdef y\n.db 3\n.endif"),
        [1, 2]
    );
    assert_eq!(bytes("lbl: nop\n.ifdef lbl\n.db 1\n.endif"), [0xEA, 1]);
}

#[test]
fn defines_from_the_command_line() {
    let mut options = Options::default();
    options.inputs.defines = vec![("DEBUG".into(), 1), ("BANK".into(), 0x7E)];
    let source = ".if DEBUG\n.db BANK\n.else\n.db 0\n.endif\n.ifdef DEBUG\n.db 5\n.endif";
    assert_eq!(bytes_with(source, &options), [0x7E, 5]);
    assert_eq!(bytes(".ifdef DEBUG\n.db 1\n.endif\n.db 2"), [2]);
}

#[test]
fn conditional_errors() {
    assert_eq!(codes("lbl: nop\n.if lbl\n.endif"), ["E0019"]); // a label is not known yet
    assert_eq!(codes(".if nowhere\n.endif"), ["E0019"]);
    assert_eq!(codes(".if 1/0\n.endif"), ["E0016"]);
    assert_eq!(codes(".if 1\n.db 1"), ["E0003"]); // never closed
    assert_eq!(codes(".endif"), ["E0003"]);
    assert_eq!(codes(".else"), ["E0003"]);
    assert_eq!(codes(".elseif 1"), ["E0003"]);
    assert_eq!(codes(".if 1\n.else\n.else\n.endif"), ["E0003"]);
    assert_eq!(codes(".if 1\n.else\n.elseif 1\n.endif"), ["E0003"]);
    assert_eq!(codes(".ifdef\n.endif"), ["E0003"]);
}

#[test]
fn macros_substitute_arguments() {
    let source = ".macro load_a value\n lda #value\n.endm\n load_a $12\n .load_a $34\n";
    assert_eq!(bytes(source), [0xA9, 0x12, 0xA9, 0x34]);
    let source = ".macro two a, b\n lda #a\n ldx #b\n.endm\n two 1, 2\n";
    assert_eq!(bytes(source), [0xA9, 1, 0xA2, 2]);
}

#[test]
fn a_macro_can_take_an_immediate_or_an_instruction_name() {
    let source = ".macro apply op, arg\n op arg\n.endm\n .apply lda, #1\n .apply sta, $10\n";
    assert_eq!(bytes(source), [0xA9, 1, 0x85, 0x10]);
}

#[test]
fn arguments_split_only_at_top_level_commas() {
    let source = ".macro st value, where\n lda #value\n sta where\n.endm\n .st 7, $20+(1*2)\n";
    // `$20+(1*2)` is the second argument as a whole.
    assert_eq!(bytes(source), [0xA9, 7, 0x85, 0x22]);
    let source = ".macro emit x, y\n .db x\n .db y\n.endm\n .emit \"a,b\", ','\n";
    assert_eq!(bytes(source), [b'a', b',', b'b', b',']);
}

#[test]
fn macros_with_local_labels_can_be_used_many_times() {
    let source = ".macro delay n\n ldx #n\n@loop: dex\n bne @loop\n.endm\n delay 3\n delay 5\n";
    assert_eq!(
        bytes(source),
        [0xA2, 3, 0xCA, 0xD0, 0xFD, 0xA2, 5, 0xCA, 0xD0, 0xFD]
    );
}

#[test]
fn macros_can_call_macros() {
    let source =
        ".macro inner v\n .db v\n.endm\n.macro outer v\n inner v\n inner v+1\n.endm\n outer 5\n";
    assert_eq!(bytes(source), [5, 6]);
}

#[test]
fn macros_work_across_includes() {
    let files = [
        ("main.s", " .include \"m.s\"\n twice 4\n"),
        ("m.s", ".macro twice v\n .db v,v\n.endm\n"),
    ];
    let (assembly, _) = run(&files, &Options::default());
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    assert_eq!(out, [4, 4]);
}

#[test]
fn macro_errors() {
    assert_eq!(codes(".macro m a\n.endm\n m 1, 2"), ["E0003"]); // too many arguments
    assert_eq!(codes(".macro m a\n.endm\n m"), <[&str; 0]>::default()); // fewer is allowed
    assert_eq!(codes(".macro lda x\n.endm"), ["E0003"]); // shadows an instruction
    assert_eq!(codes(".macro\n.endm"), ["E0003"]); // no name
    assert_eq!(codes(".macro 5\n.endm"), ["E0003"]);
    assert_eq!(codes(".macro m\n"), ["E0003"]); // never closed
    assert_eq!(codes(".endm"), ["E0003"]);
    assert_eq!(codes(".endr"), ["E0003"]);
    assert_eq!(
        codes(".macro a\n.macro b\n.endm\n.endm"),
        ["E0003", "E0003"]
    );
    assert_eq!(codes(".macro boom\n boom\n.endm\n boom"), ["E0005"]); // infinite recursion
}

#[test]
fn rept_repeats_its_body() {
    assert_eq!(bytes(".rept 3\n nop\n.endr"), [0xEA, 0xEA, 0xEA]);
    assert_eq!(bytes(".rept 0\n nop\n.endr\n.db 1"), [1]);
    assert_eq!(bytes("n = 2\n.rept n+1\n .db 7\n.endr"), [7, 7, 7]);
    assert_eq!(
        bytes(".rept 2\n .rept 2\n  .db 1\n .endr\n.endr"),
        [1, 1, 1, 1]
    );
    assert_eq!(
        bytes(".rept 2\n@x: dex\n bne @x\n.endr"),
        [0xCA, 0xD0, 0xFD, 0xCA, 0xD0, 0xFD]
    );
}

#[test]
fn rept_errors() {
    assert_eq!(codes("lbl: nop\n.rept lbl\n.endr"), ["E0019"]);
    assert_eq!(codes(".rept -1\n.endr"), ["E0012"]);
    assert_eq!(codes(".rept 70000\n.endr"), ["E0012"]);
    assert_eq!(codes(".rept 2\n nop"), ["E0003"]);
}

#[test]
fn local_labels_belong_to_the_last_global_label() {
    assert_eq!(
        bytes("a: nop\n@l: bra @l\nb: nop\n@l: bra @l"),
        [0xEA, 0x80, 0xFE, 0xEA, 0x80, 0xFE]
    );
    assert_eq!(bytes("a: nop\n@l = 5\n.db @l"), [0xEA, 5]);
    // Used before its own definition, in the same scope.
    assert_eq!(
        bytes("a: bra @end\n nop\n@end: nop"),
        [0x80, 0x01, 0xEA, 0xEA]
    );
    // A local name from another scope is not visible.
    assert_eq!(codes("a: nop\n@l: nop\nb: bra @l"), ["E0011"]);
    assert_eq!(codes("a: nop\n@l: nop\n@l: nop"), ["E0010"]);
}

#[test]
fn a_hash_only_belongs_in_instructions_and_macro_calls() {
    assert_eq!(codes(".org #1"), ["E0003"]);
    assert_eq!(codes(".db #1"), ["E0003"]);
}

#[test]
fn macro_odds_and_ends() {
    // `.endmacro` is `.endm`; a macro may take no arguments; names are case-insensitive.
    assert_eq!(
        bytes(".macro two\n nop\n nop\n.endmacro\n TWO\n .Two\n"),
        [0xEA; 4]
    );
    // A repeat inside a repeat is collected whole.
    assert_eq!(bytes(".rept 2\n.rept 2\n.db 1\n.endr\n.endr"), [1; 4]);
    // Arguments with brackets, quotes and parentheses stay in one piece.
    let source = ".macro m a\n .db a\n.endm\n .m (1+2)*3\n .m \"x\"\n";
    assert_eq!(bytes(source), [9, b'x']);
}

#[test]
fn structs_define_offsets_and_a_size() {
    let source = ".struct Sprite\n x: .word\n y: .word\n flags: .byte\n pad: .ds 3\n tiles: .long 2\n.endstruct\n\
                  .db Sprite::x, Sprite::y, Sprite::flags, Sprite::pad, Sprite::tiles, Sprite::size";
    assert_eq!(bytes(source), [0, 2, 4, 5, 8, 14]);
    // Members are ordinary constants: usable as operands and in expressions.
    let source = ".struct P\nx: .word\ny: .word\n.endstruct\n lda $10+P::y\n";
    assert_eq!(bytes(source), [0xA5, 0x12]);
    // An unnamed `.ds` is padding.
    assert_eq!(
        bytes(".struct S\n .ds 4\nz: .byte\n.endstruct\n.db S::z, S::size"),
        [4, 5]
    );
}

#[test]
fn enums_count_up_and_can_jump() {
    let source = ".enum Colour\nred\ngreen\nblue = 10\nwhite\n.endenum\n.db Colour::red, Colour::green, Colour::blue, Colour::white, Colour::count";
    assert_eq!(bytes(source), [0, 1, 10, 11, 4]);
    assert_eq!(
        bytes("base = 3\n.enum E\na = base\nb\n.endenum\n.db E::a, E::b"),
        [3, 4]
    );
}

#[test]
fn struct_and_enum_errors() {
    assert_eq!(codes(".struct\n.endstruct"), ["E0003"]);
    assert_eq!(codes(".enum\n.endenum"), ["E0003"]);
    assert_eq!(codes(".struct S\n x: .ds\n.endstruct"), ["E0003"]);
    assert_eq!(codes(".struct S\n x: nop\n.endstruct"), ["E0003"]);
    assert_eq!(codes(".struct S\n x: .org 1\n.endstruct"), ["E0003"]);
    assert_eq!(codes(".struct S\nx:\n.endstruct"), ["E0003"]);
    assert_eq!(codes(".struct S\n .ds -1\n.endstruct"), ["E0012"]);
    assert_eq!(codes(".struct S\n .ds nowhere\n.endstruct"), ["E0019"]);
    assert_eq!(codes(".enum E\na = nowhere\n.endenum"), ["E0019"]);
    assert_eq!(codes(".enum E\n nop\n.endenum"), ["E0003"]);
    assert_eq!(codes(".struct S\n.db 1"), ["E0003"]); // never closed
    assert_eq!(codes(".endstruct"), ["E0003"]);
    assert_eq!(
        codes(".struct S\nx: .byte\n.endstruct\n.struct S\nx: .byte\n.endstruct"),
        ["E0010", "E0010"]
    );
}

#[test]
fn syntax_errors_inside_bodies_are_reported() {
    // In a macro: once where it is written, and once for the expansion that names the call site.
    assert_eq!(
        codes(".macro bad\n lda ($10\n.endm\n bad"),
        ["E0001", "E0001"]
    );
    assert_eq!(
        codes(".struct S\n x: .byte $\n.endstruct"),
        ["E0001", "E0003"]
    );
    assert_eq!(codes(".enum E\na = (1\n.endenum"), ["E0001"]);
}

#[test]
fn comparison_and_logical_operators() {
    assert_eq!(bytes(".db 1==1, 1==2, 1!=2, 1!=1"), [1, 0, 1, 0]);
    assert_eq!(
        bytes(".db 1<2, 2<1, 2>1, 1>2, 2<=2, 3<=2, 2>=2, 1>=2"),
        [1, 0, 1, 0, 1, 0, 1, 0]
    );
    // Equal operands: strict comparisons are false, the others true.
    assert_eq!(bytes(".db 2<2, 2>2, 2<=2, 2>=2"), [0, 0, 1, 1]);
    assert_eq!(bytes(".db 1&&1, 1&&0, 0||0, 0||5, 2&&3"), [1, 0, 0, 1, 1]);
    // Precedence: arithmetic, then bit operations, then comparison, then `&&`, then `||`
    // (bit operations bind tighter than `==`, unlike C, so `a & 1 == 1` means what it says).
    assert_eq!(
        bytes(".db 1+1==2, 1|2==3, 0||1&&1, 1||0&&0, 2*3>5"),
        [1, 1, 1, 1, 1]
    );
    assert_eq!(bytes(".db (1|2)==3, 6&2==2, 6&1==0"), [1, 1, 1]);
    // A signed comparison.
    assert_eq!(bytes(".db -1<0"), [1]);
}

#[test]
fn comparisons_drive_conditionals() {
    let source = "LIMIT=5\n.if LIMIT>3 && LIMIT<10\n.db 1\n.endif\n.if LIMIT==5\n.db 2\n.endif\n.if LIMIT!=5||0\n.db 3\n.endif";
    assert_eq!(bytes(source), [1, 2]);
    let mut options = Options::default();
    options.inputs.defines = vec![("LEVEL".into(), 2)];
    assert_eq!(
        bytes_with(".if LEVEL>=2\n.db 7\n.else\n.db 8\n.endif", &options),
        [7]
    );
}

#[test]
fn byte_selectors_still_work_beside_comparisons() {
    assert_eq!(
        bytes("v=$123456\n.db <v, >v, ^v, >v>=$34, <v<$100"),
        [0x56, 0x34, 0x12, 1, 1]
    );
    assert_eq!(
        bytes(" lda #<$1234\n lda #>$1234\n"),
        [0xA9, 0x34, 0xA9, 0x12]
    );
}

#[test]
fn unary_operators_bind_tighter_than_binary_ones() {
    // `<` `>` `^` select a byte of what follows, then the arithmetic goes on: as ca65 reads it.
    assert_eq!(bytes(".dw <$80FF+2, >$80FF+1"), [0x01, 0x01, 0x81, 0x00]);
    assert_eq!(bytes(".dl ^$12FF00+$10000"), [0x12, 0x00, 0x01]);
    assert_eq!(bytes(".db (<$80FF)+0, <($80FF+2)"), [0xFF, 0x01]);
    assert_eq!(
        bytes(".dw -2*3, ~0*2, -2<<1, 1+-2+3"),
        [0xFA, 0xFF, 0xFE, 0xFF, 0xFC, 0xFF, 0x02, 0x00]
    );
    // A label too, since that is how it is used: `lda #>table+1`.
    assert_eq!(bytes(".org $8000\n lda #>t+1\nt: nop"), [0xA9, 0x81, 0xEA]);
}

#[test]
fn block_bodies_end_only_at_their_own_terminator() {
    // A stray terminator of the wrong kind inside a block is refused, not silently accepted.
    assert_eq!(codes(".rept 2\n.endm\n.endr\n"), ["E0003", "E0003"]);
    assert_eq!(codes(".struct S\n.endr\n.endstruct\n"), ["E0003"]);
    assert_eq!(codes(".struct S\n.endm\n.endstruct\n"), ["E0003"]);
    // `.rept` nests inside a macro body, and a struct can be defined by a macro.
    assert_eq!(
        bytes(".macro m\n .rept 3\n nop\n .endr\n.endm\n m\n"),
        [0xEA; 3]
    );
    assert_eq!(
        bytes(".macro mk\n.struct S\nx: .byte\n.endstruct\n.endm\n mk\n .db S::size"),
        [1]
    );
}

#[test]
fn struct_and_enum_members_are_checked() {
    assert_eq!(codes(".struct S\nx = 5\n.endstruct\n"), ["E0003"]);
    assert_eq!(codes(".enum E\n .byte\n.endenum\n"), ["E0003"]);
    assert_eq!(codes(".struct S\n %%%\n.endstruct\n"), ["E0001"]);
    assert_eq!(codes(".enum E\n %%%\n.endenum\n"), ["E0001"]);
    assert_eq!(
        bytes(".enum E\nA\nB = 5\nC\n.endenum\n.db E::A,E::B,E::C,E::count"),
        [0, 5, 6, 3]
    );
}

#[test]
fn each_unknown_instruction_is_reported() {
    assert_eq!(codes(" foo\n bar\n"), ["E0002", "E0002"]);
}
