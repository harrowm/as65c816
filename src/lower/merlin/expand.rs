//! What Merlin does with text before it reads a line: `PUT`/`USE` files, macros (`MAC` ... `<<<`,
//! called by name, `PMC` or `>>>`), and `LUP` ... `--^`. They are done here, as text, the way Merlin
//! does them, so the arguments (`#5`, `$12,X`) mean what they say. Every line that comes out knows
//! the file and line it came from; a line of a macro or loop is the line that called it.

use super::{Convert, fields, is_builtin, number, unreadable};
use crate::lower::FileId;
use std::collections::{HashMap, VecDeque};

/// A line of source, and where it is.
#[derive(Clone)]
struct Src {
    text: String,
    file: FileId,
    line: u32,
    /// How many includes, macros and loops deep.
    depth: u8,
}

/// A macro: its lines, and the macro its end runs on into (a `MAC` line before any `<<<`).
struct Macro {
    lines: Vec<String>,
    next: Option<String>,
}

/// The native text, and for each of its lines the file and line it came from.
pub(in crate::lower) struct Converted {
    pub text: String,
    pub lines: Vec<(FileId, u32)>,
}

/// How many lines one program may grow to (a loop or macro that calls itself must stop).
const LINE_LIMIT: usize = 500_000;
const DEPTH_LIMIT: u8 = 24;

struct Expander<'a> {
    conv: Convert,
    macros: HashMap<String, Macro>,
    queue: VecDeque<Src>,
    /// The macro being defined: its name and lines so far.
    defining: Option<(String, Vec<String>)>,
    out: Converted,
    /// Makes the names of a macro's own labels different for each call.
    calls: usize,
    emitted: usize,
    /// The macro libraries `USE` has read (a second `USE` of one does nothing).
    used: std::collections::HashSet<String>,
    /// A link script has started (an `ASM` line was read).
    linking: bool,
    /// The segment names a link script has given so far.
    segments: std::collections::HashSet<String>,
    load: &'a mut dyn FnMut(&str) -> Option<(FileId, String)>,
}

/// The text of `text` (file `id`) in native syntax. `load` finds a file for `PUT`/`USE`.
pub(in crate::lower) fn convert(
    text: &str,
    id: FileId,
    load: &mut dyn FnMut(&str) -> Option<(FileId, String)>,
) -> Converted {
    let mut e = Expander {
        conv: Convert::new(),
        macros: HashMap::new(),
        queue: lines_of(text, id, 0),
        defining: None,
        out: Converted {
            text: String::new(),
            lines: Vec::new(),
        },
        calls: 0,
        emitted: 0,
        used: std::collections::HashSet::new(),
        linking: false,
        segments: std::collections::HashSet::new(),
        load,
    };
    e.run();
    e.out
}

fn lines_of(text: &str, file: FileId, depth: u8) -> VecDeque<Src> {
    text.lines()
        .enumerate()
        .map(|(n, l)| Src {
            text: l.trim_end_matches('\r').to_string(),
            file,
            line: u32::try_from(n).unwrap_or(u32::MAX),
            depth,
        })
        .collect()
}

impl Expander<'_> {
    /// Adds the lines of `text` (one for most, more when a label needs a line of its own).
    fn emit(&mut self, text: String, at: &Src) {
        for line in text.split('\n') {
            self.out.text.push_str(line);
            self.out.text.push('\n');
            self.out.lines.push((at.file, at.line));
        }
    }

    fn error(&mut self, what: &str, at: &Src) {
        let text = unreadable(what);
        self.emit(text, at);
    }

    fn run(&mut self) {
        while let Some(src) = self.queue.pop_front() {
            self.emitted += 1;
            if self.emitted > LINE_LIMIT {
                self.error("too many lines: a macro or loop calls itself", &src);
                return;
            }
            if self.define(&src) {
                continue;
            }
            self.statement(src);
        }
        if let Some((name, _)) = self.defining.take() {
            let at = Src {
                text: String::new(),
                file: FileId(0),
                line: 0,
                depth: 0,
            };
            self.error(&format!("macro {name} has no <<<"), &at);
        }
    }

    /// Takes a line into the macro being defined. True if it was one.
    fn define(&mut self, src: &Src) -> bool {
        let Some((name, lines)) = self.defining.as_mut() else {
            return false;
        };
        if is_comment(&src.text) {
            lines.push(src.text.clone());
            return true;
        }
        let f = fields(&src.text);
        let op = f.opcode.to_ascii_uppercase();
        if op == "<<<" || op == "EOM" {
            let (name, mut lines) = self.defining.take().expect("a macro is open");
            if !f.label.is_empty() {
                // (A label on the closing line belongs to the place after the macro's code.)
                lines.push(f.label.to_string());
            }
            self.macros.insert(name, Macro { lines, next: None });
        } else if op == "MAC" && !f.label.is_empty() {
            // A macro that begins before the last one ended: that one runs on into this one.
            let next = key(f.label);
            let (name, lines) = self
                .defining
                .replace((next.clone(), Vec::new()))
                .expect("a macro is open");
            self.macros.insert(
                name,
                Macro {
                    lines,
                    next: Some(next),
                },
            );
        } else {
            let _ = name;
            lines.push(src.text.clone());
        }
        true
    }

    fn statement(&mut self, src: Src) {
        if is_comment(&src.text) {
            let text = self.conv.line(&src.text);
            return self.emit(text, &src);
        }
        let f = fields(&src.text);
        let op = f.opcode.to_ascii_uppercase();
        let operand = f.operand.to_string();
        let label = f.label.to_string();
        match op.as_str() {
            "MAC" if !label.is_empty() => {
                self.defining = Some((key(&label), Vec::new()));
            }
            "LUP" => self.lup(&src, &operand),
            "PUT" | "USE" => self.include(&src, &label, &operand),
            "ASM" => {
                self.linking = true;
                self.assemble_file(&src, &operand);
            }
            // (In a link script `DS` is the number of zeros to add to a segment, which Merlin
            // reads and does nothing with.)
            "DS" if self.linking && src.depth == 0 => {}
            "TYP" => self.conv.omf = is_omf_type(&operand, &self.conv),
            "PMC" | ">>>" => {
                let end = operand.find(['.', ',', ' ']).unwrap_or(operand.len());
                let name = operand[..end].to_string();
                let args = operand[(end + 1).min(operand.len())..].to_string();
                self.call(&src, &label, &name, &args);
            }
            _ if self.macros.contains_key(&key(f.opcode)) && !is_builtin(&op) => {
                self.call(&src, &label, f.opcode, &operand);
            }
            _ => {
                let text = self.conv.line(&src.text);
                self.emit(text, &src);
            }
        }
    }

    /// A label on the line of a call or include belongs to the place it is at.
    fn label_line(&mut self, src: &Src, label: &str) {
        if !label.is_empty() {
            let text = self.conv.line(label);
            self.emit(text, src);
        }
    }

    fn include(&mut self, src: &Src, label: &str, operand: &str) {
        self.label_line(src, label);
        let name = operand.trim().trim_matches('"');
        if src.depth >= DEPTH_LIMIT {
            return self.error("files include each other too deeply", src);
        }
        let use_op = fields(&src.text).opcode.eq_ignore_ascii_case("USE");
        match (self.load)(name).or_else(|| (self.load)(&format!("{name}.s"))) {
            Some((file, text)) => {
                let mut lines = lines_of(&text, file, src.depth + 1);
                if use_op && lines.iter().any(|l| is_mac(&l.text)) {
                    // A macro library: Merlin keeps its macros and equates and nothing else, and
                    // reads each only once.
                    if !self.used.insert(name.to_ascii_lowercase()) {
                        return;
                    }
                    lines = macros_and_equates(lines);
                }
                for l in lines.into_iter().rev() {
                    self.queue.push_front(l);
                }
            }
            None => self.error(&format!("cannot read the file {name}"), src),
        }
    }

    /// `ASM file` in a link script: the file is assembled next, after what came before. Its own
    /// labels are private to it; those it says `ENT` are seen by the other files, and those it
    /// says `EXT` are the other files'.
    fn assemble_file(&mut self, src: &Src, operand: &str) {
        let name = operand.trim().trim_matches('"');
        if src.depth >= DEPTH_LIMIT {
            return self.error("files include each other too deeply", src);
        }
        let Some((file, text)) = (self.load)(name).or_else(|| (self.load)(&format!("{name}.s")))
        else {
            return self.error(&format!("cannot read the file {name}"), src);
        };
        self.calls += 1;
        if self.conv.omf {
            let name = self.segment_name(src);
            self.emit(format!(".segment \"{name}\""), src);
        }
        let lines: Vec<Src> = lines_of(&text, file, src.depth + 1).into_iter().collect();
        let private = private_labels(&lines, self.calls);
        for mut l in lines.into_iter().rev() {
            l.text = rename(&l.text, &private);
            self.queue.push_front(l);
        }
    }

    /// The name of the segment an `ASM` file becomes in an OMF link script, from the lines that
    /// follow it up to the next `ASM`: `SNA` names it (blank if there is none), `KND` is its kind
    /// word, `ALI` its alignment and `LNA` its load name. A name used before, or the options, are
    /// put after a `\u{1}` for the OMF writer to read (`name\u{1}number\u{1}options`).
    fn segment_name(&mut self, at: &Src) -> String {
        let (mut name, mut options) = (String::new(), Vec::new());
        let mut bad = None;
        let follows: Vec<Src> = self
            .queue
            .iter()
            .take_while(|l| !fields(&l.text).opcode.eq_ignore_ascii_case("ASM"))
            .cloned()
            .collect();
        for l in follows.iter().filter(|l| !is_comment(&l.text)) {
            let f = fields(&l.text);
            let value = f.operand.trim().trim_matches(['"', '\'']).to_string();
            match f.opcode.to_ascii_uppercase().as_str() {
                "SNA" => name = value,
                "LNA" => options.push(format!("load-name={value}")),
                "ALI" => match value.to_ascii_uppercase().as_str() {
                    "BANK" | "PAGE" | "NONE" => {
                        options.push(format!("align={}", value.to_ascii_lowercase()));
                    }
                    _ => bad = Some(format!("ALI {value}")),
                },
                "KND" => match number(&value) {
                    Some(v) if matches!(v & 0xFF, 0 | 1 | 2 | 4 | 8 | 0x10 | 0x12) => {
                        options.push(format!("word=${:04X}", v & 0xFFFF));
                    }
                    _ => bad = Some(format!("KND {value}")),
                },
                _ => {}
            }
        }
        if let Some(line) = bad {
            self.error(&line, at);
        }
        let repeated = self.segments.contains(&name);
        self.segments.insert(name.clone());
        if repeated || !options.is_empty() {
            let number = self.segments.len();
            name = format!("{name}\u{1}{number}");
            if !options.is_empty() {
                name = format!("{name}\u{1}{}", options.join(","));
            }
        }
        name
    }

    /// `LUP n` ... `--^`: the lines in between, `n` times; an `@` in a label is a letter, A for the
    /// first time round.
    fn lup(&mut self, src: &Src, operand: &str) {
        let mut body = Vec::new();
        let mut depth = 1;
        loop {
            let Some(line) = self.queue.pop_front() else {
                return self.error("LUP has no --^", src);
            };
            let op = if is_comment(&line.text) {
                String::new()
            } else {
                fields(&line.text).opcode.to_ascii_uppercase()
            };
            match op.as_str() {
                "LUP" => depth += 1,
                "--^" => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            body.push(line);
        }
        let Some(count) = self.conv.eval_count(operand) else {
            return self.error(&format!("LUP {operand}"), src);
        };
        // (A count past what a signed 16-bit number holds makes no lines, as in Merlin.)
        if count > i64::from(i16::MAX) {
            return;
        }
        if src.depth >= DEPTH_LIMIT || count < 0 || count as usize * body.len() > LINE_LIMIT {
            return self.error("LUP is too big", src);
        }
        let mut lines = Vec::new();
        for round in 0..count {
            let letter = char::from(b'A' + u8::try_from(round % 26).unwrap_or(0));
            for l in &body {
                let text = if l
                    .text
                    .starts_with(|c: char| !c.is_whitespace() && c != '*' && c != ';')
                {
                    let end = l.text.find([' ', '\t']).unwrap_or(l.text.len());
                    format!(
                        "{}{}",
                        l.text[..end].replace('@', &letter.to_string()),
                        &l.text[end..]
                    )
                } else {
                    l.text.clone()
                };
                lines.push(Src {
                    text,
                    file: l.file,
                    line: l.line,
                    depth: src.depth + 1,
                });
            }
        }
        for l in lines.into_iter().rev() {
            self.queue.push_front(l);
        }
    }

    /// A call: the macro's lines (and those it runs on into) with `]1`.. replaced by the
    /// arguments, as text, and its own labels made new.
    fn call(&mut self, src: &Src, label: &str, name: &str, args: &str) {
        self.label_line(src, label);
        let mut chain: Vec<String> = Vec::new();
        let mut at = Some(key(name));
        while let Some(k) = at {
            let Some(m) = self.macros.get(&k) else {
                return self.error(&format!("no macro called {name}"), src);
            };
            if chain.len() > 64 {
                return self.error("macros run on into each other for ever", src);
            }
            chain.extend(m.lines.iter().cloned());
            at = m.next.clone();
        }
        if src.depth >= DEPTH_LIMIT {
            return self.error("macros call each other too deeply", src);
        }
        let args: Vec<&str> = if args.trim().is_empty() {
            Vec::new()
        } else {
            args.split(';').map(str::trim).collect()
        };
        self.calls += 1;
        let mine = own_labels(&chain, self.calls);
        let lines: Vec<Src> = chain
            .iter()
            .map(|l| Src {
                text: rename(&substitute(l, &args), &mine),
                file: src.file,
                line: src.line,
                depth: src.depth + 1,
            })
            .collect();
        for l in lines.into_iter().rev() {
            self.queue.push_front(l);
        }
    }
}

fn is_mac(line: &str) -> bool {
    !is_comment(line) && fields(line).opcode.eq_ignore_ascii_case("MAC")
}

/// The lines of a macro library that count: the macros (from `MAC` to `<<<`), the equates, and
/// the comments between.
fn macros_and_equates(lines: VecDeque<Src>) -> VecDeque<Src> {
    let mut inside = false;
    lines
        .into_iter()
        .filter(|l| {
            if is_comment(&l.text) {
                return true;
            }
            let f = fields(&l.text);
            let op = f.opcode.to_ascii_uppercase();
            if inside {
                inside = !matches!(op.as_str(), "<<<" | "EOM");
                return true;
            }
            if op == "MAC" {
                inside = true;
                return true;
            }
            matches!(op.as_str(), "EQU" | "=") && !f.label.is_empty()
        })
        .collect()
}

/// The labels a file defines and does not export or import, each with a name of its own.
fn private_labels(lines: &[Src], file: usize) -> HashMap<String, String> {
    let (mut defined, mut shared) = (Vec::new(), Vec::new());
    let mut in_macro = false;
    for l in lines.iter().filter(|l| !is_comment(&l.text)) {
        let f = fields(&l.text);
        let op = f.opcode.to_ascii_uppercase();
        match op.as_str() {
            "MAC" => in_macro = true,
            "<<<" | "EOM" => in_macro = false,
            "ENT" | "EXT" => shared.extend(f.operand.split(',').map(|n| n.trim().to_string())),
            _ => {}
        }
        if !in_macro && op != "MAC" && f.label.starts_with(|c: char| c.is_alphabetic() || c == '_')
        {
            defined.push(f.label.to_string());
        }
    }
    defined
        .into_iter()
        .filter(|n| !shared.contains(n))
        .map(|n| {
            let new = format!("{n}__f{file}");
            (n, new)
        })
        .collect()
}

/// Does `operand` of a `TYP` name a file type that is an OMF file (`$B0`-`$BF`)?
fn is_omf_type(operand: &str, conv: &Convert) -> bool {
    conv.eval_count(operand)
        .is_some_and(|v| (0xB0..=0xBF).contains(&v))
}

/// A blank line, or one whose first character makes it a comment.
fn is_comment(line: &str) -> bool {
    line.trim().is_empty() || line.starts_with(['*', ';'])
}

/// A macro's name as the table has it.
fn key(name: &str) -> String {
    name.to_ascii_uppercase()
}

/// `]1`..`]9` replaced by the arguments (none is nothing), `]0` by how many there are.
fn substitute(line: &str, args: &[&str]) -> String {
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek().and_then(|d| d.to_digit(10))) {
            (']', Some(n)) => {
                chars.next();
                match n {
                    0 => out.push_str(&args.len().to_string()),
                    n => {
                        let arg = args.get(n as usize - 1).copied().unwrap_or("");
                        // `#]1` with the argument `#5` is `#5`, not `##5`.
                        let arg = match arg.strip_prefix('#') {
                            Some(rest) if out.ends_with(['#', '<', '>', '^']) => rest,
                            _ => arg,
                        };
                        out.push_str(arg);
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// The labels a macro's lines define (not `:local` or `]variable` ones), each with its new name.
fn own_labels(lines: &[String], call: usize) -> HashMap<String, String> {
    lines
        .iter()
        .filter(|l| l.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '~'))
        .map(|l| fields(l).label.to_string())
        .map(|name| {
            let new = format!("{name}__m{call}");
            (name, new)
        })
        .collect()
}

/// Whole names in `line` that are keys of `names`, replaced (not in quotes or after `;`).
fn rename(line: &str, names: &HashMap<String, String>) -> String {
    if names.is_empty() || line.starts_with(['*', ';']) {
        return line.to_string();
    }
    let mut out = String::new();
    let mut word = String::new();
    let mut quote = None;
    let mut done = false;
    let flush = |word: &mut String, out: &mut String| {
        // (`:name` and `]name` are other kinds of label, whatever else is called `name`.)
        match names
            .get(word.as_str())
            .filter(|_| !out.ends_with([':', ']']))
        {
            Some(new) => out.push_str(new),
            None => out.push_str(word),
        }
        word.clear();
    };
    for c in line.chars() {
        if done {
            out.push(c);
        } else if let Some(q) = quote {
            out.push(c);
            if c == q {
                quote = None;
            }
        } else if c.is_alphanumeric() || c == '_' || c == '~' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
            match c {
                '"' | '\'' => quote = Some(c),
                ';' => done = true,
                _ => {}
            }
        }
    }
    flush(&mut word, &mut out);
    out
}
