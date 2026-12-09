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
    /// `.ROMBANKMAP`: the size of each bank, in order (when given instead of `.ROMBANKSIZE`).
    bank_list: Vec<u32>,
    in_bank_map: bool,
    /// `.ASCIITABLE`: the mapping now in force, and whether its lines are being read.
    ascii: super::wla_ascii::AsciiTable,
    in_ascii: bool,
    /// The size of the group of banks being described in `.ROMBANKMAP`.
    group_size: u32,
    /// `.ROMBANKSIZE` and `.ROMBANKS`.
    bank_size: u32,
    banks: u32,
    /// The map has been given to the passes.
    map_sent: bool,
    /// `.BASE` given before the map was complete.
    pending_base: Option<u32>,
    /// Defines whose value is text (`.DEFINE NAME "abc"`), replaced where they appear.
    text_defines: HashMap<String, String>,
    /// Macros: name to parameter names and body. They are expanded as text where they are called.
    macros: HashMap<String, (Vec<String>, Vec<Line>)>,
    /// How many times each macro has been called (the value of `\\@`), and how deep the expansion is.
    macro_calls: HashMap<String, usize>,
    macro_depth: usize,
    /// `.FUNCTION name(params) body`: expanded where it is called.
    functions: HashMap<String, (Vec<String>, String)>,
    /// The SNES header being collected: map mode, speed, patches by file offset (text bytes).
    snes: Snes,
    /// Which block (`.SNESHEADER`, `.SNESNATIVEVECTOR`...) is being read.
    block: Option<Block>,
    /// `.STRUCT`, `.ENUM` and `.DSTRUCT`.
    pub(super) types: super::wla_types::Types,
    /// Inside a `.RAMSECTION`: data directives reserve space.
    in_ram: bool,
    /// The macro being read: its native name, its parameter names and the body so far.
    open_macro: Option<(String, Vec<String>, Vec<Line>)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Block {
    Header,
    NativeVector,
    EmuVector,
    Expanded,
}

/// The SNES header: `.LOROM`/`.HIROM`, `.FASTROM`, `.NAME` and the blocks.
#[derive(Default)]
pub(super) struct Snes {
    /// 0 LoROM, 1 HiROM, 2 ExHiROM.
    map: Option<u8>,
    fast: bool,
    name: Option<String>,
    /// File offset of a patch and its bytes, as text expressions.
    patches: Vec<(u32, Vec<String>)>,
    /// A header block or `.COMPUTESNESCHECKSUM` asked for the checksum.
    checksum: bool,
    /// A header block was given.
    has_header: bool,
}

impl Snes {
    /// The file offset of the header (`$7FC0` for LoROM, `$FFC0` for HiROM).
    fn base(&self) -> u32 {
        match self.map {
            Some(1) => 0xFFC0,
            Some(2) => 0x40_FFC0,
            _ => 0x7FC0,
        }
    }
}

/// The plain statements gathered so far, to be read by the native parser in one go.
pub(super) struct Plain {
    name: String,
    pub(super) id: FileId,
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
        if id.0 == 0 {
            let last = lines.last().map_or(0, |l| l.0);
            self.wla_ensure_map(&mut plain, last, current);
        }
        if id.0 == 0 && self.wla.map_sent {
            let last = lines.last().map_or(0, |l| l.0);
            self.wla_finish_header(&mut plain, last, current);
            self.wla_flush(&mut plain, current);
        }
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

    pub(super) fn wla_plain(&mut self, plain: &mut Plain, line: usize, text: &str) {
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

    pub(super) fn wla_item(&mut self, plain: &mut Plain, line: usize, item: Item, current: &str) {
        self.wla_flush(plain, current);
        let loc = self.wla_loc(plain.id, line);
        self.stmts.push(Stmt { loc, item });
    }

    /// An expression written in text, kept symbolic.
    pub(super) fn wla_expr(&mut self, id: FileId, line: usize, text: &str) -> Option<Expr> {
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
    pub(super) fn wla_value(&mut self, id: FileId, line: usize, text: &str) -> Option<i64> {
        let loc = self.wla_loc(id, line);
        let expr = self.wla_expr(id, line, text)?;
        self.known_value(&expr, loc)
    }

    pub(super) fn wla_error(&mut self, id: FileId, line: usize, message: impl Into<String>) {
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
        let bank_sizes = if self.wla.bank_list.is_empty() {
            vec![size; self.wla.banks.max(1) as usize]
        } else {
            self.wla.bank_list.clone()
        };
        let mut map = MemoryMap {
            slots: self.wla.slots.clone(),
            default_slot: self.wla.default_slot,
            bank_sizes,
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
        let mut text = self.wla.ascii.replace_calls(&replace_bank_calls(stmt));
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
        let dotted = &self.wla.types.dotted;
        let flush = |word: &mut String, out: &mut String, defs: &HashMap<String, String>| {
            match defs.get(word.as_str()) {
                Some(value) => out.push_str(value),
                None if dotted.contains(word.as_str()) => out.push_str(&word.replace('.', "__")),
                // A size suffix after a dotted name: `a.b.w`.
                None if word.len() > 2
                    && word.as_bytes()[word.len() - 2] == b'.'
                    && matches!(
                        word.as_bytes()[word.len() - 1].to_ascii_lowercase(),
                        b'b' | b'w' | b'l'
                    )
                    && dotted.contains(&word[..word.len() - 2]) =>
                {
                    out.push_str(&word[..word.len() - 2].replace('.', "__"));
                    out.push_str(&word[word.len() - 2..]);
                }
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
            } else if c.is_ascii_alphanumeric() || c == '_' || (c == '.' && !word.is_empty()) {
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
        let at_margin = !raw.starts_with(char::is_whitespace);
        let raw = raw.trim();
        // A macro being recorded takes every line up to `.ENDM`.
        if let Some((_, _, body)) = &mut self.wla.open_macro {
            if raw.to_ascii_lowercase().starts_with(".endm") {
                let (name, params, body) = self.wla.open_macro.take().expect("open");
                self.wla.macros.insert(name, (params, body));
            } else {
                body.push((line, raw.to_string()));
            }
            return;
        }
        if self.wla.in_memory_map {
            self.wla_memory_map_line(id, line, raw);
            return;
        }
        if self.wla.in_bank_map {
            let (word, args) = split_word(raw);
            let n = self.wla_value(id, line, args.split_whitespace().next().unwrap_or("0"));
            match word.to_ascii_lowercase().as_str() {
                "banksize" => self.wla.group_size = n.unwrap_or(0) as u32,
                "banks" => {
                    let size = self.wla.group_size;
                    let count = n.unwrap_or(0) as usize;
                    self.wla.bank_list.extend(std::iter::repeat_n(size, count));
                }
                ".endro" => {
                    self.wla.in_bank_map = false;
                    self.wla.banks = self.wla.bank_list.len() as u32;
                }
                _ => {}
            }
            return;
        }
        if self.wla.in_ascii {
            if raw.to_ascii_lowercase().starts_with(".enda") {
                self.wla.in_ascii = false;
            } else {
                let mut table = std::mem::take(&mut self.wla.ascii);
                let result = table.map_line(raw, &mut |t| self.wla_value(id, line, t));
                self.wla.ascii = table;
                if let Err(message) = result {
                    self.wla_error(id, line, message);
                }
            }
            return;
        }
        if raw.eq_ignore_ascii_case(".asciitable") {
            self.wla.in_ascii = true;
            return;
        }
        if self.wla_type_line(plain, line, raw, current) {
            return;
        }
        if let Some(block) = self.wla.block {
            self.wla_block_line(id, line, raw, block);
            return;
        }
        // `.UNDEFINE NAME` names the define, so it is read before the defines are substituted.
        let lower = raw.to_ascii_lowercase();
        if lower.starts_with(".undefine ") || lower.starts_with(".undef ") {
            let name = raw.split_whitespace().nth(1).unwrap_or("");
            // (A numeric define is a native constant, which stays.)
            self.wla.text_defines.remove(name);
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
        // A word at the margin that is no instruction or macro, alone or before one, is a label
        // with no colon.
        if at_margin && !self.wla.in_ram {
            let (word, rest) = split_word(stmt);
            let (next, _) = split_word(rest.trim_start());
            if word.bytes().all(is_word)
                && !word.as_bytes()[0].is_ascii_digit()
                && m65c816_isa::names::lookup(word).is_none()
                && !self.wla.macros.contains_key(word)
                && (rest.trim().is_empty()
                    || next.starts_with('.')
                    || m65c816_isa::names::lookup(next.split('.').next().unwrap_or("")).is_some()
                    || self.wla.macros.contains_key(next))
            {
                self.wla_plain(plain, line, &format!("{}:", wla_label(word)));
                stmt = rest.trim();
                if stmt.is_empty() {
                    return;
                }
            }
        }
        // Once the map is complete, anything that follows may need it.
        if self.wla.banks > 0 && !stmt.to_ascii_lowercase().starts_with(".rombank") {
            self.wla_ensure_map(plain, line, current);
        }
        if self.wla.in_ram && !stmt.starts_with('.') && self.wla_ram_instance(plain, line, stmt) {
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
            if self.wla.macros.contains_key(&stmt[..=word.len()]) {
                self.wla_call_macro(plain, line, &stmt[..=word.len()], args, current);
                return;
            }
            self.wla_directive(plain, line, &word.to_ascii_lowercase(), args, stmt, current);
            return;
        }
        if stmt.chars().all(|c| c == '+') || stmt.chars().all(|c| c == '-') {
            // An anonymous label: `+`, `-`, `++`...
            self.wla_plain(plain, line, stmt);
            return;
        }
        let (word, args) = split_word(stmt);
        if self.wla.macros.contains_key(word) {
            self.wla_call_macro(plain, line, word, args, current);
            return;
        }
        self.wla_plain(plain, line, &format!("  {}", wla_instruction(stmt)));
    }

    /// A line inside `.SNESHEADER` and the other blocks: a field and its value.
    fn wla_block_line(&mut self, id: FileId, line: usize, raw: &str, block: Block) {
        let (word, args) = split_word(raw);
        let key = word.to_ascii_lowercase();
        if key.starts_with(".end") {
            self.wla.block = None;
            return;
        }
        let base = self.wla.snes.base();
        let text_bytes = |t: &str| -> Vec<String> {
            t.trim()
                .trim_matches('"')
                .bytes()
                .map(|b| b.to_string())
                .collect()
        };
        let byte = |v: &str| vec![format!("({v})&255")];
        let word16 = |v: &str| vec![format!("({v})&255"), format!("(({v})>>8)&255")];
        let patch: Option<(u32, Vec<String>)> = match (block, key.as_str()) {
            (Block::Header, "id") => Some((base - 0xE, text_bytes(args))),
            (Block::Header, "name") => {
                self.wla.snes.name = Some(args.trim().trim_matches('"').to_string());
                None
            }
            (Block::Header, "lorom") => {
                self.wla.snes.map = Some(0);
                None
            }
            (Block::Header, "hirom") => {
                self.wla.snes.map = Some(1);
                None
            }
            (Block::Header, "slowrom") => {
                self.wla.snes.fast = false;
                None
            }
            (Block::Header, "fastrom") => {
                self.wla.snes.fast = true;
                None
            }
            (Block::Header, "cartridgetype") => Some((base + 0x16, byte(args))),
            (Block::Header, "romsize") => Some((base + 0x17, byte(args))),
            (Block::Header, "sramsize") => Some((base + 0x18, byte(args))),
            (Block::Header, "country") => Some((base + 0x19, byte(args))),
            (Block::Header, "licenseecode") => Some((base + 0x1A, byte(args))),
            (Block::Header, "version") => Some((base + 0x1B, byte(args))),
            (Block::Expanded, "makercode") => Some((base - 0x10, text_bytes(args))),
            (Block::Expanded, "gamecode") => Some((base - 0xE, text_bytes(args))),
            (Block::Expanded, "expansionflashsize") => Some((base - 4, byte(args))),
            (Block::Expanded, "expansionramsize") => Some((base - 3, byte(args))),
            (Block::Expanded, "specialversion") => Some((base - 2, byte(args))),
            (Block::Expanded, "chipsetsubtype") => Some((base - 1, byte(args))),
            (Block::NativeVector, v) => ["cop", "brk", "abort", "nmi", "unused", "irq"]
                .iter()
                .position(|n| *n == v)
                .map(|i| (base + 0x24 + 2 * i as u32, word16(args))),
            (Block::EmuVector, v) => ["cop", "unused", "abort", "nmi", "reset", "irqbrk"]
                .iter()
                .position(|n| *n == v)
                .map(|i| (base + 0x34 + 2 * i as u32, word16(args))),
            _ => {
                self.wla_error(id, line, format!("`{word}` is not a field of this block"));
                None
            }
        };
        if block == Block::Header {
            self.wla.snes.has_header = true;
        }
        if let Some(patch) = patch {
            self.wla.snes.patches.push(patch);
        }
    }

    /// At the end of the program: the header fields as patches of the finished ROM.
    fn wla_finish_header(&mut self, plain: &mut Plain, line: usize, current: &str) {
        let snes = std::mem::take(&mut self.wla.snes);
        let base = snes.base();
        let mut patches = snes.patches.clone();
        if let Some(map) = snes.map {
            let mode = [0x20u32, 0x21, 0x25][map as usize] | if snes.fast { 0x10 } else { 0 };
            patches.push((base + 0x15, vec![mode.to_string()]));
        }
        if let Some(name) = &snes.name {
            let bytes: Vec<String> = name.bytes().take(21).map(|b| b.to_string()).collect();
            patches.push((base, bytes));
        }
        let mut items = Vec::new();
        for (offset, texts) in patches {
            let mut bytes = Vec::new();
            for text in texts {
                match self.wla_expr(plain.id, line, &text) {
                    Some(e) => bytes.push(e),
                    None => return,
                }
            }
            items.push(SectionItem::Patch { offset, bytes });
        }
        if snes.checksum || snes.has_header {
            items.push(SectionItem::Checksum {
                offset: base + 0x1C,
            });
        }
        for item in items {
            self.wla_item(plain, line, Item::Section(item), current);
        }
    }

    fn wla_memory_map_line(&mut self, id: FileId, line: usize, raw: &str) {
        let (word, args) = split_word(raw);
        let words: Vec<&str> = args.split_whitespace().collect();
        let value = |this: &mut Self, w: Option<&&str>| {
            w.and_then(|w| this.wla_value(id, line, w)).unwrap_or(0) as u32
        };
        match word.to_ascii_lowercase().as_str() {
            "slotsize" => self.wla.slot_size = value(self, words.first()),
            "defaultslot" => self.wla.default_slot = value(self, words.first()),
            "slot" => {
                let number = value(self, words.first());
                // `SLOT 0 $8000 [size]` or `SLOT 0 START $8000 SIZE $2000`.
                let keyed = |name: &str| {
                    words
                        .iter()
                        .position(|w| w.eq_ignore_ascii_case(name))
                        .and_then(|i| words.get(i + 1))
                };
                let (start, size) = if words
                    .get(1)
                    .is_some_and(|w| w.eq_ignore_ascii_case("start"))
                {
                    (
                        value(self, keyed("start")),
                        keyed("size").map(|_| value(self, keyed("size"))),
                    )
                } else {
                    (
                        value(self, words.get(1)),
                        words.get(2).map(|_| value(self, words.get(2))),
                    )
                };
                self.wla.slots.push(Slot {
                    id: number,
                    start,
                    size: size.unwrap_or(self.wla.slot_size),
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

    /// A macro call: the body, with `\1`... (or the `ARGS` names) and `\@` replaced, read as if it
    /// were written here.
    fn wla_call_macro(
        &mut self,
        plain: &mut Plain,
        line: usize,
        name: &str,
        args: &str,
        current: &str,
    ) {
        let Some((params, body)) = self.wla.macros.get(name).cloned() else {
            return;
        };
        if self.wla.macro_depth >= 32 {
            self.wla_error(
                plain.id,
                line,
                format!("macro `{name}` calls itself too deeply"),
            );
            return;
        }
        let values = split_arguments(args);
        // `\@` is how many times *this* macro has been called before.
        let counter = self.wla.macro_calls.entry(name.to_string()).or_default();
        let call = *counter;
        *counter += 1;
        self.wla.macro_depth += 1;
        for (_, text) in &body {
            let mut text = text.replace("\\@", &call.to_string());
            for k in (1..=values.len().min(9)).rev() {
                text = text.replace(&format!("\\{k}"), &values[k - 1]);
            }
            if !params.is_empty() {
                let from: Vec<String> = params.clone();
                text = replace_plain_words(&text, &from, &values);
            }
            self.wla_statement(plain, line, &text, current);
        }
        self.wla.macro_depth -= 1;
    }

    /// A line of a macro's body: read like any other, but the macro is open in the native text.
    pub(super) fn wla_statement_text(&mut self, plain: &mut Plain, line: usize, text: &str) {
        self.wla_statement(plain, line, text, "");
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
        if self.wla_type_directive(plain, line, word, args, current) {
            return;
        }
        match word {
            "memorymap" => self.wla.in_memory_map = true,
            "rombankmap" => self.wla.in_bank_map = true,
            "rombanksize" => {
                self.wla.bank_size = self.wla_value(id, line, args).unwrap_or(0) as u32
            }
            "rombanks" => self.wla.banks = self.wla_value(id, line, args).unwrap_or(0) as u32,
            "lorom" => self.wla.snes.map = Some(0),
            "hirom" => self.wla.snes.map = Some(1),
            "exhirom" => self.wla.snes.map = Some(2),
            "slowrom" => self.wla.snes.fast = false,
            "fastrom" => self.wla.snes.fast = true,
            "name" => {
                self.wla.snes.name = Some(args.trim().trim_matches('"').to_string());
            }
            "computesneschecksum" | "computechecksum" => self.wla.snes.checksum = true,
            "snesheader" => self.wla.block = Some(Block::Header),
            "snesnativevector" => self.wla.block = Some(Block::NativeVector),
            "snesemuvector" => self.wla.block = Some(Block::EmuVector),
            "snesexpandedheader" => self.wla.block = Some(Block::Expanded),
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
            "define" | "def" | "equ" => self.wla_define(plain, line, args, current, false),
            "redefine" | "redef" => self.wla_define(plain, line, args, current, true),
            "dbm" | "dwm" | "dlm" => {
                // `.DBM macro a, b, ...`: for each argument the macro is run, and what it left in
                // `_out` (by `.REDEFINE _out ...`) is written as a byte, word or long.
                let (name, list) = split_word(args);
                let (name, list) = (name.trim_end_matches(','), list.trim_start_matches(','));
                let native = match word {
                    "dbm" => ".byte",
                    "dwm" => ".word",
                    _ => ".faraddr",
                };
                if !self.wla.macros.contains_key(name) {
                    self.wla_error(id, line, format!("`{name}` is not a macro"));
                    return;
                }
                // A string is one item per character; `\2` is the number of the item.
                let mut items = Vec::new();
                for argument in split_arguments(list) {
                    match argument.strip_prefix('"').and_then(|a| a.strip_suffix('"')) {
                        Some(text) => items.extend(text.bytes().map(|b| b.to_string())),
                        None => items.push(argument),
                    }
                }
                for (index, item) in items.iter().enumerate() {
                    let arguments = format!("{item}, {index}");
                    self.wla_call_macro(plain, line, name, &arguments, current);
                    self.wla_plain(plain, line, &format!("{native} _out"));
                }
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
                self.wla.open_macro = Some((name.to_string(), params, Vec::new()));
            }
            "db" | "byte" | "asc" | "ascii" | "dw" | "word" | "addr" | "dl" | "long" | "dd"
            | "dword" => {
                let native = match word {
                    "db" | "byte" | "asc" | "ascii" => ".byte",
                    "dw" | "word" | "addr" => ".word",
                    "dl" | "long" => ".faraddr",
                    _ => ".dword",
                };
                // (A list may end in a comma, and its items may be separated by spaces alone.)
                let mut list = space_separated(args.trim_end_matches(','));
                if matches!(word, "asc" | "ascii") {
                    list = self.wla.ascii.translate_list(&list);
                }
                self.wla_plain(plain, line, &format!("{native} {list}"));
            }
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
            "include" | "inc" => {
                // Read at once, so that what it defines is known to what follows.
                self.wla_flush(plain, current);
                let loc = self.wla_loc(plain.id, line);
                let name = args.trim().trim_matches('"').to_string();
                self.file(&name, Some(current), Some(loc));
            }
            "rept" | "repeat" => self.wla_plain(plain, line, &format!(".repeat {args}")),
            "endr" => self.wla_plain(plain, line, ".endrepeat"),
            "incbin" => self.wla_incbin(plain, line, args, current),
            "if" | "ifdef" | "ifndef" | "else" | "endif" => {
                self.wla_plain(plain, line, stmt);
            }
            // Messages for the person at the terminal; they do not change the ROM.
            "print" | "printt" | "printv" => {}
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

    fn wla_define(
        &mut self,
        plain: &mut Plain,
        line: usize,
        args: &str,
        current: &str,
        redefine: bool,
    ) {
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
        if redefine {
            // A symbol that may be given a new value: each use sees the latest one.
            self.wla_plain(plain, line, &format!("{name} := {value}"));
        } else {
            self.wla_item_assign(plain, line, name, value, current);
        }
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
            let mut rest = format!("{}{}", &operand[..i], &operand[i + 2..]);
            // `(expr).w,X` is an expression in parentheses, not an indirect operand.
            if bytes[i - 1] == b')' && closes_first_paren(&operand[..i]) {
                rest = format!("0+{rest}");
            }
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

/// `bank(x)` and `bankbyte(x)` are the bank (byte) of `x`: the same as `:(x)`.
fn replace_bank_calls(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::new();
    let mut i = 0;
    while i < text.len() {
        let rest = &lower[i..];
        let name = ["bankbyte(", "bank("]
            .into_iter()
            .find(|n| rest.starts_with(n));
        match name {
            Some(n) if i == 0 || !is_word(text.as_bytes()[i - 1]) => {
                out.push_str(":(");
                i += n.len();
            }
            _ => {
                let ch = text[i..].chars().next().expect("in range");
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out
}

/// The arguments of a macro call: split at the commas that are not inside quotes or parentheses.
fn split_arguments(args: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut depth, mut quote, mut current) = (0i32, false, String::new());
    for c in args.chars() {
        match c {
            '"' => {
                quote = !quote;
                current.push(c);
            }
            '(' if !quote => {
                depth += 1;
                current.push(c);
            }
            ')' if !quote => {
                depth -= 1;
                current.push(c);
            }
            ',' if !quote && depth == 0 => {
                out.push(std::mem::take(&mut current).trim().to_string())
            }
            c => current.push(c),
        }
    }
    if !current.trim().is_empty() || !out.is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

/// `replace_words` without the parentheses.
fn replace_plain_words(text: &str, from: &[String], to: &[String]) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        match from.iter().position(|f| f == word).and_then(|i| to.get(i)) {
            Some(value) => out.push_str(value),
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

/// `$00 $01 $02` as `$00, $01, $02`: items with no comma between them. Pieces that are joined by
/// an operator (`1 + 2`) stay one item.
fn space_separated(args: &str) -> String {
    let is_operator = |c: char| "+-*/#^~|&<>(,:=!%".contains(c);
    let mut items: Vec<String> = Vec::new();
    let mut quote = false;
    let mut piece = String::new();
    let mut pieces: Vec<String> = Vec::new();
    for c in args.chars() {
        if c == '"' {
            quote = !quote;
        }
        if c.is_whitespace() && !quote {
            if !piece.is_empty() {
                pieces.push(std::mem::take(&mut piece));
            }
        } else {
            piece.push(c);
        }
    }
    if !piece.is_empty() {
        pieces.push(piece);
    }
    for p in pieces {
        let joins = items.last().is_some_and(|last| {
            last.ends_with(is_operator) && !last.ends_with(')')
                || p.starts_with(is_operator) && !p.starts_with('$') && !p.starts_with('%')
        });
        match items.last_mut() {
            Some(last) if joins => {
                last.push(' ');
                last.push_str(&p);
            }
            _ => items.push(p),
        }
    }
    items.join(", ")
}

/// Whether the `)` at the end of `text` closes the `(` it starts with.
fn closes_first_paren(text: &str) -> bool {
    let mut depth = 0;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1 == text.len() && text.starts_with('(');
                }
            }
            _ => {}
        }
    }
    false
}

impl Lowerer<'_> {
    /// `.INCBIN "file" [SKIP n] [READ n] [SWAP] [FSIZE name]`: the file's bytes, here.
    fn wla_incbin(&mut self, plain: &mut Plain, line: usize, args: &str, current: &str) {
        let id = plain.id;
        let args = args.trim();
        let Some(rest) = args.strip_prefix('"') else {
            self.wla_error(id, line, ".INCBIN needs a file name in quotes");
            return;
        };
        let (file, rest) = rest.split_once('"').unwrap_or((rest, ""));
        let (mut skip, mut read, mut swap, mut fsize) = (0usize, None, false, None);
        let mut words = rest.split_whitespace();
        while let Some(word) = words.next() {
            match word.to_ascii_lowercase().as_str() {
                "skip" | "read" => {
                    let value = words.next().unwrap_or("0");
                    let Some(n) = self.wla_value(id, line, value) else {
                        return;
                    };
                    if word.eq_ignore_ascii_case("skip") {
                        skip = n.max(0) as usize;
                    } else {
                        read = Some(n.max(0) as usize);
                    }
                }
                "swap" => swap = true,
                "fsize" => fsize = words.next().map(str::to_string),
                // `FILTER` and `TRIM`... are not read: said, not guessed.
                other => {
                    self.wla_error(id, line, format!(".INCBIN does not take `{other}` here"));
                    return;
                }
            }
        }
        let loaded = match self.loader.load(file, Some(current)) {
            Ok(loaded) => loaded,
            Err(e) => {
                let loc = self.wla_loc(id, line);
                self.error("E0004", e.to_string(), Some(loc));
                return;
            }
        };
        let bytes = loaded.bytes;
        if let Some(name) = fsize {
            // The size of the file itself, before SKIP and READ.
            self.wla_plain(plain, line, &format!("{name} = {}", bytes.len()));
        }
        let end = read.map_or(bytes.len(), |r| skip.saturating_add(r));
        if skip > bytes.len() || end > bytes.len() {
            self.wla_error(
                id,
                line,
                format!("`{}` has only {} byte(s)", loaded.name, bytes.len()),
            );
            return;
        }
        let mut data = bytes[skip..end].to_vec();
        if swap {
            for pair in data.as_chunks_mut::<2>().0 {
                pair.swap(0, 1);
            }
        }
        self.wla_item(plain, line, Item::Bytes(data), current);
    }
}
