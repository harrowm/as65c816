//! Apple IIgs OMF load files: object files joined into the segments a GS/OS loader places.
//!
//! The linker in [`crate::link`] puts every section at a fixed address. A load file does not: the
//! loader decides where each segment goes, so everything that depends on an address is written as
//! a *relocation* — "add this segment's address to the value at this place". [`link_omf`] joins the
//! sections of the same name into one segment each, works out every relocation as a segment and an
//! offset in it, and writes the segments with their relocation records.
//!
//! What is written (OMF version 2.0, or 2.1 on request):
//!
//! - one segment per section name that has bytes (in the order the names first appear), headed by
//!   the 44-byte (2.0) or 48-byte (2.1) header, a load name, and its name;
//! - the bytes as one `LCONST` record;
//! - relocations as `RELOC` / `INTERSEG` records, or the compressed `cRELOC` / `cINTERSEG`, or
//!   `SUPER` records, as [`Compress`] says;
//! - an optional direct page / stack segment.
//!
//! An address can be used as it is (`jsr sub`: 16 bits, or `jsl sub`: 24), shifted (`>label` and
//! `^label` are shifts by 8 and 16), or cut to its low byte. Nothing else can be relocated (a
//! sum of two addresses, an address times two): that is an error naming the line.

use std::collections::HashMap;

use crate::expr::{BinOp, UnOp};
use crate::object::{Ex, Object, RelocKind};

/// What a segment holds (the low bits of its KIND).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Code = 0x00,
    Data = 0x01,
    JumpTable = 0x02,
    PathName = 0x04,
    Init = 0x10,
    /// Direct page and stack space: no bytes, only a size.
    DpStack = 0x12,
}

/// Bits of a segment's KIND beyond its [`Kind`].
pub mod attr {
    /// Version 2.1 only.
    pub const BANK_RELATIVE: u16 = 0x0100;
    /// Version 2.1 only.
    pub const SKIP: u16 = 0x0200;
    pub const RELOADABLE: u16 = 0x0400;
    pub const ABSOLUTE_BANK: u16 = 0x0800;
    pub const NO_SPECIAL_MEMORY: u16 = 0x1000;
    pub const POSITION_INDEPENDENT: u16 = 0x2000;
    pub const PRIVATE: u16 = 0x4000;
    pub const DYNAMIC: u16 = 0x8000;
}

/// How relocations are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compress {
    /// `RELOC` and `INTERSEG`, 10 and 14 bytes each: understood by every loader.
    #[default]
    None,
    /// `cRELOC` and `cINTERSEG` (6 and 7 bytes) where the offsets fit in 16 bits.
    Compact,
    /// `SUPER` records: a page-indexed list, a byte or two per relocation (GS/OS 5 and later).
    Super,
}

/// The version of the segment header written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Version {
    #[default]
    V20,
    /// Adds the `TEMPORG` field, and the bank-relative and skip attributes.
    V21,
}

/// How one segment (the sections of one name) is described in the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SegmentSpec {
    /// Its kind (default: data for `DATA`, `BSS` and `RODATA`, code for the rest).
    pub kind: Option<Kind>,
    /// [`attr`] bits.
    pub attrs: u16,
    /// 0 for none, `0x100` for a page, `0x10000` for a bank. Default: what its sections need.
    pub align: Option<u32>,
    /// The load name (default: the one for the whole file).
    pub load_name: Option<String>,
    /// A fixed address (ORG), for a segment that is not placed by the loader.
    pub org: u32,
    /// The whole KIND word as given (Merlin's `KND`), instead of the kind and attributes above.
    pub word: Option<u16>,
}

impl SegmentSpec {
    /// Read `NAME=kind,attribute,align=page,org=$2000,load-name=X`.
    pub fn parse(text: &str) -> Result<(String, SegmentSpec), String> {
        let (name, rest) = text
            .split_once('=')
            .ok_or_else(|| format!("`{text}`: expected NAME=OPTIONS"))?;
        if name.is_empty() {
            return Err(format!("`{text}`: no segment name"));
        }
        let mut spec = SegmentSpec::default();
        for item in rest.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (key, value) = item.split_once('=').unwrap_or((item, ""));
            match (key, value) {
                ("code", "") => spec.kind = Some(Kind::Code),
                ("data", "") => spec.kind = Some(Kind::Data),
                ("jump-table", "") => spec.kind = Some(Kind::JumpTable),
                ("pathname", "") => spec.kind = Some(Kind::PathName),
                ("init", "") => spec.kind = Some(Kind::Init),
                ("dp-stack", "") => spec.kind = Some(Kind::DpStack),
                ("bank-relative", "") => spec.attrs |= attr::BANK_RELATIVE,
                ("skip", "") => spec.attrs |= attr::SKIP,
                ("reloadable", "") => spec.attrs |= attr::RELOADABLE,
                ("absolute-bank", "") => spec.attrs |= attr::ABSOLUTE_BANK,
                ("no-special-memory", "") => spec.attrs |= attr::NO_SPECIAL_MEMORY,
                ("position-independent", "") => spec.attrs |= attr::POSITION_INDEPENDENT,
                ("private", "") => spec.attrs |= attr::PRIVATE,
                ("dynamic", "") => spec.attrs |= attr::DYNAMIC,
                ("align", "none") => spec.align = Some(0),
                ("align", "page") => spec.align = Some(0x100),
                ("align", "bank") => spec.align = Some(0x1_0000),
                ("org", v) => {
                    let digits = v.strip_prefix('$').or_else(|| v.strip_prefix("0x"));
                    spec.org = match digits {
                        Some(hex) => u32::from_str_radix(hex, 16),
                        None => v.parse(),
                    }
                    .map_err(|_| format!("`{item}`: not an address"))?;
                }
                ("load-name", v) if !v.is_empty() => spec.load_name = Some(v.to_string()),
                ("word", v) => {
                    let digits = v.strip_prefix('$').unwrap_or(v);
                    spec.word = Some(
                        u16::from_str_radix(digits, 16)
                            .map_err(|_| format!("`{item}`: not a 16-bit hex value"))?,
                    );
                }
                _ => return Err(format!("`{item}`: not a segment option")),
            }
        }
        Ok((name.to_string(), spec))
    }
}

/// What to make of the objects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OmfOptions {
    pub version: Version,
    pub compress: Compress,
    /// Segment descriptions, by section name.
    pub segments: HashMap<String, SegmentSpec>,
    /// Add a direct page / stack segment of this many bytes.
    pub stack: Option<u32>,
    /// A name: the segment that holds it starts there (its ENTRY), instead of at its start.
    pub entry: Option<String>,
    /// The load name of the file's segments (at most 10 characters).
    pub load_name: String,
    /// Write the file the way Merlin 32 does: names a fixed 10 characters wide (`LABLEN` 10, no
    /// length byte), the attribute `$1000` unless a segment says otherwise, and `SUPER` records.
    pub merlin: bool,
}

/// A value the loader works out: the address of a segment plus an offset, shifted and cut.
#[derive(Clone, Copy, Debug)]
struct Val {
    seg: Option<usize>,
    off: i64,
    /// Positive shifts left, negative right.
    shift: i32,
    /// 0, or the width in bits the value is cut to.
    bits: u32,
}

impl Val {
    fn number(n: i64) -> Val {
        Val {
            seg: None,
            off: n,
            shift: 0,
            bits: 0,
        }
    }

    /// An address and nothing done to it.
    fn plain(&self) -> bool {
        self.shift == 0 && self.bits == 0
    }
}

struct Patch {
    offset: u32,
    width: u8,
    shift: i8,
    target: usize,
    value: u32,
}

struct Seg {
    name: String,
    bytes: Vec<u8>,
    align: i64,
    patches: Vec<Patch>,
    entry: u32,
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn fold(ex: Ex) -> Result<i64, String> {
    ex.eval(&|_| None, &|_| None).map_err(|e| e.to_string())
}

fn eval(
    ex: &Ex,
    section: &dyn Fn(u32) -> Option<(usize, i64)>,
    symbols: &HashMap<String, Val>,
) -> Result<Val, String> {
    let cannot = || "this expression cannot be relocated".to_string();
    Ok(match ex {
        Ex::Num(n) => Val::number(*n),
        Ex::Sym(name) => *symbols
            .get(name)
            .ok_or_else(|| format!("undefined symbol `{name}`"))?,
        Ex::Section(index, offset) => {
            let (seg, base) =
                section(*index).ok_or_else(|| format!("undefined section {index}"))?;
            Val {
                seg: Some(seg),
                off: base + offset,
                shift: 0,
                bits: 0,
            }
        }
        Ex::Unary(op, e) => {
            let v = eval(e, section, symbols)?;
            if v.seg.is_none() {
                return Ok(Val::number(fold(Ex::Unary(*op, Box::new(Ex::Num(v.off))))?));
            }
            match op {
                UnOp::Plus => v,
                UnOp::Low => Val {
                    bits: if v.bits == 0 { 8 } else { v.bits.min(8) },
                    ..v
                },
                UnOp::High | UnOp::Bank => {
                    if v.bits != 0 {
                        return Err(cannot());
                    }
                    Val {
                        shift: v.shift - if *op == UnOp::High { 8 } else { 16 },
                        bits: 8,
                        ..v
                    }
                }
                UnOp::Neg | UnOp::Not => return Err(cannot()),
            }
        }
        Ex::Binary(op, a, b) => {
            let (x, y) = (eval(a, section, symbols)?, eval(b, section, symbols)?);
            match (x.seg, y.seg) {
                (None, None) => Val::number(fold(Ex::Binary(
                    *op,
                    Box::new(Ex::Num(x.off)),
                    Box::new(Ex::Num(y.off)),
                ))?),
                (Some(_), None) | (None, Some(_)) => {
                    let (rel, n, rel_first) = if x.seg.is_some() {
                        (x, y.off, true)
                    } else {
                        (y, x.off, false)
                    };
                    match op {
                        BinOp::Add if rel.plain() => Val {
                            off: rel.off + n,
                            ..rel
                        },
                        BinOp::Sub if rel.plain() && rel_first => Val {
                            off: rel.off - n,
                            ..rel
                        },
                        BinOp::Shr if rel_first && rel.bits == 0 && (0..=24).contains(&n) => Val {
                            shift: rel.shift - n as i32,
                            ..rel
                        },
                        BinOp::Shl if rel_first && rel.bits == 0 && (0..=24).contains(&n) => Val {
                            shift: rel.shift + n as i32,
                            ..rel
                        },
                        BinOp::And => {
                            let bits = match n {
                                0xFF => 8,
                                0xFFFF => 16,
                                0xFF_FFFF => 24,
                                _ => return Err(cannot()),
                            };
                            Val {
                                bits: if rel.bits == 0 {
                                    bits
                                } else {
                                    rel.bits.min(bits)
                                },
                                ..rel
                            }
                        }
                        _ => return Err(cannot()),
                    }
                }
                (Some(s), Some(t)) => {
                    if *op == BinOp::Sub && x.plain() && y.plain() && s == t {
                        Val::number(x.off - y.off)
                    } else if *op == BinOp::Sub && s != t {
                        return Err("the distance between two segments is not known until they \
                            are loaded (a branch to another segment, say), so it cannot be relocated"
                            .into());
                    } else {
                        return Err(cannot());
                    }
                }
            }
        }
    })
}

fn put16(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&(v as u16).to_le_bytes());
}

fn put32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// The `SUPER` type a patch can be written as, if any. The loader reads the offset from the two
/// bytes at the patch (and, for `INTERSEG1`, the segment number from the third).
fn super_type(p: &Patch, this: usize) -> Option<u8> {
    if p.offset > 0xFFFF || p.value > 0xFFFF {
        return None;
    }
    let number = p.target + 1;
    match (p.width, p.shift) {
        (2, 0) if p.target == this => Some(0),
        (3, 0) if p.target == this => Some(1),
        (3, 0) if number <= 255 => Some(2),
        (2, 0) if number <= 12 => Some(13 + number as u8),
        (2, -16) if number <= 12 => Some(25 + number as u8),
        _ => None,
    }
}

/// One `SUPER` record: the patch offsets of one type, page by page.
fn super_record(out: &mut Vec<u8>, ty: u8, offsets: &[u32]) {
    let mut body = vec![ty];
    let mut page = 0u32;
    let mut at = 0;
    while at < offsets.len() {
        let this_page = offsets[at] >> 8;
        let mut gap = this_page - page;
        while gap > 0 {
            let skip = gap.min(0x7F);
            body.push(0x80 | skip as u8);
            gap -= skip;
        }
        let end = at
            + offsets[at..]
                .iter()
                .take_while(|o| **o >> 8 == this_page)
                .count();
        // At most 128 patches to a page record: each is two bytes or more, so a page has no more.
        body.push((end - at - 1) as u8);
        body.extend(offsets[at..end].iter().map(|o| (*o & 0xFF) as u8));
        page = this_page + 1;
        at = end;
    }
    out.push(0xF7);
    put32(out, body.len() as u32);
    out.extend_from_slice(&body);
}

fn write_segment(
    seg: &mut Seg,
    number: usize,
    this: usize,
    spec: &SegmentSpec,
    kind: Kind,
    options: &OmfOptions,
) -> Vec<u8> {
    // What the loader reads of an address: the offset, in the bytes at the patch (and for the
    // `INTERSEG1` form of a SUPER record, the segment number after it).
    for p in &seg.patches {
        for i in 0..usize::from(p.width) {
            seg.bytes[p.offset as usize + i] = (p.value >> (8 * i)) as u8;
        }
    }
    let mut patches: Vec<&Patch> = seg.patches.iter().collect();
    patches.sort_by_key(|p| p.offset);
    let mut supers: std::collections::BTreeMap<u8, Vec<u32>> = Default::default();
    let mut loose: Vec<&Patch> = Vec::new();
    for p in patches {
        let ty = if options.compress == Compress::Super || options.merlin {
            super_type(p, this)
        } else {
            None
        };
        match ty {
            Some(ty) => {
                if ty == 2 {
                    seg.bytes[p.offset as usize + 2] = (p.target + 1) as u8;
                }
                supers.entry(ty).or_default().push(p.offset);
            }
            None => loose.push(p),
        }
    }

    let mut relocs = Vec::new();
    for (ty, offsets) in &supers {
        super_record(&mut relocs, *ty, offsets);
    }
    for p in loose {
        let compact = (options.compress != Compress::None || options.merlin)
            && p.offset <= 0xFFFF
            && p.value <= 0xFFFF;
        let head = [p.width, p.shift as u8];
        if p.target == this {
            if compact {
                relocs.push(0xF5);
                relocs.extend_from_slice(&head);
                put16(&mut relocs, p.offset);
                put16(&mut relocs, p.value);
            } else {
                relocs.push(0xE2);
                relocs.extend_from_slice(&head);
                put32(&mut relocs, p.offset);
                put32(&mut relocs, p.value);
            }
        } else if compact && p.target < 255 {
            relocs.push(0xF6);
            relocs.extend_from_slice(&head);
            put16(&mut relocs, p.offset);
            relocs.push((p.target + 1) as u8);
            put16(&mut relocs, p.value);
        } else {
            relocs.push(0xE3);
            relocs.extend_from_slice(&head);
            put32(&mut relocs, p.offset);
            put16(&mut relocs, 1); // this file
            put16(&mut relocs, (p.target + 1) as u32);
            put32(&mut relocs, p.value);
        }
    }

    let mut body = Vec::new();
    if kind == Kind::DpStack {
        // Space only: no bytes in the file.
        body.push(0xF1);
        put32(&mut body, seg.bytes.len() as u32);
    } else if !seg.bytes.is_empty() {
        body.push(0xF2);
        put32(&mut body, seg.bytes.len() as u32);
        body.extend_from_slice(&seg.bytes);
    }
    body.extend_from_slice(&relocs);
    body.push(0x00); // END

    let load_name = spec
        .load_name
        .clone()
        .unwrap_or_else(|| options.load_name.clone());
    let disp_name: usize = match options.version {
        Version::V20 => 0x2C,
        Version::V21 => 0x30,
    };
    // (What follows a `\u{1}` in a section name only keeps two segments of one name apart.)
    let shown = seg
        .name
        .split('\u{1}')
        .next()
        .unwrap_or_default()
        .to_string();
    // Merlin pads a name of up to 10 characters to 10 and gives a longer one a length byte.
    let fixed = options.merlin && shown.len() <= 10;
    let name_len = if fixed { 10 } else { 1 + shown.len() };
    let disp_data = disp_name + 10 + name_len;
    let total = disp_data + body.len();
    let align = match spec.align {
        Some(a) => a,
        None if seg.align > 0x100 => 0x1_0000,
        None if seg.align > 1 => 0x100,
        None => 0,
    };

    let mut out = Vec::new();
    put32(&mut out, total as u32); // BYTECNT
    put32(&mut out, 0); // RESSPC
    put32(&mut out, seg.bytes.len() as u32); // LENGTH
    out.push(0); // undefined
    // LABLEN: 0 means the name has a length byte; Merlin pads its names to 10 characters.
    out.push(if fixed { 10 } else { 0 });
    out.push(4); // NUMLEN
    out.push(2); // VERSION
    put32(&mut out, 0x1_0000); // BANKSIZE
    let attrs = if options.merlin && spec.attrs == 0 {
        attr::NO_SPECIAL_MEMORY
    } else {
        spec.attrs
    };
    put16(
        &mut out,
        u32::from(spec.word.unwrap_or(kind as u16 | attrs)),
    );
    put16(&mut out, 0); // undefined
    put32(&mut out, spec.org); // ORG
    // (Merlin writes 1 for a page and 2 for a bank, not the sizes.)
    let align = match (options.merlin, align) {
        (true, 0x100) => 1,
        (true, 0x1_0000) => 2,
        _ => align,
    };
    put32(&mut out, align); // ALIGN
    out.push(0); // NUMSEX
    out.push(0); // LCBANK
    put16(&mut out, number as u32); // SEGNUM
    put32(&mut out, seg.entry); // ENTRY
    put16(&mut out, disp_name as u32);
    put16(&mut out, disp_data as u32);
    if options.version == Version::V21 {
        put32(&mut out, 0); // TEMPORG
    }
    let mut padded = load_name.into_bytes();
    padded.resize(10, b' ');
    out.extend_from_slice(&padded);
    if fixed {
        let mut name = shown.clone().into_bytes();
        name.resize(10, b' ');
        out.extend_from_slice(&name);
    } else {
        out.push(shown.len() as u8);
        out.extend_from_slice(shown.as_bytes());
    }
    out.extend_from_slice(&body);
    debug_assert_eq!(out.len(), total);
    out
}

fn default_kind(name: &str) -> Kind {
    match name.to_ascii_uppercase().as_str() {
        "DATA" | "BSS" | "RODATA" => Kind::Data,
        _ => Kind::Code,
    }
}

/// Join `objects` into an OMF load file. The errors are messages naming the file (and line).
pub fn link_omf(objects: &[Object], options: &OmfOptions) -> Result<Vec<u8>, Vec<String>> {
    if objects.is_empty() {
        return Err(vec!["there are no object files to link".to_string()]);
    }
    let mut errors: Vec<String> = Vec::new();
    if options.load_name.len() > 10 || !options.load_name.is_ascii() {
        errors.push("the load name is at most 10 ASCII characters".into());
    }
    if options.version == Version::V20 {
        for (name, spec) in &options.segments {
            if spec.attrs & (attr::BANK_RELATIVE | attr::SKIP) != 0 {
                errors.push(format!(
                    "segment `{name}`: bank-relative and skip need OMF version 2.1"
                ));
            }
        }
    }

    // The sections of one name make a segment; where each starts within it.
    let mut names: Vec<String> = Vec::new();
    for object in objects {
        for section in &object.sections {
            if !(section.bytes.is_empty() && section.relocs.is_empty())
                && !names.contains(&section.name)
            {
                names.push(section.name.clone());
            }
        }
    }
    let mut segs: Vec<Seg> = names
        .iter()
        .map(|name| Seg {
            name: name.clone(),
            bytes: Vec::new(),
            align: 1,
            patches: Vec::new(),
            entry: 0,
        })
        .collect();
    // (object, section) -> (segment, offset in it)
    let mut place: HashMap<(usize, usize), (usize, i64)> = HashMap::new();
    for (s, name) in names.iter().enumerate() {
        for (o, object) in objects.iter().enumerate() {
            for (i, section) in object.sections.iter().enumerate() {
                if &section.name != name {
                    continue;
                }
                let align = i64::from(section.align);
                let seg = &mut segs[s];
                seg.align = seg.align / gcd(seg.align, align) * align;
                let start = (seg.bytes.len() as i64 + align - 1) / align * align;
                seg.bytes.resize(start as usize, 0);
                seg.bytes.extend_from_slice(&section.bytes);
                place.insert((o, i), (s, start));
            }
        }
    }
    for seg in &segs {
        if seg.bytes.len() > 0x1_0000 {
            errors.push(format!(
                "segment `{}` is {} bytes: more than fit in a bank",
                seg.name,
                seg.bytes.len()
            ));
        }
        if seg.align > 0x1_0000 || (seg.align & (seg.align - 1)) != 0 {
            errors.push(format!(
                "segment `{}`: an alignment of {} cannot be asked of a loader (a page or a bank)",
                seg.name, seg.align
            ));
        }
    }

    // Exported names: their segment and offset.
    let mut symbols: HashMap<String, Val> = HashMap::new();
    let mut pending: Vec<(usize, &crate::object::Export)> = objects
        .iter()
        .enumerate()
        .flat_map(|(o, object)| object.exports.iter().map(move |e| (o, e)))
        .collect();
    let mut exported_by: HashMap<&str, &str> = HashMap::new();
    loop {
        let before = pending.len();
        let mut later = Vec::new();
        let mut last_error = Vec::new();
        for (o, export) in pending {
            let here = |s: u32| place.get(&(o, s as usize)).copied();
            match eval(&export.value, &here, &symbols) {
                Ok(v) => {
                    if let Some(first) = exported_by.insert(&export.name, &objects[o].name) {
                        errors.push(format!(
                            "{}: `{}` is also exported by {first}",
                            objects[o].name, export.name
                        ));
                    }
                    symbols.insert(export.name.clone(), v);
                }
                Err(e) => {
                    last_error.push(format!(
                        "{}: cannot work out the address of `{}`: {e}",
                        objects[o].name, export.name
                    ));
                    later.push((o, export));
                }
            }
        }
        pending = later;
        if pending.is_empty() {
            break;
        }
        if pending.len() == before {
            errors.extend(last_error);
            break;
        }
    }
    for object in objects {
        for import in &object.imports {
            if !symbols.contains_key(&import.name) {
                errors.push(format!(
                    "{}: `{}` is imported, but no file exports it",
                    object.name, import.name
                ));
            }
        }
    }

    // The relocations.
    for (o, object) in objects.iter().enumerate() {
        for (i, section) in object.sections.iter().enumerate() {
            let Some(&(s, start)) = place.get(&(o, i)) else {
                continue;
            };
            let here = |index: u32| place.get(&(o, index as usize)).copied();
            for reloc in &section.relocs {
                let place_name = if reloc.at.is_empty() {
                    format!("{} ({} +{})", object.name, section.name, reloc.offset)
                } else {
                    reloc.at.clone()
                };
                let v = match eval(&reloc.value, &here, &symbols) {
                    Ok(v) => v,
                    Err(e) => {
                        errors.push(format!("{place_name}: {e}"));
                        continue;
                    }
                };
                let at = start as usize + reloc.offset as usize;
                let width = reloc.size;
                let bits = 8 * u32::from(width);
                match v.seg {
                    None => {
                        // A number: checked and written now, as the linker does.
                        let value = v.off;
                        let patched = match reloc.kind {
                            RelocKind::Value
                                if (-(1i64 << (bits - 1))..1i64 << bits).contains(&value) =>
                            {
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
                                    "{place_name}: the branch target is {value} bytes away, beyond what {width} byte(s) reach"
                                ));
                                None
                            }
                            _ => {
                                errors.push(format!(
                                    "{place_name}: the value {value} does not fit in {width} byte(s)"
                                ));
                                None
                            }
                        };
                        if let Some(n) = patched {
                            for b in 0..usize::from(width) {
                                segs[s].bytes[at + b] = (n >> (8 * b)) as u8;
                            }
                        }
                    }
                    Some(target) => {
                        if reloc.kind == RelocKind::Branch {
                            errors.push(format!(
                                "{place_name}: a branch to another segment cannot be relocated"
                            ));
                            continue;
                        }
                        // A bank byte is at most 8 bits whatever its width: nothing is cut off.
                        let whole = v.shift <= -16 && v.bits >= 8;
                        if v.bits != 0 && v.bits < bits && !whole {
                            errors.push(format!(
                                "{place_name}: this expression cannot be relocated into {width} byte(s)"
                            ));
                            continue;
                        }
                        let Ok(shift) = i8::try_from(v.shift) else {
                            errors.push(format!("{place_name}: shifted too far to relocate"));
                            continue;
                        };
                        let Ok(value) = u32::try_from(v.off) else {
                            errors.push(format!(
                                "{place_name}: the offset {} is outside its segment",
                                v.off
                            ));
                            continue;
                        };
                        segs[s].patches.push(Patch {
                            offset: at as u32,
                            width,
                            shift,
                            target,
                            value,
                        });
                    }
                }
            }
        }
    }

    // Where the program starts.
    if let Some(name) = &options.entry {
        match symbols.get(name) {
            Some(Val {
                seg: Some(s), off, ..
            }) if u32::try_from(*off).is_ok() => segs[*s].entry = *off as u32,
            Some(_) => errors.push(format!("the entry `{name}` is not an address")),
            None => errors.push(format!(
                "the entry `{name}` is not defined (an entry has to be a name the program exports: write `.export {name}`)"
            )),
        }
    }
    for name in options.segments.keys() {
        if !names.contains(name) {
            errors.push(format!(
                "segment `{name}` is described, but no file has a section of that name"
            ));
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    let mut out = Vec::new();
    let default = SegmentSpec::default();
    let count = segs.len();
    for (index, seg) in segs.iter_mut().enumerate() {
        // A description given on the command line wins over one a front end put in the name
        // (`name\u{1}number\u{1}options`, as a Merlin link script does).
        let shown = seg.name.split('\u{1}').next().unwrap_or_default();
        let embedded = seg
            .name
            .splitn(3, '\u{1}')
            .nth(2)
            .and_then(|text| SegmentSpec::parse(&format!("x={text}")).ok())
            .map(|(_, spec)| spec);
        let spec = options
            .segments
            .get(&seg.name)
            .or_else(|| options.segments.get(shown))
            .or(embedded.as_ref())
            .unwrap_or(&default);
        let kind = spec.kind.unwrap_or_else(|| default_kind(shown));
        out.extend(write_segment(seg, index + 1, index, spec, kind, options));
    }
    if let Some(size) = options.stack {
        let mut stack = Seg {
            name: "~Stack".into(),
            bytes: vec![0; size as usize],
            align: 1,
            patches: Vec::new(),
            entry: 0,
        };
        let spec = SegmentSpec::default();
        out.extend(write_segment(
            &mut stack,
            count + 1,
            count,
            &spec,
            Kind::DpStack,
            options,
        ));
    }
    Ok(out)
}
