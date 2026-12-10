//! How many clock cycles an instruction takes, worked out by running it on the CPU model
//! (`m65c816`) rather than from a table that could disagree with it.
//!
//! The time of an instruction depends on things only known when it runs: whether a branch is
//! taken, whether an indexed access crosses a page, whether the direct page register's low byte is
//! zero. So each instruction has a best case and a worst case: the fewest and the most cycles over
//! a set of situations that between them reach each of those. The widths of the accumulator and the
//! index registers (which the flow analysis knows) are fixed for each question.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use m65c816::{Cpu, RamBus, flags};

/// The fewest and the most cycles one instruction can take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cycles {
    pub best: u8,
    pub worst: u8,
}

struct Workshop {
    bus: RamBus,
    known: HashMap<(u8, bool, bool, bool), Cycles>,
}

fn workshop() -> &'static Mutex<Workshop> {
    static SHOP: OnceLock<Mutex<Workshop>> = OnceLock::new();
    SHOP.get_or_init(|| {
        Mutex::new(Workshop {
            bus: RamBus::new(),
            known: HashMap::new(),
        })
    })
}

/// The cycles of the instruction that starts with `opcode`: with the accumulator 8 bits wide
/// (`m8`), the index registers 8 bits wide (`x8`), in emulation mode (`emulation`; then both are 8
/// bits whatever is said).
#[must_use]
pub fn of_opcode(opcode: u8, m8: bool, x8: bool, emulation: bool) -> Cycles {
    // `WAI` and `STP` stop the clock until something outside happens: three cycles to get there.
    if opcode == 0xCB || opcode == 0xDB {
        return Cycles { best: 3, worst: 3 };
    }
    let (m8, x8) = (m8 || emulation, x8 || emulation);
    let key = (opcode, m8, x8, emulation);
    let mut shop = workshop().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = shop.known.get(&key) {
        return *found;
    }
    let mut best = u8::MAX;
    let mut worst = 0u8;
    for scenario in 0..32u32 {
        let (high_flags, wide_regs, d_low, near_page_end, big_operand) = (
            scenario & 1 != 0,
            scenario & 2 != 0,
            scenario & 4 != 0,
            scenario & 8 != 0,
            scenario & 16 != 0,
        );
        let pc: u16 = if near_page_end { 0x80FD } else { 0x8000 };
        let operand = if big_operand { 0x7F } else { 0x00 };
        let at = 0x8000usize.min(pc as usize);
        let at = if near_page_end { 0x80FD } else { at };
        for (i, byte) in [opcode, operand, operand, operand].iter().enumerate() {
            shop.bus.memory[at + i] = *byte;
        }
        let mut cpu = Cpu::new();
        let r = &mut cpu.regs;
        r.e = emulation;
        r.pc = pc;
        r.pbr = 0;
        r.dbr = 0;
        r.d = u16::from(d_low);
        r.s = 0x01FF;
        r.p = 0;
        r.set_flag(flags::MEMORY, m8);
        r.set_flag(flags::INDEX, x8);
        if high_flags {
            r.p |= flags::NEGATIVE | flags::OVERFLOW | flags::ZERO | flags::CARRY;
        }
        if wide_regs {
            r.a = 0xFFFF;
            r.x = if x8 { 0xFF } else { 0xFFFF };
            r.y = r.x;
        }
        let taken = cpu.step(&mut shop.bus);
        let taken = u8::try_from(taken).unwrap_or(u8::MAX);
        best = best.min(taken);
        worst = worst.max(taken);
        for i in 0..4 {
            shop.bus.memory[at + i] = 0;
        }
    }
    let found = Cycles { best, worst };
    shop.known.insert(key, found);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native(opcode: u8, m8: bool, x8: bool) -> (u8, u8) {
        let c = of_opcode(opcode, m8, x8, false);
        (c.best, c.worst)
    }

    #[test]
    fn simple_instructions() {
        assert_eq!(native(0xEA, true, true), (2, 2)); // nop
        assert_eq!(native(0x20, true, true), (6, 6)); // jsr abs
        assert_eq!(native(0x22, true, true), (8, 8)); // jsl
        assert_eq!(native(0x60, true, true), (6, 6)); // rts
        assert_eq!(native(0x6B, true, true), (6, 6)); // rtl
        assert_eq!(native(0x54, true, true).0, 7); // mvn, per byte
    }

    #[test]
    fn widths_change_the_time() {
        assert_eq!(native(0xA9, true, true), (2, 2)); // lda #imm, 8 bits
        assert_eq!(native(0xA9, false, true), (3, 3)); // 16 bits: one more
        assert_eq!(native(0xA2, true, false), (3, 3)); // ldx #imm, 16-bit index
        assert_eq!(native(0x48, true, true), (3, 3)); // pha
        assert_eq!(native(0x48, false, true), (4, 4));
    }

    #[test]
    fn best_and_worst_cases() {
        // A branch: 2 not taken, 3 taken; in emulation mode 4 when taken across a page.
        assert_eq!(native(0xD0, true, true), (2, 3));
        let emulated = of_opcode(0xD0, true, true, true);
        assert_eq!((emulated.best, emulated.worst), (2, 4));
        assert_eq!(native(0x80, true, true), (3, 3)); // bra
        // lda dp: one more when the direct page register's low byte is not zero.
        assert_eq!(native(0xA5, true, true), (3, 4));
        // lda abs,x: one more when the index crosses a page.
        let c = native(0xBD, true, true);
        assert_eq!(c.1, c.0 + 1);
    }

    #[test]
    fn wai_and_stp_and_emulation() {
        assert_eq!(native(0xCB, true, true), (3, 3));
        assert_eq!(native(0xDB, true, true), (3, 3));
        // Emulation mode holds both registers at 8 bits.
        let c = of_opcode(0xA9, false, false, true);
        assert_eq!((c.best, c.worst), (2, 2));
    }
}
