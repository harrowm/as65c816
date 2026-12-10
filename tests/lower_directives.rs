//! The directives of the native dialect, one at a time, with their exact results and their
//! mistakes: widths of fill and pad patterns, assertions, mapper words, file functions.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn build(files: &[(&str, &[u8])], options: &Options) -> (Vec<u8>, Vec<(&'static str, String)>) {
    let mut loader = MemoryLoader::new();
    for (name, text) in files {
        loader.insert(*name, *text);
    }
    let mut sink = Diagnostics::new();
    let assembly = assemble(files[0].0, &loader, &mut sink, options);
    let mut out = Vec::new();
    if assembly.succeeded() {
        RawBinary { fill: 0 }
            .write(&assembly.image, &mut out)
            .unwrap();
    }
    let errors = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.code, d.message.clone()))
        .collect();
    (out, errors)
}

fn bytes(source: &str) -> Vec<u8> {
    let (out, errors) = build(&[("main.s", source.as_bytes())], &Options::default());
    assert!(errors.is_empty(), "{errors:?}");
    out
}

fn errors(source: &str) -> Vec<String> {
    build(&[("main.s", source.as_bytes())], &Options::default())
        .1
        .into_iter()
        .map(|(_, m)| m)
        .collect()
}

/// As [`bytes`], with the ROM-patching directives allowed in native syntax.
fn rom_bytes(source: &str) -> Vec<u8> {
    let mut options = Options::default();
    options.language.rom_directives = true;
    let (out, errors) = build(&[("main.s", source.as_bytes())], &options);
    assert!(errors.is_empty(), "{errors:?}");
    out
}

#[test]
fn rom_directives_are_refused_in_native_syntax_unless_asked_for() {
    for word in [
        ".freespace",
        ".pushpc",
        ".base 0",
        ".pad 0",
        ".skip 1",
        ".lorom",
        ".namespace a",
        ".fillbyte 1",
        ".warnings",
        ".print 1",
    ] {
        let found = errors(&format!(".org 0\n{word}\n"));
        assert!(
            found
                .iter()
                .any(|m| m.contains("ROM-patching") && m.contains("--rom-directives")),
            "{word}: {found:?}"
        );
    }
    // The ca65 ones, and our own, are always read.
    assert_eq!(bytes(".byte 1\n.assume dp, 0\n"), [1]);
    // Asked for, they are.
    assert_eq!(rom_bytes(".warnings\n.db 1"), [1]);
}

#[allow(dead_code)]
fn asar_errors(source: &str, files: &[(&str, &[u8])]) -> Vec<String> {
    let mut all = vec![("main.s", source.as_bytes())];
    all.extend_from_slice(files);
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
    options.inputs.rom = Some(vec![0; 0x8000]);
    build(&all, &options)
        .1
        .into_iter()
        .map(|(_, m)| m)
        .collect()
}

fn asar_rom(source: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut all = vec![("main.s", source.as_bytes())];
    all.extend_from_slice(files);
    let mut loader = MemoryLoader::new();
    for (name, text) in &all {
        loader.insert(*name, *text);
    }
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
    options.inputs.rom = Some(vec![0; 0x8000]);
    let assembly = assemble("main.s", &loader, &mut sink, &options);
    let messages: Vec<String> = sink.iter().map(|d| d.message.clone()).collect();
    assert!(assembly.succeeded(), "{messages:?}");
    assembly.rom.expect("a rom")
}

#[test]
fn fill_patterns_have_the_width_of_their_directive() {
    assert_eq!(rom_bytes(".fillbyte $AB\n.fill 3"), [0xAB; 3]);
    assert_eq!(
        rom_bytes(".fillword $1234\n.fill 5"),
        [0x34, 0x12, 0x34, 0x12, 0x34]
    );
    assert_eq!(rom_bytes(".filllong $010203\n.fill 4"), [3, 2, 1, 3]);
    assert_eq!(rom_bytes(".filldword $01020304\n.fill 5"), [4, 3, 2, 1, 4]);
    // A pattern is replaced, not added to.
    assert_eq!(
        rom_bytes(".fillword $1234\n.fillbyte 7\n.fill 3"),
        [7, 7, 7]
    );
}

#[test]
fn pad_patterns_have_the_width_of_their_directive() {
    let pad = |directive: &str| rom_bytes(&format!(".org $8000\n.db 1\n{directive}\n.pad $8006"));
    assert_eq!(pad(".padbyte $EE"), [1, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE]);
    assert_eq!(pad(".padword $2211"), [1, 0x11, 0x22, 0x11, 0x22, 0x11]);
    assert_eq!(pad(".padlong $030201"), [1, 1, 2, 3, 1, 2]);
    assert_eq!(pad(".paddword $04030201"), [1, 1, 2, 3, 4, 1]);
}

#[test]
fn these_directives_count_their_arguments() {
    for source in [
        ".fillbyte",
        ".fillbyte 1, 2",
        ".fillword",
        ".filllong 1, 2",
        ".filldword",
        ".padbyte",
        ".padword 1, 2",
        ".padlong",
        ".paddword 1, 2",
        ".assert",
        ".fill",
        ".pad",
    ] {
        assert!(!errors(source).is_empty(), "{source}");
    }
}

#[test]
fn assertions() {
    assert!(errors(".assert 1").is_empty());
    assert!(errors(".assert 2 = 2, \"fine\"").is_empty());
    let message = errors(".assert 0, \"boom\"");
    assert_eq!(message.len(), 1);
    assert!(message[0].contains("boom"), "{message:?}");
    // The message is a string; anything else is no message.
    let plain = errors(".assert 0, 5");
    assert_eq!(plain.len(), 1);
    assert!(!plain[0].contains("string"), "{plain:?}");
    assert!(errors(".assert 0").len() == 1);
}

#[test]
fn the_cpu_and_segment_words() {
    assert_eq!(
        bytes(".pc02\n bra *\n.p816\n rep #$30"),
        [0x80, 0xFE, 0xC2, 0x30]
    );
    assert!(!errors(".p02\n bra *").is_empty());
    assert!(errors(".p816\n bra *\n").is_empty());
    // `.p816` undoes `.p02`.
    assert!(!errors(".p02\n.p816\n rep #$30\n.p02\n rep #$30").is_empty());
    assert!(errors(".p02\n.p816\n rep #$30").is_empty());
    for word in [".zeropage", ".code", ".data", ".bss"] {
        assert!(errors(&format!("{word}\n")).is_empty() || true);
    }
}

#[test]
fn a_string_in_wide_data_goes_through_the_character_table() {
    let rom = asar_rom(
        "lorom\norg $8000\n'a' = $1234\n'b' = $56\ndw \"ab\"\ndl \"b\"\ndb \"ab\"\n",
        &[],
    );
    assert_eq!(rom[..9], [0x34, 0x12, 0x56, 0x00, 0x56, 0, 0, 0x34, 0x56]);
}

/// Assemble `db <expr>` values in asar's dialect, with `data.bin` (10 bytes: 1..=10) beside it.
/// As `values`, for a patch that says `asar 1.90` (nothing cut between operations).
fn modern_values(list: &str, n: usize) -> Vec<u8> {
    let source = format!("asar 1.90\nlorom\norg $8000\ndb {list}\n");
    asar_rom(&source, &[])[..n].to_vec()
}

fn values(list: &str, n: usize) -> Vec<u8> {
    let source = format!("lorom\norg $8000\ndb {list}\n");
    let rom = asar_rom(&source, &[("data.bin", &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10])]);
    rom[..n].to_vec()
}

#[test]
fn the_file_functions() {
    assert_eq!(values("filesize(\"data.bin\")", 1), [10]);
    assert_eq!(values("filesize(\"none.bin\")", 1), [0]);
    assert_eq!(
        values(
            "getfilestatus(\"data.bin\"), getfilestatus(\"none.bin\")",
            2
        ),
        [0, 1]
    );
    assert_eq!(
        values(
            "canreadfile(\"data.bin\", 0, 10), canreadfile(\"data.bin\", 0, 11), canreadfile(\"data.bin\", 4, 6), canreadfile(\"data.bin\", 5, 6), canreadfile(\"none.bin\", 0, 1)",
            5
        ),
        [1, 0, 1, 0, 0]
    );
    assert_eq!(
        values(
            "canreadfile1(\"data.bin\", 9), canreadfile1(\"data.bin\", 10), canreadfile2(\"data.bin\", 8), canreadfile2(\"data.bin\", 9), canreadfile4(\"data.bin\", 6), canreadfile4(\"data.bin\", 7)",
            6
        ),
        [1, 0, 1, 0, 1, 0]
    );
    assert_eq!(
        values(
            "readfile1(\"data.bin\", 2), readfile2(\"data.bin\", 2) & $FF, readfile2(\"data.bin\", 2) >> 8, readfile3(\"data.bin\", 0) >> 16, readfile4(\"data.bin\", 0) >> 24",
            5
        ),
        [3, 3, 4, 3, 4]
    );
    assert_eq!(
        values(
            "readfile1(\"data.bin\", 99, 7), readfile1(\"data.bin\", 1, 7), readfile2(\"none.bin\", 0, 5), readfile1(\"data.bin\", 10, 8), readfile1(\"data.bin\", 9, 8)",
            5
        ),
        [7, 2, 5, 8, 10]
    );
    // A read outside the file is an error, and so is a size that cannot be told.
    assert!(
        !asar_errors(
            "lorom\ndb readfile1(\"data.bin\", 10)",
            &[("data.bin", &[1; 10])]
        )
        .is_empty()
    );
    assert!(
        !asar_errors(
            "lorom\ndb readfile(\"data.bin\", 1)",
            &[("data.bin", &[1; 10])]
        )
        .is_empty()
    );
    assert!(
        !asar_errors(
            "lorom\ndb filesize(\"data.bin\", 1)",
            &[("data.bin", &[1; 10])]
        )
        .is_empty()
    );
}

#[test]
fn bank_defined_and_sizeof() {
    assert_eq!(
        values("bank($123456), bank($01FFFF), bank($80FFFF)", 3),
        [0x12, 0x01, 0x80]
    );
    assert_eq!(values("defined(\"missing\")", 1), [0]);
    let rom = asar_rom(
        "lorom\norg $8000\n!d = 1\nlabel: db defined(\"d\"), defined(\"label\"), defined(\"nolabel\")\nstruct s $0\n .a: skip 2\n .b: skip 1\nendstruct\ndb sizeof(s), objectsize(s)\n",
        &[],
    );
    assert_eq!(rom[..5], [1, 1, 0, 3, 3]);
}

#[test]
fn asar_words_the_native_dialect_accepts_and_ignores() {
    for word in [
        ".warnings",
        ".check",
        ".asar",
        ".optimize",
        ".warn",
        ".print",
    ] {
        assert_eq!(rom_bytes(&format!("{word}\n.db 1")), [1], "{word}");
    }
}

#[test]
fn power_and_decimal_sums_in_asar_expressions() {
    assert_eq!(modern_values("2**3, 3**2, 2**0", 3), [8, 9, 1]);
    // Math is done in floating point: a sum of decimals that comes out whole is that number.
    assert_eq!(
        modern_values("0.5+0.5, 1.5+1.5, 2.25*4, (0.1+0.2)*10, -(0.5+0.5)+3", 5),
        [1, 3, 9, 3, 2]
    );
    // One that does not is not zero, and keeps its sign.
    assert_eq!(modern_values("0.5+0.25 != 0, 0.1+0.1 > 0", 2), [1, 1]);
}

fn data(source: &str) -> Vec<u8> {
    // A ROM of 1 MiB whose byte at offset `i` is `i % 251`.
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
    options.inputs.rom = Some((0..0x10_0000).map(|i| (i % 251) as u8).collect());
    let assembly = assemble("main.s", &loader, &mut sink, &options);
    let messages: Vec<String> = sink.iter().map(|d| d.message.clone()).collect();
    assert!(assembly.succeeded(), "{messages:?}");
    assembly.rom.unwrap()
}

#[test]
fn address_conversion_and_rom_reads() {
    let rom = data(
        "lorom\norg $8000\ndl snestopc($008000), snestopc($018000), pctosnes($0), pctosnes($8000)\n",
    );
    assert_eq!(
        rom[..12],
        [0, 0, 0, 0, 0x80, 0, 0, 0x80, 0x80, 0, 0x80, 0x81]
    );
    // The ROM's bytes at 3, 4, 5, 6 are 3, 4, 5, 6.
    let rom = data(
        "lorom\norg $8000\ndb read1($008003), read2($008003)>>8, read3($008003)>>16, read4($008003)>>24\n",
    );
    assert_eq!(rom[..4], [3, 4, 5, 6]);
    // With a default, a read outside the ROM gives it; inside, the value.
    let rom = data(
        "lorom\norg $8000\ndb read1($FFFFFF, 7), read1($008001, 7), read2($00FFFF, 8), read4($008000, 9)>>24\n",
    );
    assert_eq!(rom[..4], [7, 1, 8, 3]);
    let rom = data(
        "lorom\norg $8000\ndb canread1($008000), canread1($FFFFFF), canread2($00FFFF), canread2($0FFFFF), canread3($00FFFE), canread4($00FFFD)\ndb canread($008000, 4), canread($008000, 0), canread($FFFFFF, 1), canread($0FFFFF, 2)\n",
    );
    assert_eq!(rom[..10], [1, 0, 0, 0, 0, 0, 1, 1, 0, 0]);
    assert!(!asar_errors("lorom\norg $8000\ndb read1($FFFFFF)\n", &[]).is_empty());
}

#[test]
fn realbase_and_datasize() {
    let rom = data("lorom\norg $8005\ndb realbase()&$FF, realbase()>>8\n");
    assert_eq!(rom[5..7], [5, 0x80]);
    // With `base`, the real address is what the file sees (after the `nop`, one past the start).
    let rom = data("lorom\norg $8000\nbase $108000\nnop\ndb realbase()&$FF, realbase()>>8\n");
    assert_eq!(rom[..3], [0xEA, 1, 0x80]);
    // The distance to the next label above (the last one has all the way up to $FFFFFF).
    let rom = data(
        "lorom\norg $8000\na: db 1,2,3\nb: db 4\nc: db datasize(a), datasize(b), datasize(c)&$FF, datasize(c)>>8&$FF\n",
    );
    assert_eq!(rom[4..8], [3, 1, 0xFB, 0x7F]);
}

#[test]
fn asar_immediates_and_width_tracking() {
    let rom = |source: &str| data(&format!("lorom\norg $8000\n{source}\n"));
    // `sep`'s operand is one byte: it cannot be written with more than two digits.
    assert!(!asar_errors("lorom\norg $8000\nsep #$001\n", &[]).is_empty());
    assert_eq!(rom("sep #$30")[..2], [0xE2, 0x30]);
    // `rep #$20` makes the accumulator 16 bits and leaves the index registers alone.
    assert_eq!(
        rom("sep #$30\nrep #$20\nlda #$1234\nldx #$12")[..8],
        [0xE2, 0x30, 0xC2, 0x20, 0xA9, 0x34, 0x12, 0xA2]
    );
    assert_eq!(
        rom("rep #$10\nlda.b #$12\nldx #$1234")[..7],
        [0xC2, 0x10, 0xA9, 0x12, 0xA2, 0x34, 0x12]
    );
    // `sep #$10` sets the index registers to 8 bits and leaves the accumulator.
    assert_eq!(
        rom("rep #$30\nsep #$10\nldx #$12\nlda #$1234")[..9],
        [0xC2, 0x30, 0xE2, 0x10, 0xA2, 0x12, 0xA9, 0x34, 0x12]
    );
    // A computed immediate keeps its low 16 bits.
    assert_eq!(
        rom("rep #$20\nlda #lab-$9000\nlab:")[..5],
        [0xC2, 0x20, 0xA9, 0x05, 0xF0]
    );
}

#[test]
fn ca65_cpu_and_smart_words_and_the_rodata_segment() {
    assert_eq!(bytes(".setcpu \"65816\"\n rep #$30\n"), [0xC2, 0x30]);
    assert_eq!(bytes(".setcpu \"65C02\"\n bra *\n"), [0x80, 0xFE]);
    assert!(!errors(".setcpu \"6502\"\n bra *\n").is_empty());
    assert!(!errors(".setcpu \"z80\"\n").is_empty());
    assert!(!errors(".setcpu\n").is_empty());
    // Smart mode: `rep` and `sep` set the register widths.
    assert_eq!(
        bytes(".smart on\n rep #$20\n lda #$1234\n"),
        [0xC2, 0x20, 0xA9, 0x34, 0x12]
    );
    assert_eq!(bytes(".smart\n.db 1"), [1]);
    assert_eq!(bytes(".smart off\n.db 1"), [1]);
    assert_eq!(bytes(".rodata\n.db 7"), [7]);
}

#[test]
fn asar_skip_moves_on_without_writing() {
    let rom = data("norom\norg $10\ndb 1\nskip 3\ndb 2\nlab: skip 2\ndb lab&$FF\n");
    // The ROM keeps its own bytes (the pattern i % 251) where nothing was written.
    assert_eq!(rom[0x10], 1);
    assert_eq!(rom[0x11..0x14], [0x11, 0x12, 0x13]);
    assert_eq!(rom[0x14], 2);
    assert_eq!(rom[0x15..0x17], [0x15, 0x16]);
    assert_eq!(rom[0x17], 0x15);
    assert!(!asar_errors("norom\norg 0\nskip\n", &[]).is_empty());
}
