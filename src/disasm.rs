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
    disassemble_with(bytes, options, &Symbols::default())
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
            let hex = address.replace(':', "");
            let hex = hex
                .strip_prefix('$')
                .or_else(|| hex.strip_prefix("0x"))
                .unwrap_or(&hex);
            let value = u32::from_str_radix(hex, 16)
                .ok()
                .filter(|v| *v <= 0xFF_FFFF)
                .ok_or_else(|| bad(&format!("`{address}` is not a hex address")))?;
            let valid = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !valid {
                return Err(bad(&format!("`{name}` is not a name an assembler accepts")));
            }
            let address = if value <= 0xFFFF && !address.contains(':') {
                (origin & 0xFF_0000) | value
            } else {
                value
            };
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

/// [`disassemble_bytes`] with names for addresses.
pub fn disassemble_with(bytes: &[u8], options: &DisasmOptions, symbols: &Symbols) -> String {
    if options.arch != Arch::W65816 {
        return disassemble_other(bytes, options);
    }
    let classic = options.cpu < CpuLevel::W65C816;
    let mut head = String::new();
    let mut out = String::new();
    // Names used as operands, and where the instructions are: a name whose address is not an
    // instruction in the bytes is defined at the top as an equate.
    let mut used: BTreeMap<u32, String> = BTreeMap::new();
    let mut starts: Vec<u32> = Vec::new();
    match options.cpu {
        CpuLevel::Nmos6502 => head.push_str(".p02\n"),
        CpuLevel::Cmos65C02 => head.push_str(".pc02\n"),
        _ => {}
    }
    if classic {
        let _ = writeln!(head, ".org ${:04X}", options.origin & 0xFFFF);
    } else {
        let _ = writeln!(head, ".org ${:06X}", options.origin);
    }
    let (mut m8, mut x8) = if classic {
        (true, true)
    } else {
        (options.m8, options.x8)
    };
    if !m8 {
        out.push_str(".a16\n");
    }
    if !x8 {
        out.push_str(".i16\n");
    }
    let mut at = 0usize;
    while at < bytes.len() {
        let address = options.origin.wrapping_add(at as u32) & 0xFF_FFFF;
        let opcode = bytes[at];
        if classic && !options.cpu.has(opcode) {
            // Not an instruction of this CPU: a byte of data.
            let _ = writeln!(out, "    .db ${opcode:02X}");
            at += 1;
            continue;
        }
        let len = usize::from(length(opcode, m8, x8));
        if at + len > bytes.len() {
            // Cut short: the rest is data.
            let rest: Vec<String> = bytes[at..].iter().map(|b| format!("${b:02X}")).collect();
            let _ = writeln!(out, "    .db {}", rest.join(", "));
            break;
        }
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
        let mut text = text.to_ascii_lowercase();
        starts.push(address);
        for name in symbols.names.get(&address).into_iter().flatten() {
            let _ = writeln!(out, "{name}:");
        }
        let (mnemonic, mode) = OPCODES[usize::from(opcode)];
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
            let hex: Vec<String> = bytes[at..at + len]
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect();
            let _ = writeln!(out, "    {text:<20} ; {address:06X}: {}", hex.join(" "));
        } else {
            let _ = writeln!(out, "    {text}");
        }
        if !classic && matches!(mnemonic, Mnemonic::REP | Mnemonic::SEP) {
            let set = mnemonic == Mnemonic::SEP;
            let mask = bytes[at + 1];
            if options.track {
                if mask & 0x20 != 0 {
                    m8 = set;
                }
                if mask & 0x10 != 0 {
                    x8 = set;
                }
            } else {
                // The widths are held fixed here, but the assembler follows `rep` and `sep`: say
                // again what they are, so that the text assembles to the same bytes.
                if mask & 0x20 != 0 {
                    out.push_str(if m8 { ".a8\n" } else { ".a16\n" });
                }
                if mask & 0x10 != 0 {
                    out.push_str(if x8 { ".i8\n" } else { ".i16\n" });
                }
            }
        }
        at += len;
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
            &symbols,
        );
        assert_eq!(
            text,
            ".org $008000\nHw = $009000\nStart:\n    lda #$01\nLoop:\n    bne Loop\n    jsr Hw\n    jmp Start\n"
        );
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
