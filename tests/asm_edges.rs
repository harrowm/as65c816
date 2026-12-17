//! Edges of the assembler core: branch ranges, operand sizes and their errors, alignment, and
//! the names of CPUs in refusals.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

/// The bytes, the errors (code and message), and the alignment of each object section.
type Run = (Vec<u8>, Vec<(&'static str, String)>, Option<Vec<u32>>);

fn run(source: &str, options: &Options) -> Run {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("main.s", &loader, &mut sink, options);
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
    let aligns = assembly
        .object
        .map(|o| o.sections.iter().map(|s| s.align).collect());
    (out, errors, aligns)
}

fn bytes(source: &str) -> Vec<u8> {
    let (out, errors, _) = run(source, &Options::default());
    assert!(errors.is_empty(), "{errors:?}");
    out
}

fn errors(source: &str) -> Vec<(&'static str, String)> {
    run(source, &Options::default()).1
}

#[test]
fn a_short_branch_reaches_exactly_128_back_and_127_forward() {
    // `bne` at $8000 ends at $8002; its target is 2 + displacement.
    assert_eq!(
        bytes(".org $8000\n bne $8081\n.res 127\n")[..2],
        [0xD0, 0x7F]
    );
    assert_eq!(bytes(".org $8000\n bne $7F82\n")[..2], [0xD0, 0x80]);
    assert_eq!(bytes(".org $8000\n bne $8002\n")[..2], [0xD0, 0x00]);
    let far = errors(".org $8000\n bne $8082\n");
    assert_eq!(far.len(), 1);
    assert!(far[0].1.contains("128 bytes away"), "{far:?}");
    let back = errors(".org $8000\n bne $7F81\n");
    assert!(back[0].1.contains("-129 bytes away"), "{back:?}");
}

#[test]
fn bra_becomes_brl_when_it_must() {
    // The same branch that `bne` cannot make: `bra` is one byte longer, and counts from the end of
    // its three bytes.
    let out = bytes(".org $8000\n bra $8082\n");
    assert_eq!(out[..3], [0x82, 0x7F, 0x00]);
    let out = bytes(".org $8000\n bra $7F81\n");
    assert_eq!(out[..3], [0x82, 0x7E, 0xFF]);
    // Inside the short range it stays short.
    assert_eq!(bytes(".org $8000\n bra $8001\n")[..2], [0x80, 0xFF]);
}

#[test]
fn a_long_branch_wraps_round_within_its_bank() {
    // From $0000 to $9000 is 36861 bytes: more than 32767, but the CPU wraps within the bank.
    let out = bytes(".org $0000\n bra $9000\n");
    assert_eq!(out[..3], [0x82, 0xFD, 0x8F]);
    let out = bytes(".org $0000\n brl $9000\n");
    assert_eq!(out[..3], [0x82, 0xFD, 0x8F]);
    // The other way round, from $9000 to $0010.
    let out = bytes(".org $9000\n brl $0010\n");
    assert_eq!(out[..3], [0x82, 0x0D, 0x70]);
    // Into another bank there is no wrapping, and the range is real.
    let far = errors(".org $0000\n brl $019000\n");
    assert_eq!(far.len(), 1);
    assert!(far[0].1.contains("16-bit displacement"), "{far:?}");
    // At the edge of the range: +32767 and -32768 from the end of the instruction.
    assert_eq!(bytes(".org $0000\n brl $8002\n")[..3], [0x82, 0xFF, 0x7F]);
    assert_eq!(bytes(".org $8000\n brl $0003\n")[..3], [0x82, 0x00, 0x80]);
}

#[test]
fn operand_sizes_and_their_limits() {
    assert_eq!(
        bytes(" lda $FF\n lda $100\n lda $FFFF\n lda $10000\n lda $FFFFFF\n"),
        [
            0xA5, 0xFF, 0xAD, 0x00, 0x01, 0xAD, 0xFF, 0xFF, 0xAF, 0x00, 0x00, 0x01, 0xAF, 0xFF,
            0xFF, 0xFF
        ]
    );
    let big = errors(" lda $1000000\n");
    assert_eq!(big.len(), 1);
    assert!(big[0].1.contains("24-bit"), "{big:?}");
    let negative = errors(" lda 0-1\n");
    assert_eq!(negative.len(), 1);
    assert!(negative[0].1.contains("negative"), "{negative:?}");
    // `jmp` becomes `jml` for another bank; `jsr` does not become `jsl`.
    assert_eq!(bytes(" jmp $123456\n"), [0x5C, 0x56, 0x34, 0x12]);
    assert_eq!(bytes(" jmp $1234\n"), [0x4C, 0x34, 0x12]);
    let jsr = errors(" jsr $123456\n");
    assert_eq!(jsr.len(), 1);
    assert!(jsr[0].1.contains("jsl"), "{jsr:?}");
    // A different mnemonic gets the plain message.
    let other = errors(" ldx $123456,y\n");
    assert_eq!(other.len(), 1);
    assert!(other[0].1.contains("no addressing mode"), "{other:?}");
    assert!(!other[0].1.contains("jsl"), "{other:?}");
    // And `jsr` with a mode that has no long form at all is the plain message too.
    let plain = errors(" jsr #1\n");
    assert!(!plain.is_empty());
    assert!(!plain[0].1.contains("jsl"), "{plain:?}");
}

#[test]
fn refusals_name_the_cpu() {
    let nmos = errors(".p02\n bra *\n");
    assert_eq!(nmos.len(), 1);
    assert!(nmos[0].1.contains("NMOS 6502"), "{nmos:?}");
    let cmos = errors(".pc02\n rep #$30\n");
    assert_eq!(cmos.len(), 1);
    assert!(cmos[0].1.contains("65C02"), "{cmos:?}");
    assert!(!cmos[0].1.contains("NMOS"), "{cmos:?}");
}

#[test]
fn align_pads_to_the_next_multiple_and_not_beyond() {
    assert_eq!(bytes(".org $8000\n.db 1\n.align 4\n.db 2"), [1, 0, 0, 0, 2]);
    assert_eq!(
        bytes(".org $8000\n.db 1,2,3,4\n.align 4\n.db 9"),
        [1, 2, 3, 4, 9]
    );
    assert_eq!(
        bytes(".org $8000\n.db 1,2,3,4,5\n.align 4, $EA\n.db 9"),
        [1, 2, 3, 4, 5, 0xEA, 0xEA, 0xEA, 9]
    );
    assert_eq!(bytes(".org $8000\n.db 1\n.align 1\n.db 2"), [1, 2]);
    assert_eq!(
        bytes(".org $8000\n.db 1\n.align $100\n.db 2")[255..],
        [0, 2]
    );
    assert!(!errors(".align 0").is_empty());
    assert!(!errors(".align 65537").is_empty());
    assert!(errors(".org $8000\n.align 65536").is_empty());
}

#[test]
fn a_section_that_aligns_asks_the_linker_for_the_common_multiple() {
    let mut options = Options::default();
    options.linking.object = true;
    let aligns = |source: &str| run(source, &options).2.unwrap();
    assert_eq!(aligns(".segment \"CODE\"\n.align 4\n nop\n")[0], 4);
    assert_eq!(
        aligns(".segment \"CODE\"\n.align 4\n.align 6\n nop\n")[0],
        12
    );
    assert_eq!(
        aligns(".segment \"CODE\"\n.align 6\n.align 4\n nop\n")[0],
        12
    );
    assert_eq!(
        aligns(".segment \"CODE\"\n.align 8\n.align 2\n nop\n")[0],
        8
    );
    assert_eq!(
        aligns(".segment \"CODE\"\n.align 3\n.align 5\n nop\n")[0],
        15
    );
}

fn error_count(source: &str, options: &Options) -> usize {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("main.s", &loader, &mut sink, options);
    let reported = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    assert_eq!(assembly.errors, reported, "the count and the reports agree");
    assembly.errors
}

#[test]
fn the_error_count_is_the_number_of_errors() {
    let options = Options::default();
    assert_eq!(error_count(".db 1", &options), 0);
    assert_eq!(error_count(".db 300", &options), 1);
    assert_eq!(error_count(".db 300\n.db 400\n.db 500", &options), 3);
    // A mistake the lowering finds stops the count there.
    assert_eq!(error_count(".bogus\n.db 300", &options), 1);
    // An object file is made without a layout.
    let mut both = Options::default();
    both.linking.object = true;
    both.linking.layout = Some(Default::default());
    assert_eq!(error_count(".db 1", &both), 1);
}

#[test]
fn each_layout_problem_is_an_error() {
    use as65c816::layout::{Area, Layout};
    let area = |name: &str, start| Area {
        name: name.into(),
        start,
        size: 2,
        ..Default::default()
    };
    let mut options = Options::default();
    options.linking.layout = Some(Layout {
        areas: vec![area("A", 0x8000), area("B", 0xC000)],
        segments: vec![("CODE".into(), "A".into()), ("DATA".into(), "B".into())],
        ..Default::default()
    });
    let source = ".segment \"CODE\"\n.db 1,2,3\n.segment \"DATA\"\n.db 1,2,3,4\n";
    assert_eq!(error_count(source, &options), 2);
    let fits = ".segment \"CODE\"\n.db 1,2\n.segment \"DATA\"\n.db 1\n";
    assert_eq!(error_count(fits, &options), 0);
}

#[test]
fn a_long_branch_to_another_bank_says_it_is_beyond_a_16_bit_displacement() {
    for source in [
        ".org $8000\n brl $018000\n",
        ".org $8000\n bra $018000\n",
        ".org $8000\n bra far\n .ds 300\n .org $018000\nfar: nop\n",
    ] {
        let found = errors(source);
        assert_eq!(found.len(), 1, "{source}: {found:?}");
        assert_eq!(found[0].0, "E0015", "{source}");
        assert!(
            found[0].1.contains("beyond a 16-bit displacement"),
            "{source}: {}",
            found[0].1
        );
    }
}

#[test]
fn a_bra_that_looked_far_in_an_early_pass_is_short_once_the_layout_settles() {
    // 200 forward `lda Far` grow by a byte each between the first two passes, so for a pass the
    // `bra` sees a target that is 200 bytes behind it. It must not stay a `brl` for that.
    let mut source = String::from(" .org $8000\n");
    source.push_str(&" lda Far\n".repeat(200));
    source.push_str(" lda Far\n beq @a\n nop\n bra @b\n@a:\n nop\n@b:\n rts\nFar = $A553\n");
    let (bytes, errors, _) = run(&source, &Options::default());
    assert!(errors.is_empty(), "{errors:?}");
    // 201 absolute loads, `beq`, `nop`, a two-byte `bra`, `nop`, `rts`.
    assert_eq!(bytes.len(), 201 * 3 + 2 + 1 + 2 + 1 + 1);
    // `nop`, `bra` over the next `nop`, `nop`, `rts`.
    assert_eq!(bytes[bytes.len() - 5..], [0xEA, 0x80, 0x01, 0xEA, 0x60]);
}

#[test]
fn org_in_an_object_file_says_to_pad_with_ds_and_that_padding_works() {
    let mut options = Options::default();
    options.linking.object = true;
    let (_, errors, _) = run(".segment CODE\n nop\n.org $10\n", &options);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].0, "E0021");
    assert!(errors[0].1.contains("ds ADDR - *"), "{}", errors[0].1);
    // The padding the message suggests puts the next label at that offset, as `.org` does in a
    // flat build.
    let mut loader = MemoryLoader::new();
    loader.insert(
        "o.s",
        b".segment CODE\n nop\n ds $10 - *\nHere: rts\n .word Here\n".as_slice(),
    );
    let mut sink = Diagnostics::new();
    let assembly = assemble("o.s", &loader, &mut sink, &options);
    assert!(assembly.succeeded());
    let section = &assembly.object.unwrap().sections[0];
    assert_eq!(section.bytes.len(), 0x10 + 1 + 2);
    assert_eq!(section.bytes[0x10], 0x60);
    assert_eq!(section.relocs.len(), 1, "`.word Here` is relocated");
    let flat = ".org $2000\n nop\n ds $2010 - *\nHere: rts\n .word Here\n";
    let (bytes, errors, _) = run(flat, &Options::default());
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(bytes.len(), 0x10 + 1 + 2);
    assert_eq!(bytes[0x10], 0x60);
}
