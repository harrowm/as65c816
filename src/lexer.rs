//! The lexer. It never fails and never drops a byte: anything it does not understand becomes an
//! [`SyntaxKind::Error`] token, and the tokens' text always concatenates to the input.

use logos::Logos;

use crate::syntax::SyntaxKind;

#[derive(Logos, Clone, Copy, Debug, PartialEq, Eq)]
enum Tok {
    #[regex(r"[ \t]+")]
    Whitespace,
    #[regex(r"\r?\n")]
    Newline,
    #[regex(r";[^\r\n]*", allow_greedy = true)]
    Comment,
    #[regex(r"(::)?[A-Za-z_@][A-Za-z0-9_]*(::[A-Za-z_][A-Za-z0-9_]*)*")]
    Ident,
    #[regex(r"\.+[A-Za-z_][A-Za-z0-9_]*")]
    DotIdent,
    #[regex(r"\$[0-9A-Fa-f_]+|0[xX][0-9A-Fa-f_]+|%[01_]+|0[bB][01_]+|[0-9]+\.[0-9]+|[0-9][0-9_]*")]
    Number,
    #[regex(r#""([^"\\\r\n]|\\.)*""#)]
    Str,
    #[regex(r"'([^\\\r\n]|\\.)'")]
    Char,
    #[token("#")]
    Hash,
    #[token(",")]
    Comma,
    #[token("(")]
    LParen,
    #[token(")")]
    RParen,
    #[token("[")]
    LBracket,
    #[token("]")]
    RBracket,
    #[token(":")]
    Colon,
    #[token("+")]
    Plus,
    #[token("-")]
    Minus,
    #[token("**")]
    StarStar,
    #[token("%")]
    Percent,
    #[token("*")]
    Star,
    #[token("/")]
    Slash,
    #[token("&")]
    Amp,
    #[token("|")]
    Pipe,
    #[token("^")]
    Caret,
    #[token("~")]
    Tilde,
    #[token("<")]
    Lt,
    #[token(">")]
    Gt,
    #[token("!")]
    Bang,
    #[token("=")]
    Eq,
    #[token("<<")]
    Shl,
    #[token(">>")]
    Shr,
    #[token("==")]
    EqEq,
    #[token("!=")]
    #[token("<>")]
    NotEq,
    #[token(":=")]
    ColonEq,
    #[token("<=")]
    LtEq,
    #[token(">=")]
    GtEq,
    #[token("&&")]
    AndAnd,
    #[token("||")]
    OrOr,
}

impl From<Tok> for SyntaxKind {
    fn from(tok: Tok) -> SyntaxKind {
        match tok {
            Tok::Whitespace => SyntaxKind::Whitespace,
            Tok::Newline => SyntaxKind::Newline,
            Tok::Comment => SyntaxKind::Comment,
            Tok::Ident => SyntaxKind::Ident,
            Tok::DotIdent => SyntaxKind::DotIdent,
            Tok::Number => SyntaxKind::Number,
            Tok::Str => SyntaxKind::Str,
            Tok::Char => SyntaxKind::Char,
            Tok::Hash => SyntaxKind::Hash,
            Tok::Comma => SyntaxKind::Comma,
            Tok::LParen => SyntaxKind::LParen,
            Tok::RParen => SyntaxKind::RParen,
            Tok::LBracket => SyntaxKind::LBracket,
            Tok::RBracket => SyntaxKind::RBracket,
            Tok::Colon => SyntaxKind::Colon,
            Tok::Plus => SyntaxKind::Plus,
            Tok::Minus => SyntaxKind::Minus,
            Tok::Star => SyntaxKind::Star,
            Tok::StarStar => SyntaxKind::StarStar,
            Tok::Percent => SyntaxKind::Percent,
            Tok::Slash => SyntaxKind::Slash,
            Tok::Amp => SyntaxKind::Amp,
            Tok::Pipe => SyntaxKind::Pipe,
            Tok::Caret => SyntaxKind::Caret,
            Tok::Tilde => SyntaxKind::Tilde,
            Tok::Lt => SyntaxKind::Lt,
            Tok::Gt => SyntaxKind::Gt,
            Tok::Bang => SyntaxKind::Bang,
            Tok::Eq => SyntaxKind::Eq,
            Tok::Shl => SyntaxKind::Shl,
            Tok::Shr => SyntaxKind::Shr,
            Tok::EqEq => SyntaxKind::EqEq,
            Tok::NotEq => SyntaxKind::NotEq,
            Tok::ColonEq => SyntaxKind::ColonEq,
            Tok::LtEq => SyntaxKind::LtEq,
            Tok::GtEq => SyntaxKind::GtEq,
            Tok::AndAnd => SyntaxKind::AndAnd,
            Tok::OrOr => SyntaxKind::OrOr,
        }
    }
}

/// A token: its kind and the exact source text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token<'a> {
    pub kind: SyntaxKind,
    pub text: &'a str,
}

/// Split `source` into tokens.
///
/// `%` starts a binary number, and it is also the modulo operator. When it follows an operand with
/// no space between (`5%14`, `)%2`, `n%192`) it is the operator, and what follows is a decimal number
/// (the lexer alone would take `%1` as a binary number and then `4` as another).
pub fn lex(source: &str) -> Vec<Token<'_>> {
    let mut out: Vec<Token<'_>> = Vec::new();
    let mut previous: Option<(SyntaxKind, usize)> = None; // kind and end of the last token
    let mut skip_to = 0;
    for (result, span) in Tok::lexer(source).spanned() {
        if span.start < skip_to {
            continue;
        }
        let kind = result.map_or(SyntaxKind::Error, SyntaxKind::from);
        let after_operand = previous.is_some_and(|(k, end)| {
            end == span.start
                && matches!(
                    k,
                    SyntaxKind::Number
                        | SyntaxKind::Ident
                        | SyntaxKind::RParen
                        | SyntaxKind::RBracket
                )
        });
        if kind == SyntaxKind::Number && source[span.clone()].starts_with('%') && after_operand {
            let digits_end = source[span.start + 1..]
                .find(|c: char| !(c.is_ascii_digit() || c == '_'))
                .map_or(source.len(), |n| span.start + 1 + n);
            out.push(Token {
                kind: SyntaxKind::Percent,
                text: &source[span.start..span.start + 1],
            });
            out.push(Token {
                kind: SyntaxKind::Number,
                text: &source[span.start + 1..digits_end],
            });
            skip_to = digits_end;
            previous = Some((SyntaxKind::Number, digits_end));
            continue;
        }
        previous = Some((kind, span.end));
        out.push(Token {
            kind,
            text: &source[span],
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use SyntaxKind::*;

    fn kinds(source: &str) -> Vec<SyntaxKind> {
        lex(source).into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn a_percent_after_an_operand_is_modulo() {
        assert_eq!(kinds("5%14"), [Number, Percent, Number]);
        assert_eq!(lex("5%14")[2].text, "14");
        assert_eq!(kinds("n%192"), [Ident, Percent, Number]);
        assert_eq!(kinds(")%2"), [RParen, Percent, Number]);
        assert_eq!(kinds("lda %101"), [Ident, Whitespace, Number]);
        assert_eq!(kinds("1,%101"), [Number, Comma, Number]);
    }

    #[test]
    fn a_line_of_assembly() {
        assert_eq!(
            kinds("loop: lda #$12,x ; hi\n"),
            [
                Ident, Colon, Whitespace, Ident, Whitespace, Hash, Number, Comma, Ident,
                Whitespace, Comment, Newline
            ]
        );
    }

    #[test]
    fn numbers() {
        for text in [
            "$ff", "$FF_00", "0xff", "%1010", "0b1010", "123", "1_000", "0",
        ] {
            assert_eq!(kinds(text), [Number], "{text}");
        }
        assert_eq!(kinds("$"), [Error]);
    }

    #[test]
    fn strings_and_chars() {
        assert_eq!(kinds(r#""a\"b""#), [Str]);
        assert_eq!(kinds("'a'"), [Char]);
        assert_eq!(kinds(r"'\n'"), [Char]);
        assert_eq!(kinds("\"open"), [Error]);
    }

    #[test]
    fn operators_and_brackets() {
        assert_eq!(kinds("<<>>"), [Shl, Shr]);
        assert_eq!(
            kinds("==!=<=>=&&||"),
            [EqEq, NotEq, LtEq, GtEq, AndAnd, OrOr]
        );
        // `<>` is another spelling of `!=` (as in ca65); `:=` assigns.
        assert_eq!(kinds("<> :="), [NotEq, Whitespace, ColonEq]);
        // The longest match wins: `<<=` is `<<` then `=`.
        assert_eq!(kinds("<<="), [Shl, Eq]);
        assert_eq!(kinds("< > ! = ~ ^ | & / * + -"), {
            let mut v = Vec::new();
            for k in [
                Lt, Gt, Bang, Eq, Tilde, Caret, Pipe, Amp, Slash, Star, Plus, Minus,
            ] {
                v.push(k);
                v.push(Whitespace);
            }
            v.pop();
            v
        });
        assert_eq!(
            kinds("()[]#,:"),
            [LParen, RParen, LBracket, RBracket, Hash, Comma, Colon]
        );
    }

    #[test]
    fn directives_and_size_suffixes() {
        assert_eq!(kinds(".org"), [DotIdent]);
        assert_eq!(kinds("lda.w"), [Ident, DotIdent]);
        assert_eq!(kinds("@loop"), [Ident]);
    }

    #[test]
    fn crlf_and_unknown_characters() {
        assert_eq!(kinds("a\r\nb"), [Ident, Newline, Ident]);
        assert_eq!(
            kinds("a ` b"),
            [Ident, Whitespace, Error, Whitespace, Ident]
        );
        assert_eq!(kinds("é"), [Error]);
    }

    #[test]
    fn never_loses_a_byte() {
        for source in [
            "",
            "   ",
            "lda #$12 ; x\n\n  sta $10,x\n",
            "\"unterminated",
            "$ $$ 0x %",
            "é\u{1F600}x",
        ] {
            let rebuilt: String = lex(source).iter().map(|t| t.text).collect();
            assert_eq!(rebuilt, source);
        }
    }

    #[test]
    fn all_kinds_are_listed_in_order() {
        for (i, kind) in SyntaxKind::ALL.iter().enumerate() {
            assert_eq!(*kind as usize, i);
        }
        assert_eq!(SyntaxKind::ALL.len(), SyntaxKind::Paren as usize + 1);
    }
}
