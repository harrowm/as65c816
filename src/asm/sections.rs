//! The pass's side of banks, slots and sections (WLA-DX's dialect). A pass lays code out where the
//! *previous* pass's placement put each section (a guess, the first time), and measures how big
//! each one came out; [`SectionState::plan`] then asks the placer for new places, and the passes
//! go round until the places stop changing, as they do for instructions that grow.
//!
//! Code outside any section (after `.BANK` and `.ORG`) is a nameless section forced to that place,
//! so that free sections keep clear of it.

use std::rc::Rc;

use super::{Loc, Pass};
use crate::lower::{SectionDecl, SectionItem};
use crate::placement::{self, Kind, MemoryMap, PlaceError, Placed};

/// One section found in the program, with the size it came out at.
struct Found {
    section: placement::Section,
    ram: bool,
}

pub(super) struct SectionState {
    /// The slot the open section is in: its start and size.
    span: (i64, i64),
    map: Option<MemoryMap>,
    bank: u32,
    slot: u32,
    base: u32,
    /// Where code outside sections goes on from, as an offset in the bank. It carries over from
    /// one `.BANK` to the next (the real assembler does not start the new bank at 0).
    org: u32,
    /// `BASE` given to a section: the base to go back to when it ends.
    saved_base: Option<u32>,
    /// Where the last pass put each section, in the order they appear.
    placed: Rc<Vec<Placed>>,
    found: Vec<Found>,
    /// The section being filled (an index into `found`), and the address it started at.
    open: Option<(usize, i64)>,
    /// Is the section being filled a `.RAMSECTION`?
    ram: bool,
    /// Where the code outside sections had got to when a section that is not placed by hand began
    /// (bank, slot, offset): it goes on after the section's bytes, which the real assembler counts
    /// as if they were in the code outside sections too.
    free_resume: Option<(u32, u32, i64)>,
    /// `RETURNORG` was asked for: where the code outside sections goes on from (bank, slot, offset).
    returning: Option<(u32, u32, i64)>,
    /// The RAM section that is open was not asked to return (`RETURNORG`): when it ends, the code
    /// outside sections goes on after the bytes it reserved.
    ram_advances: bool,
    /// The ROM image: every bank, in order.
    rom: Vec<u8>,
    /// Bytes to put in the finished ROM (file offset, byte), and where to put the checksum.
    patches: Vec<(usize, u8)>,
    checksum_at: Option<usize>,
    /// Code with nowhere to go has been reported.
    reported: bool,
}

impl SectionState {
    /// Where the slot the code is in starts and how long it is (a slot with no map: all of 64K).
    pub(super) fn slot_span(&self) -> (i64, i64) {
        self.span
    }

    /// The slot the code is in, and the base (`.BASE`) the bank number gets added to.
    pub(super) fn slot_and_base(&self) -> (u32, u32) {
        // (A section may be in a slot of its own.)
        let slot = match self.open {
            Some((i, _)) if self.in_section() => self.found[i].section.slot,
            _ => self.slot,
        };
        (slot, self.base)
    }

    /// The alignment of the open section (`ALIGN n`), 1 outside one.
    pub(super) fn section_alignment(&self) -> i64 {
        match self.open {
            Some((i, _)) if self.in_section() => i64::from(self.found[i].section.align.max(1)),
            _ => 1,
        }
    }

    pub(super) fn new(placed: Rc<Vec<Placed>>) -> Self {
        SectionState {
            span: (0, 0x10000),
            map: None,
            bank: 0,
            slot: 0,
            base: 0,
            saved_base: None,
            free_resume: None,
            org: 0,
            placed,
            found: Vec::new(),
            open: None,
            ram: false,
            returning: None,
            ram_advances: false,
            rom: Vec::new(),
            patches: Vec::new(),
            checksum_at: None,
            reported: false,
        }
    }

    /// Is there a memory map (so that bytes go by bank and section)?
    pub(super) fn active(&self) -> bool {
        self.map.is_some()
    }

    /// Is a named section open (rather than just code after `.ORG`)?
    fn in_section(&self) -> bool {
        self.open
            .is_some_and(|(i, _)| !self.found[i].section.name.is_empty())
    }

    /// The places for the sections found by this pass. ROM sections go in the ROM banks; RAM ones
    /// in banks of their own, each as big as the biggest slot.
    pub(super) fn plan(&self) -> Result<Vec<Placed>, Vec<PlaceError>> {
        let Some(map) = &self.map else {
            return Ok(Vec::new());
        };
        let all = 0..self.found.len();
        let rom: Vec<usize> = all.clone().filter(|&i| !self.found[i].ram).collect();
        let ram: Vec<usize> = all.filter(|&i| self.found[i].ram).collect();
        let mut out = vec![None; self.found.len()];
        let mut errors = Vec::new();
        // Each (bank, slot) of RAM is a place of its own: they are numbered `bank * 64 + slot`.
        let key = |f: &Found| f.section.bank * 64 + f.section.slot;
        let ram_banks = ram
            .iter()
            .map(|&i| key(&self.found[i]) as usize + 1)
            .max()
            .unwrap_or(0);
        let ram_map = MemoryMap {
            slots: map.slots.clone(),
            default_slot: map.default_slot,
            bank_sizes: vec![map.slots.iter().map(|s| s.size).max().unwrap_or(0); ram_banks],
        };
        for (which, using, is_ram) in [(&rom, map, false), (&ram, &ram_map, true)] {
            let sections: Vec<placement::Section> = which
                .iter()
                .map(|&i| {
                    let mut section = self.found[i].section.clone();
                    if is_ram {
                        section.bank = key(&self.found[i]);
                    }
                    section
                })
                .collect();
            match placement::place(using, &sections) {
                Ok(placed) => {
                    for (&i, mut p) in which.iter().zip(placed) {
                        if is_ram {
                            p.bank /= 64;
                        }
                        out[i] = Some(p);
                    }
                }
                Err(e) => errors.extend(e),
            }
        }
        if errors.is_empty() {
            Ok(out.into_iter().flatten().collect())
        } else {
            Err(errors)
        }
    }

    /// The finished ROM, padded to the size the memory map gives.
    pub(super) fn take_rom(&mut self) -> Vec<u8> {
        let total: u64 = self
            .map
            .as_ref()
            .map_or(0, |m| m.bank_sizes.iter().map(|&s| u64::from(s)).sum());
        let mut rom = std::mem::take(&mut self.rom);
        rom.resize(total as usize, 0);
        for &(at, byte) in &self.patches {
            if at < rom.len() {
                rom[at] = byte;
            }
        }
        if let Some(at) = self.checksum_at
            && at + 4 <= rom.len()
        {
            let sum = snes_checksum(&rom, at);
            rom[at..at + 2].copy_from_slice(&(sum ^ 0xFFFF).to_le_bytes());
            rom[at + 2..at + 4].copy_from_slice(&sum.to_le_bytes());
        }
        rom
    }
}

/// The SNES checksum of a ROM whose complement and checksum fields are at `at` (they count as
/// `$FFFF` and `$0000`). A size that is not a power of two sums the first power of two once and
/// the rest as many times as it takes to fill the next one (the mirroring the console does).
fn snes_checksum(rom: &[u8], at: usize) -> u16 {
    let mut image = rom.to_vec();
    image[at..at + 2].copy_from_slice(&[0xFF, 0xFF]);
    image[at + 2..at + 4].copy_from_slice(&[0, 0]);
    let sum = |bytes: &[u8]| bytes.iter().map(|&b| u32::from(b)).sum::<u32>();
    let size = image.len();
    if size == 0 {
        return 0;
    }
    let whole = size.next_power_of_two();
    let main = if whole == size { size } else { whole / 2 };
    let rest = size - main;
    let mut total = sum(&image[..main]);
    if let Some(times) = main.checked_div(rest) {
        total += sum(&image[main..]) * times as u32;
    }
    (total & 0xFFFF) as u16
}

impl Pass<'_> {
    /// Put the program counter where `bank`, `slot` and `org` are, and the file offset behind it.
    fn go_to(&mut self, bank: u32, slot: u32, org: i64) {
        let Some(map) = &self.sec.map else { return };
        let start = map.slot(slot).map_or(0, |s| i64::from(s.start));
        let address = ((i64::from(self.sec.base) + i64::from(bank)) << 16) | (start + org);
        let file = map.rom_offset(bank, org as u32).map_or(0, |o| o as i64);
        let span = map
            .slot(slot)
            .map_or((0, 0x10000), |s| (i64::from(s.start), i64::from(s.size)));
        self.sec.span = span;
        self.pc = address;
        self.shift = address - file;
        self.region_start = address;
    }

    /// Close the section (or the stretch of code outside one) that is open, recording its size.
    fn close_section(&mut self) {
        if let Some((index, start)) = self.sec.open.take() {
            let size = (self.pc - start).max(0);
            self.sec.found[index].section.size = size as u32;
            if self.sec.found[index].section.name.is_empty() {
                self.sec.org = self.sec.found[index].section.org + size as u32;
            }
        }
    }

    /// Open a section and start laying out where it is placed.
    fn open_section(&mut self, section: placement::Section, ram: bool) {
        let index = self.sec.found.len();
        let (bank, slot, org) = match self.sec.placed.get(index) {
            Some(p) => (p.bank, p.slot, i64::from(p.org)),
            None => (section.bank, section.slot, i64::from(section.org)),
        };
        self.sec.found.push(Found { section, ram });
        self.sec.ram = ram;
        self.go_to(bank, slot, org);
        self.sec.open = Some((index, self.pc));
    }

    /// Start code outside a section, forced to this place.
    fn open_loose(&mut self, bank: u32, slot: u32, org: u32) {
        let mut section = placement::Section::new("", 0, Kind::Force);
        section.bank = bank;
        section.slot = slot;
        section.org = org;
        self.open_section(section, false);
    }

    pub(super) fn section_item(&mut self, item: &SectionItem, loc: Loc) {
        match item {
            SectionItem::Map(map) => {
                // (Another object file of the program begins again: bank 0, offset 0.)
                self.close_section();
                (self.sec.bank, self.sec.org, self.sec.base) = (0, 0, 0);
                self.sec.slot = map.default_slot;
                self.sec.map = Some(map.clone());
                if self.profile.placement.loose_code_is_free {
                    // Code before any `.BANK` is at the start of the default slot.
                    self.open_loose(0, map.default_slot, 0);
                }
            }
            _ if self.sec.map.is_none() => self.error(
                "E0023",
                "a memory map (`.MEMORYMAP`) must come before banks and sections",
                loc,
            ),
            SectionItem::Patch { offset, bytes } => {
                for (i, expr) in bytes.iter().enumerate() {
                    if let Some((value, _)) = self.eval(expr, loc)
                        && self.last
                    {
                        self.sec.patches.push((*offset as usize + i, value as u8));
                    }
                }
            }
            SectionItem::Checksum { offset } => self.sec.checksum_at = Some(*offset as usize),
            SectionItem::Base(base) => {
                // The code being written is at the new base from here: its address moves, the
                // place in the ROM does not.
                let delta = (i64::from(*base) - i64::from(self.sec.base)) << 16;
                self.sec.base = *base;
                if let Some((_, start)) = self.sec.open.as_mut() {
                    *start += delta;
                    self.pc += delta;
                    self.shift += delta;
                    self.region_start += delta;
                }
            }
            SectionItem::Slot(slot) => self.sec.slot = *slot,
            SectionItem::Bank { .. } | SectionItem::Org { .. } if self.sec.in_section() => {
                self.error(
                    "E0023",
                    "`.BANK` and `.ORG` are not allowed inside a section",
                    loc,
                );
            }
            SectionItem::Bank { bank, slot } => {
                self.close_section();
                self.sec.bank = *bank;
                if let Some(slot) = slot {
                    self.sec.slot = *slot;
                }
                // Code that follows without an `.ORG` goes on from the offset it had reached.
                self.open_loose(self.sec.bank, self.sec.slot, self.sec.org);
            }
            SectionItem::Org { org, is_address } => {
                let Some((value, _)) = self.eval(org, loc) else {
                    return;
                };
                self.close_section();
                let Some(slot) = self.sec.map.as_ref().and_then(|m| m.slot(self.sec.slot)) else {
                    self.error(
                        "E0023",
                        format!("slot {} does not exist", self.sec.slot),
                        loc,
                    );
                    return;
                };
                let offset = if *is_address {
                    value - i64::from(slot.start)
                } else {
                    value
                };
                if offset < 0 {
                    self.error("E0012", format!("`.ORG` {value} is before the slot"), loc);
                    return;
                }
                self.open_loose(self.sec.bank, self.sec.slot, offset as u32);
            }
            SectionItem::Begin(decl) => self.begin_section(decl, loc),
            SectionItem::End => {
                if !self.sec.in_section() {
                    self.error("E0023", "`.ENDS` without a `.SECTION`", loc);
                    return;
                }
                let index = self.sec.open.map(|(i, _)| i);
                self.close_section();
                if let Some(base) = self.sec.saved_base.take() {
                    self.sec.base = base;
                }
                if let Some((bank, slot, org)) = self.sec.returning.take() {
                    // (The real assembler counts the bytes a RAM section reserves as if they were
                    // in the ROM: the code that follows goes on after them.)
                    let skipped = index
                        .filter(|&i| self.sec.found[i].ram && self.sec.ram_advances)
                        .map_or(0, |i| i64::from(self.sec.found[i].section.size));
                    self.sec.bank = bank;
                    self.sec.slot = slot;
                    self.open_loose(bank, slot, (org + skipped) as u32);
                } else if let Some(i) = index.filter(|&i| {
                    matches!(
                        self.sec.found[i].section.kind,
                        Kind::Force | Kind::Overwrite
                    ) && !self.sec.found[i].ram
                }) {
                    // A section placed by hand, closed with no `RETURNORG`: the code outside
                    // sections goes on where it ended.
                    let (bank, slot, org) = match self.sec.placed.get(i) {
                        Some(p) => (p.bank, p.slot, p.org),
                        None => {
                            let f = &self.sec.found[i].section;
                            (f.bank, f.slot, f.org)
                        }
                    };
                    let end = org + self.sec.found[i].section.size;
                    self.sec.bank = bank;
                    self.open_loose(bank, slot, end);
                } else if let (true, Some((bank, slot, org)), Some(i)) = (
                    self.profile.placement.loose_code_is_free,
                    self.sec.free_resume.take(),
                    index,
                ) {
                    // A section the linker places: the code after it is where the code outside
                    // sections had got to, plus the bytes of the section.
                    let size = i64::from(self.sec.found[i].section.size);
                    self.sec.bank = bank;
                    self.open_loose(bank, slot, (org + size) as u32);
                }
            }
        }
    }

    fn begin_section(&mut self, decl: &SectionDecl, loc: Loc) {
        if self.sec.in_section() {
            self.error("E0023", "sections cannot be nested", loc);
            return;
        }
        // Where the code outside sections has got to, for RETURNORG.
        let resume = self.sec.open.map(|(i, start)| {
            let f = &self.sec.found[i].section;
            (f.bank, f.slot, i64::from(f.org) + (self.pc - start))
        });
        self.close_section();
        // A FORCE section with no ORG starts where the code outside sections had got to.
        let here = resume.map_or(i64::from(self.sec.org), |r| r.2);
        let bank = decl.bank.unwrap_or(self.sec.bank);
        let slot = decl.slot.unwrap_or(self.sec.slot);
        let Some(slot_info) = self.sec.map.as_ref().and_then(|m| m.slot(slot)) else {
            self.error("E0023", format!("slot {slot} does not exist"), loc);
            return;
        };
        let mut section = placement::Section::new(&decl.name, 0, decl.kind.clone());
        section.bank = bank;
        section.slot = slot;
        section.align = decl.align;
        section.offset = decl.offset;
        section.priority = decl.priority;
        section.follows.clone_from(&decl.follows);
        if decl.org.is_none() && matches!(decl.kind, Kind::Force | Kind::Overwrite) {
            section.org = here.max(0) as u32;
        }
        if let Some(org) = &decl.org {
            let Some((value, _)) = self.eval(org, loc) else {
                return;
            };
            let offset = if decl.org_is_address {
                value - i64::from(slot_info.start)
            } else {
                value
            };
            if offset < 0 {
                self.error(
                    "E0012",
                    format!("section \"{}\" starts before its slot", decl.name),
                    loc,
                );
                return;
            }
            section.org = offset as u32;
        }
        self.sec.free_resume =
            resume.filter(|_| !decl.ram && !matches!(decl.kind, Kind::Force | Kind::Overwrite));
        self.sec.ram_advances = decl.ram && !decl.return_org;
        // (A RAM section never moves the place in the ROM, whatever RETURNORG says.)
        self.sec.returning = if decl.return_org || decl.ram {
            resume
        } else {
            None
        };
        // A `.BASE` inside the section lasts until its `.ENDS`.
        self.sec.saved_base = Some(self.sec.base);
        if let Some(base) = decl.base {
            self.sec.base = base;
        }
        self.open_section(section, decl.ram);
    }

    /// Put bytes where the section (or the code outside any) is, in the ROM.
    pub(super) fn emit_banked(&mut self, bytes: &[u8], loc: Loc) {
        let advance = bytes.len() as i64;
        if self.sec.open.is_none() {
            if !self.sec.reported && self.last {
                self.sec.reported = true;
                self.error(
                    "E0023",
                    "code outside a section needs a `.BANK` and `.ORG` (or a `.SECTION`) first",
                    loc,
                );
            }
        } else if !self.sec.ram && self.last {
            let file = self.pc - self.shift;
            if self.past_bank(file, advance) {
                self.error(
                    "E0018",
                    format!("the code at ${:06X} goes past the end of its bank", self.pc),
                    loc,
                );
            } else {
                let at = file as usize;
                if self.sec.rom.len() < at + bytes.len() {
                    self.sec.rom.resize(at + bytes.len(), 0);
                }
                self.sec.rom[at..at + bytes.len()].copy_from_slice(bytes);
            }
        }
        if self.last && !bytes.is_empty() && !self.sec.ram {
            let address = u32::try_from(self.pc).unwrap_or(u32::MAX);
            self.listing.push(super::ListEntry {
                loc,
                address,
                bytes: bytes.to_vec(),
                cycles: self.pending_cycles.take(),
            });
        }
        self.pc += advance;
    }

    /// Would `len` bytes at this file offset not fit in the bank it is in?
    fn past_bank(&self, file: i64, len: i64) -> bool {
        let Some(map) = &self.sec.map else {
            return true;
        };
        match u64::try_from(file).ok().and_then(|f| map.bank_of(f)) {
            Some((bank, _)) => {
                let end =
                    map.bank_start(bank).unwrap_or(0) + u64::from(map.bank_sizes[bank as usize]);
                file + len > end as i64
            }
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diag::{Diagnostics, FileId};
    use crate::expr::Expr;
    use crate::lower::{Item, Lowered, Stmt};
    use crate::placement::MemoryMap;

    fn loc() -> Loc {
        Loc {
            file: FileId(0),
            range: Default::default(),
        }
    }

    fn num(n: i64) -> Expr {
        Expr::Num {
            value: n,
            digits: None,
        }
    }

    fn decl(name: &str, kind: Kind) -> SectionDecl {
        SectionDecl {
            name: name.to_string(),
            kind,
            bank: None,
            slot: None,
            org: None,
            org_is_address: false,
            base: None,
            align: 0,
            offset: 0,
            priority: 0,
            follows: None,
            ram: false,
            return_org: false,
        }
    }

    fn items(list: Vec<Item>) -> Vec<Stmt> {
        list.into_iter()
            .map(|item| Stmt { loc: loc(), item })
            .collect()
    }

    type Built = (Vec<u8>, std::collections::BTreeMap<String, i64>);

    /// Assemble a hand-built program; the ROM, or the messages.
    fn run(list: Vec<Item>) -> Result<Built, Vec<String>> {
        let lowered = Lowered {
            files: Vec::new(),
            stmts: items(list),
            errors: 0,
        };
        let mut sink = Diagnostics::new();
        let (assembly, _) =
            super::super::lay_out("t", lowered, &mut sink, &super::super::Options::default());
        let messages: Vec<String> = sink.into_vec().into_iter().map(|d| d.message).collect();
        if assembly.errors > 0 {
            return Err(messages);
        }
        Ok((assembly.rom.expect("a rom"), assembly.symbols))
    }

    fn map() -> Item {
        Item::Section(SectionItem::Map(MemoryMap::uniform(2, 0x100, 0x8000)))
    }

    fn sec(i: SectionItem) -> Item {
        Item::Section(i)
    }

    #[test]
    fn force_and_free_sections_land_where_the_placer_puts_them() {
        let mut a = decl("A", Kind::Force);
        a.org = Some(num(0x10));
        let rom = run(vec![
            map(),
            sec(SectionItem::Begin(a)),
            Item::Bytes(vec![1, 1]),
            sec(SectionItem::End),
            sec(SectionItem::Begin(decl("B", Kind::Free))),
            Item::Label("start".into()),
            Item::Bytes(vec![2; 0x12]),
            sec(SectionItem::End),
        ])
        .unwrap();
        let (bytes, symbols) = rom;
        assert_eq!(bytes.len(), 0x200);
        assert_eq!(&bytes[..4], &[0, 0, 0, 0]);
        assert_eq!(&bytes[0x10..0x12], &[1, 1]);
        // B (18 bytes) cannot fit before A at $10, so it goes after it.
        assert_eq!(&bytes[0x12..0x24], &[2; 0x12]);
        assert_eq!(symbols["start"], 0x8012);
    }

    #[test]
    fn code_after_bank_and_org_is_forced_and_the_bank_shows_in_the_address() {
        let (bytes, symbols) = run(vec![
            map(),
            sec(SectionItem::Bank {
                bank: 1,
                slot: None,
            }),
            sec(SectionItem::Org {
                org: num(0x20),
                is_address: false,
            }),
            Item::Label("here".into()),
            Item::Bytes(vec![9]),
            sec(SectionItem::Org {
                org: num(0x8040),
                is_address: true,
            }),
            Item::Label("there".into()),
            Item::Bytes(vec![8]),
        ])
        .unwrap();
        assert_eq!(bytes[0x100 + 0x20], 9);
        assert_eq!(bytes[0x100 + 0x40], 8);
        assert_eq!(symbols["here"], 0x01_8020);
        assert_eq!(symbols["there"], 0x01_8040);
    }

    #[test]
    fn base_adds_to_the_bank_byte_and_returnorg_goes_back() {
        let mut ret = decl("R", Kind::Free);
        ret.return_org = true;
        let (bytes, symbols) = run(vec![
            map(),
            sec(SectionItem::Base(0x80)),
            sec(SectionItem::Bank {
                bank: 1,
                slot: None,
            }),
            sec(SectionItem::Org {
                org: num(0x10),
                is_address: false,
            }),
            Item::Bytes(vec![1]),
            sec(SectionItem::Begin(ret)),
            Item::Label("r".into()),
            Item::Bytes(vec![7]),
            sec(SectionItem::End),
            Item::Bytes(vec![2]),
        ])
        .unwrap();
        // Code goes on after the 1 at $10; the free section took the lowest room in bank 1 ($0).
        assert_eq!(&bytes[0x110..0x112], &[1, 2]);
        assert_eq!(bytes[0x100], 7);
        assert_eq!(symbols["r"], 0x81_8000);
    }

    #[test]
    fn ram_sections_have_addresses_and_no_bytes() {
        let mut ram = decl("vars", Kind::Free);
        ram.ram = true;
        let (bytes, symbols) = run(vec![
            map(),
            sec(SectionItem::Begin(ram)),
            Item::Label("v".into()),
            Item::Bytes(vec![0xAA; 4]),
            Item::Label("w".into()),
            sec(SectionItem::End),
        ])
        .unwrap();
        assert!(bytes.iter().all(|&b| b == 0));
        assert_eq!(symbols["w"] - symbols["v"], 4);
    }

    #[test]
    fn mistakes_are_reported() {
        let err = |list| run(list).unwrap_err().join("|");
        assert!(
            err(vec![sec(SectionItem::Bank {
                bank: 0,
                slot: None
            })])
            .contains("memory map")
        );
        assert!(err(vec![map(), Item::Bytes(vec![1])]).contains("outside a section"));
        assert!(err(vec![map(), sec(SectionItem::End)]).contains("`.ENDS`"));
        assert!(
            err(vec![
                map(),
                sec(SectionItem::Begin(decl("A", Kind::Free))),
                sec(SectionItem::Begin(decl("B", Kind::Free))),
            ])
            .contains("nested")
        );
        let mut a = decl("A", Kind::Force);
        a.org = Some(num(0));
        let mut b = decl("B", Kind::Force);
        b.org = Some(num(2));
        assert!(
            err(vec![
                map(),
                sec(SectionItem::Begin(a)),
                Item::Bytes(vec![1; 4]),
                sec(SectionItem::End),
                sec(SectionItem::Begin(b)),
                Item::Bytes(vec![1]),
                sec(SectionItem::End),
            ])
            .contains("overlap")
        );
        let mut big = decl("Big", Kind::Force);
        big.org = Some(num(0xFE));
        assert!(
            err(vec![
                map(),
                sec(SectionItem::Begin(big)),
                Item::Bytes(vec![1; 4]),
                sec(SectionItem::End),
            ])
            .contains("does not fit")
        );
    }
}
