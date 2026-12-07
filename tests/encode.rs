use as65c816::encode::{EncodeError, encode};
use m65c816_isa::opcodes::opcode_for;
use m65c816_isa::opcodes::{Mnemonic, Mode, OPCODES, length};

const FLAGS: [(bool, bool); 4] = [(true, true), (true, false), (false, true), (false, false)];

/// The operand value that the table-driven decoder would read from `bytes[1..]`.
fn decode_operand(mode: Mode, bytes: &[u8], size: usize) -> i64 {
    match (mode, size) {
        (Mode::Relative, _) => i64::from(bytes[1] as i8),
        (Mode::RelativeLong, _) => i64::from(i16::from_le_bytes([bytes[1], bytes[2]])),
        _ => bytes[1..=size]
            .iter()
            .rev()
            .fold(0i64, |v, &b| v << 8 | i64::from(b)),
    }
}

/// Every opcode, in every M/X combination: decode with the table, encode, get the same bytes.
#[test]
fn every_opcode_round_trips() {
    for opcode in 0..=255u8 {
        let (mnemonic, mode) = OPCODES[opcode as usize];
        assert_eq!(opcode_for(mnemonic, mode), Some(opcode), "{opcode:02x}");
        for (m8, x8) in FLAGS {
            let bytes = [opcode, 0x34, 0x12, 0x56];
            let len = usize::from(length(opcode, m8, x8));
            let operand = if len == 1 {
                0
            } else {
                decode_operand(mode, &bytes, len - 1)
            };
            let encoded = encode(mnemonic, mode, operand, m8, x8).unwrap();
            assert_eq!(
                encoded.as_slice(),
                &bytes[..len],
                "{opcode:02x} m8={m8} x8={x8}"
            );
            assert_eq!(encoded.len(), len);
            assert!(!encoded.is_empty());
        }
    }
}

#[test]
fn immediates_are_sized_by_the_flags() {
    let lda = |m8| encode(Mnemonic::LDA, Mode::ImmediateM, 0x12, m8, true).unwrap();
    assert_eq!(lda(true).as_slice(), [0xA9, 0x12]);
    assert_eq!(lda(false).as_slice(), [0xA9, 0x12, 0x00]);
    let ldx = |x8| encode(Mnemonic::LDX, Mode::ImmediateX, 0x1234, true, x8);
    assert_eq!(ldx(false).unwrap().as_slice(), [0xA2, 0x34, 0x12]);
    assert_eq!(
        ldx(true),
        Err(EncodeError::OperandOutOfRange {
            value: 0x1234,
            bytes: 1
        })
    );
}

#[test]
fn operand_ranges() {
    let imm8 = |v| encode(Mnemonic::LDA, Mode::ImmediateM, v, true, true);
    assert_eq!(imm8(255).unwrap().as_slice(), [0xA9, 0xFF]);
    assert_eq!(imm8(-128).unwrap().as_slice(), [0xA9, 0x80]);
    assert!(imm8(256).is_err());
    assert!(imm8(-129).is_err());
    let long = |v| encode(Mnemonic::JSL, Mode::Long, v, true, true);
    assert_eq!(
        long(0xFF_FFFF).unwrap().as_slice(),
        [0x22, 0xFF, 0xFF, 0xFF]
    );
    assert!(long(0x100_0000).is_err());
}

#[test]
fn branches_take_signed_displacements() {
    let bra = |d| encode(Mnemonic::BRA, Mode::Relative, d, true, true);
    assert_eq!(bra(-2).unwrap().as_slice(), [0x80, 0xFE]);
    assert_eq!(bra(127).unwrap().as_slice(), [0x80, 0x7F]);
    assert!(bra(128).is_err());
    assert!(bra(-129).is_err());
    let brl = |d| encode(Mnemonic::BRL, Mode::RelativeLong, d, true, true);
    assert_eq!(brl(-3).unwrap().as_slice(), [0x82, 0xFD, 0xFF]);
    assert!(brl(32768).is_err());
    assert!(brl(-32769).is_err());
}

#[test]
fn implied_forms_take_no_operand() {
    assert_eq!(
        encode(Mnemonic::NOP, Mode::Implied, 0, true, true)
            .unwrap()
            .as_slice(),
        [0xEA]
    );
    for bad in [1, -1, 255, i64::MIN, i64::MAX] {
        assert!(
            encode(Mnemonic::NOP, Mode::Implied, bad, true, true).is_err(),
            "{bad}"
        );
        assert!(
            encode(Mnemonic::ASL, Mode::Accumulator, bad, true, true).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn impossible_instructions_are_refused() {
    assert_eq!(
        encode(Mnemonic::STA, Mode::ImmediateM, 0, true, true),
        Err(EncodeError::NoSuchInstruction(
            Mnemonic::STA,
            Mode::ImmediateM
        ))
    );
    assert_eq!(opcode_for(Mnemonic::STA, Mode::ImmediateM), None);
    let message = EncodeError::OperandOutOfRange {
        value: 300,
        bytes: 1,
    }
    .to_string();
    assert_eq!(message, "operand 300 does not fit in 1 byte(s)");
}
