//! The SPC700, the SNES sound CPU. Operands are written as in asar: `mov a,$12+x`, `mov a,($12+x)`,
//! `mov a,($12)+y`, `mov a,(x+)` for `(X)+`, `set1 $12.3`, `bbs $12.3,label`, `or1 c,$1234.5`.
//!
//! A table of rows `mnemonic, operand patterns, opcode, shape` (patterns as in [`super::matches`]),
//! tried in order, so a pattern for a register comes before the one for any expression. Bit
//! instructions are the exception: their opcode holds the bit number, so they are worked out.

use super::{Field, FieldKind, Template, literal, matches, split_operands};

/// What follows the opcode.
#[derive(Clone, Copy)]
enum Shape {
    /// Nothing.
    None,
    /// One byte: the expression of operand `n`.
    Byte(usize),
    /// Two bytes.
    Word(usize),
    /// One byte, or (opcode `alt`) two.
    Sized(usize),
    /// A displacement from the end of the instruction.
    Rel(usize),
    /// Operand 1 as a byte, then operand 0 (the direct page forms of `mov $12,$34`).
    Swap,
    /// Operand 0 as a byte, then a displacement to operand 1.
    ByteRel,
}
use Shape::*;

struct Row {
    mnemonic: &'static str,
    patterns: &'static [&'static str],
    opcode: u8,
    /// The opcode of the long form of a `Sized` row.
    alt: u8,
    shape: Shape,
}

const fn row(
    mnemonic: &'static str,
    patterns: &'static [&'static str],
    opcode: u8,
    shape: Shape,
) -> Row {
    Row {
        mnemonic,
        patterns,
        opcode,
        alt: 0,
        shape,
    }
}

const fn sized(
    mnemonic: &'static str,
    patterns: &'static [&'static str],
    short: u8,
    long: u8,
    operand: usize,
) -> Row {
    Row {
        mnemonic,
        patterns,
        opcode: short,
        alt: long,
        shape: Sized(operand),
    }
}

/// The ALU instructions and their opcode bases.
const ALU: [(&str, u8); 6] = [
    ("or", 0x00),
    ("and", 0x20),
    ("eor", 0x40),
    ("cmp", 0x60),
    ("adc", 0x80),
    ("sbc", 0xA0),
];

/// Instructions without an operand.
const IMPLIED: &[(&str, u8)] = &[
    ("nop", 0x00),
    ("brk", 0x0F),
    ("clrp", 0x20),
    ("setp", 0x40),
    ("clrc", 0x60),
    ("ret", 0x6F),
    ("reti", 0x7F),
    ("setc", 0x80),
    ("ei", 0xA0),
    ("di", 0xC0),
    ("clrv", 0xE0),
    ("notc", 0xED),
    ("sleep", 0xEF),
    ("stop", 0xFF),
    ("xcn", 0x9F),
];

const ROWS: &[Row] = &[
    // One operand.
    row("asl", &["a"], 0x1C, None),
    row("das", &["a"], 0xBE, None),
    row("daa", &["a"], 0xDF, None),
    row("dec", &["a"], 0x9C, None),
    row("inc", &["a"], 0xBC, None),
    row("lsr", &["a"], 0x5C, None),
    row("pop", &["a"], 0xAE, None),
    row("push", &["a"], 0x2D, None),
    row("rol", &["a"], 0x3C, None),
    row("ror", &["a"], 0x7C, None),
    row("xcn", &["a"], 0x9F, None),
    row("dec", &["x"], 0x1D, None),
    row("inc", &["x"], 0x3D, None),
    row("pop", &["x"], 0xCE, None),
    row("push", &["x"], 0x4D, None),
    row("dec", &["y"], 0xDC, None),
    row("inc", &["y"], 0xFC, None),
    row("pop", &["y"], 0xEE, None),
    row("push", &["y"], 0x6D, None),
    row("pop", &["p"], 0x8E, None),
    row("push", &["p"], 0x0D, None),
    row("mul", &["ya"], 0xCF, None),
    row("jmp", &["(~+x)"], 0x1F, Word(0)),
    row("asl", &["~+x"], 0x1B, Byte(0)),
    row("dec", &["~+x"], 0x9B, Byte(0)),
    row("inc", &["~+x"], 0xBB, Byte(0)),
    row("lsr", &["~+x"], 0x5B, Byte(0)),
    row("rol", &["~+x"], 0x3B, Byte(0)),
    row("ror", &["~+x"], 0x7B, Byte(0)),
    sized("asl", &["~"], 0x0B, 0x0C, 0),
    sized("dec", &["~"], 0x8B, 0x8C, 0),
    sized("inc", &["~"], 0xAB, 0xAC, 0),
    sized("lsr", &["~"], 0x4B, 0x4C, 0),
    sized("rol", &["~"], 0x2B, 0x2C, 0),
    sized("ror", &["~"], 0x6B, 0x6C, 0),
    row("jmp", &["~"], 0x5F, Word(0)),
    row("call", &["~"], 0x3F, Word(0)),
    row("decw", &["~"], 0x1A, Byte(0)),
    row("incw", &["~"], 0x3A, Byte(0)),
    row("pcall", &["~"], 0x4F, Byte(0)),
    row("bpl", &["~"], 0x10, Rel(0)),
    row("bra", &["~"], 0x2F, Rel(0)),
    row("bmi", &["~"], 0x30, Rel(0)),
    row("bvc", &["~"], 0x50, Rel(0)),
    row("bvs", &["~"], 0x70, Rel(0)),
    row("bcc", &["~"], 0x90, Rel(0)),
    row("bcs", &["~"], 0xB0, Rel(0)),
    row("bne", &["~"], 0xD0, Rel(0)),
    row("beq", &["~"], 0xF0, Rel(0)),
    // `mov`: register to register, then the memory forms (the register ones first, so that `(x)`
    // is not taken for an expression).
    row("mov", &["(x+)", "a"], 0xAF, None),
    row("mov", &["(x)", "a"], 0xC6, None),
    row("mov", &["a", "(x+)"], 0xBF, None),
    row("mov", &["a", "(x)"], 0xE6, None),
    row("mov", &["a", "x"], 0x7D, None),
    row("mov", &["a", "y"], 0xDD, None),
    row("mov", &["x", "a"], 0x5D, None),
    row("mov", &["x", "sp"], 0x9D, None),
    row("mov", &["y", "a"], 0xFD, None),
    row("mov", &["sp", "x"], 0xBD, None),
    row("mov", &["(~+x)", "a"], 0xC7, Byte(0)),
    row("mov", &["(~)+y", "a"], 0xD7, Byte(0)),
    sized("mov", &["~+x", "a"], 0xD4, 0xD5, 0),
    row("mov", &["~+y", "a"], 0xD6, Word(0)),
    sized("mov", &["~", "a"], 0xC4, 0xC5, 0),
    row("mov", &["~+x", "y"], 0xDB, Byte(0)),
    row("mov", &["~+y", "x"], 0xD9, Byte(0)),
    sized("mov", &["~", "x"], 0xD8, 0xC9, 0),
    sized("mov", &["~", "y"], 0xCB, 0xCC, 0),
    row("mov", &["a", "#~"], 0xE8, Byte(1)),
    row("mov", &["a", "(~+x)"], 0xE7, Byte(1)),
    row("mov", &["a", "(~)+y"], 0xF7, Byte(1)),
    sized("mov", &["a", "~+x"], 0xF4, 0xF5, 1),
    row("mov", &["a", "~+y"], 0xF6, Word(1)),
    sized("mov", &["a", "~"], 0xE4, 0xE5, 1),
    row("mov", &["x", "#~"], 0xCD, Byte(1)),
    row("mov", &["x", "~+y"], 0xF9, Byte(1)),
    sized("mov", &["x", "~"], 0xF8, 0xE9, 1),
    row("mov", &["y", "#~"], 0x8D, Byte(1)),
    row("mov", &["y", "~+x"], 0xFB, Byte(1)),
    sized("mov", &["y", "~"], 0xEB, 0xEC, 1),
    row("mov", &["~", "#~"], 0x8F, Swap),
    row("mov", &["~", "~"], 0xFA, Swap),
    // `cmp` with x and y (a is among the ALU instructions).
    row("cmp", &["x", "#~"], 0xC8, Byte(1)),
    sized("cmp", &["x", "~"], 0x3E, 0x1E, 1),
    row("cmp", &["y", "#~"], 0xAD, Byte(1)),
    sized("cmp", &["y", "~"], 0x7E, 0x5E, 1),
    // The rest.
    row("tset", &["~", "a"], 0x0E, Word(0)),
    row("tclr", &["~", "a"], 0x4E, Word(0)),
    row("div", &["ya", "x"], 0x9E, None),
    row("cmpw", &["ya", "~"], 0x5A, Byte(1)),
    row("addw", &["ya", "~"], 0x7A, Byte(1)),
    row("subw", &["ya", "~"], 0x9A, Byte(1)),
    row("movw", &["ya", "~"], 0xBA, Byte(1)),
    row("movw", &["~", "ya"], 0xDA, Byte(0)),
    row("cbne", &["~+x", "~"], 0xDE, ByteRel),
    row("dbnz", &["y", "~"], 0xFE, Rel(1)),
    row("dbnz", &["~", "~"], 0x6E, ByteRel),
    row("cbne", &["~", "~"], 0x2E, ByteRel),
];

/// The ALU rows for one instruction (`or`, `and`, ...): `base` is its opcode base.
fn alu_rows(base: u8) -> Vec<Row> {
    let o = |n: u8| base + n;
    vec![
        row("", &["a", "(x)"], o(0x06), None),
        row("", &["(x)", "(y)"], o(0x19), None),
        row("", &["a", "#~"], o(0x08), Byte(1)),
        row("", &["a", "(~+x)"], o(0x07), Byte(1)),
        row("", &["a", "(~)+y"], o(0x17), Byte(1)),
        sized("", &["a", "~+x"], o(0x14), o(0x15), 1),
        row("", &["a", "~+y"], o(0x16), Word(1)),
        sized("", &["a", "~"], o(0x04), o(0x05), 1),
        row("", &["~", "#~"], o(0x18), Swap),
        row("", &["~", "~"], o(0x09), Swap),
    ]
}

fn field(src: &str, width: u8, kind: FieldKind) -> Field {
    Field {
        src: src.to_string(),
        width,
        kind,
    }
}

/// The encodings a row gives for the expressions its operands held.
fn build(row: &Row, found: &[Option<String>], suffix: Option<u8>) -> Vec<Template> {
    let at = |n: usize| found[n].as_deref().unwrap_or("");
    let value = |n: usize, width: u8| field(at(n), width, FieldKind::Value);
    let rel = |n: usize| {
        field(
            at(n),
            1,
            FieldKind::Rel {
                short_is_distance: true,
            },
        )
    };
    let op = row.opcode;
    match row.shape {
        None => vec![Template::new(&[op], vec![])],
        Byte(n) => vec![Template::new(&[op], vec![value(n, 1)])],
        Word(n) => vec![Template::new(&[op], vec![value(n, 2)])],
        Rel(n) => vec![Template::new(&[op], vec![rel(n)])],
        Swap => vec![Template::new(&[op], vec![value(1, 1), value(0, 1)])],
        ByteRel => vec![Template::new(&[op], vec![value(0, 1), rel(1)])],
        Sized(n) => {
            let short = Template::new(&[op], vec![value(n, 1)]);
            let long = Template::new(&[row.alt], vec![value(n, 2)]);
            match suffix {
                Some(1) => vec![short],
                Some(_) => vec![long],
                Option::None => vec![short, long],
            }
        }
    }
}

/// Match `operands` against a row's patterns, giving the expression each held.
fn capture(patterns: &[&str], operands: &[String]) -> Option<Vec<Option<String>>> {
    if patterns.len() != operands.len() {
        return Option::None;
    }
    let mut found = Vec::new();
    for (pattern, arg) in patterns.iter().zip(operands) {
        found.push(matches(pattern, arg)?);
    }
    Some(found)
}

/// `name.bit` or `name` + a bit number at the end of the mnemonic: the name, the address text and
/// the bit (asar's rule: `set1 $12.3` and `set3 $12` are the same).
fn bit_form<'a>(mnemonic: &'a str, arg: &'a str) -> Option<(&'a str, &'a str, u8)> {
    if let Some(dot) = arg.rfind('.') {
        let tail = &arg[dot + 1..];
        if tail.len() == 1 && tail.as_bytes()[0].is_ascii_digit() {
            let bit = tail.as_bytes()[0] - b'0';
            if bit >= 8 {
                return Option::None;
            }
            let name = mnemonic.strip_suffix('1').unwrap_or(mnemonic);
            return Some((name, &arg[..dot], bit));
        }
    }
    let last = *mnemonic.as_bytes().last()?;
    if (b'0'..=b'7').contains(&last) {
        return Some((&mnemonic[..mnemonic.len() - 1], arg, last - b'0'));
    }
    Option::None
}

/// `or1 c,addr.bit` and its relatives: the opcode takes a 13-bit address with the bit above it.
fn bit_with_carry(name: &str, address: &str, bit: u8) -> Option<Template> {
    let (opcode, address) = match address.strip_prefix('!') {
        Some(rest) => (
            match name {
                "or" => 0x2A,
                "and" => 0x6A,
                _ => return Option::None,
            },
            rest,
        ),
        Option::None => (
            match name {
                "or" => 0x0A,
                "and" => 0x4A,
                "eor" => 0x8A,
                "mov" => 0xAA,
                "not" => 0xEA,
                _ => return Option::None,
            },
            address,
        ),
    };
    Some(Template::new(
        &[opcode],
        vec![field(address, 2, FieldKind::MemBit(bit))],
    ))
}

/// The bit instructions, which the table cannot hold. `None` if this is not one.
fn bits(mnemonic: &str, operands: &[String]) -> Option<Vec<Template>> {
    match operands {
        [one] => {
            let (name, address, bit) = bit_form(mnemonic, one)?;
            if let Some(t) = bit_with_carry(name, address, bit) {
                return Some(vec![t]);
            }
            let opcode = match name {
                "set" => 0x02,
                "clr" => 0x12,
                _ => return Option::None,
            };
            Some(vec![Template::new(
                &[opcode | bit << 5],
                vec![field(address, 1, FieldKind::Value)],
            )])
        }
        [first, second] => {
            if first.eq_ignore_ascii_case("c")
                && let Some((name, address, bit)) = bit_form(mnemonic, second)
                && let Some(t) = bit_with_carry(name, address, bit)
            {
                return Some(vec![t]);
            }
            let (name, address, bit) = bit_form(mnemonic, first)?;
            if name == "mov" && second.eq_ignore_ascii_case("c") {
                return Some(vec![Template::new(
                    &[0xCA],
                    vec![field(address, 2, FieldKind::MemBit(bit))],
                )]);
            }
            let opcode = match name {
                "bbs" => 0x03,
                "bbc" => 0x13,
                _ => return Option::None,
            };
            Some(vec![Template::new(
                &[opcode | bit << 5],
                vec![
                    field(address, 1, FieldKind::Value),
                    field(
                        second,
                        1,
                        FieldKind::Rel {
                            short_is_distance: false,
                        },
                    ),
                ],
            )])
        }
        _ => Option::None,
    }
}

/// The encodings of `mnemonic operand`, or `None` if it is not an SPC700 instruction.
pub fn encode(
    mnemonic: &str,
    suffix: Option<u8>,
    operand: &str,
) -> Result<Option<Vec<Template>>, String> {
    let mnemonic = mnemonic.to_ascii_lowercase();
    let operands = split_operands(operand);
    if operands.is_empty() {
        return Ok(IMPLIED
            .iter()
            .find(|(name, _)| *name == mnemonic)
            .map(|&(_, op)| vec![Template::new(&[op], vec![])]));
    }
    // `(x)+` is `(x+)`: say so, rather than read it as an expression.
    if operands.iter().any(|a| a.eq_ignore_ascii_case("(x)+")) {
        return Err("write `(x+)` for the SPC700's (X)+".to_string());
    }
    if let Some(found) = bits(&mnemonic, &operands) {
        return Ok(Some(found));
    }
    if mnemonic == "tcall" && operands.len() == 1 {
        let n = literal(&operands[0]).ok_or("`tcall` takes a number written out (0 to 15)")?;
        if !(0..16).contains(&n) {
            return Err(format!("`tcall {n}`: the number is 0 to 15"));
        }
        return Ok(Some(vec![Template::new(&[(n as u8) << 4 | 1], vec![])]));
    }
    let alu;
    let rows: Box<dyn Iterator<Item = &Row>> = match ALU.iter().find(|(name, _)| *name == mnemonic)
    {
        Some(&(_, base)) => {
            alu = alu_rows(base);
            // `cmp x,...` and `cmp y,...` come first, or the general `cmp mem,mem` takes them.
            Box::new(
                ROWS.iter()
                    .filter(|r| r.mnemonic == mnemonic && r.patterns.len() == 2)
                    .chain(alu.iter()),
            )
        }
        Option::None => Box::new(ROWS.iter().filter(|r| r.mnemonic == mnemonic)),
    };
    for row in rows {
        if let Some(found) = capture(row.patterns, &operands) {
            return Ok(Some(build(row, &found, suffix)));
        }
    }
    Ok(Option::None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes of the shortest encoding, with every field's expression shown as `[src]`.
    fn shape(mnemonic: &str, operand: &str) -> Option<String> {
        let templates = encode(mnemonic, Option::None, operand).unwrap()?;
        let t = &templates[0];
        let mut text: Vec<String> = t.bytes.iter().map(|b| format!("{b:02X}")).collect();
        text.extend(t.fields.iter().map(|f| format!("[{}]", f.src)));
        Some(text.join(" "))
    }

    #[test]
    fn registers_and_implied_instructions() {
        assert_eq!(shape("nop", "").unwrap(), "00");
        assert_eq!(shape("mov", "a,x").unwrap(), "7D");
        assert_eq!(shape("MOV", "A,(X+)").unwrap(), "BF");
        assert_eq!(shape("adc", "(x),(y)").unwrap(), "99");
        assert_eq!(shape("div", "ya,x").unwrap(), "9E");
        assert_eq!(shape("push", "p").unwrap(), "0D");
    }

    #[test]
    fn the_sized_forms_give_short_first() {
        let both = encode("mov", Option::None, "a,$12").unwrap().unwrap();
        assert_eq!(both.len(), 2);
        assert_eq!(both[0].bytes, [0xE4]);
        assert_eq!(both[0].fields[0].width, 1);
        assert_eq!(both[1].bytes, [0xE5]);
        assert_eq!(both[1].fields[0].width, 2);
        let short = encode("mov", Some(1), "a,$1234").unwrap().unwrap();
        assert_eq!((short.len(), short[0].bytes.clone()), (1, vec![0xE4]));
        let long = encode("mov", Some(2), "a,$12").unwrap().unwrap();
        assert_eq!((long.len(), long[0].bytes.clone()), (1, vec![0xE5]));
    }

    #[test]
    fn operand_order_in_memory_is_source_first() {
        assert_eq!(shape("mov", "$33,#$44").unwrap(), "8F [$44] [$33]");
        assert_eq!(shape("or", "$12,$34").unwrap(), "09 [$34] [$12]");
        assert_eq!(shape("sbc", "$12,#$34").unwrap(), "B8 [$34] [$12]");
    }

    #[test]
    fn indexed_and_indirect_forms() {
        assert_eq!(shape("mov", "a,($12+x)").unwrap(), "E7 [$12]");
        assert_eq!(shape("mov", "a,($12)+y").unwrap(), "F7 [$12]");
        assert_eq!(shape("mov", "($12)+y,a").unwrap(), "D7 [$12]");
        assert_eq!(shape("jmp", "($1234+x)").unwrap(), "1F [$1234]");
        assert_eq!(shape("mov", "$1234+y,a").unwrap(), "D6 [$1234]");
        assert_eq!(shape("and", "a,$12 + x").unwrap(), "34 [$12]");
    }

    #[test]
    fn branches_and_relative_forms() {
        assert_eq!(shape("bne", "loop").unwrap(), "D0 [loop]");
        assert_eq!(shape("dbnz", "y,loop").unwrap(), "FE [loop]");
        assert_eq!(shape("dbnz", "$12,loop").unwrap(), "6E [$12] [loop]");
        assert_eq!(shape("cbne", "$12+x,loop").unwrap(), "DE [$12] [loop]");
        assert_eq!(shape("cbne", "$12,loop").unwrap(), "2E [$12] [loop]");
    }

    #[test]
    fn bit_instructions_take_the_bit_from_the_dot_or_the_mnemonic() {
        assert_eq!(shape("set1", "$12.3").unwrap(), "62 [$12]");
        assert_eq!(shape("set3", "$12").unwrap(), "62 [$12]");
        assert_eq!(shape("clr", "$12.7").unwrap(), "F2 [$12]");
        assert_eq!(shape("bbs1", "$12.3,L").unwrap(), "63 [$12] [L]");
        assert_eq!(shape("bbc3", "$12,L").unwrap(), "73 [$12] [L]");
        assert_eq!(shape("not1", "$1234").unwrap(), "EA [$1234]");
        assert_eq!(shape("not1", "c,$12.3").unwrap(), "EA [$12]");
        assert_eq!(shape("mov1", "$12.3,c").unwrap(), "CA [$12]");
        assert_eq!(shape("or1", "c,!$12.3").unwrap(), "2A [$12]");
        let t = encode("and1", Option::None, "c,$12.3").unwrap().unwrap();
        assert_eq!(t[0].fields[0].kind, FieldKind::MemBit(3));
        // Bit 8 and up is not a bit.
        assert_eq!(shape("set1", "$12.8"), Option::None);
    }

    #[test]
    fn tcall_and_the_mistakes() {
        assert_eq!(shape("tcall", "15").unwrap(), "F1");
        assert_eq!(shape("tcall", "0").unwrap(), "01");
        assert!(encode("tcall", Option::None, "16").is_err());
        assert!(encode("tcall", Option::None, "x").is_err());
        assert!(
            encode("mov", Option::None, "a,(x)+")
                .unwrap_err()
                .contains("(x+)")
        );
        assert_eq!(shape("mov", "a,#1,2"), Option::None);
        assert_eq!(shape("frob", ""), Option::None);
        assert!(encode("nop", Option::None, "a").unwrap().is_none());
    }

    #[test]
    fn every_row_gives_a_different_opcode_for_its_form() {
        // No two table rows may encode to the same bytes (a typo in a table would show here).
        let mut seen = std::collections::HashMap::new();
        for r in ROWS {
            let key = (r.mnemonic, r.patterns.to_vec());
            assert!(seen.insert(key, r.opcode).is_none(), "{} twice", r.mnemonic);
        }
    }
}
