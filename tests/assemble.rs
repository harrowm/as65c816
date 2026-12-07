//! End-to-end: source text in, bytes out.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Assembly, Options, assemble};
use m65c816_isa::disasm::disassemble;
use m65c816_isa::level::CpuLevel;
use m65c816_isa::opcodes::length;

fn run(files: &[(&str, &str)], options: &Options) -> (Assembly, Diagnostics) {
    let mut loader = MemoryLoader::new();
    for (name, text) in files {
        loader.insert(*name, text.as_bytes());
    }
    let mut sink = Diagnostics::new();
    let assembly = assemble(files[0].0, &loader, &mut sink, options);
    (assembly, sink)
}

fn go(source: &str) -> (Assembly, Diagnostics) {
    run(&[("main.s", source)], &Options::default())
}

/// The assembled bytes (raw binary from the lowest address, gaps 0), panicking on any error.
fn bytes(source: &str) -> Vec<u8> {
    let (assembly, diagnostics) = go(source);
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

/// The error codes, in order.
fn codes(source: &str) -> Vec<&'static str> {
    go(source)
        .1
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect()
}

#[test]
fn a_small_program() {
    let program = "
        .org $8000
start:  clc
        xce
        rep #$30        ; 16-bit A and X
        lda #$1234
        ldx #$0010
loop:   sta $2000,x
        dex
        bne loop
        rts
";
    assert_eq!(
        bytes(program),
        [
            0x18, 0xFB, 0xC2, 0x30, 0xA9, 0x34, 0x12, 0xA2, 0x10, 0x00, 0x9D, 0x00, 0x20, 0xCA,
            0xD0, 0xFA, 0x60
        ]
    );
}

#[test]
fn every_opcode_survives_disassemble_then_assemble() {
    for opcode in 0..=255u8 {
        for (m8, x8) in [(true, true), (true, false), (false, true), (false, false)] {
            let encoded = [opcode, 0x34, 0x12, 0x7F];
            let (text, len) = disassemble(
                |a| encoded.get((a - 0x8000) as usize).copied().unwrap_or(0),
                0x8000,
                m8,
                x8,
            );
            assert_eq!(usize::from(len), usize::from(length(opcode, m8, x8)));
            let source = format!(
                ".org $8000\n.{}\n.{}\n {text}\n",
                if m8 { "a8" } else { "a16" },
                if x8 { "i8" } else { "i16" },
            );
            let (assembly, diagnostics) = go(&source);
            assert!(
                assembly.succeeded(),
                "{opcode:02X} m8={m8} x8={x8} `{text}`: {:?}",
                diagnostics
                    .iter()
                    .map(|d| d.message.clone())
                    .collect::<Vec<_>>()
            );
            let mut out = Vec::new();
            RawBinary { fill: 0 }
                .write(&assembly.image, &mut out)
                .unwrap();
            assert_eq!(
                out,
                &encoded[..usize::from(len)],
                "{opcode:02X} m8={m8} x8={x8} `{text}`"
            );
        }
    }
}

#[test]
fn addressing_modes_by_operand_size() {
    assert_eq!(bytes(" lda $12"), [0xA5, 0x12]);
    assert_eq!(bytes(" lda $0012"), [0xAD, 0x12, 0x00]); // four digits: absolute
    assert_eq!(bytes(" lda $000012"), [0xAF, 0x12, 0x00, 0x00]); // six digits: long
    assert_eq!(bytes(" lda $1234"), [0xAD, 0x34, 0x12]);
    assert_eq!(bytes(" lda $123456"), [0xAF, 0x56, 0x34, 0x12]);
    assert_eq!(bytes(" lda 18"), [0xA5, 0x12]); // decimal: no width hint
    assert_eq!(bytes("ZP = $12\n lda ZP"), [0xA5, 0x12]);
    assert_eq!(bytes(" lda !$12"), [0xAD, 0x12, 0x00]);
    assert_eq!(bytes(" lda >$12"), [0xAF, 0x12, 0x00, 0x00]);
    assert_eq!(bytes(" lda <$12"), [0xA5, 0x12]);
    assert_eq!(bytes(" lda.w $12"), [0xAD, 0x12, 0x00]);
    assert_eq!(bytes(" lda.l $12"), [0xAF, 0x12, 0x00, 0x00]);
    assert_eq!(bytes(" lda.b $12"), [0xA5, 0x12]);
    // `<` takes the low byte (as in ca65); the `.b` suffix only asks for direct page, so it checks.
    assert_eq!(bytes(" lda <$1234"), [0xA5, 0x34]);
    assert_eq!(bytes(" ldx <(3-$fa),y"), [0xB6, 0x09]); // -247 is $09 as a low byte
    assert_eq!(codes(" lda.b $1234"), ["E0012"]);
    assert_eq!(codes(" lda $1000000"), ["E0012"]);
    assert_eq!(codes(" lda -1"), ["E0012"]);
}

#[test]
fn indexed_indirect_and_stack_modes() {
    assert_eq!(bytes(" sta $2000,x"), [0x9D, 0x00, 0x20]);
    assert_eq!(bytes(" lda $12,x"), [0xB5, 0x12]);
    assert_eq!(bytes(" ldx $12,y"), [0xB6, 0x12]);
    assert_eq!(bytes(" sta $2000,y"), [0x99, 0x00, 0x20]);
    assert_eq!(bytes(" lda $12,s"), [0xA3, 0x12]);
    assert_eq!(bytes(" lda $123456,x"), [0xBF, 0x56, 0x34, 0x12]);
    assert_eq!(bytes(" lda ($12)"), [0xB2, 0x12]);
    assert_eq!(bytes(" lda ($12,x)"), [0xA1, 0x12]);
    assert_eq!(bytes(" lda ($12),y"), [0xB1, 0x12]);
    assert_eq!(bytes(" lda ($12,s),y"), [0xB3, 0x12]);
    assert_eq!(bytes(" lda [$12]"), [0xA7, 0x12]);
    assert_eq!(bytes(" lda [$12],y"), [0xB7, 0x12]);
    assert_eq!(bytes(" pei ($12)"), [0xD4, 0x12]);
    assert_eq!(bytes(" LDA ( $12 ) , Y"), [0xB1, 0x12]);
    assert_eq!(codes(" stx $2000,y"), ["E0014"]); // there is no STX abs,Y
    assert_eq!(codes(" lda ($1234)"), ["E0014"]);
    assert_eq!(codes(" lda ($12,y)"), ["E0003"]);
    assert!(!codes(" lda [$12,x]").is_empty());
    assert_eq!(codes(" lda $12,q"), ["E0014"]); // `q` is not a register: read as a block move
}

#[test]
fn jumps_and_calls_promote_to_their_long_forms() {
    assert_eq!(bytes(" jmp $1234"), [0x4C, 0x34, 0x12]);
    assert_eq!(bytes(" jmp $123456"), [0x5C, 0x56, 0x34, 0x12]);
    assert_eq!(bytes(" jsr $1234"), [0x20, 0x34, 0x12]);
    // `jmp` can become `jml` (nothing on the stack changes), but `jsr` never becomes `jsl`: the
    // routine's `rts` would pop two bytes where `jsl` pushed three.
    assert_eq!(codes(" jsr $123456"), ["E0014"]);
    assert_eq!(bytes(" jsl $123456"), [0x22, 0x56, 0x34, 0x12]);
    assert_eq!(bytes(" jml $1234"), [0x5C, 0x34, 0x12, 0x00]);
    assert_eq!(bytes(" jsl $1234"), [0x22, 0x34, 0x12, 0x00]);
    assert_eq!(bytes(" jmp.l $1234"), [0x5C, 0x34, 0x12, 0x00]);
    assert_eq!(bytes(" jmpl $1234"), [0x5C, 0x34, 0x12, 0x00]);
    assert_eq!(bytes(" jsrl $1234"), [0x22, 0x34, 0x12, 0x00]);
    assert_eq!(bytes(" jmp ($1234)"), [0x6C, 0x34, 0x12]);
    assert_eq!(bytes(" jmp ($12)"), [0x6C, 0x12, 0x00]);
    assert_eq!(bytes(" jmp ($1234,x)"), [0x7C, 0x34, 0x12]);
    assert_eq!(bytes(" jsr ($1234,x)"), [0xFC, 0x34, 0x12]);
    assert_eq!(bytes(" jml [$1234]"), [0xDC, 0x34, 0x12]);
    assert_eq!(bytes(" jmp [$1234]"), [0xDC, 0x34, 0x12]);
}

#[test]
fn block_moves_take_source_then_destination() {
    // `mvn src,dst` encodes the destination bank first.
    assert_eq!(bytes(" mvn $7e,$7f"), [0x54, 0x7F, 0x7E]);
    assert_eq!(bytes(" mvp $01,$02"), [0x44, 0x02, 0x01]);
    assert_eq!(codes(" mvn $100,$7f"), ["E0012"]);
    assert_eq!(codes(" lda $7e,$7f"), ["E0014"]);
}

#[test]
fn accumulator_forms_and_aliases() {
    assert_eq!(bytes(" asl a"), [0x0A]);
    assert_eq!(bytes(" ASL A"), [0x0A]);
    assert_eq!(bytes(" asl"), [0x0A]);
    assert_eq!(bytes(" inc a"), [0x1A]);
    assert_eq!(bytes(" ina"), [0x1A]);
    assert_eq!(bytes(" dea"), [0x3A]);
    assert_eq!(bytes(" dec"), [0x3A]);
    assert_eq!(bytes(" swa"), [0xEB]);
    assert_eq!(bytes(" tad"), [0x5B]);
    assert_eq!(bytes(" tda"), [0x7B]);
    assert_eq!(bytes(" tas"), [0x1B]);
    assert_eq!(bytes(" tsa"), [0x3B]);
    assert_eq!(bytes(" cpa #1"), [0xC9, 0x01]);
    assert_eq!(bytes("x: blt x"), [0x90, 0xFE]);
    assert_eq!(bytes("x: bge x"), [0xB0, 0xFE]);
    assert_eq!(codes(" lda"), ["E0003"]);
    assert_eq!(codes(" nop #1"), ["E0014"]);
}

#[test]
fn immediate_width_follows_rep_sep_and_directives() {
    assert_eq!(bytes(" lda #$12"), [0xA9, 0x12]);
    assert_eq!(bytes(".a16\n lda #$1234"), [0xA9, 0x34, 0x12]);
    assert_eq!(bytes(".a16\n.a8\n lda #$12"), [0xA9, 0x12]);
    assert_eq!(
        bytes(" rep #$20\n lda #$1234"),
        [0xC2, 0x20, 0xA9, 0x34, 0x12]
    );
    assert_eq!(
        bytes(" rep #$20\n sep #$20\n lda #$12"),
        [0xC2, 0x20, 0xE2, 0x20, 0xA9, 0x12]
    );
    assert_eq!(
        bytes(" rep #$10\n ldx #$1234"),
        [0xC2, 0x10, 0xA2, 0x34, 0x12]
    );
    assert_eq!(bytes(" rep #$10\n lda #$12"), [0xC2, 0x10, 0xA9, 0x12]); // X does not widen A
    assert_eq!(bytes(" rep #$20\n ldx #$12"), [0xC2, 0x20, 0xA2, 0x12]); // A does not widen X
    assert_eq!(
        bytes(" rep #$30\n lda #$1234\n ldx #$5678"),
        [0xC2, 0x30, 0xA9, 0x34, 0x12, 0xA2, 0x78, 0x56]
    );
    assert_eq!(bytes(" rep #$01\n lda #$12"), [0xC2, 0x01, 0xA9, 0x12]); // carry only
    assert_eq!(bytes(".i16\n ldy #$1234"), [0xA0, 0x34, 0x12]);
    assert_eq!(bytes(".i16\n.i8\n ldy #$12"), [0xA0, 0x12]);
    assert_eq!(codes(" lda #$1234"), ["E0012"]); // 8-bit A
    assert_eq!(codes(" lda #-129"), ["E0012"]);
    assert_eq!(bytes(" lda #-1"), [0xA9, 0xFF]);
    assert_eq!(bytes(" lda #<$1234"), [0xA9, 0x34]);
    assert_eq!(bytes(" lda #>$1234"), [0xA9, 0x12]);
    assert_eq!(bytes(" lda #^$123456"), [0xA9, 0x12]);
    assert_eq!(codes(" sta #1"), ["E0014"]);
}

#[test]
fn branches() {
    assert_eq!(bytes("loop: bra loop"), [0x80, 0xFE]);
    assert_eq!(
        bytes(" beq skip\n nop\nskip: nop"),
        [0xF0, 0x01, 0xEA, 0xEA]
    );
    assert_eq!(bytes(".org $8000\n bra *+4"), [0x80, 0x02]);
    assert_eq!(bytes("x: brl x"), [0x82, 0xFD, 0xFF]);
    assert_eq!(bytes("x: per x"), [0x62, 0xFD, 0xFF]);
    // The farthest a short branch reaches: 127 bytes forward.
    let program = ".org $8000\n bne far\n .ds 127\nfar: nop";
    assert_eq!(bytes(program)[..2], [0xD0, 0x7F]);
}

#[test]
fn bra_grows_to_brl_when_the_target_is_too_far() {
    let out = bytes(".org $8000\n bra far\n .ds 200\nfar: nop");
    assert_eq!(out[..3], [0x82, 0xC8, 0x00]); // BRL +200
    assert_eq!(out.len(), 3 + 200 + 1);
    // Backwards too.
    let out = bytes(".org $8000\nnear: nop\n .ds 200\n bra near");
    assert_eq!(out[201..204], [0x82, 0x34, 0xFF]); // BRL -204
    // A conditional branch has no long form: that is an error with advice.
    let (assembly, diagnostics) = go(".org $8000\n beq far\n .ds 200\nfar: nop");
    assert!(!assembly.succeeded());
    let message = &diagnostics.iter().next().unwrap().message;
    assert!(
        message.contains("beq") || message.contains("BEQ"),
        "{message}"
    );
    assert_eq!(codes(".org $8000\n beq far\n .ds 200\nfar: nop"), ["E0015"]);
    assert_eq!(
        codes(".org $8000\n brl far\n .org $20000\nfar: nop"),
        ["E0015"]
    );
}

#[test]
fn growth_ripples_through_later_code() {
    // The `bra` grows to `brl`, which pushes `target` further: everything still lines up.
    let program = ".org $8000\n bra target\n .ds 125\n bra target\ntarget: nop";
    let out = bytes(program);
    assert_eq!(out[0], 0x80); // 3 + 125 + 2 + ... fits short? it is 127 bytes away: short
    let program = ".org $8000\n bra target\n .ds 126\n bra target\ntarget: nop";
    let out = bytes(program);
    // The first branch is now 128 bytes away from the target: long. The second is short.
    assert_eq!(out[0], 0x82);
    assert_eq!(out.len(), 3 + 126 + 2 + 1);
    assert_eq!(out[3 + 126], 0x80);
}

#[test]
fn forward_references_pick_the_smallest_form_that_fits() {
    assert_eq!(bytes("later = $20\n lda later"), [0xA5, 0x20]);
    assert_eq!(bytes(" lda later\nlater = $20"), [0xA5, 0x20]);
    assert_eq!(
        bytes(".org $8000\n lda later\nlater: nop"),
        [0xAD, 0x03, 0x80, 0xEA]
    );
    assert_eq!(
        bytes(".org $8000\n jmp later\nlater: nop"),
        [0x4C, 0x03, 0x80, 0xEA]
    );
    assert_eq!(
        bytes(".org $12_8000\n jmp later\nlater: nop"),
        [0x5C, 0x04, 0x80, 0x12, 0xEA]
    );
    assert_eq!(
        bytes(".org $8000\n lda later,x\nlater: nop"),
        [0xBD, 0x03, 0x80, 0xEA]
    );
}

#[test]
fn symbols() {
    let (assembly, _) = go(".org $8000\nstart: nop\nend: nop\nsize = end-start");
    assert_eq!(assembly.symbols["start"], 0x8000);
    assert_eq!(assembly.symbols["end"], 0x8001);
    assert_eq!(assembly.symbols["size"], 1);
    assert_eq!(bytes("start nop"), [0xEA]); // a label in column 0 needs no colon
}

#[test]
fn data_directives() {
    assert_eq!(bytes(".db 1,2,\"hi\",'a'"), [1, 2, b'h', b'i', b'a']);
    assert_eq!(bytes(".byte 255, -128"), [0xFF, 0x80]);
    assert_eq!(bytes(".dw $1234, -1"), [0x34, 0x12, 0xFF, 0xFF]);
    assert_eq!(bytes(".word label\nlabel:"), [0x02, 0x00]);
    assert_eq!(bytes(".dl $123456"), [0x56, 0x34, 0x12]);
    assert_eq!(bytes(".long $ffffff"), [0xFF, 0xFF, 0xFF]);
    assert_eq!(bytes(".ds 3,$ff"), [0xFF, 0xFF, 0xFF]);
    assert_eq!(bytes(".db 9\n.ds 2\n.db 9"), [9, 0, 0, 9]);
    assert_eq!(bytes(".db \"a\\n\\t\\\\\\\"\""), [b'a', 10, 9, b'\\', b'"']);
    assert_eq!(codes(".db 256"), ["E0012"]);
    assert_eq!(codes(".db -129"), ["E0012"]);
    assert_eq!(codes(".dw 65536"), ["E0012"]);
    assert_eq!(codes(".dl $1000000"), ["E0012"]);
    assert_eq!(codes(".dw \"no\""), ["E0003"]);
    assert_eq!(codes(".ds -1"), ["E0012"]);
    assert_eq!(codes(".ds 1,256"), ["E0012"]);
    assert_eq!(codes(".db"), ["E0003"]);
    assert_eq!(codes(".bogus 1"), ["E0002"]);
}

#[test]
fn expressions() {
    assert_eq!(bytes("x = 2+3*4\n.db x"), [14]);
    assert_eq!(bytes(".db (1+2)*3"), [9]);
    assert_eq!(bytes(".db 7/2, 10-3-2"), [3, 5]);
    assert_eq!(
        bytes(".db $f0 | $0f, $ff & $0f, $ff ^ $0f"),
        [0xFF, 0x0F, 0xF0]
    );
    assert_eq!(bytes(".db 1<<4, 256>>4"), [16, 16]);
    assert_eq!(bytes(".db <$1234, >$1234, ^$123456"), [0x34, 0x12, 0x12]);
    assert_eq!(bytes(".db -1, ~0"), [0xFF, 0xFF]);
    assert_eq!(bytes(".db %1010, 0b11, 0x1f, 1_0"), [10, 3, 31, 10]);
    assert_eq!(bytes(".org $8000\n.dw *\n.dw *"), [0x00, 0x80, 0x02, 0x80]);
    assert_eq!(bytes("a = 1\nb = a+1\n.db b"), [2]);
    assert_eq!(codes(".db 1+"), ["E0001"]);
    assert_eq!(codes(".db 1/0"), ["E0016"]);
    assert_eq!(codes(".db 1<<64"), ["E0016"]);
    assert_eq!(codes(".db 99999999999999999999"), ["E0006"]);
}

#[test]
fn origins_and_gaps() {
    assert_eq!(bytes(".org $8000\n.db 1\n.org $8003\n.db 2"), [1, 0, 0, 2]);
    let (assembly, _) = go(".org $8000\n.db 1\n.org $9000\n.db 2");
    let starts: Vec<_> = assembly
        .image
        .segments()
        .iter()
        .map(|s| s.address)
        .collect();
    assert_eq!(starts, [0x8000, 0x9000]);
    assert_eq!(codes(".org $1000000"), ["E0012"]);
    assert_eq!(codes(".org -1"), ["E0012"]);
    assert_eq!(codes(".org $8000\n.db 1\n.org $8000\n.db 2"), ["E0018"]);
    assert_eq!(codes(".org $ffffff\n.db 1,2"), ["E0018"]);
}

#[test]
fn includes_and_binary_data() {
    let files = [
        (
            "main.s",
            " .include \"lib/defs.s\"\n .db value\n .incbin \"blob.bin\", 1, 2\n .incbin \"blob.bin\"\n",
        ),
        ("lib/defs.s", "value = 7\n .include \"more.s\"\n"),
        ("lib/more.s", " .db 99\n"),
        ("blob.bin", "\x01\x02\x03\x04"),
    ];
    let (assembly, diagnostics) = run(&files, &Options::default());
    assert!(
        assembly.succeeded(),
        "{:?}",
        diagnostics
            .iter()
            .map(|d| d.message.clone())
            .collect::<Vec<_>>()
    );
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    assert_eq!(out, [99, 7, 2, 3, 1, 2, 3, 4]);
    assert_eq!(assembly.files.len(), 3);
    assert_eq!(assembly.files[1].name, "lib/defs.s");
}

#[test]
fn include_errors() {
    let missing = run(&[("main.s", " .include \"nope.s\"")], &Options::default());
    assert_eq!(
        missing.1.iter().map(|d| d.code).collect::<Vec<_>>(),
        ["E0004"]
    );
    let cycle = run(&[("main.s", " .include \"main.s\"")], &Options::default());
    assert_eq!(
        cycle.1.iter().map(|d| d.code).collect::<Vec<_>>(),
        ["E0005"]
    );
    let mutual = run(
        &[("a.s", " .include \"b.s\""), ("b.s", " .include \"a.s\"")],
        &Options::default(),
    );
    assert_eq!(
        mutual.1.iter().map(|d| d.code).collect::<Vec<_>>(),
        ["E0005"]
    );
    let range = run(
        &[("main.s", " .incbin \"d.bin\",3,5"), ("d.bin", "abcd")],
        &Options::default(),
    );
    assert_eq!(
        range.1.iter().map(|d| d.code).collect::<Vec<_>>(),
        ["E0004"]
    );
    let offset = run(
        &[("main.s", " .incbin \"d.bin\",9"), ("d.bin", "abcd")],
        &Options::default(),
    );
    assert_eq!(
        offset.1.iter().map(|d| d.code).collect::<Vec<_>>(),
        ["E0004"]
    );
    let text = run(
        &[("main.s", " .include \"bad.s\""), ("bad.s", "")],
        &Options::default(),
    );
    assert!(text.0.succeeded());
    assert_eq!(codes(" .include nope"), ["E0003"]);
    assert_eq!(codes(" .incbin \"x\", -1"), ["E0003"]);
    assert_eq!(codes(" .incbin \"x\", y"), ["E0003"]);
    // An include chain deeper than the limit is refused, not followed forever.
    let mut chain: Vec<(String, String)> = (0..40)
        .map(|i| (format!("f{i}.s"), format!(" .include \"f{}.s\"", i + 1)))
        .collect();
    chain.push(("f40.s".into(), String::new()));
    let files: Vec<(&str, &str)> = chain
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let deep = run(&files, &Options::default());
    assert_eq!(deep.1.iter().map(|d| d.code).collect::<Vec<_>>(), ["E0005"]);
}

#[test]
fn errors_have_codes_and_spans() {
    assert_eq!(codes(" foo"), ["E0002"]);
    assert_eq!(codes(" lda nowhere"), ["E0011"]);
    assert_eq!(codes("x: nop\nx: nop"), ["E0010"]);
    assert_eq!(codes("x = 1\nx = 2"), ["E0010"]);
    let unclosed = codes(" lda (");
    assert!(
        !unclosed.is_empty() && unclosed.iter().all(|&c| c == "E0001"),
        "{unclosed:?}"
    );
    assert_eq!(codes(" lda.q $12"), ["E0003"]);
    assert_eq!(codes(" wdm"), ["E0003"]);
    let (assembly, diagnostics) = go("nop\n lda nowhere\n");
    assert!(!assembly.succeeded());
    assert_eq!(assembly.errors, 1);
    let span = diagnostics.iter().next().unwrap().span.unwrap();
    let file = &assembly.files[span.file.0 as usize];
    assert_eq!(file.name, "main.s");
    assert_eq!(file.line_col(span.start), (2, 2));
    assert_eq!(file.line_col(0), (1, 1));
    assert_eq!(file.line_col(4), (2, 1));
    assert_eq!(file.line_col(9999), (3, 1)); // past the end: clamped
}

#[test]
fn syntax_errors_stop_before_layout() {
    // A syntax error is reported once, and no layout errors are piled on top of it.
    let (assembly, diagnostics) = go(" lda (\n lda nowhere\n");
    assert!(!assembly.succeeded());
    assert!(diagnostics.iter().all(|d| d.code == "E0001"));
    assert!(assembly.image.is_empty());
}

#[test]
fn cpu_levels_refuse_instructions_they_lack() {
    let for_cpu = |cpu, source: &str| {
        let mut options = Options::default();
        options.cpu = cpu;
        let (assembly, diagnostics) = run(&[("main.s", source)], &options);
        (
            assembly.succeeded(),
            diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        for_cpu(
            CpuLevel::Nmos6502,
            " lda #1\n sta $12,x\n jmp ($1234)\n rts"
        ),
        (true, vec![])
    );
    assert_eq!(
        for_cpu(CpuLevel::Nmos6502, " bra x\nx: nop"),
        (false, vec!["E0013"])
    );
    assert_eq!(for_cpu(CpuLevel::Nmos6502, " phx"), (false, vec!["E0013"]));
    assert_eq!(
        for_cpu(CpuLevel::Nmos6502, " lda ($12)"),
        (false, vec!["E0013"])
    );
    assert_eq!(
        for_cpu(CpuLevel::Cmos65C02, " bra x\nx: phx\n lda ($12)\n stz $12"),
        (true, vec![])
    );
    assert_eq!(for_cpu(CpuLevel::Cmos65C02, " xce"), (false, vec!["E0013"]));
    assert_eq!(
        for_cpu(CpuLevel::Cmos65C02, " lda $123456"),
        (false, vec!["E0013"])
    );
    assert_eq!(
        for_cpu(CpuLevel::W65C816, " xce\n lda $123456"),
        (true, vec![])
    );
}

#[test]
fn case_does_not_matter_for_instructions_and_directives_but_does_for_symbols() {
    assert_eq!(
        bytes(" LDA #$12\n Lda #$12\n .DB 1"),
        [0xA9, 0x12, 0xA9, 0x12, 1]
    );
    assert_eq!(codes("Foo: nop\n bra foo"), ["E0011"]);
}

#[test]
fn comments_blank_lines_and_line_endings() {
    assert_eq!(
        bytes("; just a comment\n\n   \n nop ; trailing\r\n\tnop\r\n"),
        [0xEA, 0xEA]
    );
    assert_eq!(bytes(""), Vec::<u8>::new());
}

#[test]
fn an_assembled_program_runs_on_the_emulator() {
    use m65c816::{Cpu, RamBus};
    // Sum 1..=10 into $10/$11, in native mode with 16-bit registers.
    let program = "
        .org $0200
        clc
        xce
        rep #$30
        lda #0
        ldx #20
loop:   clc
        adc table-2,x
        dex
        dex
        bne loop
        sta $10
        stp
table:  .dw 1,2,3,4,5,6,7,8,9,10
";
    let (assembly, diagnostics) = go(program);
    assert!(
        assembly.succeeded(),
        "{:?}",
        diagnostics
            .iter()
            .map(|d| d.message.clone())
            .collect::<Vec<_>>()
    );
    let mut bus = RamBus::new();
    for segment in assembly.image.segments() {
        let start = segment.address as usize;
        bus.memory[start..start + segment.bytes.len()].copy_from_slice(&segment.bytes);
    }
    bus.memory[0xFFFC] = 0x00;
    bus.memory[0xFFFD] = 0x02;
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    for _ in 0..1000 {
        if cpu.is_stopped() {
            break;
        }
        cpu.step(&mut bus);
    }
    assert!(cpu.is_stopped(), "the program did not reach STP");
    assert_eq!(u16::from_le_bytes([bus.memory[0x10], bus.memory[0x11]]), 55);
}

#[test]
fn more_error_paths() {
    assert_eq!(codes("x = nowhere"), ["E0011"]);
    assert_eq!(codes(".org nowhere"), ["E0011"]);
    assert_eq!(codes(".ds nowhere"), ["E0011"]);
    assert_eq!(codes(".ds 1, nowhere"), ["E0011"]);
    assert_eq!(codes(" lda ($12,q)"), ["E0003"]);
    assert_eq!(codes(" lda #\"a\""), ["E0003"]);
    assert_eq!(codes(" .incbin \"missing.bin\""), ["E0004"]);
    assert_eq!(codes(".org 1,2"), ["E0003"]);
    assert_eq!(codes(".ds 1,2,3"), ["E0003"]);
    assert_eq!(codes(".db"), ["E0003"]);
    assert_eq!(codes(".a8 1"), ["E0003"]);
    // Equates that chase each other never settle.
    assert_eq!(codes("a = b+1\nb = a"), ["E0017"]);
}

#[test]
fn argument_count_messages() {
    let message = |source: &str| go(source).1.iter().next().unwrap().message.clone();
    assert_eq!(message(".org 1,2"), "`.org` takes 1 argument(s), not 2");
    assert_eq!(
        message(".ds 1,2,3"),
        "`.ds` takes 1 to 2 argument(s), not 3"
    );
    assert_eq!(message(".db"), "`.db` takes at least 1 argument(s), not 0");
}

#[test]
fn small_forms() {
    assert_eq!(bytes(" brk"), [0x00, 0x00]);
    assert_eq!(bytes(" cop"), [0x02, 0x00]);
    assert_eq!(bytes(" brk #$12"), [0x00, 0x12]);
    assert_eq!(bytes(".db +5"), [5]);
    assert_eq!(bytes(".ds later\nlater = 2"), [0, 0]); // a size that is defined further down
}

#[test]
fn an_include_that_is_not_utf8_is_refused() {
    let mut loader = MemoryLoader::new();
    loader
        .insert("main.s", &b" .include \"bad.s\""[..])
        .insert("bad.s", vec![0xFF, 0xFE]);
    let mut sink = Diagnostics::new();
    let assembly = assemble("main.s", &loader, &mut sink, &Options::default());
    assert!(!assembly.succeeded());
    assert_eq!(sink.iter().map(|d| d.code).collect::<Vec<_>>(), ["E0004"]);
    assert!(sink.iter().next().unwrap().message.contains("UTF-8"));
}

fn warnings(source: &str) -> Vec<String> {
    let (_, sink) = go(source);
    sink.iter()
        .filter(|d| d.severity == as65c816::diag::Severity::Warning)
        .map(|d| format!("{} {}", d.code, d.message))
        .collect()
}

#[test]
fn a_branch_that_changes_the_width_warns() {
    let w = warnings(" rep #$20\n.a16\nl: nop\n sep #$20\n bra l");
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].starts_with("W0001") && w[0].contains("M at 8 bits") && w[0].contains("16 bits"));
    let w = warnings(" rep #$10\nl: nop\n sep #$10\n jmp l");
    assert!(w[0].contains("X at 8 bits"), "{w:?}");
}

#[test]
fn matching_or_unknown_widths_do_not_warn() {
    assert!(warnings(" rep #$20\nl: nop\n bra l").is_empty());
    // A label after a `rts` is reached by others: its widths are not known.
    assert!(warnings(" rts\nl: nop\n rep #$20\n bra l").is_empty());
    // ... until a directive says.
    assert!(warnings(" rts\n.a16\n.i16\nl: nop\n sep #$30\n bra l").len() == 2);
    // Forward targets, and plain jumps to external/equate names.
    assert!(warnings(" bra f\n nop\nf: nop").is_empty());
    assert!(warnings(" sep #$30\n bne l\nl: nop").is_empty());
}

#[test]
fn random_bytes_disassemble_and_reassemble_identically() {
    use as65c816::disasm::{DisasmOptions, disassemble_bytes};
    // A small deterministic generator, so a failure can be reproduced.
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as u8
    };
    for round in 0..40 {
        let bytes: Vec<u8> = (0..2000).map(|_| next()).collect();
        let (m8, x8) = (round % 2 == 0, round % 3 != 0);
        let options = DisasmOptions {
            origin: 0x8000,
            m8,
            x8,
            ..Default::default()
        };
        let text = disassemble_bytes(&bytes, &options);
        let (assembly, sink) = go(&text);
        let errors: Vec<_> = sink.iter().map(|d| (d.code, &d.message)).collect();
        assert!(assembly.succeeded(), "round {round}: {errors:?}");
        let mut out = Vec::new();
        RawBinary { fill: 0 }
            .write(&assembly.image, &mut out)
            .unwrap();
        assert_eq!(
            out, bytes,
            "round {round} did not reassemble to the same bytes"
        );
    }
}

#[test]
fn long_branches_wrap_within_the_bank_like_the_cpu() {
    // From $8003, $0002 is 32769 bytes back: out of range directly, but the CPU wraps at 64 KB.
    assert_eq!(bytes(".org $8000\n brl $0002"), [0x82, 0xFF, 0x7F]);
    assert_eq!(bytes(".org $8000\n bra $0002"), [0x82, 0xFF, 0x7F]); // promoted
    // Another bank is never reachable.
    assert_eq!(codes(".org $8000\n brl $018000"), ["E0015"]);
    assert_eq!(codes(".org $8000\n bne $0002"), ["E0015"]);
}

#[test]
fn the_readme_example_works() {
    // The library example from the README.
    let mut files = MemoryLoader::new();
    files.insert("main.s", &b".org $8000\n lda #1\n rts\n"[..]);
    let mut diagnostics = Diagnostics::new();
    let assembly = assemble("main.s", &files, &mut diagnostics, &Options::default());
    assert!(assembly.succeeded());
    let mut bytes = Vec::new();
    RawBinary::default()
        .write(&assembly.image, &mut bytes)
        .unwrap();
    assert_eq!(bytes, [0xA9, 0x01, 0x60]);
}

#[test]
fn the_readme_language_tour_assembles() {
    let source = "
        .org $8000
reset:  sei
        clc
        xce
        rep #$30
        lda #$1234
        sta $7e0000
        lda $12
        lda $0012
        lda <$0012
        lda !$12
        lda >$12
        sep #$30
@loop:  bra @loop
        jmp reset
";
    let (assembly, sink) = go(source);
    let errors: Vec<_> = sink.iter().map(|d| &d.message).collect();
    assert!(assembly.succeeded(), "{errors:?}");
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    assert_eq!(
        out,
        [
            0x78, 0x18, 0xFB, 0xC2, 0x30, 0xA9, 0x34, 0x12, // sei clc xce rep lda #
            0x8F, 0x00, 0x00, 0x7E, // sta long
            0xA5, 0x12, // lda dp
            0xAD, 0x12, 0x00, // lda abs
            0xA5, 0x12, // lda <$0012 : forced direct page
            0xAD, 0x12, 0x00, // lda !$12
            0xAF, 0x12, 0x00, 0x00, // lda >$12
            0xE2, 0x30, // sep
            0x80, 0xFE, // bra @loop
            0x4C, 0x00, 0x80, // jmp reset
        ]
    );
}
