//! The asar, WLA-DX and Merlin front ends on damaged input, end to end (lower, assemble, and for WLA-DX
//! the multi-file link as well): samples with a character changed, cut short or with junk put in.
//! They may refuse; they may not panic or hang, and they must give the same answer twice.

use as65c816::diag::Diagnostics;
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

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

/// How many damaged programs each front end gets (`FUZZ_ROUNDS` raises it for a longer hunt).
fn rounds() -> usize {
    std::env::var("FUZZ_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1200)
}

const ASAR: &str = "\
lorom
org $808000
!count = 3
macro twice(a)
    lda #<a>
    sta $10
endmacro
function double(x) = x*2
Start:
    sei
    clc
    xce
    rep #$30
    %twice(5)
    lda.w #double(!count)
    for i = 0..3
        db !i
    endfor
    if !count > 2
        dl Start
    else
        dw 0
    endif
    namespace n
    .loop: bra .loop
    namespace off
    struct S $7e0000
        .a: skip 2
    endstruct
    rts
";

const WLA: &str = "\
.MEMORYMAP
DEFAULTSLOT 0
SLOT 0 $8000 $8000
.ENDME
.ROMBANKMAP
BANKSTOTAL 1
BANKSIZE $8000
BANKS 1
.ENDRO
.DEFINE five 5
.MACRO twice
    lda #\\1
    sta $10
.ENDM
.BANK 0 SLOT 0
.ORG 0
.SECTION \"main\" FREE
start:
    sei
    clc
    xce
    twice five
    .DB 1, 2, five
    .DW start
_l: bra _l
.ENDS
";

const MERLIN: &str = concat!(
    " ORG $8000\n",
    "Five EQU 5\n",
    "]V = 2\n",
    "Twice MAC\n",
    " LDA #]1\n",
    " STA $10\n",
    " <<<\n",
    "Start\n",
    " CLC\n",
    " XCE\n",
    " REP #$30\n",
    " >>> Twice.Five\n",
    " DB 1,2,Five\n",
    " DW Start\n",
    " ASC 'hi'\n",
    " DUM $100\n",
    "Dp DS 2\n",
    " DEND\n",
    " LUP 2\n",
    " NOP\n",
    " --^\n",
    " DO 1\n",
    " LDA ]V,X\n",
    " FIN\n",
    ":L BRA :L\n",
);

fn messages(dialect: Dialect, text: &str) -> Vec<String> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", text.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = dialect;
    assemble("t.s", &loader, &mut sink, &options);
    sink.iter().map(|d| d.message.clone()).collect()
}

fn run(dialect: Dialect, text: &str) -> (bool, usize) {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", text.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = dialect;
    let assembly = assemble("t.s", &loader, &mut sink, &options);
    (assembly.succeeded(), sink.iter().count())
}

fn damage(rng: &mut Rng, sample: &str) -> String {
    let chars: Vec<char> = sample.chars().collect();
    let junk = [
        '(', ')', '"', '\'', ',', '$', '#', '.', ':', ';', '\n', '{', '}', '\\', '<', '>', '@',
        '\u{0}', 'é', '!', '-', '+',
    ];
    let mut text = chars.clone();
    match rng.below(4) {
        0 => text.truncate(rng.below(chars.len() + 1)),
        1 => {
            let at = rng.below(text.len());
            text[at] = junk[rng.below(junk.len())];
        }
        2 => {
            let at = rng.below(text.len() + 1);
            text.insert(at, junk[rng.below(junk.len())]);
        }
        _ => {
            let at = rng.below(text.len());
            text.remove(at);
        }
    }
    text.into_iter().collect()
}

fn fuzz(dialect: Dialect, sample: &str, seed: u64) {
    // The undamaged sample is a good program: the damage below is measured against that.
    assert!(
        run(dialect, sample).0,
        "the sample must assemble: {:?}",
        messages(dialect, sample)
    );
    let mut rng = Rng(seed);
    for _ in 0..rounds() {
        let text = damage(&mut rng, sample);
        let again = text.clone();
        let first = std::panic::catch_unwind(move || run(dialect, &again))
            .unwrap_or_else(|_| panic!("panicked on:\n{text}"));
        assert_eq!(first, run(dialect, &text), "not repeatable for:\n{text}");
    }
}

#[test]
fn damaged_asar_does_not_panic() {
    fuzz(Dialect::Asar, ASAR, 0x9e37_79b9_7f4a_7c15);
}

#[test]
fn damaged_wla_does_not_panic() {
    fuzz(Dialect::Wla, WLA, 0xd1b5_4a32_d192_ed03);
}

#[test]
fn damaged_merlin_does_not_panic() {
    fuzz(Dialect::Merlin, MERLIN, 0x2545_f491_4f6c_dd1d);
}

#[test]
fn regression_a_non_ascii_character_before_an_indexed_operand_does_not_panic() {
    // (Found by the fuzzer: a slice cut inside a multi-byte character.)
    let _ = run(Dialect::Wla, ".ORG 0\n lda (é),x\n lda é),x\n");
}

#[test]
fn regression_a_negative_bank_count_is_an_error_not_a_huge_allocation() {
    let text = ".ROMBANKMAP\nBANKSTOTAL 1\nBANKSIZE $8000\nBANKS -1\n.ENDRO\n";
    assert!(
        messages(Dialect::Wla, text)
            .iter()
            .any(|m| m.contains("not a number of banks"))
    );
}

#[test]
fn regression_a_non_ascii_string_delimiter_in_merlin_does_not_panic() {
    // (Found by the fuzzer: the delimiter was taken to be one byte long.)
    let _ = run(Dialect::Merlin, " ORG $8000\n ASC éab\n");
}
