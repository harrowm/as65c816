//! The kinds of token and node in the syntax tree (a lossless `rowan` tree: every byte of the
//! source, including whitespace and comments, is in it).

/// A token or node kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u16)]
pub enum SyntaxKind {
    // --- tokens ---
    Whitespace,
    Newline,
    Comment,
    Ident,
    /// `.name`: a directive, or a size suffix such as the `.w` of `lda.w`.
    DotIdent,
    Number,
    /// A double-quoted string.
    Str,
    Char,
    Hash,
    Comma,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Colon,
    Plus,
    Minus,
    Star,
    StarStar,
    Percent,
    Slash,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Lt,
    Gt,
    Bang,
    Eq,
    Shl,
    Shr,
    EqEq,
    NotEq,
    ColonEq,
    LtEq,
    GtEq,
    AndAnd,
    OrOr,
    /// A character the lexer does not understand.
    Error,

    // --- nodes ---
    Root,
    Line,
    Label,
    Assign,
    Instruction,
    Directive,
    /// `#expr`
    OperandImmediate,
    /// `[prefix] expr [,x|,y|,s]`
    OperandPlain,
    /// `(expr)`, `(expr,x)`, `(expr),y`, `(expr,s),y`
    OperandIndirect,
    /// `[expr]`, `[expr],y`
    OperandIndirectLong,
    /// `expr,expr` (MVN, MVP)
    OperandBlockMove,
    /// The rest of the line, as written: an operand in the syntax of another CPU.
    OperandRaw,
    /// A `<`, `!` or `>` that forces the operand size.
    SizePrefix,
    Literal,
    NameRef,
    /// `name(args)`: asar's function calls.
    Call,
    PcRef,
    StringLit,
    Unary,
    Binary,
    Paren,
    /// Source the parser could not make sense of.
    ErrorNode,
}

impl SyntaxKind {
    /// Every kind, in declaration order (`ALL[k as usize] == k`).
    pub const ALL: [SyntaxKind; 60] = {
        use SyntaxKind::*;
        [
            Whitespace,
            Newline,
            Comment,
            Ident,
            DotIdent,
            Number,
            Str,
            Char,
            Hash,
            Comma,
            LParen,
            RParen,
            LBracket,
            RBracket,
            Colon,
            Plus,
            Minus,
            Star,
            StarStar,
            Percent,
            Slash,
            Amp,
            Pipe,
            Caret,
            Tilde,
            Lt,
            Gt,
            Bang,
            Eq,
            Shl,
            Shr,
            EqEq,
            NotEq,
            ColonEq,
            LtEq,
            GtEq,
            AndAnd,
            OrOr,
            Error,
            Root,
            Line,
            Label,
            Assign,
            Instruction,
            Directive,
            OperandImmediate,
            OperandPlain,
            OperandIndirect,
            OperandIndirectLong,
            OperandBlockMove,
            OperandRaw,
            SizePrefix,
            Literal,
            NameRef,
            Call,
            PcRef,
            StringLit,
            Unary,
            Binary,
            Paren,
        ]
    };

    /// Whitespace and comments: tokens that carry no meaning.
    pub fn is_trivia(self) -> bool {
        matches!(self, SyntaxKind::Whitespace | SyntaxKind::Comment)
    }
}

impl From<SyntaxKind> for rowan::SyntaxKind {
    fn from(kind: SyntaxKind) -> Self {
        rowan::SyntaxKind(kind as u16)
    }
}

/// The `rowan` language tag for assembly source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Lang {}

impl rowan::Language for Lang {
    type Kind = SyntaxKind;

    fn kind_from_raw(raw: rowan::SyntaxKind) -> SyntaxKind {
        SyntaxKind::ALL
            .get(usize::from(raw.0))
            .copied()
            .unwrap_or(SyntaxKind::ErrorNode)
    }

    fn kind_to_raw(kind: SyntaxKind) -> rowan::SyntaxKind {
        kind.into()
    }
}

pub type SyntaxNode = rowan::SyntaxNode<Lang>;
pub type SyntaxToken = rowan::SyntaxToken<Lang>;
pub type SyntaxElement = rowan::SyntaxElement<Lang>;

#[cfg(test)]
mod tests {
    use super::*;
    use rowan::Language;

    #[test]
    fn kinds_round_trip_through_rowan() {
        for kind in SyntaxKind::ALL {
            assert_eq!(Lang::kind_from_raw(Lang::kind_to_raw(kind)), kind);
        }
        // An unknown raw kind (it cannot come from our parser) degrades to an error node.
        assert_eq!(
            Lang::kind_from_raw(rowan::SyntaxKind(9999)),
            SyntaxKind::ErrorNode
        );
    }

    #[test]
    fn trivia() {
        assert!(SyntaxKind::Whitespace.is_trivia() && SyntaxKind::Comment.is_trivia());
        assert!(!SyntaxKind::Newline.is_trivia() && !SyntaxKind::Ident.is_trivia());
    }
}
