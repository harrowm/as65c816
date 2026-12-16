//! Expressions: what the parser's expression nodes are lowered to, and how they are evaluated.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
    Plus,
    /// `<e`: the low byte.
    Low,
    /// `>e`: the second byte.
    High,
    /// `^e`: the bank byte.
    Bank,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    /// Comparisons and `&&`/`||` give 1 or 0.
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    LAnd,
    LOr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expr {
    /// A number. `digits` is the number of hex digits when it was written in hex (`$0012` has 4):
    /// the width the programmer wrote, used to pick an addressing mode.
    Num {
        value: i64,
        digits: Option<u8>,
    },
    Name(String),
    /// `*`: the address of the current statement.
    Pc,
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// `name(args)`: a function of numbers (asar's `min`, `snestopc`, `read1`, ...).
    Func(String, Vec<Expr>),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EvalError {
    #[error("{0}")]
    Custom(String),
    #[error("unknown function `{0}` (or wrong number of arguments)")]
    UnknownFunction(String),
    #[error("undefined symbol `{0}`")]
    Undefined(String),
    #[error("division by zero")]
    DivideByZero,
    #[error("the value is too large")]
    Overflow,
    #[error("shift by {0} bits")]
    BadShift(i64),
}

/// A function the caller provides: the value, or `None` if it has no function of that name.
pub type HostFunctions<'a> = dyn Fn(&str, &[i64]) -> Option<Result<i64, EvalError>> + 'a;

/// What an expression can see.
pub struct Env<'a> {
    pub symbols: &'a HashMap<String, i64>,
    pub pc: i64,
    /// While the layout is still settling, an undefined symbol is not an error: it is 0, and the
    /// result is flagged unresolved.
    pub lenient: bool,
    /// Functions the caller provides (those that read the ROM): the value, or `None` if it has no
    /// such function.
    pub funcs: Option<&'a HostFunctions<'a>>,
}

/// A name's value. A name may be several candidates joined by `\u{2}`, most specific first (asar's
/// namespaces): the first that is defined wins.
pub fn lookup(symbols: &HashMap<String, i64>, name: &str) -> Option<i64> {
    if name.contains('\u{2}') {
        name.split('\u{2}').find_map(|n| symbols.get(n).copied())
    } else {
        symbols.get(name).copied()
    }
}

/// Functions of numbers alone.
fn pure_function(name: &str, a: &[i64]) -> Option<Result<i64, EvalError>> {
    let float = |f: fn(f64) -> f64| Some(Ok(crate::numeric::truncate(f(a[0] as f64))));
    match (name, a.len()) {
        ("min", 2) => Some(Ok(a[0].min(a[1]))),
        ("max", 2) => Some(Ok(a[0].max(a[1]))),
        ("clamp", 3) => Some(Ok(a[0].clamp(a[1].min(a[2]), a[1].max(a[2])))),
        ("abs", 1) => Some(Ok(a[0].abs())),
        ("sign", 1) => Some(Ok(a[0].signum())),
        ("not", 1) => Some(Ok(i64::from(a[0] == 0))),
        ("select", 3) => Some(Ok(if a[0] != 0 { a[1] } else { a[2] })),
        ("safediv", 3) => Some(Ok(if a[1] == 0 { a[2] } else { a[0] / a[1] })),
        ("equal", 2) => Some(Ok(i64::from(a[0] == a[1]))),
        ("notequal", 2) => Some(Ok(i64::from(a[0] != a[1]))),
        ("less", 2) => Some(Ok(i64::from(a[0] < a[1]))),
        ("lessequal", 2) => Some(Ok(i64::from(a[0] <= a[1]))),
        ("greater", 2) => Some(Ok(i64::from(a[0] > a[1]))),
        ("greaterequal", 2) => Some(Ok(i64::from(a[0] >= a[1]))),
        ("and", 2) => Some(Ok(i64::from(a[0] != 0 && a[1] != 0))),
        ("or", 2) => Some(Ok(i64::from(a[0] != 0 || a[1] != 0))),
        ("nand", 2) => Some(Ok(i64::from(!(a[0] != 0 && a[1] != 0)))),
        ("nor", 2) => Some(Ok(i64::from(!(a[0] != 0 || a[1] != 0)))),
        ("xor", 2) => Some(Ok(i64::from((a[0] != 0) != (a[1] != 0)))),
        ("sqrt", 1) => float(f64::sqrt),
        ("floor", 1) => float(f64::floor),
        ("ceil", 1) => float(f64::ceil),
        ("round", 1) => float(f64::round),
        ("round", 2) => {
            let scale = 10f64.powi(a[1] as i32);
            Some(Ok(crate::numeric::truncate(
                (a[0] as f64 * scale).round() / scale,
            )))
        }
        _ => None,
    }
}

impl Expr {
    /// Does this refer to the current address (`*`)?
    pub fn uses_pc(&self) -> bool {
        match self {
            Expr::Pc => true,
            Expr::Num { .. } | Expr::Name(_) => false,
            Expr::Unary(_, e) => e.uses_pc(),
            Expr::Binary(_, a, b) => a.uses_pc() || b.uses_pc(),
            Expr::Func(_, args) => args.iter().any(Expr::uses_pc),
        }
    }

    /// Every name in the expression.
    pub fn names<'e>(&'e self, out: &mut Vec<&'e str>) {
        match self {
            Expr::Name(name) => out.push(name),
            Expr::Num { .. } | Expr::Pc => {}
            Expr::Unary(_, e) => e.names(out),
            Expr::Binary(_, a, b) => {
                a.names(out);
                b.names(out);
            }
            Expr::Func(_, args) => args.iter().for_each(|a| a.names(out)),
        }
    }

    /// Does any symbol this refers to satisfy `f`?
    pub fn any_name(&self, f: &impl Fn(&str) -> bool) -> bool {
        match self {
            Expr::Name(name) => f(name),
            Expr::Num { .. } | Expr::Pc => false,
            Expr::Unary(_, e) => e.any_name(f),
            Expr::Binary(_, a, b) => a.any_name(f) || b.any_name(f),
            Expr::Func(_, args) => args.iter().any(|a| a.any_name(f)),
        }
    }

    /// Evaluate. `unresolved` is set if a symbol was missing and `env.lenient` let it pass.
    pub fn eval(&self, env: &Env, unresolved: &mut bool) -> Result<i64, EvalError> {
        match self {
            Expr::Num { value, .. } => Ok(*value),
            Expr::Pc => Ok(env.pc),
            Expr::Name(name) => match lookup(env.symbols, name) {
                Some(value) => Ok(value),
                None if env.lenient => {
                    *unresolved = true;
                    Ok(0)
                }
                None => Err(EvalError::Undefined(name.clone())),
            },
            Expr::Func(name, args) => {
                let values = args
                    .iter()
                    .map(|a| a.eval(env, unresolved))
                    .collect::<Result<Vec<_>, _>>()?;
                if let Some(result) = pure_function(name, &values) {
                    return result;
                }
                match env.funcs.and_then(|f| f(name, &values)) {
                    Some(result) => result,
                    None => Err(EvalError::UnknownFunction(name.clone())),
                }
            }
            Expr::Unary(op, operand) => {
                let v = operand.eval(env, unresolved)?;
                match op {
                    UnOp::Neg => v.checked_neg().ok_or(EvalError::Overflow),
                    UnOp::Not => Ok(!v),
                    UnOp::Plus => Ok(v),
                    UnOp::Low => Ok(v & 0xFF),
                    UnOp::High => Ok((v >> 8) & 0xFF),
                    UnOp::Bank => Ok((v >> 16) & 0xFF),
                }
            }
            // `&&` and `||` leave out the right side when the left decides (as ca65's `.and`, `.or`
            // do), so `.defined(x) && x` is fine for a `x` that is not there.
            Expr::Binary(op @ (BinOp::LAnd | BinOp::LOr), left, right) => {
                let a = left.eval(env, unresolved)? != 0;
                if a == (*op == BinOp::LOr) {
                    return Ok(i64::from(a));
                }
                Ok(i64::from(right.eval(env, unresolved)? != 0))
            }
            Expr::Binary(op, left, right) => {
                let (a, b) = (left.eval(env, unresolved)?, right.eval(env, unresolved)?);
                match op {
                    BinOp::Add => a.checked_add(b).ok_or(EvalError::Overflow),
                    BinOp::Sub => a.checked_sub(b).ok_or(EvalError::Overflow),
                    BinOp::Mul => a.checked_mul(b).ok_or(EvalError::Overflow),
                    BinOp::Div if b == 0 => Err(EvalError::DivideByZero),
                    BinOp::Div => a.checked_div(b).ok_or(EvalError::Overflow),
                    BinOp::Mod if b == 0 => Err(EvalError::DivideByZero),
                    BinOp::Mod => Ok(a.rem_euclid(b)),
                    BinOp::Pow => u32::try_from(b)
                        .ok()
                        .and_then(|b| a.checked_pow(b))
                        .ok_or(EvalError::Overflow),
                    BinOp::And => Ok(a & b),
                    BinOp::Or => Ok(a | b),
                    BinOp::Xor => Ok(a ^ b),
                    BinOp::Shl | BinOp::Shr if !(0..64).contains(&b) => Err(EvalError::BadShift(b)),
                    BinOp::Shl => a.checked_shl(b as u32).ok_or(EvalError::Overflow),
                    BinOp::Shr => Ok(a >> b),
                    BinOp::Eq => Ok(i64::from(a == b)),
                    BinOp::Ne => Ok(i64::from(a != b)),
                    BinOp::Lt => Ok(i64::from(a < b)),
                    BinOp::Gt => Ok(i64::from(a > b)),
                    BinOp::Le => Ok(i64::from(a <= b)),
                    BinOp::Ge => Ok(i64::from(a >= b)),
                    BinOp::LAnd => Ok(i64::from(a != 0 && b != 0)),
                    BinOp::LOr => Ok(i64::from(a != 0 || b != 0)),
                }
            }
        }
    }

    /// The hex digit count, if this is just a hex number (see [`Expr::Num`]).
    pub fn literal_digits(&self) -> Option<u8> {
        match self {
            Expr::Num { digits, .. } => *digits,
            _ => None,
        }
    }
}

/// Parse a number literal: `$ff`, `0xff`, `%101`, `0b101`, `123`, with `_` separators.
/// Returns the value and, for hex, the digit count.
pub fn parse_number(text: &str) -> Option<(i64, Option<u8>)> {
    let clean: String = text.chars().filter(|&c| c != '_').collect();
    let hex = clean
        .strip_prefix('$')
        .or_else(|| clean.strip_prefix("0x"))
        .or_else(|| clean.strip_prefix("0X"));
    if let Some(digits) = hex {
        let value = i64::from_str_radix(digits, 16).ok()?;
        return Some((value, Some(u8::try_from(digits.len()).unwrap_or(u8::MAX))));
    }
    let binary = clean
        .strip_prefix('%')
        .or_else(|| clean.strip_prefix("0b"))
        .or_else(|| clean.strip_prefix("0B"));
    if let Some(digits) = binary {
        return Some((i64::from_str_radix(digits, 2).ok()?, None));
    }
    if clean.contains('.') {
        // A fractional number (asar does its math in floating point): as an integer, cut off. (A
        // test that asks whether it is true looks at the fraction: `Lowerer::float_truth`.)
        let f: f64 = clean.parse().ok()?;
        return Some((crate::numeric::truncate(f), None));
    }
    Some((clean.parse().ok()?, None))
}

/// Does the text call one of asar's floating point functions (`sin(x)`, `log10(x)`...)? Those have
/// to be worked out as decimals even when every number in them is a whole one.
pub fn calls_float_function(text: &str) -> bool {
    calls_any(
        text,
        &[
            "sin", "cos", "tan", "asin", "acos", "atan", "arcsin", "arccos", "arctan", "log",
            "log2", "log10",
        ],
    )
}

/// The functions of the native syntax's floating point math (asar's, and a few more).
const NATIVE_MATH: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "arcsin", "arccos", "arctan", "log", "log2",
    "log10", "sqrt", "pow", "round", "floor", "ceil", "abs", "atan2", "sinh", "cosh", "tanh",
    "min", "max", "sign", "clamp",
];

/// The constants the native syntax has for its floating point math, unless a program defines a
/// name of its own.
pub const NATIVE_CONSTANTS: &[(&str, f64)] = &[
    ("pi", std::f64::consts::PI),
    ("tau", std::f64::consts::TAU),
    ("e", std::f64::consts::E),
    ("sqrt2", std::f64::consts::SQRT_2),
];

pub fn calls_native_math(text: &str) -> bool {
    calls_any(text, NATIVE_MATH)
}

/// Is this the name of a function of the native syntax (so that `name(` is a call, not an
/// operand)? The math functions, and `cycles` and `cycles_max`.
pub fn is_native_call(name: &str) -> bool {
    NATIVE_MATH.contains(&name)
        || matches!(
            name,
            "cycles"
                | "cycles_max"
                | "wla_slot"
                | "wla_base"
                | "wla_org"
                | "wla_orga"
                | "wla_accu"
                | "wla_index"
                | "wla_align"
                | "wla_section_alignment"
        )
}

fn calls_any(text: &str, names: &[&str]) -> bool {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphabetic()
            && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'))
        {
            let end = b[i..]
                .iter()
                .position(|c| !(c.is_ascii_alphanumeric() || *c == b'_'))
                .map_or(b.len(), |n| i + n);
            if b.get(end) == Some(&b'(') && names.contains(&&text[i..end]) {
                return true;
            }
            i = end;
        } else {
            i += 1;
        }
    }
    false
}

/// How asar does its math: `math pri` (conventional operator priority; off is left to right, as
/// xkas did it) and `math round` (on: the running result is cut to a whole number before each
/// operator).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MathMode {
    pub pri: bool,
    pub truncate: bool,
}

/// asar's operators, the level each has under `math pri`, in the order asar tries them.
const OPERATORS: [(&str, i32); 11] = [
    ("**", 4),
    ("*", 3),
    ("/", 3),
    ("%", 3),
    ("+", 2),
    ("-", 2),
    ("<<", 1),
    (">>", 1),
    ("&", 0),
    ("|", 0),
    ("^", 0),
];

/// Math as asar does it, in floating point: a port of its `eval`. `None` if the text has a name
/// in it, or anything else this does not know (the caller then works it out with integers).
pub fn eval_float(text: &str, mode: MathMode) -> Option<f64> {
    eval_float_with(text, mode, &|_| None)
}

/// As [`eval_float`], with the value of a name (a constant the caller knows) when there is one.
fn eval_float_with(
    text: &str,
    mode: MathMode,
    lookup: &dyn Fn(&str) -> Option<f64>,
) -> Option<f64> {
    struct P<'a> {
        s: &'a [u8],
        i: usize,
        mode: MathMode,
        lookup: &'a dyn Fn(&str) -> Option<f64>,
    }
    impl P<'_> {
        fn ws(&mut self) {
            while self.s.get(self.i) == Some(&b' ') {
                self.i += 1;
            }
        }
        fn starts(&self, op: &str) -> bool {
            self.s[self.i..].starts_with(op.as_bytes())
        }
        /// `eval(depth)` in asar: operators of `depth` or tighter, to the end or a closing bracket.
        fn eval(&mut self, depth: i32) -> Option<f64> {
            let mut left = self.operand()?;
            loop {
                self.ws();
                match self.s.get(self.i) {
                    None | Some(b')' | b',' | b']') => return Some(left),
                    _ => {}
                }
                if self.mode.truncate {
                    left = left.trunc();
                }
                let (name, level) = *OPERATORS.iter().find(|(n, _)| self.starts(n))?;
                let right = if self.mode.pri {
                    if depth > level {
                        return Some(left);
                    }
                    self.i += name.len();
                    self.eval(level + 1)?
                } else {
                    self.i += name.len();
                    self.operand()?
                };
                left = float_operator(name, left, right)?;
                if !left.is_finite() {
                    return None;
                }
            }
        }
        /// One operand: a number, a bracketed sum, a prefix operator, a function of numbers.
        fn operand(&mut self) -> Option<f64> {
            self.ws();
            match *self.s.get(self.i)? {
                b'-' => {
                    self.i += 1;
                    Some(-self.operand()?)
                }
                b'+' => {
                    self.i += 1;
                    self.operand()
                }
                b'~' => {
                    self.i += 1;
                    Some(!(self.operand()? as i64) as f64)
                }
                b'(' => {
                    self.i += 1;
                    let v = self.eval(0)?;
                    self.ws();
                    (self.s.get(self.i) == Some(&b')')).then(|| {
                        self.i += 1;
                        v
                    })
                }
                b'$' | b'%' => {
                    let radix = if self.s[self.i] == b'$' { 16 } else { 2 };
                    let start = self.i + 1;
                    let end = self.s[start..]
                        .iter()
                        .position(|c| !c.is_ascii_alphanumeric())
                        .map_or(self.s.len(), |n| start + n);
                    let digits = std::str::from_utf8(&self.s[start..end]).ok()?;
                    self.i = end;
                    i64::from_str_radix(digits, radix).ok().map(|v| v as f64)
                }
                c if c.is_ascii_digit() => {
                    let start = self.i;
                    while self
                        .s
                        .get(self.i)
                        .is_some_and(|c| c.is_ascii_digit() || *c == b'.')
                    {
                        self.i += 1;
                    }
                    let v: f64 = std::str::from_utf8(&self.s[start..self.i])
                        .ok()?
                        .parse()
                        .ok()?;
                    Some(if self.mode.truncate { v.trunc() } else { v })
                }
                c if c.is_ascii_alphabetic() || c == b'_' => {
                    let start = self.i;
                    while self
                        .s
                        .get(self.i)
                        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
                    {
                        self.i += 1;
                    }
                    let name = std::str::from_utf8(&self.s[start..self.i]).ok()?;
                    if self.s.get(self.i) != Some(&b'(') {
                        // A constant the caller knows, or a label: not a number.
                        return (self.lookup)(name);
                    }
                    self.i += 1;
                    let mut args = vec![self.eval(0)?];
                    loop {
                        self.ws();
                        match self.s.get(self.i) {
                            Some(b',') => {
                                self.i += 1;
                                args.push(self.eval(0)?);
                            }
                            Some(b')') => {
                                self.i += 1;
                                break;
                            }
                            _ => return None,
                        }
                    }
                    float_function(name, &args)
                }
                _ => None,
            }
        }
    }
    let mut p = P {
        s: text.as_bytes(),
        i: 0,
        mode,
        lookup,
    };
    let v = p.eval(0)?;
    p.ws();
    (p.i == text.len()).then_some(v)
}

/// What a function of the floating point math gives for its arguments (`None` if it is not one, or
/// has the wrong number of arguments). The one place these are worked out, whatever read the call.
pub fn float_function(name: &str, args: &[f64]) -> Option<f64> {
    match (name, args) {
        ("round", [x]) => Some(x.round()),
        ("round", [x, n]) => {
            let scale = 10f64.powi(*n as i32);
            Some((x * scale).round() / scale)
        }
        ("floor", [x]) => Some(x.floor()),
        ("ceil", [x]) => Some(x.ceil()),
        ("sqrt", [x]) => Some(x.sqrt()),
        ("abs", [x]) => Some(x.abs()),
        ("sign", [x]) => Some(if *x > 0.0 {
            1.0
        } else if *x < 0.0 {
            -1.0
        } else {
            0.0
        }),
        ("clamp", [x, lo, hi]) => Some(x.max(lo.min(*hi)).min(lo.max(*hi))),
        ("min", [x, y]) => Some(x.min(*y)),
        ("max", [x, y]) => Some(x.max(*y)),
        ("atan2", [y, x]) => Some(y.atan2(*x)),
        ("sinh", [x]) => Some(x.sinh()),
        ("cosh", [x]) => Some(x.cosh()),
        ("tanh", [x]) => Some(x.tanh()),
        ("pow", [x, y]) => Some(x.powf(*y)),
        ("sin", [x]) => Some(x.sin()),
        ("cos", [x]) => Some(x.cos()),
        ("tan", [x]) => Some(x.tan()),
        ("asin" | "arcsin", [x]) => Some(x.asin()),
        ("acos" | "arccos", [x]) => Some(x.acos()),
        ("atan" | "arctan", [x]) => Some(x.atan()),
        ("log", [x]) => Some(x.ln()),
        ("log2", [x]) => Some(x.log2()),
        ("log10", [x]) => Some(x.log10()),
        _ => None,
    }
}

/// What an operator gives for two operands in floating point: `**`, `*`, `/`, `%`, `+`, `-`,
/// `<<`, `>>`, `&`, `|`, `^` (the bit operators work on the whole parts). `None` for a division by
/// zero, a negative shift, a result that is not finite, or an operator it does not know.
pub fn float_operator(name: &str, left: f64, right: f64) -> Option<f64> {
    let (l, r) = (left as i64, right as i64);
    let value = match name {
        "**" => left.powf(right),
        "*" => left * right,
        "/" if right != 0.0 => left / right,
        "%" if right != 0.0 => left % right,
        "+" => left + right,
        "-" => left - right,
        "<<" if right >= 0.0 => l.wrapping_shl(r.min(63) as u32) as f64,
        ">>" if right >= 0.0 => l.wrapping_shr(r.min(63) as u32) as f64,
        "&" => (l & r) as f64,
        "|" => (l | r) as f64,
        "^" => (l ^ r) as f64,
        "==" => f64::from(left == right),
        "!=" => f64::from(left != right),
        "<" => f64::from(left < right),
        ">" => f64::from(left > right),
        "<=" => f64::from(left <= right),
        ">=" => f64::from(left >= right),
        "&&" => f64::from(left != 0.0 && right != 0.0),
        "||" => f64::from(left != 0.0 || right != 0.0),
        _ => return None,
    };
    value.is_finite().then_some(value)
}

/// Resolve the escapes of a string or character body (`\n \t \r \0 \\ \' \"`).
pub fn unescape(body: &str) -> String {
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(value: i64) -> Box<Expr> {
        Box::new(Expr::Num {
            value,
            digits: None,
        })
    }

    fn eval(expr: &Expr) -> Result<i64, EvalError> {
        let symbols = HashMap::from([("five".to_string(), 5)]);
        expr.eval(
            &Env {
                symbols: &symbols,
                pc: 0x8000,
                lenient: false,
                funcs: None,
            },
            &mut false,
        )
    }

    #[test]
    fn arithmetic() {
        use BinOp::*;
        let b = |op, l: Box<Expr>, r: Box<Expr>| Expr::Binary(op, l, r);
        assert_eq!(eval(&b(Add, num(2), num(3))), Ok(5));
        assert_eq!(eval(&b(Sub, num(2), num(3))), Ok(-1));
        assert_eq!(eval(&b(Mul, num(4), num(3))), Ok(12));
        assert_eq!(eval(&b(Div, num(7), num(2))), Ok(3));
        assert_eq!(eval(&b(Div, num(-7), num(2))), Ok(-3));
        assert_eq!(eval(&b(And, num(0b1100), num(0b1010))), Ok(0b1000));
        assert_eq!(eval(&b(Or, num(0b1100), num(0b1010))), Ok(0b1110));
        assert_eq!(eval(&b(Xor, num(0b1100), num(0b1010))), Ok(0b0110));
        assert_eq!(eval(&b(Shl, num(1), num(4))), Ok(16));
        assert_eq!(eval(&b(Shr, num(256), num(4))), Ok(16));
        assert_eq!(eval(&b(Shr, num(-16), num(2))), Ok(-4));
    }

    #[test]
    fn errors() {
        use BinOp::*;
        let b = |op, l: Box<Expr>, r: Box<Expr>| Expr::Binary(op, l, r);
        assert_eq!(eval(&b(Div, num(1), num(0))), Err(EvalError::DivideByZero));
        assert_eq!(eval(&b(Shl, num(1), num(64))), Err(EvalError::BadShift(64)));
        assert_eq!(eval(&b(Shr, num(1), num(-1))), Err(EvalError::BadShift(-1)));
        assert_eq!(
            eval(&b(Add, num(i64::MAX), num(1))),
            Err(EvalError::Overflow)
        );
        assert_eq!(
            eval(&b(Sub, num(i64::MIN), num(1))),
            Err(EvalError::Overflow)
        );
        assert_eq!(
            eval(&b(Mul, num(i64::MAX), num(2))),
            Err(EvalError::Overflow)
        );
        assert!(eval(&b(Shl, num(i64::MAX), num(1))).is_ok());
        assert_eq!(
            eval(&Expr::Unary(UnOp::Neg, num(i64::MIN))),
            Err(EvalError::Overflow)
        );
        assert_eq!(
            eval(&Expr::Name("nope".into())),
            Err(EvalError::Undefined("nope".into()))
        );
        assert_eq!(EvalError::DivideByZero.to_string(), "division by zero");
        assert_eq!(
            EvalError::Undefined("x".into()).to_string(),
            "undefined symbol `x`"
        );
    }

    #[test]
    fn unary_byte_selectors_and_symbols() {
        let n = num(0x12_3456);
        assert_eq!(eval(&Expr::Unary(UnOp::Low, n.clone())), Ok(0x56));
        assert_eq!(eval(&Expr::Unary(UnOp::High, n.clone())), Ok(0x34));
        assert_eq!(eval(&Expr::Unary(UnOp::Bank, n.clone())), Ok(0x12));
        assert_eq!(eval(&Expr::Unary(UnOp::Neg, num(5))), Ok(-5));
        assert_eq!(eval(&Expr::Unary(UnOp::Not, num(0))), Ok(-1));
        assert_eq!(eval(&Expr::Unary(UnOp::Plus, num(5))), Ok(5));
        assert_eq!(eval(&Expr::Name("five".into())), Ok(5));
        assert_eq!(eval(&Expr::Pc), Ok(0x8000));
    }

    #[test]
    fn lenient_evaluation_flags_missing_symbols() {
        let symbols = HashMap::new();
        let env = Env {
            symbols: &symbols,
            pc: 0,
            lenient: true,
            funcs: None,
        };
        let mut unresolved = false;
        let sum = Expr::Binary(BinOp::Add, Box::new(Expr::Name("later".into())), num(2));
        assert_eq!(sum.eval(&env, &mut unresolved), Ok(2));
        assert!(unresolved);
        let mut unresolved = false;
        assert_eq!(num(1).eval(&env, &mut unresolved), Ok(1));
        assert!(!unresolved);
    }

    #[test]
    fn number_literals() {
        assert_eq!(parse_number("$ff"), Some((255, Some(2))));
        assert_eq!(parse_number("$00_12"), Some((0x12, Some(4))));
        assert_eq!(parse_number("0xFF"), Some((255, Some(2))));
        assert_eq!(parse_number("0X1"), Some((1, Some(1))));
        assert_eq!(parse_number("%1010"), Some((10, None)));
        assert_eq!(parse_number("0b11"), Some((3, None)));
        assert_eq!(parse_number("0B11"), Some((3, None)));
        assert_eq!(parse_number("1_000"), Some((1000, None)));
        assert_eq!(parse_number("0"), Some((0, None)));
        assert_eq!(parse_number("$"), None);
        assert_eq!(parse_number("$ffffffffffffffffff"), None);
        assert_eq!(parse_number("99999999999999999999"), None);
        assert_eq!(parse_number("%2"), None);
    }

    #[test]
    fn digits_hint_only_for_a_bare_hex_literal() {
        assert_eq!(
            Expr::Num {
                value: 1,
                digits: Some(4)
            }
            .literal_digits(),
            Some(4)
        );
        assert_eq!(
            Expr::Num {
                value: 1,
                digits: None
            }
            .literal_digits(),
            None
        );
        assert_eq!(Expr::Pc.literal_digits(), None);
    }

    #[test]
    fn escapes() {
        assert_eq!(unescape(r"a\nb\t\r\0\\\'\x"), "a\nb\t\r\0\\'x");
        assert_eq!(unescape("plain"), "plain");
        assert_eq!(unescape("trailing\\"), "trailing\\");
    }

    fn call(name: &str, args: &[i64]) -> Option<i64> {
        pure_function(name, args).map(|r| r.unwrap())
    }

    #[test]
    fn the_pure_functions() {
        assert_eq!(call("min", &[3, 7]), Some(3));
        assert_eq!(call("min", &[7, 3]), Some(3));
        assert_eq!(call("max", &[3, 7]), Some(7));
        assert_eq!(call("max", &[7, 3]), Some(7));
        assert_eq!(call("clamp", &[5, 1, 9]), Some(5));
        assert_eq!(call("clamp", &[0, 1, 9]), Some(1));
        assert_eq!(call("clamp", &[12, 1, 9]), Some(9));
        // The bounds may come in either order.
        assert_eq!(call("clamp", &[12, 9, 1]), Some(9));
        assert_eq!(call("clamp", &[0, 9, 1]), Some(1));
        assert_eq!(call("abs", &[-4]), Some(4));
        assert_eq!(call("abs", &[4]), Some(4));
        assert_eq!(call("not", &[0]), Some(1));
        assert_eq!(call("not", &[5]), Some(0));
        assert_eq!(call("select", &[1, 10, 20]), Some(10));
        assert_eq!(call("select", &[0, 10, 20]), Some(20));
        assert_eq!(call("safediv", &[7, 2, 99]), Some(3));
        assert_eq!(call("safediv", &[7, 0, 99]), Some(99));
        for (name, a, b, want) in [
            ("equal", 2, 2, 1),
            ("equal", 2, 3, 0),
            ("notequal", 2, 2, 0),
            ("notequal", 2, 3, 1),
            ("less", 2, 3, 1),
            ("less", 3, 3, 0),
            ("less", 4, 3, 0),
            ("lessequal", 2, 3, 1),
            ("lessequal", 3, 3, 1),
            ("lessequal", 4, 3, 0),
            ("greater", 4, 3, 1),
            ("greater", 3, 3, 0),
            ("greater", 2, 3, 0),
            ("greaterequal", 4, 3, 1),
            ("greaterequal", 3, 3, 1),
            ("greaterequal", 2, 3, 0),
            ("and", 1, 1, 1),
            ("and", 1, 0, 0),
            ("and", 0, 1, 0),
            ("and", 0, 0, 0),
            ("or", 1, 1, 1),
            ("or", 1, 0, 1),
            ("or", 0, 1, 1),
            ("or", 0, 0, 0),
            ("nand", 1, 1, 0),
            ("nand", 1, 0, 1),
            ("nand", 0, 1, 1),
            ("nand", 0, 0, 1),
            ("nor", 1, 1, 0),
            ("nor", 1, 0, 0),
            ("nor", 0, 1, 0),
            ("nor", 0, 0, 1),
            ("xor", 1, 1, 0),
            ("xor", 1, 0, 1),
            ("xor", 0, 1, 1),
            ("xor", 0, 0, 0),
            // Any non-zero value counts as true, not just 1.
            ("and", 5, 7, 1),
            ("or", 5, 0, 1),
            ("xor", 5, 7, 0),
        ] {
            assert_eq!(call(name, &[a, b]), Some(want), "{name}({a}, {b})");
        }
        assert_eq!(call("sqrt", &[16]), Some(4));
        assert_eq!(call("sqrt", &[17]), Some(4));
        assert_eq!(call("floor", &[-3]), Some(-3));
        assert_eq!(call("ceil", &[5]), Some(5));
        assert_eq!(call("round", &[7]), Some(7));
        // Rounding to a number of places works on the integer (so only negative places change it).
        assert_eq!(call("round", &[1234, -2]), Some(1200));
        assert_eq!(call("round", &[1250, -2]), Some(1300));
        assert_eq!(call("round", &[1234, 0]), Some(1234));
        assert_eq!(call("round", &[1234, 2]), Some(1234));
        // The wrong number of arguments, or an unknown name, is not one of these.
        assert!(pure_function("min", &[1]).is_none());
        assert!(pure_function("abs", &[1, 2]).is_none());
        assert!(pure_function("nothing", &[1]).is_none());
    }

    #[test]
    fn a_function_call_evaluates_its_arguments() {
        let call = Expr::Func("max".into(), vec![*num(4), Expr::Name("five".into())]);
        assert_eq!(eval(&call), Ok(5));
        let mut names = Vec::new();
        call.names(&mut names);
        assert_eq!(names, ["five"]);
        let sum = Expr::Binary(
            BinOp::Add,
            Box::new(Expr::Name("a".into())),
            Box::new(Expr::Unary(UnOp::Neg, Box::new(Expr::Name("b".into())))),
        );
        let mut names = Vec::new();
        sum.names(&mut names);
        assert_eq!(names, ["a", "b"]);
    }

    #[test]
    fn division_by_zero_is_reported() {
        use BinOp::*;
        let b = |op, l: Box<Expr>, r: Box<Expr>| Expr::Binary(op, l, r);
        assert_eq!(eval(&b(Div, num(7), num(0))), Err(EvalError::DivideByZero));
        assert_eq!(eval(&b(Mod, num(7), num(0))), Err(EvalError::DivideByZero));
        assert_eq!(eval(&b(Mod, num(7), num(4))), Ok(3));
        assert_eq!(
            eval(&b(Div, num(i64::MIN), num(-1))),
            Err(EvalError::Overflow)
        );
    }

    #[test]
    fn fractional_numbers_are_cut_toward_zero() {
        assert_eq!(parse_number("1.5"), Some((1, None)));
        assert_eq!(parse_number("2.0"), Some((2, None)));
        assert_eq!(parse_number("0.5"), Some((0, None)));
        assert_eq!(parse_number("-1.5"), Some((-1, None)));
        assert_eq!(parse_number("-0.5"), Some((0, None)));
        assert_eq!(parse_number("-3.0"), Some((-3, None)));
    }

    #[test]
    fn sums_of_decimals() {
        let f = |t: &str| {
            eval_float(
                t,
                MathMode {
                    pri: true,
                    truncate: false,
                },
            )
        };
        assert_eq!(f("0.5+0.25"), Some(0.75));
        assert_eq!(f("1.5-0.25"), Some(1.25));
        assert_eq!(f("1 - 2 - 3"), Some(-4.0));
        assert_eq!(f("2*3*4"), Some(24.0));
        assert_eq!(f("12/3/2"), Some(2.0));
        assert_eq!(f("2*3+4"), Some(10.0));
        assert_eq!(f("2+3*4"), Some(14.0));
        assert_eq!(f("-2.5"), Some(-2.5));
        assert_eq!(f("--2.5"), Some(2.5));
        assert_eq!(f("2*-3"), Some(-6.0));
        assert_eq!(f("(1+2)*3"), Some(9.0));
        assert_eq!(f("(1+2"), None);
        assert_eq!(f("$10+1"), Some(17.0));
        assert_eq!(f(" 1 + 1 "), Some(2.0));
        assert_eq!(f("round(2.5)"), Some(3.0));
        assert_eq!(f("round(-2.5)"), Some(-3.0));
        assert_eq!(f("round(1.2345,2)"), Some(1.23));
        assert_eq!(f("floor(-1.5)"), Some(-2.0));
        assert_eq!(f("floor(1.5)"), Some(1.0));
        assert_eq!(f("ceil(1.2)"), Some(2.0));
        assert_eq!(f("ceil(-1.2)"), Some(-1.0));
        assert_eq!(f("ceil(1.2"), None);
        assert_eq!(f("ceil(1.2;3)"), None);
        assert_eq!(f("nothing(1.2)"), None);
        assert_eq!(f("floor(1.5, 2)"), None);
        assert_eq!(f("2**3"), Some(8.0));
        assert_eq!(f("1/4"), Some(0.25));
        assert_eq!(f(""), None);
    }
}
