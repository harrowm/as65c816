//! WLA-DX's data types: `.STRUCT`, `.ENUM`, `INSTANCEOF` in a `.RAMSECTION`, `.DSTRUCT`. Each member
//! becomes a constant (or, in RAM and in `.DSTRUCT`, an offset from a label); `a.b` is written
//! `a__b` for the native parser, which does not know the dot.

use super::wla::Plain;
use super::wla_size::Size;
use super::*;

/// A member of a struct, flattened: its full name (`nest1.testbyte1`, or the plain name when the
/// struct was imported without one), its offset and its size.
#[derive(Clone, Debug)]
pub(super) struct Member {
    name: String,
    offset: Size,
    size: Size,
}

#[derive(Clone, Debug, Default)]
pub(super) struct StructDef {
    members: Vec<Member>,
    size: Size,
}

/// The lines of a `.DSTRUCT ... VALUES` by member name.
type Values = Vec<(String, String)>;

/// What `.STRUCT`, `.ENUM` and `.DSTRUCT` have read so far.
#[derive(Default)]
pub(super) struct Types {
    structs: HashMap<String, StructDef>,
    /// The struct being defined: its name, members so far, size so far and `SIZE n`.
    open_struct: Option<(String, StructDef, Option<Size>)>,
    /// The enum being read: the next value, and whether it counts down.
    open_enum: Option<(i64, bool)>,
    /// A `.DSTRUCT ... VALUES` being read: the instance name, its struct and the lines by member.
    open_dstruct: Option<(String, String, Values)>,
    /// Names that contain a dot, written `a.b` in the source.
    pub(super) dotted: HashSet<String>,
}

/// The size of a data keyword (`db` 1, `dw` 2, `dl` 3, `dd` 4), or of `ds n`.
fn data_size(word: &str, count: &Size) -> Option<Size> {
    let unit = |n: u32| Size::Num(n);
    Some(match word.to_ascii_lowercase().as_str() {
        "db" | "byte" => unit(1),
        "dw" | "word" | "addr" => unit(2),
        "dl" | "long" => unit(3),
        "dd" | "dword" => unit(4),
        "dsb" | "ds" => count.clone(),
        "dsw" => times(count, 2),
        "dsl" => times(count, 3),
        "dsd" => times(count, 4),
        _ => return None,
    })
}

/// `count` units of `unit` bytes each.
fn times(count: &Size, unit: u32) -> Size {
    match count {
        Size::Num(n) => Size::Num(n * unit),
        Size::Sym(s) => Size::Sym(format!("({s}*{unit})")),
    }
}

/// An `INSTANCEOF` line: the instance name (none for the fields of the struct imported plain),
/// the struct and how many.
fn parse_instance(
    text: &str,
    eval: &mut dyn FnMut(&str) -> Option<i64>,
) -> Option<(Option<String>, String, u32)> {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .collect();
    let i = words
        .iter()
        .position(|w| w.eq_ignore_ascii_case("instanceof"))?;
    let of = words.get(i + 1)?.to_string();
    let count = match words.iter().position(|w| w.eq_ignore_ascii_case("count")) {
        Some(c) => eval(words.get(c + 1)?)? as u32,
        None => 1,
    };
    let name = (i > 0).then(|| words[0].trim_end_matches(':').to_string());
    Some((name, of, count))
}

impl Lowerer<'_> {
    fn wla_define_dotted(&mut self, name: &str) -> String {
        if name.contains('.') {
            self.wla.types.dotted.insert(name.to_string());
        }
        name.replace('.', "__")
    }

    /// The members a line adds, from the offset given: (members, size).
    fn wla_line_members(
        &mut self,
        plain: &Plain,
        line: usize,
        text: &str,
        offset: &Size,
    ) -> Option<(Vec<Member>, Size)> {
        let id = plain.id;
        let mut eval = |t: &str| self.wla_value(id, line, t);
        if let Some((name, of, count)) = parse_instance(text, &mut eval) {
            let Some(def) = self.wla.types.structs.get(&of).cloned() else {
                self.wla_error(id, line, format!("`{of}` is not a struct"));
                return None;
            };
            let mut members = Vec::new();
            for n in 0..count {
                let base = offset.add(&def.size.times(n));
                for m in &def.members {
                    // The first of several instances is the one the plain names refer to.
                    if n > 0 && name.is_some() {
                        continue;
                    }
                    let full = match &name {
                        Some(prefix) => format!("{prefix}.{}", m.name),
                        None => m.name.clone(),
                    };
                    members.push(Member {
                        name: full,
                        offset: base.add(&m.offset),
                        size: m.size.clone(),
                    });
                }
            }
            let total = def.size.times(count);
            if let Some(prefix) = &name {
                members.push(Member {
                    name: prefix.clone(),
                    offset: offset.clone(),
                    size: total.clone(),
                });
            }
            return Some((members, total));
        }
        let words: Vec<&str> = text.split_whitespace().collect();
        let (&name, &kind) = (words.first()?, words.get(1)?);
        // The count may be an expression with names that only the assembler can work out.
        let count = if words.len() > 2 {
            let written = words[2..].join(" ");
            let written = self.wla_substitute(&written);
            let known = self.wla_quiet_value(id, line, &written);
            Size::from_text(&written, known)
        } else {
            Size::Num(1)
        };
        let size = data_size(kind, &count)?;
        Some((
            vec![Member {
                name: name.trim_end_matches(':').to_string(),
                offset: offset.clone(),
                size: size.clone(),
            }],
            size,
        ))
    }

    /// A line while a struct, enum or `.DSTRUCT` is open. `true` if it was taken.
    pub(super) fn wla_type_line(
        &mut self,
        plain: &mut Plain,
        line: usize,
        raw: &str,
        current: &str,
    ) -> bool {
        let lower = raw.to_ascii_lowercase();
        if let Some((name, mut def, size)) = self.wla.types.open_struct.take() {
            if lower.starts_with(".endst") {
                if let Some(size) = size {
                    // (`SIZE n` pads the struct out to that size; the members may not be bigger.)
                    if let (Size::Num(a), Size::Num(b)) = (&def.size, &size)
                        && a > b
                    {
                        let id = plain.id;
                        self.wla_error(
                            id,
                            line,
                            format!(
                                ".STRUCT \"{name}\"'s calculated size is {a}, but explicitly given SIZE is {b} -> make SIZE larger!"
                            ),
                        );
                    }
                    def.size = match (&def.size, &size) {
                        (Size::Num(a), Size::Num(b)) => Size::Num(*a.max(b)),
                        _ => size,
                    };
                }
                let op = if def.size.num().is_some() { ":=" } else { "=" };
                self.wla_plain(plain, line, &format!("_sizeof_{name} {op} {}", def.size));
                // `struct.member` is the member's offset from the start of the struct.
                for m in &def.members {
                    let full = self.wla_define_dotted(&format!("{name}.{}", m.name));
                    let op = if m.offset.num().is_some() { ":=" } else { "=" };
                    self.wla_plain(plain, line, &format!("{full} {op} {}", m.offset));
                }
                self.wla.types.structs.insert(name, def);
            } else if let Some((members, added)) =
                self.wla_line_members(plain, line, raw, &def.size)
            {
                def.members.extend(members);
                def.size = def.size.add(&added);
                self.wla.types.open_struct = Some((name, def, size));
            } else {
                self.wla.types.open_struct = Some((name, def, size));
            }
            return true;
        }
        if let Some((mut next, down)) = self.wla.types.open_enum.take() {
            if lower.starts_with(".ende") {
                return true;
            }
            if let Some((members, size)) = self.wla_line_members(plain, line, raw, &Size::Num(0)) {
                let size = size.num().map_or(0, i64::from);
                if down {
                    next -= size;
                }
                for m in &members {
                    let name = self.wla_define_dotted(&m.name);
                    let (op, value) = match &m.offset {
                        Size::Num(o) => (":=", format!("{}", next + i64::from(*o))),
                        sym => ("=", format!("{next}+{sym}")),
                    };
                    self.wla_plain(plain, line, &format!("{name} {op} {value}"));
                }
                if !down {
                    next += size;
                }
            }
            self.wla.types.open_enum = Some((next, down));
            return true;
        }
        if let Some((name, of, mut values)) = self.wla.types.open_dstruct.take() {
            if lower.starts_with(".endst") {
                self.wla_emit_dstruct(plain, line, &name, &of, &values, current);
            } else {
                // `member: .db 1` or `member .db 1`
                let (member, rest) = split_member(raw);
                values.push((member, rest));
                self.wla.types.open_dstruct = Some((name, of, values));
            }
            return true;
        }
        false
    }

    /// `.STRUCT name [SIZE n]`, `.ENUM start [ASC|DESC] [EXPORT]`, `.DSTRUCT name INSTANCEOF type`.
    pub(super) fn wla_type_directive(
        &mut self,
        plain: &mut Plain,
        line: usize,
        word: &str,
        args: &str,
        current: &str,
    ) -> bool {
        let id = plain.id;
        match word {
            "struct" => {
                let words: Vec<&str> = args.split_whitespace().collect();
                let size = match words.iter().position(|w| w.eq_ignore_ascii_case("size")) {
                    Some(i) => words
                        .get(i + 1)
                        .and_then(|s| self.wla_value(id, line, s))
                        .map(|s| Size::Num(s as u32)),
                    None => None,
                };
                let name = words.first().copied().unwrap_or("").to_string();
                self.wla.types.open_struct = Some((name, StructDef::default(), size));
            }
            "enum" => {
                let words: Vec<&str> = args.split_whitespace().collect();
                let start = words
                    .first()
                    .and_then(|w| self.wla_value(id, line, w))
                    .unwrap_or(0);
                let down = words.iter().any(|w| w.eq_ignore_ascii_case("desc"));
                self.wla.types.open_enum = Some((start, down));
            }
            "dstruct" => {
                let words: Vec<&str> = args.split_whitespace().collect();
                let (name, of) = match words
                    .iter()
                    .position(|w| w.eq_ignore_ascii_case("instanceof"))
                {
                    Some(0) => (
                        String::new(),
                        words.get(1).copied().unwrap_or("").to_string(),
                    ),
                    Some(i) => (
                        words[0].to_string(),
                        words.get(i + 1).copied().unwrap_or("").to_string(),
                    ),
                    None => {
                        self.wla_error(id, line, "`.DSTRUCT` needs `INSTANCEOF`");
                        return true;
                    }
                };
                if words.iter().any(|w| w.eq_ignore_ascii_case("values")) {
                    self.wla.types.open_dstruct = Some((name, of, Vec::new()));
                } else {
                    self.wla_emit_dstruct(plain, line, &name, &of, &[], current);
                }
            }
            _ => return false,
        }
        true
    }

    fn wla_emit_dstruct(
        &mut self,
        plain: &mut Plain,
        line: usize,
        name: &str,
        of: &str,
        values: &[(String, String)],
        _current: &str,
    ) {
        let id = plain.id;
        let Some(def) = self.wla.types.structs.get(of).cloned() else {
            self.wla_error(id, line, format!("`{of}` is not a struct"));
            return;
        };
        if !name.is_empty() {
            self.wla_plain(plain, line, &format!("{name}:"));
        }
        let mut members = def.members.clone();
        members.sort_by_key(|m| m.offset.num().unwrap_or(u32::MAX));
        let mut at = Size::Num(0);
        for m in members.iter().filter(|m| !m.name.contains('.')) {
            if matches!((m.offset.num(), at.num()), (Some(o), Some(a)) if o < a) {
                continue;
            }
            if m.offset != at {
                self.wla_plain(plain, line, &format!("  .res {}", m.offset.sub(&at)));
            }
            if !name.is_empty() {
                let full = self.wla_define_dotted(&format!("{name}.{}", m.name));
                self.wla_plain(plain, line, &format!("{full} = {name} + {}", m.offset));
            }
            match values.iter().find(|(v, _)| *v == m.name) {
                Some((_, text)) => self.wla_statement_text(plain, line, text),
                None => self.wla_plain(plain, line, &format!("  .res {}", m.size)),
            }
            at = m.offset.add(&m.size);
        }
        if def.size != at
            && at
                .num()
                .is_none_or(|a| def.size.num().is_none_or(|d| d > a))
        {
            self.wla_plain(plain, line, &format!("  .res {}", def.size.sub(&at)));
        }
    }

    /// A reserved space in a RAM section for each member (the line was `name INSTANCEOF type`,
    /// `name db`...): the label and the members' addresses, then the space.
    pub(super) fn wla_ram_instance(&mut self, plain: &mut Plain, line: usize, stmt: &str) -> bool {
        let Some((members, size)) = self.wla_line_members(plain, line, stmt, &Size::Num(0)) else {
            return false;
        };
        for m in &members {
            let name = self.wla_define_dotted(&m.name);
            self.wla_plain(plain, line, &format!("{name} = * + {}", m.offset));
        }
        self.wla_plain(plain, line, &format!("  .res {size}"));
        true
    }
}

fn split_member(raw: &str) -> (String, String) {
    let raw = raw.trim();
    let end = raw
        .find(|c: char| c == ':' || c.is_whitespace())
        .unwrap_or(raw.len());
    let name = raw[..end].to_string();
    let rest = raw[end..].trim_start_matches(':').trim().to_string();
    (name, rest)
}
