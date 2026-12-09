//! The line-oriented reading shared by the text front ends (asar's and WLA-DX's): what is a
//! comment, how a long statement is written over several lines, and where one line holds several
//! statements. A [`TextSyntax`] says which of these a language has; [`logical_lines`] applies it.
//!
//! (Control flow, defines and macros stay with each front end: their rules differ in every
//! detail, and sharing them would mean a flag for each difference.)

/// A statement and the (0-based) line it starts on.
pub(super) type Line = (usize, String);

/// What a text language has.
#[derive(Clone, Copy, Debug)]
pub(super) struct TextSyntax {
    /// `/* ... */` comments (they may cover several lines).
    pub block_comments: bool,
    /// `//` comments.
    pub slash_comments: bool,
    /// ` : ` between statements on one line.
    pub colon_separator: bool,
    /// A line that ends in `\` goes on with the next.
    pub backslash_continues: bool,
    /// A statement that ends in `,` goes on with the next line.
    pub comma_continues: bool,
    /// `;@xkas` is a statement written as a comment.
    pub comment_commands: bool,
}

/// A line without its `;` comment: a `;` outside quotes starts one.
pub(super) fn code_of(line: &str) -> &str {
    let mut quote = false;
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => quote = !quote,
            '\\' if quote => {
                chars.next();
            }
            '\'' if !quote => {
                // A character constant: `';'` has no comment in it.
                let mut ahead = line[i + 1..].chars();
                match (ahead.next(), ahead.next(), ahead.next()) {
                    (Some('\\'), Some(_), Some('\'')) => {
                        chars.nth(2);
                    }
                    (Some(c), Some('\''), _) if c != '\\' => {
                        chars.nth(1);
                    }
                    _ => {}
                }
            }
            ';' if !quote => return &line[..i],
            _ => {}
        }
    }
    line
}

/// Split a line at ` : ` (a colon with a blank, or the end of the line, on each side).
pub(super) fn statements_of(code: &str) -> Vec<String> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let (mut start, mut quote) = (0, false);
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => quote = !quote,
            b'\\' if quote => i += 1,
            b':' if !quote => {
                let before = i == 0 || bytes[i - 1].is_ascii_whitespace();
                let after = i + 1 >= bytes.len() || bytes[i + 1].is_ascii_whitespace();
                if before && after {
                    out.push(code[start..i].trim().to_string());
                    start = i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    out.push(code[start..].trim().to_string());
    out.retain(|s| !s.is_empty());
    out
}

/// A line without its `//` comment (outside quotes).
fn cut_slashes(line: &str) -> String {
    let mut quote = false;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => quote = !quote,
            b'\\' if quote => i += 1,
            b'/' if !quote && bytes.get(i + 1) == Some(&b'/') => return line[..i].to_string(),
            _ => {}
        }
        i += 1;
    }
    line.to_string()
}

/// Take `/* ... */` comments out of a text, keeping the line breaks so that line numbers stay
/// right. Quotes are respected.
fn strip_block_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut quote, mut depth) = (false, 0usize);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if depth > 0 {
            match c {
                '*' if chars.peek() == Some(&'/') => {
                    chars.next();
                    depth -= 1;
                }
                '/' if chars.peek() == Some(&'*') => {
                    chars.next();
                    depth += 1;
                }
                '\n' => out.push('\n'),
                _ => {}
            }
            continue;
        }
        match c {
            '"' => {
                quote = !quote;
                out.push(c);
            }
            '\\' if quote => {
                out.push(c);
                out.extend(chars.next());
            }
            ';' if !quote => {
                // A `;` comment runs to the end of the line, and may hide a `/*`.
                out.push(c);
                for n in chars.by_ref() {
                    out.push(n);
                    if n == '\n' {
                        break;
                    }
                }
            }
            '/' if !quote && chars.peek() == Some(&'*') => {
                chars.next();
                depth = 1;
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

/// The statements of a text, each with the line it starts on.
pub(super) fn logical_lines(text: &str, syntax: &TextSyntax) -> Vec<Line> {
    let stripped;
    let text = if syntax.block_comments {
        stripped = strip_block_comments(text);
        stripped.as_str()
    } else {
        text
    };
    let mut stmts: Vec<Line> = Vec::new();
    let mut pending: Option<Line> = None;
    let mut joined: Option<(usize, String)> = None;
    for (n, raw) in text.lines().enumerate() {
        let cut;
        let raw = if syntax.slash_comments {
            cut = cut_slashes(raw);
            cut.as_str()
        } else {
            raw
        };
        let code = match raw.trim_start().strip_prefix(";@") {
            Some(command)
                if syntax.comment_commands && command.trim().eq_ignore_ascii_case("xkas") =>
            {
                command.trim()
            }
            _ => code_of(raw),
        };
        let owned;
        let mut code = code;
        let start = joined.as_ref().map_or(n, |(s, _)| *s);
        if let Some((_, head)) = joined.take() {
            owned = format!("{head}{code}");
            code = &owned;
        }
        if syntax.backslash_continues
            && let Some(stem) = code.trim_end().strip_suffix('\\')
        {
            joined = Some((start, stem.to_string()));
            continue;
        }
        let n = start;
        let mut parts = if syntax.colon_separator {
            statements_of(code)
        } else {
            let t = code.trim();
            if t.is_empty() {
                Vec::new()
            } else {
                vec![t.to_string()]
            }
        };
        if syntax.comma_continues {
            if let Some((line, mut head)) = pending.take() {
                head.push(' ');
                head.push_str(parts.first().map_or("", String::as_str));
                if !parts.is_empty() {
                    parts.remove(0);
                }
                parts.insert(0, head);
                if let Some(last) = parts.first().cloned()
                    && last.ends_with(',')
                    && parts.len() == 1
                {
                    pending = Some((line, last));
                    continue;
                }
                stmts.push((line, parts.remove(0)));
            } else if parts.len() == 1 && parts[0].ends_with(',') {
                pending = Some((n, parts.remove(0)));
                continue;
            }
        }
        stmts.extend(parts.into_iter().map(|p| (n, p)));
    }
    if let Some(last) = pending {
        stmts.push(last);
    }
    stmts
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASAR: TextSyntax = TextSyntax {
        block_comments: false,
        slash_comments: false,
        colon_separator: true,
        backslash_continues: true,
        comma_continues: true,
        comment_commands: true,
    };
    const PLAIN: TextSyntax = TextSyntax {
        block_comments: true,
        slash_comments: true,
        colon_separator: false,
        backslash_continues: false,
        comma_continues: false,
        comment_commands: false,
    };

    fn texts(lines: Vec<Line>) -> Vec<(usize, String)> {
        lines
    }

    #[test]
    fn comments_stop_at_semicolons_outside_quotes_and_character_constants() {
        assert_eq!(code_of("lda #1 ; note"), "lda #1 ");
        assert_eq!(code_of("db \"a;b\" ; x"), "db \"a;b\" ");
        assert_eq!(code_of("lda #';' ; x"), "lda #';' ");
    }

    #[test]
    fn asar_lines_split_join_and_continue() {
        let lines = texts(logical_lines(
            "lda #1 : sta $10 ; c\nfoo \\\n  bar\ndb 1,\n 2\n;@xkas\n",
            &ASAR,
        ));
        assert_eq!(
            lines,
            vec![
                (0, "lda #1".to_string()),
                (0, "sta $10".to_string()),
                (1, "foo   bar".to_string()),
                (3, "db 1, 2".to_string()),
                (5, "xkas".to_string()),
            ]
        );
    }

    #[test]
    fn a_plain_syntax_keeps_the_colon_backslash_and_comma_alone() {
        let lines = logical_lines("a: b\nmac \\1,\n  x\n", &PLAIN);
        assert_eq!(
            lines,
            vec![
                (0, "a: b".to_string()),
                (1, "mac \\1,".to_string()),
                (2, "x".to_string()),
            ]
        );
    }

    #[test]
    fn slash_comments_end_the_line_outside_quotes() {
        let lines = logical_lines("a // x\n.db \"//\" // y\nb ; // z", &PLAIN);
        assert_eq!(
            lines,
            vec![
                (0, "a".to_string()),
                (1, ".db \"//\"".to_string()),
                (2, "b".to_string()),
            ]
        );
    }

    #[test]
    fn block_comments_keep_the_line_numbers_and_respect_quotes_and_semicolons() {
        let lines = logical_lines(
            "a /* one\ntwo */ b\n.db \"/*\" ; /* not a comment start\nc\n/* x /* nested */ y */ d",
            &PLAIN,
        );
        assert_eq!(
            lines,
            vec![
                (0, "a".to_string()),
                (1, "b".to_string()),
                (2, ".db \"/*\"".to_string()),
                (3, "c".to_string()),
                (4, "d".to_string()),
            ]
        );
    }
}
