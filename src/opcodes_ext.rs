//! Small shared types for operand sizes.

/// A forced operand size: `<e` / `.b` (direct page), `!e` / `.w` (absolute), `>e` / `.l` (long).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Force {
    Direct,
    Absolute,
    Long,
}

impl Force {
    /// 0, 1 or 2: the operand is `class + 1` bytes.
    pub fn class(self) -> u8 {
        match self {
            Force::Direct => 0,
            Force::Absolute => 1,
            Force::Long => 2,
        }
    }
}
