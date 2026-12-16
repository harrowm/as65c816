//! What belongs to one assembler is refused by the others. Every case here was run on the real
//! tool (asar 1.91, wla-65816 10.8, ca65 2.18, merlin32): it rejects the line, so we must, and a
//! program that builds with us builds with the real one.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

const WLA_MAP: &str = ".MEMORYMAP\nSLOTSIZE $8000\nDEFAULTSLOT 0\nSLOT 0 $0\n.ENDME\n.ROMBANKSIZE $8000\n.ROMBANKS 1\n.BANK 0 SLOT 0\n.ORG 0\n.SECTION \"s\" FORCE\nL:\n";

fn errors(dialect: Dialect, body: &str) -> Vec<String> {
    let source = match dialect {
        Dialect::Asar => format!("norom\norg $8000\nL:\n{body}\n"),
        Dialect::Wla => format!("{WLA_MAP}{body}\n.ENDS\n"),
        Dialect::Merlin => format!(" ORG $2000\nL\n{body}\n"),
        _ => format!("L:\n{body}\n"),
    };
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = dialect;
    assemble("t.s", &loader, &mut sink, &options);
    sink.iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect()
}

fn refused(dialect: Dialect, lines: &[&str]) {
    for line in lines {
        assert!(
            !errors(dialect, line).is_empty(),
            "{dialect:?} should refuse `{line}`"
        );
    }
}

fn accepted(dialect: Dialect, lines: &[&str]) {
    for line in lines {
        let found = errors(dialect, line);
        assert!(
            found.is_empty(),
            "{dialect:?} should take `{line}`: {found:?}"
        );
    }
}

#[test]
fn asar_has_only_its_own_functions_operators_and_names() {
    refused(
        Dialect::Asar,
        &[
            " db abs(1)",
            " db pow(2,3)",
            " db sign(1)",
            " db sinh(1)",
            " db atan2(1,2)",
            " db <L",
            " db >L",
            " db ^L",
            " lda #<L",
            " lda <L",
            " ina",
            " dea",
            " blt L",
            " bge L",
            " tad",
            " swa",
            " cpa #1",
            " jmpl L",
            " jmp.l L",
            " mvn #1,#2",
            " pea #1",
            " brk 1",
        ],
    );
    accepted(
        Dialect::Asar,
        &[" db max(1,2)", " db clamp(5,0,3)", " brk #1", " jml L"],
    );
}

#[test]
fn ca65_has_no_functions_of_asar_or_wla_and_no_size_suffixes() {
    refused(
        Dialect::Ca65,
        &[
            ".byte sin(1)",
            ".byte max(1,2)",
            " lda.l L",
            " lda.w L",
            " blt L",
            " jmpl L",
            " pea #1",
            ".db 1",
            ".dw 1",
            ".dl 1",
            ".long 1",
            ".ds 1",
        ],
    );
    accepted(
        Dialect::Ca65,
        &[".byte .max(1,2)", " ina", " swa", ".byte 1", ".word 1"],
    );
}

#[test]
fn wla_refuses_what_only_other_assemblers_have() {
    refused(
        Dialect::Wla,
        &[
            " .DB arccos(1)",
            " .DB log2(1)",
            " blt L",
            " bge L",
            " cpa #1",
            " jmpl L",
            " jsrl L",
            " inc",
            " dec",
            " jmp [L]",
            " pea #1",
            " mvn #1,#2",
            " .asciiz \"x\"",
            " .proc",
            " .macpack generic",
        ],
    );
    accepted(
        Dialect::Wla,
        &[" .DB sin(1)", " .DB pow(2,3)", " inc a", " ina", " jml L"],
    );
}

#[test]
fn merlin_has_no_functions_and_none_of_the_other_aliases() {
    refused(
        Dialect::Merlin,
        &[
            " DFB SIN(1)",
            " DFB MAX(1,2)",
            " INA",
            " DEA",
            " TAD",
            " TDA",
            " TAS",
            " TSA",
            " SWA",
            " CPA #1",
            " JSRL L",
        ],
    );
    accepted(
        Dialect::Merlin,
        &[
            " INC A", " ASL A", " BRK 1", " COP 1", " WDM 1", " LDA !L", " BLT L", " JMPL L",
        ],
    );
}

#[test]
fn asar_has_the_two_token_bank_shorthand_and_nothing_like_it() {
    accepted(Dialect::Asar, &[" lda #<:L", " db <:L"]);
    refused(Dialect::Asar, &[" lda #:L", " lda #<L", " lda #>:L"]);
}

#[test]
fn what_the_real_asar_and_wla_build_we_build() {
    // Each line was built by the real tool (asar 1.91, wla-65816 10.8).
    accepted(
        Dialect::Asar,
        &[
            " bra.b L",
            " bne.w L",
            " brl.w L",
            " lda $1000000",
            " lda.l $1000000",
        ],
    );
    accepted(
        Dialect::Wla,
        &[
            " jsr.l L",
            " bra.b L",
            " brl.w L",
            " lda.w (1)",
            " lda.w (1),y",
            " lda.l (1)",
            " lda $1000000",
        ],
    );
}

#[test]
fn merlin_refuses_an_address_past_24_bits_and_keeps_16_bit_wrapping_below_it() {
    refused(Dialect::Merlin, &[" lda $1000000"]);
    accepted(
        Dialect::Merlin,
        &[" lda $10000", " lda $123456", " lda $FFFFFF"],
    );
}

#[test]
fn wla_refuses_the_directives_its_own_front_end_writes() {
    // The real wla-65816 10.8 rejects each of these; ours writes them for itself.
    refused(
        Dialect::Wla,
        &[
            " .res 4",
            " .dword 1",
            " .set 1",
            " .segment \"x\"",
            " .rombank 0",
        ],
    );
    accepted(Dialect::Wla, &[" .byte 1", " .long 1", " .word 1"]);
}
