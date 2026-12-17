//! Listings and symbol files: what was assembled where, for people and for debuggers.

use std::io::{self, Write};

use crate::asm::{Assembly, ListEntry};

/// How many bytes one listing row shows before it continues on the next row.
const BYTES_PER_ROW: usize = 8;

/// The listing: one row per statement that produced bytes or defined a label, in source order,
/// as `ADDRESS  BYTES  source line`. Long data continues on rows with no source text.
pub fn listing(assembly: &Assembly) -> String {
    listing_with(assembly, false)
}

/// As [`listing`]; with `cycles`, each instruction's row also shows its cycles, `[2]` or, when it
/// depends on the situation, `[3-4]` (the fewest to the most).
pub fn listing_with(assembly: &Assembly, cycles: bool) -> String {
    // The source line an entry belongs to: (file, start of line, text).
    let line_of = |entry: &ListEntry| {
        let file = assembly.files.get(entry.loc.file.0 as usize)?;
        let start = (u32::from(entry.loc.range.start()) as usize).min(file.text.len());
        let line_start = file.text[..start].rfind('\n').map_or(0, |n| n + 1);
        let line_end = file.text[start..]
            .find('\n')
            .map_or(file.text.len(), |n| start + n);
        let text = file.text[line_start..line_end].trim_end_matches('\r');
        Some((entry.loc.file, line_start, text))
    };

    let mut out = String::new();
    for (i, entry) in assembly.listing.iter().enumerate() {
        let Some((file, line_start, text)) = line_of(entry) else {
            continue;
        };
        // `name: lda #1` is one source line: show it once, on the row that has the bytes.
        let next = assembly.listing.get(i + 1).and_then(line_of);
        if entry.bytes.is_empty() && next.is_some_and(|(f, s, _)| (f, s) == (file, line_start)) {
            continue;
        }
        let mut rows = entry.bytes.chunks(BYTES_PER_ROW);
        let first = rows.next().unwrap_or(&[]);
        let time = cycles.then_some(entry.cycles).flatten();
        out.push_str(&row(entry.address, first, time, Some(text)));
        let mut address = entry.address.wrapping_add(first.len() as u32);
        for more in rows {
            out.push_str(&row(address, more, None, None));
            address = address.wrapping_add(more.len() as u32);
        }
    }
    out
}

fn row(address: u32, bytes: &[u8], cycles: Option<(u8, u8)>, text: Option<&str>) -> String {
    let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
    let width = BYTES_PER_ROW * 3 - 1;
    // With the cycles column on, rows with no time still keep the text lined up (see `show`).
    let time = match cycles {
        Some((a, b)) if a == b => format!("  [{a}]"),
        Some((a, b)) => format!("  [{a}-{b}]"),
        None => String::new(),
    };
    match text {
        Some(text) => format!("{address:06X}  {:<width$}{time}  {text}\n", hex.join(" ")),
        None => format!("{address:06X}  {}\n", hex.join(" ")),
    }
}

/// A file format for the symbol table (a debugger reads it).
pub trait SymbolFormat {
    /// A short name for `--symbol-format`.
    fn name(&self) -> &'static str;
    fn extension(&self) -> &'static str;
    /// `labels` are `(name, address)` pairs sorted by address, then name.
    fn write(&self, labels: &[(String, u32)], out: &mut dyn Write) -> io::Result<()>;
}

/// `[labels]` then `BB:AAAA name` lines: read by bsnes, Mesen and no$sns.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bsnes;

impl SymbolFormat for Bsnes {
    fn name(&self) -> &'static str {
        "bsnes"
    }

    fn extension(&self) -> &'static str {
        "sym"
    }

    fn write(&self, labels: &[(String, u32)], out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "[labels]")?;
        for (name, address) in labels {
            writeln!(out, "{:02X}:{:04X} {name}", address >> 16, address & 0xFFFF)?;
        }
        Ok(())
    }
}

/// `name = $ADDRESS` lines, which this assembler can `.include` again.
#[derive(Clone, Copy, Debug, Default)]
pub struct Plain;

impl SymbolFormat for Plain {
    fn name(&self) -> &'static str {
        "plain"
    }

    fn extension(&self) -> &'static str {
        "inc"
    }

    fn write(&self, labels: &[(String, u32)], out: &mut dyn Write) -> io::Result<()> {
        for (name, address) in labels {
            writeln!(out, "{name} = ${address:06X}")?;
        }
        Ok(())
    }
}

/// The labels of an assembly for a symbol file: sorted by address, without the internal names that
/// macro expansions make (`~`) and without `@local` scoping.
pub fn labels_of(assembly: &Assembly) -> Vec<(String, u32)> {
    let mut labels: Vec<(String, u32)> = assembly
        .labels
        .iter()
        .filter(|name| !name.contains('~'))
        .filter_map(|name| {
            let value = *assembly.symbols.get(name)?;
            u32::try_from(value)
                .ok()
                .map(|address| (name.clone(), address))
        })
        .collect();
    labels.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
    labels
}

/// The labels of an object-mode assembly as `(segment, offset, name)`, for a symbol file of a
/// relocatable build (the loader decides the address, so the file gives where in the segment).
/// Sorted by segment, then offset, then name.
pub fn segment_labels_of(assembly: &Assembly) -> Vec<(String, i64, String)> {
    let mut labels: Vec<(String, i64, String)> = assembly
        .label_places
        .iter()
        .filter(|(name, _)| !name.contains('~') && assembly.labels.contains(*name))
        .map(|(name, (segment, offset))| {
            // A front end may carry a segment description after the name (`name\u{1}...`).
            let shown = segment.split('\u{1}').next().unwrap_or_default();
            (shown.to_string(), *offset, name.clone())
        })
        .collect();
    labels.sort();
    labels
}

/// `SEGMENT:OFFSET name` lines (the offset in hex), for a relocatable build.
pub fn write_segment_symbols(
    labels: &[(String, i64, String)],
    out: &mut dyn Write,
) -> io::Result<()> {
    for (segment, offset, name) in labels {
        writeln!(out, "{segment}:{offset:04X} {name}")?;
    }
    Ok(())
}
