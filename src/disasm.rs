//! Disassembling a block of bytes into source that assembles back to the same bytes.
//!
//! Linear sweep: it cannot tell code from data, so it reads instructions front to back. The
//! 65C816's immediate operands are 1 or 2 bytes by the M and X flags, so the sweep follows `REP` and
//! `SEP` (as the assembler does) and writes `.a8`/`.a16`/`.i8`/`.i16` when the widths change
//! other than through those. A final instruction cut short by the end of the bytes becomes `.db`.

use std::collections::BTreeMap;
use std::fmt::Write;

use m65c816_isa::level::CpuLevel;
use m65c816_isa::opcodes::{Mnemonic, Mode, OPCODES, length};

use crate::arch::{Arch, spc700, superfx};

/// How to read the bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisasmOptions {
    /// The address of the first byte.
    pub origin: u32,
    /// Start with the accumulator 8 bits wide (the CPU's state after reset into native mode is
    /// the program's business; 8 bits matches the assembler's default).
    pub m8: bool,
    pub x8: bool,
    /// Follow `REP`/`SEP` to change the widths as the program does.
    pub track: bool,
    /// Add `; address: bytes` comments.
    pub annotate: bool,
    /// The CPU. The SPC700 and Super FX have no register widths to follow (`m8`, `x8` and `track`
    /// do nothing), and the text starts with `.arch` so that it assembles as it is.
    pub arch: Arch,
    /// The 65816 family member: with a 6502 or 65C02 there are no register widths (`m8`, `x8` and
    /// `track` do nothing: `$C2` and `$E2` are not `REP` and `SEP`), an opcode the CPU does not
    /// have becomes `.db`, and the text starts with `.p02` or `.pc02`.
    pub cpu: CpuLevel,
}

impl Default for DisasmOptions {
    fn default() -> Self {
        DisasmOptions {
            origin: 0,
            m8: true,
            x8: true,
            track: true,
            annotate: false,
            arch: Arch::W65816,
            cpu: CpuLevel::W65C816,
        }
    }
}

/// The text of the disassembly: a `.org`, width directives where they differ from the
/// assembler's default of 8 bits, and one instruction per line (lower case).
pub fn disassemble_bytes(bytes: &[u8], options: &DisasmOptions) -> String {
    disassemble_with(bytes, options, &Guide::default())
}

/// Names for addresses, applied to every disassembly: a label where an instruction starts at the
/// address, and the name in place of the address in the operand of a `jsr`, `jmp`, `jsl`, `jml`
/// or branch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Symbols {
    names: BTreeMap<u32, Vec<String>>,
}

impl Symbols {
    /// Read a symbol file: one `ADDRESS NAME` per line, the address in hex (`8000`, `$8000`,
    /// `0x8000`, or `BB:AAAA` as the emulators write it); `;` and `#` start a comment. An address
    /// of at most `$FFFF` is in the bank of the disassembly's origin.
    pub fn parse(text: &str, origin: u32) -> Result<Symbols, String> {
        let mut symbols = Symbols::default();
        let mut seen: BTreeMap<String, u32> = BTreeMap::new();
        for (number, line) in text.lines().enumerate() {
            let line = line.split([';', '#']).next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let bad = |what: &str| format!("symbol file line {}: {what}", number + 1);
            let mut words = line.split_whitespace();
            let (Some(address), Some(name), None) = (words.next(), words.next(), words.next())
            else {
                return Err(bad("expected `ADDRESS NAME`"));
            };
            let address = read_address(address, origin)
                .ok_or_else(|| bad(&format!("`{address}` is not a hex address")))?;
            let valid = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !valid {
                return Err(bad(&format!("`{name}` is not a name an assembler accepts")));
            }
            if let Some(other) = seen.insert(name.to_string(), address)
                && other != address
            {
                return Err(bad(&format!("`{name}` is given two addresses")));
            }
            let names = symbols.names.entry(address).or_default();
            if !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
        }
        Ok(symbols)
    }

    fn name_at(&self, address: u32) -> Option<&str> {
        self.names
            .get(&address)
            .and_then(|n| n.first())
            .map(String::as_str)
    }
}

/// An address in hex (`8000`, `$8000`, `0x8000`, `BB:AAAA`). One of at most `$FFFF` with no bank
/// is in the bank of `origin`.
fn read_address(word: &str, origin: u32) -> Option<u32> {
    let hex = word.replace(':', "");
    let hex = hex
        .strip_prefix('$')
        .or_else(|| hex.strip_prefix("0x"))
        .unwrap_or(&hex);
    let value = u32::from_str_radix(hex, 16)
        .ok()
        .filter(|v| *v <= 0xFF_FFFF)?;
    Some(if value <= 0xFFFF && !word.contains(':') {
        (origin & 0xFF_0000) | value
    } else {
        value
    })
}

/// Where a `jsr`, `jmp`, `jsl`, `jml` or branch goes, when its operand is the address itself.
fn target_of(mnemonic: Mnemonic, mode: Mode, text: &str) -> Option<u32> {
    let wanted = match mode {
        Mode::Absolute => matches!(mnemonic, Mnemonic::JSR | Mnemonic::JMP),
        Mode::Long => matches!(mnemonic, Mnemonic::JSL | Mnemonic::JML),
        Mode::Relative | Mode::RelativeLong => true,
        _ => false,
    };
    let operand = text.split_once(' ')?.1.strip_prefix('$')?;
    (wanted && operand.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(operand, 16).ok())
        .flatten()
}

/// What a range of the bytes is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Instructions.
    Code,
    /// Single bytes (`.db`).
    Bytes,
    /// Little-endian 16-bit words (`.dw`).
    Words,
    /// Text: printable runs are written as a quoted string.
    Text,
}

/// Which ranges of the bytes are code and which are data.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Map {
    /// First and last address (both included) and what is there.
    ranges: Vec<(u32, u32, Kind)>,
}

impl Map {
    /// Read a map file: one `START-END KIND` per line, the addresses in hex as in a symbol file
    /// and both included, the kind one of `code`, `bytes` (or `data`), `words`, `string`; `;` and
    /// `#` start a comment. Ranges may not overlap.
    pub fn parse(text: &str, origin: u32) -> Result<Map, String> {
        let mut map = Map::default();
        for (number, line) in text.lines().enumerate() {
            let line = line.split([';', '#']).next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let bad = |what: &str| format!("map file line {}: {what}", number + 1);
            let mut words = line.split_whitespace();
            let (Some(range), Some(kind), None) = (words.next(), words.next(), words.next()) else {
                return Err(bad("expected `START-END KIND`"));
            };
            let (Some(first), Some(last)) = range
                .split_once('-')
                .map(|(f, l)| (read_address(f, origin), read_address(l, origin)))
                .unwrap_or((None, None))
            else {
                return Err(bad(&format!("`{range}` is not `START-END` in hex")));
            };
            if last < first {
                return Err(bad(&format!("`{range}` ends before it starts")));
            }
            let kind = match kind.to_ascii_lowercase().as_str() {
                "code" => Kind::Code,
                "bytes" | "data" => Kind::Bytes,
                "words" => Kind::Words,
                "string" | "text" => Kind::Text,
                _ => {
                    return Err(bad(&format!(
                        "`{kind}` is not one of code, bytes, words, string"
                    )));
                }
            };
            if map.ranges.iter().any(|&(f, l, _)| first <= l && f <= last) {
                return Err(bad(&format!("`{range}` overlaps an earlier range")));
            }
            map.ranges.push((first, last, kind));
        }
        Ok(map)
    }
}

/// What is known about the bytes besides the CPU: names, which ranges are data, and where code
/// starts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Guide {
    pub symbols: Symbols,
    pub map: Map,
    /// Where code is known to start. With any, only what can be reached from them (by following
    /// branches, jumps and calls) and what the map says is code is decoded as instructions; the
    /// rest is data. An address of at most `$FFFF` is in the bank of the origin.
    pub entries: Vec<u32>,
}

/// One decoded instruction.
struct Decoded {
    len: usize,
    m8: bool,
    x8: bool,
    opcode: u8,
    text: String,
}

/// Why no instruction could be read at an offset.
enum Skip {
    /// It runs past the end of the bytes.
    Truncated,
    /// Not an opcode of this CPU, or it would cover data.
    Other,
}

/// The widths after an instruction: `REP` and `SEP` change them.
fn widths_after(opcode: u8, operand: Option<u8>, m8: bool, x8: bool) -> (bool, bool) {
    let (mnemonic, _) = OPCODES[usize::from(opcode)];
    let (Some(mask), true) = (operand, matches!(mnemonic, Mnemonic::REP | Mnemonic::SEP)) else {
        return (m8, x8);
    };
    let set = mnemonic == Mnemonic::SEP;
    (
        if mask & 0x20 != 0 { set } else { m8 },
        if mask & 0x10 != 0 { set } else { x8 },
    )
}

/// [`disassemble_bytes`] with names for addresses, a map of code and data, and entry points.
pub fn disassemble_with(bytes: &[u8], options: &DisasmOptions, guide: &Guide) -> String {
    if options.arch != Arch::W65816 {
        return disassemble_other(bytes, options);
    }
    let symbols = &guide.symbols;
    let classic = options.cpu < CpuLevel::W65C816;
    let n = bytes.len();
    let origin = options.origin;
    let address_of = |at: usize| origin.wrapping_add(at as u32) & 0xFF_FFFF;
    let offset_of = |address: u32| (address.wrapping_sub(origin) & 0xFF_FFFF) as usize;
    let start = if classic {
        (true, true)
    } else {
        (options.m8, options.x8)
    };

    // What the map says about each byte, and where code is taken to be.
    let mut kind: Vec<Option<Kind>> = vec![None; n];
    for &(first, last, k) in &guide.map.ranges {
        let at = offset_of(first);
        for i in 0..=(last - first) as usize {
            match kind.get_mut(at + i) {
                Some(slot) => *slot = Some(k),
                None => break,
            }
        }
    }
    let by_entries = !guide.entries.is_empty();
    let is_data = |i: usize| matches!(kind[i], Some(Kind::Bytes | Kind::Words | Kind::Text));
    let is_code = |i: usize| match kind[i] {
        Some(k) => k == Kind::Code,
        None => !by_entries,
    };

    let decode = |at: usize, m8: bool, x8: bool| -> Result<Decoded, Skip> {
        let opcode = bytes[at];
        if classic && !options.cpu.has(opcode) {
            return Err(Skip::Other);
        }
        let len = usize::from(length(opcode, m8, x8));
        if at + len > n {
            return Err(Skip::Truncated);
        }
        if (at..at + len).any(is_data) {
            return Err(Skip::Other);
        }
        let address = address_of(at);
        let (text, _) = m65c816_isa::disasm::disassemble(
            |a| {
                // The bytes of this instruction, by how far in they are: a program counter that
                // wraps at the end of a bank (an instruction across $xxFFFF) still reads on.
                let i = at + (a.wrapping_sub(address) & 0xFFFF) as usize;
                bytes.get(i).copied().unwrap_or(0)
            },
            address,
            m8,
            x8,
        );
        Ok(Decoded {
            len,
            m8,
            x8,
            opcode,
            text: text.to_ascii_lowercase(),
        })
    };
    let step = |ins: &Decoded, at: usize| -> (bool, bool) {
        if classic || !options.track {
            return (ins.m8, ins.x8);
        }
        widths_after(ins.opcode, bytes.get(at + 1).copied(), ins.m8, ins.x8)
    };

    // Which offsets start an instruction, and the bytes they cover.
    let mut found: BTreeMap<usize, Decoded> = BTreeMap::new();
    let mut covered = vec![false; n];
    let mut record = |found: &mut BTreeMap<usize, Decoded>, at: usize, m8, x8| {
        let ins = decode(at, m8, x8)?;
        if (at..at + ins.len).any(|i| covered[i]) {
            return Err(Skip::Other);
        }
        covered[at..at + ins.len].fill(true);
        found.insert(at, ins);
        Ok(())
    };
    // From the entry points: follow what the code does.
    let mut work: Vec<(usize, bool, bool)> = guide
        .entries
        .iter()
        .map(|&e| {
            let e = if e <= 0xFFFF {
                (origin & 0xFF_0000) | e
            } else {
                e
            };
            (offset_of(e), start.0, start.1)
        })
        .collect();
    while let Some((mut at, mut m8, mut x8)) = work.pop() {
        while at < n && !found.contains_key(&at) {
            if record(&mut found, at, m8, x8).is_err() {
                break;
            }
            let ins = &found[&at];
            let len = ins.len;
            (m8, x8) = step(ins, at);
            let (mnemonic, mode) = OPCODES[usize::from(ins.opcode)];
            if let Some(target) = target_of(mnemonic, mode, &ins.text) {
                let target = if mode == Mode::Long {
                    target
                } else {
                    (address_of(at) & 0xFF_0000) | target
                };
                let to = offset_of(target);
                if to < n {
                    work.push((to, m8, x8));
                }
            }
            if matches!(
                mnemonic,
                Mnemonic::RTS
                    | Mnemonic::RTL
                    | Mnemonic::RTI
                    | Mnemonic::STP
                    | Mnemonic::BRK
                    | Mnemonic::BRA
                    | Mnemonic::BRL
                    | Mnemonic::JMP
                    | Mnemonic::JML
            ) {
                break;
            }
            at += len;
        }
    }
    // Then every range that is code, front to back (the whole thing, with no entries).
    let (mut m8, mut x8) = start;
    let mut at = 0;
    while at < n {
        if let Some(ins) = found.get(&at) {
            (m8, x8) = step(ins, at);
            at += ins.len;
        } else if !is_code(at) {
            at += 1;
        } else {
            match record(&mut found, at, m8, x8) {
                Ok(()) => {
                    let ins = &found[&at];
                    (m8, x8) = step(ins, at);
                    at += ins.len;
                }
                // A last instruction cut short: the rest is data.
                Err(Skip::Truncated) => break,
                Err(Skip::Other) => at += 1,
            }
        }
    }

    // The text.
    let mut head = String::new();
    let mut out = String::new();
    // Names used as operands, and the addresses a line starts at: a name whose address is not
    // one of them is defined at the top as an equate.
    let mut used: BTreeMap<u32, String> = BTreeMap::new();
    let mut starts: Vec<u32> = Vec::new();
    match options.cpu {
        CpuLevel::Nmos6502 => head.push_str(".p02\n"),
        CpuLevel::Cmos65C02 => head.push_str(".pc02\n"),
        _ => {}
    }
    if classic {
        let _ = writeln!(head, ".org ${:04X}", origin & 0xFFFF);
    } else {
        let _ = writeln!(head, ".org ${:06X}", origin);
    }
    if !start.0 {
        out.push_str(".a16\n");
    }
    if !start.1 {
        out.push_str(".i16\n");
    }
    // What the assembler takes the widths to be: it follows `REP` and `SEP` as it reads.
    let mut belief = start;
    let mut first = true;
    let mut at = 0;
    while at < n {
        let address = address_of(at);
        let named = symbols.names.get(&address);
        starts.push(address);
        for name in named.into_iter().flatten() {
            let _ = writeln!(out, "{name}:");
        }
        if let Some(ins) = found.get(&at) {
            let (mnemonic, mode) = OPCODES[usize::from(ins.opcode)];
            if !classic {
                // A label that only other code reaches gets its widths said: the assembler does
                // not know them there.
                let say = named.is_some() && !first;
                if belief.0 != ins.m8 || (say && mode == Mode::ImmediateM) {
                    out.push_str(if ins.m8 { ".a8\n" } else { ".a16\n" });
                    belief.0 = ins.m8;
                }
                if belief.1 != ins.x8 || (say && mode == Mode::ImmediateX) {
                    out.push_str(if ins.x8 { ".i8\n" } else { ".i16\n" });
                    belief.1 = ins.x8;
                }
            }
            first = false;
            let mut text = ins.text.clone();
            if let Some(target) = target_of(mnemonic, mode, &text) {
                // An operand of at most 16 bits is in the bank the instruction is in.
                let target = if mode == Mode::Long {
                    target
                } else {
                    (address & 0xFF_0000) | target
                };
                if let Some(name) = symbols.name_at(target) {
                    text = format!("{} {name}", text.split(' ').next().unwrap_or(""));
                    used.insert(target, name.to_string());
                }
            }
            if options.annotate {
                let hex: Vec<String> = bytes[at..at + ins.len]
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect();
                let _ = writeln!(out, "    {text:<20} ; {address:06X}: {}", hex.join(" "));
            } else {
                let _ = writeln!(out, "    {text}");
            }
            if !classic {
                belief = widths_after(ins.opcode, bytes.get(at + 1).copied(), belief.0, belief.1);
            }
            at += ins.len;
            continue;
        }
        // Data, up to the next instruction, change of kind or name.
        first = false;
        let effective = |i: usize| match kind[i] {
            Some(k @ (Kind::Words | Kind::Text)) => k,
            _ => Kind::Bytes,
        };
        let this = effective(at);
        let limit = match this {
            Kind::Words => 16,
            Kind::Text => 32,
            _ => 8,
        };
        let mut end = at + 1;
        while end < n
            && end - at < limit
            && !found.contains_key(&end)
            && effective(end) == this
            && !symbols.names.contains_key(&address_of(end))
        {
            end += 1;
        }
        let chunk = &bytes[at..end];
        let hex = |b: &u8| format!("${b:02X}");
        let mut lines: Vec<String> = Vec::new();
        match this {
            Kind::Words => {
                let words: Vec<String> = chunk
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&w| format!("${:04X}", u16::from_le_bytes(w)))
                    .collect();
                if !words.is_empty() {
                    lines.push(format!(".dw {}", words.join(", ")));
                }
                if chunk.len() % 2 == 1 {
                    lines.push(format!(".db {}", hex(&chunk[chunk.len() - 1])));
                }
            }
            Kind::Text => {
                let mut items: Vec<String> = Vec::new();
                let mut quoted = String::new();
                for &b in chunk {
                    if (0x20..0x7F).contains(&b) && b != b'"' && b != b'\\' {
                        quoted.push(char::from(b));
                    } else {
                        if !quoted.is_empty() {
                            items.push(format!("\"{}\"", std::mem::take(&mut quoted)));
                        }
                        items.push(hex(&b));
                    }
                }
                if !quoted.is_empty() {
                    items.push(format!("\"{quoted}\""));
                }
                lines.push(format!(".db {}", items.join(", ")));
            }
            _ => {
                let items: Vec<String> = chunk.iter().map(hex).collect();
                lines.push(format!(".db {}", items.join(", ")));
            }
        }
        for (i, line) in lines.iter().enumerate() {
            if options.annotate && i == 0 {
                let _ = writeln!(out, "    {line:<20} ; {address:06X}");
            } else {
                let _ = writeln!(out, "    {line}");
            }
        }
        at = end;
    }
    for (address, name) in &used {
        if !starts.contains(address) {
            let _ = writeln!(head, "{name} = ${address:06X}");
        }
    }
    head + &out
}

/// The SPC700 or Super FX: a sweep with no state but the address.
fn disassemble_other(bytes: &[u8], options: &DisasmOptions) -> String {
    let mut out = String::new();
    let (name, width) = match options.arch {
        Arch::Spc700 => ("spc700", 4),
        _ => ("superfx", 6),
    };
    let _ = writeln!(out, ".arch {name}");
    let _ = writeln!(out, ".org ${:0width$X}", options.origin);
    let mut at = 0usize;
    while at < bytes.len() {
        let address = options.origin.wrapping_add(at as u32);
        let rest = &bytes[at..];
        let found = match options.arch {
            Arch::Spc700 => spc700::disassemble(rest, address),
            _ => superfx::disassemble(rest, address),
        };
        let Some((text, len)) = found else {
            let rest: Vec<String> = rest.iter().map(|b| format!("${b:02X}")).collect();
            let _ = writeln!(out, "    .db {}", rest.join(", "));
            break;
        };
        if options.annotate {
            let hex: Vec<String> = rest[..len].iter().map(|b| format!("{b:02X}")).collect();
            let _ = writeln!(
                out,
                "    {text:<24} ; {address:0width$X}: {}",
                hex.join(" ")
            );
        } else {
            let _ = writeln!(out, "    {text}");
        }
        at += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_program() {
        let text = disassemble_bytes(
            &[0x18, 0xFB, 0xC2, 0x30, 0xA9, 0x34, 0x12, 0x60],
            &DisasmOptions {
                origin: 0x8000,
                ..Default::default()
            },
        );
        assert_eq!(
            text,
            ".org $008000\n    clc\n    xce\n    rep #$30\n    lda #$1234\n    rts\n"
        );
    }

    #[test]
    fn a_6502_has_no_rep_and_sep() {
        // Issue #38: `ldx #$C2` is two bytes, and $E2 after it is not a SEP that widens anything.
        let bytes = [0xA9, 0x01, 0xA9, 0xC2, 0xA9, 0xE2, 0xAD, 0x00, 0x20, 0x60];
        let text = disassemble_bytes(
            &bytes,
            &DisasmOptions {
                origin: 0x0400,
                cpu: CpuLevel::Nmos6502,
                ..Default::default()
            },
        );
        assert_eq!(
            text,
            ".p02\n.org $0400\n    lda #$01\n    lda #$c2\n    lda #$e2\n    lda $2000\n    rts\n"
        );
    }

    #[test]
    fn opcodes_a_6502_lacks_are_data_and_a_65c02_has_bra() {
        let bytes = [0x80, 0x00, 0xDA];
        let nmos = disassemble_bytes(
            &bytes,
            &DisasmOptions {
                cpu: CpuLevel::Nmos6502,
                ..Default::default()
            },
        );
        // $80 is `bra` only on a 65C02; `brk` takes its signature byte.
        assert_eq!(nmos, ".p02\n.org $0000\n    .db $80\n    brk #$da\n");
        let cmos = disassemble_bytes(
            &bytes,
            &DisasmOptions {
                cpu: CpuLevel::Cmos65C02,
                ..Default::default()
            },
        );
        assert_eq!(cmos, ".pc02\n.org $0000\n    bra $0002\n    phx\n");
    }

    #[test]
    fn symbols_name_labels_and_branch_and_call_targets() {
        let symbols = Symbols::parse(
            "; a comment\n8000 Start\n00:8002 Loop # more\n$9000 Hw\n",
            0x8000,
        )
        .unwrap();
        // Start: lda #1 / Loop: bne Loop / jsr Hw / jmp Start
        let bytes = [0xA9, 0x01, 0xD0, 0xFE, 0x20, 0x00, 0x90, 0x4C, 0x00, 0x80];
        let text = disassemble_with(
            &bytes,
            &DisasmOptions {
                origin: 0x8000,
                ..Default::default()
            },
            &Guide {
                symbols,
                ..Default::default()
            },
        );
        assert_eq!(
            text,
            ".org $008000\nHw = $009000\nStart:\n    lda #$01\nLoop:\n    bne Loop\n    jsr Hw\n    jmp Start\n"
        );
    }

    /// `jsr Sub` / `jmp End` / "Hello", 0 / two words / `Sub: lda #1 ; rts` / `End: rts`.
    const MIXED: [u8; 20] = [
        0x20, 0x10, 0x80, 0x4C, 0x13, 0x80, 0x48, 0x65, 0x6C, 0x6C, 0x6F, 0x00, 0x34, 0x12, 0x78,
        0x56, 0xA9, 0x01, 0x60, 0x60,
    ];

    fn mixed(guide: &Guide) -> String {
        disassemble_with(
            &MIXED,
            &DisasmOptions {
                origin: 0x8000,
                ..Default::default()
            },
            guide,
        )
    }

    #[test]
    fn a_map_writes_data_as_data() {
        let map = Map::parse("; strings\n8006-800B string\n800C-800F words\n", 0x8000).unwrap();
        let text = mixed(&Guide {
            map,
            ..Default::default()
        });
        assert_eq!(
            text,
            ".org $008000\n    jsr $8010\n    jmp $8013\n    .db \"Hello\", $00\n    .dw $1234, $5678\n    lda #$01\n    rts\n    rts\n"
        );
    }

    #[test]
    fn entry_points_leave_what_nothing_reaches_as_data() {
        // Without them the sweep reads "Hello" as instructions; from the entry only the code that
        // is reached is, and the bytes between are data.
        let text = mixed(&Guide {
            entries: vec![0x8000],
            ..Default::default()
        });
        assert_eq!(
            text,
            ".org $008000\n    jsr $8010\n    jmp $8013\n    .db $48, $65, $6C, $6C, $6F, $00, $34, $12\n    .db $78, $56\n    lda #$01\n    rts\n    rts\n"
        );
        assert!(!mixed(&Guide::default()).contains(".db"));
    }

    #[test]
    fn code_that_is_only_reached_by_a_call_is_found_and_named() {
        let symbols = Symbols::parse("8010 Sub\n8013 End\n", 0x8000).unwrap();
        let text = mixed(&Guide {
            symbols,
            entries: vec![0x8000],
            ..Default::default()
        });
        assert!(text.contains("    jsr Sub\n    jmp End\n"), "{text}");
        assert!(
            text.contains("Sub:\n.a8\n    lda #$01\n    rts\nEnd:\n    rts\n"),
            "{text}"
        );
    }

    #[test]
    fn the_widths_follow_each_path_from_its_entry() {
        // $8000 enters with 8 bits; $8004 is entered after a `rep`, so its immediate is 16 bits.
        let bytes = [0xA9, 0x01, 0x60, 0xEA, 0xC2, 0x20, 0xA9, 0x34, 0x12, 0x60];
        let text = disassemble_with(
            &bytes,
            &DisasmOptions::default(),
            &Guide {
                entries: vec![0, 4],
                ..Default::default()
            },
        );
        assert_eq!(
            text,
            ".org $000000\n    lda #$01\n    rts\n    .db $EA\n    rep #$20\n    lda #$1234\n    rts\n"
        );
    }

    #[test]
    fn a_bad_map_file_is_explained() {
        for (text, wanted) in [
            ("8000-8fff\n", "expected `START-END KIND`"),
            ("8000 code\n", "not `START-END`"),
            ("8000-90zz code\n", "not `START-END`"),
            ("9000-8000 code\n", "ends before it starts"),
            ("8000-8fff stuff\n", "not one of code"),
            ("8000-8fff code\n8800-9000 bytes\n", "overlaps"),
        ] {
            let e = Map::parse(text, 0).unwrap_err();
            assert!(e.contains(wanted) && e.contains("line"), "{e}");
        }
    }

    #[test]
    fn a_bad_symbol_file_is_explained() {
        for (text, wanted) in [
            ("8000\n", "expected `ADDRESS NAME`"),
            ("zz name\n", "not a hex address"),
            ("8000 1bad\n", "not a name"),
            ("8000 a\n9000 a\n", "two addresses"),
        ] {
            let e = Symbols::parse(text, 0).unwrap_err();
            assert!(e.contains(wanted) && e.contains("line"), "{e}");
        }
    }

    #[test]
    fn starting_widths_are_declared() {
        let text = disassemble_bytes(
            &[0xA9, 0x34, 0x12],
            &DisasmOptions {
                m8: false,
                x8: false,
                ..Default::default()
            },
        );
        assert_eq!(text, ".org $000000\n.a16\n.i16\n    lda #$1234\n");
    }

    #[test]
    fn without_tracking_the_widths_stay() {
        let bytes = [0xC2, 0x20, 0xA9, 0x01, 0x02];
        let off = disassemble_bytes(
            &bytes,
            &DisasmOptions {
                track: false,
                ..Default::default()
            },
        );
        assert!(
            off.contains("lda #$01\n") && off.contains("    .db $02"),
            "{off}"
        );
    }

    #[test]
    fn a_cut_short_instruction_becomes_data() {
        let text = disassemble_bytes(&[0xEA, 0xAD, 0x00], &DisasmOptions::default());
        assert_eq!(text, ".org $000000\n    nop\n    .db $AD, $00\n");
    }

    #[test]
    fn annotations_show_address_and_bytes() {
        let text = disassemble_bytes(
            &[0xA9, 0x12],
            &DisasmOptions {
                origin: 0x8000,
                annotate: true,
                ..Default::default()
            },
        );
        assert!(
            text.contains("lda #$12") && text.contains("; 008000: A9 12"),
            "{text}"
        );
    }

    #[test]
    fn an_empty_input_is_just_the_origin() {
        assert_eq!(
            disassemble_bytes(&[], &DisasmOptions::default()),
            ".org $000000\n"
        );
    }
}
