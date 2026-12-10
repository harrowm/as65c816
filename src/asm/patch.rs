//! The pass's side of patching a ROM (asar's dialect): each byte goes where the memory map says,
//! and a bank that is crossed without leave is an error. One of the ways [`Pass::emit`] puts bytes
//! somewhere, beside an object section, a banked section (`sections.rs`) and the flat image.

use super::{Loc, Pass};

impl Pass<'_> {
    /// Put `bytes` in the ROM at the current address. The result is how far the address moves on
    /// beyond `bytes.len()` (a bank of a LoROM-like map ends, and the next starts at its `$8000`).
    pub(super) fn emit_patched(&mut self, bytes: &[u8], loc: Loc) -> i64 {
        let mut advance = bytes.len() as i64;
        // asar patches a ROM file: each byte goes where the memory map says. (Where a bank of
        // a LoROM-like map ends, the next one starts at its $8000.)
        let mut hop = 0;
        for (i, byte) in bytes.iter().enumerate() {
            if self.mapper.hops_banks()
                && i > 0
                && (self.pc - self.shift + i as i64 + hop) & 0xFFFF == 0
            {
                hop += 0x8000;
            }
            let address = self.pc - self.shift + i as i64 + hop;
            if !self.last {
                continue;
            }
            match self.mapper.to_pc(address) {
                Some(at) => {
                    if self.rom.len() <= at {
                        self.rom.resize(at + 1, 0);
                    }
                    self.rom[at] = *byte;
                }
                None => {
                    self.error(
                        "E0018",
                        format!("${address:06X} is not in the ROM under this memory map"),
                        loc,
                    );
                    break;
                }
            }
        }
        if let Some(half) = self.bank_check
            && (self.block_banks || self.in_block.is_none())
            && self.last
            && !bytes.is_empty()
        {
            // Code that runs over the end of a bank (or of half of one).
            let mask = 0x7FFF_0000 | if half { 0x8000 } else { 0 };
            let end = self.pc + bytes.len() as i64;
            if (end ^ self.region_start) & mask != 0 && ((end - 1) ^ self.region_start) & mask != 0
            {
                self.error(
                    "E0018",
                    format!("the code crosses a bank border at ${end:06X}"),
                    loc,
                );
            }
        }
        advance += hop;
        if self.mapper.hops_banks()
            && !bytes.is_empty()
            && (self.pc - self.shift + advance) & 0xFFFF == 0
        {
            advance += 0x8000;
        }
        advance - bytes.len() as i64
    }
}
