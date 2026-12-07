//! How SNES addresses map to offsets in a ROM file (asar's `lorom`, `hirom`, ...).

/// asar's functions that look at the ROM (as it was before the patch) or the memory map.
pub fn function(
    mapper: Mapper,
    rom: &[u8],
    name: &str,
    args: &[i64],
) -> Option<Result<i64, crate::expr::EvalError>> {
    use crate::expr::EvalError;
    let byte = |address: i64| rom.get(mapper.to_pc(address)?).copied();
    let read = |n: usize, base: i64| -> Option<i64> {
        (0..n as i64).try_fold(0i64, |sum, i| {
            Some(sum | i64::from(byte((base + i) & 0xFF_FFFF)?) << (8 * i))
        })
    };
    match (name, args) {
        ("snestopc", [a]) => Some(Ok(mapper.to_pc(*a).map_or(-1, |p| p as i64))),
        ("pctosnes", [a]) => Some(Ok(mapper.to_snes(*a).unwrap_or(-1))),
        ("read1" | "read2" | "read3" | "read4", [a]) => {
            let n = usize::from(name.as_bytes()[4] - b'0');
            Some(read(n, *a).ok_or_else(|| {
                EvalError::Custom(format!("${a:06X} is outside the ROM, so it cannot be read"))
            }))
        }
        ("read1" | "read2" | "read3" | "read4", [a, default]) => {
            let n = usize::from(name.as_bytes()[4] - b'0');
            Some(Ok(read(n, *a).unwrap_or(*default)))
        }
        ("canread1" | "canread2" | "canread3" | "canread4", [a]) => {
            let n = usize::from(name.as_bytes()[7] - b'0');
            Some(Ok(i64::from(read(n, *a).is_some())))
        }
        ("canread", [a, n]) => Some(Ok(i64::from((0..*n).all(|i| byte(*a + i).is_some())))),
        _ => None,
    }
}

/// A memory map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mapper {
    #[default]
    LoRom,
    HiRom,
    ExLoRom,
    ExHiRom,
    SfxRom,
    /// SA-1: which 1 MiB block of the file each of the four mapped banks shows (`0,1,2,3` unless
    /// `sa1rom` says otherwise).
    Sa1Rom([u8; 4]),
    /// SA-1 with the whole ROM mapped (`fullsa1rom`).
    BigSa1Rom,
    NoRom,
}

/// The file offset of each of the eight 1 MiB windows of the SA-1's map (the unused ones are
/// beyond any file).
pub fn sa1_banks(blocks: [u8; 4]) -> [usize; 8] {
    let at = |i: usize| usize::from(blocks[i]) << 20;
    [
        at(0),
        at(1),
        usize::MAX,
        usize::MAX,
        at(2),
        at(3),
        usize::MAX,
        usize::MAX,
    ]
}

impl Mapper {
    /// The map a directive such as `lorom` asks for.
    pub fn from_directive(name: &str) -> Option<Mapper> {
        Some(match name {
            "lorom" => Mapper::LoRom,
            "hirom" => Mapper::HiRom,
            "exlorom" => Mapper::ExLoRom,
            "exhirom" => Mapper::ExHiRom,
            "sfxrom" => Mapper::SfxRom,
            "sa1rom" => Mapper::Sa1Rom([0, 1, 2, 3]),
            "fullsa1rom" => Mapper::BigSa1Rom,
            "norom" => Mapper::NoRom,
            _ => return None,
        })
    }

    /// Does writing past the end of a bank carry on at the `$8000` of the next (a LoROM-like map)?
    pub fn hops_banks(self) -> bool {
        matches!(self, Mapper::LoRom | Mapper::ExLoRom | Mapper::SfxRom)
    }

    /// The ROM file offset of an address, if it is ROM at all.
    pub fn to_pc(self, addr: i64) -> Option<usize> {
        if !(0..=0xFF_FFFF).contains(&addr) {
            return None;
        }
        let a = addr as usize;
        match self {
            Mapper::LoRom => {
                if a & 0xFE_0000 == 0x7E_0000 || a & 0x40_8000 == 0 || a & 0x70_8000 == 0x70_0000 {
                    return None;
                }
                Some((a & 0x7F_0000) >> 1 | (a & 0x7FFF))
            }
            Mapper::HiRom => {
                if a & 0xFE_0000 == 0x7E_0000 || a & 0x40_8000 == 0 {
                    return None;
                }
                Some(a & 0x3F_FFFF)
            }
            Mapper::ExLoRom => {
                if a & 0xF0_0000 == 0x70_0000 || a & 0x40_8000 == 0 {
                    return None;
                }
                let base = (a & 0x7F_0000) >> 1 | (a & 0x7FFF);
                Some(if a & 0x80_0000 != 0 {
                    base
                } else {
                    base + 0x40_0000
                })
            }
            Mapper::ExHiRom => {
                if a & 0xFE_0000 == 0x7E_0000 || a & 0x40_8000 == 0 {
                    return None;
                }
                Some(if a & 0x80_0000 == 0 {
                    a & 0x3F_FFFF | 0x40_0000
                } else {
                    a & 0x3F_FFFF
                })
            }
            Mapper::SfxRom => {
                if a & 0x60_0000 == 0x60_0000 || a & 0x40_8000 == 0 || a & 0x80_0000 != 0 {
                    return None;
                }
                Some(if a & 0x40_0000 != 0 {
                    a & 0x3F_FFFF
                } else {
                    (a & 0x7F_0000) >> 1 | (a & 0x7FFF)
                })
            }
            Mapper::Sa1Rom(b) => {
                let banks = sa1_banks(b);
                if a & 0x40_8000 == 0x00_8000 {
                    return Some(
                        banks[(a & 0xE0_0000) >> 21] | (a & 0x1F_0000) >> 1 | (a & 0x7FFF),
                    );
                }
                if a & 0xC0_0000 == 0xC0_0000 {
                    return Some(
                        banks[(a & 0x10_0000) >> 20 | (a & 0x20_0000) >> 19] | (a & 0x0F_FFFF),
                    );
                }
                None
            }
            Mapper::BigSa1Rom => {
                if a & 0xC0_0000 == 0xC0_0000 {
                    return Some(a & 0x3F_FFFF | 0x40_0000);
                }
                if a & 0xC0_0000 == 0 || a & 0xC0_0000 == 0x80_0000 {
                    if a & 0x8000 == 0 {
                        return None;
                    }
                    return Some((a & 0x80_0000) >> 2 | (a & 0x3F_0000) >> 1 | (a & 0x7FFF));
                }
                None
            }
            Mapper::NoRom => Some(a),
        }
    }

    /// The address a ROM file offset appears at.
    pub fn to_snes(self, pc: i64) -> Option<i64> {
        if pc < 0 {
            return None;
        }
        let a = pc;
        Some(match self {
            Mapper::LoRom => {
                if a >= 0x40_0000 {
                    return None;
                }
                ((a << 1) & 0x7F_0000 | a & 0x7FFF | 0x8000) | 0x80_0000
            }
            Mapper::HiRom => {
                if a >= 0x40_0000 {
                    return None;
                }
                a | 0xC0_0000
            }
            Mapper::ExLoRom => {
                if a >= 0x80_0000 {
                    return None;
                }
                if a & 0x40_0000 != 0 {
                    let a = a - 0x40_0000;
                    (a << 1) & 0x7F_0000 | a & 0x7FFF | 0x8000
                } else {
                    ((a << 1) & 0x7F_0000 | a & 0x7FFF | 0x8000) | 0x80_0000
                }
            }
            Mapper::ExHiRom => {
                if a >= 0x80_0000 {
                    return None;
                }
                if a & 0x40_0000 != 0 { a } else { a | 0xC0_0000 }
            }
            Mapper::Sa1Rom(b) => {
                let banks = sa1_banks(b);
                let i = (0..8).find(|&i| i & 2 == 0 && banks[i] as i64 == a & 0x70_0000)?;
                0x8000 | ((i as i64) << 21) | (a & 0x0F_8000) << 1 | a & 0x7FFF
            }
            Mapper::BigSa1Rom => {
                if a >= 0x80_0000 {
                    return None;
                }
                if a & 0x40_0000 == 0x40_0000 {
                    a | 0xC0_0000
                } else if a & 0x60_0000 == 0 {
                    (a << 1) & 0x3F_0000 | 0x8000 | a & 0x7FFF
                } else if a & 0x60_0000 == 0x20_0000 {
                    0x80_0000 | (a << 1) & 0x3F_0000 | 0x8000 | a & 0x7FFF
                } else {
                    return None;
                }
            }
            Mapper::SfxRom => {
                if a >= 0x20_0000 {
                    return None;
                }
                (a << 1) & 0x7F_0000 | a & 0x7FFF | 0x8000
            }
            Mapper::NoRom => a,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lorom_maps_banks_to_32k_pages() {
        assert_eq!(Mapper::LoRom.to_pc(0x008000), Some(0));
        assert_eq!(Mapper::LoRom.to_pc(0x018000), Some(0x8000));
        assert_eq!(Mapper::LoRom.to_pc(0x7E8000), None); // WRAM
        assert_eq!(Mapper::LoRom.to_pc(0x000000), None);
        assert_eq!(Mapper::LoRom.to_snes(0), Some(0x80_8000));
    }

    #[test]
    fn hirom_and_norom() {
        assert_eq!(Mapper::HiRom.to_pc(0xC00005), Some(5));
        assert_eq!(Mapper::HiRom.to_snes(5), Some(0xC00005));
        assert_eq!(Mapper::NoRom.to_pc(6), Some(6));
        assert_eq!(Mapper::LoRom.to_pc(-1), None);
        assert_eq!(Mapper::LoRom.to_pc(0x100_0000), None);
    }

    const MAPS: [Mapper; 8] = [
        Mapper::LoRom,
        Mapper::HiRom,
        Mapper::ExLoRom,
        Mapper::ExHiRom,
        Mapper::SfxRom,
        Mapper::Sa1Rom([0, 1, 2, 3]),
        Mapper::Sa1Rom([3, 2, 1, 0]),
        Mapper::BigSa1Rom,
    ];

    #[test]
    fn a_file_offset_maps_to_an_address_that_maps_back() {
        for map in MAPS {
            let mut seen = 0;
            for pc in (0..0x80_0000i64).step_by(0x1_2345) {
                // (asar's own ExLoROM puts the top of a big file where its map has SRAM: that
                // is a hole in the map, kept as it is.)
                if let Some(address) = map.to_snes(pc)
                    && let Some(back) = map.to_pc(address)
                {
                    assert_eq!(back, pc as usize, "{map:?} {pc:#x}");
                    seen += 1;
                }
            }
            assert!(seen > 10, "{map:?} maps nothing");
        }
    }

    #[test]
    fn every_address_is_in_one_place_or_none() {
        for map in MAPS {
            let mut mapped = 0;
            for address in (0..0x100_0000i64).step_by(0x2_1357) {
                if let Some(pc) = map.to_pc(address) {
                    // Another address may show the same byte (a mirror), but to_snes must be
                    // one that maps to it.
                    let back = map.to_snes(pc as i64).expect("an offset in the file");
                    assert_eq!(map.to_pc(back), Some(pc), "{map:?} {address:#x}");
                    mapped += 1;
                }
            }
            assert!(mapped > 10, "{map:?}");
        }
        // Beyond what the map holds.
        assert_eq!(Mapper::LoRom.to_snes(0x40_0000), None);
        assert_eq!(Mapper::HiRom.to_snes(0x40_0000), None);
        assert_eq!(Mapper::ExLoRom.to_snes(0x80_0000), None);
        assert_eq!(Mapper::ExHiRom.to_snes(0x80_0000), None);
        assert_eq!(Mapper::SfxRom.to_snes(0x20_0000), None);
        assert_eq!(Mapper::BigSa1Rom.to_snes(0x80_0000), None);
        assert_eq!(Mapper::NoRom.to_snes(-1), None);
        // WRAM and the I/O half of each bank are not ROM.
        for map in [
            Mapper::LoRom,
            Mapper::HiRom,
            Mapper::ExLoRom,
            Mapper::ExHiRom,
        ] {
            assert_eq!(map.to_pc(0x7E_8000), None, "{map:?}");
            assert_eq!(map.to_pc(0x00_0000), None, "{map:?}");
        }
        assert_eq!(Mapper::Sa1Rom([0, 1, 2, 3]).to_pc(0x00_0000), None);
        assert_eq!(Mapper::Sa1Rom([0, 1, 2, 3]).to_pc(0x50_0000), None);
        assert_eq!(Mapper::BigSa1Rom.to_pc(0x00_0000), None);
        assert_eq!(Mapper::BigSa1Rom.to_pc(0x40_0000), None);
        assert_eq!(Mapper::SfxRom.to_pc(0x60_8000), None);
    }

    #[test]
    fn the_rom_functions() {
        let mut rom = vec![0u8; 0x10000];
        rom[0] = 0x11;
        rom[1] = 0x22;
        rom[2] = 0x33;
        rom[3] = 0x44;
        let call = |name: &str, args: &[i64]| function(Mapper::LoRom, &rom, name, args);
        assert_eq!(call("snestopc", &[0x8000]), Some(Ok(0)));
        assert_eq!(call("snestopc", &[0]), Some(Ok(-1)));
        assert_eq!(call("pctosnes", &[0]), Some(Ok(0x80_8000)));
        assert_eq!(call("pctosnes", &[-5]), Some(Ok(-1)));
        assert_eq!(call("read1", &[0x8000]), Some(Ok(0x11)));
        assert_eq!(call("read2", &[0x8000]), Some(Ok(0x2211)));
        assert_eq!(call("read3", &[0x8000]), Some(Ok(0x33_2211)));
        assert_eq!(call("read4", &[0x8000]), Some(Ok(0x4433_2211)));
        assert_eq!(call("read2", &[0x8000, 9]), Some(Ok(0x2211)));
        assert_eq!(call("read2", &[0, 9]), Some(Ok(9)));
        assert!(matches!(call("read1", &[0]), Some(Err(_))));
        assert_eq!(call("canread1", &[0x8000]), Some(Ok(1)));
        assert_eq!(call("canread3", &[0x0]), Some(Ok(0)));
        assert_eq!(call("canread", &[0x8000, 4]), Some(Ok(1)));
        assert_eq!(call("canread", &[0x8000, 0x20000]), Some(Ok(0)));
        assert_eq!(call("nothing", &[1]), None);
    }

    #[test]
    fn the_directive_names() {
        assert_eq!(Mapper::from_directive("exhirom"), Some(Mapper::ExHiRom));
        assert_eq!(
            Mapper::from_directive("fullsa1rom"),
            Some(Mapper::BigSa1Rom)
        );
        assert_eq!(Mapper::from_directive("snes"), None);
    }
}
