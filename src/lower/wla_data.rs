//! WLA-DX data: `.INCBIN`, lists of data items and what a `.RAMSECTION` reserves.

use super::wla::{Plain, split_word};
use super::*;

impl Lowerer<'_> {
    /// `.INCBIN "file" [SKIP n] [READ n] [SWAP] [FSIZE name]`: the file's bytes, here.
    pub(super) fn wla_incbin(&mut self, plain: &mut Plain, line: usize, args: &str, current: &str) {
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

/// `$00 $01 $02` as `$00, $01, $02`: items with no comma between them. Pieces that are joined by
/// an operator (`1 + 2`) stay one item.
pub(super) fn space_separated(args: &str) -> String {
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

/// In a `.RAMSECTION` a data directive (with or without its dot) reserves space instead of
/// writing it: `db` one byte, `dw` two, `dl` three, `dd` four, `dsb n`, `dsw n`.
pub(super) fn ram_reservation(stmt: &str) -> Option<String> {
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
