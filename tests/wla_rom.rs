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
    options.language.dialect = Dialect::Wla;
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
    // (Code before any `.BANK` is fine: the real tool puts it at the start of the default slot.)
    check(".db 1\n", "built");
    check(".ENDS\n", "without a `.SECTION`");
    check(".BANK 9 SLOT 0\n.ORG 0\n.db 1\n", "bank");
    check(".SECTION \"A\" FREE\n.SECTION \"B\" FREE\n", "nested");
    check(
        ".SECTION \"A\" BOGUS 3\n.ENDS\n",
        "unknown section parameter",
    );
}

#[test]
fn structs_enums_and_instances_in_ram_define_member_addresses() {
    // From the real tool: members are offsets from the instance; an `INSTANCEOF` with no name
    // brings the fields in without a prefix.
    let r = rom(".STRUCT ch\ndataPtr dw\ndataPos dw\n.ENDST\n\
         .STRUCT rh\nINSTANCEOF ch\nextra1 db\nextra2 db\n.ENDST\n\
         .ENUM $0000\nchan1 INSTANCEOF ch\nchan2 INSTANCEOF ch\nchan3 INSTANCEOF rh\n.ENDE\n\
         .BANK 0 SLOT 0\n.ORG 0\n\
         .db chan1.dataPtr, chan1.dataPos\n.db chan2.dataPtr, chan2.dataPos\n\
         .db chan3.dataPtr, chan3.dataPos\n.db chan3.extra1, chan3.extra2\n.db _sizeof_rh\n");
    assert_eq!(&r[..9], &[0, 2, 4, 6, 8, 10, 12, 13, 6]);
}

#[test]
fn ram_sections_may_hold_struct_instances() {
    let r = rom(".STRUCT obj\nposX db\nposY db\n.ENDST\n\
         .RAMSECTION \"vars\" BANK 0 SLOT 0\nm DW\np DB\nenemy1 INSTANCEOF obj\nINSTANCEOF obj\n\
         hello DB\n.ENDS\n\
         .BANK 0\n.ORG $20\n.dw m, p, enemy1.posX, enemy1.posY, posX, posY, hello\n");
    assert_eq!(
        &r[0x20..0x20 + 14],
        &[
            0, 0x80, 2, 0x80, 3, 0x80, 4, 0x80, 5, 0x80, 6, 0x80, 7, 0x80
        ]
    );
}

#[test]
fn dstruct_writes_its_values_in_member_order() {
    let r = rom(".STRUCT z\na db\nc db\n.ENDST\n.BANK 0\n.ORG 0\n\
         .DSTRUCT z1 INSTANCEOF z VALUES\na: .db 1\nc: .db 1+2+3\n.ENDST\n.db z1, z1.a, z1.c\n");
    assert_eq!(&r[..5], &[1, 6, 0x00, 0x00, 1]);
}

#[test]
fn macros_are_text_with_numbered_arguments_and_a_call_counter() {
    // Any number of arguments may be given; `\@` counts the calls from 0.
    let r = rom(
        ".MACRO one\n.db \\1\n.ENDM\n.MACRO ctr\n.DB \\@, \\@+1, 1+\\@+1, \\@-1\n.ENDM\n\
         .MACRO named ARGS a, b\n.dw a+b\n.ENDM\n\
         .BANK 0\n.ORG 0\none 5, 6, 7\nctr\nctr\nnamed 1, 2\n",
    );
    assert_eq!(&r[..11], &[5, 0, 1, 2, 0xFF, 1, 2, 3, 0, 3, 0]);
}

#[test]
fn a_file_is_included_where_it_stands_so_what_it_defines_is_known_after() {
    let mut loader = MemoryLoader::new();
    loader.insert(
        "t.s",
        format!("{MAP}.BANK 0\n.ORG 0\n.INCLUDE \"m.i\"\nm\n").as_bytes(),
    );
    loader.insert("m.i", b".MACRO m\n.db 7\n.ENDM\n");
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Wla;
    let assembly = assemble("t.s", &loader, &mut sink, &options);
    assert!(
        assembly.succeeded(),
        "{:?}",
        sink.iter().map(|d| d.message.clone()).collect::<Vec<_>>()
    );
    assert_eq!(assembly.rom.unwrap()[0], 7);
}

#[test]
fn a_rombankmap_gives_each_bank_its_own_size() {
    let source = ".MEMORYMAP\nSLOTSIZE $100\nDEFAULTSLOT 0\nSLOT 0 $0\n.ENDME\n\
        .ROMBANKMAP\nBANKSTOTAL 3\nBANKSIZE $100\nBANKS 1\nBANKSIZE $200\nBANKS 2\n.ENDRO\n\
        .BANK 2\n.ORG 0\n.db 9\n";
    let r = build(source).unwrap();
    assert_eq!(r.len(), 0x100 + 2 * 0x200);
    assert_eq!(r[0x300], 9);
}

#[test]
fn a_forced_section_with_no_org_starts_where_the_code_had_got_to() {
    let r = rom(".BANK 0\n.ORG 0\n.db 1,2,3\n.SECTION \"M\" FORCE\n.db 4\n.ENDS\n");
    assert_eq!(&r[..4], &[1, 2, 3, 4]);
}

#[test]
fn data_with_a_name_in_it_is_cut_to_its_width_and_a_bare_number_is_an_error() {
    let r = rom(".BANK 1\n.ORG 0\nhere: .dw here+$10000, here\n");
    assert_eq!(&r[0x8000..0x8004], &[0, 0x80, 0, 0x80]);
    let result = build(&format!("{MAP}.BANK 0\n.ORG 0\n.db 300\n"));
    assert!(result.unwrap_err().join("|").contains("does not fit"));
}

#[test]
fn space_separated_data_items() {
    let r = rom(".BANK 0\n.ORG 0\n.db $00 $01 2+3 $04\n");
    assert_eq!(&r[..4], &[0, 1, 5, 4]);
}

#[test]
fn the_wla_example_builds_a_valid_snes_rom() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/wla-snes/main.s"),
    )
    .unwrap();
    let r = build(&source).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(r.len(), 0x10000);
    assert_eq!(&r[0x7FC0..0x7FCE], b"WLA RED SCREEN");
    assert_eq!(r[0x7FD5], 0x20); // LoROM, slow
    // The reset vector points at `Start`, the first byte of bank 0 ($8000), which is `sei`.
    assert_eq!(&r[0x7FFC..0x7FFE], &[0x00, 0x80]);
    assert_eq!(r[0], 0x78);
    // The checksum is the sum of every byte, with its own fields counted as $FFFF and $0000.
    let stored = u16::from_le_bytes([r[0x7FDE], r[0x7FDF]]);
    let mut image = r.clone();
    image[0x7FDC..0x7FE0].copy_from_slice(&[0xFF, 0xFF, 0, 0]);
    let sum: u32 = image.iter().map(|&b| u32::from(b)).sum();
    assert_eq!(u32::from(stored), sum & 0xFFFF);
}

#[test]
fn the_command_line_builds_a_wla_program_to_a_rom_file() {
    use assert_cmd::Command;
    let dir = std::env::temp_dir().join(format!("as65-wla-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("t.s");
    std::fs::write(&source, format!("{MAP}.BANK 0\n.ORG 0\n.db 1,2,3\n")).unwrap();
    let out = dir.join("t.rom");
    let run = |dialect: &str| {
        Command::cargo_bin("as65c816")
            .unwrap()
            .arg("build")
            .arg(&source)
            .arg("--no-project")
            .args(["--dialect", dialect])
            .arg("-o")
            .arg(&out)
            .output()
            .unwrap()
    };
    assert!(run("wla").status.success());
    let rom = std::fs::read(&out).unwrap();
    assert_eq!(rom.len(), 4 * 0x8000);
    assert_eq!(&rom[..3], &[1, 2, 3]);
    // The same text is not a program in native syntax.
    assert!(!run("native").status.success());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn struct_members_are_offsets_and_a_parenthesised_operand_with_a_suffix_is_an_expression() {
    // From the real tool: `(e).w,X` is absolute indexed (`bd`), not indirect.
    let r = rom(".STRUCT ins\na dw\nbb db\nc dw\n.ENDST\n.BANK 0\n.ORG 0\n\
         lda (ins.c+1).w,X\nlda ins.bb.w,X\n.dw ins.c\n");
    assert_eq!(&r[..8], &[0xBD, 4, 0, 0xBD, 2, 0, 3, 0]);
}

#[test]
fn a_word_at_the_margin_is_a_label_even_without_a_colon() {
    let r = rom(".BANK 0\n.ORG 0\nstart\n nop\nnext lda #1\n bra start\n.dw next\n");
    assert_eq!(&r[..7], &[0xEA, 0xA9, 1, 0x80, 0xFB, 1, 0x80]);
}

#[test]
fn incbin_takes_skip_read_swap_and_fsize() {
    let mut loader = MemoryLoader::new();
    loader.insert(
        "t.s",
        format!(
            "{MAP}.BANK 0\n.ORG 0\n.INCBIN \"d.bin\" SKIP 1 READ 4 SWAP FSIZE size\n.db size\n"
        )
        .as_bytes(),
    );
    loader.insert("d.bin", [9, 1, 2, 3, 4, 5]);
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Wla;
    let assembly = assemble("t.s", &loader, &mut sink, &options);
    assert!(assembly.succeeded());
    assert_eq!(&assembly.rom.unwrap()[..5], &[2, 1, 4, 3, 6]);
}

#[test]
fn undefine_forgets_a_text_define() {
    let r = rom(".DEFINE W \"A\"\n.BANK 0\n.ORG 0\n.db W\n.UNDEFINE W\n.DEFINE W \"B\"\n.db W\n");
    assert_eq!(&r[..2], b"AB");
}

#[test]
fn an_ascii_table_changes_asc_and_asc_calls_from_where_it_is_read() {
    // From the real tool: strings in `.db` are not mapped; `.asc` and `asc()` are, with the
    // table in force at that point.
    let r = rom(".BANK 0\n.ORG 0\n.asc \"AB\"\n.db asc('A')\n\
         .ASCIITABLE\nMAP \"A\" TO \"Z\" = 0\nMAP '\\n' = $50\n.ENDA\n\
         .asc \"AB\"\n.db \"AB\", asc('B') + 1, asc('\\n'), asc($a), '\\n'\nand asc('A')\n");
    assert_eq!(
        &r[..13],
        &[65, 66, 65, 0, 1, 65, 66, 2, 0x50, 0x50, 10, 0x25, 0]
    );
}

#[test]
fn a_label_is_its_slot_address_and_its_bank_is_kept_apart() {
    // From the real tool (a label at $8010 in bank 2): arithmetic sees the 16-bit address, a long
    // field gets the bank added, and `:` goes up by one bank for each slot's worth added.
    let r = rom(".BANK 2\n.ORG $10\nt: nop\n.BANK 0\n.ORG 0\n\
         .dw (t - $8000) >> 3\n.dl t\n.dl t+$8000\n.dl t-$8000\n\
         .db :t, :(t), bank(t), :t+1, :(t+$8000), :(t+$18000)\n\
         jml t\njsl t+1\nlda.l t\nlda t\n.dw t\n");
    assert_eq!(&r[..2], &[2, 0]);
    assert_eq!(&r[2..5], &[0x10, 0x80, 2]);
    assert_eq!(&r[5..8], &[0x10, 0x00, 3]);
    assert_eq!(&r[8..11], &[0x10, 0x00, 2]);
    assert_eq!(&r[11..17], &[2, 2, 2, 3, 3, 5]);
    assert_eq!(&r[17..21], &[0x5C, 0x10, 0x80, 2]);
    assert_eq!(&r[21..25], &[0x22, 0x11, 0x80, 2]);
    assert_eq!(&r[25..29], &[0xAF, 0x10, 0x80, 2]);
    assert_eq!(&r[29..34], &[0xAD, 0x10, 0x80, 0x10, 0x80]);
}

#[test]
fn a_constant_defined_from_a_label_keeps_its_bank() {
    let r =
        rom(".BANK 1\n.ORG 0\nt: nop\n.DEFINE K t+1\n.BANK 0\n.ORG 0\n.dw K\n.db :K, bank(K)\n");
    assert_eq!(&r[..4], &[1, 0x80, 1, 1]);
}

#[test]
fn the_bank_of_the_counter_and_of_ram_labels_follow_the_same_rule() {
    let r = rom(
        ".BASE $20\n.RAMSECTION \"r\" BANK $7E SLOT 0 RETURNORG\nv DB\nw DB\n.ENDS\n\
         .BANK 0\n.ORG $100\n.db :v, :w, :CADDR, v, w\n",
    );
    assert_eq!(&r[0x100..0x105], &[0x9E, 0x9E, 0x20, 0x00, 0x01]);
}

#[test]
fn sine_tables_write_steps_plus_one_values_cut_toward_zero() {
    // From the real tool: `.dbsin 0.2, 10, 3.2, 120, 1.3` writes 11 values.
    let r = rom(".BANK 0\n.ORG 0\n.dbsin 0.2, 10, 3.2, 120, 1.3\n.dwcos 0, 2, 120, 100, 0\n");
    assert_eq!(
        &r[..11],
        &[
            0x01, 0x08, 0x0F, 0x15, 0x1C, 0x22, 0x29, 0x2F, 0x35, 0x3B, 0x41
        ]
    );
    assert_eq!(&r[11..17], &[100, 0, 0xCF, 0xFF, 0xCE, 0xFF]);
}

#[test]
fn tables_write_values_in_columns_and_strings_are_numbers() {
    // From the real tool (`wla-65816` 10.8).
    let r = rom(
        ".BANK 0\n.ORG 0\n.TABLE byte, word, BYTE, dw, dsb 2, long, byt\n\
         .ROW \"a\", \"bc\", \"d\", \"ef\", \"g\", \"h\", \"ijk\", \"l\"\n\
         .TABLE byte, word\n.DATA 1\n.DATA 2\n.DATA 3\n.DSW 2 $0102\n.DSL 1 $aabbcc\n",
    );
    assert_eq!(
        &r[..12],
        &[
            0x61, 0x63, 0x62, 0x64, 0x66, 0x65, 0x67, 0x68, 0x6B, 0x6A, 0x69, 0x6C
        ]
    );
    assert_eq!(&r[12..16], &[1, 2, 0, 3]);
    assert_eq!(&r[16..25], &[2, 1, 2, 1, 0xCC, 0xBB, 0xAA, 0, 0]);
}

#[test]
fn local_labels_belong_to_their_section_and_a_forced_section_resumes_after_itself() {
    let r = rom(
        ".BANK 0\n.ORG 0\n.db 1,2,3\n.ORG $20\n.SECTION \"a\" FORCE\n_x: .db $DE, $AD\n.ENDS\n\
         .ORG $22\n.SECTION \"b\" FORCE\n_x: .db $BE, $EF\n.ENDS\n.db $77\n\
         .ORG $20\n.SECTION \"c\" OVERWRITE\n.db $AA, $BB\n.ENDS\n",
    );
    assert_eq!(&r[..3], &[1, 2, 3]);
    assert_eq!(&r[0x20..0x25], &[0xAA, 0xBB, 0xBE, 0xEF, 0x77]);
}

#[test]
fn a_bank_prefix_before_a_macro_argument_takes_the_whole_argument() {
    let r = rom(".MACRO b\n.db :\\1\n.ENDM\n.BANK 0\n.ORG $7FF0\nL: nop\n.ORG 0\nb L+$8000\nb L\n");
    assert_eq!(&r[..2], &[1, 0]);
}

#[test]
fn macro_arguments_have_kinds_and_a_count() {
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.MACRO T\n.IF \\?1 == ARG_NUMBER\n.db 1\n.ELIF \\?1 == ARG_STRING\n.db 2\n.ELIF \\?1 == ARG_LABEL\n.db 3\n.ELIF \\?1 == ARG_PENDING_CALCULATION\n.db 4\n.ELIF \\?1 == ARG_IMMEDIATE\n.db 5\n.ENDIF\n.ENDM\n.MACRO N\n.db NARGS\n.ENDM\nL: nop\nT 100\nT \"HI\"\nT L\nT L+1\nT #5\nN\nN 1\nN 1,2,3\n",
    );
    assert_eq!(
        &r[..10],
        &[0xea, 0x01, 0x02, 0x03, 0x04, 0x05, 0x00, 0x01, 0x03, 0x00]
    );
}

#[test]
fn a_macro_counts_its_own_calls_and_braces_are_worked_out() {
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.MACRO C\n.dw LABEL_{\\@+1}\nLABEL_{\\@+1}: nop\n.ENDM\n.MACRO D\n.db \\@\n.ENDM\nC\nD\nC\nD\nD\n",
    );
    assert_eq!(
        &r[..9],
        &[0x02, 0x80, 0xea, 0x00, 0x06, 0x80, 0xea, 0x01, 0x02]
    );
}

#[test]
fn a_define_can_be_changed_through_its_name_and_a_string_has_a_length() {
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.DEFINE A 1\n.MACRO R\n.REDEFINE \\1 = ?1 + 1\n.ENDM\nR &A\nR &A\n.db A\n.MACRO S ARGS nm\n.db nm, \"\\.\"\n.ENDM\nS \"xy\"\n.MACRO LEN ARGS str\n.db str.length\n.ENDM\nLEN \"hello\"\n",
    );
    assert_eq!(&r[..6], &[0x03, 0x78, 0x79, 0x53, 0x05, 0x00]);
}

#[test]
fn an_isolated_macro_keeps_its_unnamed_and_local_labels() {
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.MACRO ISO ISOLATED\n__ .dw _b\n_x: nop\n jmp _x\n-  nop\n bra -\n.ENDM\n__ .db 0\nISO\nISO\n .dw _b\n",
    );
    assert_eq!(
        &r[..21],
        &[
            0x00, 0x01, 0x80, 0xea, 0x4c, 0x03, 0x80, 0xea, 0x80, 0xfd, 0x0a, 0x80, 0xea, 0x4c,
            0x0c, 0x80, 0xea, 0x80, 0xfd, 0x00, 0x80
        ]
    );
}

#[test]
fn repeat_with_an_index_makes_a_section_for_each() {
    let r = rom(
        ".BANK 1 SLOT 0\n.MACRO MK\n .ORGA $8000+(\\1 * 8)\n .SECTION \"S_\\1\" SIZE 8 FORCE KEEP\n .db \\1, \"\\2\"\n .ENDS\n.ENDM\n.REPEAT 3 INDEX IDX\n MK IDX IDX+1\n.ENDR\n",
    );
    assert_eq!(
        &r[0x8000..0x8000 + 20],
        &[
            0x00, 0x31, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x32, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x02, 0x33, 0x00, 0x00
        ]
    );
}

#[test]
fn an_if_on_an_address_is_decided_by_the_assembler() {
    let r = rom(
        ".MACRO EP ARGS p\n .IF bankbyte(p) >= 3\n  rtl\n .ELSE\n  rts\n .ENDIF\n.ENDM\n.BANK 1 SLOT 0\n.ORG 0\na1: EP a1\n.BANK 2 SLOT 0\n.ORG 0\n.BASE 1\na2: EP a2\n.dl a1\n",
    );
    assert_eq!(&r[0x8000..0x8000 + 1], &[0x60]);
}

#[test]
fn code_after_a_free_section_follows_it() {
    let r = rom(".SECTION \"A\"\n .db 1\n.ENDS\n .db 2\n.SECTION \"B\"\n .db 5\n.ENDS\n .db 3\n");
    assert_eq!(&r[..4], &[0x01, 0x02, 0x05, 0x03]);
}

#[test]
fn slot_base_and_bankbyte_with_no_argument() {
    let r = rom(
        ".BANK 2 SLOT 0\n.ORG 0\n.BASE 1\n.db bankbyte(), slot(), base()\n.SECTION \"F\" FORCE BASE 2 SLOT 0\n.db base(), bankbyte()\n.ENDS\n.db base() - slot()\n",
    );
    assert_eq!(
        &r[0x10000..0x10000 + 8],
        &[0x03, 0x00, 0x01, 0x02, 0x04, 0x01, 0x00, 0x00]
    );
}

#[test]
fn invoke_and_the_call_forms_of_a_macro() {
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.MACRO M\n.db \\1, \\2\n.ENDM\n.INVOKE M, 1, 2\n.INVOKE M(3, 4)\n.INVOKE \"M\" 5 6\nM(7, 8)\nM 9 10\n",
    );
    assert_eq!(
        &r[..10],
        &[0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a]
    );
}

#[test]
fn code_after_a_free_section_is_where_the_code_had_got_to_plus_the_sections_bytes() {
    // B is the biggest, so it goes first; the loose code is at 3 + 12 = 15, after the two.
    let r = rom(".BANK 0 SLOT 0\n.SECTION \"A\" FREE\n.db 1,1,1\n.ENDS\n\
         .SECTION \"B\" FREE\n.db 2,2,2,2,2,2,2,2,2,2,2,2\n.ENDS\n.db 3,3,3,3,3\n");
    assert_eq!(
        &r[..20],
        &[2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 3, 3, 3, 3, 3]
    );
}

#[test]
fn a_base_after_org_moves_the_code_being_written() {
    let r = rom(".BANK 2 SLOT 0\n.ORG 0\n.BASE 1\n.db bankbyte()\nL: .dl L\n");
    assert_eq!(&r[0x10000..0x10005], &[3, 1, 0x80, 3, 0]);
}

#[test]
fn struct_members_may_be_as_big_as_a_difference_of_labels_and_org_is_the_offset_in_the_slot() {
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\nlabelX: .db 0, 1, 2, 3\nlabelY:\n.STRUCT S\n head db\n body ds labelY-labelX\n tail dw\n.ENDST\n.STRUCT T\n a INSTANCEOF S\n z db\n.ENDST\n.DB S.head, S.body, S.tail\n.DW _sizeof_S, _sizeof_T\n.DSTRUCT inst INSTANCEOF S VALUES\n head: .db 9\n body: .dd $01020304\n tail: .dw $AABB\n.ENDST\n.DW inst.tail\n.DW org()\n.DW org()\n",
    );
    let hex: Vec<u8> = vec![
        0, 1, 2, 3, 0, 1, 5, 7, 0, 8, 0, 9, 4, 3, 2, 1, 0xbb, 0xaa, 0x10, 0x80, 0x14, 0, 0x16, 0,
    ];
    assert_eq!(&r[..hex.len()], &hex[..]);
}

#[test]
fn accu_and_index_are_the_widths_where_they_are_asked_and_an_if_on_them_is_decided_late() {
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.FUNCTION width_sum(n) n+accu()+index()\n.FUNCTION widest() max(accu(),index())\n.MACRO CHECK ARGS want\n .IF accu() == want\n  .DB 1\n .ELSE\n  .FAIL \"wrong width\"\n .ENDIF\n.ENDM\n.DB AcCu( ), InDeX( )\nCHECK 8\n.ACCU 16\nCHECK 16\n.DB accu(), index(), width_sum(1), widest()\n.DEFINE saved accu()\n.ACCU 8\n.INDEX 16\n.DB saved, accu(), index()\n.ASSERT accu() == 8 && index() == 16\n.ASSERT widest() == 16, LDERROR\nrep #$20\n.DB accu()\nsep #$20\n.DB accu()\n",
    );
    let want: Vec<u8> = vec![
        0x08, 0x08, 0x01, 0x01, 0x10, 0x08, 0x19, 0x10, 0x10, 0x08, 0x10, 0xc2, 0x20, 0x10, 0xe2,
        0x20, 0x08, 0x00,
    ];
    assert_eq!(&r[..want.len()], &want[..]);
}

#[test]
fn align_is_the_last_alignment_asked_for_and_a_section_has_its_own() {
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.DB align()\n.ALIGN 16\n.DB align()\n.IF 0\n.ALIGN 128\n.ENDIF\n.DB align()\n.SECTION \"S\" FREE ALIGN 64\n .DB get(\"section.alignment\"), align()\n .ALIGN 8\n .DB align()\n.ENDS\n.DB align()\n",
    );
    // align() before any .ALIGN is 1; .ALIGN 16 pads to 16; the section (ALIGN 64) is at 64
    // and holds 64, 16 and 8.
    assert_eq!((r[0], r[0x10], r[0x11]), (1, 0x10, 0x10));
    assert_eq!(&r[0x40..0x42], &[0x40, 0x10]);
    assert_eq!(r[0x48], 8);
    // The code after the section is at 0x12 plus the section's 9 bytes.
    assert_eq!(r[0x1b], 8);
}

#[test]
fn a_negative_address_wraps_to_the_width_of_the_operand() {
    let r =
        rom(".BANK 0 SLOT 0\n.ORG 0\n.SECTION \"s\" FORCE\nlda -2\nlda.w -2\nlda.l -2\n.ENDS\n");
    assert_eq!(
        &r[..9],
        &[0xA5, 0xFE, 0xAD, 0xFE, 0xFF, 0xAF, 0xFE, 0xFF, 0xFF]
    );
}

#[test]
fn ds_takes_an_expression_with_spaces_and_lobyte_hibyte_are_functions() {
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.SECTION \"s\" FORCE\n.dsb 4, 1 + 2\n.db lobyte(0x1122), hibyte(0x1122)\n.db <$1020, >$1020\n.ENDS\n",
    );
    assert_eq!(&r[..10], &[3, 3, 3, 3, 0x22, 0x11, 0x20, 0x10, 0, 0]);
}

#[test]
fn a_statement_with_open_parentheses_continues_on_the_next_line() {
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.SECTION \"s\" FORCE\n.function f(a,b) a+b\n.db 9 - f(1,\n   2)\n.db 1 +\n  1\n.ENDS\n",
    );
    assert_eq!(&r[..3], &[6, 2, 0]);
}

#[test]
fn objects_given_together_share_exports_and_each_starts_with_eight_bit_registers() {
    let mut loader = MemoryLoader::new();
    loader.insert(
        "a.s",
        format!("{MAP}.BANK 0 SLOT 0\n.ORG 0\n.SECTION \"a\" FORCE\n.db LATER\n.ENDS\n").as_bytes(),
    );
    loader.insert("b.s", ".DEFINE LATER 7\n.EXPORT LATER\n".as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Wla;
    options.inputs.objects = vec!["b.s".to_string()];
    let assembly = assemble("a.s", &loader, &mut sink, &options);
    assert!(
        sink.iter().all(|d| d.severity != Severity::Error),
        "{:?}",
        sink.iter().map(|d| d.message.clone()).collect::<Vec<_>>()
    );
    assert_eq!(assembly.rom.expect("a ROM")[0], 7);
}

#[test]
fn the_link_phase_gives_each_file_what_the_others_export_in_any_order() {
    // Each file uses a number the other exports, so neither order of reading could do it; and a
    // fraction exported by the later file is shared as the linker works it out.
    let mut loader = MemoryLoader::new();
    loader.insert(
        "a.s",
        format!(
            "{MAP}.DEFINE A 3\n.EXPORT A\n.BANK 0 SLOT 0\n.ORG 0\n.SECTION \"a\" FORCE\n.db B, FR*2\n.ENDS\n"
        )
        .as_bytes(),
    );
    loader.insert(
        "b.s",
        ".DEFINE B 4\n.DEFINE FR = 1.5\n.EXPORT B, FR\n.BANK 0 SLOT 0\n.ORG 8\n.SECTION \"b\" FORCE\n.db A\n.ENDS\n"
            .as_bytes(),
    );
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Wla;
    options.inputs.objects = vec!["b.s".to_string()];
    let assembly = assemble("a.s", &loader, &mut sink, &options);
    assert!(
        sink.iter().all(|d| d.severity != Severity::Error),
        "{:?}",
        sink.iter().map(|d| d.message.clone()).collect::<Vec<_>>()
    );
    let rom = assembly.rom.expect("a ROM");
    assert_eq!((rom[0], rom[1], rom[8]), (4, 3, 3));
}

#[test]
fn a_base_set_inside_a_section_ends_with_it() {
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.SECTION \"s\" FORCE\n.base $11\nin: .db base(in)\n.ENDS\nout: .db base(out)\n",
    );
    assert_eq!(&r[..2], &[0x11, 0x00]);
}

#[test]
fn fractions_are_cut_off_toward_zero_wherever_they_are_worked_out() {
    // Expected bytes from the real wla-65816 and wlalink.
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.SECTION \"s\" FORCE\n.DEFINE VM $2118\n.db lobyte(VM+1.2), lobyte(VM+1.1+1), <(VM+1.2)\n.db 1.9, -1.9, 255.9, 2.51*3.2, 7.9+0\n.ENDS\n",
    );
    assert_eq!(&r[..8], &[0x19, 0x1A, 0x19, 1, 0xFF, 0xFF, 8, 7]);
}

#[test]
fn a_macro_argument_with_a_fraction_is_worked_out_where_it_lands() {
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.SECTION \"s\" FORCE\n.macro m\n.db \\1*2.51\n.db 2.51*\\1\n.endm\nm 2.51\nm 3.2\n.ENDS\n",
    );
    assert_eq!(&r[..4], &[6, 6, 8, 8]);
}

#[test]
fn an_elif_chain_on_an_address_takes_the_first_branch_that_holds() {
    // Bytes from the real wla-65816 and wlalink on the same source. The macro writes one byte at
    // each of four labels (bank 1, then bank 2 with bases 1, 2 and 9).
    let chain = |first: &str, second: &str| {
        rom(&format!(
            ".MACRO EP ARGS p\n .IF bankbyte(p) == 9\n  .db 1\n .ELIF bankbyte(p) {first}\n  .db 2\n .ELIF bankbyte(p) {second}\n  .db 3\n .ELSE\n  .db 4\n .ENDIF\n.ENDM\n\
             .BANK 1 SLOT 0\n.ORG 0\na1: EP a1\n.BANK 2 SLOT 0\n.ORG 0\n.BASE 1\na2: EP a2\n.BASE 2\na3: EP a3\n.BASE 9\na4: EP a4\n"
        ))
    };
    let r = chain("== 2", ">= 1");
    assert_eq!(r[0x8000], 3);
    assert_eq!(&r[0x10000..0x10004], &[3, 3, 3, 0]);
    let r = chain("== 7", ">= 9");
    assert_eq!(r[0x8000], 4);
    assert_eq!(&r[0x10000..0x10004], &[4, 4, 3, 0]);
}

#[test]
fn a_local_label_belongs_to_its_section() {
    // Real wla-65816/wlalink: the same `_x` in two sections is two labels.
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.SECTION \"a\" FORCE\n_x: .db 1\n bra _x\n.ENDS\n.SECTION \"b\" FREE\n_x: .db 2\n bra _x\n.ENDS\n",
    );
    assert_eq!(&r[..6], &[1, 0x80, 0xFD, 2, 0x80, 0xFD]);
}

#[test]
fn semisuperfree_takes_its_banks_list() {
    let r = rom(".SECTION \"sf\" SEMISUPERFREE BANKS 1\n.db $77\n.ENDS\n");
    assert_eq!((r[0], r[0x8000]), (0, 0x77));
}

#[test]
fn a_dstruct_is_padded_to_the_size_of_its_struct() {
    // Real wla-65816/wlalink: SIZE 8 pads each instance, and omitted members are zeros.
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.STRUCT P SIZE 8\na db\nmm dw\n.ENDST\n.STRUCT Q\na db\n.ENDST\n.SECTION \"m\" FORCE\n.DSTRUCT p1 INSTANCEOF P VALUES\na .db 1\nmm .dw $0302\n.ENDST\n.DSTRUCT p2 INSTANCEOF P VALUES\nmm .dw $0504\n.ENDST\n.DSTRUCT q1 INSTANCEOF Q VALUES\na .db 9\n.ENDST\n.ENDS\n",
    );
    assert_eq!(
        &r[..17],
        &[1, 2, 3, 0, 0, 0, 0, 0, 0, 4, 5, 0, 0, 0, 0, 0, 9]
    );
}

#[test]
fn a_plus_label_does_not_end_the_scope_of_the_local_labels_before_it() {
    // Real wla-65816/wlalink: `bne _r` finds the `_r` above the `+`.
    let r = rom(
        ".BANK 0 SLOT 0\n.ORG 0\n.SECTION \"a\" FORCE\n_r:\n nop\n beq +\n nop\n+\n inx\n bne _r\n.ENDS\n",
    );
    assert_eq!(&r[..7], &[0xEA, 0xF0, 0x01, 0xEA, 0xE8, 0xD0, 0xF9]);
}

#[test]
fn the_same_local_label_twice_in_a_section_is_a_mistake() {
    // Real wla-65816: `_x` belongs to the section, not to the label above it.
    let e = build(&format!(
        "{MAP}.BANK 0 SLOT 0\n.ORG 0\n.SECTION \"a\" FORCE\nA1:\n nop\n_x:\n bne _x\nA2:\n nop\n_x:\n bne _x\n.ENDS\n"
    ))
    .unwrap_err();
    assert!(e.iter().any(|m| m.contains("already defined")), "{e:?}");
}
