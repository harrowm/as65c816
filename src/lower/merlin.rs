//! Merlin 32's language, turned into native text a line at a time.
//!
//! Merlin has fields by column (label, opcode, operand, comment), `:local` labels, `]variables`,
//! and expressions with no operator precedence (each operator applies to everything before it).
//! This pass keeps the number of lines the same, so a message points at the user's line, and
//! gives back text the native reader takes. See `docs/merlin.md`.

mod expand;

pub(super) use expand::convert;

use crate::arch::Arch;

/// The value of a width flag set by `MX`, `REP` or `SEP`: is the register 8 bits wide?
#[derive(Clone, Copy)]
struct Widths {
    m8: bool,
    x8: bool,
}

/// What an expression is for: how `<`, `>` and `^` in front of it work.
#[derive(Clone, Copy, PartialEq)]
enum Ctx {
    /// Data (`DB`) and 8-bit immediates: a byte of the value.
    Byte,
    /// A 16-bit immediate: `<` leaves the value, `>` and `^` shift it.
    Word,
}

struct Convert {
    /// Names whose values are known numbers so far (for the size of `DS` inside `DUM`).
    consts: std::collections::HashMap<String, i64>,
    widths: Widths,
    /// What `*` is when it is known as a number (never, outside `DUM`).
    pc: Option<i64>,
    /// Address of the next byte inside `DUM`, when it is known as a number.
    dum: Option<i64>,
    /// How many `DO`/`IF` are open (a `FIN` with none open is ignored, as in Merlin).
    open_ifs: usize,
    /// A link script for an OMF file (`TYP $B3`): each file is a segment, and `ORG` and `REL` mean
    /// nothing because the loader places it.
    omf: bool,
}

/// The fields of a line: label (starts in column 0), opcode, operand, comment.
struct Fields<'a> {
    label: &'a str,
    opcode: &'a str,
    operand: &'a str,
}

/// Cut a line into its fields. The operand ends at the first space outside quotes.
fn fields(line: &str) -> Fields<'_> {
    let (label, rest) = if line.starts_with([' ', '\t']) {
        ("", line)
    } else {
        let end = line.find([' ', '\t']).unwrap_or(line.len());
        (&line[..end], &line[end..])
    };
    let rest = rest.trim_start();
    let end = rest.find([' ', '\t']).unwrap_or(rest.len());
    let (opcode, rest) = (&rest[..end], rest[end..].trim_start());
    if rest.starts_with(';') {
        return Fields {
            label,
            opcode,
            operand: "",
        };
    }
    let mut quote = None;
    let mut cut = rest.len();
    for (i, c) in rest.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == ' ' || c == '\t' => {
                cut = i;
                break;
            }
            None => {}
        }
    }
    Fields {
        label,
        opcode,
        operand: &rest[..cut],
    }
}

/// The directives that need an operand this pass can read (so that a bad one is an error here).
const DIRECTIVES: &[&str] = &[
    "ORG", "DB", "DFB", "DW", "DA", "DDB", "ADR", "ADRL", "HEX", "DS", "ASC", "DCI", "INV", "FLS",
    "REV", "STR", "STRL", "MX", "DO", "IF",
];

/// Is `op` something Merlin reads itself, so that a macro of that name is not called?
fn is_builtin(op: &str) -> bool {
    DIRECTIVES.contains(&op)
        || Arch::W65816.has_mnemonic(op)
        || matches!(
            op,
            "EQU"
                | "="
                | "ELSE"
                | "FIN"
                | "DUM"
                | "DEND"
                | "END"
                | "XC"
                | "LST"
                | "EXP"
                | "PAG"
                | "SKP"
                | "TR"
                | "AST"
                | "CYC"
                | "DAT"
                | "USR"
                | "LNK"
                | "SAV"
                | "DSK"
                | "TYP"
                | "REL"
                | "OBJ"
                | "EXT"
                | "ENT"
                | "EXD"
                | "ERR"
                | "ASM"
                | "AUX"
                | "XPL"
                | "KND"
                | "ALI"
                | "LNA"
                | "SNA"
                | "PUT"
                | "USE"
                | "LUP"
                | "PMC"
        )
}

/// `text` with every whole word `from` (in any case) replaced by `to`.
fn word_replace(text: &str, from: &str, to: &str) -> String {
    super::expansion::substitute_words(text, |w| {
        w.eq_ignore_ascii_case(from).then(|| to.to_string())
    })
}

/// What stands for a line this pass cannot read: a native error that names it.
fn unreadable(text: &str) -> String {
    format!(
        ".error \"Merlin: cannot read `{}`\"",
        text.replace('"', "'")
    )
}

/// A name as native text: `:local` is `@local`, `]var` is a plain name, `]1`.. a macro argument.
fn name(word: &str) -> String {
    if let Some(local) = word.strip_prefix(':') {
        return format!("@{local}");
    }
    if let Some(var) = word.strip_prefix(']') {
        return match var {
            "0" => ".paramcount".to_string(),
            d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => format!("p{d}"),
            v => format!("_v_{v}"),
        };
    }
    word.to_string()
}

#[derive(Debug, PartialEq)]
enum Tok {
    Term(String),
    Op(char),
}

/// Split an expression into terms and operators. A prefix operator is kept on its term.
fn tokens(text: &str, ctx: Ctx) -> Option<Vec<Tok>> {
    let chars: Vec<char> = text.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    let mut want_term = true;
    while i < chars.len() {
        let c = chars[i];
        if c == ' ' {
            i += 1;
            continue;
        }
        if want_term {
            let mut prefix = String::new();
            while i < chars.len() && chars[i] == '-' {
                prefix.push(chars[i]);
                i += 1;
            }
            let start = i;
            if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                let q = chars[i];
                let end = chars[i + 1..].iter().position(|&c| c == q)? + i + 1;
                let s: String = chars[i + 1..end].iter().collect();
                let mut cs = s.chars();
                let ch = cs.next()?;
                if cs.next().is_some() {
                    return None;
                }
                let v = u32::from(ch) + if q == '"' { 0x80 } else { 0 };
                toks.push(Tok::Term(apply(&prefix, &v.to_string(), ctx)));
                i = end + 1;
            } else if i < chars.len() && chars[i] == '*' {
                toks.push(Tok::Term(apply(&prefix, "*", ctx)));
                i += 1;
            } else {
                while i < chars.len() && !" +-*/&.!<>=#".contains(chars[i]) {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                let word: String = chars[start..i].iter().collect();
                toks.push(Tok::Term(apply(&prefix, &name(&word), ctx)));
            }
            want_term = false;
        } else {
            let op = match c {
                '+' | '-' | '*' | '/' | '&' | '<' | '>' | '=' => c,
                '.' => '|',
                '!' => '^',
                _ => return None,
            };
            toks.push(Tok::Op(op));
            i += 1;
            want_term = true;
        }
    }
    (!want_term).then_some(toks)
}

/// A term with its prefix operators (`<` `>` `^` `-`; `|` only forces a size and is dropped).
fn apply(prefix: &str, term: &str, ctx: Ctx) -> String {
    let mut t = term.to_string();
    for p in prefix.chars().rev() {
        t = match (p, ctx) {
            ('-', _) => format!("(0-{t})"),
            ('<', Ctx::Byte) => format!("(({t})&$FF)"),
            ('<', Ctx::Word) => t,
            ('>', Ctx::Byte) => format!("((({t})>>8)&$FF)"),
            ('>', Ctx::Word) => format!("(({t})>>8)"),
            ('^', Ctx::Byte) => format!("((({t})>>16)&$FF)"),
            ('^', Ctx::Word) => format!("(({t})>>16)"),
            _ => t,
        };
    }
    t
}

/// An expression, applied strictly left to right. A leading `<`, `>` or `^` applies to all of it.
fn expr(text: &str, ctx: Ctx) -> Option<String> {
    let text = text.trim();
    let split = text
        .find(|c: char| !matches!(c, '<' | '>' | '^'))
        .unwrap_or(text.len());
    let (prefix, text) = text.split_at(split);
    let toks = tokens(text, ctx)?;
    let mut it = toks.into_iter();
    let Some(Tok::Term(mut acc)) = it.next() else {
        return None;
    };
    while let (Some(Tok::Op(op)), Some(Tok::Term(t))) = (it.next(), it.next()) {
        acc = format!("({acc}{op}{t})");
    }
    Some(apply(prefix, &acc, ctx))
}

/// The value of an expression that is only numbers and names already known, worked out left to
/// right as Merlin does. `pc` is what `*` stands for.
fn eval(
    text: &str,
    consts: &std::collections::HashMap<String, i64>,
    pc: Option<i64>,
) -> Option<i64> {
    let text = text.trim();
    let split = text
        .find(|c: char| !matches!(c, '<' | '>' | '^'))
        .unwrap_or(text.len());
    let (lead, text) = text.split_at(split);
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut acc: Option<i64> = None;
    let mut op = '+';
    while i < chars.len() {
        let mut prefix = String::new();
        while i < chars.len() && chars[i] == '-' {
            prefix.push(chars[i]);
            i += 1;
        }
        let start = i;
        let term: i64 = if i < chars.len() && chars[i] == '*' {
            i += 1;
            pc?
        } else {
            while i < chars.len() && !" +-*/&.!<>=".contains(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            number(&word).or_else(|| consts.get(&word).copied())?
        };
        let term = prefix.chars().fold(term, |t, _| -t);
        acc = Some(match (acc, op) {
            (None, _) => term,
            (Some(a), '+') => a + term,
            (Some(a), '-') => a - term,
            (Some(a), '*') => a * term,
            (Some(a), '/') => a.checked_div(term)?,
            (Some(a), '&') => a & term,
            (Some(a), '.') => a | term,
            (Some(a), '!') => a ^ term,
            _ => return None,
        });
        if i >= chars.len() {
            break;
        }
        op = chars[i];
        i += 1;
    }
    // A leading `<`, `>` or `^` applies to the whole.
    acc.map(|v| {
        lead.chars().rev().fold(v, |t, p| match p {
            '<' => t & 0xFF,
            '>' => (t >> 8) & 0xFF,
            _ => (t >> 16) & 0xFF,
        })
    })
}

/// Split at commas outside brackets and quotes.
fn split_commas(text: &str) -> Vec<&str> {
    let (mut depth, mut quote, mut start) = (0i32, None, 0);
    let mut parts = Vec::new();
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')') => depth -= 1,
            (None, ']') if depth > 0 => depth -= 1,
            (None, ',') if depth == 0 => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// A number written as Merlin writes one (`$1F`, `%101`, `12`), if the text is only that.
fn number(text: &str) -> Option<i64> {
    let t = text.trim();
    if let Some(h) = t.strip_prefix('$') {
        i64::from_str_radix(h, 16).ok()
    } else if let Some(b) = t.strip_prefix('%') {
        i64::from_str_radix(b, 2).ok()
    } else {
        t.parse().ok()
    }
}

impl Convert {
    fn new() -> Self {
        Convert {
            consts: std::collections::HashMap::new(),
            widths: Widths { m8: true, x8: true },
            pc: None,
            dum: None,
            open_ifs: 0,
            omf: false,
        }
    }

    /// The native text of a condition (`DO`, `IF`). `MX` stands for the register widths now (3 is
    /// both 8 bits), and `c=text` (a single character, then `=`) asks whether `text` begins with
    /// that character, which is how a macro tells `#5` from `$5`.
    fn condition(&self, text: &str, is_if: bool) -> Option<String> {
        let text = text.trim();
        // `IF` is true when the operand starts with `MX` and the expression is not zero; any
        // other operand is a character test: true when its first and third characters are equal.
        if is_if && !text.get(..2).is_some_and(|h| h.eq_ignore_ascii_case("MX")) {
            let mut chars = text.chars();
            let (first, third) = (chars.next(), chars.nth(1));
            return Some(u8::from(first.is_some() && first == third).to_string());
        }
        // (A `#` is only how a macro's argument was written.)
        let stripped = text.replace('#', "");
        let text = stripped.as_str();
        let mx = (u8::from(self.widths.m8) << 1 | u8::from(self.widths.x8)).to_string();
        let words = text.split(|c: char| !c.is_alphanumeric() && c != '_');
        let mut replaced = text.to_string();
        if words.clone().any(|w| w.eq_ignore_ascii_case("MX")) {
            replaced = word_replace(text, "MX", &mx);
        }
        expr(&replaced, Ctx::Word)
    }

    /// The value of a count (`LUP 3`) when it is a number or made of names known so far.
    fn eval_count(&self, text: &str) -> Option<i64> {
        eval(&text.replace('#', ""), &self.consts, self.pc)
    }

    /// `operand` with a bare `*` replaced by the running address inside `DUM`.
    fn star(&self, operand: &str) -> String {
        match (self.dum, operand.trim()) {
            (Some(a), "*") => a.to_string(),
            _ => operand.to_string(),
        }
    }

    fn line(&mut self, line: &str) -> String {
        if line.trim().is_empty() {
            return String::new();
        }
        if line.starts_with(['*', ';']) {
            return format!(";{}", &line[1..]);
        }
        let f = fields(line);
        let op = f.opcode.to_ascii_uppercase();
        let operand = f.operand;
        let label = name(f.label);
        // An assignment: `NAME EQU expr` or `NAME = expr`.
        if op == "EQU" || op == "=" {
            if let Some(v) = eval(operand, &self.consts, self.dum.or(self.pc)) {
                self.consts.insert(f.label.to_string(), v);
            }
            let operand = &self.star(operand);
            return match expr(operand, Ctx::Word) {
                Some(e) if f.label.starts_with(']') => format!("{label} .set {e}"),
                Some(e) => format!("{label} = {e}"),
                None => unreadable(line),
            };
        }
        if f.label.starts_with(']') && op.is_empty() {
            // A variable label: the address here, redefined each time it is written.
            return format!("{label} .set *");
        }
        if op == "DUM" {
            self.dum = eval(operand, &self.consts, None);
            return String::new();
        }
        if op == "DEND" {
            self.dum = None;
            return String::new();
        }
        if let (Some(_), "ORG") = (self.dum, op.as_str()) {
            // Inside `DUM` an `ORG` moves the running address.
            self.dum = eval(operand, &self.consts, self.dum).or(self.dum);
            return String::new();
        }
        if let Some(addr) = self.dum {
            // Inside `DUM` nothing is assembled: a label is the running address, and `DS` and
            // data move it on.
            let size = match op.as_str() {
                "DS" => eval(
                    operand.split(',').next().unwrap_or(""),
                    &self.consts,
                    Some(addr),
                ),
                "DB" | "DFB" => Some(split_commas(operand).len() as i64),
                "DW" | "DA" | "DDB" => Some(2 * split_commas(operand).len() as i64),
                "ADR" => Some(3 * split_commas(operand).len() as i64),
                "ADRL" => Some(4 * split_commas(operand).len() as i64),
                _ => Some(0),
            };
            self.dum = size.map(|n| addr + n);
            if !f.label.is_empty() {
                self.consts.insert(f.label.to_string(), addr);
            }
            return if f.label.is_empty() {
                String::new()
            } else {
                format!("{label} = {addr}")
            };
        }
        let var_label = f.label.starts_with(']');
        let head = if f.label.is_empty() || var_label {
            String::new()
        } else {
            format!("{label}: ")
        };
        if op.is_empty() {
            return head.trim_end().to_string();
        }
        let body = self
            .directive(&op, operand)
            .unwrap_or_else(|| self.instruction(&op, operand));
        if !f.label.is_empty() && matches!(op.as_str(), "FIN" | "ELSE" | "DO" | "IF") {
            // The reader drops a label on a line that opens or closes a condition, so the label
            // gets a line of its own: before an opening, after a closing (always defined).
            return if matches!(op.as_str(), "FIN") {
                format!("{body}\n{label}:")
            } else {
                format!("{label}:\n{body}")
            };
        }
        if var_label {
            // A `]label` is the address here, set again each time it is written.
            return format!("{label} .set *\n {body}");
        }
        format!("{head} {body}")
    }

    /// A directive as native text, or `None` when `op` is not one.
    fn directive(&mut self, op: &str, operand: &str) -> Option<String> {
        match self.directive_text(op, operand) {
            Some(text) => Some(text),
            None if DIRECTIVES.contains(&op) => Some(unreadable(&format!("{op} {operand}"))),
            None => None,
        }
    }

    /// The text for a directive; `None` for something that is not one, or whose operand is bad.
    fn directive_text(&mut self, op: &str, operand: &str) -> Option<String> {
        // Nothing after the directive: the strings that count their length are a zero length, the
        // data directives write nothing (an argument of a macro was left out), the rest are errors.
        if operand.trim().is_empty() {
            match op {
                "STR" => return Some(".byte 0".to_string()),
                "STRL" => return Some(".byte 0, 0".to_string()),
                "ASC" | "DCI" | "INV" | "FLS" | "HEX" | "DB" | "DFB" | "DW" | "DA" | "DDB"
                | "ADR" | "ADRL" | "ORG" => return Some(String::new()),
                _ => {}
            }
        }
        // Merlin keeps the low bytes of a value that is too big for its field, so each item is cut.
        let list = |f: &str, e: Ctx| -> String {
            let mask = match f {
                ".byte" => "$FF",
                ".faraddr" => "$FFFFFF",
                ".dword" => "$FFFFFFFF",
                _ => "$FFFF",
            };
            // (An argument that was left out makes an empty item, which is nothing.)
            let items: Option<Vec<String>> = split_commas(operand)
                .into_iter()
                .filter(|p| !p.trim().is_empty())
                .map(|p| {
                    expr(p.trim().trim_start_matches('#'), e).map(|x| format!("(({x})&{mask})"))
                })
                .collect();
            match items {
                // (No items at all is nothing to write, as when every argument was left out.)
                Some(items) if items.is_empty() => String::new(),
                Some(items) => format!("{f} {}", items.join(", ")),
                None => unreadable(operand),
            }
        };
        Some(match op {
            "ORG" if operand.is_empty() || self.omf => String::new(),
            "ORG" => match expr(operand, Ctx::Word) {
                Some(e) => format!(".org {e}"),
                None => unreadable(operand),
            },
            "DB" | "DFB" => list(".byte", Ctx::Byte),
            "DW" | "DA" => list(".word", Ctx::Byte),
            "DDB" => list(".dbyt", Ctx::Byte),
            "ADR" => list(".faraddr", Ctx::Byte),
            // (An OMF file cannot hold a four byte address: it is three bytes and a zero.)
            "ADRL" if self.omf => format!("{}\n .byte 0", list(".faraddr", Ctx::Byte)),
            "ADRL" => list(".dword", Ctx::Byte),
            "HEX" => {
                let digits: String = operand.chars().filter(|c| *c != ',').collect();
                let bytes: Vec<String> = digits
                    .as_bytes()
                    .chunks(2)
                    .map(|c| format!("${}", String::from_utf8_lossy(c)))
                    .collect();
                format!(".byte {}", bytes.join(", "))
            }
            "DS" => {
                if operand.trim() == "\\" {
                    ".align 256".to_string()
                } else {
                    let parts = split_commas(operand);
                    let count = expr(parts.first()?, Ctx::Word)?;
                    match parts.get(1).and_then(|p| expr(p, Ctx::Byte)) {
                        Some(fill) => format!(".res {count}, {fill}"),
                        None => format!(".res {count}"),
                    }
                }
            }
            "ASC" | "DCI" | "INV" | "FLS" | "REV" | "STR" | "STRL" => string_data(op, operand)?,
            "MX" => {
                let v = number(operand)?;
                self.widths = Widths {
                    m8: v & 2 != 0,
                    x8: v & 1 != 0,
                };
                // Immediates are written with their width (`lda.w #1`), so the back end needs none.
                String::new()
            }
            "DO" | "IF" => {
                self.open_ifs += 1;
                format!(".if {}", self.condition(operand, op == "IF")?)
            }
            "ELSE" => ".else".to_string(),
            "FIN" if self.open_ifs == 0 => String::new(),
            "FIN" => {
                self.open_ifs -= 1;
                ".endif".to_string()
            }
            "END" | "XC" | "LST" | "EXP" | "PAG" | "SKP" | "TR" | "AST" | "CYC" | "DAT" | "USR"
            | "LNK" | "SAV" | "DSK" | "TYP" | "REL" | "OBJ" | "EXT" | "ENT" | "EXD" | "ERR"
            | "AUX" | "XPL" | "KND" | "ALI" | "LNA" | "SNA" => String::new(),
            _ => return None,
        })
    }

    /// An instruction, or a macro call when the name is not an instruction.
    fn instruction(&mut self, op: &str, operand: &str) -> String {
        // `LDAL` and friends are the long forms; `JMPL` is `JML`, and `JMP >x` is too.
        let long = ["ADC", "AND", "CMP", "EOR", "LDA", "ORA", "SBC", "STA"];
        let (op, forced) = match op.strip_suffix('L') {
            Some(base) if long.contains(&base) => (base, true),
            Some("JMP") => ("JML", false),
            _ => (op, false),
        };
        let long_operand;
        let operand = if forced && !operand.starts_with(['(', '[', '#', '>']) {
            long_operand = format!(">{operand}");
            &long_operand
        } else if op == "JMP" && operand.starts_with('>') {
            return self.instruction("JML", &operand[1..]);
        } else {
            operand
        };
        if !Arch::W65816.has_mnemonic(op) {
            return unreadable(&format!(
                "{op} {operand}: not an opcode, directive or macro"
            ));
        }
        let lower = op.to_ascii_lowercase();
        let index_register = matches!(op, "LDX" | "LDY" | "CPX" | "CPY");
        let ctx = |w: &Widths| {
            if if index_register { w.x8 } else { w.m8 } {
                Ctx::Byte
            } else {
                Ctx::Word
            }
        };
        if matches!(op, "REP" | "SEP")
            && let Some(v) = number(operand.trim_start_matches('#'))
        {
            let to8 = op == "SEP";
            if v & 0x20 != 0 {
                self.widths.m8 = to8;
            }
            if v & 0x10 != 0 {
                self.widths.x8 = to8;
            }
        }
        let operand = operand.trim();
        // `INC A` is `INC`: the accumulator.
        let accumulator = matches!(op, "INC" | "DEC" | "ASL" | "LSR" | "ROL" | "ROR")
            && operand.eq_ignore_ascii_case("A");
        if operand.is_empty() || accumulator {
            return lower;
        }
        // `REP %00100000` with no `#` means the same as with one (and so does `BRK 1`).
        let bare = matches!(op, "REP" | "SEP" | "COP" | "BRK" | "WDM") && !operand.starts_with('#');
        let owned;
        let operand = if bare {
            owned = format!("#{operand}");
            owned.as_str()
        } else {
            operand
        };
        let hash = operand.starts_with('#');
        let operand = if matches!(op, "PEA" | "MVN" | "MVP") {
            operand.trim_start_matches('#')
        } else {
            operand
        };
        if let Some(imm) = operand
            .strip_prefix('#')
            .filter(|_| !matches!(op, "PEA" | "MVN" | "MVP"))
        {
            // (A later `#` is how a macro's argument was written: `#3+#2`.)
            let imm = imm.replace('#', "");
            let imm = imm.as_str();
            let c = if matches!(op, "REP" | "SEP" | "COP" | "BRK" | "WDM") {
                Ctx::Byte
            } else {
                ctx(&self.widths)
            };
            let width_dependent = matches!(
                op,
                "LDA"
                    | "ADC"
                    | "AND"
                    | "CMP"
                    | "EOR"
                    | "ORA"
                    | "SBC"
                    | "BIT"
                    | "LDX"
                    | "LDY"
                    | "CPX"
                    | "CPY"
            );
            let suffix = match (width_dependent, c) {
                (false, _) => "",
                (true, Ctx::Byte) => ".b",
                (true, Ctx::Word) => ".w",
            };
            let mask = match (width_dependent, c) {
                (true, Ctx::Byte) => "$FF",
                (true, Ctx::Word) => "$FFFF",
                (false, _) => "$FF",
            };
            // In an immediate a leading `<`, `>` or `^` applies to the whole expression.
            let (prefix, imm) = match imm.chars().next() {
                Some(p @ ('<' | '>' | '^')) => (p.to_string(), &imm[1..]),
                _ => (String::new(), imm),
            };
            let whole = expr(imm, c).map(|e| apply(&prefix, &e, c));
            return match whole {
                Some(e) => format!("{lower}{suffix} #(({e})&{mask})"),
                None => unreadable(&format!("{op} {operand}")),
            };
        }
        // A block move takes two banks: a number below 256 is the bank, a bigger one is an address
        // whose bank is taken.
        if matches!(op, "MVN" | "MVP") {
            let banks: Option<Vec<String>> = split_commas(operand)
                .into_iter()
                .map(|p| p.replace('#', ""))
                .map(|p| match eval(&p, &self.consts, self.pc) {
                    Some(v) if v < 256 => Some(v.to_string()),
                    Some(v) => Some(((v >> 16) & 0xFF).to_string()),
                    None => expr(&p, Ctx::Byte).map(|e| format!("0+((({e})>>16)&$FF)")),
                })
                .collect();
            return match banks {
                Some(b) => format!("{lower} {}", b.join(", ")),
                None => unreadable(&format!("{op} {operand}")),
            };
        }
        // `PEA` pushes a 16-bit value: `<` its low byte, `>` and `^` shifted down.
        if op == "PEA" {
            let immediate = hash;
            let (prefix, rest) = match operand.chars().next() {
                Some(c @ ('<' | '>' | '^')) => (Some(c), &operand[1..]),
                _ => (None, operand),
            };
            return match expr(rest, Ctx::Byte) {
                Some(e) if self.omf && !e.starts_with('(') => {
                    // An OMF file needs the plain address, which the loader works out.
                    let value = match prefix {
                        Some('<') | None => e,
                        Some('>') => format!("{e}>>8"),
                        Some(_) => {
                            // The bank byte alone is what is relocated: Merlin writes the
                            // opcode, that byte and a zero.
                            return format!(".byte $F4\n .byte ({e}>>16)&$FF\n .byte 0");
                        }
                    };
                    format!("{lower} {value}")
                }
                Some(e) => {
                    let value = match prefix {
                        Some('<') if immediate => e,
                        Some('<') => format!("(({e})&$FF)"),
                        Some('>') => format!("(({e})>>8)"),
                        Some(_) => format!("(({e})>>16)"),
                        None => e,
                    };
                    format!("{lower} 0+(({value})&$FFFF)")
                }
                None => unreadable(&format!("{op} {operand}")),
            };
        }
        match self.address(op, operand) {
            Some(text) => format!("{lower} {text}"),
            None => unreadable(&format!("{op} {operand}")),
        }
    }
}

impl Convert {
    /// An address operand: `e`, `e,X`, `(e)`, `(e,X)`, `(e),Y`, `[e]`, `[e],Y`, `e,S`, `(e,S),Y`.
    /// In front of a plain address `<` is direct page, `|` or `!` absolute, `>` long and `^` direct page
    /// holding the bank byte; with none, a number below 256 is direct page and the rest absolute
    /// (cut to 16 bits).
    fn address(&self, op: &str, operand: &str) -> Option<String> {
        let open = operand.chars().next()?;
        if matches!(open, '(' | '[') {
            let close = if open == '(' { ')' } else { ']' };
            let end = operand.rfind(close)?;
            let parts: Vec<&str> = split_commas(&operand[1..end]);
            let mut text = format!("{open}{}", expr(parts[0], Ctx::Byte)?);
            for p in &parts[1..] {
                text.push(',');
                text.push_str(p.trim());
            }
            text.push(close);
            text.push_str(operand[end + 1..].trim());
            return Some(text);
        }
        let parts = split_commas(operand);
        let first = parts[0].trim();
        let tail: String = parts[1..]
            .iter()
            .map(|p| format!(",{}", p.trim()))
            .collect();
        let (prefix, rest) = match first.chars().next()? {
            c @ ('<' | '>' | '^' | '|' | '!') => (Some(c), &first[1..]),
            _ => (None, first),
        };
        // (merlin32 cannot encode an address past 24 bits.)
        if eval(rest, &std::collections::HashMap::new(), None).is_some_and(|v| v > 0xFF_FFFF) {
            return None;
        }
        let e = expr(rest, Ctx::Byte)?;
        let wide = matches!(op, "JSL" | "JML");
        let text = match prefix {
            Some('<') => format!("<(({e})&$FF)"),
            Some('>') => format!(">(({e})&$FFFFFF)"),
            Some('^') => format!("<((({e})>>16)&$FF)"),
            Some(_) => format!("!(({e})&$FFFF)"),
            // (In an OMF file the loader works out an address, which a mask would hide from it.)
            None if self.omf => e,
            None if wide => format!("(({e})&$FFFFFF)"),
            // (A long branch stays inside its bank: the target is cut to 16 bits.)
            None if matches!(op, "BRL" | "PER") => format!("(({e})&$FFFF)"),
            None if matches!(
                op,
                "BRA"
                    | "BRL"
                    | "PER"
                    | "BCC"
                    | "BCS"
                    | "BEQ"
                    | "BNE"
                    | "BMI"
                    | "BPL"
                    | "BVC"
                    | "BVS"
                    | "BLT"
                    | "BGE"
            ) =>
            {
                e
            }
            None if tail.to_ascii_uppercase().contains(",S") => e,
            None => match eval(rest, &self.consts, self.pc) {
                // (Only LDX and STX have a direct page form with `,Y`.)
                Some(v)
                    if (0..256).contains(&v)
                        && (!tail.eq_ignore_ascii_case(",y") || matches!(op, "LDX" | "STX")) =>
                {
                    format!("<(({e})&$FF)")
                }
                Some(_) => format!("!(({e})&$FFFF)"),
                None => format!("(({e})&$FFFF)"),
            },
        };
        let text = if text.starts_with('(') {
            // A parenthesised expression is a plain one here, not an indirect operand.
            format!("0+{text}")
        } else {
            text
        };
        Some(format!("{text}{tail}"))
    }
}

/// `ASC`, `DCI`, `REV`, `STR`, `STRL`, `INV` and `FLS`: the bytes of an operand made of quoted
/// strings and bare hex bytes (`"ab"8D'c'`, `$10`). A `"` string sets the high bit, a `'` one
/// does not.
fn string_data(op: &str, operand: &str) -> Option<String> {
    let mut bytes: Vec<u32> = Vec::new();
    let mut rest = operand.trim();
    while let Some(c) = rest.chars().next() {
        if c == '"' || c == '\'' {
            let start = c.len_utf8();
            let end = rest[start..].find(c)? + start;
            let high = if c == '"' { 0x80u32 } else { 0 };
            bytes.extend(rest[start..end].chars().map(|ch| u32::from(ch) + high));
            rest = &rest[end + c.len_utf8()..];
        } else if matches!(c, '$' | ',' | ' ' | '#') {
            rest = &rest[c.len_utf8()..];
        } else {
            let end = rest
                .find(|d: char| !d.is_ascii_hexdigit())
                .unwrap_or(rest.len());
            let digits = &rest[..end];
            if digits.is_empty() || !digits.len().is_multiple_of(2) {
                return None;
            }
            for pair in digits.as_bytes().chunks(2) {
                bytes.push(u32::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?);
            }
            rest = &rest[end..];
        }
    }
    if bytes.is_empty() {
        return None;
    }
    match op {
        "REV" => bytes.reverse(),
        "DCI" => {
            let last = bytes.last_mut()?;
            *last ^= 0x80;
        }
        "INV" => bytes
            .iter_mut()
            .for_each(|b| *b = (*b & 0x7F).wrapping_sub(0x40)),
        "FLS" => bytes.iter_mut().for_each(|b| *b &= 0x7F),
        "STR" => bytes.insert(0, u32::try_from(bytes.len()).ok()?),
        "STRL" => {
            let n = u32::try_from(bytes.len()).ok()?;
            bytes.insert(0, n >> 8);
            bytes.insert(0, n & 0xFF);
        }
        _ => {}
    }
    let items: Vec<String> = bytes.iter().map(|b| format!("${:02X}", b & 0xFF)).collect();
    Some(format!(".byte {}", items.join(", ")))
}
