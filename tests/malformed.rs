//! Malformed input to the asar and native/ca65 front ends: each is an error with a message, never
//! a panic and never a silent build. (The WLA-DX ones are in `wla_errors.rs`.)

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

fn errors(dialect: Dialect, source: &str) -> Vec<String> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = dialect;
    if dialect == Dialect::Asar {
        options.inputs.rom = Some(vec![0u8; 0x8000]);
    }
    assemble("t.s", &loader, &mut sink, &options);
    sink.iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect()
}

fn refused(dialect: Dialect, source: &str, says: &str) {
    let found = errors(dialect, source);
    assert!(
        found.iter().any(|e| e.contains(says)),
        "{source:?}: wanted `{says}`, got {found:?}"
    );
}

#[test]
fn malformed_asar_is_refused_with_a_message() {
    let cases: &[(&str, &str)] = &[
        ("lda #", "expected an expression"),
        ("lda (", "expected"),
        ("db", "takes at least 1"),
        ("dw 1,", "expected an expression"),
        ("macro m(a)\n  db <a>\nendmacro\n%m()", "takes 1 argument"),
        ("macro m(a)\n  db <a>\n", "never closed"),
        ("endmacro", "no matching"),
        ("if 1\n  db 1\n", "never closed"),
        ("endif", "without a matching"),
        ("else", "without a matching"),
        ("while 1 == 2\n", "never closed"),
        ("namespace", "namespace name"),
        ("incsrc \"nothing.asm\"", "file not found"),
        ("incbin \"nothing.bin\"", "file not found"),
        ("lda $1000000", "24-bit"),
        ("lda.q $10", "unknown size suffix"),
        ("bne nowhere", "undefined symbol"),
        ("db $100", "does not fit"),
        ("pad", "takes 1 argument"),
        ("assert 1 == 2", "assertion failed"),
        ("struct s $100\n", "never closed"),
        ("db 1/0", "division by zero"),
        ("math pri maybe", "`math` takes"),
        ("spcblock $10", "without an `endspcblock`"),
        ("table \"nothing.tbl\"", "cannot read the table file"),
    ];
    for (body, says) in cases {
        refused(Dialect::Asar, &format!("lorom\norg $8000\n{body}"), says);
    }
}

#[test]
fn malformed_ca65_is_refused_with_a_message() {
    let cases: &[(&str, &str)] = &[
        ("  lda #", "expected an expression"),
        ("  lda (", "expected"),
        ("  lda ($10,x", "expected `)`"),
        (".byte", "takes at least 1"),
        (".word 1,", "expected an expression"),
        (".macro m a\n.byte a\n", "never closed"),
        (".endmacro", "no matching"),
        (".if 1\n.byte 1\n", "never closed"),
        (".endif", "without a matching"),
        (".else", "without a matching"),
        (".repeat 2\n", "never closed"),
        (".endrepeat", "no matching"),
        (".proc p\n", "never closed"),
        (".endproc", "without a `.proc`"),
        (".scope s\n", "never closed"),
        (".include \"nothing.inc\"", "file not found"),
        (".incbin \"nothing.bin\"", "file not found"),
        ("x: .byte 1\nx: .byte 2", "already defined"),
        ("  bne nowhere", "undefined symbol"),
        ("  lda $1000000", "24-bit"),
        (".byte 256", "does not fit"),
        (".byte 1/0", "division by zero"),
        (".org", "takes 1 argument"),
        (".segment", "takes 1 argument"),
        (".res", "takes 1 to 2"),
        (".res -1", "out of range"),
        (".align 0", "out of range"),
        (".import", "takes names"),
        (".export", "takes names"),
        (".define", "needs a name"),
        (".define A(", "no `)`"),
        (".byte (1", "expected `)`"),
        (".byte 1)", "unexpected text"),
        ("  lda.q $10", "unknown size suffix"),
        ("  nosuchop $10", "unknown instruction"),
        (".unknowndirective 1", "unknown directive"),
        (".ifdef", "needs a name"),
        (".local", "unknown directive"),
        (".pushseg\n.popseg\n.popseg", "without a `.pushseg`"),
        (".setcpu \"nothing\"", "not a CPU"),
    ];
    for (body, says) in cases {
        refused(Dialect::Ca65, body, says);
    }
}

#[test]
fn an_unclosed_block_is_reported_where_it_was_opened() {
    let cases = [
        (Dialect::Ca65, "  nop\n.proc p\n  nop\n", "never closed"),
        (Dialect::Ca65, "  nop\n.scope\n  nop\n", "never closed"),
        (
            Dialect::Asar,
            "lorom\norg $8000\nnop\nstruct s $100\n",
            "never closed",
        ),
    ];
    for (dialect, source, says) in cases {
        let mut loader = MemoryLoader::new();
        loader.insert("t.s", source.as_bytes());
        let mut sink = Diagnostics::new();
        let mut options = Options::default();
        options.language.dialect = dialect;
        if dialect == Dialect::Asar {
            options.inputs.rom = Some(vec![0u8; 0x8000]);
        }
        let assembly = assemble("t.s", &loader, &mut sink, &options);
        let d = sink
            .iter()
            .find(|d| d.message.contains(says))
            .unwrap_or_else(|| panic!("{source:?}: no `{says}`"));
        let span = d.span.expect("the error has a place");
        let resolved = as65c816::lower::resolve_span(&assembly.files, span);
        let line = source[..resolved.start as usize].matches('\n').count() + 1;
        let want = if dialect == Dialect::Asar { 4 } else { 2 };
        assert_eq!(line, want, "{source:?}");
    }
}
