//! Memory layout: where each named segment goes.
//!
//! A [`Layout`] has *areas* (a start address and a size: a ROM bank, a RAM page) and says which
//! segments go in which area, in order. A segment's base is the area's start plus the sizes of the
//! segments before it in that area. The assembler settles the sizes and the bases together.

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Area {
    pub name: String,
    pub start: u32,
    pub size: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub areas: Vec<Area>,
    /// `(segment, area)` in placement order.
    pub segments: Vec<(String, String)>,
}

impl Layout {
    /// The base address of every segment, given the size of each so far.
    pub(crate) fn bases(&self, sizes: &HashMap<String, i64>) -> HashMap<String, i64> {
        let mut next: HashMap<&str, i64> = self
            .areas
            .iter()
            .map(|a| (a.name.as_str(), i64::from(a.start)))
            .collect();
        let mut bases = HashMap::new();
        for (segment, area) in &self.segments {
            let Some(cursor) = next.get_mut(area.as_str()) else {
                continue; // a segment in an area that does not exist: `check` reports it
            };
            bases.insert(segment.clone(), *cursor);
            *cursor += sizes.get(segment).copied().unwrap_or(0);
        }
        bases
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
        for area in &self.areas {
            let used: i64 = self
                .segments
                .iter()
                .filter(|(_, a)| a == &area.name)
                .map(|(s, _)| sizes.get(s).copied().unwrap_or(0))
                .sum();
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
                },
                Area {
                    name: "RAM".into(),
                    start: 0x0200,
                    size: 0x10,
                },
            ],
            segments: vec![
                ("CODE".into(), "ROM".into()),
                ("DATA".into(), "ROM".into()),
                ("BSS".into(), "RAM".into()),
            ],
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
}
