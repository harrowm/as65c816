//! Assemble with the encoder, run on the `m65c816` emulator, check the result.

use as65c816_core::encode::encode;
use m65c816::{Cpu, RamBus};
use m65c816_isa::opcodes::{Mnemonic::*, Mode::*};

#[test]
fn encoded_program_runs() {
    // CLC / XCE / REP #$20 / LDA #$1234 / STA $10: native mode, 16-bit A, store.
    let program: Vec<u8> = [
        encode(CLC, Implied, 0, true, true),
        encode(XCE, Implied, 0, true, true),
        encode(REP, Immediate8, 0x20, true, true),
        encode(LDA, ImmediateM, 0x1234, false, true),
        encode(STA, Direct, 0x10, false, true),
    ]
    .into_iter()
    .flat_map(|e| e.unwrap().as_slice().to_vec())
    .collect();

    let mut bus = RamBus::new();
    bus.memory[0x200..0x200 + program.len()].copy_from_slice(&program);
    bus.memory[0xFFFC] = 0x00;
    bus.memory[0xFFFD] = 0x02;
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    for _ in 0..5 {
        cpu.step(&mut bus);
    }
    assert_eq!(&bus.memory[0x10..0x12], [0x34, 0x12]);
    assert_eq!(usize::from(cpu.regs.pc), 0x200 + program.len());
}
