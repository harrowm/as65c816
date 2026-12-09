//! WLA-DX's dialect end to end: source text to ROM. The expected bytes were taken from the real
//! `wla-65816` and `wlalink` (v10.8) on the same source, so each test fails if the behaviour
//! it names is missing. (The corpus runner, `wla_corpus.rs`, checks whole programs when the tools
//! are installed; these run everywhere.)

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

const MAP: &str = ".MEMORYMAP\nSLOTSIZE $8000\nDEFAULTSLOT 0\nSLOT 0 $8000\n.ENDME\n.ROMBANKSIZE $8000\n.ROMBANKS 4\n";

fn build(source: &str) -> Result<Vec<u8>, Vec<String>> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.dialect = Dialect::Wla;
    let assembly = assemble("t.s", &loader, &mut sink, &options);
    let errors: Vec<String> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(assembly.rom.expect("a ROM"))
}

fn rom(body: &str) -> Vec<u8> {
    build(&format!("{MAP}{body}")).unwrap_or_else(|e| panic!("{body}: {e:?}"))
}

#[test]
fn rom_is_every_bank_padded_with_zero() {
    let r = rom(".BANK 0 SLOT 0\n.ORG 2\n.db 1,2\n");
    assert_eq!(r.len(), 4 * 0x8000);
    assert_eq!(&r[..6], &[0, 0, 1, 2, 0, 0]);
}

#[test]
fn bank_keeps_the_offset_it_had_reached() {
    // The second `.BANK` goes on at offset 1, not 0 (as the real tool does).
    let r = rom(".BANK 1\n.db 7\n.BANK 2\n.db 7\n");
    assert_eq!(r[0x8000], 7);
    assert_eq!(r[0x10000], 0);
    assert_eq!(r[0x10001], 7);
}

#[test]
fn sections_are_placed_by_kind_and_align_is_on_the_bank_offset() {
    let r = rom(
        ".BANK 0 SLOT 0\n.SECTION \"A\" FORCE ORG $10\n.db 1,1,1,1\n.ENDS\n\
         .SECTION \"B\" FREE\n.db 2,2,2,2,2,2,2,2\n.ENDS\n\
         .SECTION \"C\" SEMIFREE ORG $100\n.db 3,3\n.ENDS\n\
         .SECTION \"D\" SUPERFREE\n.db 4,4\n.ENDS\n",
    );
    assert_eq!(&r[..10], &[2, 2, 2, 2, 2, 2, 2, 2, 4, 4]);
    assert_eq!(&r[0x10..0x14], &[1; 4]);
    assert_eq!(&r[0x100..0x102], &[3, 3]);
    let aligned =
        rom(".BANK 0 SLOT 0\n.ORG 9\n.db 1\n.SECTION \"T\" ALIGN $12 FREE\n.dsb 15, 5\n.ENDS\n");
    assert_eq!(aligned[0x12], 5);
}

#[test]
fn section_follows_and_base_shows_in_the_bank_byte() {
    // Tail is put right after A (in A's bank, whatever bank it asks for); labels carry the BASE.
    let r = rom(
        ".BASE $C0\n.BANK 1 SLOT 0\n.SECTION \"A\" FORCE ORG 0\n.db 1\n.ENDS\n\
         .SECTION \"Tail\" APPENDTO \"A\" BANK 0\nt: .dl t\n.ENDS\n",
    );
    assert_eq!(&r[0x8000..0x8005], &[1, 0x01, 0x80, 0xC1, 0]);
}

#[test]
fn ram_sections_take_addresses_and_no_bytes() {
    let r = rom(
        ".RAMSECTION \"vars\" BANK 0 SLOT 0\nfirst: db\nsecond: dw\nthird: dsb 4\n.ENDS\n\
         .BANK 0\n.ORG 0\n.dw first, second, third\n",
    );
    assert_eq!(&r[..6], &[0, 0x80, 1, 0x80, 3, 0x80]);
}

#[test]
fn address_size_follows_the_value_until_16bit_or_24bit() {
    let r = rom(
        ".BANK 0\n.ORG 0\nsta $50\nsta $5012\nsta $123456\n.16BIT\nsta $50\nsta.b $50\n.24BIT\nsta $50\n.8BIT\nsta $50\n",
    );
    assert_eq!(
        &r[..],
        &r[..0][..]
            .iter()
            .chain(
                [
                    0x85, 0x50, 0x8D, 0x12, 0x50, 0x8F, 0x56, 0x34, 0x12, 0x8D, 0x50, 0x00, 0x85,
                    0x50, 0x8F, 0x50, 0x00, 0x00, 0x85, 0x50
                ]
                .iter()
            )
            .chain(r[20..].iter())
            .copied()
            .collect::<Vec<u8>>()[..]
    );
}

#[test]
fn a_suffix_on_the_operand_is_the_same_as_on_the_mnemonic() {
    let r = rom(".BANK 0\n.ORG 0\nsta $50.w\nsta $50.l\nlda $5012.w + 1\n");
    assert_eq!(
        &r[..10],
        &[0x8D, 0x50, 0x00, 0x8F, 0x50, 0x00, 0x00, 0xAD, 0x13, 0x50]
    );
}

#[test]
fn a_suffix_sets_the_width_of_an_immediate_whatever_the_state() {
    let r = rom(".BANK 0\n.ORG 0\nsep #$30\nlda.w #$69\nrep #$30\nlda.b #$69\nldx.w #$1234\n");
    assert_eq!(
        &r[..12],
        &[
            0xE2, 0x30, 0xA9, 0x69, 0x00, 0xC2, 0x30, 0xA9, 0x69, 0xA2, 0x34, 0x12
        ]
    );
}

#[test]
fn a_branch_to_a_bare_number_takes_it_as_the_displacement() {
    let r = rom(".BANK 0\n.ORG 0\nbra 5\nbeq 5\nbra 1+1\nbrl 2\nper 1\nhere: bra here\n");
    assert_eq!(
        &r[..16],
        &[
            0x80, 5, 0xF0, 5, 0x80, 2, 0x82, 2, 0, 0x62, 1, 0, 0x80, 0xFE, 0, 0
        ]
    );
}

#[test]
fn mvn_takes_one_16_bit_operand_or_two_banks() {
    let r = rom(".BANK 0\n.ORG 0\nmvn $3536\nmvn $35,$36\nmvp $12,$34\n");
    assert_eq!(
        &r[..9],
        &[0x54, 0x36, 0x35, 0x54, 0x36, 0x35, 0x44, 0x34, 0x12]
    );
}

#[test]
fn functions_defines_and_anonymous_labels() {
    let r = rom(
        ".FUNCTION MK16(hi, lo) (hi * 256 + lo)\n.DEFINE X = 3 - 1\n.BANK 0\n.ORG 0\n\
         .dw MK16(1, 2)\n.db X\nper +\n+\n",
    );
    assert_eq!(&r[..8], &[2, 1, 2, 0x62, 0, 0, 0, 0]);
}

#[test]
fn comments_in_all_three_forms() {
    let r = rom(".BANK 0\n.ORG 0\n.db 1 ; one\n.db 2 // two\n/* three\n.db 9 */\n.db 3\n");
    assert_eq!(&r[..4], &[1, 2, 3, 0]);
}

#[test]
fn the_snes_header_vectors_and_checksum() {
    let r = rom(
        ".SNESHEADER\nID \"ABCD\"\nNAME \"Testing\"\nLOROM\nSLOWROM\nCARTRIDGETYPE $13\nROMSIZE $0c\n\
         SRAMSIZE $03\nCOUNTRY $01\nLICENSEECODE $12\nVERSION 02\n.ENDSNES\n\
         .SNESNATIVEVECTOR\nNMI hotto\nIRQ $9abc\n.ENDNATIVEVECTOR\n\
         .BANK 0 SLOT 0\n.ORG 0\nhotto: nop\n",
    );
    assert_eq!(&r[0x7FB2..0x7FB6], b"ABCD");
    assert_eq!(&r[0x7FC0..0x7FC7], b"Testing");
    assert_eq!(r[0x7FC7], 0); // the name is not padded with spaces
    assert_eq!(
        &r[0x7FD5..0x7FDC],
        &[0x20, 0x13, 0x0C, 0x03, 0x01, 0x12, 0x02]
    );
    assert_eq!(&r[0x7FEA..0x7FEC], &[0x00, 0x80]); // NMI = hotto = $8000
    assert_eq!(&r[0x7FEE..0x7FF0], &[0xBC, 0x9A]);
    // The checksum and its complement add up to $FFFF, and the checksum is what the console sums.
    let (comp, sum) = (
        u16::from_le_bytes([r[0x7FDC], r[0x7FDD]]),
        u16::from_le_bytes([r[0x7FDE], r[0x7FDF]]),
    );
    assert_eq!(comp ^ sum, 0xFFFF);
    let mut image = r.clone();
    image[0x7FDC..0x7FE0].copy_from_slice(&[0xFF, 0xFF, 0, 0]);
    let total: u32 = image.iter().map(|&b| u32::from(b)).sum();
    assert_eq!(u32::from(sum), total & 0xFFFF);
}

#[test]
fn an_unnamed_map_mode_byte_and_an_expanded_header() {
    let r = rom(
        ".HIROM\n.FASTROM\n.NAME \"Hi\"\n.SNESEXPANDEDHEADER\nMAKERCODE \"AB\"\nGAMECODE \"GM01\"\nEXPANSIONFLASHSIZE $02\nCHIPSETSUBTYPE $05\n.ENDSNES\n",
    );
    assert_eq!(&r[0xFFC0..0xFFC2], b"Hi");
    assert_eq!(r[0xFFD5], 0x31);
    assert_eq!(&r[0xFFB0..0xFFB6], b"ABGM01");
    assert_eq!((r[0xFFBC], r[0xFFBF]), (2, 5));
}

#[test]
fn a_checksum_of_a_rom_that_is_not_a_power_of_two_mirrors_the_rest() {
    // 12 Mbit: the first 8 Mbit once and the last 4 Mbit twice (the real tool's answer: $FC39).
    let source = ".LOROM\n.MEMORYMAP\nSLOTSIZE $8000\nDEFAULTSLOT 0\nSLOT 0 $8000\n.ENDME\n\
        .ROMBANKSIZE $8000\n.ROMBANKS $30\n.BANK $1f\n.db $10\n.BANK $2e\n.db $01\n\
        .BANK 0\n.ORG $7fd9\n.db \"CK>\"\n.ORG $7fe0\n.db \"<CK\"\n.COMPUTESNESCHECKSUM\n";
    let r = build(source).unwrap();
    assert_eq!(
        &r[0x7FDC..0x7FE0],
        &[0x36 + 0x03, 0xFC, 0xC6, 0x03][..0]
            .iter()
            .chain(&[0x39, 0xFC, 0xC6, 0x03])
            .copied()
            .collect::<Vec<u8>>()[..]
    );
}

#[test]
fn mistakes_are_reported_with_a_message() {
    let check = |body: &str, wanted: &str| {
        let result = build(&format!("{MAP}{body}"));
        let message = result
            .map(|r| format!("built {} bytes", r.len()))
            .unwrap_or_else(|e| e.join("|"));
        assert!(message.contains(wanted), "{body:?}: {message}");
    };
    check(".db 1\n", "outside a section");
    check(".BANK 9 SLOT 0\n.ORG 0\n.db 1\n", "bank");
    check(".SECTION \"A\" FREE\n.SECTION \"B\" FREE\n", "nested");
    check(
        ".SECTION \"A\" BOGUS 3\n.ENDS\n",
        "unknown section parameter",
    );
}
