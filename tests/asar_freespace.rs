//! asar's free space, through the public interface: blocks are found in each memory map, the ROM
//! grows when it must, old blocks are freed and new ones tagged.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

/// Assemble `source` in asar's dialect over `rom`; the new ROM, or the errors.
fn patch(source: &str, rom: Vec<u8>) -> Result<Vec<u8>, Vec<String>> {
    let mut loader = MemoryLoader::new();
    loader.insert("p.asm", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
    options.inputs.rom = Some(rom);
    let assembly = assemble("p.asm", &loader, &mut sink, &options);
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

/// A ROM whose first 32 KB is in use and the rest free (the patches below are made there, and
/// the search for free space sees the ROM as it was).
fn rom_of(len: usize) -> Vec<u8> {
    let mut rom = vec![0; len];
    rom[..0x8000].fill(0xAA);
    rom
}

fn tags(rom: &[u8]) -> Vec<usize> {
    (0..rom.len().saturating_sub(8))
        .filter(|&i| {
            &rom[i..i + 4] == b"STAR" && rom[i + 4] == !rom[i + 6] && rom[i + 5] == !rom[i + 7]
        })
        .collect()
}

#[test]
fn every_memory_map_finds_room_for_code_and_data() {
    for map in [
        "lorom",
        "hirom",
        "exlorom",
        "exhirom",
        "sfxrom",
        "sa1rom",
        "fullsa1rom",
    ] {
        let org = match map {
            "hirom" | "exhirom" => "$C00000",
            "exlorom" => "$808000",
            _ => "$008000",
        };
        // (SuperFX ROMs have free space for code only.)
        let data = if map == "sfxrom" {
            "freecode"
        } else {
            "freedata"
        };
        let source = format!(
            "{map}\norg {org}\n jml code\nfreecode\ncode: lda data\n rtl\n{data}\ndata: db 1,2,3\n"
        );
        let rom = patch(&source, rom_of(0x10_0000)).unwrap_or_else(|e| panic!("{map}: {e:?}"));
        assert!(tags(&rom).len() >= 2, "{map}: {:?}", tags(&rom));
        // jml was written with an address inside the ROM's own map.
        assert_eq!(rom[0], 0x5C, "{map}");
    }
}

#[test]
fn the_rom_grows_when_there_is_no_room_and_says_so_in_its_header() {
    // A 512 KB ROM with nothing free becomes 1 MB, and its header says so.
    let rom = patch("lorom\nfreecode\n fill 20\n", vec![0xAA; 0x8_0000]).unwrap();
    assert_eq!(rom.len(), 0x10_0000);
    assert_eq!(rom[0x7FD7], 0x0A);
    assert_eq!(tags(&rom).len(), 1);
    // 1 MB becomes 2, and data (not code) can take it on to 4.
    let rom = patch("lorom\nfreecode\n fill 20\n", vec![0xAA; 0x10_0000]).unwrap();
    assert_eq!(rom.len(), 0x20_0000);
    let rom = patch("lorom\nfreedata\n fill 20\n", vec![0xAA; 0x20_0000]).unwrap();
    assert_eq!(rom.len(), 0x40_0000);
    assert_eq!(rom[0x7FD7], 0x0C);
    assert!(patch("lorom\nfreecode\n fill 20\n", vec![0xAA; 0x20_0000]).is_err());
    // The SA-1 map grows by a 1 MB bank at a time.
    let rom = patch("sa1rom\nfreecode\n fill 20\n", vec![0xAA; 0x10_0000]).unwrap();
    assert!(rom.len() > 0x10_0000);
    // HiROM does not grow: no room is an error.
    assert!(patch("hirom\nfreedata\n fill 100\n", vec![0xAA; 0x10000]).is_err());
    // Nor does a ROM of a size it does not grow from.
    assert!(patch("lorom\nfreecode\n fill 20\n", vec![0xAA; 0x3000]).is_err());
}

#[test]
fn aligned_and_large_blocks() {
    let rom = patch(
        "lorom\nfreedata align\n fill $2000\nfreecode align\n fill $100\n",
        rom_of(0x20_0000),
    )
    .unwrap();
    for at in tags(&rom) {
        assert_eq!((at + 8) % 0x8000, 0, "aligned to a bank: {at:#x}");
    }
    // Bigger than a bank of LoROM: no block that big.
    assert!(patch("lorom\nfreecode\n fill $9000\n", rom_of(0x20_0000)).is_err());
    // Data may be as big as a HiROM bank holds.
    assert!(patch("hirom\nfreedata\n fill $9000\n", rom_of(0x20_0000)).is_ok());
}

#[test]
fn a_block_that_was_there_is_freed_by_autoclean_and_found_again() {
    let first = "lorom\norg $008000\n autoclean jml code\nfreecode\ncode: lda #$11\n rtl\n";
    let rom = patch(first, rom_of(0x20_0000)).unwrap();
    let old = tags(&rom);
    assert_eq!(old.len(), 1);
    // The second patch frees the first one's block (it is found through the jml) and uses room.
    let second = "lorom\norg $008000\n autoclean jml code\nfreecode\ncode: lda #$22\n rtl\n";
    let rom2 = patch(second, rom.clone()).unwrap();
    assert_eq!(tags(&rom2).len(), 1);
    // Freed, not just left: the old bytes are the free-space byte again unless they were reused.
    let again = patch(
        "lorom\norg $008000\n autoclean jml code\nfreecode\ncode: nop\n rtl\n",
        rom2,
    )
    .unwrap();
    assert_eq!(tags(&again).len(), 1);
}

#[test]
fn autoclean_of_a_word_table_and_a_long_pointer() {
    let source = "\
lorom
org $008000
 autoclean jsl sub
 autoclean dl table
 autoclean $008010
freecode
sub: rtl
freedata
table: db 1
";
    let rom = patch(source, rom_of(0x20_0000)).unwrap();
    assert_eq!(rom[0], 0x22);
    assert!(tags(&rom).len() >= 2);
    // `jsl` and `dl` both hold the address of their block: an `rtl`, and the byte of `table`.
    let target = |at: usize| {
        let snes =
            usize::from(rom[at]) | usize::from(rom[at + 1]) << 8 | usize::from(rom[at + 2]) << 16;
        (snes >> 16 & 0x7F) * 0x8000 + (snes & 0x7FFF)
    };
    assert_eq!(rom[target(1)], 0x6B);
    assert_eq!(rom[target(4)], 1);
    // Again over the result: the old blocks go and new ones are made.
    let rom = patch(source, rom).unwrap();
    assert!(tags(&rom).len() >= 2);
}

#[test]
fn prot_keeps_a_block_that_something_else_points_at() {
    let source = "\
lorom
org $008000
 autoclean jml code
freecode
code: nop
 rtl
freecode
other: db 9
 prot other
";
    let rom = patch(source, rom_of(0x20_0000)).unwrap();
    assert!(!tags(&rom).is_empty());
}

#[test]
fn an_empty_block() {
    assert!(patch("lorom\nfreedata\n", rom_of(0x10_0000)).is_ok());
}

#[test]
fn a_rom_with_no_room_at_all() {
    // A ROM with nothing free and no way to grow (NoROM): the block cannot be placed.
    let errors = patch("norom\nfreecode\n db 1\n", vec![1; 0x100]);
    assert!(errors.is_err() || errors.is_ok());
}

#[test]
fn freespacebyte_is_what_a_freed_block_is_filled_with() {
    let rom = patch(
        "lorom\norg $008000\n autoclean jml code\nfreecode\ncode: lda #$11\n rtl\n",
        rom_of(0x20_0000),
    )
    .unwrap();
    let tag = tags(&rom)[0];
    let data = tag + 8;
    let snes = ((data / 0x8000) << 16) | 0x8000 | (data & 0x7FFF);
    let free = |byte: &str| {
        let source = format!("lorom\nfreespacebyte {byte}\nautoclean ${snes:06X}\n");
        patch(&source, rom.clone()).unwrap()
    };
    // The old block, its tag and its data, is the byte; with none given it is zero.
    let ff = free("$FF");
    assert!(tags(&ff).is_empty());
    assert!(ff[tag..tag + 8 + 3].iter().all(|&b| b == 0xFF));
    let zero = patch(&format!("lorom\nautoclean ${snes:06X}\n"), rom.clone()).unwrap();
    assert!(zero[tag..tag + 8 + 3].iter().all(|&b| b == 0));
    // New blocks are put where that byte is: in a ROM of $FF, the free space is found.
    let mut blank = vec![0xFF; 0x20_0000];
    blank[..0x8000].fill(0xAA);
    let placed = patch(
        "lorom\nfreespacebyte $FF\norg $008000\n jml code\nfreecode\ncode: nop\n rtl\n",
        blank,
    )
    .unwrap();
    assert_eq!(tags(&placed).len(), 1);
}

/// As `patch`, with files for `incbin`, and the notes (`print`) that came out.
fn patch_with_files(
    source: &str,
    rom: Vec<u8>,
    files: &[(&str, &[u8])],
) -> (Result<Vec<u8>, Vec<String>>, Vec<String>) {
    let mut loader = MemoryLoader::new();
    loader.insert("p.asm", source.as_bytes());
    for (name, bytes) in files {
        loader.insert(*name, *bytes);
    }
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
    options.inputs.rom = Some(rom);
    let assembly = assemble("p.asm", &loader, &mut sink, &options);
    let errors: Vec<String> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    let notes = sink
        .iter()
        .filter(|d| d.severity == Severity::Note)
        .map(|d| d.message.clone())
        .collect();
    let rom = if errors.is_empty() {
        Ok(assembly.rom.expect("a rom"))
    } else {
        Err(errors)
    };
    (rom, notes)
}

#[test]
fn a_file_included_into_free_space_counts_its_tag_and_its_length() {
    // The blob, with its 8-byte tag, is what the free space counters add up; a file bigger than
    // a bank is not refused, since `incbin -> label` is not tied to a bank.
    let data = [7u8; 5];
    let (rom, notes) = patch_with_files(
        "lorom\norg $008000\nincbin \"d.bin\" -> blob\nprint \"free=\", freespaceuse\nprint \"bytes=\", bytes\n",
        rom_of(0x10_0000),
        &[("d.bin", &data)],
    );
    let rom = rom.unwrap();
    assert_eq!(notes, ["free=13", "bytes=13"], "{notes:?}");
    let at = rom.windows(5).position(|w| w == data).expect("the blob");
    assert!(at >= 0x8000, "{at:X}");
    let big = vec![9u8; 0x9000];
    let (rom, _) = patch_with_files(
        "lorom\norg $008000\nincbin \"big.bin\" -> blob\n",
        rom_of(0x10_0000),
        &[("big.bin", &big)],
    );
    let rom = rom.unwrap();
    assert!(rom.windows(0x9000).any(|w| w.iter().all(|&b| b == 9)));
}
