//! The linker: objects and a memory layout in, a placed image and a symbol table out.
//!
//! Sections with the same name (one per object that has it) are joined, in the order the objects
//! are given, each starting at its own alignment. The [`Layout`] says where each joined segment
//! goes, exactly as for a whole-program assembly. Then every relocation is evaluated with the
//! final addresses, range-checked, and written.

use std::collections::{BTreeMap, HashMap};

use crate::layout::{Layout, Placement};
use crate::object::{Object, RelocKind};
use crate::output::Image;

/// What linking made.
#[derive(Debug)]
pub struct Linked {
    pub image: Image,
    /// Every exported name and its address.
    pub symbols: BTreeMap<String, i64>,
    /// The size of each segment.
    pub sizes: HashMap<String, i64>,
}

/// One object's section, placed within its segment.
struct Piece {
    object: usize,
    section: usize,
    segment: String,
    offset: i64,
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn align_up(value: i64, align: i64) -> i64 {
    (value + align - 1) / align * align
}

/// Join `objects` as `layout` says. The errors are messages naming the file (and line) at fault.
pub fn link(objects: &[Object], layout: &Layout) -> Result<Linked, Vec<String>> {
    let mut errors = Vec::new();

    // Which sections are in which segment, and where within it.
    let mut pieces: Vec<Piece> = Vec::new();
    let mut sizes: HashMap<String, i64> = HashMap::new();
    let mut aligns: HashMap<String, i64> = HashMap::new();
    let mut order: Vec<&str> = layout.segments.iter().map(|(s, _)| s.as_str()).collect();
    for object in objects {
        for section in &object.sections {
            if !order.contains(&section.name.as_str()) {
                order.push(&section.name); // not in the layout: reported below, if it matters
            }
        }
    }
    for segment in order {
        for (o, object) in objects.iter().enumerate() {
            for (s, section) in object.sections.iter().enumerate() {
                if section.name != segment {
                    continue;
                }
                let align = i64::from(section.align);
                let size = sizes.entry(segment.to_string()).or_insert(0);
                let offset = align_up(*size, align);
                *size = offset + section.bytes.len() as i64;
                let known = aligns.entry(segment.to_string()).or_insert(1);
                *known = *known / gcd(*known, align) * align;
                pieces.push(Piece {
                    object: o,
                    section: s,
                    segment: segment.to_string(),
                    offset,
                });
            }
        }
    }
    for piece in &pieces {
        let section = &objects[piece.object].sections[piece.section];
        let placed = layout.segments.iter().any(|(s, _)| *s == piece.segment);
        if !placed && (!section.bytes.is_empty() || !section.relocs.is_empty()) {
            errors.push(format!(
                "{}: segment `{}` is not in the memory layout",
                objects[piece.object].name, piece.segment
            ));
        }
    }

    // The layout, with each segment's alignment at least what its sections need.
    let mut layout = layout.clone();
    for (segment, align) in &aligns {
        if *align > 1 {
            let rule = layout.placements.entry(segment.clone()).or_default();
            let wanted = i64::from(rule.align.unwrap_or(1));
            let both = wanted / gcd(wanted, *align) * align;
            *rule = Placement {
                start: rule.start,
                align: u32::try_from(both).ok(),
            };
        }
    }
    errors.extend(layout.check(&sizes));
    let (bases, run_bases) = layout.placed(&sizes);
    for (segment, base) in &bases {
        if let Some(align) = aligns.get(segment)
            && base % align != 0
        {
            errors.push(format!(
                "segment `{segment}` is at ${base:X}, which is not a multiple of {align} (needed by its sections)"
            ));
        }
    }

    let piece_base = |object: usize, section: usize| -> Option<i64> {
        let piece = pieces
            .iter()
            .find(|p| p.object == object && p.section == section)?;
        Some(run_bases.get(&piece.segment).copied().unwrap_or(0) + piece.offset)
    };

    // Exported names, with their addresses.
    let mut symbols: BTreeMap<String, i64> = BTreeMap::new();
    let mut defined_in: HashMap<&str, &str> = HashMap::new();
    // The names the layout makes (ld65's `define`).
    for segment in &layout.defines {
        let at = |map: &HashMap<String, i64>| map.get(segment).copied().unwrap_or(0);
        symbols.insert(format!("__{segment}_LOAD__"), at(&bases));
        symbols.insert(format!("__{segment}_RUN__"), at(&run_bases));
        symbols.insert(
            format!("__{segment}_SIZE__"),
            sizes.get(segment).copied().unwrap_or(0),
        );
    }
    for area in layout.areas.iter().filter(|a| a.define) {
        symbols.insert(format!("__{}_START__", area.name), i64::from(area.start));
        symbols.insert(format!("__{}_SIZE__", area.name), i64::from(area.size));
    }
    for (o, object) in objects.iter().enumerate() {
        for export in &object.exports {
            let value = export.value.eval(&|s| piece_base(o, s as usize), &|name| {
                symbols.get(name).copied()
            });
            match value {
                Ok(value) => {
                    if let Some(first) = defined_in.insert(&export.name, &object.name) {
                        errors.push(format!(
                            "{}: `{}` is also exported by {first}",
                            object.name, export.name
                        ));
                    }
                    symbols.insert(export.name.clone(), value);
                }
                Err(e) => errors.push(format!(
                    "{}: cannot work out the address of `{}`: {e}",
                    object.name, export.name
                )),
            }
        }
    }
    for object in objects {
        // (An import nothing uses is no error, as in ld65.)
        let used = |name: &str| {
            object
                .sections
                .iter()
                .any(|s| s.relocs.iter().any(|r| r.value.mentions(name)))
                || object.exports.iter().any(|e| e.value.mentions(name))
        };
        for import in &object.imports {
            if !symbols.contains_key(&import.name) && used(&import.name) {
                errors.push(format!(
                    "{}: `{}` is imported, but no file exports it",
                    object.name, import.name
                ));
            }
        }
    }

    // The bytes, with relocations applied.
    let mut image = Image::new();
    for piece in &pieces {
        let object = &objects[piece.object];
        let section = &object.sections[piece.section];
        // Stored at the load address; what it refers to is at the run address.
        let base = bases.get(&piece.segment).copied().unwrap_or(0) + piece.offset;
        let mut bytes = section.bytes.clone();
        for reloc in &section.relocs {
            let place = if !reloc.at.is_empty() {
                reloc.at.clone()
            } else {
                format!("{} ({} +{})", object.name, section.name, reloc.offset)
            };
            let value = reloc
                .value
                .eval(&|s| piece_base(piece.object, s as usize), &|name| {
                    symbols.get(name).copied()
                });
            let value = match value {
                Ok(v) => v,
                Err(e) => {
                    errors.push(format!("{place}: {e}"));
                    continue;
                }
            };
            let bits = 8 * u32::from(reloc.size);
            let patched = match reloc.kind {
                RelocKind::Value if (-(1i64 << (bits - 1))..1i64 << bits).contains(&value) => {
                    Some(value)
                }
                RelocKind::Address if (0..=0xFF_FFFF).contains(&value) => {
                    Some(value & ((1i64 << bits) - 1))
                }
                RelocKind::Branch
                    if (-(1i64 << (bits - 1))..1i64 << (bits - 1)).contains(&value) =>
                {
                    Some(value)
                }
                RelocKind::Branch => {
                    errors.push(format!(
                        "{place}: the branch target is {value} bytes away, beyond what {} byte(s) reach",
                        reloc.size
                    ));
                    None
                }
                _ => {
                    errors.push(format!(
                        "{place}: ${value:X} does not fit in {} byte(s)",
                        reloc.size
                    ));
                    None
                }
            };
            if let Some(value) = patched {
                let at = reloc.offset as usize;
                bytes[at..at + usize::from(reloc.size)]
                    .copy_from_slice(&value.to_le_bytes()[..usize::from(reloc.size)]);
            }
        }
        let address = u32::try_from(base).unwrap_or(u32::MAX);
        if let Err(e) = image.place(address, &bytes) {
            errors.push(format!(
                "{}: {} `{}`: {e}",
                object.name, "section", section.name
            ));
        }
    }

    if errors.is_empty() {
        Ok(Linked {
            image,
            symbols,
            sizes,
        })
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::{BinOp, UnOp};
    use crate::layout::Area;
    use crate::object::{AddrSize, Ex, Export, Import, Reloc, Section};

    fn rom() -> Layout {
        Layout {
            areas: vec![Area {
                name: "ROM".into(),
                start: 0x8000,
                size: 0x100,
                ..Default::default()
            }],
            segments: vec![("CODE".into(), "ROM".into()), ("DATA".into(), "ROM".into())],
            ..Default::default()
        }
    }

    fn section(name: &str, bytes: &[u8], relocs: Vec<Reloc>) -> Section {
        Section {
            name: name.into(),
            align: 1,
            bytes: bytes.to_vec(),
            relocs,
        }
    }

    fn reloc(offset: u32, size: u8, kind: RelocKind, value: Ex) -> Reloc {
        Reloc {
            offset,
            size,
            kind,
            value,
            at: "t.s:7".into(),
        }
    }

    fn export(name: &str, section: u32, offset: i64) -> Export {
        Export {
            name: name.into(),
            value: Ex::Section(section, offset),
            size: AddrSize::Absolute,
        }
    }

    /// main: `jsr util` (to another file) then `lda data`; util: `rts`; data: 9.
    fn program() -> Vec<Object> {
        vec![
            Object {
                name: "main.s".into(),
                sections: vec![
                    section(
                        "CODE",
                        &[0x20, 0, 0, 0xAD, 0, 0],
                        vec![
                            reloc(1, 2, RelocKind::Address, Ex::Sym("util".into())),
                            reloc(4, 2, RelocKind::Address, Ex::Sym("table".into())),
                        ],
                    ),
                    section("DATA", &[9], vec![]),
                ],
                exports: vec![export("table", 1, 0)],
                imports: vec![
                    Import {
                        name: "util".into(),
                        size: AddrSize::Absolute,
                    },
                    Import {
                        name: "table".into(),
                        size: AddrSize::Absolute,
                    },
                ],
            },
            Object {
                name: "util.s".into(),
                sections: vec![section("CODE", &[0x60], vec![])],
                exports: vec![export("util", 0, 0)],
                imports: vec![],
            },
        ]
    }

    #[test]
    fn sections_are_joined_and_relocations_applied() {
        let linked = link(&program(), &rom()).unwrap();
        // CODE: main's 6 bytes then util's rts; DATA follows at $8007.
        assert_eq!(linked.symbols["util"], 0x8006);
        assert_eq!(linked.symbols["table"], 0x8007);
        let bytes: Vec<(u32, Vec<u8>)> = linked
            .image
            .segments()
            .iter()
            .map(|s| (s.address, s.bytes.clone()))
            .collect();
        assert_eq!(
            bytes,
            [
                (0x8000, vec![0x20, 0x06, 0x80, 0xAD, 0x07, 0x80]),
                (0x8006, vec![0x60]),
                (0x8007, vec![9]),
            ]
        );
        assert_eq!(linked.sizes["CODE"], 7);
    }

    #[test]
    fn the_order_of_the_objects_is_the_order_in_a_segment() {
        let mut objects = program();
        objects.reverse();
        let linked = link(&objects, &rom()).unwrap();
        assert_eq!(linked.symbols["util"], 0x8000); // util.s now first
        assert_eq!(linked.symbols["table"], 0x8007);
    }

    #[test]
    fn alignment_is_kept_and_needs_an_aligned_base() {
        let mut objects = program();
        objects[1].sections[0].align = 16;
        let mut layout = rom();
        layout.areas[0].start = 0x8001; // not a multiple of 16: the segment is moved up to one
        let linked = link(&objects, &layout).unwrap();
        // The segment starts at the next multiple of 16 ($8010), and util is 16 bytes into it,
        // after main's 6 bytes padded to its own alignment.
        assert_eq!(linked.symbols["util"] % 16, 0);
        assert_eq!(linked.symbols["util"], 0x8020);
        // A fixed start that is not aligned is refused.
        layout.placements.insert(
            "CODE".into(),
            Placement {
                start: Some(0x8001),
                align: None,
            },
        );
        let errors = link(&objects, &layout).unwrap_err();
        assert!(
            errors.iter().any(|e| e.contains("not a multiple of 16")),
            "{errors:?}"
        );
    }

    #[test]
    fn branches_values_and_addresses_are_range_checked() {
        let target = |kind, size, value| {
            let object = Object {
                name: "t.s".into(),
                sections: vec![section("CODE", &[0; 3], vec![reloc(0, size, kind, value)])],
                ..Object::default()
            };
            link(&[object], &rom()).map(|l| l.image.segments()[0].bytes.clone())
        };
        let num = Ex::Num;
        // Address wraps to 16 bits; a value must fit; a branch is signed.
        assert_eq!(
            target(RelocKind::Address, 2, num(0x01_8000)).unwrap()[..2],
            [0, 0x80]
        );
        assert_eq!(target(RelocKind::Value, 1, num(-128)).unwrap()[0], 0x80);
        assert_eq!(target(RelocKind::Value, 1, num(255)).unwrap()[0], 0xFF);
        let error = target(RelocKind::Value, 1, num(256)).unwrap_err();
        assert!(
            error[0].contains("t.s:7") && error[0].contains("$100"),
            "{error:?}"
        );
        assert!(target(RelocKind::Value, 1, num(-129)).is_err());
        assert_eq!(target(RelocKind::Branch, 1, num(-128)).unwrap()[0], 0x80);
        assert_eq!(target(RelocKind::Branch, 1, num(127)).unwrap()[0], 0x7F);
        let error = target(RelocKind::Branch, 1, num(128)).unwrap_err();
        assert!(error[0].contains("128 bytes away"), "{error:?}");
        assert_eq!(
            target(RelocKind::Branch, 2, num(-1000)).unwrap()[..2],
            (-1000i16).to_le_bytes()
        );
        assert!(target(RelocKind::Address, 2, num(-1)).is_err());
        assert!(target(RelocKind::Address, 2, num(0x100_0000)).is_err());
        // Expressions are evaluated: `>label`, `label - 1`.
        let label = Ex::Section(0, 2);
        assert_eq!(
            target(
                RelocKind::Value,
                1,
                Ex::Unary(UnOp::High, Box::new(label.clone()))
            )
            .unwrap()[0],
            0x80
        );
        assert_eq!(
            target(
                RelocKind::Address,
                2,
                Ex::Binary(BinOp::Sub, Box::new(label), Box::new(Ex::Num(1)))
            )
            .unwrap()[..2],
            [0x01, 0x80]
        );
    }

    #[test]
    fn problems_are_reported_with_the_file() {
        let mut objects = program();
        // An import nobody exports, and a name exported twice.
        objects[0].imports.push(Import {
            name: "ghost".into(),
            size: AddrSize::Absolute,
        });
        objects[1].exports.push(export("table", 0, 0));
        objects[0].sections[0].relocs.push(reloc(
            0,
            2,
            RelocKind::Address,
            Ex::Sym("ghost".into()),
        ));
        let errors = link(&objects, &rom()).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|e| e.contains("main.s") && e.contains("`ghost` is imported")),
            "{errors:?}"
        );
        assert!(
            errors
                .iter()
                .any(|e| e.contains("util.s") && e.contains("`table` is also exported by main.s")),
            "{errors:?}"
        );
        // A section that is not in the layout; an undefined name in a relocation.
        let stray = Object {
            name: "x.s".into(),
            sections: vec![section(
                "MYSTERY",
                &[1],
                vec![reloc(0, 1, RelocKind::Value, Ex::Sym("nope".into()))],
            )],
            ..Object::default()
        };
        let errors = link(&[stray], &rom()).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|e| e.contains("`MYSTERY` is not in the memory layout")),
            "{errors:?}"
        );
        assert!(
            errors
                .iter()
                .any(|e| e.contains("t.s:7") && e.contains("nope")),
            "{errors:?}"
        );
        // An empty section that is not in the layout is harmless.
        let empty = Object {
            name: "e.s".into(),
            sections: vec![section("MYSTERY", &[], vec![])],
            ..Object::default()
        };
        assert!(link(&[empty], &rom()).is_ok());
        // Overflowing an area is the layout's error, with the amount.
        let big = Object {
            name: "big.s".into(),
            sections: vec![section("CODE", &[0; 0x101], vec![])],
            ..Object::default()
        };
        let errors = link(&[big], &rom()).unwrap_err();
        assert!(errors[0].contains("over by 1"), "{errors:?}");
    }

    #[test]
    fn a_segment_can_run_in_another_area_and_names_are_defined() {
        // DATA is stored in ROM at $8001 but runs at $0200; `where` is its first byte.
        let object = Object {
            name: "t.s".into(),
            sections: vec![
                section(
                    "CODE",
                    &[0xAD, 0, 0],
                    vec![reloc(1, 2, RelocKind::Address, Ex::Sym("where".into()))],
                ),
                section("DATA", &[1, 2], vec![]),
            ],
            exports: vec![export("where", 1, 0)],
            imports: vec![Import {
                name: "where".into(),
                size: AddrSize::Absolute,
            }],
        };
        let mut layout = rom();
        layout.areas.push(Area {
            name: "RAM".into(),
            start: 0x200,
            size: 0x100,
            define: true,
            ..Default::default()
        });
        layout.runs.insert("DATA".into(), "RAM".into());
        layout.defines.insert("DATA".into());
        let linked = link(&[object], &layout).unwrap();
        assert_eq!(linked.symbols["where"], 0x200);
        assert_eq!(linked.symbols["__DATA_LOAD__"], 0x8003);
        assert_eq!(linked.symbols["__DATA_RUN__"], 0x200);
        assert_eq!(linked.symbols["__DATA_SIZE__"], 2);
        assert_eq!(linked.symbols["__RAM_START__"], 0x200);
        let bytes: Vec<(u32, Vec<u8>)> = linked
            .image
            .segments()
            .iter()
            .map(|s| (s.address, s.bytes.clone()))
            .collect();
        assert_eq!(
            bytes,
            [(0x8000, vec![0xAD, 0x00, 0x02]), (0x8003, vec![1, 2])]
        );
    }

    #[test]
    fn an_import_nothing_uses_is_not_an_error() {
        let mut objects = program();
        objects[1].imports.push(Import {
            name: "unused".into(),
            size: AddrSize::Absolute,
        });
        assert!(link(&objects, &rom()).is_ok());
    }
}
