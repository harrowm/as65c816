//! What a macro does, the same in each syntax: the three engines (native `.macro`, asar's
//! `macro`/`%name()`, WLA-DX's `.MACRO`/`\1`) share no code beyond word substitution, so this
//! pins down what they must agree on before anyone tries to share more.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

/// The bytes a program in `dialect` assembles to (asar's come from a ROM of zeros), or the errors.
fn run(dialect: Dialect, body: &str) -> Result<Vec<u8>, Vec<String>> {
    let source = match dialect {
        Dialect::Asar => format!("lorom\norg $008000\n{body}\n"),
        Dialect::Wla => format!(
            ".MEMORYMAP\nDEFAULTSLOT 0\nSLOT 0 $8000 $8000\n.ENDME\n\
             .ROMBANKMAP\nBANKSTOTAL 1\nBANKSIZE $8000\nBANKS 1\n.ENDRO\n\
             .BANK 0 SLOT 0\n.ORG 0\n.SECTION \"m\" FREE\n{body}\n.ENDS\n"
        ),
        _ => format!(".org $8000\n{body}\n"),
    };
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = dialect;
    if dialect == Dialect::Asar {
        options.inputs.rom = Some(vec![0; 0x8000]);
    }
    let assembly = assemble("t.s", &loader, &mut sink, &options);
    let errors: Vec<String> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    if !errors.is_empty() {
        return Err(errors);
    }
    if let Some(rom) = assembly.rom {
        return Ok(rom);
    }
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    Ok(out)
}

/// Does `bytes` have `run` somewhere in it?
fn has(bytes: &[u8], run: &[u8]) -> bool {
    bytes.windows(run.len()).any(|w| w == run)
}

/// The same program in each syntax gives the same bytes.
fn agree(native: &str, asar: &str, wla: &str, expected: &[u8]) {
    for (dialect, text) in [
        (Dialect::Native, native),
        (Dialect::Asar, asar),
        (Dialect::Wla, wla),
    ] {
        let bytes = run(dialect, text).unwrap_or_else(|e| panic!("{dialect:?}: {e:?}\n{text}"));
        assert!(
            has(&bytes, expected),
            "{dialect:?}: {bytes:02x?} does not have {expected:02x?}\n{text}"
        );
    }
}

#[test]
fn an_argument_goes_where_the_parameter_is() {
    agree(
        ".macro load v\n lda #v\n.endmacro\n load 5\n load 9",
        "macro load(v)\n lda #<v>\nendmacro\n %load(5)\n %load(9)",
        ".MACRO load\n lda #\\1\n.ENDM\n load 5\n load 9",
        &[0xa9, 5, 0xa9, 9],
    );
}

#[test]
fn two_arguments_keep_their_order() {
    agree(
        ".macro two a, b\n .byte a, b\n.endmacro\n two 1, 2",
        "macro two(a, b)\n db <a>,<b>\nendmacro\n %two(1, 2)",
        ".MACRO two\n .DB \\1, \\2\n.ENDM\n two 1, 2",
        &[1, 2],
    );
}

#[test]
fn a_macro_can_call_another() {
    agree(
        ".macro inner a\n .byte a\n.endmacro\n.macro outer a\n inner a\n inner a+1\n.endmacro\n outer 7",
        "macro inner(a)\n db <a>\nendmacro\nmacro outer(a)\n %inner(<a>)\n %inner(<a>+1)\nendmacro\n %outer(7)",
        ".MACRO inner\n .DB \\1\n.ENDM\n.MACRO outer\n inner \\1\n inner \\1+1\n.ENDM\n outer 7",
        &[7, 8],
    );
}

#[test]
fn a_parameter_is_a_whole_word() {
    // The parameter `a` must not be replaced inside `ab` (native and asar name their parameters;
    // WLA-DX numbers them, so it has no such case).
    let native = run(
        Dialect::Native,
        "ab = 3\n.macro m a\n .byte a, ab\n.endmacro\n m 1",
    )
    .unwrap();
    assert!(has(&native, &[1, 3]), "{native:02x?}");
    let asar = run(
        Dialect::Asar,
        "!ab = 3\nmacro m(a)\n db <a>,!ab\nendmacro\n %m(1)",
    )
    .unwrap();
    assert!(has(&asar, &[1, 3]), "{asar:02x?}");
}

#[test]
fn a_label_inside_a_macro_can_be_used_by_more_than_one_call() {
    // Native `.local`, asar `?label`; both make a name of their own for each call.
    let native = run(
        Dialect::Native,
        ".macro spin\n .local again\nagain: bra again\n.endmacro\n spin\n spin",
    )
    .unwrap();
    assert!(has(&native, &[0x80, 0xfe, 0x80, 0xfe]), "{native:02x?}");
    let asar = run(
        Dialect::Asar,
        "macro spin()\n ?again: bra ?again\nendmacro\n %spin()\n %spin()",
    )
    .unwrap();
    assert!(has(&asar, &[0x80, 0xfe, 0x80, 0xfe]), "{asar:02x?}");
}

#[test]
fn a_macro_that_calls_itself_forever_is_an_error_not_a_hang() {
    for (dialect, text) in [
        (Dialect::Native, ".macro r\n r\n.endmacro\n r"),
        (Dialect::Asar, "macro r()\n %r()\nendmacro\n %r()"),
        (Dialect::Wla, ".MACRO r\n r\n.ENDM\n r"),
    ] {
        assert!(
            run(dialect, text).is_err(),
            "{dialect:?} accepted a macro that never ends"
        );
    }
}

#[test]
fn a_call_with_too_few_arguments_is_an_error() {
    assert!(
        run(
            Dialect::Asar,
            "macro two(a, b)\n db <a>,<b>\nendmacro\n %two(1)"
        )
        .is_err()
    );
}
