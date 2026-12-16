//! The operators of a dialect's expressions, as data.

use super::Dialect;
use crate::expr::{BinOp, UnOp};
use crate::syntax::SyntaxKind;

/// One binary operator: the token that spells it, what it does, and its level (a higher level
/// binds tighter; all are left-associative).
#[derive(Clone, Copy, Debug)]
pub struct BinaryOp {
    pub token: SyntaxKind,
    pub op: BinOp,
    pub level: u8,
}

/// What a prefix operator does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prefix {
    Op(UnOp),
    /// `!e`: 1 when `e` is 0.
    LogicalNot,
    /// `<:e`: two tokens that together are the bank of `e` (asar; neither is a prefix alone).
    BankShorthand,
}

/// The operators of a dialect's expressions as data: the parser reads the precedence from it and
/// the lowerer the meaning, so a language that spells `^` as power or `#` as modulo (WLA-DX) is a
/// table, not a branch.
#[derive(Clone, Copy, Debug)]
pub struct ExprRules {
    pub binary: &'static [BinaryOp],
    pub prefix: &'static [(SyntaxKind, Prefix)],
}

impl ExprRules {
    /// The operator a token spells in an infix position, if it is one.
    pub fn binary_op(&self, token: SyntaxKind) -> Option<BinaryOp> {
        self.binary.iter().find(|b| b.token == token).copied()
    }

    /// What a token means in a prefix position, if it is an operator there.
    pub fn prefix_op(&self, token: SyntaxKind) -> Option<Prefix> {
        self.prefix
            .iter()
            .find(|(t, _)| *t == token)
            .map(|&(_, p)| p)
    }
}

const fn bin(token: SyntaxKind, op: BinOp, level: u8) -> BinaryOp {
    BinaryOp { token, op, level }
}

/// ca65's: `+ - |` bind looser than `* / % & ^ << >>`, and comparisons looser still.
static CA65_BINARY: &[BinaryOp] = &[
    bin(SyntaxKind::OrOr, BinOp::LOr, 1),
    bin(SyntaxKind::AndAnd, BinOp::LAnd, 2),
    bin(SyntaxKind::Eq, BinOp::Eq, 3),
    bin(SyntaxKind::EqEq, BinOp::Eq, 3),
    bin(SyntaxKind::NotEq, BinOp::Ne, 3),
    bin(SyntaxKind::Lt, BinOp::Lt, 3),
    bin(SyntaxKind::Gt, BinOp::Gt, 3),
    bin(SyntaxKind::LtEq, BinOp::Le, 3),
    bin(SyntaxKind::GtEq, BinOp::Ge, 3),
    bin(SyntaxKind::Plus, BinOp::Add, 4),
    bin(SyntaxKind::Minus, BinOp::Sub, 4),
    bin(SyntaxKind::Pipe, BinOp::Or, 4),
    bin(SyntaxKind::Star, BinOp::Mul, 5),
    bin(SyntaxKind::Slash, BinOp::Div, 5),
    bin(SyntaxKind::Percent, BinOp::Mod, 5),
    bin(SyntaxKind::Amp, BinOp::And, 5),
    bin(SyntaxKind::Caret, BinOp::Xor, 5),
    bin(SyntaxKind::Shl, BinOp::Shl, 5),
    bin(SyntaxKind::Shr, BinOp::Shr, 5),
    bin(SyntaxKind::StarStar, BinOp::Pow, 6),
];

/// asar's: C-like levels.
static ASAR_BINARY: &[BinaryOp] = &[
    bin(SyntaxKind::OrOr, BinOp::LOr, 1),
    bin(SyntaxKind::AndAnd, BinOp::LAnd, 2),
    bin(SyntaxKind::Eq, BinOp::Eq, 3),
    bin(SyntaxKind::EqEq, BinOp::Eq, 3),
    bin(SyntaxKind::NotEq, BinOp::Ne, 3),
    bin(SyntaxKind::Lt, BinOp::Lt, 3),
    bin(SyntaxKind::Gt, BinOp::Gt, 3),
    bin(SyntaxKind::LtEq, BinOp::Le, 3),
    bin(SyntaxKind::GtEq, BinOp::Ge, 3),
    // (`| ^ &` are one level, left to right: `6|1&3` is 3. Checked against asar itself.)
    bin(SyntaxKind::Pipe, BinOp::Or, 4),
    bin(SyntaxKind::Caret, BinOp::Xor, 4),
    bin(SyntaxKind::Amp, BinOp::And, 4),
    bin(SyntaxKind::Shl, BinOp::Shl, 7),
    bin(SyntaxKind::Shr, BinOp::Shr, 7),
    bin(SyntaxKind::Plus, BinOp::Add, 8),
    bin(SyntaxKind::Minus, BinOp::Sub, 8),
    bin(SyntaxKind::Star, BinOp::Mul, 9),
    bin(SyntaxKind::Slash, BinOp::Div, 9),
    bin(SyntaxKind::Percent, BinOp::Mod, 9),
    bin(SyntaxKind::StarStar, BinOp::Pow, 10),
];

/// WLA-DX's (its manual's table): `^` is a power and `#` a modulo, both with `* /`; `~` is xor.
/// Shifts bind looser than `+ -`, then relational, equality, `&`, `~`, `|`, `&&`, `||`.
static WLA_BINARY: &[BinaryOp] = &[
    bin(SyntaxKind::OrOr, BinOp::LOr, 1),
    bin(SyntaxKind::AndAnd, BinOp::LAnd, 2),
    bin(SyntaxKind::Pipe, BinOp::Or, 3),
    bin(SyntaxKind::Tilde, BinOp::Xor, 4),
    bin(SyntaxKind::Amp, BinOp::And, 5),
    bin(SyntaxKind::EqEq, BinOp::Eq, 6),
    bin(SyntaxKind::NotEq, BinOp::Ne, 6),
    bin(SyntaxKind::Lt, BinOp::Lt, 7),
    bin(SyntaxKind::Gt, BinOp::Gt, 7),
    bin(SyntaxKind::LtEq, BinOp::Le, 7),
    bin(SyntaxKind::GtEq, BinOp::Ge, 7),
    bin(SyntaxKind::Shl, BinOp::Shl, 8),
    bin(SyntaxKind::Shr, BinOp::Shr, 8),
    bin(SyntaxKind::Plus, BinOp::Add, 9),
    bin(SyntaxKind::Minus, BinOp::Sub, 9),
    bin(SyntaxKind::Star, BinOp::Mul, 10),
    bin(SyntaxKind::Slash, BinOp::Div, 10),
    bin(SyntaxKind::Hash, BinOp::Mod, 10),
    bin(SyntaxKind::Caret, BinOp::Pow, 10),
];

static CA65_PREFIX: &[(SyntaxKind, Prefix)] = &[
    (SyntaxKind::Minus, Prefix::Op(UnOp::Neg)),
    (SyntaxKind::Plus, Prefix::Op(UnOp::Plus)),
    (SyntaxKind::Tilde, Prefix::Op(UnOp::Not)),
    (SyntaxKind::Lt, Prefix::Op(UnOp::Low)),
    (SyntaxKind::Gt, Prefix::Op(UnOp::High)),
    (SyntaxKind::Caret, Prefix::Op(UnOp::Bank)),
    (SyntaxKind::Bang, Prefix::LogicalNot),
];

/// asar's: `-`, `+`, `~` and the two-token `<:x` (checked against asar: `<x`, `>x`, `^x`, `:x` and
/// `!x` are errors there; the bank is `bank(x)`).
static ASAR_PREFIX: &[(SyntaxKind, Prefix)] = &[
    (SyntaxKind::Minus, Prefix::Op(UnOp::Neg)),
    (SyntaxKind::Plus, Prefix::Op(UnOp::Plus)),
    (SyntaxKind::Tilde, Prefix::Op(UnOp::Not)),
    (SyntaxKind::Lt, Prefix::BankShorthand),
];

/// WLA-DX's: `<` low byte, `>` high byte, `:` bank; `~` is not, and `^` is only a power.
static WLA_PREFIX: &[(SyntaxKind, Prefix)] = &[
    (SyntaxKind::Minus, Prefix::Op(UnOp::Neg)),
    (SyntaxKind::Plus, Prefix::Op(UnOp::Plus)),
    (SyntaxKind::Tilde, Prefix::Op(UnOp::Not)),
    (SyntaxKind::Lt, Prefix::Op(UnOp::Low)),
    (SyntaxKind::Gt, Prefix::Op(UnOp::High)),
    (SyntaxKind::Colon, Prefix::Op(UnOp::Bank)),
    (SyntaxKind::Bang, Prefix::LogicalNot),
];

impl Dialect {
    /// The operators of this dialect's expressions.
    pub fn expr_rules(self) -> ExprRules {
        match self {
            Dialect::Native | Dialect::Ca65 | Dialect::Merlin => ExprRules {
                binary: CA65_BINARY,
                prefix: CA65_PREFIX,
            },
            Dialect::Asar => ExprRules {
                binary: ASAR_BINARY,
                prefix: ASAR_PREFIX,
            },
            Dialect::Wla => ExprRules {
                binary: WLA_BINARY,
                prefix: WLA_PREFIX,
            },
        }
    }
}
