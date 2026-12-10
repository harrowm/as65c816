//! The size or offset of a member of a WLA-DX struct: a number, or (`ds labelY-labelX`) an
//! expression that only the assembler can work out once the labels have addresses. Written out
//! as text so that the native parser reads it as any other expression.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Size {
    Num(u32),
    /// An expression, in parentheses when it is not a single word.
    Sym(String),
}

impl Default for Size {
    fn default() -> Self {
        Size::Num(0)
    }
}

impl Size {
    /// A size written as text: a number if it is one.
    pub(super) fn from_text(text: &str, known: Option<i64>) -> Size {
        match known {
            Some(n) if n >= 0 => Size::Num(n as u32),
            _ => Size::Sym(format!("({})", text.trim())),
        }
    }

    pub(super) fn num(&self) -> Option<u32> {
        match self {
            Size::Num(n) => Some(*n),
            Size::Sym(_) => None,
        }
    }

    pub(super) fn add(&self, other: &Size) -> Size {
        match (self, other) {
            (Size::Num(a), Size::Num(b)) => Size::Num(a + b),
            (Size::Num(0), o) => o.clone(),
            (s, Size::Num(0)) => s.clone(),
            (a, b) => Size::Sym(format!("({a}+{b})")),
        }
    }

    pub(super) fn sub(&self, other: &Size) -> Size {
        match (self, other) {
            (Size::Num(a), Size::Num(b)) => Size::Num(a.saturating_sub(*b)),
            (s, Size::Num(0)) => s.clone(),
            (a, b) => Size::Sym(format!("({a}-{b})")),
        }
    }

    pub(super) fn times(&self, count: u32) -> Size {
        match self {
            Size::Num(n) => Size::Num(n * count),
            Size::Sym(_) if count == 1 => self.clone(),
            Size::Sym(s) => Size::Sym(format!("({s}*{count})")),
        }
    }
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Size::Num(n) => write!(f, "{n}"),
            Size::Sym(s) => write!(f, "{s}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_stay_numbers_and_expressions_stay_text() {
        let a = Size::Num(2);
        let b = Size::from_text("labelY-labelX", None);
        assert_eq!(b.to_string(), "(labelY-labelX)");
        assert_eq!(Size::from_text("4", Some(4)), Size::Num(4));
        assert_eq!(a.add(&Size::Num(3)), Size::Num(5));
        assert_eq!(a.add(&b).to_string(), "(2+(labelY-labelX))");
        assert_eq!(Size::Num(0).add(&b), b);
        assert_eq!(b.add(&Size::Num(0)), b);
        assert_eq!(b.times(1), b);
        assert_eq!(b.times(3).to_string(), "((labelY-labelX)*3)");
        assert_eq!(Size::Num(2).times(3), Size::Num(6));
        assert_eq!(b.sub(&Size::Num(0)), b);
        assert_eq!(b.sub(&a).to_string(), "((labelY-labelX)-2)");
        assert_eq!(Size::Num(2).sub(&Size::Num(5)), Size::Num(0));
        assert_eq!(a.num(), Some(2));
        assert_eq!(b.num(), None);
        assert_eq!(Size::from_text("-1", Some(-1)).to_string(), "(-1)");
    }
}
