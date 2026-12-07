//! Encoding: `(mnemonic, addressing mode, operand)` to the instruction's bytes.
//!
//! This is the inverse of [`m65c816_isa::opcodes::OPCODES`], using the ISA crate's
//! `opcode_for` reverse lookup.

use m65c816_isa::opcodes::{Mnemonic, Mode, length, opcode_for};

/// An encoded instruction: one to four bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Encoded {
    bytes: [u8; 4],
    len: u8,
}

impl Encoded {
    pub fn as_slice(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    pub fn len(&self) -> usize {
        usize::from(self.len)
    }

    /// Never true: an instruction has at least its opcode.
    pub fn is_empty(&self) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EncodeError {
    #[error("{0:?} has no {1:?} form")]
    NoSuchInstruction(Mnemonic, Mode),
    #[error("operand {value} does not fit in {bytes} byte(s)")]
    OperandOutOfRange { value: i64, bytes: u8 },
}

/// Encode one instruction.
///
/// `operand` is the final value, already resolved:
/// * implied and accumulator forms: must be `0`;
/// * [`Mode::Relative`] and [`Mode::RelativeLong`]: the signed displacement from the *next*
///   instruction (the caller does the address arithmetic);
/// * [`Mode::BlockMove`]: the two operand bytes as a little-endian word (first byte in the low
///   half; the source-order `MVN src,dst` swap is the caller's business);
/// * everything else: the value, which must fit the operand's width (signed or unsigned).
///
/// `m8` and `x8` say whether the accumulator and index registers are 8 bits wide: they size
/// [`Mode::ImmediateM`] and [`Mode::ImmediateX`].
pub fn encode(
    mnemonic: Mnemonic,
    mode: Mode,
    operand: i64,
    m8: bool,
    x8: bool,
) -> Result<Encoded, EncodeError> {
    let opcode =
        opcode_for(mnemonic, mode).ok_or(EncodeError::NoSuchInstruction(mnemonic, mode))?;
    let size = length(opcode, m8, x8) - 1;
    let fits = match (mode, size) {
        (_, 0) => operand == 0,
        (Mode::Relative, _) => i8::try_from(operand).is_ok(),
        (Mode::RelativeLong, _) => i16::try_from(operand).is_ok(),
        _ => {
            let bits = 8 * u32::from(size);
            (-(1i64 << (bits - 1))..(1i64 << bits)).contains(&operand)
        }
    };
    if !fits {
        return Err(EncodeError::OperandOutOfRange {
            value: operand,
            bytes: size,
        });
    }
    let mut bytes = [0u8; 4];
    bytes[0] = opcode;
    bytes[1..].copy_from_slice(&operand.to_le_bytes()[..3]);
    Ok(Encoded {
        bytes,
        len: size + 1,
    })
}
