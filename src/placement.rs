//! Where sections go in a banked memory: a memory map (slots and ROM banks) and a packer that gives
//! each section a bank and an offset from its kind. This is WLA-DX's model: a `FORCE` section is at
//! an exact place, a `FREE` one goes wherever there is room in its bank, a `SEMIFREE` one wherever
//! there is room from a given offset on, a `SUPERFREE` one in the first bank that has room.
//!
//! It knows nothing of syntax or of bytes: sections in (name, size, kind, constraints), places out.
//! (The values below were taken from the real `wla-65816`/`wlalink` v10.8.)

use std::fmt;

/// A window of the CPU's address space that a ROM bank is mapped into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub id: u32,
    /// The CPU address it starts at.
    pub start: u32,
    pub size: u32,
}

/// The slots, and the size of each ROM bank.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryMap {
    pub slots: Vec<Slot>,
    pub default_slot: u32,
    /// The size of ROM bank `n` is `bank_sizes[n]`.
    pub bank_sizes: Vec<u32>,
}

impl MemoryMap {
    /// A map of `banks` banks of `size` bytes, all seen through one slot at `start`.
    pub fn uniform(banks: usize, size: u32, start: u32) -> Self {
        MemoryMap {
            slots: vec![Slot { id: 0, start, size }],
            default_slot: 0,
            bank_sizes: vec![size; banks],
        }
    }

    pub fn slot(&self, id: u32) -> Option<Slot> {
        self.slots.iter().find(|s| s.id == id).copied()
    }

    /// Where the bank starts in the ROM file.
    pub fn bank_start(&self, bank: u32) -> Option<u64> {
        let bank = bank as usize;
        (bank < self.bank_sizes.len())
            .then(|| self.bank_sizes[..bank].iter().map(|&s| u64::from(s)).sum())
    }

    /// The ROM file offset of an offset within a bank.
    pub fn rom_offset(&self, bank: u32, offset: u32) -> Option<u64> {
        Some(self.bank_start(bank)? + u64::from(offset))
    }

    /// The bank a file offset is in, and the offset in it.
    pub fn bank_of(&self, rom_offset: u64) -> Option<(u32, u32)> {
        let mut start = 0u64;
        for (bank, &size) in self.bank_sizes.iter().enumerate() {
            if rom_offset < start + u64::from(size) {
                return Some((bank as u32, (rom_offset - start) as u32));
            }
            start += u64::from(size);
        }
        None
    }
}

/// How a section is placed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// At exactly `bank`, `org`. Two of these may not overlap.
    Force,
    /// Anywhere in its bank that has room.
    Free,
    /// Anywhere in its bank from `org` on.
    SemiFree,
    /// Anywhere in its bank, and ending by `org`.
    SemiSubFree,
    /// In the first bank (of the slot's size) that has room.
    SuperFree,
    /// In the first of these banks that has room.
    SemiSuperFree(Vec<u32>),
    /// At exactly `bank`, `org`, over whatever is there.
    Overwrite,
}

/// A section to place.
#[derive(Clone, Debug)]
pub struct Section {
    pub name: String,
    pub size: u32,
    pub kind: Kind,
    pub bank: u32,
    pub slot: u32,
    /// The offset in the bank: where a `Force` or `Overwrite` section is, where a `SemiFree` one
    /// starts looking, where a `SemiSubFree` one must end by.
    pub org: u32,
    /// The offset of the section in its bank must be a multiple of this (0 and 1 mean no
    /// alignment; the real `wlalink` aligns the offset, not the CPU address)...
    pub align: u32,
    /// ... plus this.
    pub offset: u32,
    /// Higher goes first.
    pub priority: i32,
    /// `AFTER` / `APPENDTO`: the name of a section this one follows: it is put right after it, in
    /// its bank, whatever bank and offset it asks for.
    pub follows: Option<String>,
}

impl Section {
    pub fn new(name: &str, size: u32, kind: Kind) -> Self {
        Section {
            name: name.to_string(),
            size,
            kind,
            bank: 0,
            slot: 0,
            org: 0,
            align: 0,
            offset: 0,
            priority: 0,
            follows: None,
        }
    }
}

/// Where a section went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    pub bank: u32,
    pub slot: u32,
    /// The offset in the bank.
    pub org: u32,
    /// The CPU address.
    pub address: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaceError {
    NoRoom(String),
    Overlap(String, String),
    NoSuchBank(String, u32),
    NoSuchSlot(String, u32),
    /// A section follows one that does not exist (the names: the section, the one it follows).
    NoSuchSection(String, String),
    TooBig(String),
}

impl fmt::Display for PlaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlaceError::NoRoom(n) => write!(f, "there is no room for section \"{n}\""),
            PlaceError::Overlap(a, b) => write!(f, "sections \"{a}\" and \"{b}\" overlap"),
            PlaceError::NoSuchBank(n, b) => {
                write!(f, "section \"{n}\" is in bank {b}, which does not exist")
            }
            PlaceError::NoSuchSlot(n, s) => {
                write!(f, "section \"{n}\" is in slot {s}, which does not exist")
            }
            PlaceError::NoSuchSection(n, t) => {
                write!(f, "section \"{n}\" follows \"{t}\", which does not exist")
            }
            PlaceError::TooBig(n) => write!(f, "section \"{n}\" does not fit in its bank"),
        }
    }
}

/// The space taken in each bank: (start, end exclusive, section index).
struct Used(Vec<Vec<(u32, u32, usize)>>);

/// What a search for room asks for.
struct Want {
    size: u32,
    /// The lowest start, and the end the section must be within.
    from: u32,
    limit: u32,
    align: u32,
    offset: u32,
}

impl Used {
    /// The lowest start, at or after `want.from` and with the section ending by `want.limit`,
    /// where `want.size` bytes are free and the offset satisfies the alignment.
    fn find(&self, bank: usize, want: &Want) -> Option<u32> {
        let mut start = want.from;
        loop {
            if want.align > 1 {
                start = if start <= want.offset {
                    want.offset
                } else {
                    (start - want.offset).div_ceil(want.align) * want.align + want.offset
                };
            }
            let end = start.checked_add(want.size)?;
            if end > want.limit {
                return None;
            }
            match self.0[bank]
                .iter()
                .filter(|(s, e, _)| s < e && *s < end && start < *e)
                .map(|(_, e, _)| *e)
                .max()
            {
                None => return Some(start),
                Some(after) => start = after,
            }
        }
    }
}

/// Put each section that follows another (`AFTER`, `APPENDTO`) right after it, in its bank, once
/// the one it follows is placed; and the ones that follow those.
fn place_followers(
    map: &MemoryMap,
    sections: &[Section],
    placed: &mut [Option<Placed>],
    used: &mut Used,
    errors: &mut Vec<PlaceError>,
) {
    loop {
        let mut progress = false;
        for (i, s) in sections.iter().enumerate() {
            let Some(target) = &s.follows else { continue };
            if placed[i].is_some() {
                continue;
            }
            let Some(t) = sections
                .iter()
                .position(|o| o.name == *target && o.follows.as_ref() != Some(&s.name))
            else {
                if !errors
                    .iter()
                    .any(|e| matches!(e, PlaceError::NoSuchSection(n, _) if *n == s.name))
                {
                    errors.push(PlaceError::NoSuchSection(s.name.clone(), target.clone()));
                }
                placed[i] = Some(Placed {
                    bank: 0,
                    slot: 0,
                    org: 0,
                    address: 0,
                });
                continue;
            };
            let Some(tp) = placed[t] else { continue };
            progress = true;
            // (`AFTER "x" OFFSET n` leaves n bytes between the two.)
            let org = tp.org + sections[t].size + if s.align == 0 { s.offset } else { 0 };
            let slot_start = map.slot(tp.slot).map_or(0, |sl| sl.start);
            let bank_size = map.bank_sizes[tp.bank as usize];
            let want = Want {
                size: s.size,
                from: org,
                limit: org + s.size,
                align: 0,
                offset: 0,
            };
            if org + s.size > bank_size {
                errors.push(PlaceError::TooBig(s.name.clone()));
            } else if used.find(tp.bank as usize, &want) != Some(org) {
                errors.push(PlaceError::NoRoom(s.name.clone()));
            } else {
                used.0[tp.bank as usize].push((org, org + s.size, i));
            }
            placed[i] = Some(Placed {
                bank: tp.bank,
                slot: tp.slot,
                org,
                address: slot_start + org,
            });
        }
        if !progress {
            break;
        }
    }
}

/// Place every section. Fixed ones (`Force`, `Overwrite`) first; the rest by priority (higher
/// first), then size (bigger first), then the order given, each at the lowest place that has room.
pub fn place(map: &MemoryMap, sections: &[Section]) -> Result<Vec<Placed>, Vec<PlaceError>> {
    let mut errors = Vec::new();
    let mut used = Used(vec![Vec::new(); map.bank_sizes.len()]);
    let mut placed: Vec<Option<Placed>> = vec![None; sections.len()];

    let check = |s: &Section, errors: &mut Vec<PlaceError>| -> Option<(Slot, u32)> {
        let Some(slot) = map.slot(s.slot) else {
            errors.push(PlaceError::NoSuchSlot(s.name.clone(), s.slot));
            return None;
        };
        let Some(&bank_size) = map.bank_sizes.get(s.bank as usize) else {
            errors.push(PlaceError::NoSuchBank(s.name.clone(), s.bank));
            return None;
        };
        Some((slot, bank_size))
    };

    // Fixed places.
    for (i, s) in sections.iter().enumerate() {
        if !matches!(s.kind, Kind::Force | Kind::Overwrite) || s.follows.is_some() {
            continue;
        }
        let Some((slot, bank_size)) = check(s, &mut errors) else {
            continue;
        };
        let end = u64::from(s.org) + u64::from(s.size);
        if end > u64::from(bank_size.min(slot.size.max(bank_size))) {
            errors.push(PlaceError::TooBig(s.name.clone()));
            continue;
        }
        if s.kind == Kind::Force && s.size > 0 {
            // (A section with no bytes takes no room, so it clashes with nothing.)
            let clash = used.0[s.bank as usize]
                .iter()
                .find(|(a, b, _)| a < b && *a < s.org + s.size && s.org < *b);
            if let Some(&(_, _, other)) = clash {
                errors.push(PlaceError::Overlap(
                    sections[other].name.clone(),
                    s.name.clone(),
                ));
                continue;
            }
        }
        used.0[s.bank as usize].push((s.org, s.org + s.size, i));
        placed[i] = Some(Placed {
            bank: s.bank,
            slot: s.slot,
            org: s.org,
            address: slot.start + s.org,
        });
    }

    place_followers(map, sections, &mut placed, &mut used, &mut errors);

    // The rest, in order.
    let mut order: Vec<usize> = (0..sections.len())
        .filter(|&i| {
            !matches!(sections[i].kind, Kind::Force | Kind::Overwrite)
                && sections[i].follows.is_none()
        })
        .collect();
    order.sort_by_key(|&i| {
        (
            std::cmp::Reverse(sections[i].priority),
            std::cmp::Reverse(sections[i].size),
            i,
        )
    });
    for i in order {
        let s = &sections[i];
        let Some(slot) = map.slot(s.slot) else {
            errors.push(PlaceError::NoSuchSlot(s.name.clone(), s.slot));
            continue;
        };
        let banks: Vec<u32> = match &s.kind {
            Kind::SuperFree => (0..map.bank_sizes.len() as u32)
                .filter(|&b| map.bank_sizes[b as usize] == slot.size)
                .collect(),
            Kind::SemiSuperFree(list) => list.clone(),
            _ => vec![s.bank],
        };
        let mut found = None;
        for bank in banks {
            let Some(&bank_size) = map.bank_sizes.get(bank as usize) else {
                errors.push(PlaceError::NoSuchBank(s.name.clone(), bank));
                continue;
            };
            let (from, limit) = match s.kind {
                Kind::SemiFree => (s.org, bank_size),
                Kind::SemiSubFree => (0, s.org.max(s.size).min(bank_size)),
                _ => (0, bank_size),
            };
            let limit = limit.min(slot.size.max(bank_size));
            let want = Want {
                size: s.size,
                from,
                limit,
                align: s.align,
                offset: s.offset,
            };
            if let Some(org) = used.find(bank as usize, &want) {
                found = Some((bank, org));
                break;
            }
        }
        match found {
            Some((bank, org)) => {
                used.0[bank as usize].push((org, org + s.size, i));
                placed[i] = Some(Placed {
                    bank,
                    slot: s.slot,
                    org,
                    address: slot.start + org,
                });
                place_followers(map, sections, &mut placed, &mut used, &mut errors);
            }
            None => {
                if !errors
                    .iter()
                    .any(|e| matches!(e, PlaceError::NoSuchBank(n, _) if *n == s.name))
                {
                    errors.push(PlaceError::NoRoom(s.name.clone()));
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(placed.into_iter().map(|p| p.expect("placed")).collect())
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> MemoryMap {
        MemoryMap::uniform(4, 0x8000, 0x8000)
    }

    fn sec(name: &str, size: u32, kind: Kind) -> Section {
        Section::new(name, size, kind)
    }

    fn at(placed: &[Placed], i: usize) -> (u32, u32) {
        (placed[i].bank, placed[i].org)
    }

    #[test]
    fn the_map_converts_between_banks_and_file_offsets() {
        let m = map();
        assert_eq!(m.bank_start(2), Some(0x10000));
        assert_eq!(m.rom_offset(1, 5), Some(0x8005));
        assert_eq!(m.bank_start(4), None);
        assert_eq!(m.bank_of(0x8005), Some((1, 5)));
        assert_eq!(m.bank_of(0x20000), None);
        let mixed = MemoryMap {
            bank_sizes: vec![0x6000, 0x2000, 0x2000],
            ..map()
        };
        assert_eq!(mixed.bank_of(0x6000), Some((1, 0)));
        assert_eq!(mixed.bank_of(0x9fff), Some((2, 0x1fff)));
    }

    #[test]
    fn force_is_exact_free_is_the_lowest_room_and_the_numbers_match_the_real_linker() {
        // The program from the survey: A forced at $10; B free (8 bytes); C semifree from $100;
        // D superfree (2 bytes). The real wlalink puts B at 0, D at 8, A at $10, C at $100.
        let mut a = sec("A", 4, Kind::Force);
        a.org = 0x10;
        let b = sec("B", 8, Kind::Free);
        let mut c = sec("C", 2, Kind::SemiFree);
        c.org = 0x100;
        let d = sec("D", 2, Kind::SuperFree);
        let placed = place(&map(), &[a, b, c, d]).unwrap();
        assert_eq!(at(&placed, 0), (0, 0x10));
        assert_eq!(at(&placed, 1), (0, 0));
        assert_eq!(at(&placed, 2), (0, 0x100));
        assert_eq!(at(&placed, 3), (0, 8));
        assert_eq!(placed[0].address, 0x8010);
    }

    #[test]
    fn free_sections_go_by_priority_then_size_and_skip_what_is_taken() {
        let mut a = sec("A", 4, Kind::Force);
        a.org = 0x10;
        let s1 = sec("S1", 2, Kind::Free);
        let s2 = sec("S2", 20, Kind::Free);
        let mut s3 = sec("S3", 3, Kind::Free);
        s3.priority = 5;
        let placed = place(&map(), &[a, s1, s2, s3]).unwrap();
        assert_eq!(at(&placed, 3), (0, 0)); // priority first: bytes 0-2
        assert_eq!(at(&placed, 2), (0, 0x14)); // too big for the gap before A: after it
        assert_eq!(at(&placed, 1), (0, 3)); // the small one fills the gap
    }

    #[test]
    fn alignment_with_an_offset_past_the_offset_goes_to_the_next_multiple() {
        let mut b = sec("B", 1, Kind::Free);
        b.align = 256;
        b.offset = 32;
        let filler = sec("F", 270, Kind::Free);
        let placed = place(&map(), &[b, filler]).unwrap();
        assert_eq!(at(&placed, 1), (0, 0));
        assert_eq!(at(&placed, 0), (0, 256 + 32));
    }

    #[test]
    fn alignment_with_an_offset_is_by_the_offset_in_the_bank() {
        let mut a = sec("A", 1, Kind::Free);
        a.align = 16;
        let mut b = sec("B", 1, Kind::Free);
        b.align = 256;
        b.offset = 32;
        let filler = sec("F", 5, Kind::Free);
        let placed = place(&map(), &[a, b, filler]).unwrap();
        // Biggest first: F at 0, then A at the next multiple of 16, then B at address $8020.
        assert_eq!(at(&placed, 2), (0, 0));
        assert_eq!(at(&placed, 0), (0, 16));
        assert_eq!(placed[1].org % 256, 32);
    }

    #[test]
    fn superfree_takes_the_first_bank_with_room_and_semisuperfree_follows_its_list() {
        let big = |n: &str| sec(n, 0x8000, Kind::SuperFree);
        let mut x = sec("X", 1, Kind::SemiSuperFree(vec![3, 2]));
        x.bank = 0;
        let v = sec("V", 1, Kind::SuperFree);
        let placed = place(&map(), &[big("Y"), big("Z"), big("W"), x, v]).unwrap();
        assert_eq!(at(&placed, 0), (0, 0));
        assert_eq!(at(&placed, 1), (1, 0));
        assert_eq!(at(&placed, 2), (2, 0));
        assert_eq!(at(&placed, 3), (3, 0)); // X: bank 3 is first in its list
        assert_eq!(at(&placed, 4), (3, 1)); // V: the first bank with room
    }

    #[test]
    fn semisubfree_ends_by_its_org_and_overwrite_ignores_what_is_there() {
        let mut fo = sec("FO", 3, Kind::Force);
        fo.bank = 1;
        let mut ov = sec("OV", 1, Kind::Overwrite);
        ov.bank = 1;
        ov.org = 1;
        let mut sub = sec("SUB", 3, Kind::SemiSubFree);
        sub.bank = 1;
        sub.org = 0x40;
        let placed = place(&map(), &[fo, ov, sub]).unwrap();
        assert_eq!(at(&placed, 2), (1, 3)); // after FO, ending by $40
        let mut tight = sec("T", 3, Kind::SemiSubFree);
        tight.bank = 1;
        tight.org = 4;
        let mut fo = sec("FO", 3, Kind::Force);
        fo.bank = 1;
        assert_eq!(
            place(&map(), &[fo, tight]),
            Err(vec![PlaceError::NoRoom("T".into())])
        );
    }

    #[test]
    fn a_section_that_follows_another_goes_right_after_it_in_its_bank() {
        let mut a = sec("A", 2, Kind::Force);
        a.bank = 1;
        let mut tail = sec("Tail", 1, Kind::Free);
        tail.follows = Some("A".into());
        tail.bank = 3; // ignored: it goes where A is
        let mut tip = sec("Tip", 1, Kind::Free);
        tip.follows = Some("Tail".into());
        let big = sec("Big", 0x7ff0, Kind::Free);
        let placed = place(&map(), &[big, a, tail, tip]).unwrap();
        assert_eq!(at(&placed, 2), (1, 2));
        assert_eq!(at(&placed, 3), (1, 3));
    }

    #[test]
    fn a_section_with_no_bytes_clashes_with_nothing() {
        let mut a = sec("A", 8, Kind::Force);
        a.org = 0;
        let mut empty = sec("E", 0, Kind::Force);
        empty.org = 4;
        assert!(place(&map(), &[a.clone(), empty.clone()]).is_ok());
        assert!(place(&map(), &[empty, a]).is_ok());
    }

    #[test]
    fn errors_name_the_section() {
        let mut a = sec("A", 4, Kind::Force);
        a.org = 2;
        let b = sec("B", 4, Kind::Force);
        assert_eq!(
            place(&map(), &[a.clone(), b]),
            Err(vec![PlaceError::Overlap("A".into(), "B".into())])
        );
        let mut far = sec("Far", 1, Kind::Free);
        far.bank = 9;
        assert_eq!(
            place(&map(), &[far]),
            Err(vec![PlaceError::NoSuchBank("Far".into(), 9)])
        );
        let mut odd = sec("Odd", 1, Kind::Free);
        odd.slot = 5;
        assert_eq!(
            place(&map(), &[odd]),
            Err(vec![PlaceError::NoSuchSlot("Odd".into(), 5)])
        );
        let huge = sec("Huge", 0x8001, Kind::Free);
        assert_eq!(
            place(&map(), &[huge]),
            Err(vec![PlaceError::NoRoom("Huge".into())])
        );
        let mut out = sec("Out", 0x10, Kind::Force);
        out.org = 0x7ff8;
        assert_eq!(
            place(&map(), &[out]),
            Err(vec![PlaceError::TooBig("Out".into())])
        );
        assert!(
            PlaceError::NoRoom("x".into())
                .to_string()
                .contains("no room")
        );
        let _ = a;
    }
}
