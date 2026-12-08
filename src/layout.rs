//! Memory layout: where each named segment goes.
//!
//! A [`Layout`] has *areas* (a start address and a size: a ROM bank, a RAM page) and says which
//! segments go in which area, in order. A segment's base is the area's start plus the sizes of the
//! segments before it in that area. The assembler settles the sizes and the bases together.

use std::collections::{HashMap, HashSet};

use crate::output::Image;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub name: String,
    pub start: u32,
    pub size: u32,
    /// Pad the area out to its full size in a ROM image (ld65's `fill = yes`).
    pub fill: bool,
    /// Define `__NAME_START__` and `__NAME_SIZE__` for the linker's symbols (ld65's `define`).
    pub define: bool,
}

/// Where a segment sits within its area, beyond "after the one before".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    /// A fixed address (ld65's `start`). It must not be below the end of the segment before.
    pub start: Option<u32>,
    /// Round the address up to a multiple of this (ld65's `align`).
    pub align: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub areas: Vec<Area>,
    /// `(segment, area)` in placement order.
    pub segments: Vec<(String, String)>,
    /// Extra placement rules, by segment name.
    pub placements: HashMap<String, Placement>,
    /// Segments that are stored in their area but run in another (ld65's `load` and `run`): by
    /// segment name, the area it runs in. Its labels are addresses there.
    pub runs: HashMap<String, String>,
    /// Segments that get `__NAME_LOAD__`, `__NAME_RUN__` and `__NAME_SIZE__` symbols.
    pub defines: HashSet<String>,
    /// Segments that take room in their area but are not written to the image (ld65's `type = bss`):
    /// the program finds whatever was in memory there.
    pub uninitialised: HashSet<String>,
}

impl Layout {
    /// Where a segment of `size` bytes goes, given the end of the one before it.
    fn place(&self, segment: &str, cursor: i64) -> i64 {
        let rule = self.placements.get(segment).copied().unwrap_or_default();
        match (rule.start, rule.align.filter(|a| *a > 1)) {
            // A fixed address is exact; `check` says if it is not a multiple of the alignment.
            (Some(start), _) => i64::from(start),
            (None, Some(align)) => {
                let align = i64::from(align);
                (cursor + align - 1) / align * align
            }
            (None, None) => cursor,
        }
    }

    /// The base address of every segment, given the size of each so far.
    pub(crate) fn bases(&self, sizes: &HashMap<String, i64>) -> HashMap<String, i64> {
        self.placed(sizes).0
    }

    /// Where each segment is stored, and where it runs (the same, unless it has a `run` area).
    pub(crate) fn placed(
        &self,
        sizes: &HashMap<String, i64>,
    ) -> (HashMap<String, i64>, HashMap<String, i64>) {
        let mut next: HashMap<&str, i64> = self
            .areas
            .iter()
            .map(|a| (a.name.as_str(), i64::from(a.start)))
            .collect();
        let mut bases = HashMap::new();
        let mut run_bases = HashMap::new();
        for (segment, area) in &self.segments {
            let Some(cursor) = next.get(area.as_str()).copied() else {
                continue; // a segment in an area that does not exist: `check` reports it
            };
            let size = sizes.get(segment).copied().unwrap_or(0);
            // A segment with nothing in it takes no room, and is not moved by `align`.
            let at = if size == 0 && !self.placements.contains_key(segment) {
                cursor
            } else {
                self.place(segment, cursor)
            };
            bases.insert(segment.clone(), at);
            next.insert(area.as_str(), at + size);
            if let Some(run) = self.runs.get(segment)
                && let Some(cursor) = next.get(run.as_str()).copied()
            {
                run_bases.insert(segment.clone(), cursor);
                next.insert(run.as_str(), cursor + size);
            }
        }
        for (segment, at) in &bases {
            run_bases.entry(segment.clone()).or_insert(*at);
        }
        (bases, run_bases)
    }

    /// A ROM image the way ld65 writes one: the areas marked `fill`, one after another, each its
    /// full size (gaps are `fill`). `None` if no area is marked.
    pub fn flatten(&self, image: &Image, fill: u8) -> Option<Vec<u8>> {
        if !self.areas.iter().any(|a| a.fill) {
            return None;
        }
        let mut out = Vec::new();
        for area in self.areas.iter().filter(|a| a.fill) {
            let (start, end) = (
                u64::from(area.start),
                u64::from(area.start) + u64::from(area.size),
            );
            let mut bank = vec![fill; area.size as usize];
            for segment in image.segments() {
                let (from, to) = (
                    u64::from(segment.address).max(start),
                    segment.end().min(end),
                );
                if from < to {
                    let source = (from - u64::from(segment.address)) as usize;
                    let target = (from - start) as usize;
                    let n = (to - from) as usize;
                    bank[target..target + n].copy_from_slice(&segment.bytes[source..source + n]);
                }
            }
            out.extend(bank);
        }
        Some(out)
    }

    /// Problems with the layout itself, and areas that the given sizes overflow.
    pub fn check(&self, sizes: &HashMap<String, i64>) -> Vec<String> {
        let mut problems = Vec::new();
        for (segment, area) in &self.segments {
            if !self.areas.iter().any(|a| &a.name == area) {
                problems.push(format!(
                    "segment `{segment}` is in area `{area}`, which is not defined"
                ));
            }
        }
        for (i, segment) in self.segments.iter().enumerate() {
            if self.segments[..i].iter().any(|(s, _)| s == &segment.0) {
                problems.push(format!("segment `{}` is placed twice", segment.0));
            }
        }
        for (segment, rule) in &self.placements {
            if let (Some(start), Some(align)) = (rule.start, rule.align)
                && align > 1
                && start % align != 0
                && self.segments.iter().any(|(s, _)| s == segment)
            {
                problems.push(format!(
                    "segment `{segment}` is fixed at ${start:X}, which is not a multiple of its alignment {align}"
                ));
            }
        }
        let bases = self.bases(sizes);
        for area in &self.areas {
            let mut end = i64::from(area.start);
            for (segment, _) in self.segments.iter().filter(|(_, a)| a == &area.name) {
                let size = sizes.get(segment).copied().unwrap_or(0);
                let Some(&base) = bases.get(segment) else {
                    continue;
                };
                if base < end && size > 0 {
                    problems.push(format!(
                        "segment `{segment}` starts at ${base:X}, inside the segment before it \
                         (which runs to ${end:X})"
                    ));
                }
                end = end.max(base + size);
            }
            let used = end - i64::from(area.start);
            if used > i64::from(area.size) {
                problems.push(format!(
                    "area `{}` is {used} bytes full, but holds only {} (over by {})",
                    area.name,
                    area.size,
                    used - i64::from(area.size)
                ));
            }
        }
        problems
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        Layout {
            areas: vec![
                Area {
                    name: "ROM".into(),
                    start: 0x8000,
                    size: 0x100,
                    fill: false,
                    ..Default::default()
                },
                Area {
                    name: "RAM".into(),
                    start: 0x0200,
                    size: 0x10,
                    fill: false,
                    ..Default::default()
                },
            ],
            segments: vec![
                ("CODE".into(), "ROM".into()),
                ("DATA".into(), "ROM".into()),
                ("BSS".into(), "RAM".into()),
            ],
            ..Default::default()
        }
    }

    fn sizes(list: &[(&str, i64)]) -> HashMap<String, i64> {
        list.iter().map(|(n, s)| (n.to_string(), *s)).collect()
    }

    #[test]
    fn bases_follow_the_sizes_of_earlier_segments_in_the_same_area() {
        let bases = layout().bases(&sizes(&[("CODE", 0x20), ("DATA", 5), ("BSS", 4)]));
        assert_eq!(bases["CODE"], 0x8000);
        assert_eq!(bases["DATA"], 0x8020);
        assert_eq!(bases["BSS"], 0x0200);
        let bases = layout().bases(&HashMap::new());
        assert_eq!((bases["CODE"], bases["DATA"]), (0x8000, 0x8000));
    }

    #[test]
    fn fixed_starts_and_alignment() {
        let mut l = layout();
        l.placements.insert(
            "DATA".into(),
            Placement {
                start: Some(0x8040),
                align: None,
            },
        );
        let bases = l.bases(&sizes(&[("CODE", 0x20), ("DATA", 5)]));
        assert_eq!(bases["DATA"], 0x8040);
        assert!(l.check(&sizes(&[("CODE", 0x20), ("DATA", 5)])).is_empty());
        // Starting inside the segment before is an error; so is running past the end.
        let p = l.check(&sizes(&[("CODE", 0x50), ("DATA", 5)]));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("inside the segment before"), "{p:?}");
        let p = l.check(&sizes(&[("CODE", 0x20), ("DATA", 0xC1)]));
        assert!(p[0].contains("over by 1"), "{p:?}");
        // Alignment rounds up, and leaves an address that is already aligned.
        let mut l = layout();
        l.placements.insert(
            "DATA".into(),
            Placement {
                start: None,
                align: Some(0x10),
            },
        );
        assert_eq!(
            l.bases(&sizes(&[("CODE", 0x21), ("DATA", 1)]))["DATA"],
            0x8030
        );
        assert_eq!(
            l.bases(&sizes(&[("CODE", 0x20), ("DATA", 1)]))["DATA"],
            0x8020
        );
        // A fixed start is exact; with an alignment it must already be a multiple.
        let mut l = layout();
        l.placements.insert(
            "DATA".into(),
            Placement {
                start: Some(0x8041),
                align: Some(0x10),
            },
        );
        assert_eq!(l.bases(&sizes(&[("CODE", 1), ("DATA", 1)]))["DATA"], 0x8041);
        let p = l.check(&sizes(&[("CODE", 1), ("DATA", 1)]));
        assert!(
            p.iter()
                .any(|m| m.contains("not a multiple of its alignment 16")),
            "{p:?}"
        );
        // A segment with nothing in it, and no rule, takes no room.
        assert_eq!(layout().bases(&sizes(&[("CODE", 0x21)]))["DATA"], 0x8021);
    }

    #[test]
    fn flatten_writes_the_filled_areas_one_after_another() {
        let mut l = layout();
        let mut image = Image::new();
        image.place(0x8000, &[1, 2, 3]).unwrap();
        image.place(0x80FE, &[9, 9, 9, 9]).unwrap(); // runs past the end of ROM: cut off
        image.place(0x0200, &[7]).unwrap(); // in an area that is not filled
        assert_eq!(l.flatten(&image, 0xFF), None);
        l.areas[0].fill = true;
        let bytes = l.flatten(&image, 0xFF).unwrap();
        assert_eq!(bytes.len(), 0x100);
        assert_eq!(bytes[..4], [1, 2, 3, 0xFF]);
        assert_eq!(bytes[0xFE..], [9, 9]);
        // A second filled area follows the first, whatever its address.
        l.areas[1].fill = true;
        let bytes = l.flatten(&image, 0).unwrap();
        assert_eq!((bytes.len(), bytes[0x100]), (0x110, 7));
    }

    #[test]
    fn overflow_and_bad_layouts_are_reported() {
        assert!(
            layout()
                .check(&sizes(&[("CODE", 0x80), ("DATA", 0x80)]))
                .is_empty()
        );
        let p = layout().check(&sizes(&[("CODE", 0x80), ("DATA", 0x81)]));
        assert_eq!(p.len(), 1);
        assert!(
            p[0].contains("area `ROM`") && p[0].contains("over by 1"),
            "{p:?}"
        );
        let mut bad = layout();
        bad.segments.push(("X".into(), "NOWHERE".into()));
        bad.segments.push(("CODE".into(), "RAM".into()));
        let p = bad.check(&HashMap::new());
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p[0].contains("not defined") && p[1].contains("placed twice"));
        // A segment in an undefined area has no base.
        assert!(!bad.bases(&HashMap::new()).contains_key("X"));
    }

    fn one_area(placements: &[(&str, Placement)], segments: &[&str]) -> Layout {
        Layout {
            areas: vec![Area {
                name: "A".into(),
                start: 0x8000,
                size: 0x1000,
                fill: false,
                define: false,
            }],
            segments: segments.iter().map(|s| ((*s).into(), "A".into())).collect(),
            placements: placements
                .iter()
                .map(|(name, p)| ((*name).into(), *p))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn an_empty_segment_takes_no_room_unless_it_has_a_rule() {
        let align = Placement {
            align: Some(0x100),
            ..Default::default()
        };
        let layout = one_area(&[("B", align), ("D", align)], &["A", "B", "C", "D"]);
        let bases = layout.bases(&sizes(&[("A", 3), ("C", 0), ("D", 4)]));
        assert_eq!(bases["A"], 0x8000);
        // B is empty but has an alignment rule, so it is moved up to the next multiple.
        assert_eq!(bases["B"], 0x8100);
        // C is empty and has no rule: it stays where the cursor is, after B (which took no room).
        assert_eq!(bases["C"], 0x8100);
        // D has a size and a rule.
        assert_eq!(bases["D"], 0x8100);
        // Without the empty segment's rule, a sized segment is still placed by its own.
        let plain = one_area(&[("B", align)], &["A", "B"]);
        assert_eq!(plain.bases(&sizes(&[("A", 3), ("B", 1)]))["B"], 0x8100);
        assert_eq!(plain.bases(&sizes(&[("A", 3)]))["B"], 0x8100);
        let none = one_area(&[], &["A", "B"]);
        assert_eq!(none.bases(&sizes(&[("A", 3), ("B", 0)]))["B"], 0x8003);
        assert_eq!(none.bases(&sizes(&[("A", 3), ("B", 2)]))["B"], 0x8003);
    }

    #[test]
    fn a_fixed_start_must_be_a_multiple_of_its_alignment() {
        let rule = |start, align| Placement {
            start: Some(start),
            align: Some(align),
        };
        let none = HashMap::new();
        // A multiple: no problem, however large the start is compared with the alignment.
        assert!(
            one_area(&[("B", rule(0x8000, 0x100))], &["B"])
                .check(&none)
                .is_empty()
        );
        assert!(
            one_area(&[("B", rule(0x8100, 0x100))], &["B"])
                .check(&none)
                .is_empty()
        );
        // Not a multiple.
        let problems = one_area(&[("B", rule(0x8010, 0x100))], &["B"]).check(&none);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("not a multiple"));
        // An alignment of 1 is every address.
        assert!(
            one_area(&[("B", rule(0x8001, 1))], &["B"])
                .check(&none)
                .is_empty()
        );
        // A rule for a segment that is not placed is not checked.
        assert!(
            one_area(&[("Z", rule(0x8010, 0x100))], &["B"])
                .check(&none)
                .is_empty()
        );
    }

    #[test]
    fn flatten_copies_only_what_overlaps_the_area() {
        let mut image = Image::new();
        image.place(0x7FFE, &[1, 2, 3, 4]).unwrap();
        image.place(0x80FE, &[5, 6, 7]).unwrap();
        let layout = Layout {
            areas: vec![Area {
                name: "A".into(),
                start: 0x8000,
                size: 0x100,
                fill: true,
                define: false,
            }],
            ..Default::default()
        };
        let out = layout.flatten(&image, 0xEE).unwrap();
        assert_eq!(out.len(), 0x100);
        assert_eq!(out[..3], [3, 4, 0xEE]);
        assert_eq!(out[0xFD..], [0xEE, 5, 6]);
        // A segment that ends exactly where the area starts contributes nothing.
        let mut touching = Image::new();
        touching.place(0x7FFC, &[9, 9, 9, 9]).unwrap();
        assert_eq!(layout.flatten(&touching, 0).unwrap(), vec![0; 0x100]);
    }
}
