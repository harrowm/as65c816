//! asar's free space: blocks of a ROM that a patch may take for itself, found by searching for
//! unused bytes and marked with a RATS tag so that a later patch can find and free them.
//!
//! A RATS tag is the 8 bytes `STAR`, the block's length minus one as a little-endian word, and
//! that word's complement. This is a port of asar's `libsmw`.

use crate::rom::Mapper;

/// The ROM being patched, as the free space search sees it.
pub struct Rom {
    pub data: Vec<u8>,
    pub mapper: Mapper,
}

fn is_tag(data: &[u8], at: usize) -> bool {
    data.get(at..at + 8)
        .is_some_and(|t| &t[..4] == b"STAR" && t[4] ^ t[6] == 0xFF && t[5] ^ t[7] == 0xFF)
}

fn tag_len(data: &[u8], at: usize) -> usize {
    usize::from(data[at + 4]) | usize::from(data[at + 5]) << 8
}

impl Rom {
    fn set(&mut self, at: usize, byte: u8) {
        if self.data.len() <= at {
            self.data.resize(at + 1, 0);
        }
        self.data[at] = byte;
    }

    /// Where the RATS tag of the block that holds `snes` starts (a SNES address).
    pub fn rats_start(&self, snes: i64) -> Option<i64> {
        let pc = self.mapper.to_pc(snes)?;
        if pc < 0x7FFF8 {
            return None;
        }
        let first = pc - 0x10000;
        for i in (0..=0x10000usize).rev() {
            let at = first + i;
            if is_tag(&self.data, at) {
                let len = tag_len(&self.data, at);
                if len as i64 > 0x10000 - i as i64 - 8 - 1 {
                    return self.mapper.to_snes(at as i64);
                }
                return None;
            }
        }
        None
    }

    /// Rewrite the length in the tag of the block at `snes`.
    pub fn resize_rats(&mut self, snes: i64, new_len: usize) {
        let Some(start) = self.rats_start(snes) else {
            return;
        };
        let Some(pos) = self.mapper.to_pc(start) else {
            return;
        };
        let n = new_len.saturating_sub(1);
        self.set(pos + 4, n as u8);
        self.set(pos + 5, (n >> 8) as u8);
        self.set(pos + 6, !(n as u8));
        self.set(pos + 7, !((n >> 8) as u8));
    }

    /// Free the block at `snes` (and those its `PROT` metadata protects).
    pub fn remove_rats(&mut self, snes: i64, clean: u8) {
        let Some(start) = self.rats_start(snes) else {
            return;
        };
        for protected in self.protected_by(start) {
            self.remove_rats(protected, 0x00);
        }
        let Some(at) = self.mapper.to_pc(start) else {
            return;
        };
        let len = tag_len(&self.data, at) + 8;
        for i in 0..=len {
            self.set(at + i, clean);
        }
    }

    /// The blocks named by the `PROT` entries after the tag at `tag` (a SNES address).
    fn protected_by(&mut self, tag: i64) -> Vec<i64> {
        let mut found = Vec::new();
        let Some(at) = self.mapper.to_pc(tag) else {
            return found;
        };
        let start = at + 8;
        let upper =
            |d: &[u8], i: usize| (0..4).all(|k| d.get(i + k).is_some_and(u8::is_ascii_uppercase));
        let mut at_meta = start;
        // Is there a STOP at the end of the entries?
        let mut stopped = false;
        while upper(&self.data, at_meta) {
            if &self.data[at_meta..at_meta + 4] == b"STOP" {
                stopped = true;
                break;
            }
            at_meta += 5 + usize::from(self.data[at_meta + 4]);
        }
        if !stopped {
            return found;
        }
        let mut m = start;
        while upper(&self.data, m) && &self.data[m..m + 4] != b"STOP" {
            let len = usize::from(self.data[m + 4]);
            if &self.data[m..m + 4] == b"PROT" && len % 3 == 0 {
                // Entries are read once: the name is blanked so a cycle cannot recurse.
                for i in 0..len / 3 {
                    let p = m + 5 + i * 3;
                    found.push(
                        i64::from(self.data[p])
                            | i64::from(self.data[p + 1]) << 8
                            | i64::from(self.data[p + 2]) << 16,
                    );
                }
                self.data[m..m + 4].copy_from_slice(b"NULL");
            }
            m += 5 + len;
        }
        found
    }

    fn try_pc(
        &mut self,
        mut start: usize,
        end: usize,
        mut size: usize,
        bank: usize,
        min_align: usize,
        fsbyte: u8,
    ) -> Option<usize> {
        while start + size <= end {
            if ((start + 8) & !bank) != ((start + size - 1) & !bank & 0xFF_FFFF)
                && (start & bank & 0xFF_FFF8) != (bank & 0xFF_FFF8)
            {
                start &= !bank & 0xFF_FFFF;
                start |= bank & 0xFF_FFF8;
                continue;
            }
            if min_align != 0 {
                start &= !min_align & 0xFF_FFFF;
                start |= min_align & 0xFF_FFF8;
            }
            if is_tag(&self.data, start) {
                start += tag_len(&self.data, start) + 1 + 8;
                continue;
            }
            let mut bad = false;
            let mut i = 0;
            while i < size {
                if self.data.get(start + i).copied() != Some(fsbyte) {
                    if start & min_align == 0x7FF8 && i < 8 {
                        i = 8;
                    }
                    start += i;
                    if i == 0 {
                        start += 1;
                    }
                    bad = true;
                    break;
                }
                i += 1;
            }
            if bad {
                continue;
            }
            size -= 8;
            size = size.saturating_sub(1); // a tag eats one byte more than it says
            for (k, b) in [
                b'S',
                b'T',
                b'A',
                b'R',
                size as u8,
                (size >> 8) as u8,
                !(size as u8),
                !((size >> 8) as u8),
            ]
            .into_iter()
            .enumerate()
            {
                self.set(start + k, b);
            }
            return Some(start + 8);
        }
        None
    }

    fn grow(&mut self, to: usize, code: u8) {
        if self.data.len() < to {
            self.data.resize(to, 0);
        }
        self.set(0x7FD7, code);
    }

    /// Find room for `size` bytes (and a tag). The ROM file offset of the data, or `None`.
    pub fn get_pc_freespace(
        &mut self,
        size: usize,
        is_code: bool,
        auto_expand: bool,
        respect_banks: bool,
        align: bool,
        fsbyte: u8,
    ) -> Option<usize> {
        if size == 0 {
            return Some(0x1234);
        }
        if size > 0x10000 {
            return None;
        }
        let size = size + 8;
        let len = self.data.len();
        match self.mapper {
            Mapper::LoRom => {
                if size > 0x8008 && respect_banks {
                    return None;
                }
                let mut expand = auto_expand;
                loop {
                    let len = self.data.len();
                    let bank = if respect_banks { 0x7FFF } else { 0xFF_FFFF };
                    let al = if align {
                        0x7FFF
                    } else if respect_banks || size < 32768 {
                        0
                    } else {
                        0x7FFF
                    };
                    if len > 0x20_0000
                        && !is_code
                        && let Some(p) =
                            self.try_pc(0x20_0000 - 8, len.min(0x40_0000), size, bank, al, fsbyte)
                    {
                        return Some(p);
                    }
                    if let Some(p) =
                        self.try_pc(0x8_0000, len.min(0x20_0000), size, bank, al, fsbyte)
                    {
                        return Some(p);
                    }
                    if !expand {
                        return None;
                    }
                    match len {
                        0x8_0000 => self.grow(0x10_0000, 0x0A),
                        0x10_0000 => self.grow(0x20_0000, 0x0B),
                        _ if is_code => return None,
                        0x20_0000 | 0x30_0000 => self.grow(0x40_0000, 0x0C),
                        _ => return None,
                    }
                    expand = false;
                }
            }
            Mapper::HiRom | Mapper::ExHiRom => {
                if is_code {
                    let mut i = 0x8000;
                    while i < len.min(0x40_0000) {
                        if let Some(p) = self.try_pc(
                            i,
                            len.min(i + 0x7FFF),
                            size,
                            0x7FFF,
                            if align { 0xFFFF } else { 0 },
                            fsbyte,
                        ) {
                            return Some(p);
                        }
                        i += 0xFFFF;
                    }
                    return None;
                }
                self.try_pc(0, len, size, 0xFFFF, if align { 0xFFFF } else { 0 }, fsbyte)
            }
            Mapper::ExLoRom => {
                self.try_pc(0, len, size, 0x7FFF, if align { 0x7FFF } else { 0 }, fsbyte)
            }
            Mapper::SfxRom => {
                if !is_code {
                    return None;
                }
                self.try_pc(
                    0x8_0000,
                    len,
                    size,
                    0x7FFF,
                    if align { 0x7FFF } else { 0 },
                    fsbyte,
                )
            }
            Mapper::BigSa1Rom => {
                if !is_code
                    && len > 0x40_0000
                    && let Some(p) = self.try_pc(
                        0x40_0000,
                        len,
                        size,
                        0xFFFF,
                        if align { 0xFFFF } else { 0 },
                        fsbyte,
                    )
                {
                    return Some(p);
                }
                self.try_pc(
                    0x8_0000,
                    len,
                    size,
                    0x7FFF,
                    if align { 0x7FFF } else { 0 },
                    fsbyte,
                )
            }
            Mapper::Sa1Rom(b) => {
                let banks = crate::rom::sa1_banks(b);
                let mut expand = auto_expand;
                loop {
                    let len = self.data.len();
                    let mut next = None;
                    for (i, &bank) in banks.iter().enumerate() {
                        if i & 2 != 0 {
                            continue;
                        }
                        if bank + 0x10_0000 > len {
                            if bank <= len {
                                next = Some(bank);
                            }
                            continue;
                        }
                        let from = if bank != 0 { bank } else { 0x8_0000 };
                        let al = if align { 0x7FFF } else { 0 };
                        if let Some(p) =
                            self.try_pc(from, bank + 0x10_0000, size, 0x7FFF, al, fsbyte)
                        {
                            return Some(p);
                        }
                    }
                    match next {
                        Some(bank) if expand => {
                            const CODES: [u8; 9] =
                                [0, 0x0A, 0x0B, 0x0C, 0x0C, 0x0D, 0x0D, 0x0D, 0x0D];
                            let to = bank + 0x10_0000;
                            self.grow(to, CODES[(to >> 20).min(8)]);
                            expand = false;
                        }
                        _ => return None,
                    }
                }
            }
            Mapper::NoRom => None,
        }
    }

    /// As [`Rom::get_pc_freespace`], as a SNES address.
    pub fn get_snes_freespace(
        &mut self,
        size: usize,
        is_code: bool,
        align: bool,
        banks: bool,
        fsbyte: u8,
    ) -> Option<i64> {
        let pc = self.get_pc_freespace(size, is_code, true, banks, align, fsbyte)?;
        self.mapper.to_snes(pc as i64)
    }
}

/// Something a patch does to the ROM's free space, in the order it does it.
#[derive(Clone, Debug)]
pub enum Event {
    /// `autoclean address`; the old block is filled with `fill`.
    Remove(i64, u8),
    /// A `freespace` block starts (its number is how many came before).
    Alloc {
        code: bool,
        align: bool,
        banks: bool,
        /// asar's `freespacebyte`: the byte that counts as empty.
        fill: u8,
    },
    /// `autoclean JML label` and friends, at this address; `op` is the opcode the old ROM must
    /// have there (none for `dl`).
    Clean { at: i64, op: Option<u8>, fill: u8 },
}

/// What the free space events come to.
pub struct Plan {
    /// Where each block's data goes (a SNES address), or -1 if there was no room.
    pub pos: Vec<i64>,
    /// The ROM after the old blocks were freed and the new ones claimed.
    pub rom: Vec<u8>,
}

/// Carry out the events on the original ROM. `lens` is how long each block is (from the last pass).
pub fn plan(original: &[u8], events: &[(Mapper, Event)], lens: &[usize]) -> Plan {
    let mut rom = Rom {
        data: original.to_vec(),
        mapper: Mapper::default(),
    };
    let read3 = |mapper: Mapper, at: i64| -> Option<i64> {
        let pc = mapper.to_pc(at)?;
        let b = original.get(pc..pc + 3)?;
        Some(i64::from(b[0]) | i64::from(b[1]) << 8 | i64::from(b[2]) << 16)
    };
    // The one-word `autoclean` is done before anything else.
    for (mapper, event) in events {
        if let Event::Remove(at, fill) = event {
            rom.mapper = *mapper;
            rom.remove_rats(*at, *fill);
        }
    }
    let mut pos = Vec::new();
    for (mapper, event) in events {
        rom.mapper = *mapper;
        match event {
            Event::Remove(..) => {}
            Event::Clean { at, op, fill } => {
                let target = match op {
                    Some(op) => mapper
                        .to_pc(*at)
                        .filter(|pc| original.get(*pc) == Some(op))
                        .and_then(|_| read3(*mapper, at + 1)),
                    None => read3(*mapper, *at),
                };
                if let Some(target) = target {
                    // A block that this patch has just put there stays.
                    let reused = rom
                        .rats_start(target)
                        .is_some_and(|tag| pos.contains(&(tag + 8)));
                    if !reused {
                        rom.remove_rats(target, *fill);
                    }
                }
            }
            Event::Alloc {
                code,
                align,
                banks,
                fill,
            } => {
                let len = lens.get(pos.len()).copied().unwrap_or(0);
                pos.push(if len == 0 {
                    0x8000
                } else {
                    rom.get_snes_freespace(len, *code, *align, *banks, *fill)
                        .unwrap_or(-1)
                });
            }
        }
    }
    Plan { pos, rom: rom.data }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rom() -> Rom {
        Rom {
            data: vec![0; 0x8_0000],
            mapper: Mapper::LoRom,
        }
    }

    #[test]
    fn a_block_goes_in_the_first_room_and_the_rom_grows() {
        let mut r = rom();
        let at = r.get_snes_freespace(4, true, false, true, 0).unwrap();
        // Past the first 512 KiB, so the file grew to 1 MiB (and the header says so).
        assert_eq!(r.data.len(), 0x10_0000);
        assert_eq!(r.data[0x7FD7], 0x0A);
        assert_eq!(r.mapper.to_pc(at), Some(0x8_0008));
        assert_eq!(&r.data[0x8_0000..0x8_0004], b"STAR");
        // The tag says 4 bytes (length - 1 = 3).
        assert_eq!(r.data[0x8_0004], 3);
        assert_eq!(r.data[0x8_0006], !3);
        // A second block does not overlap the first.
        let next = r.get_snes_freespace(4, true, false, true, 0).unwrap();
        assert_eq!(r.mapper.to_pc(next), Some(0x8_0014));
    }

    #[test]
    fn removing_a_block_clears_it_and_makes_it_findable_as_free() {
        let mut r = rom();
        let at = r.get_snes_freespace(10, true, false, true, 0).unwrap();
        let pc = r.mapper.to_pc(at).unwrap();
        r.data[pc] = 0xEA;
        assert_eq!(r.rats_start(at), r.mapper.to_snes(pc as i64 - 8));
        r.remove_rats(at, 0);
        assert!(r.data[0x8_0000..0x8_0020].iter().all(|b| *b == 0));
        assert_eq!(r.rats_start(at), None);
    }

    #[test]
    fn resizing_rewrites_the_tag() {
        let mut r = rom();
        let at = r.get_snes_freespace(10, false, false, true, 0).unwrap();
        r.resize_rats(at, 4);
        let tag = r.mapper.to_pc(at).unwrap() - 8;
        assert_eq!(&r.data[tag + 4..tag + 8], [3, 0, 0xFC, 0xFF]);
    }

    #[test]
    fn a_tag_covers_exactly_its_own_block() {
        // A block of 16 bytes at file offset 0x8_0008, and one that starts at the lowest offset
        // the search looks at (0x7_FFF8).
        let mut r = rom();
        r.data.resize(0x9_0000, 0);
        r.data[0x8_0000..0x8_0008].copy_from_slice(b"STAR\x0F\x00\xF0\xFF");
        let at = |pc: i64| r.mapper.to_snes(pc).unwrap();
        let tag = Some(at(0x8_0000));
        assert_eq!(r.rats_start(at(0x8_0008)), tag);
        assert_eq!(r.rats_start(at(0x8_0017)), tag);
        assert_eq!(r.rats_start(at(0x8_0018)), None);
        let mut r = rom();
        r.data.resize(0x9_0000, 0);
        r.data[0x7_FFF8..0x8_0000].copy_from_slice(b"STAR\x0F\x00\xF0\xFF");
        let first = r.mapper.to_snes(0x7_FFF8).unwrap();
        assert_eq!(r.rats_start(first), Some(first));
        assert_eq!(r.rats_start(r.mapper.to_snes(0x7_FFF7).unwrap()), None);
    }

    /// A small deterministic random source, so the sweep below is the same on every run.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 33
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    fn fold(h: &mut u64, v: u64) {
        *h = (*h ^ v).wrapping_mul(0x100_0000_01B3);
    }

    /// Put a RATS tag for a block of `len` bytes at `pc` (the block's data is marked as used).
    fn tag_at(data: &mut [u8], pc: usize, len: usize) -> bool {
        // The last 8 bytes of a 64 KiB window are kept free (see the sweep below).
        if pc + len + 8 > data.len() || (pc..pc + len + 8).any(|i| i & 0xFFFF >= 0xFFF8) {
            return false;
        }
        let n = len - 1;
        data[pc..pc + 4].copy_from_slice(b"STAR");
        data[pc + 4] = n as u8;
        data[pc + 5] = (n >> 8) as u8;
        data[pc + 6] = !(n as u8);
        data[pc + 7] = !((n >> 8) as u8);
        data[pc + 8..pc + 8 + len].fill(0xAA);
        true
    }

    /// A sweep over every memory map: ROMs with tags (some with `PROT` entries) and free runs of
    /// every shape, then searches, frees and resizes. Every result and the final ROM go into one
    /// hash. The port follows libsmw's arithmetic closely (bank masks, alignment, tag sizes), and
    /// each of those operators changes some answer in this sweep, so the hash catches a changed one.
    /// The expected value was taken from this code once it agreed with asar's own tests.
    #[test]
    fn the_free_space_search_agrees_with_the_reference_over_a_wide_sweep() {
        let mappers = [
            Mapper::LoRom,
            Mapper::HiRom,
            Mapper::ExLoRom,
            Mapper::ExHiRom,
            Mapper::SfxRom,
            Mapper::Sa1Rom([0, 1, 2, 3]),
            Mapper::Sa1Rom([1, 0, 3, 2]),
            Mapper::BigSa1Rom,
        ];
        let lens = [
            0x8_0000usize,
            0x8_0000,
            0x10_0000,
            0x20_0000,
            0x40_0000,
            0x50_0000,
        ];
        let sizes = [
            0usize, 1, 5, 24, 100, 0x2000, 0x7FF0, 0x7FF8, 0x8000, 0x8001, 0xFFF0, 0xFFF8,
            0x1_0000, 0x1_0001,
        ];
        let mut rng = Lcg(0x5EED);
        let mut h = 0xCBF2_9CE4_8422_2325u64;
        for mapper in mappers {
            for round in 0..60 {
                let len = lens[rng.below(lens.len() as u64) as usize];
                let fsbyte = [0u8, 0, 0xFF, 0x55][rng.below(4) as usize];
                let mut data = vec![fsbyte; len];
                // Used regions.
                for _ in 0..rng.below(6) {
                    let at = rng.below(len as u64) as usize;
                    let n = rng.below(0x9000) as usize;
                    data[at..(at + n).min(len)].fill(0xAA);
                }
                data[..0x8000].fill(0xAA);
                // A search that is asked to align a block to a 64 KiB bank starts it at the bank's
                // last 8 bytes, and if those are in use it starts there again for ever (as libsmw
                // does), so they are left free.
                for w in (0xFFF8..len).step_by(0x1_0000) {
                    data[w..w + 8].fill(fsbyte);
                }
                // Tags, some followed by PROT entries naming others.
                let mut blocks = Vec::new();
                for _ in 0..rng.below(7) {
                    let pc = 0x8_0000.min(len - 0x1_0010)
                        + rng.below((len - 0x1_0010 - 0x8_0000.min(len - 0x1_0010)) as u64 + 1)
                            as usize;
                    let n = [1usize, 2, 9, 0x40, 0x1000, 0x7FF0, 0xFFF0][rng.below(7) as usize];
                    if tag_at(&mut data, pc, n) {
                        blocks.push((pc, n));
                    }
                }
                let mut r = Rom { data, mapper };
                for k in 0..blocks.len() {
                    if rng.below(2) == 0 || blocks[k].1 < 64 {
                        continue;
                    }
                    let (pc, _) = blocks[k];
                    let others: Vec<i64> = blocks
                        .iter()
                        .filter(|b| b.0 != pc)
                        .filter_map(|b| r.mapper.to_snes(b.0 as i64 + 8))
                        .collect();
                    let mut at = pc + 8;
                    if rng.below(3) == 0 {
                        r.data[at..at + 4].copy_from_slice(b"SOME");
                        r.data[at + 4] = 2;
                        at += 7;
                    }
                    r.data[at..at + 4].copy_from_slice(b"PROT");
                    r.data[at + 4] = (others.len() * 3) as u8;
                    at += 5;
                    for o in &others {
                        r.data[at] = *o as u8;
                        r.data[at + 1] = (*o >> 8) as u8;
                        r.data[at + 2] = (*o >> 16) as u8;
                        at += 3;
                    }
                    if rng.below(5) != 0 {
                        r.data[at..at + 4].copy_from_slice(b"STOP");
                        r.data[at + 4] = 0;
                    }
                }
                for _ in 0..8 {
                    fold(&mut h, round);
                    match rng.below(5) {
                        0 | 1 => {
                            let size = sizes[rng.below(sizes.len() as u64) as usize];
                            let fl = [
                                rng.below(2) == 0,
                                rng.below(2) == 0,
                                rng.below(2) == 0,
                                rng.below(2) == 0,
                            ];
                            let got = r.get_pc_freespace(size, fl[0], fl[1], fl[2], fl[3], fsbyte);
                            fold(&mut h, got.map_or(1 << 40, |v| v as u64));
                        }
                        2 => {
                            let (pc, n) = blocks
                                .get(rng.below(blocks.len() as u64 + 1) as usize)
                                .copied()
                                .unwrap_or((0x9_0000, 1));
                            let snes = r
                                .mapper
                                .to_snes((pc + 8 + rng.below(n as u64 + 0x400) as usize) as i64);
                            fold(&mut h, snes.unwrap_or(-1) as u64);
                            if let Some(s) = snes {
                                fold(&mut h, r.rats_start(s).unwrap_or(-1) as u64);
                                if rng.below(2) == 0 {
                                    r.remove_rats(s, [0u8, 0xFF][rng.below(2) as usize]);
                                } else {
                                    r.resize_rats(s, rng.below(0x3000) as usize);
                                }
                            }
                        }
                        3 => {
                            let at = 0x8000 + rng.below(0x8000) as i64;
                            fold(&mut h, r.rats_start(at).unwrap_or(-1) as u64);
                        }
                        _ => {
                            let size = sizes[rng.below(sizes.len() as u64) as usize];
                            let got = r.get_snes_freespace(
                                size,
                                rng.below(2) == 0,
                                rng.below(2) == 0,
                                rng.below(2) == 0,
                                fsbyte,
                            );
                            fold(&mut h, got.unwrap_or(-1) as u64);
                        }
                    }
                }
                fold(&mut h, r.data.len() as u64);
                for (i, b) in r.data.iter().enumerate().step_by(3) {
                    if *b != fsbyte {
                        fold(&mut h, (i as u64) << 8 | u64::from(*b));
                    }
                }
            }
        }
        assert_eq!(h, 13_630_450_624_433_947_110, "sweep hash");
    }
}
