//! Relocatable object files: what one assembled file leaves for the linker.
//!
//! An [`Object`] has *sections* (the file's segments: bytes, plus relocations that say which of
//! those bytes depend on addresses not yet known), the names it *exports* and the names it
//! *imports* (with the address size the code was written for). The file format is small and
//! versioned (magic `A65O`, version 1): varints for numbers, length-prefixed strings. Reading
//! never panics; a damaged file is an [`ObjectError`].

use crate::expr::{BinOp, Env, EvalError, Expr, UnOp};

/// The first four bytes of an object file.
pub const MAGIC: &[u8; 4] = b"A65O";
/// The version of the format this build writes and reads.
pub const VERSION: u8 = 1;

/// A value the linker computes: numbers, positions in sections, names from other files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ex {
    Num(i64),
    /// A name that another file exports (or this one does).
    Sym(String),
    /// `offset` bytes into section number `.0` of this object.
    Section(u32, i64),
    Unary(UnOp, Box<Ex>),
    Binary(BinOp, Box<Ex>, Box<Ex>),
}

impl Ex {
    /// Does this refer to the name?
    pub fn mentions(&self, name: &str) -> bool {
        match self {
            Ex::Sym(n) => n == name,
            Ex::Num(_) | Ex::Section(..) => false,
            Ex::Unary(_, e) => e.mentions(name),
            Ex::Binary(_, a, b) => a.mentions(name) || b.mentions(name),
        }
    }

    /// The value, given where each section of the object is and what each name means.
    pub fn eval(
        &self,
        section: &dyn Fn(u32) -> Option<i64>,
        symbol: &dyn Fn(&str) -> Option<i64>,
    ) -> Result<i64, EvalError> {
        let expr = self.to_expr(section, symbol)?;
        let symbols = Default::default();
        expr.eval(
            &Env {
                symbols: &symbols,
                pc: 0,
                lenient: false,
                funcs: None,
            },
            &mut false,
        )
    }

    fn to_expr(
        &self,
        section: &dyn Fn(u32) -> Option<i64>,
        symbol: &dyn Fn(&str) -> Option<i64>,
    ) -> Result<Expr, EvalError> {
        Ok(match self {
            Ex::Num(value) => Expr::Num {
                value: *value,
                digits: None,
            },
            Ex::Sym(name) => Expr::Num {
                value: symbol(name).ok_or_else(|| EvalError::Undefined(name.clone()))?,
                digits: None,
            },
            Ex::Section(index, offset) => Expr::Num {
                value: section(*index)
                    .ok_or_else(|| EvalError::Undefined(format!("section {index}")))?
                    + offset,
                digits: None,
            },
            Ex::Unary(op, e) => Expr::Unary(*op, Box::new(e.to_expr(section, symbol)?)),
            Ex::Binary(op, a, b) => Expr::Binary(
                *op,
                Box::new(a.to_expr(section, symbol)?),
                Box::new(b.to_expr(section, symbol)?),
            ),
        })
    }

    /// Is this a plain number (no section or name in it)?
    pub fn is_constant(&self) -> bool {
        match self {
            Ex::Num(_) => true,
            Ex::Sym(_) | Ex::Section(..) => false,
            Ex::Unary(_, e) => e.is_constant(),
            Ex::Binary(_, a, b) => a.is_constant() && b.is_constant(),
        }
    }
}

/// How the linker checks and writes a relocated value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelocKind {
    /// The value must fit in `size` bytes (signed or unsigned), as written in the source.
    Value,
    /// A 16-bit address operand: the bank byte is dropped, as ca65's linker does.
    Address,
    /// A branch displacement: the expression is `target - next pc`; it must fit a signed `size`.
    Branch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reloc {
    /// Where in the section the value goes.
    pub offset: u32,
    /// How many bytes (1 to 3).
    pub size: u8,
    pub kind: RelocKind,
    pub value: Ex,
    /// Where in the source it came from (`file:line`), for error messages; empty if unknown.
    pub at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub name: String,
    /// Its address must be a multiple of this (1 for no requirement).
    pub align: u32,
    pub bytes: Vec<u8>,
    pub relocs: Vec<Reloc>,
}

/// How wide an address the code was written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AddrSize {
    /// Direct page: one byte.
    Zero = 0,
    /// Within the bank: two bytes.
    Absolute = 1,
    /// A full 24-bit address.
    Far = 2,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    pub name: String,
    pub value: Ex,
    pub size: AddrSize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub name: String,
    pub size: AddrSize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Object {
    /// The source file, for messages.
    pub name: String,
    pub sections: Vec<Section>,
    pub exports: Vec<Export>,
    pub imports: Vec<Import>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ObjectError {
    #[error("not an as65c816 object file (bad magic)")]
    BadMagic,
    #[error("object file version {0} is not supported (this build reads version {VERSION})")]
    BadVersion(u8),
    #[error("the object file ends early")]
    Truncated,
    #[error("the object file is damaged: {0}")]
    Corrupt(&'static str),
}

// --- writing ---

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value & 0x7F) as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn put_signed(out: &mut Vec<u8>, value: i64) {
    put_varint(out, ((value << 1) ^ (value >> 63)) as u64);
}

fn put_str(out: &mut Vec<u8>, text: &str) {
    put_varint(out, text.len() as u64);
    out.extend_from_slice(text.as_bytes());
}

const UNARY: [UnOp; 6] = [
    UnOp::Neg,
    UnOp::Not,
    UnOp::Plus,
    UnOp::Low,
    UnOp::High,
    UnOp::Bank,
];
const BINARY: [BinOp; 19] = [
    BinOp::Add,
    BinOp::Sub,
    BinOp::Mul,
    BinOp::Div,
    BinOp::And,
    BinOp::Or,
    BinOp::Xor,
    BinOp::Shl,
    BinOp::Shr,
    BinOp::Eq,
    BinOp::Ne,
    BinOp::Lt,
    BinOp::Gt,
    BinOp::Le,
    BinOp::Ge,
    BinOp::LAnd,
    BinOp::LOr,
    BinOp::Mod,
    BinOp::Pow,
];

fn put_ex(out: &mut Vec<u8>, ex: &Ex) {
    match ex {
        Ex::Num(n) => {
            out.push(0);
            put_signed(out, *n);
        }
        Ex::Sym(name) => {
            out.push(1);
            put_str(out, name);
        }
        Ex::Section(index, offset) => {
            out.push(2);
            put_varint(out, u64::from(*index));
            put_signed(out, *offset);
        }
        Ex::Unary(op, e) => {
            out.push(3);
            out.push(UNARY.iter().position(|o| o == op).expect("listed") as u8);
            put_ex(out, e);
        }
        Ex::Binary(op, a, b) => {
            out.push(4);
            out.push(BINARY.iter().position(|o| o == op).expect("listed") as u8);
            put_ex(out, a);
            put_ex(out, b);
        }
    }
}

impl Object {
    /// The bytes of the object file.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.push(VERSION);
        put_str(&mut out, &self.name);
        put_varint(&mut out, self.sections.len() as u64);
        for s in &self.sections {
            put_str(&mut out, &s.name);
            put_varint(&mut out, u64::from(s.align));
            put_varint(&mut out, s.bytes.len() as u64);
            out.extend_from_slice(&s.bytes);
            put_varint(&mut out, s.relocs.len() as u64);
            for r in &s.relocs {
                put_varint(&mut out, u64::from(r.offset));
                out.push(r.size);
                out.push(match r.kind {
                    RelocKind::Value => 0,
                    RelocKind::Address => 1,
                    RelocKind::Branch => 2,
                });
                put_str(&mut out, &r.at);
                put_ex(&mut out, &r.value);
            }
        }
        put_varint(&mut out, self.exports.len() as u64);
        for e in &self.exports {
            put_str(&mut out, &e.name);
            out.push(e.size as u8);
            put_ex(&mut out, &e.value);
        }
        put_varint(&mut out, self.imports.len() as u64);
        for i in &self.imports {
            put_str(&mut out, &i.name);
            out.push(i.size as u8);
        }
        out
    }

    /// Read an object file.
    pub fn from_bytes(bytes: &[u8]) -> Result<Object, ObjectError> {
        let mut r = Reader { bytes, at: 0 };
        if r.take(4).map_err(|_| ObjectError::BadMagic)? != MAGIC {
            return Err(ObjectError::BadMagic);
        }
        let version = r.byte()?;
        if version != VERSION {
            return Err(ObjectError::BadVersion(version));
        }
        let mut object = Object {
            name: r.string()?,
            ..Object::default()
        };
        for _ in 0..r.count()? {
            let name = r.string()?;
            let align =
                u32::try_from(r.varint()?)
                    .ok()
                    .filter(|a| *a >= 1)
                    .ok_or(ObjectError::Corrupt(
                        "a section's alignment is not 1 or more",
                    ))?;
            let len = r.count()?;
            let data = r.take(len)?.to_vec();
            let mut relocs = Vec::new();
            for _ in 0..r.count()? {
                let offset = r.u32()?;
                let size = r.byte()?;
                if !(1..=3).contains(&size) {
                    return Err(ObjectError::Corrupt("a relocation is not 1 to 3 bytes"));
                }
                let kind = match r.byte()? {
                    0 => RelocKind::Value,
                    1 => RelocKind::Address,
                    2 => RelocKind::Branch,
                    _ => return Err(ObjectError::Corrupt("an unknown relocation kind")),
                };
                if u64::from(offset) + u64::from(size) > data.len() as u64 {
                    return Err(ObjectError::Corrupt("a relocation is outside its section"));
                }
                let at = r.string()?;
                relocs.push(Reloc {
                    offset,
                    size,
                    kind,
                    value: r.ex(0)?,
                    at,
                });
            }
            object.sections.push(Section {
                name,
                align,
                bytes: data,
                relocs,
            });
        }
        for _ in 0..r.count()? {
            let name = r.string()?;
            let size = r.size()?;
            object.exports.push(Export {
                name,
                size,
                value: r.ex(0)?,
            });
        }
        for _ in 0..r.count()? {
            let name = r.string()?;
            object.imports.push(Import {
                name,
                size: r.size()?,
            });
        }
        if r.at != bytes.len() {
            return Err(ObjectError::Corrupt("there is data after the end"));
        }
        Ok(object)
    }
}

// --- reading ---

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], ObjectError> {
        let end = self.at.checked_add(n).ok_or(ObjectError::Truncated)?;
        let slice = self.bytes.get(self.at..end).ok_or(ObjectError::Truncated)?;
        self.at = end;
        Ok(slice)
    }

    fn byte(&mut self) -> Result<u8, ObjectError> {
        Ok(self.take(1)?[0])
    }

    fn varint(&mut self) -> Result<u64, ObjectError> {
        let mut value = 0u64;
        for shift in (0..70).step_by(7) {
            let byte = self.byte()?;
            if shift == 63 && byte > 1 {
                return Err(ObjectError::Corrupt("a number is too large"));
            }
            value |= u64::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(ObjectError::Corrupt("a number is too long"))
    }

    fn signed(&mut self) -> Result<i64, ObjectError> {
        let v = self.varint()?;
        Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
    }

    fn u32(&mut self) -> Result<u32, ObjectError> {
        u32::try_from(self.varint()?).map_err(|_| ObjectError::Corrupt("a number is too large"))
    }

    /// A length or count: it cannot be more than what is left to read (so a damaged file cannot
    /// make us allocate).
    fn count(&mut self) -> Result<usize, ObjectError> {
        let n = self.varint()?;
        usize::try_from(n)
            .ok()
            .filter(|n| *n <= self.bytes.len() - self.at)
            .ok_or(ObjectError::Truncated)
    }

    fn string(&mut self) -> Result<String, ObjectError> {
        let len = self.count()?;
        String::from_utf8(self.take(len)?.to_vec())
            .map_err(|_| ObjectError::Corrupt("a name is not UTF-8"))
    }

    fn size(&mut self) -> Result<AddrSize, ObjectError> {
        match self.byte()? {
            0 => Ok(AddrSize::Zero),
            1 => Ok(AddrSize::Absolute),
            2 => Ok(AddrSize::Far),
            _ => Err(ObjectError::Corrupt("an unknown address size")),
        }
    }

    fn ex(&mut self, depth: u32) -> Result<Ex, ObjectError> {
        if depth > 64 {
            return Err(ObjectError::Corrupt("an expression is nested too deeply"));
        }
        Ok(match self.byte()? {
            0 => Ex::Num(self.signed()?),
            1 => Ex::Sym(self.string()?),
            2 => Ex::Section(self.u32()?, self.signed()?),
            3 => {
                let op = *UNARY
                    .get(usize::from(self.byte()?))
                    .ok_or(ObjectError::Corrupt("an unknown operator"))?;
                Ex::Unary(op, Box::new(self.ex(depth + 1)?))
            }
            4 => {
                let op = *BINARY
                    .get(usize::from(self.byte()?))
                    .ok_or(ObjectError::Corrupt("an unknown operator"))?;
                let a = self.ex(depth + 1)?;
                Ex::Binary(op, Box::new(a), Box::new(self.ex(depth + 1)?))
            }
            _ => return Err(ObjectError::Corrupt("an unknown expression kind")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Object {
        Object {
            name: "main.s".into(),
            sections: vec![
                Section {
                    name: "CODE".into(),
                    align: 256,
                    bytes: vec![0x20, 0, 0, 0xEA, 0xA9, 0],
                    relocs: vec![
                        Reloc {
                            offset: 1,
                            size: 2,
                            kind: RelocKind::Address,
                            value: Ex::Sym("far_away".into()),
                            at: "main.s:3".into(),
                        },
                        Reloc {
                            offset: 5,
                            size: 1,
                            kind: RelocKind::Value,
                            value: Ex::Unary(
                                UnOp::High,
                                Box::new(Ex::Binary(
                                    BinOp::Add,
                                    Box::new(Ex::Section(0, -3)),
                                    Box::new(Ex::Num(i64::MIN)),
                                )),
                            ),
                            at: "main.s:4".into(),
                        },
                    ],
                },
                Section {
                    name: "DATA".into(),
                    align: 1,
                    bytes: vec![],
                    relocs: vec![],
                },
            ],
            exports: vec![Export {
                name: "start".into(),
                value: Ex::Section(0, 0),
                size: AddrSize::Absolute,
            }],
            imports: vec![Import {
                name: "far_away".into(),
                size: AddrSize::Far,
            }],
        }
    }

    #[test]
    fn an_object_survives_a_round_trip() {
        let object = sample();
        let bytes = object.to_bytes();
        assert_eq!(&bytes[..4], b"A65O");
        assert_eq!(Object::from_bytes(&bytes), Ok(object));
        assert_eq!(
            Object::from_bytes(&Object::default().to_bytes()),
            Ok(Object::default())
        );
    }

    #[test]
    fn every_truncation_is_an_error_not_a_panic() {
        let bytes = sample().to_bytes();
        for len in 0..bytes.len() {
            assert!(Object::from_bytes(&bytes[..len]).is_err(), "length {len}");
        }
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(matches!(
            Object::from_bytes(&extra),
            Err(ObjectError::Corrupt(_))
        ));
    }

    #[test]
    fn any_single_byte_damage_is_handled() {
        let bytes = sample().to_bytes();
        for i in 0..bytes.len() {
            for value in [0u8, 1, 0x7F, 0x80, 0xFF] {
                let mut damaged = bytes.clone();
                damaged[i] = value;
                let _ = Object::from_bytes(&damaged); // must not panic or allocate wildly
            }
        }
    }

    #[test]
    fn the_header_is_checked() {
        assert_eq!(Object::from_bytes(b""), Err(ObjectError::BadMagic));
        assert_eq!(Object::from_bytes(b"XXXX\x01"), Err(ObjectError::BadMagic));
        assert_eq!(
            Object::from_bytes(b"A65O\x09"),
            Err(ObjectError::BadVersion(9))
        );
        let message = ObjectError::BadVersion(9).to_string();
        assert!(message.contains('9') && message.contains('1'), "{message}");
    }

    #[test]
    fn expressions_are_evaluated_with_the_linkers_values() {
        let ex = Ex::Binary(
            BinOp::Add,
            Box::new(Ex::Section(1, 4)),
            Box::new(Ex::Unary(UnOp::Low, Box::new(Ex::Sym("x".into())))),
        );
        let section = |i: u32| (i == 1).then_some(0x8000);
        let symbol = |n: &str| (n == "x").then_some(0x1234);
        assert_eq!(ex.eval(&section, &symbol), Ok(0x8004 + 0x34));
        assert_eq!(
            ex.eval(&section, &|_| None),
            Err(EvalError::Undefined("x".into()))
        );
        assert!(matches!(
            ex.eval(&|_| None, &symbol),
            Err(EvalError::Undefined(_))
        ));
        assert!(Ex::Binary(BinOp::Mul, Box::new(Ex::Num(2)), Box::new(Ex::Num(3))).is_constant());
        assert!(!ex.is_constant());
    }
}
