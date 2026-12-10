//! WLA-DX's operators and their precedence (`Dialect::Wla`'s `ExprRules`). The expected values
//! were taken from the real `wla-65816` (v10.8): `^` is a power, `#` a modulo, `~` an exclusive or,
//! shifts bind looser than `+ -`, and `& ~ |` are three levels in that order.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

fn bytes(source: &str, dialect: Dialect) -> Vec<u8> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = dialect;
    let assembly = assemble("t.s", &loader, &mut sink, &options);
    let errors: Vec<_> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    assert!(errors.is_empty(), "{source}: {errors:?}");
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    out
}

fn wla(source: &str) -> Vec<u8> {
    bytes(source, Dialect::Wla)
}

#[test]
fn caret_is_a_power_hash_a_modulo_and_tilde_an_xor() {
    assert_eq!(
        wla(".db 2^3, 10#3, 5~3, 6|1, 6&3, 1<<3"),
        [8, 1, 6, 7, 2, 8]
    );
    // In ca65-style syntax `^` is an xor, so the same text means something else.
    assert_eq!(bytes(".db 6^3", Dialect::Native), [5]);
    assert_eq!(wla(".db 6~3"), [5]);
}

#[test]
fn byte_selectors_and_the_bank() {
    assert_eq!(wla(".db <$1234, >$1234"), [0x34, 0x12]);
    assert_eq!(wla(".db -3+5, ~0&$ff, -(2^2)+9"), [2, 0xFF, 5]);
}

#[test]
fn precedence_follows_the_manuals_table() {
    // (expression, value) pairs, each checked against the real assembler.
    for (source, expected) in [
        ("1+2*3", 7),
        ("(1+2)*3", 9),
        ("2*3^2", 36), // `*` and `^` are one level, left to right: (2*3)^2
        ("2^3*2", 16), // (2^3)*2
        ("2*2^3", 64), // (2*2)^3
        ("2*3#4", 2),  // (2*3)#4
        ("20-3-2", 15),
        ("8/2/2", 2),
        ("1<<1+1", 4), // shifts bind looser than + -
        ("16>>1+1", 4),
        ("4+4>>1", 4),
        ("6&3|8", 10), // & before |
        ("1|2~3", 1),  // ~ before |
        ("3~1|4", 6),
        ("7&3~1", 2), // & before ~
        ("2+3#2", 3),
    ] {
        assert_eq!(wla(&format!(".db {source}")), [expected], "{source}");
    }
}

#[test]
fn the_other_dialects_keep_their_own_tables() {
    // ca65: `+` is looser than shifts; asar: shifts are looser than `+`.
    assert_eq!(bytes(".db 1<<1+1", Dialect::Native), [3]);
    assert_eq!(bytes(".db 2**3", Dialect::Native), [8]);
}

#[test]
fn fractions_are_worked_out_with_the_dialects_own_operators() {
    // In WLA-DX `^` is a power and `#` a modulo, and that holds for numbers with a fraction too
    // (they used to be worked out with asar's operators, where `^` is an exclusive or).
    assert_eq!(wla(".DB 2.0^3, 7.5#4"), [8, 3]);
    // Precedence follows the dialect's table: shifts bind looser than `+`.
    assert_eq!(wla(".DB 1.5+0.5<<1"), [4]);
}
