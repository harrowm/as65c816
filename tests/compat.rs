//! The ca65-style parts of the language: reassignable symbols, `.define`, `.res`, `.error`,
//! `.local`, segments placed by `.org`, `.p02`, `=` and `<>` in expressions, and conditions that
//! depend on the current address.

use as65c816::diag::Diagnostics;
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn build(source: &str, options: &Options) -> (Vec<u8>, Vec<&'static str>) {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("main.s", &loader, &mut sink, options);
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
    let (out, codes) = build(source, &Options::default());
    assert!(codes.is_empty(), "{codes:?}");
    out
}

fn codes(source: &str) -> Vec<&'static str> {
    build(source, &Options::default()).1
}

#[test]
fn equals_and_not_equals_in_expressions() {
    // A lone `=` compares (as in ca65), and `<>` is `!=`.
    assert_eq!(
        bytes("x = 2\n .db x = 2, x = 3, x <> 2, x <> 3, x != 3"),
        [1, 0, 0, 1, 1]
    );
    assert_eq!(
        bytes("x = 2\n .if x = 2\n .db 1\n .endif\n .if x <> 2\n .db 2\n .endif"),
        [1]
    );
}

#[test]
fn symbols_set_with_dot_set_or_colon_equals_can_change() {
    // Each use sees the value at that point.
    let source = "n .set 1\n .db n\nn .set n + 1\n .db n\nn := n * 10\n .db n\nn .set 7\n .db n";
    assert_eq!(bytes(source), [1, 2, 20, 7]);
    // And a condition sees the current one.
    assert_eq!(
        bytes("n .set 1\n .if n = 1\n .db 10\n .endif\nn .set 2\n .if n = 1\n .db 11\n .endif"),
        [10]
    );
    // `.equ` is a constant, like `=`.
    assert_eq!(bytes("k .equ 5\n .db k"), [5]);
}

#[test]
fn a_symbol_that_is_fixed_cannot_be_set_again() {
    assert_eq!(codes("k = 1\nk .set 2\n"), ["E0010"]);
    assert_eq!(codes("k = 1\nk := 2\n"), ["E0010"]);
    // A value that is not known while reading cannot be set either.
    assert_eq!(codes("n .set later\nlater: nop\n"), ["E0019"]);
}

#[test]
fn define_makes_a_word_mean_equals() {
    assert_eq!(
        bytes(".define equ =\nfive equ 5\nsix  equ five+1\n .db five, six"),
        [5, 6]
    );
    assert_eq!(codes(".define\n"), ["E0003"]);
    // A `.define` of tokens is a name for them.
    assert_eq!(bytes(".define two 2\n .db two+1"), [3]);
}

#[test]
fn res_error_and_the_segment_shortcuts() {
    assert_eq!(bytes(".res 3, 7\n .db 1"), [7, 7, 7, 1]);
    assert_eq!(bytes(".res 2\n .db 1"), [0, 0, 1]);
    assert_eq!(codes(".error \"stop here\"\n"), ["E0023"]);
    // Not in a branch that is not taken.
    assert_eq!(bytes(" .if 0\n .error \"never\"\n .endif\n nop"), [0xEA]);
}

#[test]
fn without_a_layout_each_segment_has_its_own_address() {
    let source = "
        .zeropage
        .org 0
zp1:    .res 2
        .code
        .org $10
start:  nop
        .zeropage
zp2:    .res 1
        .code
        nop
        .data
        .org $20
        .db 9
";
    let out = bytes(source);
    assert_eq!(out.len(), 0x21);
    assert_eq!(&out[..3], [0, 0, 0]); // zeropage: two, then one more after returning to it
    assert_eq!(&out[0x10..0x12], [0xEA, 0xEA]); // code resumed where it left off
    assert_eq!(out[0x20], 9);
    // Two segments that start at 0 collide, which is refused.
    assert_eq!(codes(".code\n nop\n.data\n nop\n"), ["E0018"]);
}

#[test]
fn the_instruction_set_can_be_chosen_in_the_source() {
    // 65C02 `bra` is refused on a 6502, accepted after `.pc02`, and `.p816` has everything.
    assert_eq!(codes(".p02\n bra *\n"), ["E0013"]);
    assert_eq!(bytes(".pc02\n bra *\n"), [0x80, 0xFE]);
    assert_eq!(codes(".pc02\n rep #$30\n"), ["E0013"]);
    assert_eq!(bytes(".p816\n rep #$30\n"), [0xC2, 0x30]);
    // It applies from there on, and a later `.p816` restores the rest.
    assert_eq!(codes(" bra *\n.p02\n bra *\n"), ["E0013"]);
}

#[test]
fn a_bare_brk_is_one_byte_before_the_65816_and_two_on_it() {
    assert_eq!(bytes(".p02\n brk\n nop"), [0x00, 0xEA]);
    assert_eq!(bytes(".pc02\n brk\n nop"), [0x00, 0xEA]);
    assert_eq!(bytes(" brk\n nop"), [0x00, 0x00, 0xEA]);
    // With a signature given it is always two.
    assert_eq!(bytes(".p02\n brk #5\n"), [0x00, 0x05]);
    // The same through the command-line level.
    let mut options = Options::default();
    options.language.cpu = m65c816_isa::level::CpuLevel::Nmos6502;
    assert_eq!(build(" brk\n nop", &options).0, [0x00, 0xEA]);
}

#[test]
fn local_names_in_a_macro_are_private_to_each_call() {
    let source = "
.macro skip_if_zero v
        .local over
        lda v
        beq over
        nop
over:
.endmacro
        skip_if_zero 1
        skip_if_zero 2
";
    // lda #1? no: `lda 1` is direct page; two calls, each branching over one nop, no clash.
    assert_eq!(
        bytes(source),
        [0xA5, 0x01, 0xF0, 0x01, 0xEA, 0xA5, 0x02, 0xF0, 0x01, 0xEA]
    );
    // `.local` outside a macro is not a thing.
    assert_eq!(codes(" .local a\n"), ["E0002"]);
}

#[test]
fn a_macro_takes_as_many_arguments_as_it_declares() {
    let source = ".macro three a, b, c\n .db a, b, c\n.endmacro\n three 1, 2, 3\n";
    assert_eq!(bytes(source), [1, 2, 3]);
    // More is an error; fewer leaves the last ones blank, as in ca65.
    assert_eq!(
        codes(".macro three a, b, c\n.endmacro\n three 1, 2, 3, 4\n"),
        ["E0003"]
    );
    assert_eq!(
        codes(".macro three a, b, c\n.endmacro\n three 1, 2\n"),
        <[&str; 0]>::default()
    );
    // But a real instruction does not take three operands.
    assert_eq!(codes(" mvn 1, 2, 3\n"), ["E0003"]);
}

#[test]
fn mistakes_in_a_skipped_branch_are_not_reported() {
    // The text of a branch that is not taken is never looked at, as in every assembler.
    assert_eq!(
        bytes(" .if 0\n this is %% not valid @@\n .endif\n nop"),
        [0xEA]
    );
    // In a branch that is taken, it is.
    assert!(codes(" .if 1\n this is %% not valid @@\n .endif\n").contains(&"E0001"));
    // A macro written in a branch that is not taken is not looked at either.
    assert_eq!(
        codes(" .if 0\n.macro m\n %% bad\n.endmacro\n .endif\n nop\n"),
        Vec::<&str>::new()
    );
}

#[test]
fn a_less_than_in_front_of_an_operand_takes_the_low_byte() {
    assert_eq!(bytes(" lda <$1234"), [0xA5, 0x34]);
    assert_eq!(bytes(" ldx <(2-$fa),y"), [0xB6, 0x08]);
    // The `.b` suffix does not truncate: it is a request for direct page, and checks.
    assert_eq!(codes(" lda.b $1234"), ["E0012"]);
}

#[test]
fn a_condition_can_depend_on_the_current_address() {
    // Pad to an even address: a `.if` that looks at `*`.
    let source = "
        .org $8000
        nop
        .if * & 1
        .db 0
        .endif
here:   .dw here
";
    assert_eq!(bytes(source), [0xEA, 0x00, 0x02, 0x80]);
    // Already even: nothing added.
    let source = "
        .org $8000
        nop
        nop
        .if * & 1
        .db 0
        .endif
here:   .dw here
";
    assert_eq!(bytes(source), [0xEA, 0xEA, 0x02, 0x80]);
    // The address is the one before the condition's own body, so `*` there is always consistent.
    assert_eq!(bytes(" .org $8000\n .if * = $8000\n .db 7\n .endif\n"), [7]);
    // But code before it can change size with the padding: `lda later` is two bytes if `later`
    // is below $100 and three if not, and the padding decides which. That has no answer.
    assert_eq!(
        codes(" .org $FD\n lda later\n .if * & 1\n .db 0\n .endif\nlater: nop\n"),
        ["E0017"]
    );
    // A constant defined from `*` is an address, not a value known while reading.
    assert_eq!(
        codes(" .org $8000\nhere = *\n .if here = $8000\n .db 1\n .endif\n"),
        ["E0019"]
    );
}

#[test]
fn align_pads_to_a_multiple() {
    assert_eq!(bytes(" .org $8001\n .align 4\n .db 1"), [0, 0, 0, 1]);
    assert_eq!(bytes(" .org $8004\n .align 4\n .db 1"), [1]); // already there
    assert_eq!(bytes(" .org $8001\n .align 2, $EA\n .db 1"), [0xEA, 1]);
    // It follows the layout: the label after it is on the boundary, whatever came before.
    assert_eq!(
        bytes(" .org $8000\n lda later\n .align 8\nlater: .dw later"),
        [0xAD, 0x08, 0x80, 0, 0, 0, 0, 0, 0x08, 0x80]
    );
    assert_eq!(codes(" .align 0\n"), ["E0012"]);
    assert_eq!(codes(" .align 70000\n"), ["E0012"]);
    assert_eq!(codes(" .align\n"), ["E0003"]);
    assert_eq!(codes(" .align 4, 300\n"), ["E0012"]);
}

#[test]
fn binary_operators_group_to_the_left() {
    // Equal precedence is read left to right: (10-3)-2, (100/10)/5, (1<<2)<<1.
    assert_eq!(
        bytes(".db 10-3-2, 100/10/5, 1<<2<<1, 64>>2>>1"),
        [5, 2, 8, 8]
    );
    assert_eq!(bytes(".db 2*3*4, 20-4+1, 7&3&1"), [24, 17, 1]);
}

#[test]
fn only_a_name_in_the_first_column_is_assigned() {
    // `x = 5` at the start of the line defines x; indented, `x` would be an instruction.
    assert_eq!(bytes("x = 5\n .db x"), [5]);
    // (ca65 reads it indented too, as macro bodies are written; asar does not.)
    assert!(codes(" x = 5\n").is_empty());
    assert!(codes(" x := 5\n").is_empty());
    // (`.set` is plain enough to read anywhere, as macro bodies are written.)
    assert!(codes(" x .set 5\n").is_empty());
}

fn with(source: &str, configure: impl FnOnce(&mut Options)) -> (Vec<u8>, Vec<&'static str>) {
    let mut options = Options::default();
    configure(&mut options);
    build(source, &options)
}

#[test]
fn ca65_size_prefixes_force_the_addressing_mode() {
    // `a:` absolute, `f:` long, `z:` direct page; any case. They force a size for a value that
    // would be smaller, and (unlike `<`) leave the value itself alone.
    assert_eq!(
        bytes(" lda a:$12\n lda f:$12\n lda z:$12"),
        [0xAD, 0x12, 0x00, 0xAF, 0x12, 0, 0, 0xA5, 0x12]
    );
    assert_eq!(
        bytes(" lda A:$12,x\n sta F:$12,x"),
        [0xBD, 0x12, 0x00, 0x9F, 0x12, 0, 0]
    );
    // A forced size too small for the value is an error, not a silent cut.
    assert_eq!(codes(" lda z:$1234\n"), ["E0012"]);
    // They are only prefixes in front of an operand: a label `a:` is still a label.
    assert_eq!(bytes("a: nop\n bra a"), [0xEA, 0x80, 0xFD]);
}

#[test]
fn block_moves_may_be_written_with_hashes() {
    let plain = bytes(" mvn $01,$02\n mvp $03,$04");
    assert_eq!(plain, [0x54, 0x02, 0x01, 0x44, 0x04, 0x03]);
    assert_eq!(bytes(" mvn #$01,#$02\n mvp #$03, #$04"), plain);
    assert_eq!(bytes(" mvn #$01,$02\n mvp $03,#$04"), plain);
}

#[test]
fn signature_bytes_need_no_hash() {
    let expected = [0x00, 0x12, 0x02, 0x34, 0x42, 0x56];
    assert_eq!(bytes(" brk $12\n cop $34\n wdm $56"), expected);
    // The `#` form still works.
    assert_eq!(bytes(" brk #$12\n cop #$34\n wdm #$56"), expected);
}

#[test]
fn faraddr_and_the_linkage_directives() {
    assert_eq!(bytes(" .faraddr $123456, 7"), [0x56, 0x34, 0x12, 7, 0, 0]);
    // One file is one program: these are accepted and change nothing.
    let source = "lab: nop\n.export lab: far\n.exportzp z\n.import other: abs\n.global g\n.globalzp h\n .db 1";
    assert_eq!(bytes(source), [0xEA, 1]);
}

#[test]
fn digits_in_a_literal_can_be_ignored() {
    let source = " lda $0012\n lda $000012\n sta $000034,x";
    // By default the digits say what size was meant.
    assert_eq!(
        bytes(source),
        [0xAD, 0x12, 0, 0xAF, 0x12, 0, 0, 0x9F, 0x34, 0, 0]
    );
    // As in ca65, sizing by value alone: all of these fit direct page.
    let (out, errors) = with(source, |o| o.checks.width_hints = false);
    assert!(errors.is_empty());
    assert_eq!(out, [0xA5, 0x12, 0xA5, 0x12, 0x95, 0x34]);
}

#[test]
fn bank_relative_labels_drop_the_bank_in_a_16_bit_operand() {
    use as65c816::layout::{Area, Layout};
    let layout = Layout {
        areas: vec![Area {
            name: "ROM".into(),
            start: 0x01_8000,
            size: 0x100,
            ..Default::default()
        }],
        segments: vec![("CODE".into(), "ROM".into())],
        ..Default::default()
    };
    let source = ".segment \"CODE\"\nlab: nop\n jmp lab\n lda lab\n lda f:lab\n jsl lab\n jml lab\n lda.l lab\n";
    let build_with = |relative: bool| {
        let mut options = Options::default();
        options.linking.layout = Some(layout.clone());
        options.linking.bank_relative_labels = relative;
        build(source, &options)
    };
    // Off (the default): a label above $FFFF needs the long forms (`jmp` becomes `jml`; `jsr` is
    // refused rather than turned into a `jsl` that its `rts` would not match).
    let (out, errors) = build_with(false);
    assert!(errors.is_empty(), "{errors:?}");
    #[rustfmt::skip]
    let long = [
        0xEA, 0x5C, 0, 0x80, 1, 0xAF, 0, 0x80, 1, 0xAF, 0, 0x80, 1,
        0x22, 0, 0x80, 1, 0x5C, 0, 0x80, 1, 0xAF, 0, 0x80, 1,
    ];
    assert_eq!(out, long);
    // On: 16 bits, except where 24 were asked for.
    let (out, errors) = build_with(true);
    assert!(errors.is_empty(), "{errors:?}");
    #[rustfmt::skip]
    let relative = [
        0xEA, 0x4C, 0, 0x80, 0xAD, 0, 0x80, 0xAF, 0, 0x80, 1,
        0x22, 0, 0x80, 1, 0x5C, 0, 0x80, 1, 0xAF, 0, 0x80, 1,
    ];
    assert_eq!(out, relative);
    // A plain constant is not a label: it is sized by its value.
    let (out, errors) = with("c = $018000\n jmp c\n lda c", |o| {
        o.linking.bank_relative_labels = true;
    });
    assert!(errors.is_empty());
    assert_eq!(out, [0x5C, 0, 0x80, 1, 0xAF, 0, 0x80, 1]);
    // `jsr` to a label that needs a bank byte is an error unless the bank is to be dropped.
    let jsr = ".segment \"CODE\"\nlab: nop\n jsr lab\n";
    let mut options = Options::default();
    options.linking.layout = Some(layout);
    assert_eq!(build(jsr, &options).1, ["E0014"]);
    options.linking.bank_relative_labels = true;
    assert_eq!(build(jsr, &options).0, [0xEA, 0x20, 0, 0x80]);
}
