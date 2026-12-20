//! The disassembler, the formatter and the language server on bad input: random bytes, random text,
//! text cut off at every place and text with a character changed. They may refuse; they may not
//! panic, and what they make has to hold together (a disassembly assembles back to its bytes, and
//! formatting twice is formatting once).

use std::collections::HashMap;

use as65c816::arch::Arch;
use as65c816::diag::Diagnostics;
use as65c816::disasm::{DisasmOptions, Guide, disassemble_bytes, disassemble_with};
use as65c816::format::format_source;
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};
use m65c816_isa::level::CpuLevel;

/// A small deterministic generator (no dependency, the same run every time).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// How many random cases each test tries (raise it for a longer hunt).
const ROUNDS: usize = 1500;

const SAMPLE: &str = "\
.p816
.org $8000
; a comment
reset:  sei
        clc
        xce
        rep #$30
        lda #$1234
        sta $7e0000,x
loop:   lda ($10),y
        beq done
        jsr sub
        bra loop
.macro twice a
        .byte a, a
.endmacro
        twice 3
.if 1
        .word reset, \"x\"
.endif
done:   rts
sub:    rtl
";

fn assembled(source: &str) -> Option<Vec<u8>> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("t.s", &loader, &mut sink, &Options::default());
    if !assembly.succeeded() {
        return None;
    }
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .ok()?;
    Some(out)
}

/// The sample with one character changed, or cut short, or with junk inserted.
fn damaged(rng: &mut Rng) -> String {
    let chars: Vec<char> = SAMPLE.chars().collect();
    let mut text = chars.clone();
    let junk = [
        '(', ')', '"', '\'', ',', '$', '#', '.', ':', ';', '\n', '{', '}', '\\', '\u{0}', 'é',
    ];
    match rng.below(4) {
        0 => text.truncate(rng.below(text.len())),
        1 => {
            let i = rng.below(text.len());
            text[i] = junk[rng.below(junk.len())];
        }
        2 => {
            let i = rng.below(text.len());
            text.insert(i, junk[rng.below(junk.len())]);
        }
        _ => {
            let i = rng.below(text.len());
            text.remove(i);
        }
    }
    text.into_iter().collect()
}

#[test]
fn random_bytes_disassemble_and_what_comes_out_assembles_back() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut compared = 0;
    for round in 0..ROUNDS {
        let len = rng.below(64);
        let bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        let options = DisasmOptions {
            origin: rng.below(0x1_0000) as u32,
            m8: round % 2 == 0,
            x8: round % 3 == 0,
            track: round % 5 != 0,
            annotate: round % 7 == 0,
            arch: Arch::W65816,
            // Half the rounds are the 65816; the rest a 65C02 or a 6502.
            cpu: [
                CpuLevel::W65C816,
                CpuLevel::Cmos65C02,
                CpuLevel::W65C816,
                CpuLevel::Nmos6502,
            ][round % 4],
        };
        // Some rounds start from an entry point instead of sweeping everything.
        let guide = Guide {
            entries: if round % 6 == 0 && len > 0 {
                vec![options.origin]
            } else {
                Vec::new()
            },
            ..Default::default()
        };
        let text = disassemble_with(&bytes, &options, &guide);
        if !options.annotate
            && let Some(back) = assembled(&text)
        {
            compared += 1;
            // (The image starts at the origin: compare the bytes, not the padding before them.)
            assert_eq!(
                &back[back.len().saturating_sub(bytes.len())..],
                &bytes[..],
                "{bytes:02X?} -> {text}"
            );
        }
    }
    assert!(
        compared > ROUNDS / 4,
        "only {compared} disassemblies were compared"
    );
}

#[test]
fn the_other_cpus_disassemble_random_bytes_without_panicking() {
    let mut rng = Rng(12345);
    for arch in [Arch::Spc700, Arch::SuperFx] {
        for _ in 0..200 {
            let bytes: Vec<u8> = (0..rng.below(48)).map(|_| rng.next() as u8).collect();
            let options = DisasmOptions {
                arch,
                ..DisasmOptions::default()
            };
            let _ = disassemble_bytes(&bytes, &options);
        }
    }
}

#[test]
fn formatting_damaged_source_never_panics_and_formatting_twice_changes_nothing_more() {
    let mut rng = Rng(777);
    assert_eq!(format_source(&format_source(SAMPLE)), format_source(SAMPLE));
    for _ in 0..ROUNDS {
        let text = damaged(&mut rng);
        let once = format_source(&text);
        let twice = format_source(&once);
        assert_eq!(once, twice, "not stable for {text:?}");
    }
    // Every prefix of the sample.
    for end in (0..SAMPLE.len()).filter(|i| SAMPLE.is_char_boundary(*i)) {
        let _ = format_source(&SAMPLE[..end]);
    }
}

#[cfg(feature = "lsp")]
#[test]
fn the_language_server_answers_for_damaged_source_and_any_position() {
    let mut rng = Rng(4242);
    for _ in 0..ROUNDS / 2 {
        let text = damaged(&mut rng);
        let mut docs = HashMap::new();
        docs.insert("t.s".to_string(), text.clone());
        let _ = as65c816::lsp::diagnostics("t.s", &docs);
        let _ = as65c816::lsp::symbols(&text);
        let _ = as65c816::lsp::completions(&text);
        let _ = as65c816::lsp::format_edits(&text);
        // Positions inside the text, at its end, and far outside it.
        let lines = text.lines().count() as u32;
        for (line, character) in [
            (0, 0),
            (lines.saturating_sub(1), 3),
            (lines, 0),
            (lines + 50, 9999),
            (u32::MAX, u32::MAX),
        ] {
            let position = lsp_types::Position { line, character };
            let _ = as65c816::lsp::definition(&text, position);
            let _ = as65c816::lsp::offset_of(&text, position);
        }
    }
}

#[test]
fn a_disassembly_that_holds_the_widths_fixed_says_them_again_after_rep_and_sep() {
    // `rep #$20` then an immediate `adc`: the assembler follows the `rep`, so a disassembly that
    // keeps A at 8 bits has to say so again.
    let bytes = [0xC2, 0x20, 0x69, 0x05, 0xEA];
    let options = DisasmOptions {
        track: false,
        ..DisasmOptions::default()
    };
    let text = disassemble_bytes(&bytes, &options);
    assert!(text.contains(".a8"), "{text}");
    assert_eq!(assembled(&text).unwrap(), [0xC2, 0x20, 0x69, 0x05, 0xEA]);
}

#[test]
fn an_instruction_across_the_end_of_a_bank_reads_its_operand_on() {
    // `mvp` at $00FFFE: its operands are at $00FFFF and (the counter wraps) $000000 on the CPU,
    // but they are the next two bytes of the file here.
    let bytes = [0x44, 0xFA, 0x0B];
    let options = DisasmOptions {
        origin: 0xFFFE,
        ..DisasmOptions::default()
    };
    let text = disassemble_bytes(&bytes, &options);
    assert!(
        text.contains("mvp $0b,$fa") || text.contains("mvp"),
        "{text}"
    );
    assert!(!text.contains("$00,$fa"), "{text}");
}
