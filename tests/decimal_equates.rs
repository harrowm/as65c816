//! A decimal equate keeps its fraction for math that uses its name (issue #15): `TAU = 6.28...`
//! then `round(TAU * 100)` is 628, and only an integer field takes the whole number.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn bytes(source: &str) -> Vec<u8> {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("main.s", &loader, &mut sink, &Options::default());
    let errors: Vec<_> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    out
}

#[test]
fn the_issues_repro_gives_628_628_and_5() {
    let out = bytes(
        "TAU = 6.283185307179586\nHALF = 0.5\n word round(6.283185307179586 * 100)\n word round(TAU * 100)\n word round(HALF * 10)\n",
    );
    assert_eq!(out, [0x74, 0x02, 0x74, 0x02, 0x05, 0x00]);
}

#[test]
fn an_equate_made_from_a_decimal_equate_is_a_decimal_too() {
    let out = bytes("TAU = 6.283185307179586\nTWO = TAU * 2\n word round(TWO * 100)\n");
    assert_eq!(out, [0xE9, 0x04]); // 1256.6 rounds to 1257
}

#[test]
fn an_integer_field_takes_the_whole_number() {
    assert_eq!(
        bytes("TAU = 6.283185307179586\n byte TAU\n word TAU\n"),
        [6, 6, 0]
    );
}

#[test]
fn a_sine_table_from_an_equate_matches_the_literal() {
    let table = |angle: &str| {
        bytes(&format!(
            "TAU = 6.283185307179586\n repeat 8, k\n byte round(sin({angle} * k / 8) * 100) & $FF\n endrepeat\n"
        ))
    };
    assert_eq!(table("TAU"), table("6.283185307179586"));
    assert_eq!(table("TAU")[2], 100);
}

#[test]
fn a_set_decimal_changes_with_each_setting() {
    let out = bytes(
        "K .set 1.5\n byte round(K * 10)\nK .set 2.25\n byte round(K * 100)\nK .set 3\n byte K * 10\n",
    );
    assert_eq!(out, [15, 225, 30]);
}

#[test]
fn an_equate_made_from_a_decimal_can_come_out_whole() {
    let out = bytes("A = 2.5\nB = A * 2\n byte B\n");
    assert_eq!(out, [5]);
}

#[test]
fn pi_is_built_in_unless_the_program_defines_it() {
    assert_eq!(bytes(" word round(pi * 100)\n"), [0x3A, 0x01]);
    assert_eq!(bytes("pi = 3\n word round(pi * 100)\n"), [0x2C, 0x01]);
}

#[test]
fn a_constant_alone_or_in_whole_number_math_is_known_in_an_equate() {
    // `TAU = 2 * pi` and `P = pi` were "undefined symbol" unless a decimal or a function was near.
    let out = bytes("TAU = 2 * pi\nP = pi\n word round(TAU * 100)\n word P\n");
    assert_eq!(out, [0x74, 0x02, 0x03, 0x00]);
}

#[test]
fn tau_e_and_sqrt2_are_there_and_a_program_may_define_its_own() {
    let out = bytes(" word round(tau * 100), round(e * 100), round(sqrt2 * 100)\n");
    assert_eq!(out, [0x74, 0x02, 0x10, 0x01, 0x8D, 0x00]);
    // A name the program defines wins, as `pi` always did.
    let own = bytes("e = 5\ntau = 7\n word e, tau, e * 2\n");
    assert_eq!(own, [5, 0, 7, 0, 10, 0]);
}
