//! WLA-DX's `.ASCIITABLE`: the byte each character becomes in `.ASC` and `asc()`.
//!
//! Pure text and numbers, with no state of the lowerer, so it is tested on its own.

/// What each of the 256 characters is written as. Starts as the identity.
#[derive(Clone)]
pub(super) struct AsciiTable {
    map: [u8; 256],
}

impl Default for AsciiTable {
    fn default() -> Self {
        let mut map = [0u8; 256];
        for (i, slot) in map.iter_mut().enumerate() {
            *slot = i as u8;
        }
        AsciiTable { map }
    }
}

impl AsciiTable {
    /// One `MAP ...` line of the table: `MAP "A" = 5`, `MAP "A" TO "Z" = 0`, `MAP '\n' = $50`.
    /// `value` reads a number written in the text.
    pub(super) fn map_line(
        &mut self,
        line: &str,
        value: &mut dyn FnMut(&str) -> Option<i64>,
    ) -> Result<(), String> {
        let rest = line.trim();
        let rest = rest
            .get(..3)
            .filter(|w| w.eq_ignore_ascii_case("map"))
            .map(|_| rest[3..].trim_start())
            .ok_or_else(|| format!("`{line}` is not a MAP line"))?;
        let (from, rest) = char_literal(rest).ok_or("MAP needs a character")?;
        let rest = rest.trim_start();
        let (to, rest) = match rest.get(..2) {
            Some(w) if w.eq_ignore_ascii_case("to") => {
                let (last, rest) =
                    char_literal(rest[2..].trim_start()).ok_or("MAP ... TO needs a character")?;
                (last, rest.trim_start())
            }
            _ => (from, rest),
        };
        let number = rest.strip_prefix('=').ok_or("MAP needs `= value`")?.trim();
        let start = value(number).ok_or_else(|| format!("`{number}` is not a number"))?;
        if to < from {
            return Err("MAP ... TO goes backwards".to_string());
        }
        for (k, c) in (from..=to).enumerate() {
            self.map[usize::from(c)] = (start + k as i64) as u8;
        }
        Ok(())
    }

    /// The byte for a character.
    pub(super) fn byte(&self, c: u8) -> u8 {
        self.map[usize::from(c)]
    }

    /// `text` with every `asc(x)` whose `x` is a character or a number written out replaced by
    /// the byte it maps to. Other text is left as it is.
    pub(super) fn replace_calls(&self, text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = String::new();
        let mut i = 0;
        while i < text.len() {
            let is_call = text
                .get(i..i + 4)
                .is_some_and(|w| w.eq_ignore_ascii_case("asc("))
                && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'));
            if is_call && let Some(close) = text[i + 4..].find(')') {
                let inner = text[i + 4..i + 4 + close].trim();
                if let Some(c) = char_or_number(inner) {
                    out.push_str(&self.byte(c).to_string());
                    i += 4 + close + 1;
                    continue;
                }
            }
            let ch = text[i..].chars().next().expect("in range");
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }

    /// `.ASC` data: each string through the table; other items as they are.
    pub(super) fn translate_list(&self, args: &str) -> String {
        let mut out = String::new();
        let mut rest = args.trim();
        while !rest.is_empty() {
            if let Some(body) = rest.strip_prefix('"')
                && let Some(end) = body.find('"')
            {
                let bytes: Vec<String> = body[..end]
                    .bytes()
                    .map(|b| self.byte(b).to_string())
                    .collect();
                out.push_str(&bytes.join(","));
                rest = body[end + 1..].trim_start();
            } else {
                let end = rest.find(',').unwrap_or(rest.len());
                out.push_str(rest[..end].trim());
                rest = &rest[end..];
            }
            if let Some(more) = rest.strip_prefix(',') {
                rest = more.trim_start();
                if !rest.is_empty() {
                    out.push(',');
                }
            }
        }
        out
    }
}

/// A character written as `"a"` or `'a'`, with `\n`, `\t`, `\r`, `\0`, `\\` and `\'`/`\"`, and
/// the text after it.
fn char_literal(text: &str) -> Option<(u8, &str)> {
    let quote = *text.as_bytes().first()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let body = &text[1..];
    let (value, used) = match body.as_bytes() {
        [b'\\', escaped, ..] => (
            match escaped {
                b'n' => b'\n',
                b't' => b'\t',
                b'r' => b'\r',
                b'0' => 0,
                other => *other,
            },
            2,
        ),
        [c, ..] if *c != quote => (*c, 1),
        _ => return None,
    };
    (body.as_bytes().get(used) == Some(&quote)).then(|| (value, &body[used + 1..]))
}

/// A character in quotes, or a whole number (`10`, `$a`, `0b1010`, `%1010`).
fn char_or_number(text: &str) -> Option<u8> {
    if let Some((c, "")) = char_literal(text) {
        return Some(c);
    }
    let n = if let Some(h) = text.strip_prefix('$') {
        i64::from_str_radix(h, 16).ok()?
    } else if let Some(b) = text.strip_prefix("0b").or_else(|| text.strip_prefix('%')) {
        i64::from_str_radix(b, 2).ok()?
    } else {
        text.parse().ok()?
    };
    u8::try_from(n).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(text: &str) -> Option<i64> {
        text.strip_prefix('$')
            .map_or_else(|| text.parse().ok(), |h| i64::from_str_radix(h, 16).ok())
    }

    #[test]
    fn ranges_single_characters_and_escapes_are_mapped() {
        let mut t = AsciiTable::default();
        for l in [
            "MAP \"A\" TO \"Z\" = 0",
            "MAP \"I\" = $70",
            "map '\\n' = $50",
        ] {
            t.map_line(l, &mut number).unwrap();
        }
        assert_eq!(
            [t.byte(b'A'), t.byte(b'H'), t.byte(b'I'), t.byte(b'Z')],
            [0, 7, 0x70, 25]
        );
        assert_eq!(t.byte(b'\n'), 0x50);
        assert_eq!(t.byte(b'!'), b'!');
    }

    #[test]
    fn bad_lines_are_said() {
        let mut t = AsciiTable::default();
        for l in [
            "MAP",
            "MAP \"Z\" TO \"A\" = 0",
            "MAP \"A\" 3",
            "MAP \"A\" = x",
            "nope",
        ] {
            assert!(t.map_line(l, &mut number).is_err(), "{l}");
        }
    }

    #[test]
    fn asc_calls_take_characters_and_numbers_and_leave_the_rest() {
        let mut t = AsciiTable::default();
        t.map_line("MAP \"A\" = 9", &mut number).unwrap();
        assert_eq!(
            t.replace_calls("asc('A')+ASC(65)+asc($41)+asc(0b1000001)+asc(x)+basc('A')"),
            "9+9+9+9+asc(x)+basc('A')"
        );
    }

    #[test]
    fn asc_data_maps_strings_and_keeps_numbers() {
        let mut t = AsciiTable::default();
        t.map_line("MAP \"B\" = 1", &mut number).unwrap();
        assert_eq!(t.translate_list("\"AB\", 5, \"B\""), "65,1,5,1");
    }
}
