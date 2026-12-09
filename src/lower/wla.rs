//! WLA-DX's dialect: the front end. It reads a file a statement at a time (see [`super::text`]),
//! handles what only WLA-DX has (the memory map, banks, sections, `.DEFINE`s, its macro spelling)
//! and passes the rest on as plain native text: instructions, labels, data, conditionals.
//! The passes see `Item::Section` items for the memory side (see `crate::asm::sections`).

use super::text::{Line, TextSyntax, logical_lines};
use super::*;
use crate::placement::{Kind, MemoryMap, Slot};

/// WLA-DX's lines: `;` and `//` comments, `/* */` blocks, one statement to a line.
const SYNTAX: TextSyntax = TextSyntax {
    block_comments: true,
    slash_comments: true,
    colon_separator: false,
    backslash_continues: false,
    comma_continues: false,
    comment_commands: false,
};

/// What the front end remembers between statements.
#[derive(Default)]
pub(super) struct WlaState {
    /// `.MEMORYMAP`: `SLOTSIZE`, `DEFAULTSLOT` and the slots seen so far.
    slot_size: u32,
    default_slot: u32,
    slots: Vec<Slot>,
    in_memory_map: bool,
    /// `.ROMBANKSIZE` and `.ROMBANKS`.
    bank_size: u32,
    banks: u32,
    /// The map has been given to the passes.
    map_sent: bool,
    /// `.BASE` given before the map was complete.
    pending_base: Option<u32>,
    /// Defines whose value is text (`.DEFINE NAME "abc"`), replaced where they appear.
    text_defines: HashMap<String, String>,
    /// Names of macros, mapped to the native names they were given.
    macros: HashMap<String, String>,
    /// `.FUNCTION name(params) body`: expanded where it is called.
    functions: HashMap<String, (Vec<String>, String)>,
    /// Inside a `.RAMSECTION`: data directives reserve space.
    in_ram: bool,
    /// The macro being read: its native name, its parameter names and the body so far.
    open_macro: Option<(String, Vec<String>, Vec<Line>)>,
}

/// The plain statements gathered so far, to be read by the native parser in one go.
struct Plain {
    name: String,
    id: FileId,
    buf: String,
    start: usize,
    cur: usize,
}

impl Lowerer<'_> {
    pub(super) fn wla_file(&mut self, id: FileId, current: &str) {
        let text = self.files[id.0 as usize].text.clone();
        let lines = logical_lines(&text, &SYNTAX);
        let mut plain = Plain {
            name: self.files[id.0 as usize].name.clone(),
            id,
            buf: String::new(),
            start: 0,
            cur: 0,
        };
        for (line, stmt) in &lines {
            self.wla_statement(&mut plain, *line, stmt, current);
        }
        self.wla_flush(&mut plain, current);
    }

    fn wla_loc(&self, id: FileId, line: usize) -> Loc {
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

    fn wla_flush(&mut self, plain: &mut Plain, current: &str) {
        if plain.buf.is_empty() {
            return;
        }
        let text = format!("{}{}", "\n".repeat(plain.start), plain.buf);
        plain.buf.clear();
        let id = FileId(u32::try_from(self.files.len()).unwrap_or(u32::MAX));
        self.files.push(SourceFile::derived(
            plain.name.clone(),
            text.clone(),
            plain.id,
        ));
        let parsed = self.cache.parse(&text);
        self.run(id, parsed.syntax(), parsed.errors, current);
    }

    fn wla_plain(&mut self, plain: &mut Plain, line: usize, text: &str) {
        if plain.buf.is_empty() {
            plain.start = line;
            plain.cur = line;
        }
        while plain.cur < line {
            plain.buf.push('\n');
            plain.cur += 1;
        }
        plain.buf.push_str(text);
        plain.buf.push('\n');
        plain.cur += 1;
    }

    fn wla_item(&mut self, plain: &mut Plain, line: usize, item: Item, current: &str) {
        self.wla_flush(plain, current);
        let loc = self.wla_loc(plain.id, line);
        self.stmts.push(Stmt { loc, item });
    }

    /// An expression written in text, kept symbolic.
    fn wla_expr(&mut self, id: FileId, line: usize, text: &str) -> Option<Expr> {
        let loc = self.wla_loc(id, line);
        let parsed = self.cache.parse(&format!(".byte {text}"));
        let syntax = parsed.syntax();
        let node = syntax
            .descendants()
            .find(|n| n.kind() == SyntaxKind::Directive)?
            .children()
            .next()?;
        self.expr(&node, loc)
    }

    /// An expression written in text, which must be known now.
    fn wla_value(&mut self, id: FileId, line: usize, text: &str) -> Option<i64> {
        let loc = self.wla_loc(id, line);
        let expr = self.wla_expr(id, line, text)?;
        self.known_value(&expr, loc)
    }

    fn wla_error(&mut self, id: FileId, line: usize, message: impl Into<String>) {
        let loc = self.wla_loc(id, line);
        self.error("E0003", message, Some(loc));
    }

    /// The memory map, given to the passes before the first thing that needs it.
    fn wla_ensure_map(&mut self, plain: &mut Plain, line: usize, current: &str) {
        if self.wla.map_sent || self.wla.slots.is_empty() {
            return;
        }
        self.wla.map_sent = true;
        let size = if self.wla.bank_size > 0 {
            self.wla.bank_size
        } else {
            self.wla.slot_size
        };
        let mut map = MemoryMap {
            slots: self.wla.slots.clone(),
            default_slot: self.wla.default_slot,
            bank_sizes: vec![size; self.wla.banks.max(1) as usize],
        };
        if map.slot(map.default_slot).is_none() {
            map.default_slot = map.slots[0].id;
        }
        self.wla_item(plain, line, Item::Section(SectionItem::Map(map)), current);
        if let Some(base) = self.wla.pending_base.take() {
            self.wla_item(plain, line, Item::Section(SectionItem::Base(base)), current);
        }
    }

    /// Expand calls of `.FUNCTION`s in a statement (a call may use another function).
    fn wla_expand_functions(&self, stmt: &str) -> String {
        let mut text = stmt.to_string();
        for _ in 0..16 {
            let Some(next) = self.wla_expand_once(&text) else {
                break;
            };
            text = next;
        }
        text
    }

    fn wla_expand_once(&self, text: &str) -> Option<String> {
        let bytes = text.as_bytes();
        let mut i = 0;
        let mut quote = false;
        while i < bytes.len() {
            let c = bytes[i];
            if c == b'"' {
                quote = !quote;
            }
            if !quote
                && (c.is_ascii_alphabetic() || c == b'_')
                && (i == 0 || !is_word(bytes[i - 1]))
            {
                let end = text[i..]
                    .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                    .map_or(text.len(), |n| i + n);
                if bytes.get(end) == Some(&b'(')
                    && let Some((params, body)) = self.wla.functions.get(&text[i..end])
                {
                    // The arguments, split at the commas that are not inside parentheses.
                    let mut depth = 0;
                    let mut args = Vec::new();
                    let mut from = end + 1;
                    let mut close = None;
                    for (j, b) in text[end..].bytes().enumerate() {
                        let j = end + j;
                        match b {
                            b'(' => depth += 1,
                            b')' => {
                                depth -= 1;
                                if depth == 0 {
                                    args.push(text[from..j].trim().to_string());
                                    close = Some(j);
                                    break;
                                }
                            }
                            b',' if depth == 1 => {
                                args.push(text[from..j].trim().to_string());
                                from = j + 1;
                            }
                            _ => {}
                        }
                    }
                    if let Some(close) = close {
                        if params.is_empty() && args == [String::new()] {
                            args.clear();
                        }
                        if args.len() == params.len() {
                            let mut body = body.clone();
                            // Whole words only, so that a parameter `n` leaves `name` alone.
                            body = replace_words(&body, params, &args);
                            return Some(format!("{}({body}){}", &text[..i], &text[close + 1..]));
                        }
                    }
                }
                i = end;
                continue;
            }
            i += 1;
        }
        None
    }

    /// Replace the names of text defines (`.DEFINE NAME "abc"`) where they appear as words.
    fn wla_substitute(&self, stmt: &str) -> String {
        let mut out = String::new();
        let mut word = String::new();
        let mut quote = false;
        let flush = |word: &mut String, out: &mut String, defs: &HashMap<String, String>| {
            match defs.get(word.as_str()) {
                Some(value) => out.push_str(value),
                // `CADDR` is the address of the statement, as `*` is in native syntax.
                None if word.eq_ignore_ascii_case("caddr") => out.push('*'),
                None => out.push_str(word),
            }
            word.clear();
        };
        for c in stmt.chars() {
            if c == '"' {
                flush(&mut word, &mut out, &self.wla.text_defines);
                quote = !quote;
                out.push(c);
            } else if quote {
                out.push(c);
            } else if c.is_ascii_alphanumeric() || c == '_' {
                word.push(c);
            } else {
                flush(&mut word, &mut out, &self.wla.text_defines);
                out.push(c);
            }
        }
        flush(&mut word, &mut out, &self.wla.text_defines);
        out
    }

    fn wla_statement(&mut self, plain: &mut Plain, line: usize, raw: &str, current: &str) {
        let id = plain.id;
        let raw = raw.trim();
        // A macro being recorded takes every line up to `.ENDM`.
        if let Some((_, _, body)) = &mut self.wla.open_macro {
            if raw.to_ascii_lowercase().starts_with(".endm") {
                let (name, params, body) = self.wla.open_macro.take().expect("open");
                self.wla_define_macro(plain, line, &name, &params, &body, current);
            } else {
                body.push((line, raw.to_string()));
            }
            return;
        }
        if self.wla.in_memory_map {
            self.wla_memory_map_line(id, line, raw);
            return;
        }
        let substituted = self.wla_expand_functions(&self.wla_substitute(raw));
        let mut stmt = substituted.trim();
        // A label in front: `name:`.
        if let Some(colon) = label_end(stmt) {
            let label = stmt[..colon].to_string();
            self.wla_plain(plain, line, &format!("{}:", wla_label(&label)));
            stmt = stmt[colon + 1..].trim();
        }
        if stmt.is_empty() {
            return;
        }
        if self.wla.in_ram
            && let Some(reserve) = ram_reservation(stmt)
        {
            self.wla_plain(plain, line, &reserve);
            return;
        }
        if let Some(rest) = stmt.strip_prefix('.') {
            let (word, args) = split_word(rest);
            self.wla_directive(plain, line, &word.to_ascii_lowercase(), args, stmt, current);
            return;
        }
        if stmt.chars().all(|c| c == '+') || stmt.chars().all(|c| c == '-') {
            // An anonymous label: `+`, `-`, `++`...
            self.wla_plain(plain, line, stmt);
            return;
        }
        let (word, args) = split_word(stmt);
        if let Some(native) = self.wla.macros.get(word).cloned() {
            self.wla_plain(plain, line, &format!("  {native} {args}"));
            return;
        }
        self.wla_plain(plain, line, &format!("  {}", wla_instruction(stmt)));
    }

    fn wla_memory_map_line(&mut self, id: FileId, line: usize, raw: &str) {
        let (word, args) = split_word(raw);
        let numbers: Vec<Option<i64>> = args
            .split_whitespace()
            .map(|a| self.wla_value(id, line, a))
            .collect();
        let n = |i: usize| numbers.get(i).copied().flatten().unwrap_or(0) as u32;
        match word.to_ascii_lowercase().as_str() {
            "slotsize" => self.wla.slot_size = n(0),
            "defaultslot" => self.wla.default_slot = n(0),
            "slot" => {
                let size = if numbers.len() > 2 {
                    n(2)
                } else {
                    self.wla.slot_size
                };
                self.wla.slots.push(Slot {
                    id: n(0),
                    start: n(1),
                    size,
                });
            }
            ".endme" => self.wla.in_memory_map = false,
            other => self.wla_error(
                id,
                line,
                format!("`{other}` is not allowed in `.MEMORYMAP`"),
            ),
        }
    }

    fn wla_define_macro(
        &mut self,
        plain: &mut Plain,
        line: usize,
        name: &str,
        params: &[String],
        body: &[Line],
        current: &str,
    ) {
        self.wla_plain(plain, line, &format!(".macro {name} {}", params.join(", ")));
        for (n, text) in body {
            let mut text = text.clone();
            for (i, p) in params.iter().enumerate() {
                text = text.replace(&format!("\\{}", i + 1), p);
            }
            let text = self.wla_substitute(&text);
            self.wla_statement_in_macro(plain, *n, &text, current);
        }
        let end = body.last().map_or(line, |b| b.0 + 1);
        self.wla_plain(plain, end, ".endmacro");
    }

    /// A line of a macro's body: read like any other, but the macro is open in the native text.
    fn wla_statement_in_macro(
        &mut self,
        plain: &mut Plain,
        line: usize,
        text: &str,
        current: &str,
    ) {
        self.wla_statement(plain, line, text, current);
    }

    fn wla_directive(
        &mut self,
        plain: &mut Plain,
        line: usize,
        word: &str,
        args: &str,
        stmt: &str,
        current: &str,
    ) {
        let id = plain.id;
        match word {
            "memorymap" => self.wla.in_memory_map = true,
            "rombanksize" => {
                self.wla.bank_size = self.wla_value(id, line, args).unwrap_or(0) as u32
            }
            "rombanks" => self.wla.banks = self.wla_value(id, line, args).unwrap_or(0) as u32,
            "lorom"
            | "hirom"
            | "exhirom"
            | "slowrom"
            | "fastrom"
            | "name"
            | "computesneschecksum" => {}
            "bank" => {
                self.wla_ensure_map(plain, line, current);
                let mut parts = args.split_whitespace();
                let bank = parts
                    .next()
                    .and_then(|b| self.wla_value(id, line, b))
                    .unwrap_or(0) as u32;
                let slot = match (parts.next(), parts.next()) {
                    (Some(w), Some(s)) if w.eq_ignore_ascii_case("slot") => {
                        self.wla_value(id, line, s).map(|s| s as u32)
                    }
                    _ => None,
                };
                self.wla_item(
                    plain,
                    line,
                    Item::Section(SectionItem::Bank { bank, slot }),
                    current,
                );
            }
            "slot" => {
                self.wla_ensure_map(plain, line, current);
                if let Some(slot) = self.wla_value(id, line, args) {
                    self.wla_item(
                        plain,
                        line,
                        Item::Section(SectionItem::Slot(slot as u32)),
                        current,
                    );
                }
            }
            "base" => {
                if self.wla.banks > 0 {
                    self.wla_ensure_map(plain, line, current);
                }
                if let Some(base) = self.wla_value(id, line, args) {
                    if self.wla.map_sent {
                        let item = Item::Section(SectionItem::Base(base as u32));
                        self.wla_item(plain, line, item, current);
                    } else {
                        self.wla.pending_base = Some(base as u32);
                    }
                }
            }
            "org" | "orga" => {
                self.wla_ensure_map(plain, line, current);
                if let Some(org) = self.wla_expr(id, line, args) {
                    let is_address = word == "orga";
                    self.wla_item(
                        plain,
                        line,
                        Item::Section(SectionItem::Org { org, is_address }),
                        current,
                    );
                }
            }
            "section" | "ramsection" => {
                self.wla_section(plain, line, args, word == "ramsection", current)
            }
            "ends" => {
                self.wla.in_ram = false;
                self.wla_item(plain, line, Item::Section(SectionItem::End), current);
            }
            "define" | "def" | "equ" | "redefine" | "redef" => {
                self.wla_define(plain, line, args, current)
            }
            "function" => {
                let (name_args, body) = match args.find(')') {
                    Some(close) => (&args[..=close], args[close + 1..].trim()),
                    None => (args, ""),
                };
                if let Some(open) = name_args.find('(') {
                    let params = name_args[open + 1..name_args.len() - 1]
                        .split(',')
                        .map(|p| p.trim().to_string())
                        .filter(|p| !p.is_empty())
                        .collect();
                    self.wla.functions.insert(
                        name_args[..open].trim().to_string(),
                        (params, body.to_string()),
                    );
                } else {
                    self.wla_error(id, line, "`.FUNCTION` needs `name(parameters) body`");
                }
            }
            "macro" => {
                let (name, rest) = split_word(args);
                let mut params = Vec::new();
                if let Some(list) = rest
                    .strip_prefix("ARGS")
                    .or_else(|| rest.strip_prefix("args"))
                {
                    params = list
                        .split(|c: char| c == ',' || c.is_whitespace())
                        .filter(|p| !p.is_empty())
                        .map(str::to_string)
                        .collect();
                }
                let native = format!("wla_{}", name.trim_start_matches('.'));
                self.wla.macros.insert(name.to_string(), native.clone());
                self.wla.open_macro = Some((native, params, Vec::new()));
            }
            "db" | "byte" | "asc" | "ascii" => {
                self.wla_plain(plain, line, &format!(".byte {args}"))
            }
            "dw" | "word" | "addr" => self.wla_plain(plain, line, &format!(".word {args}")),
            "dl" | "long" => self.wla_plain(plain, line, &format!(".faraddr {args}")),
            "dd" | "dword" => self.wla_plain(plain, line, &format!(".dword {args}")),
            "dsb" | "ds" => {
                let parts: Vec<&str> = args
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|p| !p.is_empty())
                    .collect();
                match parts.as_slice() {
                    [n] => self.wla_plain(plain, line, &format!(".res {n}")),
                    [n, v] => self.wla_plain(plain, line, &format!(".res {n}, {v}")),
                    _ => self.wla_error(id, line, format!("`.{word}` takes a count and a value")),
                }
            }
            "if" | "ifdef" | "ifndef" | "else" | "endif" | "include" | "incbin" => {
                self.wla_plain(plain, line, stmt);
            }
            "accu" | "index" | "8bit" | "16bit" | "24bit" | "wdc" | "nowdc" => {
                self.wla_width(plain, line, word, args, current);
            }
            _ => self.wla_plain(plain, line, stmt),
        }
    }

    /// `.ACCU n`, `.INDEX n`, `.8BIT`, `.16BIT`, `.24BIT`: widths and operand sizes.
    fn wla_width(&mut self, plain: &mut Plain, line: usize, word: &str, args: &str, current: &str) {
        let id = plain.id;
        match word {
            "accu" | "index" => {
                let bits = self.wla_value(id, line, args).unwrap_or(8);
                let register = if word == "accu" { 'a' } else { 'i' };
                let size = if bits == 16 { 16 } else { 8 };
                self.wla_plain(plain, line, &format!(".{register}{size}"));
            }
            "8bit" => self.wla_item(plain, line, Item::OperandFloor(0), current),
            "16bit" => self.wla_item(plain, line, Item::OperandFloor(1), current),
            "24bit" => self.wla_item(plain, line, Item::OperandFloor(2), current),
            _ => {}
        }
    }

    fn wla_define(&mut self, plain: &mut Plain, line: usize, args: &str, current: &str) {
        let (name, value) = split_word(args);
        let value = value.strip_prefix('=').unwrap_or(value).trim();
        if value.starts_with('"') {
            // A string: replaced where its name is used.
            self.wla
                .text_defines
                .insert(name.to_string(), value.to_string());
            return;
        }
        let value = if value.is_empty() { "0" } else { value };
        self.wla_item_assign(plain, line, name, value, current);
    }

    fn wla_item_assign(
        &mut self,
        plain: &mut Plain,
        line: usize,
        name: &str,
        value: &str,
        _current: &str,
    ) {
        self.wla_plain(plain, line, &format!("{name} = {value}"));
    }

    fn wla_section(
        &mut self,
        plain: &mut Plain,
        line: usize,
        args: &str,
        ram: bool,
        current: &str,
    ) {
        let id = plain.id;
        self.wla_ensure_map(plain, line, current);
        let args = args.trim();
        let Some(rest) = args.strip_prefix('"') else {
            self.wla_error(id, line, "a section needs a name in quotes");
            return;
        };
        let Some(end) = rest.find('"') else {
            self.wla_error(id, line, "the section name has no closing quote");
            return;
        };
        let name = rest[..end].to_string();
        let words = section_words(&rest[end + 1..]);
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let mut decl = SectionDecl {
            name,
            kind: Kind::Free,
            bank: None,
            slot: None,
            org: None,
            org_is_address: false,
            base: None,
            align: 0,
            offset: 0,
            priority: 0,
            follows: None,
            ram,
            return_org: false,
        };
        let mut i = 0;
        let mut banks: Option<Vec<u32>> = None;
        while i < words.len() {
            let w = words[i].to_ascii_lowercase();
            let mut value = |this: &mut Self| -> Option<i64> {
                i += 1;
                words.get(i).and_then(|v| this.wla_value(id, line, v))
            };
            match w.as_str() {
                "force" => decl.kind = Kind::Force,
                "free" => decl.kind = Kind::Free,
                "semifree" => decl.kind = Kind::SemiFree,
                "semisubfree" => decl.kind = Kind::SemiSubFree,
                "superfree" => decl.kind = Kind::SuperFree,
                "semisuperfree" => decl.kind = Kind::SemiSuperFree(Vec::new()),
                "overwrite" => decl.kind = Kind::Overwrite,
                "returnorg" => decl.return_org = true,
                "bank" => decl.bank = value(self).map(|v| v as u32),
                "slot" => decl.slot = value(self).map(|v| v as u32),
                "base" => decl.base = value(self).map(|v| v as u32),
                "align" => decl.align = value(self).unwrap_or(0) as u32,
                "offset" => decl.offset = value(self).unwrap_or(0) as u32,
                "priority" => decl.priority = value(self).unwrap_or(0) as i32,
                "org" | "orga" => {
                    decl.org_is_address = w == "orga";
                    i += 1;
                    if let Some(text) = words.get(i) {
                        decl.org = self.wla_expr(id, line, text);
                    }
                }
                "banks" => {
                    i += 1;
                    banks = words.get(i).map(|list| {
                        list.split('/')
                            .filter_map(|b| self.wla_value(id, line, b).map(|b| b as u32))
                            .collect()
                    });
                }
                "after" | "appendto" => {
                    i += 1;
                    decl.follows = words.get(i).map(|n| n.trim_matches('"').to_string());
                }
                "keep" | "size" | "namespace" | "span" => {
                    // Recognised; not acted on yet.
                    if w != "keep" {
                        i += 1;
                    }
                }
                other => self.wla_error(id, line, format!("unknown section parameter `{other}`")),
            }
            i += 1;
        }
        if let (Kind::SemiSuperFree(list), Some(banks)) = (&mut decl.kind, banks) {
            *list = banks;
        }
        self.wla.in_ram = ram;
        self.wla_item(
            plain,
            line,
            Item::Section(SectionItem::Begin(decl)),
            current,
        );
    }
}

/// The index of the colon that ends a leading label, if the statement starts with one.
fn label_end(stmt: &str) -> Option<usize> {
    let end = stmt
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '@'))
        .unwrap_or(stmt.len());
    (end > 0 && stmt[end..].starts_with(':') && !stmt.starts_with(|c: char| c.is_ascii_digit()))
        .then_some(end)
}

/// A label as the native parser reads it: WLA-DX's `_name` is local to the label above.
fn wla_label(name: &str) -> String {
    match name.strip_prefix('_') {
        Some(rest) if !rest.starts_with('_') && !rest.is_empty() => format!("@{rest}"),
        _ => name.to_string(),
    }
}

/// The first word of a statement and the rest.
fn split_word(text: &str) -> (&str, &str) {
    let end = text.find(|c: char| c.is_whitespace()).unwrap_or(text.len());
    (&text[..end], text[end..].trim())
}

/// An instruction as the native parser reads it: a size on the operand (`$50.w`) goes on the
/// mnemonic (`sta.w $50`), as it is the same thing.
fn wla_instruction(stmt: &str) -> String {
    let (word, operand) = split_word(stmt);
    if matches!(word.to_ascii_lowercase().as_str(), "mvn" | "mvp") && !operand.contains(',') {
        // One 16-bit operand: the source bank is its high byte, the destination its low byte.
        return format!("{word} 0+(({operand})>>8), 0+(({operand})&255)");
    }
    if word.contains('.') {
        return stmt.to_string();
    }
    let bytes = operand.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i] == b'.'
            && matches!(bytes[i + 1].to_ascii_lowercase(), b'b' | b'w' | b'l')
            && bytes
                .get(i + 2)
                .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != b'_')
            && i > 0
            && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b')')
        {
            let suffix = operand[i + 1..i + 2].to_ascii_lowercase();
            let rest = format!("{}{}", &operand[..i], &operand[i + 2..]);
            return format!("{word}.{suffix} {rest}");
        }
    }
    stmt.to_string()
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `text` with each whole word that is one of `from` replaced by the matching `to`, in
/// parentheses.
fn replace_words(text: &str, from: &[String], to: &[String]) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        match from.iter().position(|f| f == word) {
            Some(i) => out.push_str(&format!("({})", to[i])),
            None => out.push_str(word),
        }
        word.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// In a `.RAMSECTION` a data directive (with or without its dot) reserves space instead of
/// writing it: `db` one byte, `dw` two, `dl` three, `dd` four, `dsb n`, `dsw n`.
fn ram_reservation(stmt: &str) -> Option<String> {
    let (word, args) = split_word(stmt);
    let word = word.trim_start_matches('.').to_ascii_lowercase();
    let bytes = match word.as_str() {
        "db" | "byte" => "1".to_string(),
        "dw" | "word" | "addr" => "2".to_string(),
        "dl" | "long" => "3".to_string(),
        "dd" | "dword" => "4".to_string(),
        "dsb" | "ds" => args
            .split(|c: char| c == ',' || c.is_whitespace())
            .next()?
            .to_string(),
        "dsw" => format!(
            "2*({})",
            args.split(|c: char| c == ',' || c.is_whitespace()).next()?
        ),
        "dsl" => format!(
            "3*({})",
            args.split(|c: char| c == ',' || c.is_whitespace()).next()?
        ),
        "dsd" => format!(
            "4*({})",
            args.split(|c: char| c == ',' || c.is_whitespace()).next()?
        ),
        _ => return None,
    };
    Some(format!(".res {bytes}"))
}

/// The words of a section's parameters; a quoted name stays one word.
fn section_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote = false;
    for c in text.chars() {
        match c {
            '"' => {
                quote = !quote;
                current.push(c);
            }
            c if c.is_whitespace() && !quote => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}
