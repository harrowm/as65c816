//! A source formatter: one style, applied to the syntax tree, never changing what the code means.
//!
//! * labels and `name = value` start in column 0; instructions and directives are indented 4;
//! * mnemonics and directives in lower case (names the assembler does not know, such as macros,
//!   keep their case);
//! * no spaces inside an operand around `,` `(` `)` `[` `]`; directive arguments are
//!   separated by `, `; a space is kept (as one) where the writer put one between other tokens;
//! * trailing comments start at column 32 (or two spaces after longer code);
//! * more than one blank line in a row becomes one; line ends become `\n`, with one at the end.
//!
//! A line with a syntax error is left as it was (only its trailing spaces are removed).

use m65c816_isa::names;
use rowan::NodeOrToken;

use crate::parser::parse;
use crate::syntax::{SyntaxKind, SyntaxNode, SyntaxToken};

const INDENT: &str = "    ";
const COMMENT_COLUMN: usize = 32;

/// Format a whole source file.
pub fn format_source(text: &str) -> String {
    let parsed = parse(text);
    let root = parsed.syntax();
    let mut out = String::new();
    let mut blank_run = 0;
    for line in root.children() {
        let had_error = line
            .descendants()
            .any(|n| n.kind() == SyntaxKind::ErrorNode);
        let formatted = if had_error {
            raw_line(&line)
        } else {
            format_line(&line)
        };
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

fn raw_line(line: &SyntaxNode) -> String {
    line.text().to_string().trim_end().to_string()
}

fn leaves(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
}

/// Join tokens, keeping a single space only where the writer had whitespace and it is not next to
/// a bracket or comma. `comma_space`: write `, ` after every comma.
fn join(tokens: impl Iterator<Item = SyntaxToken>, comma_space: bool, registers: bool) -> String {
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
                || previous.is_none() && significant == 1 && text.eq_ignore_ascii_case("a"));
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

fn format_line(line: &SyntaxNode) -> String {
    use SyntaxKind::*;
    let mut label = String::new();
    let mut body = String::new();
    let mut assign = false;
    let mut comment = None;
    for child in line.children_with_tokens() {
        match child {
            NodeOrToken::Node(node) => match node.kind() {
                Label => label = join(leaves(&node), false, false),
                Assign => {
                    assign = true;
                    body = format_assign(&node);
                }
                Instruction => body = format_instruction(&node),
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
    } else {
        // `label: code` — the code starts at column 4, or after a space if the label is longer.
        format!(
            "{label:<width$}{body}",
            width = (label.len() + 1).max(INDENT.len())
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
            let width = code.chars().count();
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
    let mut tokens = leaves(node).filter(|t| t.kind() != Whitespace);
    let name = tokens
        .next()
        .map(|t| t.text().to_string())
        .unwrap_or_default();
    let eq = tokens.next(); // the `=`
    let rest = join(
        leaves(node).skip_while(|t| t.kind() != Eq).skip(1),
        false,
        false,
    );
    debug_assert!(eq.is_some_and(|t| t.kind() == Eq));
    format!("{name} = {}", rest.trim_start())
}

/// Lower-case `text` if it names a real instruction.
fn mnemonic_case(text: &str) -> String {
    if names::lookup(text).is_some() {
        text.to_ascii_lowercase()
    } else {
        text.to_string()
    }
}

fn format_instruction(node: &SyntaxNode) -> String {
    use SyntaxKind::*;
    let mut tokens = leaves(node).peekable();
    let Some(name) = tokens.find(|t| t.kind() == Ident) else {
        return raw_line(node);
    };
    let mut head = mnemonic_case(name.text());
    // `lda.w`: the size suffix is glued to the mnemonic.
    let rest: Vec<SyntaxToken> = tokens.collect();
    let mut operand_start = 0;
    for token in &rest {
        match token.kind() {
            Whitespace => operand_start += 1,
            DotIdent => {
                head.push_str(&token.text().to_ascii_lowercase());
                operand_start += 1;
                break;
            }
            _ => break,
        }
    }
    let operand = join(rest.into_iter().skip(operand_start), false, true);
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
    let args = join(tokens, true, false);
    let name = name.text().to_ascii_lowercase();
    if args.is_empty() {
        name
    } else {
        format!("{name} {args}")
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(fmt(" lda $10 $20   \n nop\n"), " lda $10 $20\n    nop\n");
    }

    #[test]
    fn expressions_and_strings_are_kept() {
        assert_eq!(fmt(" .db \"a ,b\", 'c'\n"), "    .db \"a ,b\", 'c'\n");
        assert_eq!(fmt(" lda #label+1\n"), "    lda #label+1\n");
        assert_eq!(fmt(" lda #label + 1\n"), "    lda #label + 1\n");
        assert_eq!(fmt(" lda <$1234\n"), "    lda <$1234\n");
    }
}
