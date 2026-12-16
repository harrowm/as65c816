//! WLA-DX's dialect: the front end. It reads a file a statement at a time (see [`super::text`]),
//! handles what only WLA-DX has (the memory map, banks, sections, `.DEFINE`s, its macro spelling)
//! and passes the rest on as plain native text: instructions, labels, data, conditionals.
//! The passes see `Item::Section` items for the memory side (see `crate::asm::sections`).

use super::text::{TextSyntax, logical_lines};
use super::wla_data::{ram_reservation, space_separated};
use super::wla_macro::split_arguments;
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
    pub(super) slot_size: u32,
    pub(super) default_slot: u32,
    pub(super) slots: Vec<Slot>,
    pub(super) in_memory_map: bool,
    /// `.ROMBANKMAP`: the size of each bank, in order (when given instead of `.ROMBANKSIZE`).
    pub(super) bank_list: Vec<u32>,
    pub(super) in_bank_map: bool,
    /// `.ASCIITABLE`: the mapping now in force, and whether its lines are being read.
    pub(super) ascii: super::wla_ascii::AsciiTable,
    pub(super) in_ascii: bool,
    /// `.TABLE`: the columns now in force, where `.DATA` and `.ROW` write.
    pub(super) table: Option<super::wla_table::Table>,
    /// Scopes handed out so far (sections and isolated macros each get their own).
    pub(super) scopes_made: usize,
    /// The kinds of label WLA-DX has, and which scope each is in.
    pub(super) labels: super::wla_labels::Labels,
    /// `ARG_NUMBER` and the rest have been defined.
    pub(super) arg_constants: bool,
    /// The size of the group of banks being described in `.ROMBANKMAP`.
    pub(super) group_size: u32,
    /// `.ROMBANKSIZE` and `.ROMBANKS`.
    pub(super) bank_size: u32,
    pub(super) banks: u32,
    /// The map has been given to the passes.
    pub(super) map_sent: bool,
    /// `.BASE` given before the map was complete.
    pub(super) pending_base: Option<u32>,
    /// Defines whose value is text (`.DEFINE NAME "abc"`), replaced where they appear.
    pub(super) text_defines: HashMap<String, String>,
    /// Macros: name to parameter names and body. They are expanded as text where they are called.
    pub(super) macros: HashMap<String, super::wla_macro_text::Macro>,
    /// How many times each macro has been called (the value of `\\@`), and how deep the expansion is.
    pub(super) macro_calls: HashMap<String, usize>,
    pub(super) macro_depth: usize,
    /// `.FUNCTION name(params) body`: expanded where it is called.
    pub(super) functions: HashMap<String, (Vec<String>, String)>,
    /// The SNES header being collected: map mode, speed, patches by file offset (text bytes).
    pub(super) snes: Snes,
    /// Which block (`.SNESHEADER`, `.SNESNATIVEVECTOR`...) is being read.
    pub(super) block: Option<Block>,
    /// `.STRUCT`, `.ENUM` and `.DSTRUCT`.
    pub(super) types: super::wla_types::Types,
    /// Inside a `.RAMSECTION`: data directives reserve space.
    pub(super) in_ram: bool,
    /// How many defines have been bound to a value the assembler gives (`.DEFINE w accu()`).
    pub(super) fresh_defines: usize,
    /// How many `.IF` blocks are open: the text is not read part by part inside one.
    pub(super) if_depth: usize,
    /// `.REPEAT` blocks being read, the innermost last.
    pub(super) repeats: Vec<Repeat>,
    /// The macro being read: its name and what is known of it so far.
    pub(super) open_macro: Option<(String, super::wla_macro_text::Macro)>,
    /// The defines that `.EXPORT` made visible to the other object files, by name.
    pub(super) exports: HashMap<String, i64>,
    /// Fractions the linker works out, which every object file sees.
    pub(super) linked: HashMap<String, String>,
    /// Exported names whose value names something defined later in the file.
    pub(super) pending_exports: Vec<String>,
    /// What this object file exports (numbers, and fractions as text): what the link phase
    /// collects to give the other files.
    pub(super) own: super::wla_object::FileLink,
    /// The names made symbols of the whole program in this object file.
    pub(super) globals: HashSet<String>,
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
        let lines = super::wla_macro_text::join_function_lines(logical_lines(&text, &SYNTAX));
        let mut plain = Plain {
            name: self.files[id.0 as usize].name.clone(),
            id,
            buf: String::new(),
            start: 0,
            cur: 0,
        };
        for (_, stmt) in &lines {
            if let Some(name) = super::wla_labels::local_label_name(stmt) {
                self.wla.labels.local_names.insert(name);
            }
        }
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

    pub(super) fn wla_loc(&self, id: FileId, line: usize) -> Loc {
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

    pub(super) fn wla_flush(&mut self, plain: &mut Plain, current: &str) {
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
    pub(super) fn wla_ensure_map(&mut self, plain: &mut Plain, line: usize, current: &str) {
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

    pub(super) fn wla_statement(
        &mut self,
        plain: &mut Plain,
        line: usize,
        raw: &str,
        current: &str,
    ) {
        let id = plain.id;
        let at_margin = !raw.starts_with(char::is_whitespace);
        let original = raw;
        let raw = raw.trim();
        // A `.REPEAT` being recorded takes every line up to its `.ENDR`, and plays them then.
        if !self.wla.repeats.is_empty() {
            let word = raw
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let top = self.wla.repeats.last_mut().expect("open");
            match word.as_str() {
                ".repeat" | ".rept" => top.nested += 1,
                ".endr" if top.nested == 0 => {
                    let done = self.wla.repeats.pop().expect("open");
                    for k in 0..done.count {
                        if let Some(name) = &done.name {
                            self.wla_plain(plain, line, &format!("{name} := {k}"));
                            self.wla_flush(plain, current);
                        }
                        for (at, text) in &done.body {
                            self.wla_statement(plain, *at, text, current);
                        }
                    }
                    return;
                }
                ".endr" => top.nested -= 1,
                _ => {}
            }
            top.body.push((line, original.trim_end().to_string()));
            return;
        }
        // A macro being recorded takes every line up to `.ENDM`.
        if let Some((_, mac)) = &mut self.wla.open_macro {
            if raw.to_ascii_lowercase().starts_with(".endm") {
                let (name, mac) = self.wla.open_macro.take().expect("open");
                self.wla.macros.insert(name, mac);
            } else {
                mac.body.push((line, original.trim_end().to_string()));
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
                    let count = n.unwrap_or(0);
                    if !(0..=0xffff).contains(&count) {
                        self.wla_error(id, line, format!("BANKS {count} is not a number of banks"));
                    } else {
                        let room = 0x1_0000 - self.wla.bank_list.len().min(0x1_0000);
                        let count = (count as usize).min(room);
                        self.wla.bank_list.extend(std::iter::repeat_n(size, count));
                    }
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
        // A label in front (`name:`, or `__` at the margin) is defined before the rest of the line
        // is read, which may refer to it (`__ .dw _b`).
        let mut raw = raw;
        let label = match label_end(raw) {
            Some(colon) => Some((raw[..colon].to_string(), raw[colon + 1..].trim())),
            None => {
                let (word, rest) = split_word(raw);
                (at_margin && word == "__").then(|| (word.to_string(), rest))
            }
        };
        if let Some((label, rest)) = label {
            let native = self.wla.labels.define(&label);
            self.wla_plain(plain, line, &format!("{native}:"));
            raw = rest;
            if raw.is_empty() {
                return;
            }
        }
        // `{expr}` (and `{%.1d{expr}}`) is worked out wherever it is.
        let braced;
        let raw = if raw.contains('{') {
            let mut value = |e: &str| self.wla_quiet_value(id, line, e);
            match super::wla_macro_text::replace_braces(raw, &mut value) {
                Ok(text) => {
                    braced = text;
                    braced.as_str()
                }
                Err(message) => {
                    self.wla_error(id, line, message);
                    return;
                }
            }
        } else {
            raw
        };
        // `.UNDEFINE NAME` names the define, so it is read before the defines are substituted.
        let lower = raw.to_ascii_lowercase();
        let word = lower.split_whitespace().next().unwrap_or("");
        if word.starts_with(".if") {
            self.wla.if_depth += 1;
        } else if word == ".endif" {
            self.wla.if_depth = self.wla.if_depth.saturating_sub(1);
        }
        if lower.starts_with(".undefine ") || lower.starts_with(".undef ") {
            let name = raw.split_whitespace().nth(1).unwrap_or("");
            // (A numeric define is a native constant, which stays.)
            self.wla.text_defines.remove(name);
            return;
        }
        // `.EXPORT NAME`: the name, not what it stands for.
        if lower.starts_with(".export ") {
            self.wla_export(plain, line, raw[".export ".len()..].trim());
            return;
        }
        // `.DEFINE NAME value`: the name is not itself replaced by what it stands for.
        for (prefix, redefine) in [
            (".define ", false),
            (".def ", false),
            (".equ ", false),
            (".redefine ", true),
            (".redef ", true),
        ] {
            if lower.starts_with(prefix) {
                self.wla_define(plain, line, &raw[prefix.len()..], current, redefine);
                return;
            }
        }
        // A macro call keeps the markers of its immediate arguments; any other line does not.
        let call_like = {
            let first = raw
                .split(|c: char| c.is_whitespace() || c == '(')
                .next()
                .unwrap_or("");
            self.wla.macros.contains_key(first) || lower.starts_with(".invoke")
        };
        let cleaned;
        let raw = if call_like {
            raw
        } else {
            cleaned = super::wla_macro_text::strip_immediate(raw);
            cleaned.as_str()
        };
        let substituted = self.wla_expand_functions(&self.wla_substitute(raw));
        let mut stmt = substituted.trim();
        if stmt.is_empty() {
            return;
        }
        // A word at the margin that is no instruction or macro, alone or before one, is a label
        // with no colon.
        if at_margin && !self.wla.in_ram {
            let (word, rest) = split_word(stmt);
            let (next, _) = split_word(rest.trim_start());
            // (`-` and `+` are unnamed labels.)
            let unnamed = !word.is_empty()
                && (word.bytes().all(|b| b == b'-') || word.bytes().all(|b| b == b'+'));
            if (word.bytes().all(is_word) || unnamed)
                && !word.as_bytes()[0].is_ascii_digit()
                && m65c816_isa::names::lookup(word).is_none()
                && !self.wla.macros.contains_key(word)
                && (rest.trim().is_empty()
                    || next.starts_with('.')
                    || m65c816_isa::names::lookup(next.split('.').next().unwrap_or("")).is_some()
                    || self.wla.macros.contains_key(next))
            {
                let native = self.wla.labels.define(word);
                self.wla_plain(plain, line, &format!("{native}:"));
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
        if let Some((name, inner)) = super::wla_macro_text::wrapped_call(stmt)
            && self.wla.macros.contains_key(name)
        {
            self.wla_call_macro(plain, line, name, inner, current);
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
    pub(super) fn wla_block_line(&mut self, id: FileId, line: usize, raw: &str, block: Block) {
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
    pub(super) fn wla_finish_header(&mut self, plain: &mut Plain, line: usize, current: &str) {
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

    pub(super) fn wla_memory_map_line(&mut self, id: FileId, line: usize, raw: &str) {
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

    pub(super) fn wla_directive(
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
            "macro" => match super::wla_macro_text::parse_header(args) {
                Ok((name, mac)) => self.wla.open_macro = Some((name, mac)),
                Err(message) => self.wla_error(id, line, format!("`.macro`: {message}")),
            },
            "invoke" => self.wla_invoke(plain, line, args, current),
            "elif" => self.wla_plain(plain, line, &format!(".elseif {args}")),
            // An error when the assembler gets to it (so not in a branch it does not take).
            "fail" => {
                let message = string_text(args).unwrap_or_else(|| ".FAIL".to_string());
                self.wla_plain(plain, line, &format!(".assert 0, error, \"{message}\""));
            }
            // `.ASSERT expression[, action]`: the action is `warning`, `error` (the default),
            // `ldwarning` or `lderror`; with one program the last two are the first two.
            "assert" => {
                let parts = split_arguments(args);
                let condition = parts.first().cloned().unwrap_or_default();
                let action = match parts.get(1).map(|a| a.to_ascii_lowercase()).as_deref() {
                    Some("warning" | "ldwarning") => "warning",
                    _ => "error",
                };
                self.wla_plain(
                    plain,
                    line,
                    &format!(".assert {condition}, {action}, \"assertion failed\""),
                );
            }
            // (WLA-DX has `.dd`; `.dword` is what its front end writes for it.)
            "dword" => self.wla_error(
                id,
                line,
                "unknown directive `.dword` (this language does not have it)",
            ),
            "db" | "byte" | "asc" | "ascii" | "dw" | "word" | "addr" | "dl" | "long" | "dd" => {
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
                let parts = count_and_value(args);
                match parts.as_slice() {
                    [n, v] => self.wla_plain(plain, line, &format!(".res {n}, {v}")),
                    _ => self.wla_error(id, line, format!("`.{word}` takes a count and a value")),
                }
            }
            "dbsin" | "dbcos" | "dwsin" | "dwcos" => {
                let wave = if word.ends_with("sin") {
                    super::wla_math::Wave::Sin
                } else {
                    super::wla_math::Wave::Cos
                };
                let parts: Vec<&str> = args.split(',').collect();
                match super::wla_math::table(wave, &parts) {
                    Ok(values) => {
                        let native = if word.starts_with("db") {
                            ".byte"
                        } else {
                            ".word"
                        };
                        let list: Vec<String> = values.iter().map(i64::to_string).collect();
                        self.wla_plain(plain, line, &format!("{native} {}", list.join(", ")));
                    }
                    Err(message) => self.wla_error(id, line, format!("`.{word}` {message}")),
                }
            }
            "table" => match super::wla_table::Table::parse(args) {
                Ok(table) => self.wla.table = Some(table),
                Err(message) => self.wla_error(id, line, format!("`.table`: {message}")),
            },
            "data" | "row" => {
                let values = split_arguments(args.trim_end_matches(','));
                let Some(table) = self.wla.table.as_mut() else {
                    self.wla_error(id, line, format!("`.{word}` needs a `.table` first"));
                    return;
                };
                match table.write(&values) {
                    Ok(lines) => {
                        for l in lines {
                            self.wla_plain(plain, line, &l);
                        }
                    }
                    Err(message) => self.wla_error(id, line, format!("`.{word}`: {message}")),
                }
            }
            "dsw" | "dsl" | "dsd" => {
                let parts = count_and_value(args);
                let native = match word {
                    "dsw" => ".word",
                    "dsl" => ".faraddr",
                    _ => ".dword",
                };
                match parts.as_slice() {
                    [n, v] => {
                        self.wla_plain(plain, line, &format!(".repeat {n}"));
                        self.wla_plain(plain, line, &format!("{native} {v}"));
                        self.wla_plain(plain, line, ".endrepeat");
                    }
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
            "rept" | "repeat" => {
                // `.REPEAT n INDEX name` counts with `name`; the block is read up to `.ENDR`.
                let (count, name) = match args.to_ascii_lowercase().find(" index ") {
                    Some(at) => (&args[..at], Some(args[at + 7..].trim().to_string())),
                    None => (args, None),
                };
                let count = self.wla_value(id, line, count.trim()).unwrap_or(0);
                self.wla.repeats.push(Repeat {
                    count,
                    name,
                    body: Vec::new(),
                    nested: 0,
                });
            }
            "incbin" => self.wla_incbin(plain, line, args, current),
            "if" | "ifdef" | "ifndef" | "else" | "endif" => {
                // `exists(NAME)` is true when the name is defined.
                let text = stmt.replace("exists(", ".defined(");
                self.wla_plain(plain, line, &text);
            }
            // Messages for the person at the terminal; they do not change the ROM.
            "print" | "printt" | "printv" => {}
            "accu" | "index" | "8bit" | "16bit" | "24bit" | "wdc" | "nowdc" => {
                self.wla_width(plain, line, word, args, current);
            }
            // The directives the front end writes for itself are not the user's to write.
            _ if crate::dialects::WLA_INTERNAL_ONLY.contains(&format!(".{word}").as_str()) => {
                self.wla_error(
                    id,
                    line,
                    format!("unknown directive `.{word}` (this language does not have it)"),
                );
            }
            _ => self.wla_plain(plain, line, stmt),
        }
    }

    /// `.ACCU n`, `.INDEX n`, `.8BIT`, `.16BIT`, `.24BIT`: widths and operand sizes.
    pub(super) fn wla_width(
        &mut self,
        plain: &mut Plain,
        line: usize,
        word: &str,
        args: &str,
        current: &str,
    ) {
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

    pub(super) fn wla_section(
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
        let mut banks: Option<Vec<u32>> = None;
        self.section_words(id, line, &mut decl, &mut banks, &words);
        // What the link file says about this section goes over what the source said.
        let rule = self
            .cache
            .plan
            .as_ref()
            .and_then(|p| p.section_rule(&decl.name, ram))
            .map(|r| r.words.clone());
        if let Some(rule) = rule {
            let rule: Vec<&str> = rule.iter().map(String::as_str).collect();
            let before = decl.kind.clone();
            self.section_words(id, line, &mut decl, &mut banks, &rule);
            // An `org` in the link file puts the section there, whatever its type was (unless the
            // rule gives it another).
            let says_type = rule.iter().any(|w| {
                matches!(
                    w.to_ascii_lowercase().as_str(),
                    "force"
                        | "free"
                        | "semifree"
                        | "semisubfree"
                        | "superfree"
                        | "semisuperfree"
                        | "overwrite"
                )
            });
            let moved = rule
                .iter()
                .any(|w| matches!(w.to_ascii_lowercase().as_str(), "org" | "orga"));
            if moved
                && !says_type
                && matches!(before, Kind::Free | Kind::SemiFree | Kind::SemiSubFree)
            {
                decl.kind = Kind::Force;
            }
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
        // The `_labels` of a section are its own: a new section starts a new scope for them.
        self.wla.scopes_made += 1;
        self.wla.labels.new_local_scope(self.wla.scopes_made);
    }
}

impl Lowerer<'_> {
    /// The parameters of a `.SECTION` (or of a link file's rule for one), applied to `decl`.
    fn section_words(
        &mut self,
        id: FileId,
        line: usize,
        decl: &mut SectionDecl,
        banks: &mut Option<Vec<u32>>,
        words: &[&str],
    ) {
        let mut i = 0;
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
                    *banks = words.get(i).map(|list| {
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
    }
}

/// The index of the colon that ends a leading label, if the statement starts with one.
pub(super) fn label_end(stmt: &str) -> Option<usize> {
    let end = stmt
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '@'))
        .unwrap_or(stmt.len());
    (end > 0 && stmt[end..].starts_with(':') && !stmt.starts_with(|c: char| c.is_ascii_digit()))
        .then_some(end)
}

/// The first word of a statement and the rest.
pub(super) fn split_word(text: &str) -> (&str, &str) {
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
    // A size on the operand (`$50.w`, `f(1).w + g(2).w`): the first goes on the mnemonic and all are
    // taken out.
    let mut suffix = None;
    let mut rest = String::new();
    let bytes = operand.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let is_suffix = bytes[i] == b'.'
            && i > 0
            && i + 1 < bytes.len()
            && matches!(bytes[i + 1].to_ascii_lowercase(), b'b' | b'w' | b'l')
            && bytes
                .get(i + 2)
                .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != b'_')
            && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b')');
        if is_suffix {
            let found = operand[i + 1..i + 2].to_ascii_lowercase();
            if suffix.is_none() {
                suffix = Some(found);
                // `(expr).w,X` is an expression in parentheses, not an indirect operand.
                if bytes[i - 1] == b')' && closes_first_paren(&operand[..i]) {
                    rest = format!("0+{rest}");
                }
            }
            i += 2;
        } else {
            let ch = operand[i..].chars().next().expect("in range");
            rest.push(ch);
            i += ch.len_utf8();
        }
    }
    if let Some(suffix) = suffix {
        return format!("{word}.{suffix} {rest}");
    }
    // `(expr),X` is an expression in parentheses indexed by X (there is no such indirect mode).
    let operand_trimmed = operand.trim_end();
    if operand_trimmed.len() > 3
        && operand_trimmed.as_bytes()[operand_trimmed.len() - 3..].eq_ignore_ascii_case(b"),x")
        && operand_trimmed.starts_with('(')
        && closes_first_paren(&operand_trimmed[..operand_trimmed.len() - 2])
    {
        return format!("{word} 0+{operand_trimmed}");
    }
    stmt.to_string()
}

pub(super) fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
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

impl Lowerer<'_> {}

/// A `.REPEAT` block that is being read.
pub(super) struct Repeat {
    pub count: i64,
    pub name: Option<String>,
    pub body: Vec<(usize, String)>,
    /// How many `.REPEAT`s inside it are open.
    pub nested: usize,
}

/// The text of a string written in quotes.
fn string_text(text: &str) -> Option<String> {
    let t = text.trim();
    t.strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .map(str::to_string)
}

/// The count and the value of `.DSB n, v` (or `.DSB n v`): split at a comma outside parentheses,
/// else at the space between two words.
fn count_and_value(args: &str) -> Vec<String> {
    let parts = split_arguments(args);
    if parts.len() == 1 {
        let words: Vec<&str> = parts[0].split_whitespace().collect();
        if words.len() >= 2 {
            return words.into_iter().map(str::to_string).collect();
        }
    }
    parts
}

#[cfg(test)]
mod label_end_tests {
    use super::label_end;

    #[test]
    fn a_leading_label_ends_at_its_colon() {
        assert_eq!(label_end("abc: nop"), Some(3));
        assert_eq!(label_end("a_b@c: x"), Some(5));
        assert_eq!(label_end("_x:"), Some(2));
        assert_eq!(label_end("A1:"), Some(2));
        // Not labels: no colon, a space first, a digit first, nothing before the colon.
        assert_eq!(label_end("abc nop"), None);
        assert_eq!(label_end("ab cd:"), None);
        assert_eq!(label_end("1a:"), None);
        assert_eq!(label_end(": nop"), None);
        assert_eq!(label_end(""), None);
        assert_eq!(label_end("a-b:"), None);
    }
}
