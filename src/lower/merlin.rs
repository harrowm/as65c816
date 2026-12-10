//! Merlin 32's language, turned into native text a line at a time.
//!
//! Merlin has fields by column (label, opcode, operand, comment), `:local` labels, `]variables`,
//! and expressions with no operator precedence (each operator applies to everything before it).
//! This pass keeps the number of lines the same, so a message points at the user's line, and
//! gives back text the native reader takes. See `docs/merlin.md`.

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
}

/// Merlin text in, native text out (the same number of lines).
pub(super) fn to_native(text: &str) -> String {
    let mut conv = Convert {
        consts: std::collections::HashMap::new(),
        widths: Widths { m8: true, x8: true },
        pc: None,
        dum: None,
    };
    let mut out = String::with_capacity(text.len() + 64);
    for line in text.lines() {
        out.push_str(&conv.line(line.trim_end_matches('\r')));
        out.push('\n');
    }
    out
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
    "REV", "STR", "STRL", "MX", "DO", "LUP",
];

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
        if op == "MAC" {
            let params: Vec<String> = (1..=8).map(|n| format!("p{n}")).collect();
            return format!(".macro {label} {}", params.join(", "));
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
        let head = if f.label.is_empty() {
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
        // Merlin keeps the low bytes of a value that is too big for its field, so each item is cut.
        let list = |f: &str, e: Ctx| -> String {
            let mask = match f {
                ".byte" => "$FF",
                ".faraddr" => "$FFFFFF",
                ".dword" => "$FFFFFFFF",
                _ => "$FFFF",
            };
            let items: Option<Vec<String>> = split_commas(operand)
                .into_iter()
                .map(|p| {
                    expr(p.trim().trim_start_matches('#'), e).map(|x| format!("(({x})&{mask})"))
                })
                .collect();
            match items {
                Some(items) => format!("{f} {}", items.join(", ")),
                None => unreadable(operand),
            }
        };
        Some(match op {
            "ORG" if operand.is_empty() => String::new(),
            "ORG" => match expr(operand, Ctx::Word) {
                Some(e) => format!(".org {e}"),
                None => unreadable(operand),
            },
            "DB" | "DFB" => list(".byte", Ctx::Byte),
            "DW" | "DA" => list(".word", Ctx::Byte),
            "DDB" => list(".dbyt", Ctx::Byte),
            "ADR" => list(".faraddr", Ctx::Byte),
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
            "PMC" | ">>>" => {
                let end = operand.find(['.', ',', ' ']).unwrap_or(operand.len());
                let args: Vec<String> = operand[(end + 1).min(operand.len())..]
                    .split(';')
                    .filter(|a| !a.trim().is_empty())
                    .map(|a| a.trim().to_string())
                    .collect();
                format!("{} {}", name(&operand[..end]), args.join(", "))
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
            "DO" => format!(".if {}", expr(operand, Ctx::Word)?),
            "ELSE" => ".else".to_string(),
            "FIN" => ".endif".to_string(),
            "LUP" => format!(".repeat {}", expr(operand, Ctx::Word)?),
            "--^" => ".endrep".to_string(),
            "MAC" => ".macro".to_string(),
            "<<<" => ".endmacro".to_string(),
            "END" | "XC" | "LST" | "EXP" | "PAG" | "SKP" | "TR" | "AST" | "CYC" | "DAT" | "USR"
            | "LNK" | "SAV" | "DSK" | "TYP" | "REL" | "OBJ" | "EXT" | "ENT" | "EXD" | "ERR" => {
                String::new()
            }
            "PUT" | "USE" => format!(".include \"{}\"", include_name(operand)),
            _ => return None,
        })
    }

    /// An instruction, or a macro call when the name is not an instruction.
    fn instruction(&mut self, op: &str, operand: &str) -> String {
        if !Arch::W65816.has_mnemonic(op) {
            let args: Vec<String> = operand
                .split(';')
                .filter(|a| !a.trim().is_empty())
                .map(|a| a.trim().to_string())
                .collect();
            return format!("{} {}", name(op), args.join(", "));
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
        if operand.is_empty() {
            return lower;
        }
        let hash = operand.starts_with('#');
        let operand = if op == "PEA" {
            operand.trim_start_matches('#')
        } else {
            operand
        };
        if let Some(imm) = operand.strip_prefix('#').filter(|_| op != "PEA") {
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
                .map(|p| match eval(p, &self.consts, self.pc) {
                    Some(v) if v < 256 => Some(v.to_string()),
                    Some(v) => Some(((v >> 16) & 0xFF).to_string()),
                    None => expr(p, Ctx::Byte).map(|e| format!("0+((({e})>>16)&$FF)")),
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
    /// In front of a plain address `<` is direct page, `|` absolute, `>` long and `^` direct page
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
            c @ ('<' | '>' | '^' | '|') => (Some(c), &first[1..]),
            _ => (None, first),
        };
        let e = expr(rest, Ctx::Byte)?;
        let wide = matches!(op, "JSL" | "JML");
        let text = match prefix {
            Some('<') => format!("<(({e})&$FF)"),
            Some('>') => format!(">(({e})&$FFFFFF)"),
            Some('^') => format!("<((({e})>>16)&$FF)"),
            Some(_) => format!("!(({e})&$FFFF)"),
            None if wide => format!("(({e})&$FFFFFF)"),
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

/// The file `PUT`/`USE` names: Merlin looks for it with `.s` added.
fn include_name(operand: &str) -> String {
    let n = operand.trim().trim_matches('"');
    if n.contains('.') {
        n.to_string()
    } else {
        format!("{n}.s")
    }
}

/// `ASC`, `DCI`, `REV`, `STR`, `STRL`, `INV` and `FLS`: the bytes of a quoted string. A quote of
/// `"` sets the high bit, any other delimiter leaves it; bytes after the string are hex.
fn string_data(op: &str, operand: &str) -> Option<String> {
    let delim = operand.chars().next()?;
    let start = delim.len_utf8();
    let end = operand[start..].find(delim)? + start;
    let text = &operand[start..end];
    let after = operand[end + delim.len_utf8()..].trim_start_matches(',');
    let high = if delim == '"' { 0x80u32 } else { 0 };
    let mut bytes: Vec<u32> = text.chars().map(|c| u32::from(c) + high).collect();
    match op {
        "REV" => bytes.reverse(),
        "DCI" => {
            let last = bytes.last_mut()?;
            *last ^= 0x80;
        }
        "INV" => bytes.iter_mut().for_each(|b| *b = (*b & 0x7F) - 0x40),
        "FLS" => bytes.iter_mut().for_each(|b| *b &= 0x7F),
        "STR" => bytes.insert(0, u32::try_from(bytes.len()).ok()?),
        "STRL" => {
            let n = u32::try_from(bytes.len()).ok()?;
            bytes.insert(0, n >> 8);
            bytes.insert(0, n & 0xFF);
        }
        _ => {}
    }
    let mut items: Vec<String> = bytes.iter().map(|b| format!("${:02X}", b & 0xFF)).collect();
    for h in after.as_bytes().chunks(2) {
        items.push(format!("${}", String::from_utf8_lossy(h)));
    }
    Some(format!(".byte {}", items.join(", ")))
}
