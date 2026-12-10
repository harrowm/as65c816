//! WLA-DX's `.TABLE`, `.DATA` and `.ROW`: a list of column types, then values written in them, over
//! and over. The column the next value goes in carries over from one `.DATA` to the next, and a
//! new `.TABLE` starts again.
//!
//! A string is a number (its characters, the first the most significant), written in the width of
//! the column: `"bc"` in a word column is `$6263`, so the bytes `63 62`.

/// One column: how many bytes a value takes, and how many values the column takes (`dsb 2`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Column {
    width: u8,
    values: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Table {
    columns: Vec<Column>,
    /// Which value of the row comes next.
    next: usize,
}

impl Table {
    /// `.TABLE byte, word, dsb 2, long`.
    pub(super) fn parse(args: &str) -> Result<Table, String> {
        let mut columns = Vec::new();
        for item in args.split(',') {
            let mut words = item.split_whitespace();
            let name = words.next().ok_or("an empty column")?.to_ascii_lowercase();
            let count = words.next();
            if words.next().is_some() {
                return Err(format!("`{}` is not a column", item.trim()));
            }
            let (width, takes_count) = match name.as_str() {
                "byte" | "byt" | "db" => (1, false),
                "word" | "dw" | "addr" => (2, false),
                "long" | "dl" => (3, false),
                "dword" | "dd" => (4, false),
                "dsb" | "ds" => (1, true),
                "dsw" => (2, true),
                "dsl" => (3, true),
                "dsd" => (4, true),
                other => return Err(format!("`{other}` is not a column type")),
            };
            let values = match (takes_count, count) {
                (false, None) => 1,
                (true, Some(n)) => n
                    .parse::<usize>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| format!("`{n}` is not a count"))?,
                (false, Some(_)) => return Err(format!("`{}` takes no count", item.trim())),
                (true, None) => return Err(format!("`{name}` needs a count")),
            };
            columns.push(Column { width, values });
        }
        Ok(Table { columns, next: 0 })
    }

    /// The native data lines for these values, going on from the column the last values ended in.
    pub(super) fn write(&mut self, values: &[String]) -> Result<Vec<String>, String> {
        let per_row: usize = self.columns.iter().map(|c| c.values).sum();
        let mut out = Vec::new();
        for value in values {
            let mut at = self.next % per_row;
            let column = self
                .columns
                .iter()
                .find(|c| {
                    if at < c.values {
                        true
                    } else {
                        at -= c.values;
                        false
                    }
                })
                .expect("the position is inside the row");
            self.next = (self.next + 1) % per_row;
            let directive = match column.width {
                1 => ".byte",
                2 => ".word",
                3 => ".faraddr",
                _ => ".dword",
            };
            out.push(format!("{directive} {}", number(value, column.width)?));
        }
        Ok(out)
    }
}

/// A value as native text: a string becomes the number its characters make.
fn number(value: &str, width: u8) -> Result<String, String> {
    let value = value.trim();
    let Some(text) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
        return Ok(value.to_string());
    };
    if text.is_empty() || text.len() > usize::from(width) {
        return Err(format!(
            "the string {value} does not fit in {width} byte(s)"
        ));
    }
    let n = text.bytes().fold(0u32, |n, b| (n << 8) | u32::from(b));
    Ok(format!("${n:X}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn columns_take_values_in_turn_and_carry_over_between_data_lines() {
        let mut t = Table::parse("byte, word").unwrap();
        let mut lines = t.write(&strings(&["1"])).unwrap();
        lines.extend(t.write(&strings(&["2", "3"])).unwrap());
        assert_eq!(lines, [".byte 1", ".word 2", ".byte 3"]);
    }

    #[test]
    fn a_counted_column_takes_that_many_values() {
        let mut t = Table::parse("dsb 2, long").unwrap();
        let lines = t.write(&strings(&["1", "2", "3", "4", "5", "6"])).unwrap();
        assert_eq!(
            lines,
            [
                ".byte 1",
                ".byte 2",
                ".faraddr 3",
                ".byte 4",
                ".byte 5",
                ".faraddr 6"
            ]
        );
    }

    #[test]
    fn a_string_is_a_number_with_the_first_character_on_top() {
        let mut t = Table::parse("byte, word, long").unwrap();
        let lines = t.write(&strings(&["\"a\"", "\"bc\"", "\"ijk\""])).unwrap();
        assert_eq!(lines, [".byte $61", ".word $6263", ".faraddr $696A6B"]);
        assert!(t.write(&strings(&["\"ab\""])).is_err());
    }

    #[test]
    fn bad_tables_are_said() {
        for bad in ["", "float", "byte 2", "dsb", "dsb 0", "dsb x", "byte byte"] {
            assert!(Table::parse(bad).is_err(), "{bad:?}");
        }
    }
}
