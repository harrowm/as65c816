//! A source formatter: one style, applied to the syntax tree, never changing what the code means.
//!
//! * labels and `name = value` start in column 0; instructions and directives are indented 4,
//!   and 4 more for each `repeat`, `if` or `while` they are inside (`else` and `elseif` are level
//!   with their `if`); a `macro`, `struct`, `union` or `enum` starts in column 0 with its body
//!   (the members, for the last three) indented 4;
//! * mnemonics and directives in lower case (names the assembler does not know, such as macros,
//!   keep their case);
//! * no spaces inside an operand around `,` `(` `)` `[` `]`; directive arguments are
//!   separated by `, `; a space is kept (as one) where the writer put one between other tokens;
//! * trailing comments start at column 32 (or two spaces after longer code);
//! * more than one blank line in a row becomes one; line ends become `\n`, with one at the end.
//!
//! Between a comment line `; fmt: off` and one `; fmt: on`, nothing is changed at all: for data
//! tables laid out by hand.
//!
//! A line with a syntax error is left as it was (only its trailing spaces are removed).

use m65c816_isa::names;
use m65c816_isa::opcodes::{Mode, opcode_for};
use rowan::NodeOrToken;

use crate::arch::Arch;
use crate::parser::parse;
use crate::syntax::{SyntaxKind, SyntaxNode, SyntaxToken};

const INDENT: &str = "    ";
/// The column a trailing comment starts in (counting from 0), when the code is shorter.
pub const COMMENT_COLUMN: usize = 32;

/// Format a whole source file.
pub fn format_source(text: &str) -> String {
    let parsed = parse(text);
    let root = parsed.syntax();
    let mut out = String::new();
    let mut blank_run = 0;
    let mut arch = Arch::W65816;
    // How many blocks (`repeat`, `if`...) the line is inside.
    let mut depth = 0usize;
    // For each open block: is it a `struct`, `union` or `enum`, whose members are labels?
    let mut data_block: Vec<bool> = Vec::new();
    // Inside a macro definition, whose body keeps its own indent whatever it contains?
    let mut in_macro = false;
    // Inside `; fmt: off` ... `; fmt: on`: lines are copied as they are.
    let mut off = false;
    let lines: Vec<SyntaxNode> = root.children().collect();
    let widths = member_label_widths(&lines);
    for (index, line) in lines.into_iter().enumerate() {
        match format_switch(&line) {
            Some(false) if !off => {
                // The marker line itself is formatted, then nothing is until the next marker.
                off = true;
            }
            Some(true) if off => {
                off = false;
                out.push_str(line.text().to_string().trim_end_matches(['\r', '\n']));
                out.push('\n');
                blank_run = 0;
                continue;
            }
            _ => {}
        }
        if off && format_switch(&line) != Some(false) {
            out.push_str(line.text().to_string().trim_end_matches(['\r', '\n']));
            out.push('\n');
            blank_run = 0;
            continue;
        }
        if let Some(found) = arch_directive(&line) {
            arch = found;
        }
        let had_error = line
            .descendants()
            .any(|n| n.kind() == SyntaxKind::ErrorNode);
        let mut formatted = if had_error {
            raw_statement(&line)
        } else {
            format_line(&line, arch, widths[index])
        };
        if !had_error || formatted.starts_with(INDENT) {
            let (before, after) = block_change(&formatted);
            if ends_data_block(&formatted) {
                data_block.pop();
            }
            depth = depth.saturating_sub(before);
            let member = data_block.last() == Some(&true)
                && (before, after) == (0, 0)
                && !is_macro_edge(&formatted)
                && !formatted.is_empty()
                && !formatted.starts_with(char::is_whitespace)
                && line.children().any(|c| c.kind() == SyntaxKind::Label);
            let comment = line
                .children_with_tokens()
                .filter_map(NodeOrToken::into_token)
                .find(|t| t.kind() == SyntaxKind::Comment)
                .map(|t| t.text().trim_end().to_string());
            let word = statement_word(&formatted);
            let edge = is_macro_edge(&formatted)
                && (!in_macro || matches!(word.as_str(), "endmacro" | "endmac"));
            match word.as_str() {
                "macro" | "mac" => in_macro = true,
                "endmacro" | "endmac" => in_macro = false,
                _ => {}
            }
            if edge && formatted.starts_with(INDENT) {
                let mut text = formatted.trim_start_matches(INDENT).to_string();
                // The comment keeps its column: it was lined up before the indent came off.
                if let Some(c) = comment.clone()
                    && let Some(at) = text.strip_suffix(&c).map(str::len)
                {
                    let code = text[..at].trim_end().to_string();
                    let width = code.chars().count();
                    let pad = if width < COMMENT_COLUMN - 1 {
                        COMMENT_COLUMN - width
                    } else {
                        2
                    };
                    text = format!("{code}{}{c}", " ".repeat(pad));
                }
                formatted = format!("{}{text}", INDENT.repeat(depth));
            } else if (depth > 0 || in_macro)
                && !formatted.is_empty()
                && !formatted.starts_with(char::is_whitespace)
                && !formatted.starts_with(';')
                && !formatted.contains('\n')
                && line.children().any(|c| c.kind() == SyntaxKind::Assign)
            {
                // A `name = value` or `name .set value` is at the left edge on its own, but inside
                // a block or a macro it is a statement like the rest.
                formatted = indent_keeping_comment(&formatted, depth + 1, comment.as_deref());
            } else if member {
                // (The statements inside a block already have one indent of their own.)
                formatted = indent_keeping_comment(&formatted, depth + 1, comment.as_deref());
            } else if formatted.starts_with(INDENT) {
                formatted = indent_keeping_comment(&formatted, depth, comment.as_deref());
            } else if let Some((label, body)) = formatted.split_once('\n') {
                // A label on its own line, then the statement that opens a block.
                formatted = format!(
                    "{label}\n{}",
                    indent_keeping_comment(body, depth, comment.as_deref())
                );
            }
            depth += after;
            if opens_data_block(&formatted) {
                data_block.push(true);
            }
        }
        if formatted.is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        out.push_str(&formatted);
        out.push('\n');
    }
    // A file ends with one newline, and not with blank lines.
    let trimmed = out.trim_end_matches('\n');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}\n")
    }
}

/// `Some(false)` for a line that is only the comment `; fmt: off`, `Some(true)` for `; fmt: on`.
fn format_switch(line: &SyntaxNode) -> Option<bool> {
    let mut comment = None;
    for token in line.children_with_tokens() {
        match token {
            NodeOrToken::Token(t) if t.kind() == SyntaxKind::Comment => comment = Some(t),
            NodeOrToken::Token(t)
                if matches!(t.kind(), SyntaxKind::Whitespace | SyntaxKind::Newline) => {}
            NodeOrToken::Node(n) if n.text().to_string().trim().is_empty() => {}
            _ => return None,
        }
    }
    let text = comment?
        .text()
        .trim_start_matches(';')
        .trim()
        .to_ascii_lowercase();
    match text.as_str() {
        "fmt: off" => Some(false),
        "fmt: on" => Some(true),
        _ => None,
    }
}

/// For each line: if it is a member of a `struct`, `union` or `enum`, how wide its label column is,
/// so that the members of one block line up (the longest label and a space).
fn member_label_widths(lines: &[SyntaxNode]) -> Vec<Option<usize>> {
    let mut widths = vec![None; lines.len()];
    let mut start = None;
    let mut longest = 0;
    for (i, line) in lines.iter().enumerate() {
        let text = line.text().to_string();
        if start.is_none() && opens_data_block(text.trim_end()) {
            start = Some(i + 1);
            longest = 0;
        } else if start.is_some() && ends_data_block(&text) {
            for w in &mut widths[start.take().unwrap_or(i)..i] {
                if w.is_some() {
                    *w = Some(longest + 1);
                }
            }
        } else if start.is_some()
            && let Some(label) = line.children().find(|c| c.kind() == SyntaxKind::Label)
        {
            let name = join(leaves(&label), false, false, false);
            longest = longest.max(name.len());
            widths[i] = Some(0);
        }
    }
    widths
}

/// `text` with `levels` more indents in front. A trailing comment that was lined up at its column
/// stays there: the spaces before it give up as many as the indent took (but keep two).
fn indent_keeping_comment(text: &str, levels: usize, comment: Option<&str>) -> String {
    let extra = INDENT.len() * levels;
    let mut body = text.to_string();
    if let Some(c) = comment
        && let Some(at) = body.strip_suffix(c).map(str::len)
    {
        let gap = body[..at].len() - body[..at].trim_end_matches(' ').len();
        let give = extra.min(gap.saturating_sub(2));
        body.replace_range(at - give..at, "");
    }
    format!("{}{body}", " ".repeat(extra))
}

/// The first word of a line's statement (after a label), lower case, without a dot.
fn statement_word(line: &str) -> String {
    let line = line.trim_start();
    let line = match line.split_once(':') {
        Some((name, rest)) if !name.is_empty() && !name.contains(char::is_whitespace) => rest,
        _ => line,
    };
    line.trim_start()
        .trim_start_matches('.')
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect::<String>()
        .to_ascii_lowercase()
}

/// The statements written at the left edge: definitions (`macro`, `struct`, `union`, `enum` and
/// their ends) and the directives that say where things go or what they are called.
const EDGE_WORDS: &[&str] = &[
    "macro",
    "mac",
    "endmacro",
    "endmac",
    "struct",
    "union",
    "enum",
    "endstruct",
    "endunion",
    "endenum",
    "segment",
    "code",
    "data",
    "rodata",
    "bss",
    "zeropage",
    "define",
    "macpack",
    "setcpu",
    "include",
    "assert",
];

/// Is the line the start or the end of a definition (a `macro`, `struct`, `union` or `enum`), or one
/// of the directives that say where things go or what they are called (`segment`, `code`, `data`,
/// `rodata`, `bss`, `zeropage`, `define`, `macpack`, `setcpu`, `include`, `assert`)? Those are written at the
/// left edge; a definition has its body one indent in. None of them is a nested block.
fn is_macro_edge(line: &str) -> bool {
    let line = line.trim_start();
    let line = match line.split_once(':') {
        Some((name, rest)) if !name.is_empty() && !name.contains(char::is_whitespace) => rest,
        _ => line,
    };
    let word: String = line
        .trim_start()
        .trim_start_matches('.')
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect::<String>()
        .to_ascii_lowercase();
    EDGE_WORDS.contains(&word.as_str())
}

/// Does the line end a `struct`, `union` or `enum`?
fn ends_data_block(line: &str) -> bool {
    let word: String = line
        .trim_start()
        .trim_start_matches('.')
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(word.as_str(), "endstruct" | "endunion" | "endenum")
}

/// Does the line open a `struct`, `union` or `enum`?
fn opens_data_block(line: &str) -> bool {
    let line = line.trim_start();
    let line = match line.split_once(':') {
        Some((name, rest)) if !name.is_empty() && !name.contains(char::is_whitespace) => rest,
        _ => line,
    };
    let word: String = line
        .trim_start()
        .trim_start_matches('.')
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(word.as_str(), "struct" | "union" | "enum")
}

/// How a formatted line changes the nesting: how many levels it steps back before it (a line that
/// ends a block, or `else`), and how many it opens after it.
fn block_change(line: &str) -> (usize, usize) {
    // `Label: repeat 4, i`: the statement is what comes after the label.
    let line = line.trim_start();
    let line = match line.split_once(':') {
        Some((name, rest))
            if !name.is_empty()
                && !name.contains(char::is_whitespace)
                && !rest.starts_with('=')
                && !rest.trim().is_empty() =>
        {
            rest
        }
        _ => line,
    };
    let word: String = line
        .trim_start()
        .trim_start_matches('.')
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect::<String>()
        .to_ascii_lowercase();
    match word.as_str() {
        "endif" | "endrepeat" | "endrep" | "endwhile" | "endrept" => (1, 0),
        "else" | "elseif" | "elif" => (1, 1),
        "repeat" | "rept" | "while" => (0, 1),
        "if" | "ifdef" | "ifndef" | "ifblank" | "ifnblank" | "ifconst" | "ifnconst" | "ifref"
        | "ifnref" | "ifp02" | "ifp816" | "ifpc02" | "ifpsc02" | "ifp4510" => (0, 1),
        _ => (0, 0),
    }
}

/// The CPU a `.arch name` line selects.
fn arch_directive(line: &SyntaxNode) -> Option<Arch> {
    let directive = line
        .children()
        .find(|n| n.kind() == SyntaxKind::Directive)?;
    let text = directive.text().to_string();
    let rest = text
        .trim()
        .strip_prefix(".arch")
        .or_else(|| text.trim().strip_prefix(".ARCH"))?;
    Arch::parse(rest.trim())
}

fn raw_line(line: &SyntaxNode) -> String {
    line.text().to_string().trim_end().to_string()
}

/// A line the formatter does not understand (it calls a `define`d function, say): its text is kept
/// as written, but it is indented like the lines around it.
fn raw_statement(line: &SyntaxNode) -> String {
    let text = raw_line(line);
    if text.starts_with(char::is_whitespace) && !text.trim().is_empty() {
        format!("{INDENT}{}", text.trim_start())
    } else {
        text
    }
}

fn leaves(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
}

/// Join tokens, keeping a single space only where the writer had whitespace and it is not next to
/// a bracket or comma. `comma_space`: write `, ` after every comma. `registers`: `x`, `y` and `s`
/// after a comma are index registers; and, if `accumulator` too, a lone `a` is the accumulator.
/// (Anywhere else those letters are symbols, and symbols are case-sensitive: leave them.)
fn join(
    tokens: impl Iterator<Item = SyntaxToken>,
    comma_space: bool,
    registers: bool,
    accumulator: bool,
) -> String {
    use SyntaxKind::*;
    let tokens: Vec<SyntaxToken> = tokens.collect();
    let significant = tokens.iter().filter(|t| t.kind() != Whitespace).count();
    let mut out = String::new();
    let mut previous: Option<SyntaxKind> = None;
    let mut space = false;
    for token in tokens {
        let kind = token.kind();
        if kind == Whitespace {
            space = true;
            continue;
        }
        if let Some(p) = previous {
            let glued = matches!(kind, Comma | RParen | RBracket)
                || matches!(p, LParen | LBracket | Hash)
                || (p == Comma && !comma_space);
            if (p == Comma && comma_space) || (space && !glued) {
                out.push(' ');
            }
        }
        let text = token.text();
        // `,X` `,Y` `,S` and a lone `A` are registers: always lower case.
        let register = registers
            && kind == Ident
            && (previous == Some(Comma)
                && matches!(text.to_ascii_lowercase().as_str(), "x" | "y" | "s")
                || accumulator
                    && previous.is_none()
                    && significant == 1
                    && text.eq_ignore_ascii_case("a"));
        if register {
            out.push_str(&text.to_ascii_lowercase());
        } else {
            out.push_str(text);
        }
        previous = Some(kind);
        space = false;
    }
    out
}

fn format_line(line: &SyntaxNode, arch: Arch, label_width: Option<usize>) -> String {
    use SyntaxKind::*;
    let mut label = String::new();
    let mut body = String::new();
    let mut assign = false;
    let mut comment = None;
    for child in line.children_with_tokens() {
        match child {
            NodeOrToken::Node(node) => match node.kind() {
                Label => label = join(leaves(&node), false, false, false),
                Assign => {
                    assign = true;
                    body = format_assign(&node);
                }
                Instruction => body = format_instruction(&node, arch),
                Directive => body = format_directive(&node),
                _ => {}
            },
            NodeOrToken::Token(token) if token.kind() == Comment => {
                comment = Some(token.text().trim_end().to_string());
            }
            NodeOrToken::Token(_) => {}
        }
    }

    let mut code = if assign {
        body // `name = value` starts in column 0
    } else if label.is_empty() && body.is_empty() {
        String::new()
    } else if body.is_empty() {
        label
    } else if label.is_empty() {
        format!("{INDENT}{body}")
    } else if block_change(&body) == (0, 1) {
        // A label in front of `repeat`, `if`...: the label is a line of its own, so that the block
        // lines up like any other.
        format!("{label}\n{INDENT}{body}")
    } else {
        // `label: code` — the code starts at column 4, or after a space if the label is longer.
        format!(
            "{label:<width$}{body}",
            width = label_width.unwrap_or(label.len() + 1).max(INDENT.len())
        )
    };
    if let Some(comment) = comment {
        if code.is_empty() {
            // A comment on its own line: keep it in column 0 if the writer did, else indent it.
            let indented = line.first_token().is_some_and(|t| t.kind() == Whitespace);
            code = if indented {
                format!("{INDENT}{comment}")
            } else {
                comment
            };
        } else {
            let width = code.rsplit('\n').next().map_or(0, |l| l.chars().count());
            let pad = if width < COMMENT_COLUMN - 1 {
                COMMENT_COLUMN - width
            } else {
                2
            };
            code = format!("{code}{}{comment}", " ".repeat(pad));
        }
    }
    code
}

fn format_assign(node: &SyntaxNode) -> String {
    use SyntaxKind::*;
    let all: Vec<SyntaxToken> = leaves(node).collect();
    let mut significant = all
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind() != Whitespace);
    let name = significant
        .next()
        .map(|(_, t)| t.text().to_string())
        .unwrap_or_default();
    // `=`, `:=`, `.set` or `.equ`; the value is what follows it, with its spacing kept.
    let Some((at, op)) = significant.next() else {
        return name;
    };
    let rest = join(all[at + 1..].iter().cloned(), false, false, false);
    format!(
        "{name} {} {}",
        op.text().to_ascii_lowercase(),
        rest.trim_start()
    )
}

/// Lower-case `text` if it names a real instruction.
fn mnemonic_case(text: &str) -> String {
    if names::lookup(text).is_some() {
        text.to_ascii_lowercase()
    } else {
        text.to_string()
    }
}

/// An instruction of the SPC700 or the Super FX: the mnemonic in lower case, the operands
/// separated by a bare comma, registers in lower case. (Symbols keep their case.)
fn format_other(node: &SyntaxNode, arch: Arch) -> Option<String> {
    use SyntaxKind::*;
    let mut tokens = leaves(node);
    let name = tokens.find(|t| t.kind() == Ident)?;
    let mut head = if arch.has_mnemonic(name.text()) {
        name.text().to_ascii_lowercase()
    } else {
        name.text().to_string()
    };
    let mut raw = String::new();
    for token in tokens {
        if raw.is_empty() && token.kind() == DotIdent {
            head.push_str(&token.text().to_ascii_lowercase());
        } else {
            raw.push_str(token.text());
        }
    }
    let operands: Vec<String> = split_top_level(raw.trim())
        .into_iter()
        .map(|piece| {
            let piece = piece.trim();
            let tight: String = piece.chars().filter(|c| !c.is_whitespace()).collect();
            if arch.is_register_text(&tight) {
                tight.to_ascii_lowercase()
            } else {
                lower_index(piece)
            }
        })
        .collect();
    let operand = operands.join(",");
    Some(if operand.is_empty() {
        head
    } else {
        format!("{head} {operand}")
    })
}

/// Split at the commas that are not inside parentheses.
fn split_top_level(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0i32, 0);
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// `+X` and `+Y` at the end of an SPC700 operand (or before the `)`) are index registers.
fn lower_index(piece: &str) -> String {
    let bytes = piece.as_bytes();
    let mut out = piece.to_string();
    for (i, &b) in bytes.iter().enumerate() {
        let at_end = i + 1 == bytes.len() || bytes[i + 1] == b')';
        let after_plus = bytes[..i]
            .iter()
            .rev()
            .find(|c| **c != b' ' && **c != b'\t')
            == Some(&b'+');
        if after_plus && at_end && matches!(b, b'X' | b'Y') {
            out.replace_range(i..=i, &(b as char).to_ascii_lowercase().to_string());
        }
    }
    out
}

fn format_instruction(node: &SyntaxNode, arch: Arch) -> String {
    use SyntaxKind::*;
    if arch != Arch::W65816
        && let Some(text) = format_other(node, arch)
    {
        return text;
    }
    let mut tokens = leaves(node).peekable();
    let Some(name) = tokens.find(|t| t.kind() == Ident) else {
        return raw_line(node);
    };
    // A dotless directive (`repeat 4, i`) is written as a directive is: arguments after `, `.
    let directive = names::lookup(name.text()).is_none()
        && crate::dialect::DIRECTIVES.contains(&name.text().to_ascii_lowercase().as_str());
    let mut head = if directive {
        name.text().to_ascii_lowercase()
    } else {
        mnemonic_case(name.text())
    };
    // `lda.w`: the size suffix is glued to the mnemonic.
    let rest: Vec<SyntaxToken> = tokens.collect();
    let mut operand_start = 0;
    if let Some(suffix) = rest.first().filter(|t| t.kind() == DotIdent) {
        head.push_str(&suffix.text().to_ascii_lowercase());
        operand_start = 1;
    }
    // `asl a`, but `lda A` is the symbol `A`.
    let accumulator = names::lookup(name.text())
        .is_some_and(|r| opcode_for(r.mnemonic, Mode::Accumulator).is_some());
    let operand = join(
        rest.into_iter().skip(operand_start),
        directive,
        !directive,
        accumulator,
    );
    if operand.is_empty() {
        head
    } else {
        format!("{head} {operand}")
    }
}

fn format_directive(node: &SyntaxNode) -> String {
    let mut tokens = leaves(node);
    let Some(name) = tokens.next() else {
        return String::new();
    };
    let args = join(tokens, true, false, false);
    let name = name.text().to_ascii_lowercase();
    if args.is_empty() {
        name
    } else {
        format!("{name} {args}")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_block_opened_after_a_label_indents_its_body() {
        assert_eq!(
            fmt("Cube: repeat 2, i ; two\n word i\n endrepeat\n lda #1\n"),
            "Cube:\n    repeat 2, i                 ; two\n        word i\n    endrepeat\n    lda #1\n"
        );
    }

    #[test]
    fn a_macro_is_at_the_left_edge_and_its_body_one_indent_in() {
        assert_eq!(
            fmt(" .macro twice x\n lda x\n .if 1\n nop\n .endif\n .endmacro\n lda #1\n"),
            ".macro twice x\n    lda x\n    .if 1\n        nop\n    .endif\n.endmacro\n    lda #1\n"
        );
    }

    #[test]
    fn a_macro_line_keeps_its_comment_column() {
        let out = fmt(".macro m x ; the comment\n nop\n.endmacro\n");
        assert_eq!(out.lines().next().unwrap().find(';'), Some(32), "{out}");
    }

    #[test]
    fn nothing_inside_a_macro_goes_to_the_left_edge() {
        assert_eq!(
            fmt(".macro m\n.assert 1 = 1\n.define X 1\n.endmacro\n.assert 2 = 2\n"),
            ".macro m\n    .assert 1 = 1\n    .define X 1\n.endmacro\n.assert 2 = 2\n"
        );
    }

    #[test]
    fn comments_stay_at_their_column_however_deep_the_line_is() {
        let out = fmt(
            ".repeat 2, i\n.if 1\n lda #1 ; deep\n.endif\n.endrepeat\n lda #1 ; top\n.struct S\nx: .word ; member\n.endstruct\n",
        );
        let columns: Vec<usize> = out.lines().filter_map(|l| l.find(';')).collect();
        assert_eq!(columns, [32, 32, 32], "{out}");
    }

    #[test]
    fn a_long_macro_line_keeps_two_spaces_before_its_comment() {
        let out = fmt(".macro clear_words dest, bytes ; fill\n nop\n.endmacro\n");
        assert_eq!(
            out.lines().next().unwrap(),
            ".macro clear_words dest, bytes  ; fill"
        );
    }

    #[test]
    fn an_assignment_inside_a_block_or_macro_is_indented() {
        let out = fmt(
            ".macro m x\n out .set 1\n .if out < 0\n out .set -out\n .endif\n.endmacro\n.repeat 2\nv = 3\n.endrepeat\nw = 4\n",
        );
        assert_eq!(
            out,
            ".macro m x\n    out .set 1\n    .if out < 0\n        out .set -out\n    .endif\n.endmacro\n    .repeat 2\n        v = 3\n    .endrepeat\nw = 4\n"
        );
    }

    #[test]
    fn sections_and_defines_are_at_the_left_edge() {
        assert_eq!(
            fmt(" .rodata\n .define SIDE(n) (n)\n .segment \"CODE\"\n nop\n"),
            ".rodata\n.define SIDE(n) (n)\n.segment \"CODE\"\n    nop\n"
        );
    }

    #[test]
    fn a_line_that_is_not_understood_is_indented_with_its_neighbours() {
        let out = fmt(".repeat 2, i\n            .word ENTRY(i) @@\n.endrepeat\n");
        assert_eq!(
            out,
            "    .repeat 2, i\n        .word ENTRY(i) @@\n    .endrepeat\n"
        );
    }

    #[test]
    fn the_members_of_a_struct_line_up_by_the_longest_name() {
        assert_eq!(
            fmt(".struct S\nx: .word\nlong_name: .byte ; c\nmid: .word\n.endstruct\nafter: nop\n"),
            ".struct S\n    x:         .word\n    long_name: .byte            ; c\n    mid:       .word\n.endstruct\nafter: nop\n"
        );
    }

    #[test]
    fn the_members_of_a_struct_are_indented() {
        assert_eq!(
            fmt(" struct Point\nx: word\ny:   word\n endstruct\nafter: nop\n"),
            "struct Point\n    x:  word\n    y:  word\nendstruct\nafter: nop\n"
        );
    }

    #[test]
    fn dotless_directives_get_the_same_comma_spacing_as_dotted_ones() {
        assert_eq!(fmt(" repeat 4,i\n"), "    repeat 4, i\n");
        assert_eq!(fmt(" word 1,2,3\n"), "    word 1, 2, 3\n");
        // An instruction keeps its tight style, and a macro call is left as the writer had it.
        assert_eq!(fmt(" lda $10,x\n"), "    lda $10,x\n");
        assert_eq!(fmt(" mymacro 1,2\n"), "    mymacro 1,2\n");
    }

    #[test]
    fn only_a_lone_a_is_the_accumulator() {
        assert_eq!(fmt(" ASL A\n"), "    asl a\n");
        assert_eq!(fmt(" asl   A  \n"), "    asl a\n");
        assert_eq!(fmt(" lda A+1\n"), "    lda A+1\n");
        assert_eq!(fmt(" lda #A\n"), "    lda #A\n");
        assert_eq!(fmt(" lda A,X\n"), "    lda A,x\n");
    }

    use super::*;

    fn fmt(text: &str) -> String {
        let once = format_source(text);
        assert_eq!(format_source(&once), once, "not idempotent for {text:?}");
        once
    }

    #[test]
    fn indentation_case_and_operand_spacing() {
        assert_eq!(fmt(" LDA   #$12\n"), "    lda #$12\n");
        assert_eq!(fmt("\tlda ( $10 ) , y\n"), "    lda ($10),y\n");
        assert_eq!(fmt("  sta $10 , x\n"), "    sta $10,x\n");
        assert_eq!(fmt(" mvn $01 , $02\n"), "    mvn $01,$02\n");
        assert_eq!(fmt(" lda.W $10\n"), "    lda.w $10\n");
    }

    #[test]
    fn symbols_that_look_like_registers_are_left_alone() {
        // `A`, `X`, `Y` and `S` are symbols too (names are case-sensitive), so only where the
        // assembler reads them as registers are they changed.
        assert_eq!(fmt(" lda A\n"), "    lda A\n"); // no accumulator form
        assert_eq!(fmt(" ASL A\n"), "    asl a\n"); // accumulator
        assert_eq!(fmt(" lda X\n"), "    lda X\n");
        assert_eq!(fmt(" jsr Y\n"), "    jsr Y\n");
        assert_eq!(fmt(" lda $10,X\n"), "    lda $10,x\n");
        assert_eq!(fmt(" .db X, Y\n"), "    .db X, Y\n"); // data, not registers
        assert_eq!(fmt(" lda BASE,X\n"), "    lda BASE,x\n");
        // The register after the comma, but not the name before it.
        assert_eq!(fmt(" lda ( X ),Y\n"), "    lda (X),y\n");
    }

    #[test]
    fn assignments_in_all_their_spellings() {
        assert_eq!(fmt("n   =   5\n"), "n = 5\n");
        assert_eq!(fmt("n .SET 5+1\n"), "n .set 5+1\n");
        assert_eq!(fmt("n:=5\n"), "n := 5\n");
        assert_eq!(fmt("k  .EQU  $10\n"), "k .equ $10\n");
        // The value is kept whole.
        assert_eq!(fmt("v .set (1 + 2) * 3\n"), "v .set (1 + 2) * 3\n");
        assert_eq!(fmt("v .set (1+2)*3\n"), "v .set (1+2)*3\n");
    }

    #[test]
    fn comments_line_up_at_their_column() {
        // Where the `;` ends up (a 0-based character index) for code of a given formatted width.
        let semicolon = |code: &str| {
            let line = fmt(&format!("{code} ;c\n"));
            (line.find(';').unwrap(), line)
        };
        // Short code: the comment goes to the comment column.
        assert_eq!(semicolon(" nop").0, COMMENT_COLUMN);
        // Code of every width up to the column: still lands on it, until there is no room for a
        // space before it (width COMMENT_COLUMN - 1), when it is two spaces after the code.
        let data = |count: usize| format!(" .db {}", vec!["1"; count].join(", "));
        let mut checked = 0;
        for count in 1..20 {
            let code = data(count);
            let width = fmt(&format!("{code}\n")).trim_end().chars().count();
            let (at, line) = semicolon(&code);
            if width < COMMENT_COLUMN - 1 {
                assert_eq!(at, COMMENT_COLUMN, "width {width}");
                checked += 1;
            } else {
                assert_eq!(at, width + 2, "width {width}");
                assert_eq!(&line[width..at], "  ", "two spaces after the code");
                checked += 1;
            }
        }
        assert_eq!(checked, 19);
        // And one whose width is exactly the column before: two spaces, not one.
        let code = (1..20)
            .flat_map(|count| ["1", "10", "100"].map(|last| format!("{}, {last}", data(count))))
            .find(|c| fmt(&format!("{c}\n")).trim_end().chars().count() == COMMENT_COLUMN - 1)
            .expect("a width of exactly COMMENT_COLUMN - 1");
        assert_eq!(semicolon(&code).0, COMMENT_COLUMN + 1);
    }

    #[test]
    fn registers_are_lower_case() {
        assert_eq!(fmt(" LDA $10,X\n"), "    lda $10,x\n");
        assert_eq!(fmt(" lda ($10),Y\n"), "    lda ($10),y\n");
        assert_eq!(fmt(" lda $10,S\n"), "    lda $10,s\n");
        assert_eq!(fmt(" INC A\n"), "    inc a\n");
        // Names that are not registers keep their case.
        assert_eq!(fmt(" lda Xray,Y\n"), "    lda Xray,y\n");
        assert_eq!(fmt(" .db X,A\n"), "    .db X, A\n");
    }

    #[test]
    fn labels_and_code_on_one_line() {
        assert_eq!(fmt("start:   nop\n"), "start: nop\n");
        assert_eq!(fmt("a:nop\n"), "a:  nop\n");
        assert_eq!(fmt("loop\n"), "loop\n");
        assert_eq!(
            fmt("loop: ; spin\n"),
            "loop:                           ; spin\n"
        );
    }

    #[test]
    fn assignments() {
        assert_eq!(fmt("x=5\n"), "x = 5\n");
        assert_eq!(fmt("limit   =   $10 + 2\n"), "limit = $10 + 2\n");
    }

    #[test]
    fn directives_get_comma_space() {
        assert_eq!(fmt(".DB 1,2 ,3\n"), "    .db 1, 2, 3\n");
        assert_eq!(fmt("  .org   $8000\n"), "    .org $8000\n");
        assert_eq!(fmt(".mymac #1,x\n"), "    .mymac #1, x\n");
        assert_eq!(fmt("    .endm\n"), "    .endm\n");
    }

    #[test]
    fn macro_names_keep_their_case() {
        assert_eq!(fmt("  MyMacro $12\n"), "    MyMacro $12\n");
    }

    #[test]
    fn comments() {
        assert_eq!(
            fmt("  nop ; wait\n"),
            "    nop                         ; wait\n"
        );
        let long = "    lda #$1234567890123456789012345 ; far\n";
        assert_eq!(fmt(long), long.replace(" ; far", "  ; far"));
        assert_eq!(fmt("; top\n"), "; top\n");
        assert_eq!(fmt("   ; inner\n"), "    ; inner\n");
        assert_eq!(fmt("  nop;x\n"), "    nop                         ;x\n");
    }

    #[test]
    fn blank_lines_and_line_ends() {
        assert_eq!(fmt(" nop\r\n\r\n\r\n\r\n rts"), "    nop\n\n    rts\n");
        assert_eq!(fmt("\n\n nop\n\n\n"), "\n    nop\n");
        assert_eq!(fmt(""), "");
        assert_eq!(fmt("\n\n"), "");
    }

    #[test]
    fn lines_with_errors_are_left_alone() {
        // (Its text is kept as written; only the indent is the formatter's.)
        assert_eq!(
            fmt(" lda   $10 $20   \n nop\n"),
            "    lda   $10 $20\n    nop\n"
        );
    }

    #[test]
    fn expressions_and_strings_are_kept() {
        assert_eq!(fmt(" .db \"a ,b\", 'c'\n"), "    .db \"a ,b\", 'c'\n");
        assert_eq!(fmt(" lda #label+1\n"), "    lda #label+1\n");
        assert_eq!(fmt(" lda #label + 1\n"), "    lda #label + 1\n");
        assert_eq!(fmt(" lda <$1234\n"), "    lda <$1234\n");
    }

    #[test]
    fn spc700_and_super_fx_lines() {
        assert_eq!(
            fmt(".arch spc700\n MOV  A , ($12 + X)\n  Mov a,#$12\n SET1 $12.3\n  mov  x  ,  sp\n"),
            "    .arch spc700\n    mov a,($12 + x)\n    mov a,#$12\n    set1 $12.3\n    mov x,sp\n"
        );
        // A symbol keeps its case; only registers change.
        assert_eq!(
            fmt(".arch spc700\n MOV Table+X , A\n MOV A , (X+)\n call Func\n"),
            "    .arch spc700\n    mov Table+x,a\n    mov a,(x+)\n    call Func\n"
        );
        assert_eq!(
            fmt(".arch superfx\n ADD  R1\n IBT R2 , #$12\n MOVE R3 , ( R4 )\n"),
            "    .arch superfx\n    add r1\n    ibt r2,#$12\n    move r3,(r4)\n"
        );
        // A macro called in that CPU's code keeps its name.
        assert_eq!(
            fmt(".arch spc700\n DoThing A\n"),
            "    .arch spc700\n    DoThing a\n"
        );
        // And back to the 65816.
        assert_eq!(
            fmt(".arch spc700\n NOP\n.arch 65816\n LDA $10,X\n"),
            "    .arch spc700\n    nop\n    .arch 65816\n    lda $10,x\n"
        );
    }
}
