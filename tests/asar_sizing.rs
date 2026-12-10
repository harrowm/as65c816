//! asar's choice of 1, 2 or 3 bytes for an address (`getlenforlabel`): what the optimizer settings
//! and the bank a label is in do to `lda label`. Each case reads the opcode that came out:
//! $A5 direct page, $AD absolute, $AF long.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn rom_of(source: &str, len: usize) -> Vec<u8> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.asm", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
    let mut rom = vec![0xAA; len];
    rom[0x8000..].fill(0);
    options.inputs.rom = Some(rom);
    let assembly = assemble("t.asm", &loader, &mut sink, &options);
    let errors: Vec<_> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    assert!(errors.is_empty(), "{source}: {errors:?}");
    assembly.rom.expect("a rom")
}

/// The opcode of `lda lbl` at $008000 after `settings`, with `lbl` set to `value` first.
fn op(settings: &str, value: u32) -> u8 {
    let source = format!("lorom\norg $008000\n{settings}\nlbl = ${value:06X}\n lda lbl\n");
    rom_of(&source, 0x8000 + 0x10)[0]
}

const DP: u8 = 0xA5;
const ABS: u8 = 0xAD;
const LONG: u8 = 0xAF;

#[test]
fn by_default_only_the_bank_decides() {
    assert_eq!(op("", 0x00_8123), ABS); // the bank the code is in
    assert_eq!(op("", 0x00_0010), ABS); // low, but not assumed to be direct page
    assert_eq!(op("", 0x7E_0010), LONG);
    assert_eq!(op("", 0x01_8000), LONG);
    assert_eq!(op("", 0x80_8123), LONG); // a mirror is another bank
}

#[test]
fn optimize_dp_ram_takes_the_direct_page_in_bank_7e() {
    let s = "optimize dp ram";
    assert_eq!(op(s, 0x7E_0010), DP);
    assert_eq!(op(s, 0x7E_00FF), DP);
    assert_eq!(op(s, 0x7E_0100), LONG); // past the page
    assert_eq!(op(s, 0x00_0010), ABS); // not bank 7E
    assert_eq!(op(s, 0x7F_0010), LONG);
}

#[test]
fn optimize_dp_always_takes_the_direct_page_in_ram_and_low_banks() {
    let s = "optimize dp always";
    assert_eq!(op(s, 0x7E_0010), DP);
    assert_eq!(op(s, 0x00_0010), DP);
    assert_eq!(op(s, 0x3F_0010), DP);
    assert_eq!(op(s, 0x40_0010), LONG); // bank bit 6 set
    assert_eq!(op(s, 0x80_0010), DP); // bank bit 7 is a mirror, still low
    assert_eq!(op(s, 0x7F_0010), LONG);
}

#[test]
fn dpbase_moves_the_direct_page() {
    let s = "optimize dp ram\ndpbase $4300";
    assert_eq!(op(s, 0x7E_4310), DP);
    assert_eq!(op(s, 0x7E_42FF), LONG);
    assert_eq!(op(s, 0x7E_4400), LONG);
    assert_eq!(op(s, 0x7E_0010), LONG);
}

#[test]
fn optimize_address_ram_makes_low_ram_absolute_from_any_bank() {
    let s = "optimize address ram";
    assert_eq!(op(s, 0x7E_1234), ABS);
    assert_eq!(op(s, 0x7E_1FFF), ABS);
    assert_eq!(op(s, 0x7E_2000), LONG);
    assert_eq!(op(s, 0x7F_1234), LONG);
    assert_eq!(op(s, 0x01_1234), LONG);
}

#[test]
fn optimize_address_mirrors_makes_the_low_half_of_banks_absolute() {
    let s = "optimize address mirrors";
    assert_eq!(op(s, 0x01_7FFF), ABS);
    assert_eq!(op(s, 0x01_8000), LONG);
    assert_eq!(op(s, 0x41_7FFF), LONG); // bank bit 6 set
    assert_eq!(op(s, 0x81_7FFF), ABS);
    assert_eq!(op(s, 0x7E_1234), ABS); // `mirrors` includes what `ram` does
    assert_eq!(op(s, 0x7E_2000), LONG);
}

#[test]
fn the_bank_directive_says_which_bank_an_absolute_address_is_in() {
    // `bank $7E`: addresses in bank 7E are absolute, all others long.
    assert_eq!(op("bank $7E", 0x7E_3000), ABS);
    assert_eq!(op("bank $7E", 0x00_8123), LONG);
    // A bank with bit 6 set is never relaxed, whatever address optimizing says.
    assert_eq!(op("bank $41\noptimize address ram", 0x7E_1234), LONG);
    // A low bank is.
    assert_eq!(op("bank $00\noptimize address ram", 0x7E_1234), ABS);
    // `bank noassume`: only what the optimizer settings allow.
    assert_eq!(op("bank noassume", 0x00_8123), LONG);
    assert_eq!(
        op("bank noassume\noptimize address mirrors", 0x00_7123),
        ABS
    );
    // `bank auto` puts it back.
    assert_eq!(op("bank noassume\nbank auto", 0x00_8123), ABS);
}

#[test]
fn direct_page_wins_over_absolute() {
    assert_eq!(op("optimize dp ram\noptimize address ram", 0x7E_0010), DP);
    assert_eq!(
        op("optimize dp always\noptimize address mirrors", 0x01_0010),
        DP
    );
}

/// The code at `freecode`/`freedata`, after its 8-byte tag.
fn in_block(kind: &str, settings: &str, body: &str) -> Vec<u8> {
    let source = format!("lorom\norg $008000\n{settings}\n{kind}\n{body}\n");
    let rom = rom_of(&source, 0x10_0000);
    let at = (0x8010..rom.len() - 8)
        .find(|&i| &rom[i..i + 4] == b"STAR")
        .expect("a block was placed");
    rom[at + 8..].to_vec()
}

#[test]
fn in_a_free_space_block_a_label_in_the_same_block_is_absolute_and_any_other_is_long() {
    let same = in_block("freecode", "", "here: lda here\n");
    assert_eq!(same[0], ABS);
    let other = in_block("freecode", "lbl = $008123", " lda lbl\n");
    assert_eq!(other[0], LONG);
    let data = in_block("freedata", "", "here: lda here\n");
    assert_eq!(data[0], ABS);
}

#[test]
fn code_blocks_relax_addresses_data_blocks_do_not() {
    let s = "optimize address ram\nlbl = $7E1234";
    assert_eq!(in_block("freecode", s, " lda lbl\n")[0], ABS);
    assert_eq!(in_block("freedata", s, " lda lbl\n")[0], LONG);
}

#[test]
fn a_label_in_a_block_is_long_from_fixed_code_and_with_a_bank_assumed() {
    let rom = rom_of(
        "lorom\norg $008000\n lda blk\nfreecode\nblk: rts\n",
        0x10_0000,
    );
    assert_eq!(rom[0], LONG);
    let rom = rom_of(
        "lorom\norg $008000\nbank $00\n lda blk\nfreecode\nblk: rts\n",
        0x10_0000,
    );
    assert_eq!(rom[0], LONG);
}

/// Assemble at `org` in a lorom, with the errors kept: `(rom, errors)`.
fn lorom(body: &str) -> (Vec<u8>, Vec<String>) {
    let mut loader = MemoryLoader::new();
    loader.insert("t.asm", format!("lorom\n{body}\n").as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
    options.inputs.rom = Some(vec![0; 0x10_0000]);
    let assembly = assemble("t.asm", &loader, &mut sink, &options);
    let errors = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    (assembly.rom.unwrap_or_default(), errors)
}

#[test]
fn bytes_that_run_past_the_end_of_a_lorom_bank_go_on_in_the_next_one() {
    let (rom, errors) = lorom("check bankcross off\norg $00FFFE\n db 1,2,3,4,5\n");
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(&rom[0x7FFE..0x8003], &[1, 2, 3, 4, 5]);
    // The address after the hop is in the next bank.
    let (rom, _) = lorom("check bankcross off\norg $00FFFE\n db 1,2\nlbl: db lbl>>16\n dw lbl\n");
    assert_eq!(&rom[0x7FFE..0x8004], &[1, 2, 1, 0x00, 0x80, 0]);
}

#[test]
fn a_run_that_ends_exactly_at_the_bank_end_goes_on_in_the_next_bank() {
    let (rom, _) = lorom("check bankcross off\norg $00FFFC\n dw 1,2\nnext: dw next\n");
    assert_eq!(&rom[0x7FFC..0x8002], &[1, 0, 2, 0, 0x00, 0x80]);
    // Nothing emitted does not hop.
    let (rom, _) = lorom("check bankcross off\norg $00FFFE\n db 1,2\n");
    assert_eq!(rom[0x7FFE], 1);
    assert_eq!(rom[0x7FFF], 2);
}

#[test]
fn code_over_a_bank_border_is_an_error_unless_the_check_is_off() {
    let crossing = "org $00FFFE\n lda $1234\n";
    let (_, errors) = lorom(crossing);
    assert!(
        errors.iter().any(|e| e.contains("bank border")),
        "{errors:?}"
    );
    let (_, errors) = lorom(&format!("check bankcross off\n{crossing}"));
    assert!(errors.is_empty(), "{errors:?}");
    let (_, errors) = lorom(&format!("check bankcross on\n{crossing}"));
    assert!(
        errors.iter().any(|e| e.contains("bank border")),
        "{errors:?}"
    );
    // Ending exactly at the border is fine; so is a block within one bank.
    let (_, errors) = lorom("org $00FFFD\n lda $1234\n org $008000\n lda $1234\n");
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn the_half_check_also_stops_code_at_the_middle_of_a_bank() {
    // $7FFE..$8001 crosses the half way point of a (hi)rom bank.
    let mut loader = MemoryLoader::new();
    loader.insert(
        "t.asm",
        b"hirom\ncheck bankcross half\norg $C07FFE\n lda $1234\n",
    );
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
    options.inputs.rom = Some(vec![0; 0x10_0000]);
    let _ = assemble("t.asm", &loader, &mut sink, &options);
    assert!(
        sink.iter().any(|d| d.message.contains("bank border")),
        "half"
    );
    let mut loader = MemoryLoader::new();
    loader.insert(
        "t.asm",
        b"hirom\ncheck bankcross full\norg $C07FFE\n lda $1234\n",
    );
    let mut sink = Diagnostics::new();
    let _ = assemble("t.asm", &loader, &mut sink, &options);
    assert!(!sink.iter().any(|d| d.severity == Severity::Error));
}

#[test]
fn an_immediate_is_as_wide_as_it_is_written_in_asars_dialect() {
    let cases: &[(&str, &[u8])] = &[
        // Two digits or fewer, in range: 8 bits, whatever M says.
        ("rep #$30\n lda #$12\n nop", &[0xA9, 0x12, 0xEA]),
        ("rep #$30\n lda #255\n nop", &[0xA9, 0xFF, 0xEA]),
        ("rep #$30\n lda #-1\n nop", &[0xA9, 0xFF, 0xEA]),
        ("rep #$30\n lda #-128\n nop", &[0xA9, 0x80, 0xEA]),
        ("sep #$30\n lda #1+1\n nop", &[0xA9, 0x02, 0xEA]),
        // More than two digits, or out of range: 16 bits, whatever M says.
        ("sep #$30\n lda #$0012\n nop", &[0xA9, 0x12, 0x00, 0xEA]),
        ("rep #$30\n lda #$012\n nop", &[0xA9, 0x12, 0x00, 0xEA]),
        ("rep #$30\n lda #$1234\n nop", &[0xA9, 0x34, 0x12, 0xEA]),
        ("rep #$30\n lda #-129\n nop", &[0xA9, 0x7F, 0xFF, 0xEA]),
        ("rep #$30\n lda #256\n nop", &[0xA9, 0x00, 0x01, 0xEA]),
        // A name is 16 bits.
        ("n = 5\nsep #$30\n lda #n\n nop", &[0xA9, 0x05, 0x00, 0xEA]),
        // The index registers follow the same rule.
        ("rep #$30\n ldx #$12\n nop", &[0xA2, 0x12, 0xEA]),
        ("sep #$30\n ldx #$123\n nop", &[0xA2, 0x23, 0x01, 0xEA]),
        ("sep #$30\n ldy #$12\n nop", &[0xA0, 0x12, 0xEA]),
        // A suffix says it outright.
        ("rep #$30\n lda.b #1\n nop", &[0xA9, 0x01, 0xEA]),
        ("sep #$30\n lda.w #1\n nop", &[0xA9, 0x01, 0x00, 0xEA]),
        ("sep #$30\n ldx.w #1\n nop", &[0xA2, 0x01, 0x00, 0xEA]),
        ("rep #$30\n ldx.b #1\n nop", &[0xA2, 0x01, 0xEA]),
    ];
    for (body, want) in cases {
        let (rom, errors) = lorom(&format!("org $008000\n{body}\n"));
        assert!(errors.is_empty(), "{body}: {errors:?}");
        let got = &rom[2..2 + want.len()]; // after the rep/sep
        assert_eq!(got, *want, "{body}");
    }
}

fn built(body: &str) -> Vec<u8> {
    let (rom, errors) = lorom(&format!("org $008000\n{body}\n"));
    assert!(errors.is_empty(), "{body}: {errors:?}");
    rom
}

#[test]
fn pushpc_and_pullpc_come_back_to_where_they_were() {
    let rom = built("db 1\npushpc\norg $009000\ndb 2\npullpc\ndb 3\n");
    assert_eq!(&rom[0..2], &[1, 3]);
    assert_eq!(rom[0x1000], 2);
    // Labels after the pull continue from the saved address.
    let rom = built("db 1\npushpc\norg $009000\ndb 2\npullpc\nhere: dw here\n");
    assert_eq!(&rom[1..3], &[0x01, 0x80]);
}

#[test]
fn pushbase_and_pullbase_put_the_address_back() {
    let rom =
        built("db 1\npushbase\nbase $7E2000\ninner: dw inner&$FFFF\npullbase\nouter: dw outer\n");
    // The base is put back to what it was when pushed; the bytes carry on after the last.
    assert_eq!(&rom[0..5], &[1, 0x00, 0x20, 0x01, 0x80]);
    let (_, errors) = lorom("org $008000\n pullbase\n");
    assert!(errors.iter().any(|e| e.contains("pullbase")), "{errors:?}");
    let (_, errors) = lorom("org $008000\n pullpc\n");
    assert!(errors.iter().any(|e| e.contains("pullpc")), "{errors:?}");
}

#[test]
fn pad_fills_up_to_an_address_and_no_further() {
    let rom = built("padbyte $EA\ndb 1\npad $00800A\ndb 2\n");
    assert_eq!(
        &rom[0..11],
        &[1, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 2]
    );
    // A pattern, and an address already passed.
    let rom = built("padword $1234\npad $008005\npad $008002\ndb 9\n");
    assert_eq!(&rom[0..6], &[0x34, 0x12, 0x34, 0x12, 0x34, 9]);
}

#[test]
fn assertions_fail_only_when_false() {
    let (_, errors) = lorom("org $008000\nassert 1 == 2, \"nope\"\n");
    assert!(errors.iter().any(|e| e.contains("nope")), "{errors:?}");
    let (_, errors) = lorom("org $008000\nassert 1 == 1, \"nope\"\n");
    assert!(errors.is_empty(), "{errors:?}");
    let (_, errors) = lorom("org $008000\nassert 0\n");
    assert!(
        errors.iter().any(|e| e.contains("assertion failed")),
        "{errors:?}"
    );
}

#[test]
fn prot_lists_its_labels() {
    let rom = built("a: rts\nb: rts\nprot a\nprot b\n");
    // One PROT block that names both labels: the second takes over the first's STOP.
    assert_eq!(&rom[2..4], b"PR");
    let text = &rom[2..];
    assert_eq!(&text[..4], b"PROT");
    assert_eq!(text[4], 3); // one label, three bytes
}
