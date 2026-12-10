//! The formatter must not change what a program assembles to, and must be idempotent.

use as65c816::diag::Diagnostics;
use as65c816::disasm::{DisasmOptions, disassemble_bytes};
use as65c816::format::format_source;
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

/// What a source assembles to: its bytes and its symbols.
fn result(source: &str) -> (Vec<u8>, Vec<(String, i64)>) {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("main.s", &loader, &mut sink, &linear());
    assert!(
        assembly.succeeded(),
        "{:?}\n{source}",
        sink.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    (out, assembly.symbols.into_iter().collect())
}

fn check(source: &str) {
    let formatted = format_source(source);
    assert_eq!(
        format_source(&formatted),
        formatted,
        "not idempotent:\n{formatted}"
    );
    assert_eq!(
        result(source),
        result(&formatted),
        "changed the result:\n{formatted}"
    );
}

const EVERYTHING: &str = r#"
; A program that uses most of the language.
LIMIT=$10+2   ; a constant
.org   $8000
.macro   load  reg, value
  lda #value
.endm
.macro twice n
   .db n,n
.endm
.struct Point
 x: .word
 y: .word
.endstruct
.enum Mode
idle
busy = 5
.endenum
Start:   REP #$30
   .a16
   .i16
   load 0, $1234
   JMP.W   ( $1000 , X )
   lda [ $20 ] , y
   mvn $01 , $02
   sta   $2100 ; store
@local:   bra   @local
   .if  LIMIT > 5
   .twice  1
   .else
   .db 9
   .endif
   .rept 2
   nop
   .endr
   .db Point::y , Mode::busy , "a,b", 'c'
   .dw Start, Start+1
  lda #<Start
  lda #>Start
  lda #^Start


  jsr Start
  rts
"#;

#[test]
fn a_program_that_uses_everything() {
    check(EVERYTHING);
}

#[test]
fn random_disassembly_formats_without_changing_meaning() {
    let mut state = 0xDEAD_BEEF_CAFE_F00Du64;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as u8
    };
    for round in 0..20 {
        let bytes: Vec<u8> = (0..1500).map(|_| next()).collect();
        let options = DisasmOptions {
            origin: 0x8000,
            annotate: round % 2 == 0,
            ..Default::default()
        };
        check(&disassemble_bytes(&bytes, &options));
    }
}

#[test]
fn already_formatted_text_is_unchanged() {
    let once = format_source(EVERYTHING);
    assert_eq!(format_source(&once), once);
    assert!(once.contains("    load 0,$1234"), "{once}");
    assert!(once.contains("LIMIT = $10+2"), "{once}");
    assert!(once.contains("    jmp.w ($1000,x)"), "{once}");
    assert!(once.contains("    lda [$20],y"), "{once}");
}

/// ca65 follows `rep` and `sep` in the order they are written, and these programs rely on it.
fn linear() -> Options {
    let mut options = Options::default();
    options.checks.linear_widths = true;
    options
}
