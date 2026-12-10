//! Disassembling a block of bytes into source that assembles back to the same bytes.
//!
//! Linear sweep: it cannot tell code from data, so it reads instructions front to back. The
//! 65C816's immediate operands are 1 or 2 bytes by the M and X flags, so the sweep follows `REP` and
//! `SEP` (as the assembler does) and writes `.a8`/`.a16`/`.i8`/`.i16` when the widths change
//! other than through those. A final instruction cut short by the end of the bytes becomes `.db`.

use std::fmt::Write;

use m65c816_isa::opcodes::{Mnemonic, OPCODES, length};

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
        }
    }
}

/// The text of the disassembly: a `.org`, width directives where they differ from the
/// assembler's default of 8 bits, and one instruction per line (lower case).
pub fn disassemble_bytes(bytes: &[u8], options: &DisasmOptions) -> String {
    if options.arch != Arch::W65816 {
        return disassemble_other(bytes, options);
    }
    let mut out = String::new();
    let _ = writeln!(out, ".org ${:06X}", options.origin);
    let (mut m8, mut x8) = (options.m8, options.x8);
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
        let text = text.to_ascii_lowercase();
        if options.annotate {
            let hex: Vec<String> = bytes[at..at + len]
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect();
            let _ = writeln!(out, "    {text:<20} ; {address:06X}: {}", hex.join(" "));
        } else {
            let _ = writeln!(out, "    {text}");
        }
        let (mnemonic, _) = OPCODES[usize::from(opcode)];
        if matches!(mnemonic, Mnemonic::REP | Mnemonic::SEP) {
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
    out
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
