//! CPUs other than the 65816: the SNES sound CPU (SPC700) and the Super FX coprocessor.
//!
//! The 65816 has its own path through the assembler (operand grammar, mode selection, register
//! widths). These CPUs do not share any of that, so each is a module here that reads the text of
//! an instruction and says how it can be encoded. Everything else (labels, expressions, macros,
//! sections, layout, relocations, output) is the assembler's own, and is not repeated.
//!
//! An encoding is a [`Template`]: the opcode bytes, then fields whose values are expressions the
//! assembler evaluates. An instruction that has a short and a long form (direct page or absolute
//! address) gives both, short first, and the assembler picks.

pub mod spc700;
pub mod superfx;

/// A CPU the assembler can produce code for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Arch {
    #[default]
    W65816,
    Spc700,
    SuperFx,
}

impl Arch {
    /// A name as written after `arch` (asar) or `.arch`.
    pub fn parse(name: &str) -> Option<Arch> {
        match name.to_ascii_lowercase().as_str() {
            "65816" | "65c816" | "w65c816" => Some(Arch::W65816),
            "spc700" | "spc700-raw" | "spc700-inline" => Some(Arch::Spc700),
            "superfx" | "gsu" => Some(Arch::SuperFx),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Arch::W65816 => "65816",
            Arch::Spc700 => "SPC700",
            Arch::SuperFx => "Super FX",
        }
    }
}

impl Arch {
    /// Whether `name` is an instruction of this CPU (in any letter case).
    pub fn has_mnemonic(self, name: &str) -> bool {
        match self {
            Arch::W65816 => m65c816_isa::names::lookup(name).is_some(),
            Arch::Spc700 => spc700::has_mnemonic(name),
            Arch::SuperFx => superfx::has_mnemonic(name),
        }
    }

    /// Whether `word`, as one whole operand (or the part after a comma), is a register or
    /// register form that is written in lower case: `a`, `ya`, `(x+)`, `r12`, `(r3)`.
    pub fn is_register_text(self, word: &str) -> bool {
        match self {
            Arch::W65816 => false,
            Arch::Spc700 => spc700::is_register_text(word),
            Arch::SuperFx => superfx::is_register_text(word),
        }
    }
}

/// One way an instruction is written, for documentation: the syntax, the opcode bytes in hex
/// (`3D 51`) and the length in bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub syntax: String,
    pub opcode: String,
    pub bytes: usize,
}

impl Arch {
    /// Every instruction name of this CPU, in lower case, sorted.
    pub fn mnemonics(self) -> Vec<String> {
        match self {
            Arch::W65816 => Vec::new(),
            Arch::Spc700 => spc700::mnemonics(),
            Arch::SuperFx => superfx::mnemonics(),
        }
    }

    /// The forms of an instruction.
    pub fn forms(self, name: &str) -> Vec<Form> {
        match self {
            Arch::W65816 => Vec::new(),
            Arch::Spc700 => spc700::forms(name),
            Arch::SuperFx => superfx::forms(name),
        }
    }
}

/// What a field of an instruction holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// The value, least significant byte first.
    Value,
    /// The distance from the end of the instruction. With `short_is_distance` (asar), a number
    /// written with one or two digits is taken to be the distance itself.
    Rel { short_is_distance: bool },
    /// SPC700 `address.bit`: the address (13 bits) with the bit number above it.
    MemBit(u8),
    /// A byte that holds the value as a signed number: a value of 16 bits from -128 to 127 (that
    /// is $0000-$007F and $FF80-$FFFF). The short form of a Super FX `move rN,#n`.
    SignedByte,
    /// An even address under $200, written as half of it (the Super FX's `lms` and `sms`).
    HalfAddress,
}

/// One operand field of an encoding: expression text to be read by the assembler.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub src: String,
    pub width: u8,
    pub kind: FieldKind,
}

/// One way to encode an instruction: these bytes, then these fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    pub bytes: Vec<u8>,
    pub fields: Vec<Field>,
}

impl Template {
    pub(crate) fn new(bytes: &[u8], fields: Vec<Field>) -> Template {
        Template {
            bytes: bytes.to_vec(),
            fields,
        }
    }

    /// How many bytes the instruction takes.
    pub fn len(&self) -> usize {
        self.bytes.len()
            + self
                .fields
                .iter()
                .map(|f| usize::from(f.width))
                .sum::<usize>()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The ways `mnemonic operand` can be encoded, smallest first. `suffix` is a `.b` (1) or `.w` (2)
/// written after the mnemonic, which forces a short or long form.
pub fn encode(
    arch: Arch,
    mnemonic: &str,
    suffix: Option<u8>,
    operand: &str,
) -> Result<Vec<Template>, String> {
    let found = match arch {
        Arch::Spc700 => spc700::encode(mnemonic, suffix, operand),
        Arch::SuperFx => superfx::encode(mnemonic, suffix, operand),
        Arch::W65816 => Err("the 65816 does not use this path".to_string()),
    }?;
    match found {
        Some(templates) => Ok(templates),
        None => Err(format!(
            "`{mnemonic}{}{operand}` is not an instruction of the {}",
            if operand.is_empty() { "" } else { " " },
            arch.name()
        )),
    }
}

/// The operands of an instruction: split at the commas that are not inside parentheses or
/// quotes, with the spaces outside quotes taken out (so `$12 + x` and `$12+x` are alike).
pub(crate) fn split_operands(text: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let (mut depth, mut quote) = (0i32, None::<char>);
    for c in text.chars() {
        match quote {
            Some(q) => {
                current.push(c);
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => {
                    quote = Some(c);
                    current.push(c);
                }
                '(' | '[' => {
                    depth += 1;
                    current.push(c);
                }
                ')' | ']' => {
                    depth -= 1;
                    current.push(c);
                }
                ',' if depth == 0 => args.push(std::mem::take(&mut current)),
                c if c.is_whitespace() => {}
                c => current.push(c),
            },
        }
    }
    if !current.is_empty() || !args.is_empty() {
        args.push(current);
    }
    args
}

/// A number written out in the text (`$12`, `%101`, `7`), if that is all there is.
pub(crate) fn literal(text: &str) -> Option<i64> {
    crate::expr::parse_number(text).map(|(value, _)| value)
}

/// `arg` against a pattern: the pattern is either a word (a register, matched whatever the case)
/// or has a `~` standing for an expression, with text before and after it. The expression, if
/// the pattern has one.
pub(crate) fn matches(pattern: &str, arg: &str) -> Option<Option<String>> {
    let Some(at) = pattern.find('~') else {
        return pattern.eq_ignore_ascii_case(arg).then_some(None);
    };
    let (left, right) = (&pattern[..at], &pattern[at + 1..]);
    if arg.len() <= left.len() + right.len() || !arg.is_char_boundary(left.len()) {
        return None;
    }
    let middle_end = arg.len() - right.len();
    if !arg.is_char_boundary(middle_end) {
        return None;
    }
    let (head, rest) = arg.split_at(left.len());
    let (middle, tail) = rest.split_at(middle_end - left.len());
    (head.eq_ignore_ascii_case(left) && tail.eq_ignore_ascii_case(right))
        .then(|| Some(middle.to_string()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn operands_split_at_top_level_commas_only() {
        let split = |t: &str| split_operands(t);
        assert_eq!(split("a,b"), ["a", "b"]);
        assert_eq!(split("$12 + x , y"), ["$12+x", "y"]);
        assert_eq!(split("(a,b),c"), ["(a,b)", "c"]);
        assert_eq!(split("[a,b],c"), ["[a,b]", "c"]);
        assert_eq!(split("(a,(b,c)),d"), ["(a,(b,c))", "d"]);
        assert_eq!(split("\"a,b\",c"), ["\"a,b\"", "c"]);
        assert_eq!(split("'x', 'y'"), ["'x'", "'y'"]);
        assert_eq!(split("\"a b\",c"), ["\"a b\"", "c"]);
        assert_eq!(split("a,"), ["a", ""]);
        assert!(split("").is_empty());
    }

    #[test]
    fn a_template_is_empty_only_without_bytes_and_fields() {
        assert!(Template::new(&[], Vec::new()).is_empty());
        assert!(!Template::new(&[0xEA], Vec::new()).is_empty());
    }

    use super::*;

    #[test]
    fn operands_are_split_outside_brackets_and_quotes() {
        assert_eq!(split_operands("a, ($12 + x)"), ["a", "($12+x)"]);
        assert_eq!(split_operands("(x),(y)"), ["(x)", "(y)"]);
        assert_eq!(split_operands("#','"), ["#','"]);
        assert_eq!(split_operands(""), Vec::<String>::new());
        assert_eq!(split_operands("a,"), ["a", ""]);
    }

    #[test]
    fn patterns_match_registers_and_expressions() {
        assert_eq!(matches("a", "A"), Some(None));
        assert_eq!(matches("a", "x"), None);
        assert_eq!(matches("(~+x)", "($12+X)"), Some(Some("$12".into())));
        assert_eq!(matches("~+x", "label+x"), Some(Some("label".into())));
        assert_eq!(matches("~+x", "+x"), None);
        assert_eq!(matches("#~", "#1+2"), Some(Some("1+2".into())));
        assert_eq!(matches("~", ""), None);
        assert_eq!(matches("#~", "é"), None);
    }

    #[test]
    fn arch_names() {
        assert_eq!(Arch::parse("SPC700"), Some(Arch::Spc700));
        assert_eq!(Arch::parse("spc700-raw"), Some(Arch::Spc700));
        assert_eq!(Arch::parse("superfx"), Some(Arch::SuperFx));
        assert_eq!(Arch::parse("65816"), Some(Arch::W65816));
        assert_eq!(Arch::parse("z80"), None);
        assert_eq!(Arch::SuperFx.name(), "Super FX");
    }

    #[test]
    fn a_template_knows_its_length() {
        let t = Template::new(
            &[0x8F],
            vec![
                Field {
                    src: "1".into(),
                    width: 1,
                    kind: FieldKind::Value,
                },
                Field {
                    src: "2".into(),
                    width: 2,
                    kind: FieldKind::Value,
                },
            ],
        );
        assert_eq!(t.len(), 4);
        assert!(!t.is_empty());
    }
}
