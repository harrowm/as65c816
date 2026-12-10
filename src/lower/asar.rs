//! The front end for asar's dialect: the parts of the language that work on text before it is
//! parsed. `!defines` are substituted, ` : ` separates statements, and `if`, `while`, `for`,
//! `macro` and `%macro(...)` are carried out here; what is left is ordinary statements, which are
//! parsed and lowered as usual.

use super::frontend::Pseudo;
use super::*;

/// asar counts every nested statement (macro calls, loops, `:`-separated parts), not only macros.
const ASAR_MAX_NESTING: usize = 64;

/// The state of asar's dialect while reading: its `!defines`, macros, functions, namespaces,
/// structs, tables and so on. (Native syntax leaves all of it as it starts.)
pub(super) struct AsarState {
    /// asar's `spcblock`s that are open: the CPU to go back to, and the label at the end.
    pub(super) spc_blocks: Vec<SpcBlock>,
    /// asar's `arch spc700-inline`, if that is the arch: the label at the end of the block now
    /// open, and the `startpos` to finish with.
    pub(super) spc_inline: Option<SpcInline>,
    pub(super) spc_count: usize,
    /// asar's `!defines` (text), `macro`s and `function`s.
    pub(super) defines: HashMap<String, String>,
    pub(super) macros: HashMap<String, asar::AsarMacro>,
    pub(super) functions: HashMap<String, (Vec<String>, String)>,
    /// asar's `fillbyte`/`fillword`/... and `padbyte`/...: the bytes `fill` and `pad` repeat.
    pub(super) fill_pattern: Vec<u8>,
    pub(super) pad_pattern: Vec<u8>,
    /// asar's namespaces (`namespace a`, nested or not), those `pushns` saved, and the last label
    /// at each depth of `.sub` labels.
    pub(super) ns_list: Vec<String>,
    pub(super) ns_nested: bool,
    pub(super) ns_saved: Vec<(Vec<String>, bool)>,
    /// asar: the memory map as far as reading has got.
    pub(super) mapper: crate::rom::Mapper,
    pub(super) sublabels: Vec<String>,
    /// asar's structs: name -> (where the next one extends from, size, size with the extensions).
    pub(super) structs: HashMap<String, (i64, i64, i64)>,
    pub(super) cur_struct: Option<asar::AsarStruct>,
    /// asar's `;@xkas` mode, and a `rep N` waiting for the statement it repeats.
    pub(super) xkas: bool,
    /// How many macros asar has run (each one's `?labels` are its own).
    pub(super) macro_calls: usize,
    pub(super) repeat_next: Option<i64>,
    /// asar: where the last `org` or `base` put the program counter (a struct without an
    /// address starts there).
    pub(super) struct_pos: i64,
}

/// A macro, as asar has it: parameters named in `<angle brackets>` in the body.
#[derive(Clone)]
pub(super) struct AsarMacro {
    params: Vec<String>,
    /// The last parameter is `...`: any number of further arguments.
    variadic: bool,
    /// The file it was written in, which is where file names in it are relative to.
    file: String,
    body: Vec<String>,
}

/// The `?labels` of one run of a macro: names of its own, and `?-` / `?+` that look back and
/// forward only within it.
struct MacroLabels {
    id: usize,
    last: String,
    minus: usize,
    plus: usize,
}

impl MacroLabels {
    fn new(id: usize) -> Self {
        MacroLabels {
            id,
            last: String::new(),
            minus: 0,
            plus: 0,
        }
    }

    /// The statement with each `?name` made unique to this run.
    fn rewrite(&mut self, stmt: &str) -> String {
        if !stmt.contains('?') || stmt.trim_start().starts_with("global") {
            return stmt.to_string();
        }
        let chars: Vec<char> = stmt.chars().collect();
        let mut out = String::new();
        let mut quote = false;
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '"' {
                quote = !quote;
            }
            let before_ok = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
            if c == '?' && !quote && before_ok && i + 1 < chars.len() {
                let next = chars[i + 1];
                let defines = |from: usize| chars.get(from) == Some(&':');
                if next == '-' || next == '+' {
                    let run = chars[i + 1..].iter().take_while(|x| **x == next).count();
                    let defining = defines(i + 1 + run);
                    let counter = if next == '-' {
                        &mut self.minus
                    } else {
                        &mut self.plus
                    };
                    // A label is made by `?-:`; `?-` looks at the last of them, and `?+` the next.
                    let n = if defining || next == '+' {
                        if defining {
                            *counter += 1;
                        }
                        *counter + usize::from(!defining)
                    } else {
                        (*counter + 1).saturating_sub(run)
                    };
                    let kind = if next == '-' { 'm' } else { 'p' };
                    let name = format!("__m{}_{kind}{n}", self.id);
                    if defining {
                        out.push('#');
                    }
                    out.push_str(&name);
                    i += 1 + run;
                    continue;
                }
                if next.is_alphabetic() || next == '_' || next == '.' {
                    let mut j = i + 1;
                    let sub = next == '.';
                    if sub {
                        j += 1;
                    }
                    let start = j;
                    while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                        j += 1;
                    }
                    let word: String = chars[start..j].iter().collect();
                    let full = if sub {
                        format!("{}_{word}", self.last)
                    } else {
                        word.clone()
                    };
                    let name = format!("__m{}_{full}", self.id);
                    let defining = chars.get(j) == Some(&':');
                    if defining {
                        out.push('#');
                        if !sub {
                            self.last = word;
                        }
                    }
                    out.push_str(&name);
                    i = j;
                    continue;
                }
            }
            out.push(c);
            i += 1;
        }
        out
    }
}

/// A statement and the line it was on.
use super::text::{Line, TextSyntax, logical_lines, statements_of};

/// asar's lines: `;` comments, ` : ` between statements, `\\` and `,` continue a statement.
const SYNTAX: TextSyntax = TextSyntax {
    block_comments: false,
    slash_comments: false,
    colon_separator: true,
    backslash_continues: true,
    comma_continues: true,
    comment_commands: true,
};

/// The struct being defined.
pub(super) struct AsarStruct {
    /// Where it was opened (for the error when it never closes).
    opened: Loc,
    key: String,
    parent: Option<String>,
    base: i64,
    pos: i64,
}

/// What `exec` builds up: plain statements waiting to be parsed.
struct Ctx {
    /// The name shown in diagnostics.
    name: String,
    /// The file the text came from, to point errors at.
    id: FileId,
    /// Plain statements so far, each on a line of its own, at the line numbers they came from.
    buf: String,
    start: usize,
    cur: usize,
    conds: super::cond::CondStack,
}

impl Ctx {
    fn active(&self) -> bool {
        self.conds.active()
    }
}

/// `!name`, `!{name}` at the start of `text`: the name and what follows it.
fn define_name(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix('!')?;
    if let Some(inner) = rest.strip_prefix('{') {
        let end = inner.find('}')?;
        return Some((&inner[..end], &inner[end + 1..]));
    }
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    (end > 0).then(|| (&rest[..end], &rest[end..]))
}

/// The first word of a statement, lower-cased, and the rest.
/// `autoclean JML label` becomes a directive of its own.
fn rewrite_free_space(stmt: &str) -> Option<String> {
    let (word, rest) = keyword(stmt);
    match word.as_str() {
        "autoclean" | "autoclear" => {
            let mut parts = rest.split_whitespace();
            let (op, label) = (parts.next()?, parts.next()?);
            let op = op.to_ascii_lowercase();
            let op = op.trim_end_matches(".l");
            matches!(op, "jml" | "jsl" | "dl").then(|| format!("autoclean_{op} {label}"))
        }
        _ => None,
    }
}

fn keyword(stmt: &str) -> (String, &str) {
    let end = stmt
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(stmt.len());
    (stmt[..end].to_ascii_lowercase(), stmt[end..].trim())
}

impl Lowerer<'_> {
    /// Replace each `!name` that is defined by its text (again, inside that text); `\!` is a
    /// plain `!`.
    fn expand_defines(&self, text: &str, depth: usize) -> String {
        // A definition (`!x = ...`) keeps its left side; the right is handled when it is carried out.
        if let Some((_, after)) = define_name(text.trim_start()) {
            let after = after.trim_start();
            if ["#=", "?=", "+=", ":="]
                .iter()
                .any(|op| after.starts_with(op))
                || (after.starts_with('=') && !after.starts_with("=="))
            {
                return text.to_string();
            }
        }
        if depth > 32 || !text.contains('!') {
            return text.replace("\\!", "\u{3}");
        }
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('!') {
            let slashes = rest[..at].chars().rev().take_while(|c| *c == '\\').count();
            if slashes % 2 == 1 {
                // `\!`: a plain `!` (kept apart so that it is not expanded again).
                out.push_str(&rest[..at - 1]);
                out.push('\u{3}');
                rest = &rest[at + 1..];
                continue;
            }
            out.push_str(&rest[..at]);
            let tail = &rest[at..];
            match define_name(tail) {
                Some((name, after)) if self.asar.defines.contains_key(name) => {
                    let value = self.asar.defines[name].clone();
                    out.push_str(&self.expand_defines(&value, depth + 1));
                    rest = after;
                }
                _ => {
                    out.push('!');
                    rest = &tail[1..];
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// `namespace a` and `b` make labels named `a_b_`.
    fn asar_prefix(&self) -> String {
        self.asar.ns_list.iter().map(|n| format!("{n}_")).collect()
    }

    /// The name a label definition is stored under. `.sub` labels (more dots go deeper) belong
    /// to the label before them, and everything but a `global` is in the namespace.
    pub(super) fn asar_define_label(&mut self, raw: &str, global: bool, plain: bool) -> String {
        let dots = raw.chars().take_while(|c| *c == '.').count();
        let name = &raw[dots..];
        let base = match dots {
            0 => name.to_string(),
            _ => format!(
                "{}_{name}",
                self.asar
                    .sublabels
                    .get(dots - 1)
                    .cloned()
                    .unwrap_or_default()
            ),
        };
        if !plain {
            self.asar.sublabels.truncate(dots);
            self.asar.sublabels.push(base.clone());
        }
        if global {
            base
        } else {
            format!("{}{base}", self.asar_prefix())
        }
    }

    /// What a name in an expression may mean: in the namespace, else global.
    pub(super) fn asar_ref(&self, raw: &str) -> String {
        // The registers (`asl a`, `lda ($10),y`) are never labels, whatever namespace is open.
        if matches!(raw.to_ascii_lowercase().as_str(), "a" | "x" | "y" | "s") {
            return raw.to_string();
        }
        let dots = raw.chars().take_while(|c| *c == '.').count();
        let name = &raw[dots..];
        let base = match dots {
            0 => name.to_string(),
            _ => format!(
                "{}_{name}",
                self.asar
                    .sublabels
                    .get(dots - 1)
                    .cloned()
                    .unwrap_or_default()
            ),
        };
        let prefix = self.asar_prefix();
        if prefix.is_empty() {
            base
        } else {
            format!("{prefix}{base}\u{2}{base}")
        }
    }

    /// `name[index].member` of a struct: the member's address plus `index` objects.
    fn expand_struct_index(&self, text: &str) -> Option<String> {
        if self.asar.structs.is_empty() || !text.contains('[') {
            return None;
        }
        let bytes = text.as_bytes();
        let is_name = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'.';
        let mut out = String::new();
        let mut last = 0;
        let mut i = 0;
        let mut changed = false;
        while i < bytes.len() {
            if bytes[i] == b'[' {
                let mut s = i;
                while s > last && is_name(bytes[s - 1]) {
                    s -= 1;
                }
                let key = &text[s..i];
                if let Some(&(_, _, object)) = self.asar.structs.get(key) {
                    // The matching bracket.
                    let mut depth = 0;
                    let mut close = None;
                    for (j, b) in bytes.iter().enumerate().skip(i) {
                        match b {
                            b'[' => depth += 1,
                            b']' => {
                                depth -= 1;
                                if depth == 0 {
                                    close = Some(j);
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(close) = close {
                        let mut end = close + 1;
                        while end < bytes.len() && is_name(bytes[end]) {
                            end += 1;
                        }
                        let member = &text[close + 1..end];
                        let index = &text[i + 1..close];
                        out.push_str(&text[last..s]);
                        out.push_str(&format!("{key}{member}+({index})*{object}"));
                        last = end;
                        i = end;
                        changed = true;
                        continue;
                    }
                }
            }
            i += 1;
        }
        out.push_str(&text[last..]);
        changed.then_some(out)
    }

    /// A name for a place in a struct: a constant, known at once.
    fn struct_label(&mut self, ctx: &mut Ctx, line: usize, name: &str, value: i64, current: &str) {
        self.flush(ctx, current);
        let loc = self.line_loc(ctx.id, line);
        let name = format!("{}{name}", self.asar_prefix());
        self.consts.insert(name.clone(), value);
        self.known.insert(name.clone());
        let item = Item::Assign(
            name,
            Expr::Num {
                value,
                digits: None,
            },
        );
        self.stmts.push(Stmt { loc, item });
    }

    /// `struct`, `endstruct`, and what goes between them. True if the statement was one of those.
    fn asar_struct_line(&mut self, ctx: &mut Ctx, raw: &str, line: usize, current: &str) -> bool {
        let loc = self.line_loc(ctx.id, line);
        let (word, rest) = keyword(raw);
        if word == "struct" && self.asar.cur_struct.is_none() {
            let words: Vec<&str> = rest.split_whitespace().collect();
            let Some(name) = words.first().map(|n| n.to_string()) else {
                self.error("E0003", "a struct needs a name", Some(loc));
                return true;
            };
            let (key, parent, pos) = if words
                .get(1)
                .is_some_and(|w| w.eq_ignore_ascii_case("extends"))
            {
                let parent = words.get(2).copied().unwrap_or("").to_string();
                match self.asar.structs.get(&parent) {
                    Some(&(end, _, _)) => (format!("{parent}.{name}"), Some(parent), end),
                    None => {
                        self.error("E0003", format!("there is no struct `{parent}`"), Some(loc));
                        return true;
                    }
                }
            } else {
                let base = rest[name.len()..].trim();
                let base = if base.is_empty() {
                    self.asar.struct_pos
                } else {
                    self.asar_eval(ctx.id, line, base).unwrap_or(0)
                };
                (name, None, base)
            };
            self.struct_label(ctx, line, &key, pos, current);
            let opened = self.line_loc(ctx.id, line);
            self.asar.cur_struct = Some(AsarStruct {
                opened,
                key,
                parent,
                base: pos,
                pos,
            });
            return true;
        }
        if self.asar.cur_struct.is_none() {
            return false;
        }
        if word == "endstruct" {
            let align = rest
                .to_ascii_lowercase()
                .strip_prefix("align")
                .map(|a| a.trim().to_string());
            let align = match align {
                Some(a) => self.asar_eval(ctx.id, line, &a).unwrap_or(1).max(1),
                None => 1,
            };
            if let Some(s) = self.asar.cur_struct.take() {
                let size = align * ((s.pos - s.base + align - 1) / align);
                if let Some(parent) = &s.parent
                    && let Some(entry) = self.asar.structs.get_mut(parent)
                    && entry.2 < entry.1 + size
                {
                    entry.2 = entry.1 + size;
                }
                self.asar.structs.insert(s.key, (s.pos, size, size));
            }
            return true;
        }
        // A member: `.name`, `.name:`, then perhaps `skip N`.
        let (label, after) = match raw.strip_prefix('.') {
            Some(body) => {
                let end = body
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
                    .unwrap_or(body.len());
                let after = body[end..].trim_start();
                (
                    Some(body[..end].to_string()),
                    after.strip_prefix(':').unwrap_or(after).trim(),
                )
            }
            None => (None, raw.trim()),
        };
        if let Some(label) = label {
            let (key, pos) = {
                let s = self.asar.cur_struct.as_ref().expect("in a struct");
                (s.key.clone(), s.pos)
            };
            self.struct_label(ctx, line, &format!("{key}.{label}"), pos, current);
        }
        let (word, rest) = keyword(after);
        if word == "skip" {
            let amount = self.asar_eval(ctx.id, line, rest).unwrap_or(0);
            if let Some(s) = self.asar.cur_struct.as_mut() {
                s.pos += amount;
            }
        } else if !after.is_empty() {
            self.error(
                "E0003",
                "only labels and `skip` go inside a struct",
                Some(loc),
            );
        }
        true
    }

    /// Read the file `id` (already loaded) in asar's dialect.
    pub(super) fn asar_file(&mut self, id: FileId, current: &str) {
        let text = self.files[id.0 as usize].text.clone();
        let stmts = logical_lines(&text, &SYNTAX);
        let mut ctx = Ctx {
            name: self.files[id.0 as usize].name.clone(),
            id,
            buf: String::new(),
            start: 0,
            cur: 0,
            conds: super::cond::CondStack::default(),
        };
        self.exec(&mut ctx, &stmts, current, 0);
        self.flush(&mut ctx, current);
        if !ctx.conds.is_empty() {
            let loc = self.line_loc(ctx.id, stmts.last().map_or(0, |s| s.0));
            self.error("E0003", "an `if` is never closed with `endif`", Some(loc));
        }
    }

    fn line_loc(&self, id: FileId, line: usize) -> Loc {
        let file = &self.files[id.0 as usize];
        let start = file.line_start(line);
        let end = file.line_start(line + 1).max(start);
        Loc {
            file: id,
            range: TextRange::new(
                u32::try_from(start).unwrap_or(0).into(),
                u32::try_from(end).unwrap_or(0).into(),
            ),
        }
    }

    /// Parse and lower the plain statements gathered so far.
    fn flush(&mut self, ctx: &mut Ctx, current: &str) {
        if ctx.buf.is_empty() {
            return;
        }
        let text = format!("{}{}", "\n".repeat(ctx.start), ctx.buf);
        ctx.buf.clear();
        let id = FileId(u32::try_from(self.files.len()).unwrap_or(u32::MAX));
        self.files
            .push(SourceFile::derived(ctx.name.clone(), text.clone(), ctx.id));
        let parsed = self.cache.parse(&text);
        self.run(id, parsed.syntax(), parsed.errors, current);
    }

    fn emit_plain(&mut self, ctx: &mut Ctx, line: usize, text: &str) {
        if ctx.buf.is_empty() {
            ctx.start = line;
            ctx.cur = line;
        }
        while ctx.cur < line {
            ctx.buf.push('\n');
            ctx.cur += 1;
        }
        ctx.buf.push_str(&text.replace('\u{3}', "!"));
        ctx.buf.push('\n');
        ctx.cur += 1;
    }

    /// The value of an expression written in text, which must be known now.
    pub(super) fn asar_eval(&mut self, ctx_id: FileId, line: usize, text: &str) -> Option<i64> {
        let loc = self.line_loc(ctx_id, line);
        let indexed = self.expand_struct_index(text);
        let text = indexed.as_deref().unwrap_or(text);
        let text = &text.replace('\u{3}', "!");
        let parsed = self.cache.parse(&format!("db {text}"));
        let syntax = parsed.syntax();
        let node = syntax
            .descendants()
            .find(|n| n.kind() == SyntaxKind::Directive)?
            .children()
            .next();
        let node = node?;
        let expr = self.expr(&node, loc)?;
        self.known_value(&expr, loc)
    }

    /// Carry out statements, in order.
    fn exec(&mut self, ctx: &mut Ctx, stmts: &[Line], current: &str, depth: usize) {
        let mut i = 0;
        while i < stmts.len() {
            let (line, raw) = (&stmts[i].0, stmts[i].1.as_str());
            let line = *line;
            i += 1;
            let (word, rest) = keyword(raw);
            let loc_id = ctx.id;
            let active = ctx.active();
            if active && word == "xkas" && rest.is_empty() {
                if ctx.id.0 != 0 && !self.asar.xkas {
                    let loc = self.line_loc(ctx.id, line);
                    self.error("E0003", "`;@xkas` can only be in the first file", Some(loc));
                } else if !self.asar.xkas {
                    self.asar.xkas = true;
                    // Labels are far unless they are known to be near.
                    let loc = self.line_loc(ctx.id, line);
                    self.flush(ctx, current);
                    self.stmts.push(Stmt {
                        loc,
                        item: Item::Rom(RomItem::OptimizeBank(0x100)),
                    });
                }
                continue;
            }
            if active && word == "rep" && !rest.starts_with('#') {
                self.flush(ctx, current);
                if let Some(n) = self.asar_eval(ctx.id, line, rest) {
                    // (In xkas mode, `rep 0` is once and `rep -1` is never.)
                    self.asar.repeat_next = Some(if self.asar.xkas && n == 0 {
                        1
                    } else {
                        n.max(0)
                    });
                }
                continue;
            }
            if active && let Some(n) = self.asar.repeat_next.take() {
                for _ in 0..n {
                    self.asar_statement(ctx, raw, line, current, depth);
                }
                continue;
            }
            match word.as_str() {
                "if" | "elseif" | "else" | "endif" => {
                    self.asar_conditional(ctx, &word, rest, line, current);
                    continue;
                }
                "while" | "for" | "macro" | "function" if false => {}
                _ => {}
            }
            if matches!(word.as_str(), "while" | "for" | "macro") {
                let (open, close) = match word.as_str() {
                    "while" => ("while", "endwhile"),
                    "for" => ("for", "endfor"),
                    _ => ("macro", "endmacro"),
                };
                let mut level = 1;
                let mut j = i;
                while j < stmts.len() {
                    let w = keyword(&stmts[j].1).0;
                    // (asar lets an `endif` end a `while`, so an `if` inside counts as a level.)
                    let legacy = open == "while";
                    if w == open || (legacy && w == "if") {
                        level += 1;
                    } else if w == close || (legacy && w == "endif") {
                        level -= 1;
                        if level == 0 {
                            break;
                        }
                    }
                    j += 1;
                }
                if j >= stmts.len() {
                    if active {
                        let loc = self.line_loc(loc_id, line);
                        self.error(
                            "E0003",
                            format!("`{open}` is never closed with `{close}`"),
                            Some(loc),
                        );
                    }
                    return;
                }
                let body = &stmts[i..j];
                i = j + 1;
                if !active {
                    continue;
                }
                match word.as_str() {
                    "macro" => self.asar_define_macro(ctx, rest, body, line, current),
                    "while" => self.asar_while(ctx, rest, body, line, current, depth),
                    _ => self.asar_for(ctx, rest, body, line, current, depth),
                }
                continue;
            }
            if !active {
                continue;
            }
            self.asar_statement(ctx, raw, line, current, depth);
        }
    }

    fn asar_conditional(
        &mut self,
        ctx: &mut Ctx,
        word: &str,
        rest: &str,
        line: usize,
        current: &str,
    ) {
        let loc = self.line_loc(ctx.id, line);
        match word {
            "if" => {
                let parent_active = ctx.active();
                let truth = parent_active && {
                    self.flush(ctx, current);
                    let text = self.expand_defines(rest, 0);
                    self.asar_eval(ctx.id, line, &text).is_some_and(|v| v != 0)
                };
                ctx.conds.open(parent_active, truth);
            }
            "elseif" | "else" => {
                let Some(frame) = ctx.conds.last() else {
                    self.error(
                        "E0003",
                        format!("`{word}` without a matching `if`"),
                        Some(loc),
                    );
                    return;
                };
                let (parent_active, taken) = (frame.parent_active, frame.taken);
                let truth = parent_active && !taken && {
                    if word == "else" {
                        true
                    } else {
                        self.flush(ctx, current);
                        let text = self.expand_defines(rest, 0);
                        self.asar_eval(ctx.id, line, &text).is_some_and(|v| v != 0)
                    }
                };
                ctx.conds.next_branch(|| truth, word == "else");
            }
            _ => {
                if ctx.conds.close().is_none() {
                    self.error("E0003", "`endif` without a matching `if`", Some(loc));
                }
            }
        }
    }

    fn asar_while(
        &mut self,
        ctx: &mut Ctx,
        cond: &str,
        body: &[Line],
        line: usize,
        current: &str,
        depth: usize,
    ) {
        for _ in 0..65536 {
            self.flush(ctx, current);
            let text = self.expand_defines(cond, 0);
            if self.asar_eval(ctx.id, line, &text).is_none_or(|v| v == 0) {
                return;
            }
            self.exec(ctx, body, current, depth + 1);
        }
        let loc = self.line_loc(ctx.id, line);
        self.error(
            "E0005",
            "this `while` ran 65536 times: is it endless?",
            Some(loc),
        );
    }

    /// `for i = 0..5`
    fn asar_for(
        &mut self,
        ctx: &mut Ctx,
        head: &str,
        body: &[Line],
        line: usize,
        current: &str,
        depth: usize,
    ) {
        let loc = self.line_loc(ctx.id, line);
        let text = self.expand_defines(head, 0);
        let parsed = text.split_once('=').and_then(|(name, range)| {
            let (from, to) = range.split_once("..")?;
            Some((
                name.trim().trim_start_matches('!').to_string(),
                from.to_string(),
                to.to_string(),
            ))
        });
        let Some((name, from, to)) = parsed else {
            self.error("E0003", "a `for` looks like `for i = 0..10`", Some(loc));
            return;
        };
        self.flush(ctx, current);
        let (Some(from), Some(to)) = (
            self.asar_eval(ctx.id, line, &from),
            self.asar_eval(ctx.id, line, &to),
        ) else {
            return;
        };
        let before = self.asar.defines.get(&name).cloned();
        for n in from..to {
            self.asar.defines.insert(name.clone(), n.to_string());
            self.exec(ctx, body, current, depth + 1);
        }
        // The loop's variable is the loop's own.
        match before {
            Some(v) => self.asar.defines.insert(name, v),
            None => self.asar.defines.remove(&name),
        };
    }

    /// `macro name(a, b)`
    fn asar_define_macro(
        &mut self,
        ctx: &mut Ctx,
        head: &str,
        body: &[Line],
        line: usize,
        current: &str,
    ) {
        let loc = self.line_loc(ctx.id, line);
        let (name, params) = match head.split_once('(') {
            Some((name, rest)) => (name.trim(), rest.trim_end().trim_end_matches(')')),
            None => (head.trim(), ""),
        };
        if name.is_empty() {
            self.error("E0003", "a `macro` needs a name", Some(loc));
            return;
        }
        let mut params: Vec<String> = Self::split_args(params)
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect();
        let variadic = params.last().is_some_and(|p| p == "...");
        if variadic {
            params.pop();
        }
        self.asar.macros.insert(
            name.to_ascii_lowercase(),
            AsarMacro {
                variadic,
                file: current.to_string(),
                params,
                body: body.iter().map(|(_, s)| s.clone()).collect(),
            },
        );
    }

    /// One statement that is not a block.
    fn asar_statement(
        &mut self,
        ctx: &mut Ctx,
        raw: &str,
        line: usize,
        current: &str,
        depth: usize,
    ) {
        let loc = self.line_loc(ctx.id, line);
        if depth > ASAR_MAX_NESTING {
            self.error(
                "E0005",
                format!("statements are nested more than {ASAR_MAX_NESTING} deep"),
                Some(loc),
            );
            return;
        }
        let varargs = self.resolve_varargs(ctx, raw, line, current);
        let raw = varargs.as_deref().unwrap_or(raw);
        // `!name = text`
        if let Some((name, after)) = define_name(raw) {
            let after = after.trim_start();
            for op in ["#=", "?=", "+=", ":=", "="] {
                if let Some(value) = after.strip_prefix(op) {
                    self.asar_define(ctx, name, op, value.trim(), line, current);
                    return;
                }
            }
        }
        let text = self.expand_defines(raw, 0);
        if text != raw {
            // A define may have made several statements, or a define of its own.
            for part in statements_of(&text) {
                let (word, _) = keyword(&part);
                if matches!(word.as_str(), "if" | "else" | "elseif" | "endif") {
                    let rest = part[word.len()..].trim().to_string();
                    self.asar_conditional(ctx, &word, &rest, line, current);
                } else if ctx.active() {
                    self.asar_statement(ctx, &part, line, current, depth + 1);
                }
            }
            return;
        }
        if let Some(call) = raw.strip_prefix('%') {
            self.asar_call(ctx, call, line, current, depth);
            return;
        }
        let indexed = self.expand_struct_index(raw);
        let raw = indexed.as_deref().unwrap_or(raw);
        if self.asar_struct_line(ctx, raw, line, current) {
            return;
        }
        // `'a' = $01`: what a character stands for in strings and character constants.
        if let Some(rest) = raw.strip_prefix('\'') {
            let mut chars = rest.chars();
            if let (Some(c), Some('\''), after) = (chars.next(), chars.next(), chars.as_str())
                && let Some(value) = after.trim_start().strip_prefix('=')
            {
                self.flush(ctx, current);
                let text = self.expand_defines(value.trim(), 0);
                if let Some(v) = self.asar_eval(ctx.id, line, &text) {
                    self.shared.char_table.insert(c, v);
                }
                return;
            }
        }
        let rewritten = rewrite_free_space(raw);
        let raw = rewritten.as_deref().unwrap_or(raw);
        if raw.contains('\n') {
            for part in raw.split('\n') {
                self.asar_statement(ctx, part, line, current, depth + 1);
            }
            return;
        }
        let (word, rest) = keyword(raw);
        match word.as_str() {
            // Braces are only for the eye.
            _ if raw == "{" || raw == "}" => return,
            "function" => return self.asar_function(rest, loc),
            // Settings and checks that change nothing in the bytes.
            "optimize" | "dpbase" | "bank" => {
                let words: Vec<String> = rest
                    .split_whitespace()
                    .map(str::to_ascii_lowercase)
                    .collect();
                let first = words.first().map(String::as_str).unwrap_or("");
                let second = words.get(1).map(String::as_str).unwrap_or("");
                let item = match (word.as_str(), first, second) {
                    ("optimize", "dp", "none") => Some(Item::Rom(RomItem::OptimizeDp(0))),
                    ("optimize", "dp", "ram") => Some(Item::Rom(RomItem::OptimizeDp(1))),
                    ("optimize", "dp", "always") => Some(Item::Rom(RomItem::OptimizeDp(2))),
                    ("optimize", "address", "default") => {
                        Some(Item::Rom(RomItem::OptimizeAddress(0)))
                    }
                    ("optimize", "address", "ram") => Some(Item::Rom(RomItem::OptimizeAddress(1))),
                    ("optimize", "address", "mirrors") => {
                        Some(Item::Rom(RomItem::OptimizeAddress(2)))
                    }
                    ("bank", "auto", _) => Some(Item::Rom(RomItem::OptimizeBank(-1))),
                    ("bank", "noassume", _) => Some(Item::Rom(RomItem::OptimizeBank(0x100))),
                    ("bank", _, _) | ("dpbase", _, _) => {
                        self.flush(ctx, current);
                        self.asar_eval(ctx.id, line, rest).map(|v| {
                            if word == "bank" {
                                Item::Rom(RomItem::OptimizeBank(v))
                            } else {
                                Item::Rom(RomItem::DpBase(v))
                            }
                        })
                    }
                    _ => None,
                };
                if let Some(item) = item {
                    self.flush(ctx, current);
                    self.stmts.push(Stmt { loc, item });
                }
                return;
            }
            "arch" => {
                let name = rest.trim();
                let Some(arch) = crate::arch::Arch::parse(name) else {
                    self.error(
                        "E0003",
                        format!("`arch {name}`: the CPUs are 65816, spc700 and superfx"),
                        Some(loc),
                    );
                    return;
                };
                // What came before is read as the old CPU's.
                self.flush(ctx, current);
                if !self.asar.spc_blocks.is_empty() {
                    self.error(
                        "E0003",
                        "`arch` cannot be changed inside an spcblock",
                        Some(loc),
                    );
                    return;
                }
                self.asar_spc_leave_inline();
                self.set_arch(arch);
                if name.eq_ignore_ascii_case("spc700-inline") {
                    self.asar.spc_inline = Some(SpcInline {
                        open: None,
                        startpos: Expr::Num {
                            value: 0,
                            digits: None,
                        },
                        loc,
                    });
                }
                if name.eq_ignore_ascii_case("spc700-raw") {
                    // The deprecated form: code that goes into the file as it is.
                    self.asar_statement(ctx, "norom", line, current, depth + 1);
                }
                return;
            }
            "org" | "freespace" | "freecode" | "freedata" | "namespace" | "pushns" | "pullns"
            | "lorom" | "hirom" | "exlorom" | "exhirom" | "sa1rom" | "fullsa1rom" | "sfxrom"
            | "norom"
                if !self.asar.spc_blocks.is_empty() =>
            {
                self.error(
                    "E0003",
                    format!("`{word}` cannot be used while an spcblock is open"),
                    Some(loc),
                );
                return;
            }
            "spcblock" => {
                self.flush(ctx, current);
                return self.asar_spcblock(rest, loc);
            }
            "endspcblock" => {
                self.flush(ctx, current);
                return self.asar_endspcblock(rest, loc);
            }
            "org" | "startpos" | "skip" | "base" if self.asar.spc_inline.is_some() => {
                self.flush(ctx, current);
                return self.asar_spc_inline_word(&word, rest, loc);
            }
            "table" if !rest.starts_with([':', '=']) && !rest.is_empty() => {
                self.flush(ctx, current);
                self.asar_table(ctx, rest, loc);
                return;
            }
            "reset" => {
                self.flush(ctx, current);
                let which = match rest.trim().to_ascii_lowercase().as_str() {
                    "bytes" => false,
                    "freespaceuse" => true,
                    _ => {
                        self.error(
                            "E0003",
                            "unknown variable (`reset` takes `bytes` or `freespaceuse`)",
                            Some(loc),
                        );
                        return;
                    }
                };
                self.stmts.push(Stmt {
                    loc,
                    item: Item::Rom(RomItem::ResetCounter(which)),
                });
                return;
            }
            "math" => {
                // Takes effect for what follows, so what came before is lowered first.
                self.flush(ctx, current);
                let words: Vec<String> = rest
                    .split_whitespace()
                    .map(str::to_ascii_lowercase)
                    .collect();
                let on = match words.get(1).map(String::as_str) {
                    Some("on") => true,
                    Some("off") => false,
                    _ => {
                        self.error(
                            "E0003",
                            "`math` takes `on` or `off` after `pri` or `round`",
                            Some(loc),
                        );
                        return;
                    }
                };
                match words.first().map(String::as_str) {
                    Some("pri") if words.len() == 2 => self.shared.math_pri = on,
                    Some("round") if words.len() == 2 => self.shared.math_round = on,
                    _ => self.error(
                        "E0003",
                        "`math` takes `pri` or `round`, then `on` or `off`",
                        Some(loc),
                    ),
                }
                return;
            }
            // Headers are found by the file itself; asar only notes that this is not needed.
            "header" if rest.is_empty() => return,
            "warnpc" => {
                // `warnpc x` is `assert pc() <= x`, as asar's own notice says.
                self.flush(ctx, current);
                let text = format!("assert pc() <= {rest}");
                return self.asar_statement(ctx, &text, line, current, depth + 1);
            }
            "includefrom" => {
                // Only says which file is the main one; the file is read on its own as well.
                return;
            }
            "autoclear" => {
                let text = format!("autoclean {rest}");
                return self.asar_statement(ctx, &text, line, current, depth + 1);
            }
            "warnings" | "check" | "asar" | "warn" | "print" | "includeonce" | "pushtable"
            | "pulltable" | "cleartable" => {
                if matches!(word.as_str(), "pushtable" | "pulltable" | "cleartable") {
                    self.flush(ctx, current); // what came before used the old table
                }
                match word.as_str() {
                    "pushtable" => self.shared.table_stack.push(self.shared.char_table.clone()),
                    "pulltable" => {
                        if let Some(table) = self.shared.table_stack.pop() {
                            self.shared.char_table = table;
                        }
                    }
                    "cleartable" => self.shared.char_table.clear(),
                    _ => {}
                }
                let words: Vec<String> = rest
                    .split_whitespace()
                    .map(str::to_ascii_lowercase)
                    .collect();
                if word == "asar" {
                    // `asar 1.90` (or 1.9.0) and later: priority math, no rounding in between.
                    let mut parts = rest.trim().split('.');
                    let major = parts.next().and_then(|p| p.parse::<u32>().ok());
                    let (second, third) = (parts.next(), parts.next());
                    let new = match (second, third) {
                        (Some(m), None) => m.parse::<u32>().is_ok_and(|n| n >= 90),
                        (Some(m), Some(_)) => m.parse::<u32>().is_ok_and(|n| n >= 9),
                        _ => false,
                    };
                    if major == Some(1) && new {
                        self.flush(ctx, current);
                        self.shared.default_math_pri = true;
                        self.shared.default_math_round_off = true;
                    }
                } else if word == "warnings" {
                    self.asar_warnings(&words, ctx, current, loc);
                } else if matches!(word.as_str(), "warn" | "print") {
                    self.flush(ctx, current);
                    if let Some(pieces) = self.message_pieces(rest, loc) {
                        self.stmts.push(Stmt {
                            loc,
                            item: Item::Message {
                                warn: word == "warn",
                                pieces,
                            },
                        });
                    }
                } else if word == "check" && words.first().is_some_and(|w| w == "bankcross") {
                    let check = match words.get(1).map(String::as_str) {
                        Some("off") => Some(None),
                        Some("on" | "full") => Some(Some(false)),
                        Some("half") => Some(Some(true)),
                        _ => None,
                    };
                    if let Some(check) = check {
                        self.flush(ctx, current);
                        self.stmts.push(Stmt {
                            loc,
                            item: Item::Rom(RomItem::BankCheck(check)),
                        });
                    }
                }
                if word == "includeonce" {
                    self.once.insert(normalize_path(&ctx.name));
                }
                return;
            }
            "incbin" | "incsrc" if self.asar.xkas && !rest.starts_with('"') => {
                let path = rest.replace('\\', "/");
                let path = path.trim_start_matches("./");
                let quoted = format!("{word} \"{path}\"");
                return self.asar_statement(ctx, &quoted, line, current, depth + 1);
            }
            "undef" => {
                self.flush(ctx, current);
                let name = rest.trim().trim_matches('"').trim_start_matches('!');
                self.asar.defines.remove(name);
                return;
            }
            "org" | "base" if !rest.eq_ignore_ascii_case("off") => {
                self.flush(ctx, current);
                if let Some(v) = self.asar_eval(ctx.id, line, rest) {
                    self.asar.struct_pos = v;
                }
            }
            "incbin" if rest.contains("->") => {
                // `incbin "file" -> label`: the file goes in free space of its own.
                let Some((file, label)) = rest.split_once("->") else {
                    return;
                };
                let file = file.trim().trim_matches('"').to_string();
                self.flush(ctx, current);
                let bytes = match self.loader.load(&file, Some(current)) {
                    Ok(loaded) => loaded.bytes,
                    Err(e) => {
                        self.error("E0004", e.to_string(), Some(loc));
                        return;
                    }
                };
                let name = self.asar_define_label(label.trim(), false, false);
                self.known.insert(name.clone());
                for item in [
                    Item::Rom(RomItem::PushPc),
                    Item::Rom(RomItem::FreeSpace {
                        code: false,
                        align: false,
                        banks: false,
                    }),
                    Item::Label(name),
                    Item::Bytes(bytes),
                    Item::Rom(RomItem::PullPc),
                ] {
                    self.stmts.push(Stmt { loc, item });
                }
                return;
            }
            "incbin" if rest.contains("..") => {
                // `incbin "file":from..to`
                let range = rest.rsplit_once(':').and_then(|(file, range)| {
                    let (from, to) = range.split_once("..")?;
                    Some((
                        file.trim().to_string(),
                        from.trim().to_string(),
                        to.trim().to_string(),
                    ))
                });
                if let Some((file, from, to)) = range {
                    self.flush(ctx, current);
                    let (from, to) = (
                        self.asar_eval(ctx.id, line, &from),
                        self.asar_eval(ctx.id, line, &to),
                    );
                    if let (Some(from), Some(to)) = (from, to) {
                        let text = format!("incbin {file}, {from}, {}", to - from);
                        self.emit_plain(ctx, line, &text);
                    }
                    return;
                }
            }
            _ => {}
        }
        self.emit_plain(ctx, line, raw);
    }

    fn asar_define(
        &mut self,
        ctx: &mut Ctx,
        name: &str,
        op: &str,
        value: &str,
        line: usize,
        current: &str,
    ) {
        if matches!(name, "assembler" | "assembler_ver") {
            let loc = self.line_loc(ctx.id, line);
            self.error(
                "E0010",
                format!("`!{name}` is built in and cannot be redefined"),
                Some(loc),
            );
            return;
        }
        self.flush(ctx, current); // `defined()` in what came before
        let quoted = value.trim();
        if quoted.len() >= 2
            && quoted.starts_with('"')
            && quoted.ends_with('"')
            && quoted[1..quoted.len() - 1]
                .replace("\\\"", "")
                .contains('"')
        {
            let loc = self.line_loc(ctx.id, line);
            self.error("E0003", "the quotes in this value do not match", Some(loc));
            return;
        }
        let verbatim = |v: &str| {
            let v = v.trim();
            if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
                v[1..v.len() - 1].to_string()
            } else {
                v.to_string()
            }
        };
        match op {
            "=" | ":=" => {
                let text = if op == ":=" {
                    self.expand_defines(value, 0)
                } else {
                    verbatim(value)
                };
                self.asar.defines.insert(name.to_string(), text);
            }
            "?=" => {
                self.asar
                    .defines
                    .entry(name.to_string())
                    .or_insert_with(|| verbatim(value));
            }
            "+=" => {
                let more = self.expand_defines(&verbatim(value), 0);
                self.asar
                    .defines
                    .entry(name.to_string())
                    .or_default()
                    .push_str(&more);
            }
            _ => {
                // `#=`: the value of an expression, now.
                self.flush(ctx, current);
                let text = self.expand_defines(value, 0);
                if let Some(f) = self.float_math_text(&text) {
                    self.asar.defines.insert(name.to_string(), f.to_string());
                } else if let Some(n) = self.asar_eval(ctx.id, line, &text) {
                    self.asar.defines.insert(name.to_string(), n.to_string());
                }
            }
        }
    }

    /// `function name(a, b) = expression`
    fn asar_function(&mut self, rest: &str, loc: Loc) {
        let Some((head, body)) = rest.split_once('=') else {
            self.error(
                "E0003",
                "a `function` looks like `function f(a, b) = a + b`",
                Some(loc),
            );
            return;
        };
        let Some((name, params)) = head.split_once('(') else {
            self.error(
                "E0003",
                "a `function` needs parentheses after its name",
                Some(loc),
            );
            return;
        };
        let params: Vec<String> = Self::split_args(params.trim_end().trim_end_matches(')'))
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect();
        self.asar.functions.insert(
            name.trim().to_ascii_lowercase(),
            (params, body.trim().to_string()),
        );
    }

    /// `%name(args)`
    fn asar_call(&mut self, ctx: &mut Ctx, call: &str, line: usize, current: &str, depth: usize) {
        self.flush(ctx, current); // an included file may define it
        let loc = self.line_loc(ctx.id, line);
        let (name, args) = match call.split_once('(') {
            Some((name, rest)) => (name.trim(), rest.trim_end().trim_end_matches(')')),
            None => (call.trim(), ""),
        };
        let Some(def) = self.asar.macros.get(&name.to_ascii_lowercase()).cloned() else {
            self.error("E0002", format!("unknown macro `{name}`"), Some(loc));
            return;
        };
        let mut args: Vec<String> = Self::split_args(args)
            .into_iter()
            .map(|a| {
                if a.len() >= 2 && a.starts_with('"') && a.ends_with('"') {
                    a[1..a.len() - 1].replace("\"\"", "\"")
                } else {
                    a
                }
            })
            .collect();
        if args.len() == 1 && args[0].is_empty() {
            args.clear();
        }
        let fixed = def.params.len();
        if args.len() < fixed || (args.len() > fixed && !def.variadic) {
            self.error(
                "E0003",
                format!(
                    "macro `{name}` takes {}{} argument(s), not {}",
                    if def.variadic { "at least " } else { "" },
                    fixed,
                    args.len()
                ),
                Some(loc),
            );
            return;
        }
        self.flush(ctx, current);
        let rest: Vec<String> = args.split_off(fixed);
        let mut body: Vec<Line> = Vec::new();
        self.asar.macro_calls += 1;
        let mut labels = MacroLabels::new(self.asar.macro_calls);
        let saved_sublabels = self.asar.sublabels.clone();
        for stmt in &def.body {
            let stmt = labels.rewrite(stmt);
            let text = self.macro_text(&stmt, &def.params, &args, &rest);
            body.extend(statements_of(&text).into_iter().map(|s| (line, s)));
        }
        self.macro_rest.push(rest);
        let file = def.file.clone();
        if file != current {
            // Its file names are relative to its own file.
            self.flush(ctx, current);
            self.exec(ctx, &body, &file, depth + 1);
            self.flush(ctx, &file);
        } else {
            self.exec(ctx, &body, &file, depth + 1);
        }
        self.flush(ctx, &file); // its labels are made before the `.sub` context is put back
        self.macro_rest.pop();
        self.asar.sublabels = saved_sublabels;
    }

    /// `<...[n]>` and `<!define>` in a macro's line, when the line is run (the defines and the
    /// index may change while the macro does).
    fn resolve_varargs(
        &mut self,
        ctx: &mut Ctx,
        text: &str,
        line: usize,
        current: &str,
    ) -> Option<String> {
        if !text.contains('<') || self.macro_rest.is_empty() {
            return None;
        }
        let mut out = String::new();
        let mut at = 0;
        let mut changed = false;
        while let Some(open) = text[at..].find("<...[").map(|i| i + at) {
            let Some(close) = text[open..].find("]>").map(|i| i + open) else {
                break;
            };
            self.flush(ctx, current);
            let index = self.expand_defines(&text[open + 5..close], 0);
            let value = self
                .asar_eval(ctx.id, line, &index)
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| self.macro_rest.last().and_then(|r| r.get(i).cloned()));
            out.push_str(&text[at..open]);
            match value {
                Some(v) => {
                    out.push_str(&v);
                    changed = true;
                }
                None => out.push_str(&text[open..close + 2]),
            }
            at = close + 2;
        }
        out.push_str(&text[at..]);
        // The old spelling of a define in a macro: `<!name>`.
        let mut result = String::new();
        let mut rest = out.as_str();
        while let Some(open) = rest.find("<!") {
            let Some(close) = rest[open..].find('>').map(|i| i + open) else {
                break;
            };
            result.push_str(&rest[..open]);
            let index = self.expand_defines(&rest[open + 1..close], 0);
            self.flush(ctx, current);
            let value = self
                .asar_eval(ctx.id, line, &index)
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| self.macro_rest.last().and_then(|r| r.get(i).cloned()));
            result.push_str(&value.unwrap_or(index));
            rest = &rest[close + 1..];
            changed = true;
        }
        result.push_str(rest);
        changed.then_some(result)
    }

    /// A macro's line with the arguments in: `<name>`, `<...>`, `<...[n]>`, and `sizeof(...)`.
    fn macro_text(
        &mut self,
        stmt: &str,
        params: &[String],
        args: &[String],
        rest: &[String],
    ) -> String {
        let text = stmt.replace("sizeof(...)", &rest.len().to_string());
        let mut out = String::new();
        let mut at = 0;
        while let Some(open) = text[at..].find('<').map(|i| i + at) {
            out.push_str(&text[at..open]);
            let Some(close) = text[open..].find('>').map(|i| i + open) else {
                at = open;
                break;
            };
            let inner = text[open + 1..close].trim();
            let value = if let Some(p) = params.iter().position(|p| p == inner) {
                Some(args[p].clone())
            } else if inner == "..." {
                Some(rest.join(","))
            } else {
                None
            };
            match value {
                Some(v) => {
                    out.push_str(&v);
                    at = close + 1;
                }
                None => {
                    out.push('<');
                    at = open + 1;
                }
            }
        }
        out.push_str(&text[at..]);
        out
    }

    /// A user function's value: its text with the arguments in place of the parameters.
    pub(super) fn asar_function_text(&self, name: &str, args: &[String]) -> Option<String> {
        let (params, body) = self.asar.functions.get(name)?;
        if params.len() != args.len() {
            return None;
        }
        let mut out = String::new();
        let mut word = String::new();
        let flush = |word: &mut String, out: &mut String| {
            match params.iter().position(|p| p == word) {
                Some(i) if args[i].trim_start().starts_with('"') => out.push_str(&args[i]),
                Some(i) => {
                    out.push('(');
                    out.push_str(&args[i]);
                    out.push(')');
                }
                None => out.push_str(word),
            }
            word.clear();
        };
        for c in body.chars() {
            if c.is_ascii_alphanumeric() || c == '_' {
                word.push(c);
            } else {
                flush(&mut word, &mut out);
                out.push(c);
            }
        }
        flush(&mut word, &mut out);
        Some(out)
    }
}

/// The SPC700 blocks of asar: `spcblock` writes a length and an address, then code that runs at
/// that address; it is `base` to the assembler, with the length found from two labels.
impl Lowerer<'_> {
    fn spc_push(&mut self, loc: Loc, item: Item) {
        self.stmts.push(Stmt { loc, item });
    }

    /// Open a block that runs at `dest`: its length (found at the end), its address, and the code.
    /// The label that marks the end.
    fn spc_open(&mut self, dest: Expr, loc: Loc) -> String {
        self.asar.spc_count += 1;
        let start = format!("\u{4}spc{}s", self.asar.spc_count);
        let end = format!("\u{4}spc{}e", self.asar.spc_count);
        let length = Expr::Binary(
            crate::expr::BinOp::Sub,
            Box::new(Expr::Name(end.clone())),
            Box::new(Expr::Name(start.clone())),
        );
        self.known.insert(start.clone());
        self.known.insert(end.clone());
        let word = |e| Item::Data {
            width: 2,
            items: vec![DataItem::Value(e)],
        };
        self.spc_push(loc, word(length));
        self.spc_push(loc, word(dest.clone()));
        self.spc_push(loc, Item::Rom(RomItem::Base(dest)));
        self.spc_push(loc, Item::Label(start));
        end
    }

    /// Close a block: its end is here.
    fn spc_close(&mut self, end: String, loc: Loc) {
        self.spc_push(loc, Item::Label(end));
        self.spc_push(loc, Item::Rom(RomItem::BaseOff));
    }

    /// `warnings push|pull|disable Wname|enable Wname`.
    /// `table "file"[,ltr|rtl]`: replace the character table with the one in a file. A left-to-right
    /// file has lines `c=41`, a right-to-left one `41=c` (the value is hex, with no prefix). A
    /// character the file does not mention keeps its ASCII value.
    fn asar_table(&mut self, ctx: &Ctx, rest: &str, loc: Loc) {
        let (name, order) = match rest.rsplit_once(',') {
            Some((n, o)) if matches!(o.trim().to_ascii_lowercase().as_str(), "ltr" | "rtl") => {
                (n, o.trim().to_ascii_lowercase())
            }
            _ => (rest, "ltr".to_string()),
        };
        let name = name.trim().trim_matches('"');
        let Ok(loaded) = self.loader.load(name, Some(&ctx.name)) else {
            self.error(
                "E0003",
                format!("cannot read the table file `{name}`"),
                Some(loc),
            );
            return;
        };
        let text = String::from_utf8_lossy(&loaded.bytes).into_owned();
        let mut table = HashMap::new();
        for line in text.lines() {
            let line = line.trim_end_matches('\r');
            if line.trim().is_empty() {
                continue;
            }
            let (hex, ch) = if order == "rtl" {
                match line.split_once('=') {
                    Some((h, c)) => (h.trim(), c.chars().next()),
                    None => ("", None),
                }
            } else {
                let mut cs = line.chars();
                let c = cs.next();
                match (c, cs.as_str().strip_prefix('=')) {
                    (Some(c), Some(h)) => (h.trim(), Some(c)),
                    _ => ("", None),
                }
            };
            match (ch, i64::from_str_radix(hex, 16)) {
                (Some(c), Ok(v)) => {
                    table.insert(c, v);
                }
                _ => {
                    self.error(
                        "E0003",
                        format!("bad line in the table file: `{line}`"),
                        Some(loc),
                    );
                    return;
                }
            }
        }
        self.shared.char_table = table;
    }

    fn asar_warnings(&mut self, words: &[String], ctx: &mut Ctx, current: &str, loc: Loc) {
        let name = |w: Option<&String>| {
            let w = w.map(String::as_str).unwrap_or_default();
            match w {
                "w0100" => "wwarn_command".to_string(),
                "w0101" => "wvalue_cut".to_string(),
                "w0001" => "wwidth_mismatch".to_string(),
                other => other.to_string(),
            }
        };
        match words.first().map(String::as_str) {
            Some("push") => self.warn_stack.push(self.warn_off.clone()),
            Some("pull") => match self.warn_stack.pop() {
                Some(off) => self.warn_off = off,
                None => self.error(
                    "E0003",
                    "`warnings pull` without a `warnings push`",
                    Some(loc),
                ),
            },
            Some("disable") => {
                let n = name(words.get(1));
                if !self.warn_off.contains(&n) {
                    self.warn_off.push(n);
                }
            }
            Some("enable") => {
                let n = name(words.get(1));
                self.warn_off.retain(|w| *w != n);
            }
            _ => return,
        }
        self.flush(ctx, current);
        self.stmts.push(Stmt {
            loc,
            item: Item::Warnings(self.warn_off.clone()),
        });
    }

    /// The arguments of `print` or `warn`: strings, and numbers (`hex(x)`, `hex(x,4)`, `dec(x)`,
    /// `bin(x)`, `double(x[,places])`, or an expression, which is written in decimal).
    fn message_pieces(&mut self, rest: &str, loc: Loc) -> Option<Vec<MessagePiece>> {
        let mut pieces = Vec::new();
        for arg in Self::split_args(rest) {
            if arg.is_empty() {
                continue;
            }
            if let Some(text) = arg.strip_prefix('"').and_then(|a| a.strip_suffix('"')) {
                pieces.push(MessagePiece::Text(text.replace("\\\"", "\"")));
                continue;
            }
            let lower = arg.to_ascii_lowercase();
            if matches!(lower.as_str(), "bytes" | "freespaceuse") {
                pieces.push(MessagePiece::Counter(lower == "freespaceuse"));
                continue;
            }
            let call = ["hex", "dec", "bin", "double"].iter().find_map(|f| {
                let inner = lower.strip_prefix(f)?.trim_start().strip_prefix('(')?;
                let inner = inner.strip_suffix(')')?;
                Some((
                    *f,
                    arg[arg.len() - inner.len() - 1..arg.len() - 1].to_string(),
                ))
            });
            let (radix, inner) = match call {
                Some(("hex", inner)) => (16, inner),
                Some(("bin", inner)) => (2, inner),
                Some(("double", inner)) => (0, inner),
                Some((_, inner)) => (10, inner),
                None => (10, arg.clone()),
            };
            let parts = Self::split_args(&inner);
            let digits = match parts.get(1) {
                Some(d) => d.trim().parse::<usize>().ok()?,
                None if radix == 0 => 5, // `double`: five places unless told
                None => 0,
            };
            if radix == 0
                && let Ok(float) = parts.first()?.trim().parse::<f64>()
            {
                pieces.push(MessagePiece::Text(format!("{float:.digits$}")));
                continue;
            }
            let expr = self.expr_text(parts.first()?, loc)?;
            pieces.push(MessagePiece::Number(expr, radix, digits));
        }
        Some(pieces)
    }

    /// `spcblock address [nspc]`. (`spcblock address custom macro` is checked as asar checks it, and
    /// refused as asar refuses it: asar itself has not built custom blocks yet.)
    fn asar_spcblock(&mut self, rest: &str, loc: Loc) {
        let words: Vec<&str> = rest.split_whitespace().collect();
        let (address, kind, macro_name) = match words.as_slice() {
            [address] => (*address, None, None),
            [address, kind] => (*address, Some(*kind), None),
            [address, kind, name] => (*address, Some(*kind), Some(*name)),
            [] => {
                self.error("E0003", "too few arguments to `spcblock`", Some(loc));
                return;
            }
            _ => {
                self.error("E0003", "too many arguments to `spcblock`", Some(loc));
                return;
            }
        };
        let custom = kind.is_some_and(|k| k.eq_ignore_ascii_case("custom"));
        let problem = match (kind, macro_name) {
            (Some(k), None) if k.eq_ignore_ascii_case("nspc") => None,
            (Some(_), None) if custom => {
                Some("a custom `spcblock` must name a macro: `spcblock address custom macro`")
            }
            (Some(_), None) => Some("unknown `spcblock` type (the types are `nspc` and `custom`)"),
            (_, Some(_)) if !custom => {
                Some("only the `custom` type of `spcblock` takes a fourth argument")
            }
            (_, Some(name)) => match self.asar.macros.get(&name.to_ascii_lowercase()) {
                None => Some("the macro named for a custom `spcblock` does not exist"),
                Some(m) if !m.variadic => Some(
                    "a custom `spcblock` macro must be variadic (end its arguments with `...`)",
                ),
                Some(m) if m.params.len() != 3 => {
                    Some("a custom `spcblock` macro must have three fixed arguments")
                }
                Some(_) => Some(
                    "custom `spcblock` types are not supported (asar does not support them either)",
                ),
            },
            (None, None) => None,
        };
        if let Some(problem) = problem {
            self.error("E0003", problem, Some(loc));
            return;
        }
        let Some(dest) = self.expr_text(address, loc) else {
            return;
        };
        let end = self.spc_open(dest, loc);
        // Labels in the block are in a namespace of their own (asar: `:SPCBLOCK:_` before the
        // namespace there was): they do not clash with the program's, and the program does not see
        // them. Names that are not found in it are looked for outside, as in any namespace.
        let outer = (self.asar.ns_list.clone(), self.asar.ns_nested);
        let inner = format!(":SPCBLOCK:_{}", self.asar_prefix());
        self.asar.ns_list = vec![inner.strip_suffix('_').unwrap_or(&inner).to_string()];
        self.asar.ns_nested = false;
        self.asar.spc_blocks.push((self.arch, end, loc, outer));
        self.set_arch(Arch::Spc700);
    }

    /// `endspcblock [execute address]`
    fn asar_endspcblock(&mut self, rest: &str, loc: Loc) {
        let Some((back, end, _, outer)) = self.asar.spc_blocks.pop() else {
            self.error("E0003", "`endspcblock` without an `spcblock`", Some(loc));
            return;
        };
        self.spc_close(end, loc);
        let words: Vec<&str> = rest.split_whitespace().collect();
        // The address to execute is read inside the block, where its labels are visible.
        let execute = match words.as_slice() {
            [] => Some(None),
            ["execute", address] => self.expr_text(address, loc).map(Some),
            _ => {
                self.error(
                    "E0003",
                    "`endspcblock` is `endspcblock` or `endspcblock execute address`",
                    Some(loc),
                );
                Some(None)
            }
        };
        (self.asar.ns_list, self.asar.ns_nested) = outer;
        self.set_arch(back);
        if let Some(Some(address)) = execute {
            // The end of the data: a zero length, then where to start.
            let word = |e| Item::Data {
                width: 2,
                items: vec![DataItem::Value(e)],
            };
            let zero = Expr::Num {
                value: 0,
                digits: None,
            };
            self.spc_push(loc, word(zero));
            self.spc_push(loc, word(address));
        }
    }

    /// Inside `arch spc700-inline`: `org` starts a block, `startpos` is where the data ends up
    /// starting.
    fn asar_spc_inline_word(&mut self, word: &str, rest: &str, loc: Loc) {
        match word {
            "org" => {
                let Some(dest) = self.expr_text(rest, loc) else {
                    return;
                };
                if let Some(inline) = &mut self.asar.spc_inline
                    && let Some(end) = inline.open.take()
                {
                    self.spc_close(end, loc);
                }
                let end = self.spc_open(dest, loc);
                if let Some(inline) = &mut self.asar.spc_inline {
                    inline.open = Some(end);
                    inline.loc = loc;
                }
            }
            "startpos" => {
                if let Some(expr) = self.expr_text(rest, loc)
                    && let Some(inline) = &mut self.asar.spc_inline
                {
                    inline.startpos = expr;
                }
            }
            _ => self.error(
                "E0003",
                format!("`{word}` cannot be used in `arch spc700-inline`"),
                Some(loc),
            ),
        }
    }

    /// Leaving `arch spc700-inline`: the block ends, and a zero length and the start position
    /// follow.
    fn asar_spc_leave_inline(&mut self) {
        let Some(inline) = self.asar.spc_inline.take() else {
            return;
        };
        let loc = inline.loc;
        if let Some(end) = inline.open {
            self.spc_close(end, loc);
        }
        let word = |e| Item::Data {
            width: 2,
            items: vec![DataItem::Value(e)],
        };
        let zero = Expr::Num {
            value: 0,
            digits: None,
        };
        self.spc_push(loc, word(zero));
        self.spc_push(loc, word(inline.startpos));
    }

    /// At the end of the program: an inline block is finished, and an `spcblock` still open is a
    /// mistake.
    pub(super) fn asar_spc_finish(&mut self) {
        self.asar_spc_leave_inline();
        if let Some(&(_, _, loc, _)) = self.asar.spc_blocks.last() {
            self.error("E0003", "`spcblock` without an `endspcblock`", Some(loc));
        }
    }
}

impl Lowerer<'_> {
    /// Where a `struct` that has been opened and not closed was opened.
    pub(super) fn asar_open_struct(&self) -> Option<Loc> {
        self.asar.cur_struct.as_ref().map(|s| s.opened)
    }

    /// The memory map as far as reading has got.
    pub(super) fn rom_mapper(&self) -> crate::rom::Mapper {
        self.asar.mapper
    }

    /// `(size, size with extensions)` of the struct `key`.
    pub(super) fn asar_struct_sizes(&self, key: &str) -> Option<(i64, i64)> {
        self.asar
            .structs
            .get(key)
            .map(|&(_, size, object)| (size, object))
    }

    /// The ROM-patching directives (asar's; native syntax has them with `--rom-directives`): namespaces, the `fill` and `pad` patterns, and the
    /// memory map. (`node` and `args` are the directive's syntax; `name` is its canonical spelling.)
    pub(super) fn rom_directive(
        &mut self,
        name: &str,
        node: &SyntaxNode,
        args: &[SyntaxNode],
        loc: Loc,
    ) -> Option<Item> {
        match name {
            ".pushns" => {
                let saved = (std::mem::take(&mut self.asar.ns_list), self.asar.ns_nested);
                self.asar.ns_saved.push(saved);
                self.asar.ns_nested = false;
                None
            }
            ".pullns" => {
                match self.asar.ns_saved.pop() {
                    Some((list, nested)) => {
                        (self.asar.ns_list, self.asar.ns_nested) = (list, nested)
                    }
                    None => self.error("E0003", "`pullns` without a `pushns`", Some(loc)),
                }
                None
            }
            ".namespace" => {
                let words: Vec<String> = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .filter(|t| !t.kind().is_trivia() && t.kind() != SyntaxKind::Newline)
                    .skip(1)
                    .map(|t| t.text().trim_matches('"').to_string())
                    .collect();
                match words.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                    [] => {
                        self.error(
                            "E0003",
                            "a `namespace` is `namespace name`, `namespace off` or `namespace nested on|off`",
                            Some(loc),
                        );
                    }
                    ["off"] => {
                        if self.asar.ns_nested {
                            self.asar.ns_list.pop();
                        } else {
                            self.asar.ns_list.clear();
                        }
                    }
                    ["nested", flag] => self.asar.ns_nested = flag.eq_ignore_ascii_case("on"),
                    [name] => {
                        if !self.asar.ns_nested {
                            self.asar.ns_list.clear();
                        }
                        self.asar.ns_list.push((*name).to_string());
                    }
                    _ => self.error("E0003", "a `namespace` is `namespace name`, `namespace off` or `namespace nested on|off`", Some(loc)),
                }
                None
            }
            ".fillbyte" | ".fillword" | ".filllong" | ".filldword" | ".padbyte" | ".padword"
            | ".padlong" | ".paddword" => {
                let value = self.expr(&args[0], loc)?;
                let value = self.known_value(&value, loc)?;
                let width = match name.trim_start_matches(".fill").trim_start_matches(".pad") {
                    "byte" => 1,
                    "word" => 2,
                    "long" => 3,
                    _ => 4,
                };
                let bytes: Vec<u8> = (0..width).map(|i| (value >> (8 * i)) as u8).collect();
                if name.starts_with(".fill") {
                    self.asar.fill_pattern = bytes;
                } else {
                    self.asar.pad_pattern = bytes;
                }
                None
            }
            ".fill" => {
                let count = self.expr(&args[0], loc)?;
                let count = self.known_value(&count, loc)?;
                let pattern = self.asar.fill_pattern.clone();
                let bytes = (0..count.max(0) as usize)
                    .map(|i| pattern[i % pattern.len()])
                    .collect();
                Some(Item::Bytes(bytes))
            }
            ".pad" => {
                let target = self.expr(&args[0], loc)?;
                Some(Item::Rom(RomItem::Pad(
                    target,
                    self.asar.pad_pattern.clone(),
                )))
            }
            ".sa1rom" if !args.is_empty() => {
                let mut banks = [0u8, 1, 2, 3];
                for (slot, arg) in banks.iter_mut().zip(args) {
                    let e = self.expr(arg, loc)?;
                    *slot = u8::try_from(self.known_value(&e, loc)?).unwrap_or(0);
                }
                self.asar.mapper = crate::rom::Mapper::Sa1Rom(banks);
                Some(Item::Rom(RomItem::Mapper(self.asar.mapper)))
            }
            ".lorom" | ".hirom" | ".exlorom" | ".exhirom" | ".sa1rom" | ".sfxrom" | ".norom" => {
                crate::rom::Mapper::from_directive(&name[1..])
                    .inspect(|m| self.asar.mapper = *m)
                    .map(|m| Item::Rom(RomItem::Mapper(m)))
            }
            ".fullsa1rom" => {
                self.asar.mapper = crate::rom::Mapper::BigSa1Rom;
                Some(Item::Rom(RomItem::Mapper(self.asar.mapper)))
            }
            _ => None,
        }
    }
}

impl Lowerer<'_> {
    /// A label definition as asar names it (namespaces, `.sub` labels, `global`).
    pub(super) fn asar_label(&mut self, node: &SyntaxNode) -> Option<Item> {
        let words: Vec<String> = node
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| matches!(t.kind(), SyntaxKind::Ident | SyntaxKind::DotIdent))
            .map(|t| t.text().to_string())
            .collect();
        let global = words.len() > 1 && words[0].eq_ignore_ascii_case("global");
        let plain = node
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .any(|t| t.kind() == SyntaxKind::Hash);
        let name = self.asar_define_label(words.last()?, global, plain);
        self.known.insert(name.clone());
        Some(Item::Label(name))
    }

    /// What asar defines for every program, and the `-D name=text` defines.
    pub(super) fn asar_begin(&mut self) {
        self.asar.defines.insert("assembler".into(), "asar".into());
        self.asar
            .defines
            .insert("assembler_ver".into(), "10901".into());
        for (name, value) in self.cache.text_defines.clone() {
            self.asar.defines.insert(name, value);
        }
    }

    /// The end of the program: SPC blocks are closed, and a `struct` must have been.
    pub(super) fn asar_finish(&mut self) {
        self.asar_spc_finish();
        if let Some(opened) = self.asar_open_struct() {
            self.error(
                "E0003",
                "a `struct` is never closed with `endstruct`",
                Some(opened),
            );
        }
    }
}

impl Lowerer<'_> {
    /// Is `name` one of the `!defines`?
    pub(super) fn asar_text_defined(&self, name: &str) -> bool {
        self.asar
            .defines
            .contains_key(name.trim().trim_start_matches('!'))
    }

    /// asar's pseudo-opcodes: `brk`, `cop` and `wdm` with no operand have the signature byte 0, and
    /// `inx #3` is three `inx` (`asl #2` and the rest of them likewise).
    pub(super) fn asar_pseudo_opcode(
        &mut self,
        mnemonic: Mnemonic,
        mode: Option<Mode>,
        suffix: Option<Force>,
        operand: Operand,
        loc: Loc,
    ) -> Pseudo {
        let operand = match operand {
            Operand::None if matches!(mnemonic, Mnemonic::BRK | Mnemonic::COP | Mnemonic::WDM) => {
                Operand::Immediate(Expr::Num {
                    value: 0,
                    digits: None,
                })
            }
            other => other,
        };
        let Operand::Immediate(count) = &operand else {
            return Pseudo::Plain(operand);
        };
        if !matches!(
            mnemonic,
            Mnemonic::INX
                | Mnemonic::INY
                | Mnemonic::DEX
                | Mnemonic::DEY
                | Mnemonic::ASL
                | Mnemonic::LSR
                | Mnemonic::ROL
                | Mnemonic::ROR
                | Mnemonic::NOP
                | Mnemonic::INC
                | Mnemonic::DEC
        ) {
            return Pseudo::Plain(operand);
        }
        let count = count.clone();
        let Some(n) = self.known_value(&count, loc) else {
            return Pseudo::Done(None);
        };
        let one = Item::Instr(Instr {
            mnemonic,
            mode,
            suffix,
            operand: Operand::None,
        });
        for _ in 1..n {
            self.stmts.push(Stmt {
                loc,
                item: one.clone(),
            });
        }
        Pseudo::Done((n > 0).then_some(one))
    }
}
