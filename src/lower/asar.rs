//! The front end for asar's dialect: the parts of the language that work on text before it is
//! parsed. `!defines` are substituted, ` : ` separates statements, and `if`, `while`, `for`,
//! `macro` and `%macro(...)` are carried out here; what is left is ordinary statements, which are
//! parsed and lowered as usual.

use super::frontend::Pseudo;
use super::*;

mod conditions;
mod macros;
mod spc;
mod structs;

use super::text::{Line, TextSyntax, logical_lines, statements_of};

/// asar counts every nested statement (macro calls, loops, `:`-separated parts), not only macros.
const ASAR_MAX_NESTING: usize = 64;

/// The state of asar's dialect while reading: its `!defines`, macros, functions, namespaces,
/// structs, tables and so on. (Native syntax leaves all of it as it starts.)
pub(super) struct AsarState {
    /// The extra arguments (`...`) of the macros being run.
    pub(super) macro_rest: Vec<Vec<String>>,
    /// `warnings push` without `pull` yet.
    pub(super) warn_stack: Vec<Vec<String>>,
    /// The warnings that are switched off now.
    pub(super) warn_off: Vec<String>,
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
    /// The last label at each depth of `.sub` labels.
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
        self.shared
            .rom
            .ns_list
            .iter()
            .map(|n| format!("{n}_"))
            .collect()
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
        let (node, loc) = self.asar_parse(ctx_id, line, text)?;
        let expr = self.expr(&node, loc)?;
        self.known_value(&expr, loc)
    }

    /// Is the expression true (`if`, `elseif`, `while`)? A fraction counts as true when asar's
    /// `math round` is off; an expression that cannot be worked out is false.
    pub(in crate::lower) fn asar_truth(&mut self, ctx_id: FileId, line: usize, text: &str) -> bool {
        let Some((node, loc)) = self.asar_parse(ctx_id, line, text) else {
            return false;
        };
        if let Some(truth) = self.float_truth(&node) {
            return truth;
        }
        self.expr(&node, loc)
            .and_then(|expr| self.known_value(&expr, loc))
            .is_some_and(|v| v != 0)
    }

    /// The expression a statement's text is, as a syntax node.
    fn asar_parse(&mut self, ctx_id: FileId, line: usize, text: &str) -> Option<(SyntaxNode, Loc)> {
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
            .next()?;
        Some((node, loc))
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
                    self.asar_condition(ctx.id, line, &text)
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
                        self.asar_condition(ctx.id, line, &text)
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
            if !self.asar_condition(ctx.id, line, &text) {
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
                self.names.known.insert(name.clone());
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
        let unclosed = quoted.starts_with('"') && (quoted.len() < 2 || !quoted.ends_with('"'));
        if unclosed
            || (quoted.len() >= 2
                && quoted.starts_with('"')
                && quoted.ends_with('"')
                && quoted[1..quoted.len() - 1]
                    .replace("\\\"", "")
                    .contains('"'))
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
}

/// The SPC700 blocks of asar: `spcblock` writes a length and an address, then code that runs at
/// that address; it is `base` to the assembler, with the length found from two labels.
impl Lowerer<'_> {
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
        for (number, line) in text.split('\n').enumerate() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            // asar's rules for a line: an even length of 4 to 10 bytes; `c=HEX` (or `HEX=c` for
            // `rtl`), the hex all digits with no `0x`.
            let bytes = line.as_bytes();
            let entry = (bytes.len() % 2 == 0 && (4..=10).contains(&bytes.len()))
                .then(|| {
                    let all_hex = |t: &[u8]| t.iter().all(u8::is_ascii_hexdigit);
                    if order == "rtl" {
                        let eq = bytes.len().checked_sub(2)?;
                        (bytes[eq] == b'=' && all_hex(&bytes[..eq]))
                            .then(|| (bytes[eq + 1], &bytes[..eq]))
                    } else {
                        (bytes[1] == b'=' && all_hex(&bytes[2..])).then(|| (bytes[0], &bytes[2..]))
                    }
                })
                .flatten();
            let value = entry.and_then(|(c, hex)| {
                i64::from_str_radix(std::str::from_utf8(hex).ok()?, 16)
                    .ok()
                    .map(|v| (char::from(c), v))
            });
            let Some((c, v)) = value else {
                self.error(
                    "E0003",
                    format!("Invalid table file. Invalid entry on line: {}", number + 1),
                    Some(loc),
                );
                return;
            };
            table.insert(c, v);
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
            Some("push") => self.asar.warn_stack.push(self.asar.warn_off.clone()),
            Some("pull") => match self.asar.warn_stack.pop() {
                Some(off) => self.asar.warn_off = off,
                None => self.error(
                    "E0003",
                    "`warnings pull` without a `warnings push`",
                    Some(loc),
                ),
            },
            Some("disable") => {
                let n = name(words.get(1));
                if !self.asar.warn_off.contains(&n) {
                    self.asar.warn_off.push(n);
                }
            }
            Some("enable") => {
                let n = name(words.get(1));
                self.asar.warn_off.retain(|w| *w != n);
            }
            _ => return,
        }
        self.flush(ctx, current);
        self.stmts.push(Stmt {
            loc,
            item: Item::Warnings(self.asar.warn_off.clone()),
        });
    }

    /// The arguments of `print` or `warn`: strings, and numbers (`hex(x)`, `hex(x,4)`, `dec(x)`,
    /// `bin(x)`, `double(x[,places])`, or an expression, which is written in decimal).
    pub(super) fn message_pieces(&mut self, rest: &str, loc: Loc) -> Option<Vec<MessagePiece>> {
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
            if lower == "pc" {
                // The address being assembled at, as six hex digits (asar masks it to 24 bits).
                let masked = Expr::Binary(
                    crate::expr::BinOp::And,
                    Box::new(Expr::Pc),
                    Box::new(Expr::Num {
                        value: 0xFF_FFFF,
                        digits: None,
                    }),
                );
                pieces.push(MessagePiece::Number(masked, 16, 6));
                continue;
            }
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
}

impl Lowerer<'_> {}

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
        self.names.known.insert(name.clone());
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
