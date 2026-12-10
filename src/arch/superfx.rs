//! The Super FX (GSU), as asar writes it: `add r1`, `add #3`, `ibt r1,#$12`, `move r1,r2`,
//! `lm r1,($1234)`, `moveb r1,(r2)`, `bra label`.
//!
//! Most instructions are a byte, with a register number added to it. `ALT1`, `ALT2` and `ALT3`
//! ($3D, $3E, $3F) change what the next opcode means, so an instruction that needs one starts with
//! it. `to`, `with` and `from` are prefixes too: `move r1,r2` is `with r2` then `to r1`.

use super::{Field, FieldKind, Template, split_operands};

/// Instructions without an operand: name, prefix (0 for none), opcode.
const IMPLIED: &[(&str, u8, u8)] = &[
    ("stop", 0, 0x00),
    ("nop", 0, 0x01),
    ("cache", 0, 0x02),
    ("lsr", 0, 0x03),
    ("rol", 0, 0x04),
    ("loop", 0, 0x3C),
    ("alt1", 0, 0x3D),
    ("alt2", 0, 0x3E),
    ("alt3", 0, 0x3F),
    ("plot", 0, 0x4C),
    ("swap", 0, 0x4D),
    ("color", 0, 0x4E),
    ("not", 0, 0x4F),
    ("merge", 0, 0x70),
    ("sbk", 0, 0x90),
    ("sex", 0, 0x95),
    ("asr", 0, 0x96),
    ("ror", 0, 0x97),
    ("lob", 0, 0x9E),
    ("fmult", 0, 0x9F),
    ("hib", 0, 0xC0),
    ("getc", 0, 0xDF),
    ("getb", 0, 0xEF),
    ("rpix", 0x3D, 0x4C),
    ("cmode", 0x3D, 0x4E),
    ("div2", 0x3D, 0x96),
    ("lmult", 0x3D, 0x9F),
    ("getbh", 0x3D, 0xEF),
    ("ramb", 0x3E, 0xDF),
    ("getbl", 0x3E, 0xEF),
    ("romb", 0x3F, 0xDF),
    ("getbs", 0x3F, 0xEF),
];

/// An instruction with a register number: name, prefix, opcode base, and the registers allowed.
type RegisterRow = (&'static str, u8, u8, u8, u8);

/// `name rN`
const REGISTER: &[RegisterRow] = &[
    ("to", 0, 0x10, 0, 15),
    ("with", 0, 0x20, 0, 15),
    ("add", 0, 0x50, 0, 15),
    ("sub", 0, 0x60, 0, 15),
    ("and", 0, 0x70, 1, 15),
    ("mult", 0, 0x80, 0, 15),
    ("jmp", 0, 0x90, 8, 13),
    ("from", 0, 0xB0, 0, 15),
    ("or", 0, 0xC0, 1, 15),
    ("inc", 0, 0xD0, 0, 14),
    ("dec", 0, 0xE0, 0, 14),
    ("adc", 0x3D, 0x50, 0, 15),
    ("sbc", 0x3D, 0x60, 0, 15),
    ("bic", 0x3D, 0x70, 1, 15),
    ("umult", 0x3D, 0x80, 0, 15),
    ("ljmp", 0x3D, 0x90, 8, 13),
    ("xor", 0x3D, 0xC0, 1, 15),
    ("cmp", 0x3F, 0x60, 0, 15),
];

/// `name #n` (n is a register-sized number: 0 to 15)
const NUMBER: &[RegisterRow] = &[
    ("link", 0, 0x90, 1, 4),
    ("add", 0x3E, 0x50, 0, 15),
    ("sub", 0x3E, 0x60, 0, 15),
    ("and", 0x3E, 0x70, 1, 15),
    ("mult", 0x3E, 0x80, 0, 15),
    ("or", 0x3E, 0xC0, 1, 15),
    ("adc", 0x3F, 0x50, 0, 15),
    ("bic", 0x3F, 0x70, 1, 15),
    ("umult", 0x3F, 0x80, 0, 15),
    ("xor", 0x3F, 0xC0, 1, 15),
];

/// `name (rN)`
const INDIRECT: &[RegisterRow] = &[
    ("stw", 0, 0x30, 0, 11),
    ("ldw", 0, 0x40, 0, 11),
    ("stb", 0x3D, 0x30, 0, 11),
    ("ldb", 0x3D, 0x40, 0, 11),
];

const BRANCHES: &[(&str, u8)] = &[
    ("bra", 0x05),
    ("bge", 0x06),
    ("blt", 0x07),
    ("bne", 0x08),
    ("beq", 0x09),
    ("bpl", 0x0A),
    ("bmi", 0x0B),
    ("bcc", 0x0C),
    ("bcs", 0x0D),
    ("bvc", 0x0E),
    ("bvs", 0x0F),
];

/// `rN`, N from 0 to 15.
fn register(text: &str) -> Option<u8> {
    let digits = text.strip_prefix(['r', 'R'])?;
    number_of(digits)
}

/// 0 to 15, written as one digit, or two starting with 1.
fn number_of(digits: &str) -> Option<u8> {
    let bytes = digits.as_bytes();
    match bytes {
        [d] if d.is_ascii_digit() => Some(d - b'0'),
        [b'1', d @ b'0'..=b'5'] => Some(10 + (d - b'0')),
        _ => None,
    }
}

/// `#n`, n a register number written out.
fn hash_number(text: &str) -> Option<u8> {
    number_of(text.strip_prefix('#')?)
}

/// `(rN)`
fn indirect(text: &str) -> Option<u8> {
    register(text.strip_prefix('(')?.strip_suffix(')')?)
}

/// `(expression)`: the expression, if the parentheses are the whole of it (not `($10)+($20)`).
fn address(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('(')?.strip_suffix(')')?;
    let mut depth = 0i32;
    for c in inner.chars() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            _ => {}
        }
    }
    (depth == 0).then_some(inner)
}

fn field(src: &str, width: u8, kind: FieldKind) -> Field {
    Field {
        src: src.to_string(),
        width,
        kind,
    }
}

/// Prefix (if any), then the opcode, as the bytes of an instruction.
fn bytes(prefix: u8, opcode: u8) -> Vec<u8> {
    if prefix == 0 {
        vec![opcode]
    } else {
        vec![prefix, opcode]
    }
}

fn one(bytes: &[u8], fields: Vec<Field>) -> Option<Vec<Template>> {
    Some(vec![Template::new(bytes, fields)])
}

/// A register-numbered instruction, if `name` is one in `rows`.
fn numbered(
    rows: &[RegisterRow],
    name: &str,
    n: u8,
    what: &str,
) -> Result<Option<Vec<Template>>, String> {
    let Some(&(_, prefix, base, low, high)) = rows.iter().find(|r| r.0 == name) else {
        return Ok(None);
    };
    if !(low..=high).contains(&n) {
        return Err(format!(
            "`{name} {what}`: the number is {low} to {high} here"
        ));
    }
    Ok(one(&bytes(prefix, base + n), vec![]))
}

/// The encodings of `mnemonic operand`, or `None` if it is not a Super FX instruction.
pub fn encode(
    mnemonic: &str,
    _suffix: Option<u8>,
    operand: &str,
) -> Result<Option<Vec<Template>>, String> {
    let name = mnemonic.to_ascii_lowercase();
    let operands = split_operands(operand);
    match operands.as_slice() {
        [] => Ok(IMPLIED
            .iter()
            .find(|r| r.0 == name)
            .and_then(|&(_, prefix, opcode)| one(&bytes(prefix, opcode), vec![]))),
        [one_operand] => single(&name, one_operand),
        [first, second] => double(&name, first, second),
        _ => Ok(None),
    }
}

fn single(name: &str, arg: &str) -> Result<Option<Vec<Template>>, String> {
    if let Some(n) = register(arg)
        && let Some(found) = numbered(REGISTER, name, n, arg)?
    {
        return Ok(Some(found));
    }
    if let Some(n) = hash_number(arg)
        && let Some(found) = numbered(NUMBER, name, n, arg)?
    {
        return Ok(Some(found));
    }
    if let Some(n) = indirect(arg)
        && let Some(found) = numbered(INDIRECT, name, n, arg)?
    {
        return Ok(Some(found));
    }
    Ok(BRANCHES.iter().find(|b| b.0 == name).and_then(|&(_, op)| {
        one(
            &[op],
            vec![field(
                arg,
                1,
                FieldKind::Rel {
                    short_is_distance: true,
                },
            )],
        )
    }))
}

fn double(name: &str, first: &str, second: &str) -> Result<Option<Vec<Template>>, String> {
    if let Some(dest) = register(first) {
        if let Some(src) = register(second) {
            return Ok(match name {
                "move" => one(&[0x20 + src, 0x10 + dest], vec![]),
                "moves" => one(&[0x20 + dest, 0xB0 + src], vec![]),
                _ => None,
            });
        }
        if let Some(value) = second.strip_prefix('#') {
            if value.trim().is_empty() {
                return Err("`#` needs a number after it".to_string());
            }
            return Ok(match name {
                "ibt" => one(&[0xA0 + dest], vec![field(value, 1, FieldKind::Value)]),
                "iwt" => one(&[0xF0 + dest], vec![field(value, 2, FieldKind::Value)]),
                // The short form for a number that a signed byte holds, the long one for the rest.
                "move" => Some(vec![
                    Template::new(&[0xA0 + dest], vec![field(value, 1, FieldKind::SignedByte)]),
                    Template::new(&[0xF0 + dest], vec![field(value, 2, FieldKind::Value)]),
                ]),
                _ => None,
            });
        }
        if let Some(src) = indirect(second) {
            return Ok(match name {
                "moveb" if dest == 0 => one(&[0x3D, 0x40 + src], vec![]),
                "moveb" => one(&[0x10 + dest, 0x3D, 0x40 + src], vec![]),
                "movew" if dest == 0 => one(&[0x40 + src], vec![]),
                "movew" => one(&[0x10 + dest, 0x40 + src], vec![]),
                _ => None,
            });
        }
        if let Some(addr) = address(second) {
            let long = Template::new(&[0x3D, 0xF0 + dest], vec![field(addr, 2, FieldKind::Value)]);
            let short = Template::new(
                &[0x3D, 0xA0 + dest],
                vec![field(addr, 1, FieldKind::HalfAddress)],
            );
            return Ok(match name {
                "lm" => Some(vec![long]),
                "lms" => Some(vec![short]),
                "move" => Some(vec![short, long]),
                _ => None,
            });
        }
        if name == "lea" {
            return Ok(one(
                &[0xF0 + dest],
                vec![field(second, 2, FieldKind::Value)],
            ));
        }
        return Ok(None);
    }
    if let Some(src) = register(second) {
        if let Some(held) = indirect(first) {
            // As asar has it: the register in the parentheses is the one that is `from`.
            return Ok(match name {
                "moveb" if held == 0 => one(&[0x3D, 0x30 + src], vec![]),
                "moveb" => one(&[0xB0 + held, 0x3D, 0x30 + src], vec![]),
                "movew" if held == 0 => one(&[0x30 + src], vec![]),
                "movew" => one(&[0xB0 + held, 0x30 + src], vec![]),
                _ => None,
            });
        }
        if let Some(addr) = address(first) {
            let long = Template::new(&[0x3E, 0xF0 + src], vec![field(addr, 2, FieldKind::Value)]);
            let short = Template::new(
                &[0x3E, 0xA0 + src],
                vec![field(addr, 1, FieldKind::HalfAddress)],
            );
            return Ok(match name {
                "sm" => Some(vec![long]),
                "sms" => Some(vec![short]),
                "move" => Some(vec![short, long]),
                _ => None,
            });
        }
    }
    Ok(None)
}

/// Whether `name` is a Super FX instruction.
pub fn has_mnemonic(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    IMPLIED.iter().any(|r| r.0 == name)
        || REGISTER
            .iter()
            .chain(NUMBER)
            .chain(INDIRECT)
            .any(|r| r.0 == name)
        || BRANCHES.iter().any(|b| b.0 == name)
        || [
            "move", "moves", "moveb", "movew", "ibt", "iwt", "lm", "lms", "sm", "sms", "lea",
        ]
        .contains(&name.as_str())
}

/// Every Super FX instruction name, sorted.
pub fn mnemonics() -> Vec<String> {
    let mut names: Vec<String> = IMPLIED.iter().map(|r| r.0.to_string()).collect();
    names.extend(
        REGISTER
            .iter()
            .chain(NUMBER)
            .chain(INDIRECT)
            .map(|r| r.0.to_string()),
    );
    names.extend(BRANCHES.iter().map(|b| b.0.to_string()));
    names.extend(
        [
            "move", "moves", "moveb", "movew", "ibt", "iwt", "lm", "lms", "sm", "sms", "lea",
        ]
        .map(String::from),
    );
    names.sort();
    names.dedup();
    names
}

/// The forms of an instruction.
pub fn forms(name: &str) -> Vec<super::Form> {
    let name = name.to_ascii_lowercase();
    let hex = |prefix: u8, op: u8| {
        if prefix == 0 {
            format!("{op:02X}")
        } else {
            format!("{prefix:02X} {op:02X}")
        }
    };
    let form = |syntax: String, opcode: String, bytes: usize| super::Form {
        syntax,
        opcode,
        bytes,
    };
    let mut out = Vec::new();
    for &(n, prefix, op) in IMPLIED {
        if n == name {
            out.push(form(
                name.clone(),
                hex(prefix, op),
                1 + usize::from(prefix != 0),
            ));
        }
    }
    let ranged = |rows: &[RegisterRow], shape: &str, out: &mut Vec<super::Form>| {
        for &(n, prefix, base, low, high) in rows {
            if n == name {
                out.push(form(
                    format!("{name} {}", shape.replace('N', &format!("{low}..{high}"))),
                    format!("{} + n", hex(prefix, base)),
                    1 + usize::from(prefix != 0),
                ));
            }
        }
    };
    ranged(REGISTER, "rN", &mut out);
    ranged(NUMBER, "#N", &mut out);
    ranged(INDIRECT, "(rN)", &mut out);
    if let Some(&(_, op)) = BRANCHES.iter().find(|b| b.0 == name) {
        out.push(form(format!("{name} label"), format!("{op:02X}"), 2));
    }
    let extra: &[(&str, &str, &str, usize)] = &[
        ("move", "move rA,rB", "2B 1A (with, to)", 2),
        ("move", "move rA,#n", "An + n or Fn + n", 2),
        ("move", "move rA,(addr)", "3D An or 3D Fn", 3),
        ("move", "move (addr),rA", "3E An or 3E Fn", 3),
        ("moves", "moves rA,rB", "2A Bn", 2),
        ("moveb", "moveb rA,(rB)", "1A 3D 4B", 3),
        ("moveb", "moveb (rA),rB", "BA 3D 3B", 3),
        ("movew", "movew rA,(rB)", "1A 4B", 2),
        ("movew", "movew (rA),rB", "BA 3B", 2),
        ("ibt", "ibt rN,#byte", "An", 2),
        ("iwt", "iwt rN,#word", "Fn", 3),
        ("lea", "lea rN,addr", "Fn", 3),
        ("lm", "lm rN,(addr)", "3D Fn", 4),
        ("lms", "lms rN,(addr)", "3D An", 3),
        ("sm", "sm (addr),rN", "3E Fn", 4),
        ("sms", "sms (addr),rN", "3E An", 3),
    ];
    for &(n, syntax, opcode, bytes) in extra {
        if n == name {
            out.push(form(syntax.to_string(), opcode.to_string(), bytes));
        }
    }
    out
}

/// `rN` or `(rN)`: a register, written in lower case.
pub fn is_register_text(word: &str) -> bool {
    register(word).is_some() || indirect(word).is_some()
}

/// What reading one opcode (after an optional `ALT` prefix) gave.
enum Read {
    Done(String, usize),
    /// An instruction that needs more bytes than there are.
    Cut,
    /// Not an instruction in this form.
    No,
}

fn read(prefix: u8, bytes: &[u8], address: u32) -> Read {
    // `bytes` starts at the opcode; `skip` is the prefix that came before it.
    let skip = usize::from(prefix != 0);
    let op = bytes[0];
    let done = |text: String, extra: usize| Read::Done(text, skip + 1 + extra);
    if let Some(&(name, ..)) = IMPLIED.iter().find(|r| r.1 == prefix && r.2 == op) {
        return done(name.to_string(), 0);
    }
    let in_rows = |rows: &[RegisterRow]| {
        rows.iter().find_map(|&(name, p, base, low, high)| {
            let n = op.wrapping_sub(base);
            (p == prefix && op >= base && (low..=high).contains(&n)).then_some((name, n))
        })
    };
    if let Some((name, n)) = in_rows(REGISTER) {
        return done(format!("{name} r{n}"), 0);
    }
    if let Some((name, n)) = in_rows(NUMBER) {
        return done(format!("{name} #{n}"), 0);
    }
    if let Some((name, n)) = in_rows(INDIRECT) {
        return done(format!("{name} (r{n})"), 0);
    }
    let operand = |n: usize| bytes.get(1..=n);
    match (prefix, op) {
        (0, 0x05..=0x0F) => {
            let Some(&[offset]) = operand(1) else {
                return Read::Cut;
            };
            let target = address
                .wrapping_add(2)
                .wrapping_add(i32::from(offset as i8) as u32)
                & 0xFF_FFFF;
            let name = BRANCHES.iter().find(|b| b.1 == op).map_or("", |b| b.0);
            done(format!("{name} ${target:04X}"), 1)
        }
        (0, 0xA0..=0xAF) => match operand(1) {
            Some(&[b]) => done(format!("ibt r{},#${b:02X}", op - 0xA0), 1),
            _ => Read::Cut,
        },
        (0, 0xF0..=0xFF) => match operand(2) {
            Some(&[lo, hi]) => done(
                format!("iwt r{},#${:04X}", op - 0xF0, u16::from_le_bytes([lo, hi])),
                2,
            ),
            _ => Read::Cut,
        },
        (0x3D, 0xA0..=0xAF) => match operand(1) {
            Some(&[b]) => done(format!("lms r{},(${:04X})", op - 0xA0, u16::from(b) * 2), 1),
            _ => Read::Cut,
        },
        (0x3D, 0xF0..=0xFF) => match operand(2) {
            Some(&[lo, hi]) => done(
                format!("lm r{},(${:04X})", op - 0xF0, u16::from_le_bytes([lo, hi])),
                2,
            ),
            _ => Read::Cut,
        },
        (0x3E, 0xA0..=0xAF) => match operand(1) {
            Some(&[b]) => done(format!("sms (${:04X}),r{}", u16::from(b) * 2, op - 0xA0), 1),
            _ => Read::Cut,
        },
        (0x3E, 0xF0..=0xFF) => match operand(2) {
            Some(&[lo, hi]) => done(
                format!("sm (${:04X}),r{}", u16::from_le_bytes([lo, hi]), op - 0xF0),
                2,
            ),
            _ => Read::Cut,
        },
        _ => Read::No,
    }
}

/// The instruction at the start of `bytes`, as source, and how many bytes it takes. `None` if the
/// bytes end in the middle of it. An `ALT` prefix is joined to the opcode after it (`alt1`,
/// `add r1` is written `adc r1`); if they do not make an instruction it stands alone.
pub fn disassemble(bytes: &[u8], address: u32) -> Option<(String, usize)> {
    let first = *bytes.first()?;
    if matches!(first, 0x3D..=0x3F) && bytes.len() >= 2 {
        match read(first, &bytes[1..], address.wrapping_add(1)) {
            Read::Done(text, len) => return Some((text, len)),
            Read::Cut => return Option::None,
            Read::No => {}
        }
    }
    match read(0, bytes, address) {
        Read::Done(text, len) => Some((text, len)),
        Read::Cut => Option::None,
        Read::No => Some((format!(".db ${first:02X}"), 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes and fields of the first (shortest) encoding.
    fn shape(mnemonic: &str, operand: &str) -> Option<String> {
        let templates = encode(mnemonic, None, operand).unwrap()?;
        let t = &templates[0];
        let mut text: Vec<String> = t.bytes.iter().map(|b| format!("{b:02X}")).collect();
        text.extend(t.fields.iter().map(|f| format!("[{}]", f.src)));
        Some(text.join(" "))
    }

    #[test]
    fn registers_numbers_and_the_prefixes() {
        assert_eq!(shape("stop", "").unwrap(), "00");
        assert_eq!(shape("to", "r5").unwrap(), "15");
        assert_eq!(shape("ADD", "R15").unwrap(), "5F");
        assert_eq!(shape("adc", "r3").unwrap(), "3D 53");
        assert_eq!(shape("cmp", "r0").unwrap(), "3F 60");
        assert_eq!(shape("add", "#7").unwrap(), "3E 57");
        assert_eq!(shape("adc", "#15").unwrap(), "3F 5F");
        assert_eq!(shape("link", "#4").unwrap(), "94");
        assert_eq!(shape("ldb", "(r11)").unwrap(), "3D 4B");
        assert_eq!(shape("stw", "(r0)").unwrap(), "30");
        assert_eq!(shape("rpix", "").unwrap(), "3D 4C");
        assert_eq!(shape("getbs", "").unwrap(), "3F EF");
    }

    #[test]
    fn register_ranges_are_checked() {
        assert!(encode("and", None, "r0").unwrap_err().contains("1 to 15"));
        assert!(encode("jmp", None, "r7").unwrap_err().contains("8 to 13"));
        assert!(encode("inc", None, "r15").unwrap_err().contains("0 to 14"));
        assert!(encode("link", None, "#5").unwrap_err().contains("1 to 4"));
        assert!(
            encode("ldw", None, "(r12)")
                .unwrap_err()
                .contains("0 to 11")
        );
        // Not registers at all.
        assert_eq!(shape("add", "r16"), None);
        assert_eq!(shape("add", "r"), None);
        assert_eq!(shape("add", "#16"), None);
    }

    #[test]
    fn moves_between_registers_and_memory() {
        assert_eq!(shape("move", "r1,r2").unwrap(), "22 11");
        assert_eq!(shape("moves", "r1,r2").unwrap(), "21 B2");
        assert_eq!(shape("moveb", "r0,(r3)").unwrap(), "3D 43");
        assert_eq!(shape("moveb", "r2,(r3)").unwrap(), "12 3D 43");
        assert_eq!(shape("movew", "r0,(r3)").unwrap(), "43");
        assert_eq!(shape("movew", "r2,(r3)").unwrap(), "12 43");
        assert_eq!(shape("moveb", "(r0),r4").unwrap(), "3D 34");
        assert_eq!(shape("moveb", "(r1),r4").unwrap(), "B1 3D 34");
        assert_eq!(shape("movew", "(r1),r4").unwrap(), "B1 34");
        assert_eq!(shape("movew", "(r0),r4").unwrap(), "34");
    }

    #[test]
    fn immediates_and_addresses() {
        assert_eq!(shape("ibt", "r1,#$12").unwrap(), "A1 [$12]");
        assert_eq!(shape("iwt", "r1,#$1234").unwrap(), "F1 [$1234]");
        assert_eq!(shape("lea", "r2,$1234").unwrap(), "F2 [$1234]");
        assert_eq!(shape("lm", "r3,($1234)").unwrap(), "3D F3 [$1234]");
        assert_eq!(shape("lms", "r3,($12)").unwrap(), "3D A3 [$12]");
        assert_eq!(shape("sm", "($1234),r4").unwrap(), "3E F4 [$1234]");
        assert_eq!(shape("sms", "($12),r4").unwrap(), "3E A4 [$12]");
        // `move` has a short and a long form of each.
        let both = encode("move", None, "r1,#5").unwrap().unwrap();
        assert_eq!((both.len(), both[0].bytes.clone()), (2, vec![0xA1]));
        assert_eq!(both[1].bytes, [0xF1]);
        assert_eq!(both[0].fields[0].kind, FieldKind::SignedByte);
        let both = encode("move", None, "r1,($10)").unwrap().unwrap();
        assert_eq!(both[0].bytes, [0x3D, 0xA1]);
        assert_eq!(both[1].bytes, [0x3D, 0xF1]);
        let both = encode("move", None, "($10),r1").unwrap().unwrap();
        assert_eq!(both[0].bytes, [0x3E, 0xA1]);
        assert_eq!(both[1].bytes, [0x3E, 0xF1]);
        // Parentheses that are not the whole operand are an expression, not an address.
        assert_eq!(shape("lm", "r1,($10)+($20)"), None);
        assert_eq!(shape("lm", "r1,(1+(2))").unwrap(), "3D F1 [1+(2)]");
    }

    #[test]
    fn branches_and_the_mistakes() {
        assert_eq!(shape("bra", "loop").unwrap(), "05 [loop]");
        assert_eq!(shape("bvs", "x").unwrap(), "0F [x]");
        assert_eq!(shape("frob", ""), None);
        assert_eq!(shape("nop", "r1"), None);
        assert_eq!(shape("move", "r1"), None);
        assert_eq!(shape("move", "r1,r2,r3"), None);
        assert_eq!(shape("move", "$10,$20"), None);
        assert_eq!(shape("ibt", "r1,r2"), None);
        assert_eq!(shape("moveb", "r1,#1"), None);
        assert_eq!(shape("moveb", "(r1),#1"), None);
        assert_eq!(shape("lea", "r1"), None);
        assert_eq!(shape("sms", "r1,r2"), None);
    }
}
