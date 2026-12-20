//! SNES cartridge images: CPU addresses are translated to ROM offsets for the chosen map mode,
//! the internal header is filled in (title, map mode, size, checksum), and the ROM is padded to
//! a power of two.
//!
//! The assembler owns the header fields written here; the interrupt vectors (`$FFE4..$FFFF`) are
//! the program's own, set with `.org` and `.dw`.

use std::io::{self, Write};

use crate::output::{Image, OutputFormat};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapMode {
    LoRom,
    HiRom,
}

impl MapMode {
    /// Where the 64-byte internal header sits in the ROM file.
    pub const fn header_offset(self) -> usize {
        match self {
            MapMode::LoRom => 0x7FC0,
            MapMode::HiRom => 0xFFC0,
        }
    }

    /// The smallest ROM: it has to contain the header and the vectors.
    const fn min_size(self) -> usize {
        match self {
            MapMode::LoRom => 0x8000,
            MapMode::HiRom => 0x10000,
        }
    }

    /// The file offset of a CPU address, or `None` if the address is not ROM in this map mode.
    ///
    /// LoROM: banks `$00-$7D` and `$80-$FF`, upper half only (`$8000-$FFFF`), 32 KB per bank.
    /// HiROM: banks `$C0-$FF` and `$40-$7D` in full, and the upper half of `$00-$3F`/`$80-$BF`,
    /// 64 KB per bank. Banks `$7E`/`$7F` are work RAM in both.
    pub fn offset(self, address: u32) -> Option<usize> {
        let bank = (address >> 16) as usize;
        let low = (address & 0xFFFF) as usize;
        if bank == 0x7E || bank == 0x7F {
            return None;
        }
        match self {
            MapMode::LoRom => (low >= 0x8000).then(|| (bank & 0x7F) * 0x8000 + (low - 0x8000)),
            MapMode::HiRom => match bank {
                0xC0..=0xFF => Some((bank - 0xC0) * 0x10000 + low),
                0x40..=0x7D => Some((bank - 0x40) * 0x10000 + low),
                _ => (low >= 0x8000).then(|| (bank & 0x3F) * 0x10000 + low),
            },
        }
    }
}

/// Everything the internal header needs that the program does not say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnesRom {
    pub map: MapMode,
    /// Up to 21 ASCII characters.
    pub title: String,
    /// FastROM (the ROM is accessed at 3.58 MHz).
    pub fast: bool,
    /// The destination code (0 is Japan, 1 North America, 2 Europe).
    pub region: u8,
    pub version: u8,
    /// What fills the unwritten parts of the ROM.
    pub fill: u8,
    /// The chipset byte (`$FFD6`): what the cartridge carries besides ROM. See [`chipset`].
    pub chipset: u8,
    /// The battery or work RAM on the cartridge, in KiB (`$FFD8`): rounded up to a power of two;
    /// 0 for none.
    pub ram_kib: u32,
    /// The whole map-mode byte (`$FFD5`) when the cartridge's differs from the plain LoROM or
    /// HiROM one (`$23` for the SA-1, which keeps its header at the LoROM address). The FastROM
    /// bit is still added when `fast` is set.
    pub map_byte: Option<u8>,
    /// The Super FX's expansion RAM size code (`$FFBD`).
    pub expansion_ram: u8,
}

/// Values for [`SnesRom::chipset`].
pub mod chipset {
    pub const NONE: u8 = 0x00;
    pub const RAM: u8 = 0x01;
    pub const RAM_BATTERY: u8 = 0x02;
    pub const DSP: u8 = 0x03;
    pub const DSP_RAM: u8 = 0x04;
    pub const DSP_RAM_BATTERY: u8 = 0x05;
    pub const SUPER_FX: u8 = 0x13;
    pub const SUPER_FX_RAM: u8 = 0x14;
    pub const SUPER_FX_RAM_BATTERY: u8 = 0x15;
    pub const SA1: u8 = 0x33;
    pub const SA1_RAM: u8 = 0x34;
    pub const SA1_RAM_BATTERY: u8 = 0x35;

    /// The value for a name as the command line spells it (`sa1-ram`, `super-fx`...).
    pub fn named(name: &str) -> Option<u8> {
        Some(match name.to_ascii_lowercase().replace('_', "-").as_str() {
            "none" | "rom" => NONE,
            "ram" => RAM,
            "ram-battery" => RAM_BATTERY,
            "dsp" | "dsp1" => DSP,
            "dsp-ram" | "dsp1-ram" => DSP_RAM,
            "dsp-ram-battery" | "dsp1-ram-battery" => DSP_RAM_BATTERY,
            "super-fx" | "superfx" => SUPER_FX,
            "super-fx-ram" | "superfx-ram" => SUPER_FX_RAM,
            "super-fx-ram-battery" | "superfx-ram-battery" => SUPER_FX_RAM_BATTERY,
            "sa1" | "sa-1" => SA1,
            "sa1-ram" | "sa-1-ram" => SA1_RAM,
            "sa1-ram-battery" | "sa-1-ram-battery" => SA1_RAM_BATTERY,
            _ => return None,
        })
    }
}

impl SnesRom {
    pub fn new(map: MapMode, title: &str) -> Self {
        SnesRom {
            map,
            title: title.to_string(),
            fast: false,
            region: 1,
            version: 0,
            fill: 0,
            chipset: chipset::NONE,
            ram_kib: 0,
            map_byte: None,
            expansion_ram: 0,
        }
    }

    /// The ROM file as bytes.
    pub fn build(&self, image: &Image) -> io::Result<Vec<u8>> {
        let bad = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
        if self.title.len() > 21 || !self.title.bytes().all(|b| (0x20..0x7F).contains(&b)) {
            return Err(bad(format!(
                "the title `{}` must be at most 21 printable ASCII characters",
                self.title
            )));
        }

        // Where everything goes, and how big the ROM must be.
        let mut size = self.map.min_size();
        for segment in image.segments() {
            let first = self.map.offset(segment.address);
            let last = self.map.offset((segment.end() - 1) as u32);
            let (Some(first), Some(last)) = (first, last) else {
                return Err(bad(format!(
                    "${:06X} is not ROM in {:?} mode",
                    segment.address, self.map
                )));
            };
            // A segment must not run across a bank boundary into an unmapped or discontiguous area.
            if last < first || last - first + 1 != segment.bytes.len() {
                return Err(bad(format!(
                    "the code at ${:06X} runs across a bank boundary, which is not contiguous in {:?} ROM",
                    segment.address, self.map
                )));
            }
            size = size.max(last + 1);
        }
        let size = size.next_power_of_two();
        let mut rom = vec![self.fill; size];
        for segment in image.segments() {
            let at = self.map.offset(segment.address).expect("checked above");
            rom[at..at + segment.bytes.len()].copy_from_slice(&segment.bytes);
        }

        // The header.
        let h = self.map.header_offset();
        let mut title = [b' '; 21];
        title[..self.title.len()].copy_from_slice(self.title.as_bytes());
        rom[h..h + 21].copy_from_slice(&title);
        let map_byte = self.map_byte.unwrap_or(match self.map {
            MapMode::LoRom => 0x20,
            MapMode::HiRom => 0x21,
        });
        rom[h + 0x15] = map_byte | if self.fast { 0x10 } else { 0 };
        rom[h + 0x16] = self.chipset;
        rom[h + 0x17] = (size / 1024).ilog2() as u8;
        rom[h + 0x18] = match self.ram_kib {
            0 => 0,
            kib => kib.next_power_of_two().ilog2() as u8,
        };
        if self.expansion_ram != 0 {
            rom[h - 3] = self.expansion_ram;
        }
        rom[h + 0x19] = self.region;
        rom[h + 0x1A] = 0x33; // the extended header is not used; this means "look at the old fields"
        rom[h + 0x1B] = self.version;
        // The checksum is the sum of every byte, counted with the checksum fields as $FFFF, $0000.
        rom[h + 0x1C..h + 0x20].copy_from_slice(&[0xFF, 0xFF, 0x00, 0x00]);
        let sum = rom.iter().fold(0u16, |s, &b| s.wrapping_add(u16::from(b)));
        rom[h + 0x1C..h + 0x1E].copy_from_slice(&(sum ^ 0xFFFF).to_le_bytes());
        rom[h + 0x1E..h + 0x20].copy_from_slice(&sum.to_le_bytes());
        Ok(rom)
    }
}

impl OutputFormat for SnesRom {
    fn name(&self) -> &'static str {
        "snes"
    }

    fn extension(&self) -> &'static str {
        "sfc"
    }

    fn write(&self, image: &Image, out: &mut dyn Write) -> io::Result<()> {
        out.write_all(&self.build(image)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(parts: &[(u32, &[u8])]) -> Image {
        let mut image = Image::new();
        for (address, bytes) in parts {
            image.place(*address, bytes).unwrap();
        }
        image
    }

    #[test]
    fn lorom_offsets() {
        let m = MapMode::LoRom;
        assert_eq!(m.offset(0x00_8000), Some(0));
        assert_eq!(m.offset(0x00_FFFF), Some(0x7FFF));
        assert_eq!(m.offset(0x01_8000), Some(0x8000));
        assert_eq!(m.offset(0x80_8000), Some(0));
        assert_eq!(m.offset(0xFF_FFFF), Some(0x3F_FFFF));
        assert_eq!(m.offset(0x00_7FFF), None);
        assert_eq!(m.offset(0x7E_8000), None);
        assert_eq!(m.offset(0x7F_FFFF), None);
    }

    #[test]
    fn hirom_offsets() {
        let m = MapMode::HiRom;
        assert_eq!(m.offset(0xC0_0000), Some(0));
        assert_eq!(m.offset(0xC1_2345), Some(0x1_2345));
        assert_eq!(m.offset(0x40_0000), Some(0));
        // Banks $40-$7D are the same ROM as $C0-$FD, 64 KB each.
        assert_eq!(m.offset(0x41_2345), Some(0x1_2345));
        assert_eq!(m.offset(0x7D_FFFF), Some(0x3D_FFFF));
        assert_eq!(m.offset(0x00_8000), Some(0x8000));
        assert_eq!(m.offset(0x80_FFFF), Some(0xFFFF));
        assert_eq!(m.offset(0x01_8000), Some(0x1_8000));
        assert_eq!(m.offset(0x00_7FFF), None);
        assert_eq!(m.offset(0x7E_0000), None);
        assert_eq!(m.offset(0x7F_8000), None);
    }

    #[test]
    fn header_offsets() {
        assert_eq!(MapMode::LoRom.header_offset(), 0x7FC0);
        assert_eq!(MapMode::HiRom.header_offset(), 0xFFC0);
        // The header is where the CPU sees it: $00:FFC0.
        assert_eq!(MapMode::LoRom.offset(0xFFC0), Some(0x7FC0));
        assert_eq!(MapMode::HiRom.offset(0xC0_FFC0), Some(0xFFC0));
    }

    #[test]
    fn a_small_lorom() {
        let mut rom = SnesRom::new(MapMode::LoRom, "HELLO");
        rom.fill = 0xFF;
        let bytes = rom.build(&image(&[(0x8000, &[0xEA, 0x60])])).unwrap();
        assert_eq!(bytes.len(), 0x8000);
        assert_eq!(&bytes[..3], &[0xEA, 0x60, 0xFF]);
        let h = &bytes[0x7FC0..0x8000];
        assert_eq!(&h[..5], b"HELLO");
        assert_eq!(&h[5..21], &[b' '; 16]);
        assert_eq!(h[0x15], 0x20);
        assert_eq!(h[0x17], 5); // 32 KB
        assert_eq!(h[0x19], 1);
        assert_eq!(h[0x1A], 0x33);
        // The checksum: all the bytes, with the checksum fields counted as $FFFF/$0000.
        let check = u16::from_le_bytes([h[0x1E], h[0x1F]]);
        let complement = u16::from_le_bytes([h[0x1C], h[0x1D]]);
        assert_eq!(check ^ complement, 0xFFFF);
        let mut copy = bytes.clone();
        copy[0x7FC0 + 0x1C..0x7FC0 + 0x20].copy_from_slice(&[0xFF, 0xFF, 0, 0]);
        let sum = copy.iter().fold(0u16, |s, &b| s.wrapping_add(u16::from(b)));
        assert_eq!(check, sum);
    }

    #[test]
    fn a_coprocessor_cartridge_header() {
        // What the snes-rs tests patched in by hand (issue #42): an SA-1 with 8 KiB of RAM.
        let mut rom = SnesRom::new(MapMode::LoRom, "TEST");
        rom.fill = 0xFF;
        rom.map_byte = Some(0x23);
        rom.chipset = chipset::SA1_RAM;
        rom.ram_kib = 8;
        let bytes = rom.build(&image(&[(0x8000, &[0xEA])])).unwrap();
        let h = 0x7FC0;
        assert_eq!(
            (bytes[h + 0x15], bytes[h + 0x16], bytes[h + 0x18]),
            (0x23, 0x34, 3)
        );
        // The map byte still takes the FastROM bit; Super FX has its expansion RAM byte.
        rom.fast = true;
        rom.expansion_ram = 5;
        rom.chipset = chipset::SUPER_FX_RAM;
        rom.ram_kib = 3; // rounds up to 4 KiB
        let bytes = rom.build(&image(&[(0x8000, &[0xEA])])).unwrap();
        assert_eq!(
            (bytes[h + 0x15], bytes[h + 0x16], bytes[h + 0x18]),
            (0x33, 0x14, 2)
        );
        assert_eq!(bytes[h - 3], 5);
        // The checksum covers the new fields.
        let mut copy = bytes.clone();
        copy[h + 0x1C..h + 0x20].copy_from_slice(&[0xFF, 0xFF, 0, 0]);
        let sum = copy.iter().fold(0u16, |s, &b| s.wrapping_add(u16::from(b)));
        assert_eq!(u16::from_le_bytes([bytes[h + 0x1E], bytes[h + 0x1F]]), sum);
    }

    #[test]
    fn chipsets_are_named() {
        assert_eq!(chipset::named("SA1-RAM"), Some(0x34));
        assert_eq!(chipset::named("super_fx"), Some(0x13));
        assert_eq!(chipset::named("dsp1"), Some(3));
        assert_eq!(chipset::named("toaster"), None);
    }

    #[test]
    fn the_header_is_exactly_what_it_should_be() {
        // A non-zero fill shows up any byte written to the wrong place, or not written at all.
        let mut rom = SnesRom::new(MapMode::LoRom, "ABCDEFGHIJKLMNOPQRSTU"); // 21: the longest
        rom.fill = 0xFF;
        rom.fast = true;
        rom.region = 2;
        rom.version = 5;
        let bytes = rom.build(&image(&[(0x8000, &[0xEA])])).unwrap();
        let h = 0x7FC0;
        assert_eq!(bytes.len(), 0x8000);
        assert_eq!(bytes[0], 0xEA);
        assert!(bytes[1..h].iter().all(|&b| b == 0xFF), "before the header");
        assert_eq!(&bytes[h..h + 21], b"ABCDEFGHIJKLMNOPQRSTU");
        // map (with fast), type, size (2^5 KB), SRAM, region, developer, version
        assert_eq!(&bytes[h + 0x15..h + 0x1C], [0x30, 0, 5, 0, 2, 0x33, 5]);
        assert!(
            bytes[h + 0x20..].iter().all(|&b| b == 0xFF),
            "after the header"
        );
        // The checksum: every byte, with the two checksum fields counted as FFFF and 0000.
        let mut copy = bytes.clone();
        copy[h + 0x1C..h + 0x20].copy_from_slice(&[0xFF, 0xFF, 0, 0]);
        let sum = copy.iter().fold(0u16, |s, &b| s.wrapping_add(u16::from(b)));
        assert_eq!(&bytes[h + 0x1C..h + 0x1E], (!sum).to_le_bytes());
        assert_eq!(&bytes[h + 0x1E..h + 0x20], sum.to_le_bytes());
    }

    #[test]
    fn fast_hirom_with_version_and_region() {
        let mut rom = SnesRom::new(MapMode::HiRom, "X");
        rom.fast = true;
        rom.region = 2;
        rom.version = 3;
        let bytes = rom.build(&image(&[(0xC0_0000, &[1])])).unwrap();
        assert_eq!(bytes.len(), 0x10000);
        let h = &bytes[0xFFC0..];
        assert_eq!((h[0x15], h[0x17], h[0x19], h[0x1B]), (0x31, 6, 2, 3));
    }

    #[test]
    fn the_rom_grows_to_a_power_of_two() {
        let rom = SnesRom::new(MapMode::LoRom, "BIG");
        // Bank 2 starts at offset $10000; one byte there needs 128 KB.
        let bytes = rom.build(&image(&[(0x02_8000, &[7])])).unwrap();
        assert_eq!(bytes.len(), 0x20000);
        assert_eq!(bytes[0x10000], 7);
        assert_eq!(bytes[0x7FC0 + 0x17], 7); // 128 KB
        // Past 64 KB, up to 96 KB: still 128 KB.
        let bytes = rom
            .build(&image(&[(0x02_8000, &[7]), (0x02_FFFF, &[8])]))
            .unwrap();
        assert_eq!(bytes.len(), 0x20000);
    }

    #[test]
    fn refused_inputs() {
        let ok = image(&[(0x8000, &[1])]);
        for title in ["WAY TOO LONG A TITLE HERE", "caf\u{e9}", "tab\t"] {
            let e = SnesRom::new(MapMode::LoRom, title).build(&ok).unwrap_err();
            assert!(e.to_string().contains("21 printable ASCII"), "{e}");
        }
        let rom = SnesRom::new(MapMode::LoRom, "T");
        let e = rom.build(&image(&[(0x00_2000, &[1])])).unwrap_err();
        assert!(e.to_string().contains("$002000 is not ROM"), "{e}");
        // The longest title is fine; one more is not.
        assert!(
            SnesRom::new(MapMode::LoRom, &"X".repeat(21))
                .build(&ok)
                .is_ok()
        );
        assert!(
            SnesRom::new(MapMode::LoRom, &"X".repeat(22))
                .build(&ok)
                .is_err()
        );
        // HiROM: the end of bank $3F is followed, in the file, by bank $00 again, not bank $40.
        let e = SnesRom::new(MapMode::HiRom, "T")
            .build(&image(&[(0x3F_FFFF, &[1, 2])]))
            .unwrap_err();
        assert!(e.to_string().contains("bank boundary"), "{e}");
        // Runs from ROM into the unmapped lower half of the next bank.
        let e = rom.build(&image(&[(0x00_FFFF, &[1, 2])])).unwrap_err();
        assert!(
            e.to_string().contains("not ROM") || e.to_string().contains("bank boundary"),
            "{e}"
        );
    }

    #[test]
    fn the_output_format_writes_the_rom() {
        let rom = SnesRom::new(MapMode::LoRom, "W");
        let mut out = Vec::new();
        rom.write(&image(&[(0x8000, &[1])]), &mut out).unwrap();
        assert_eq!(out.len(), 0x8000);
        assert_eq!((rom.name(), rom.extension()), ("snes", "sfc"));
    }
}
