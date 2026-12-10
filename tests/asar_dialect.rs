//! asar's dialect: what it accepts, and the mistakes it names. (asar's own test suite, run by
//! `asar_corpus.rs`, is the big check; these are the small ones that need no checkout.)

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

/// Assemble in asar's dialect over a 32 KB ROM of zeros: the ROM, or the error messages.
fn asar(source: &str) -> Result<Vec<u8>, Vec<String>> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.asm", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
    options.inputs.rom = Some(vec![0; 0x8000]);
    let assembly = assemble("t.asm", &loader, &mut sink, &options);
    let errors: Vec<String> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    if errors.is_empty() {
        Ok(assembly.rom.expect("a rom"))
    } else {
        Err(errors)
    }
}

fn bytes(source: &str, n: usize) -> Vec<u8> {
    let mut rom =
        asar(&format!("lorom\norg $008000\n{source}\n")).unwrap_or_else(|e| panic!("{e:?}"));
    rom.truncate(n);
    rom
}

/// As `bytes`, for a patch that says `asar 1.90`: priorities on, and nothing cut between operations.
fn modern(source: &str, n: usize) -> Vec<u8> {
    let mut rom = asar(&format!("asar 1.90\nlorom\norg $008000\n{source}\n"))
        .unwrap_or_else(|e| panic!("{e:?}"));
    rom.truncate(n);
    rom
}

fn refused(source: &str, fragment: &str) {
    let errors = match asar(&format!("lorom\norg $008000\n{source}\n")) {
        Ok(_) => panic!("accepted: {source}"),
        Err(e) => e,
    };
    assert!(
        errors.iter().any(|e| e.contains(fragment)),
        "`{source}`: wanted `{fragment}` in {errors:?}"
    );
}

#[test]
fn mistakes_in_structure_are_named() {
    refused("struct\nendstruct", "needs a name");
    refused("struct a extends nothere\nendstruct", "no struct `nothere`");
    refused("struct a\n lda #1\nendstruct", "only labels and `skip`");
    refused("if 1\n db 1", "never closed");
    refused("macro m()\n db 1", "never closed");
    refused("while 0\n db 1", "never closed");
    refused("else\n db 1\nendif", "without a matching `if`");
    refused("elseif 1\n db 1\nendif", "without a matching `if`");
    refused("endif", "without a matching `if`");
    refused("!i = 0\nwhile 1\n !i #= !i+1\nendif", "65536 times");
    refused("for x\n db 1\nendfor", "`for`");
    refused("macro\nendmacro", "needs a name");
    refused("macro r()\n %r()\nendmacro\n%r()", "64 deep");
    refused("function f = 1", "parentheses");
    refused("function f(a) 1", "function f(a, b)");
    refused("%nope()", "unknown macro `nope`");
}

#[test]
fn defines_have_several_assignments() {
    // `:=` expands the right side now, `=` keeps it as text, `+=` adds to it, `?=` only if new.
    assert_eq!(bytes("!a = 5\n!b := !a\n!a = 6\ndb !b, !a", 2), [5, 6]);
    assert_eq!(bytes("!a = 1\n!a += 2\ndb !a", 1), [12]);
    assert_eq!(bytes("!a = 1\n!a ?= 2\n!b ?= 3\ndb !a, !b", 2), [1, 3]);
    assert_eq!(bytes("!a #= 2*3\ndb !a", 1), [6]);
    assert_eq!(bytes("!a = 4\nundef \"a\"\n!a ?= 7\ndb !a", 1), [7]);
}

#[test]
fn character_tables_can_be_cleared() {
    assert_eq!(
        bytes("'a' = $41\ndb 'a'\ncleartable\ndb 'a'", 2),
        [0x41, 0x61]
    );
    assert_eq!(
        bytes(
            "'a' = $41\npushtable\n'a' = $42\ndb 'a'\npulltable\ndb 'a'",
            2
        ),
        [0x42, 0x41]
    );
}

#[test]
fn the_optimizer_settings() {
    let ok = |s: &str| {
        assert!(
            asar(&format!("lorom\norg $008000\n{s}\n lda $00\n")).is_ok(),
            "{s}"
        );
    };
    for setting in [
        "optimize dp none",
        "optimize dp ram",
        "optimize dp always",
        "optimize address default",
        "optimize address ram",
        "optimize address mirrors",
        "dpbase $4300",
        "bank auto",
        "bank noassume",
        "bank $7E",
        "check bankcross off",
        "check bankcross on",
        "check bankcross full",
        "check bankcross half",
    ] {
        ok(setting);
    }
}

#[test]
fn loops_and_conditions() {
    assert_eq!(bytes("for i = 0..3\n db !i\nendfor", 3).len(), 3);
    assert_eq!(
        bytes(
            "!x = 3\nif !x == 3\n db 1\nelseif !x == 4\n db 2\nelse\n db 3\nendif",
            1
        ),
        [1]
    );
    assert_eq!(
        bytes(
            "!x = 4\nif !x == 3\n db 1\nelseif !x == 4\n db 2\nelse\n db 3\nendif",
            1
        ),
        [2]
    );
    assert_eq!(
        bytes(
            "!x = 5\nif !x == 3\n db 1\nelseif !x == 4\n db 2\nelse\n db 3\nendif",
            1
        ),
        [3]
    );
    assert_eq!(
        bytes("!n = 3\nwhile !n > 0\n db !n\n !n #= !n-1\nendif", 3),
        [3, 2, 1]
    );
}

#[test]
fn macros_with_arguments_and_variadics() {
    assert_eq!(
        bytes("macro two(a, b)\n db <a>, <b>\nendmacro\n%two(1, 2)", 2),
        [1, 2]
    );
    assert_eq!(
        bytes(
            "macro all(...)\n db sizeof(...)\n db <...[0]>\nendmacro\n%all(7, 8, 9)",
            2
        ),
        [3, 7]
    );
    // Local labels in each run of a macro are its own.
    assert!(
        asar("lorom\norg $008000\nmacro m()\n ?a: nop\n bra ?a\nendmacro\n%m()\n%m()\n").is_ok()
    );
}

#[test]
fn data_too_big_for_its_field_is_cut_without_a_message() {
    // Bytes from the real asar: the low bytes are kept and nothing is said.
    let rom = bytes(
        "db $100, $1234, -1, -129\ndw $10000, $123456\nX = $7E0100\ndw X",
        12,
    );
    assert_eq!(
        rom,
        [0, 0x34, 0xFF, 0x7F, 0, 0, 0x56, 0x34, 0x00, 0x01, 0, 0]
    );
}

#[test]
fn macros_have_their_own_plus_and_minus_labels_and_take_their_arguments_by_number() {
    // Bytes from the real asar: `+` and `-` labels are local to each call of a macro.
    let rom = bytes(
        "macro skipper(n)\n bra +\n nop\n +\n db <n>\n bra +\n nop\n +\nendmacro\n%skipper(1)\n%skipper(2)",
        14,
    );
    assert_eq!(
        rom,
        [
            0x80, 1, 0xEA, 1, 0x80, 1, 0xEA, 0x80, 1, 0xEA, 2, 0x80, 1, 0xEA
        ]
    );
    let rom = bytes(
        "macro back(n)\n -\n dex\n bne -\n db <n>\nendmacro\n%back(7)\n%back(8)",
        8,
    );
    assert_eq!(rom, [0xCA, 0xD0, 0xFD, 7, 0xCA, 0xD0, 0xFD, 8]);
    let rom = bytes(
        "macro v(...)\n db sizeof(...)\n db <...[0]>\n db <...[2]>\nendmacro\n%v(5,6,7)",
        3,
    );
    assert_eq!(rom, [3, 5, 7]);
}

#[test]
fn a_struct_can_be_indexed_like_an_array() {
    // Bytes from the real asar: `pt[n].field` is the field plus n times the size of the struct.
    let rom = bytes(
        "struct pt $7E0100\n .x: skip 2\n .y: skip 2\nendstruct\ndw pt.x, pt.y, sizeof(pt)\ndw pt[2].x, pt[3].y, pt[1].y",
        12,
    );
    assert_eq!(rom, [0, 1, 2, 1, 4, 0, 8, 1, 0x0E, 1, 6, 1]);
}

#[test]
fn structs_and_their_sizes() {
    let rom = bytes(
        "struct pt $0000\n .x: skip 2\n .y: skip 2\nendstruct\ndw sizeof(pt), pt.y, pt.x",
        6,
    );
    assert_eq!(rom, [4, 0, 2, 0, 0, 0]);
}

#[test]
fn math_in_defines_is_done_in_floating_point() {
    assert_eq!(modern("!a #= (1.5+2.5)*2\ndb !a", 1), [8]);
    assert_eq!(modern("!a #= round(1.719, 2)*100\ndb !a", 1), [172]);
    assert_eq!(modern("!a #= floor(1.5)+ceil(1.2)\ndb !a", 1), [3]);
    assert_eq!(modern("!a #= round(2.5)\ndb !a", 1), [3]);
    assert_eq!(modern("db floor(1.5), ceil(1.2), round(1.5)", 3), [1, 2, 2]);
    assert_eq!(modern("db round(1.2345, 2)*100", 1), [123]);
}

#[test]
fn directives_that_need_a_partner_or_a_file() {
    refused("pullns", "without a `pushns`");
    refused("pullbase", "without a `pushbase`");
    refused("pullpc", "without a `pushpc`");
    refused("namespace a b c", "namespace");
    refused("db readfile1(\"missing.bin\", 0)", "cannot read");
    assert!(asar("lorom\norg $008000\nnamespace nested on\nnamespace a\nnamespace b\nnamespace off\nnamespace off\n").is_ok());
    assert!(asar("lorom\norg $008000\npushns\nnamespace a\npullns\n").is_ok());
}

/// Like `asar`, with other files for `incbin` to find.
fn with_files(source: &str, files: &[(&str, &[u8])]) -> Result<Vec<u8>, Vec<String>> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.asm", source.as_bytes());
    for (name, bytes) in files {
        loader.insert(*name, *bytes);
    }
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
    options.inputs.rom = Some(vec![0; 0x8000]);
    let assembly = assemble("t.asm", &loader, &mut sink, &options);
    let errors: Vec<String> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    if errors.is_empty() {
        Ok(assembly.rom.expect("a rom"))
    } else {
        Err(errors)
    }
}

#[test]
fn incbin_to_a_label_and_of_a_range() {
    let data: &[u8] = &[1, 2, 3, 4, 5];
    let rom = with_files(
        "lorom\norg $008000\nincbin \"d.bin\":1..3\n",
        &[("d.bin", data)],
    )
    .unwrap();
    assert_eq!(rom[..2], [2, 3]);
    // The blob goes in free space, and a ROM this small has none (a message, not a panic).
    let full = with_files(
        "lorom\norg $008000\nincbin \"d.bin\" -> blob\nlda.l blob\n",
        &[("d.bin", data)],
    )
    .unwrap_err();
    assert!(full[0].contains("free space"), "{full:?}");
    let missing = with_files("lorom\norg $008000\nincbin \"nope.bin\" -> blob\n", &[]).unwrap_err();
    assert!(missing[0].contains("nope.bin"), "{missing:?}");
}

#[test]
fn built_in_defines_cannot_be_redefined_and_defaults_do_not_overwrite() {
    refused("!assembler = 1", "built in");
    assert_eq!(bytes("!x = 1\n!x ?= 2\ndb !x", 1), [1]);
    assert_eq!(bytes("!y ?= 5\ndb !y", 1), [5]);
}

#[test]
fn table_files_set_what_characters_stand_for() {
    // The example from asar's manual: a left-to-right file, a right-to-left one, push and pull.
    let files: &[(&str, &[u8])] = &[
        ("table1.txt", b"A=1A\nB=1B\r\n\nC=1C\n"),
        ("table2.txt", b"1D=A\n1E=B\n1F=C\n"),
    ];
    let source = "lorom\norg $8000\n\
        db \"ABC\"\n\
        table \"table1.txt\",ltr\ndb \"ABC\"\n\
        pushtable\ntable \"table2.txt\",rtl\ndb \"ABC\"\npulltable\n\
        db \"ABC\"\ncleartable\ndb \"ABC\"\n\
        table \"table1.txt\"\ndb 'A', \"Z\"\n";
    let rom = with_files(source, files).unwrap();
    assert_eq!(
        &rom[..17],
        &[
            0x41, 0x42, 0x43, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x1F, 0x1A, 0x1B, 0x1C, 0x41, 0x42,
            0x43, 0x1A, b'Z'
        ]
    );
}

#[test]
fn table_file_mistakes_are_errors() {
    let source = "lorom\norg $8000\ntable \"t.txt\"\n";
    let missing = with_files(source, &[]).unwrap_err();
    assert!(
        missing.iter().any(|e| e.contains("table file")),
        "{missing:?}"
    );
    let bad = with_files(source, &[("t.txt", b"A=zz\n")]).unwrap_err();
    assert!(
        bad.iter().any(|e| e.contains("Invalid table file")),
        "{bad:?}"
    );
    let no_equals = with_files(source, &[("t.txt", b"AB\n")]).unwrap_err();
    assert!(
        no_equals.iter().any(|e| e.contains("Invalid table file")),
        "{no_equals:?}"
    );
}

#[test]
fn trig_and_log_functions_work_in_decimals() {
    // A table of sines from asar's own functions: a quarter turn in 4 steps, scaled to 100.
    let rom = with_files(
        "asar 1.90\nlorom\norg $8000\n\
         for i = 0..5\n  db sin(!i*1.5707963/4)*100\nendfor\n\
         db cos(0)*7, atan(1)*4*10, log2(1024), log10(1000)+1, log(1), sqrt(81)\n",
        &[],
    )
    .unwrap();
    assert_eq!(rom[..5], [0, 38, 70, 92, 99]);
    assert_eq!(rom[5..11], [7, 31, 10, 4, 0, 9]);
}

#[test]
fn registers_are_not_labels_inside_a_namespace() {
    // `asl a`, `lda (x)`-style operands and `a`/`x`/`y`/`s` after a comma stay registers.
    let rom = with_files(
        "lorom\norg $8000\nnamespace Math\nLoop: asl a\nlda $10,x\nlda ($10),y\nlda $01,s\nbra Loop\nnamespace off\n",
        &[],
    )
    .unwrap();
    assert_eq!(
        rom[..9],
        [0x0A, 0xB5, 0x10, 0xB1, 0x10, 0xA3, 0x01, 0x80, 0xF7]
    );
}

#[test]
fn table_files_in_either_order_with_odd_lines() {
    // A right-to-left file may map `=` itself, and a table needs a file name.
    let files: &[(&str, &[u8])] = &[("eq.txt", b"3D==\n41=A\n")];
    let rom = with_files("lorom\norg $8000\ntable \"eq.txt\",rtl\ndb \"A=\"\n", files).unwrap();
    assert_eq!(rom[..2], [0x41, 0x3D]);
    // `table` alone, or as a label, is not the directive.
    let rom = with_files("lorom\norg $8000\ntable: db 7\n", &[]).unwrap();
    assert_eq!(rom[0], 7);
}

#[test]
fn math_priority_and_rounding_follow_the_settings() {
    // Left to right by default; conventional priority once asked for, or from `asar 1.90`.
    assert_eq!(bytes("db 5+6*2", 1), [22]);
    assert_eq!(bytes("math pri on\ndb 5+6*2", 1), [17]);
    assert_eq!(bytes("math pri on\nmath pri off\ndb 5+6*2", 1), [22]);
    assert_eq!(bytes("asar 1.90\ndb 5+6*2", 1), [17]);
    assert_eq!(bytes("asar 1.40\ndb 5+6*2", 1), [22]);
    // Rounding in between: on cuts `7/2` to 3 before `*2`; off keeps the half.
    assert_eq!(bytes("math round on\ndb 7/2*2", 1), [6]);
    assert_eq!(bytes("math round off\ndb 7/2*2", 1), [7]);
    refused("math pri maybe", "`on` or `off`");
    refused("math fast on", "`pri` or `round`");
}

#[test]
fn old_commands_still_work() {
    assert_eq!(bytes("warnpc $008010\ndb 1", 1), [1]);
    refused("db 1,2,3\nwarnpc $008001", "assert");
    assert_eq!(bytes("header\nincludefrom \"main.asm\"\ndb 2", 1), [2]);
}

#[test]
fn the_counters_count_and_reset() {
    assert_eq!(
        bytes("db 1,2,3\nreset bytes\ndb 4\nassert 1", 4),
        [1, 2, 3, 4]
    );
    refused("reset nothing", "unknown variable");
    refused("print bytes\nreset freespaceuse\nreset", "unknown variable");
}

#[test]
fn a_define_can_hold_another_define() {
    // The text of a define is expanded again, so `!a` is 3 through `!b`.
    assert_eq!(bytes("!b = 3\n!a = !b\ndb !a", 1), [3]);
    assert_eq!(bytes("!c = 1\n!b = !c+1\n!a = !b+1\ndb !a", 1), [3]);
}

#[test]
fn a_define_that_names_itself_stops_instead_of_looping() {
    // (The depth is limited; what is left is an error, not a crash.)
    let errors = asar("lorom\norg $008000\n!a = !a\ndb !a\n").unwrap_err();
    assert!(!errors.is_empty());
}

#[test]
fn an_exclamation_mark_can_be_escaped_and_an_undefined_name_stays() {
    // `\!` is a plain `!`: the name after it is not expanded.
    assert_eq!(bytes("!x = 65\ndb \"\\!x\"", 3), *b"!x\0");
    // Two backslashes are a backslash, and then the define does expand.
    assert_eq!(bytes("!x = \"A\"\ndb \"\\\\!x\"", 2), *b"\\A");
    // A name that is not defined is left as it is.
    assert_eq!(bytes("db \"a!nope\"", 7), *b"a!nope\0");
}

#[test]
fn reset_takes_bytes_or_freespaceuse() {
    assert_eq!(bytes("db 1\nreset bytes\ndb 2", 2), [1, 2]);
    assert_eq!(bytes("db 1\nreset freespaceuse\ndb 2", 2), [1, 2]);
    refused("reset nothing", "unknown variable");
}

#[test]
fn math_takes_exactly_a_setting_and_on_or_off() {
    assert_eq!(bytes("math pri on\ndb 1+2*3", 1), [7]);
    refused("math pri on extra", "then `on` or `off`");
    refused("math round off extra", "then `on` or `off`");
    refused("math pri", "takes `on` or `off`");
    refused("math sideways on", "then `on` or `off`");
}

#[test]
fn asar_1_9_and_later_turn_on_priority_math() {
    // From 1.9.0 (and 1.90): `*` before `+`, as everywhere else. Before it: left to right.
    assert_eq!(bytes("asar 1.9.0\ndb 1+2*3", 1), [7]);
    assert_eq!(bytes("asar 1.90\ndb 1+2*3", 1), [7]);
    assert_eq!(bytes("asar 1.8.0\ndb 1+2*3", 1), [9]);
    assert_eq!(bytes("asar 1.8\ndb 1+2*3", 1), [9]);
}

#[test]
fn warnpc_and_autoclear_are_spellings_of_assert_and_autoclean() {
    assert_eq!(bytes("db 1\nwarnpc $009000", 1), [1]);
    refused("db 1,2,3\nwarnpc $008001", "");
    assert_eq!(bytes("autoclear $00A000\ndb 4", 1), [4]);
}

#[test]
fn floating_point_math_has_modulo_shifts_and_bit_operators() {
    // A decimal point puts the sum in floating point; the result is cut to a whole number.
    assert_eq!(modern("db 10.0%4", 1), [2]);
    assert_eq!(modern("db 7.0%2.0", 1), [1]);
    assert_eq!(modern("db 1.0<<3", 1), [8]);
    assert_eq!(modern("db 16.0>>2", 1), [4]);
    assert_eq!(modern("db 12.0&10", 1), [8]);
    assert_eq!(modern("db 12.0|3", 1), [15]);
    assert_eq!(modern("db 12.0^10", 1), [6]);
    assert_eq!(modern("db 9.0/2.0*2", 1), [9]);
    assert_eq!(modern("db 2.0**3", 1), [8]);
}

#[test]
fn floating_point_division_by_zero_and_negative_shifts_are_errors() {
    refused("db 7.0/0", "");
    refused("db 7.0%0", "");
    refused("db 1.0<<-1", "");
    refused("db 8.0>>-1", "");
}

#[test]
fn division_is_cut_by_default_and_done_in_floating_point_after_asar_1_90() {
    // From the real asar. By default (`math round` on) each operation gives a whole number: 7/2 is
    // 3 and the sum is 6. With `asar 1.90`, or `math round off`, nothing is cut: 7/2*2 is 7.
    assert_eq!(bytes("db 7/2*2", 1), [6]);
    assert_eq!(bytes("math round on\ndb 7/2*2", 1), [6]);
    assert_eq!(bytes("math round off\ndb 7/2*2", 1), [7]);
    assert_eq!(modern("db 7/2*2", 1), [7]);
    // The same for decimals: by default they are cut where they are written.
    assert_eq!(
        bytes("db (1.5+2.5)*2, 2.5*2.5, 1.5*2, 3/2", 4),
        [6, 4, 2, 1]
    );
    assert_eq!(
        modern("db (1.5+2.5)*2, 2.5*2.5, 1.5*2, 3/2", 4),
        [8, 6, 3, 1]
    );
}

#[test]
fn the_bit_operators_share_one_level_and_go_left_to_right() {
    // From the real asar: `6|1&3` is 3 ((6|1)&3), not 7; `&`, `|` and `^` are one level.
    assert_eq!(bytes("db 6|1&3, 6&3|1, 7^2&3", 3), [3, 3, 1]);
}

#[test]
fn the_bit_operators_share_one_level_in_an_operand_too() {
    assert_eq!(bytes("lda #6|1&3\n lda #7^2&3", 4), [0xa9, 3, 0xa9, 1]);
}

#[test]
fn with_math_pri_on_the_bit_operators_are_still_one_level() {
    // From the real asar: `math pri on` gives `* / %` priority over `+ -`, and over shifts, but
    // `& | ^` stay together, lowest.
    assert_eq!(
        bytes("math pri on\ndb 6|1&3, 6&3|1, 7^2&3, 1|2<<1, 2*3+1<<1", 5),
        [3, 3, 1, 5, 14]
    );
}

#[test]
fn with_math_pri_on_fractions_follow_the_priorities_and_math_round() {
    // The numbers are from the real asar (`math round` on: each step is cut to a whole number).
    assert_eq!(
        bytes(
            "math pri on\nmath round on\ndb 7/2*2, 10/4*4, 1.5+1.5*2, sqrt(16)+1*2, 2**3**2/64",
            5
        ),
        [6, 8, 3, 6, 1]
    );
}

#[test]
fn a_fraction_is_cut_off_in_data_as_asar_does() {
    // From the real asar: `db 4.5` is 4, in each mode.
    assert_eq!(
        bytes(
            "db 4.5, 2.5*2.5, 1.5+1.5*2\nmath round off\ndb 4.5, 2.5*2.5, 1.5+1.5",
            6
        ),
        [4, 4, 4, 4, 6, 3]
    );
}

#[test]
fn a_fraction_is_true_in_a_test_only_once_math_round_is_off() {
    // From the real asar. Values are always cut (`db 4.5` is 4); `if` and `select` look at the
    // fraction under `asar 1.90`, where 0.1 is true; with `math round` on it has become 0.
    let legacy = bytes(
        "db select(0.1,1,2)\nif 0.1\n db 7\nelse\n db 8\nendif\nif 0.1 == 0\n db 11\nelse\n db 12\nendif",
        3,
    );
    assert_eq!(legacy, [2, 8, 11]);
    let modern = asar("asar 1.90\nlorom\norg $008000\ndb select(0.1,1,2)\nif 0.1\n db 7\nelse\n db 8\nendif\nif 0.1 == 0\n db 11\nelse\n db 12\nendif\ndb 0.1+0.1, 1.9, -1.9, 4.5, 2.5*2.5")
        .unwrap();
    assert_eq!(&modern[..8], &[1, 7, 12, 0, 1, 0xff, 4, 6]);
}

/// 1 or 0: what an `if` with this condition does (`db 1` when true, `db 0` when not).
fn condition(text: &str) -> Result<u8, Vec<String>> {
    asar(&format!(
        "asar 1.90\nlorom\norg $008000\nif {text}\n db 1\nelse\n db 0\nendif\n"
    ))
    .map(|rom| rom[0])
}

#[test]
fn conditions_follow_asars_order_not_cs() {
    // All from the real asar: `&&` and `||` are one rank and stop at the deciding term.
    assert_eq!(condition("1 == 1 || 0 == 1 && 0 == 1"), Ok(1));
    assert_eq!(condition("0 == 1 && 0 == 1 || 1 == 1"), Ok(0));
    assert_eq!(condition("1 || 0 && 0"), Ok(1));
    assert_eq!(condition("0 && 0 || 1"), Ok(0));
    assert_eq!(condition("1 < 2 && 2 < 3"), Ok(1));
    assert_eq!(condition("1 <= 0 || 5 > 4"), Ok(1));
    assert_eq!(condition("1+1 == 2"), Ok(1));
    assert_eq!(condition("3 >= 3"), Ok(1));
    assert_eq!(condition("1 != 2"), Ok(1));
    assert_eq!(condition("1 = 1"), Ok(1));
}

#[test]
fn a_condition_that_mixes_operators_or_chains_a_comparison_is_an_error() {
    // The real asar refuses both (`Invalid condition`, `Broken if command`).
    assert!(condition("1 == 1 && 1 == 0 || 1 == 1").is_err());
    assert!(condition("2 > 1 == 1").is_err());
}

/// What `db "ab"` gives (or the error) after `table "t.tbl"<flags>` with this file.
fn with_table(file: &str, flags: &str) -> Result<Vec<u8>, Vec<String>> {
    with_files(
        &format!("lorom\norg $008000\ntable \"t.tbl\"{flags}\ndb \"ab\"\n"),
        &[("t.tbl", file.as_bytes())],
    )
    .map(|rom| rom[..2].to_vec())
}

#[test]
fn table_files_are_read_as_asar_reads_them() {
    // All from the real asar. `char=hex` by default, `hex=char` with `,rtl`.
    assert_eq!(with_table("a=01\nb=02\n", ""), Ok(vec![1, 2]));
    assert_eq!(with_table("a=01\nb=02", ""), Ok(vec![1, 2]));
    assert_eq!(with_table("a=01\r\nb=02\r\n", ""), Ok(vec![1, 2]));
    assert_eq!(with_table("\na=01\n\nb=02\n", ""), Ok(vec![1, 2]));
    assert_eq!(with_table("a=0001\nb=02\n", ""), Ok(vec![1, 2]));
    assert_eq!(with_table("01=a\n02=b\n", ",rtl"), Ok(vec![1, 2]));
}

#[test]
fn a_bad_table_line_is_refused_and_named_by_its_number() {
    // asar: an even length of 4 to 10, all hex digits, no `0x`; blank lines count in the number.
    let bad = |file: &str, flags: &str, line: usize| {
        let errors = with_table(file, flags).unwrap_err();
        let want = format!("Invalid table file. Invalid entry on line: {line}");
        assert!(
            errors.iter().any(|e| e.contains(&want)),
            "{file:?}: {errors:?}"
        );
    };
    bad("a=1\nb=02\n", "", 1);
    bad("a=01\nb=0x2\n", "", 2);
    bad("a=01\nb=zz\n", "", 2);
    bad("a=01\n\nb=0\n", "", 3);
    bad("1=a\n02=b\n", ",rtl", 1);
    bad("01=ab\n02=b\n", ",rtl", 1);
}

#[test]
fn small_forms_the_real_asar_accepts() {
    // Bytes from the real asar for each.
    assert_eq!(bytes("rep 3 : db 1", 4), [1, 1, 1, 0]);
    assert_eq!(bytes("rep 0 : db 1\ndb 2", 2), [2, 0]);
    assert_eq!(bytes("!x = 2+3\ndb !x", 2), [5, 0]);
}

#[test]
fn small_mistakes_the_real_asar_refuses() {
    refused("warnings pull", "without");
    refused("!s = \"a\ndb 1", "quotes");
}
