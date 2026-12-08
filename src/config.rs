//! Reading a memory layout from TOML:
//!
//! ```toml
//! [[area]]
//! name = "ROM"
//! start = 0x8000
//! size = 0x8000
//!
//! fill = true         # optional: pad the area to its full size in a ROM image
//!
//! [[segment]]      # placed in this order within an area
//! name = "CODE"
//! area = "ROM"
//! start = 0xFFC0   # optional: a fixed address
//! align = 0x100    # optional: round the address up to a multiple of this
//! run = "RAM"      # optional: stored here, but its labels are addresses in this area
//! bss = true       # optional: uninitialised data, addresses but no bytes in the image
//! define = true    # optional: the linker defines __CODE_LOAD__, __CODE_RUN__, __CODE_SIZE__
//! # (an area with `define = true` gets __NAME_START__ and __NAME_SIZE__)
//! ```

use serde::Deserialize;

use crate::layout::{Area, Layout, Placement};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    area: Vec<AreaEntry>,
    #[serde(default)]
    segment: Vec<SegmentEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AreaEntry {
    name: String,
    start: u32,
    size: u32,
    #[serde(default)]
    fill: bool,
    /// Define `__NAME_START__` and `__NAME_SIZE__` for the linker.
    #[serde(default)]
    define: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SegmentEntry {
    name: String,
    area: String,
    /// A fixed address within the area.
    start: Option<u32>,
    /// Round the address up to a multiple of this.
    align: Option<u32>,
    /// The area the segment runs in, if not the one it is stored in.
    run: Option<String>,
    /// Define `__NAME_LOAD__`, `__NAME_RUN__` and `__NAME_SIZE__` for the linker.
    #[serde(default)]
    define: bool,
    /// Uninitialised data (ld65's `type = bss`): it has addresses, but its bytes are not in the image.
    #[serde(default)]
    bss: bool,
}

/// Parse a layout. The error is a message that says what is wrong and where.
pub fn parse_layout(text: &str) -> Result<Layout, String> {
    let file: File = toml::from_str(text).map_err(|e| e.to_string())?;
    build(file)
}

/// The layout in a table that may hold other settings too: only `area` and `segment` are used,
/// and they are taken out of it.
pub(crate) fn layout_from_table(table: &mut toml::Table) -> Result<Layout, String> {
    let mut mine = toml::Table::new();
    for key in ["area", "segment"] {
        if let Some(value) = table.remove(key) {
            mine.insert(key.to_string(), value);
        }
    }
    build(
        mine.try_into()
            .map_err(|e: toml::de::Error| e.to_string())?,
    )
}

fn build(file: File) -> Result<Layout, String> {
    let mut layout = Layout::default();
    for a in file.area {
        if u64::from(a.start) + u64::from(a.size) > 1 << 24 {
            return Err(format!(
                "area `{}` does not fit in the 24-bit address space",
                a.name
            ));
        }
        if layout.areas.iter().any(|x| x.name == a.name) {
            return Err(format!("area `{}` is defined twice", a.name));
        }
        layout.areas.push(Area {
            name: a.name,
            start: a.start,
            size: a.size,
            fill: a.fill,
            define: a.define,
        });
    }
    for s in file.segment {
        if s.start.is_some() || s.align.is_some() {
            layout.placements.insert(
                s.name.clone(),
                Placement {
                    start: s.start,
                    align: s.align,
                },
            );
        }
        if let Some(run) = s.run {
            layout.runs.insert(s.name.clone(), run);
        }
        if s.define {
            layout.defines.insert(s.name.clone());
        }
        if s.bss {
            layout.uninitialised.insert(s.name.clone());
        }
        layout.segments.push((s.name, s.area));
    }
    Ok(layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout() {
        let layout = parse_layout(
            "[[area]]\nname='ROM'\nstart=0x8000\nsize=0x8000\n[[area]]\nname='RAM'\nstart=0\nsize=0x2000\n\
             [[segment]]\nname='CODE'\narea='ROM'\n[[segment]]\nname='BSS'\narea='RAM'\n",
        )
        .unwrap();
        assert_eq!(layout.areas.len(), 2);
        assert_eq!(
            layout.areas[0],
            Area {
                name: "ROM".into(),
                start: 0x8000,
                size: 0x8000,
                fill: false,
                define: false
            }
        );
        assert_eq!(
            layout.segments,
            [("CODE".into(), "ROM".into()), ("BSS".into(), "RAM".into())]
        );
        assert_eq!(parse_layout("").unwrap(), Layout::default());
    }

    #[test]
    fn fill_start_and_align() {
        let layout = parse_layout(
            "[[area]]\nname='ROM'\nstart=0x8000\nsize=0x8000\nfill=true\n\
             [[segment]]\nname='A'\narea='ROM'\nalign=0x100\nstart=0x8010\n\
             [[segment]]\nname='B'\narea='ROM'\n",
        )
        .unwrap();
        assert!(layout.areas[0].fill);
        assert_eq!(
            layout.placements["A"],
            Placement {
                start: Some(0x8010),
                align: Some(0x100)
            }
        );
        assert!(!layout.placements.contains_key("B"));
    }

    #[test]
    fn a_segment_with_only_a_start_or_only_an_align_has_a_rule() {
        let layout = parse_layout(
            "[[area]]\nname='ROM'\nstart=0x8000\nsize=0x8000\n\
             [[segment]]\nname='S'\narea='ROM'\nstart=0x8010\n\
             [[segment]]\nname='A'\narea='ROM'\nalign=0x100\n",
        )
        .unwrap();
        assert_eq!(
            layout.placements["S"],
            Placement {
                start: Some(0x8010),
                align: None
            }
        );
        assert_eq!(
            layout.placements["A"],
            Placement {
                start: None,
                align: Some(0x100)
            }
        );
    }

    #[test]
    fn mistakes_are_explained() {
        let err = |text: &str| parse_layout(text).unwrap_err();
        assert!(err("[[area]]\nname='A'\nstart=0\n").contains("size"));
        assert!(err("[[area]]\nname='A'\nstart=-1\nsize=1\n").contains("start"));
        assert!(err("[[area]]\nname='A'\nstart=0\nsize=1\ncolour='red'\n").contains("colour"));
        assert!(err("[[area]]\nname='A'\nstart=0xFFFFFF\nsize=2\n").contains("24-bit"));
        assert!(
            err("[[area]]\nname='A'\nstart=0\nsize=1\n[[area]]\nname='A'\nstart=0\nsize=1\n")
                .contains("defined twice")
        );
        assert!(err("not toml at all [").len() > 5);
    }

    #[test]
    fn an_area_may_end_exactly_at_the_top_of_the_address_space() {
        assert!(parse_layout("[[area]]\nname='A'\nstart=0xFF0000\nsize=0x10000\n").is_ok());
        let e = parse_layout("[[area]]\nname='A'\nstart=0xFF0000\nsize=0x10001\n").unwrap_err();
        assert!(e.contains("24-bit"), "{e}");
    }

    #[test]
    fn bss_segments_are_marked() {
        let layout = parse_layout(
            "[[area]]\nname='A'\nstart=0\nsize=0x100\n\
             [[segment]]\nname='DATA'\narea='A'\n[[segment]]\nname='BSS'\narea='A'\nbss=true\n",
        )
        .unwrap();
        assert!(layout.uninitialised.contains("BSS") && !layout.uninitialised.contains("DATA"));
    }

    #[test]
    fn run_and_define() {
        let layout = parse_layout(
            "[[area]]\nname='ROM'\nstart=0x8000\nsize=0x100\ndefine=true\n\
             [[area]]\nname='RAM'\nstart=0x200\nsize=0x100\n\
             [[segment]]\nname='D'\narea='ROM'\nrun='RAM'\ndefine=true\n",
        )
        .unwrap();
        assert!(layout.areas[0].define && !layout.areas[1].define);
        assert_eq!(layout.runs["D"], "RAM");
        assert!(layout.defines.contains("D"));
    }
}
