//! Running the unit tests of a program (`.test` ... `.endtest`) on the CPU model.

use m65c816::{Cpu, RamBus, flags};

use crate::asm::{Assembly, TestCase};

/// The most instructions one test may run (a test that loops forever fails).
const STEP_LIMIT: u32 = 1_000_000;

/// How one test came out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub name: String,
    /// What went wrong, one line each; empty if the test passed.
    pub failures: Vec<String>,
    pub cycles: u64,
}

/// Run every test of `assembly`.
#[must_use]
pub fn run(assembly: &Assembly) -> Vec<Outcome> {
    assembly.tests.iter().map(|t| one(assembly, t)).collect()
}

fn one(assembly: &Assembly, test: &TestCase) -> Outcome {
    let mut bus = RamBus::new();
    for seg in assembly.image.segments() {
        let at = seg.address as usize;
        bus.memory[at..at + seg.bytes.len()].copy_from_slice(&seg.bytes);
    }
    let mut cpu = Cpu::new();
    cpu.regs.e = false;
    cpu.regs.p = if test.wide {
        0
    } else {
        flags::MEMORY | flags::INDEX
    };
    cpu.regs.s = 0x01FF;
    cpu.regs.pbr = (test.start >> 16) as u8;
    cpu.regs.pc = (test.start & 0xFFFF) as u16;
    let end = test.end;
    let mut failures = Vec::new();
    let mut steps = 0;
    // A `jsr` or `jsl` to a routine placed right after the `.endtest` lands on the marker's own
    // address; that is a call, not the test running off its end.
    let mut called = false;
    while called || (u32::from(cpu.regs.pbr) << 16 | u32::from(cpu.regs.pc)) != end {
        if end == u32::MAX {
            failures.push("the test has no `.endtest`".into());
            break;
        }
        if steps >= STEP_LIMIT {
            failures.push(format!(
                "did not reach `.endtest` in {STEP_LIMIT} instructions"
            ));
            break;
        }
        let at = (u32::from(cpu.regs.pbr) << 16 | u32::from(cpu.regs.pc)) as usize;
        let opcode = bus.memory[at];
        cpu.step(&mut bus);
        called = matches!(opcode, 0x20 | 0x22 | 0xFC);
        steps += 1;
    }
    if failures.is_empty() {
        let r = &cpu.regs;
        for e in &test.expects {
            let at = e.address.map_or(0, |a| a as usize & 0xFF_FFFF);
            let got = match e.what.as_str() {
                "a" => i64::from(if r.flag(flags::MEMORY) {
                    r.a & 0xFF
                } else {
                    r.a
                }),
                "x" => i64::from(if r.flag(flags::INDEX) {
                    r.x & 0xFF
                } else {
                    r.x
                }),
                "y" => i64::from(if r.flag(flags::INDEX) {
                    r.y & 0xFF
                } else {
                    r.y
                }),
                "s" => i64::from(r.s),
                "d" => i64::from(r.d),
                "p" => i64::from(r.p),
                "dbr" => i64::from(r.dbr),
                "pbr" => i64::from(r.pbr),
                "pc" => i64::from(r.pc),
                "carry" => i64::from(r.flag(flags::CARRY)),
                "zero" => i64::from(r.flag(flags::ZERO)),
                "mem" => i64::from(bus.memory[at]),
                _ => i64::from(bus.memory[at]) | i64::from(bus.memory[(at + 1) & 0xFF_FFFF]) << 8,
            };
            if got != e.value {
                let line = assembly
                    .files
                    .get(e.loc.file.0 as usize)
                    .map_or(0, |f| f.line_col(u32::from(e.loc.range.start())).0);
                let what = match e.address {
                    Some(a) => format!("{}(${a:X})", e.what),
                    None => e.what.clone(),
                };
                failures.push(format!(
                    "line {line}: expected {what} = {}, got {got} (${got:X})",
                    e.value
                ));
            }
        }
    }
    Outcome {
        name: test.name.clone(),
        failures,
        cycles: cpu.cycles,
    }
}
