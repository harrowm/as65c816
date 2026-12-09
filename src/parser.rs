//! The parser: tokens to a lossless syntax tree. Hand-written recursive descent, with a Pratt
//! loop for expressions. It never fails: bad input becomes `ErrorNode`s plus a [`ParseError`],
//! and parsing carries on at the next line.
//!
//! Grammar (one statement per line):
//!
//! ```text
//! line        = [label] [item] [comment]
//! label       = IDENT ":"                 -- or any IDENT starting in column 0
//! item        = IDENT "=" expr            -- assignment (IDENT in column 0)
//!             | IDENT [".b"|".w"|".l"] [operand]   -- instruction
//!             | ".name" [arg {"," arg}]   -- directive
//! operand     = "#" expr
//!             | "(" expr ")" | "(" expr "," IDENT ")" ["," IDENT]   -- (e) (e,x) (e),y (e,s),y
//!             | "[" expr "]" ["," IDENT]
//!             | ["<"|"!"|">"] expr ["," IDENT]     -- e  e,x  e,y  e,s
//!             | expr "," expr                      -- block move
//! ```
//!
//! A `(` at the start of an operand always means indirect; write `+(1+2)*3` or `0+(...)` for an
//! expression that starts with a parenthesis.

use rowan::{Checkpoint, GreenNode, GreenNodeBuilder, TextRange, TextSize};

use crate::dialects::{Dialect, ParserRules};
use crate::lexer::{Token, lex};
use crate::syntax::{SyntaxKind, SyntaxNode};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub range: TextRange,
    pub message: String,
}

/// The result of parsing: always a tree, plus whatever went wrong.
#[derive(Clone, Debug)]
pub struct Parse {
    green: GreenNode,
    pub errors: Vec<ParseError>,
}

impl Parse {
    pub fn syntax(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }
}

pub fn parse(source: &str) -> Parse {
    parse_with(source, Dialect::Native)
}

/// The directives asar writes without a dot.
const ASAR_DIRECTIVES: &[&str] = &[
    "org",
    "base",
    "db",
    "dw",
    "dl",
    "dd",
    "incsrc",
    "incbin",
    "fill",
    "pad",
    "skip",
    "lorom",
    "hirom",
    "exlorom",
    "exhirom",
    "sa1rom",
    "fullsa1rom",
    "sfxrom",
    "norom",
    "fastrom",
    "assert",
    "print",
    "warn",
    "error",
    "arch",
    "check",
    "if",
    "else",
    "elseif",
    "endif",
    "while",
    "endwhile",
    "macro",
    "endmacro",
    "namespace",
    "struct",
    "endstruct",
    "freespace",
    "freecode",
    "freedata",
    "prot",
    "freespacebyte",
    "autoclean",
    "autoclean_jml",
    "autoclean_jsl",
    "autoclean_dl",
    "table",
    "cleartable",
    "function",
    "pushpc",
    "pullpc",
    "pushbase",
    "pullbase",
    "undef",
    "math",
    "warnings",
    "bank",
    "incsrc",
    "padbyte",
    "padword",
    "padlong",
    "paddword",
    "fillbyte",
    "fillword",
    "filllong",
    "filldword",
    "optimize",
    "asar",
    "spc700",
    "superfx",
    "65816",
    "mapper",
    "pushns",
    "pullns",
];

/// `asar` is the dialect of the asar assembler: a label needs its colon, so an instruction may
/// start in column 0, and directives have no leading dot.
pub fn parse_with(source: &str, dialect: Dialect) -> Parse {
    parse_arch(source, dialect, false)
}

/// As `parse_with`; `raw` is set when the code is for a CPU other than the 65816 (see `arch`): an
/// instruction's operand is then kept as the text of the line, for that CPU's own reading of it.
/// (A `.arch` directive in the text changes this as it goes.)
pub fn parse_arch(source: &str, dialect: Dialect, raw: bool) -> Parse {
    let mut parser = Parser {
        rules: dialect.parser_rules(),
        raw,
        tokens: lex(source),
        pos: 0,
        offset: TextSize::new(0),
        builder: GreenNodeBuilder::new(),
        errors: Vec::new(),
    };
    parser.root();
    Parse {
        green: parser.builder.finish(),
        errors: parser.errors,
    }
}

struct Parser<'a> {
    rules: ParserRules,
    /// Operands are the rest of the line (another CPU's syntax).
    raw: bool,
    tokens: Vec<Token<'a>>,
    pos: usize,
    offset: TextSize,
    builder: GreenNodeBuilder<'static>,
    errors: Vec<ParseError>,
}

use SyntaxKind::*;

impl<'a> Parser<'a> {
    // --- token plumbing ---

    fn peek(&self) -> Option<SyntaxKind> {
        self.tokens.get(self.pos).map(|t| t.kind)
    }

    /// The kind of the second non-whitespace token from here.
    fn peek_second_non_ws(&self) -> Option<SyntaxKind> {
        self.tokens[self.pos..]
            .iter()
            .map(|t| t.kind)
            .filter(|&k| k != Whitespace)
            .nth(1)
    }

    /// Is the second token on the line (after the first, ignoring blanks) `.set` or `.equ`?
    fn second_is_assignment_word(&self) -> bool {
        self.tokens[self.pos..]
            .iter()
            .filter(|t| t.kind != Whitespace)
            .nth(1)
            .is_some_and(|t| {
                t.kind == DotIdent
                    && (t.text.eq_ignore_ascii_case(".set") || t.text.eq_ignore_ascii_case(".equ"))
            })
    }

    /// Is this `a:`, `f:` or `z:` written together (and followed by an operand)?
    fn at_ca65_prefix(&self) -> bool {
        let (Some(name), Some(colon)) = (self.tokens.get(self.pos), self.tokens.get(self.pos + 1))
        else {
            return false;
        };
        name.kind == Ident
            && colon.kind == Colon
            && matches!(name.text, "a" | "A" | "f" | "F" | "z" | "Z")
            && !matches!(
                self.tokens.get(self.pos + 2).map(|t| t.kind),
                None | Some(Whitespace | Newline | Comment)
            )
    }

    fn at(&self, kind: SyntaxKind) -> bool {
        self.peek() == Some(kind)
    }

    fn bump(&mut self) {
        let token = self.tokens[self.pos];
        self.builder.token(token.kind.into(), token.text);
        self.offset += TextSize::of(token.text);
        self.pos += 1;
    }

    fn skip_ws(&mut self) {
        while self.at(Whitespace) {
            self.bump();
        }
    }

    fn start(&mut self, kind: SyntaxKind) {
        self.builder.start_node(kind.into());
    }

    fn finish(&mut self) {
        self.builder.finish_node();
    }

    fn error_here(&mut self, message: impl Into<String>) {
        let len = self
            .tokens
            .get(self.pos)
            .map_or(TextSize::new(0), |t| TextSize::of(t.text));
        self.errors.push(ParseError {
            range: TextRange::at(self.offset, len),
            message: message.into(),
        });
    }

    // --- structure ---

    fn root(&mut self) {
        self.start(Root);
        while self.pos < self.tokens.len() {
            self.line();
        }
        self.finish();
    }

    fn line(&mut self) {
        self.start(Line);
        let column_zero = self.at(Ident);
        self.skip_ws();
        if self.rules.anonymous_labels && self.anonymous_run() {
            // `+` or `--` alone on a line: an anonymous label.
            self.start(Label);
            while matches!(self.peek(), Some(Plus | Minus)) {
                self.bump();
            }
            if self.at(Colon) {
                self.bump();
            }
            self.finish();
            self.skip_ws();
        }
        if self.rules.sub_labels && self.at(DotIdent) {
            // `.sub` and `..deeper`: labels, with or without a colon.
            self.label();
            self.skip_ws();
        } else if self.rules.bare_directives
            && self.at(Ident)
            && self.tokens[self.pos].text.eq_ignore_ascii_case("global")
            && matches!(self.peek_second_non_ws(), Some(Ident | Hash))
        {
            // `global name:` is not in any namespace.
            self.start(Label);
            self.bump();
            self.skip_ws();
            if self.at(Hash) {
                self.bump();
            }
            self.bump();
            self.skip_ws();
            if self.at(Colon) {
                self.bump();
            }
            self.finish();
            self.skip_ws();
        } else if self.rules.hash_labels && self.at(Hash) {
            // `#name:` is a label that does not become the parent of the `.sub` labels after it.
            self.start(Label);
            self.bump();
            if self.at(Ident) || self.at(DotIdent) {
                self.bump();
            }
            if self.at(Colon) {
                self.bump();
            }
            self.finish();
            self.skip_ws();
        } else if self.at(Ident) {
            match self.peek_second_non_ws() {
                Some(Colon) => self.label(),
                Some(Eq | ColonEq) if column_zero || self.rules.colonless_labels => self.assign(),
                Some(DotIdent)
                    if (column_zero || self.rules.colonless_labels)
                        && self.second_is_assignment_word() =>
                {
                    self.assign();
                }
                _ if column_zero && self.rules.colonless_labels => self.label(),
                _ => {}
            }
            self.skip_ws();
        }
        match self.peek() {
            Some(Ident) if self.rules.bare_directives && self.at_asar_directive() => {
                self.directive()
            }
            Some(Ident) => self.instruction(),
            Some(DotIdent) => self.directive(),
            _ => {}
        }
        self.skip_ws();
        if self.at(Comment) {
            self.bump();
        }
        self.end_of_line();
        self.finish();
    }

    /// At a run of `+`s or of `-`s that is the whole of an operand (asar's `bra +`, and a label
    /// on a line of its own).
    fn anonymous_run(&self) -> bool {
        let Some(first) = self.tokens.get(self.pos).map(|t| t.kind) else {
            return false;
        };
        if !matches!(first, Plus | Minus) {
            return false;
        }
        let mut i = self.pos;
        while self.tokens.get(i).is_some_and(|t| t.kind == first) {
            i += 1;
        }
        if self.tokens.get(i).is_some_and(|t| t.kind == Colon) {
            i += 1; // `-:` is a label too
        }
        while self.tokens.get(i).is_some_and(|t| t.kind == Whitespace) {
            i += 1;
        }
        matches!(
            self.tokens.get(i).map(|t| t.kind),
            None | Some(Newline | Comment | Comma | RParen | RBracket)
        )
    }

    fn at_asar_directive(&self) -> bool {
        let word = self.tokens[self.pos].text.to_ascii_lowercase();
        ASAR_DIRECTIVES.contains(&word.as_str())
    }

    /// Whatever is left on the line must be nothing: otherwise an error, and skip it.
    fn end_of_line(&mut self) {
        if !matches!(self.peek(), None | Some(Newline)) {
            // An instruction at the very start of a line is read as a label (names there are
            // labels), which is the usual reason for text left over after it.
            let first = (0..self.pos)
                .rev()
                .take_while(|&i| self.tokens[i].kind != Newline)
                .last();
            let at_column_zero = first
                .and_then(|i| self.tokens.get(i))
                .filter(|t| t.kind == Ident)
                .map(|t| t.text.to_string())
                .filter(|w| m65c816_isa::names::lookup(w).is_some());
            match at_column_zero {
                Some(word) => self.error_here(format!(
                    "`{word}` starts the line, so it is read as a label: indent instructions \
                     (or end a label with a colon)"
                )),
                None => self.error_here("unexpected text at the end of the line"),
            }
            self.start(ErrorNode);
            while !matches!(self.peek(), None | Some(Newline)) {
                self.bump();
            }
            self.finish();
        }
        if self.at(Newline) {
            self.bump();
        }
    }

    fn label(&mut self) {
        self.start(Label);
        self.bump(); // the name
        self.skip_ws();
        if self.at(Colon) {
            self.bump();
        }
        self.finish();
    }

    fn assign(&mut self) {
        self.start(Assign);
        self.bump(); // the name
        self.skip_ws();
        self.bump(); // `=`, `:=`, `.set` or `.equ`
        self.expr();
        self.finish();
    }

    fn instruction(&mut self) {
        self.start(Instruction);
        self.bump(); // the mnemonic
        if self.at(DotIdent) {
            self.bump(); // a size suffix: lda.w
        }
        self.skip_ws();
        if !matches!(self.peek(), None | Some(Newline) | Some(Comment)) {
            if self.raw {
                self.start(OperandRaw);
                while !matches!(self.peek(), None | Some(Newline | Comment)) {
                    self.bump();
                }
                self.finish();
            } else {
                self.operand();
            }
        }
        self.finish();
    }

    fn directive(&mut self) {
        self.start(Directive);
        let is_macro = self.tokens[self.pos].text.eq_ignore_ascii_case(".macro");
        let is_define = self.tokens[self.pos].text.eq_ignore_ascii_case(".define");
        let is_raw = self.rules.bare_directives
            && [
                "namespace",
                "struct",
                "endstruct",
                "freespace",
                "freecode",
                "freedata",
            ]
            .iter()
            .any(|n| self.tokens[self.pos].text.eq_ignore_ascii_case(n));
        let is_arch = self.tokens[self.pos].text.eq_ignore_ascii_case(".arch");
        let is_linkage = is_raw
            || is_arch
            || [
                ".export",
                ".exportzp",
                ".import",
                ".importzp",
                ".global",
                ".globalzp",
            ]
            .iter()
            .any(|n| self.tokens[self.pos].text.eq_ignore_ascii_case(n));
        self.bump(); // .name
        self.skip_ws();
        if is_define || is_linkage {
            // `.define NAME replacement`: the replacement is text, not an expression. (And so is
            // `.export name: far`, which means nothing here. `.arch name` is text too.)
            let mut text = String::new();
            while !matches!(self.peek(), None | Some(Newline | Comment)) {
                text.push_str(self.tokens[self.pos].text);
                self.bump();
            }
            if is_arch && let Some(arch) = crate::arch::Arch::parse(text.trim()) {
                self.raw = arch != crate::arch::Arch::W65816;
            }
            self.finish();
            return;
        }
        if !matches!(self.peek(), None | Some(Newline) | Some(Comment)) {
            let mut first = true;
            loop {
                self.skip_ws();
                if self.at(Hash) {
                    // `#expr`: only macro invocations take these.
                    self.start(OperandImmediate);
                    self.bump();
                    self.expr();
                    self.finish();
                } else {
                    self.expr();
                }
                self.skip_ws();
                if self.at(Comma) {
                    self.bump();
                } else if is_macro && first && self.at(Ident) {
                    // `.macro name a, b`: the name is followed by the parameters, with no comma.
                } else {
                    break;
                }
                first = false;
            }
        }
        self.finish();
    }

    // --- operands ---

    fn operand(&mut self) {
        match self.peek() {
            Some(Hash) => {
                let checkpoint = self.builder.checkpoint();
                self.bump();
                self.expr();
                self.skip_ws();
                if self.at(Comma) {
                    // ca65 writes a block move as `mvn #src, #dst`.
                    self.start_at(checkpoint, OperandBlockMove);
                    self.block_move_rest();
                } else {
                    self.start_at(checkpoint, OperandImmediate);
                }
                self.finish();
            }
            Some(LParen) => self.indirect(),
            Some(LBracket) => self.indirect_long(),
            _ => self.plain(),
        }
    }

    /// `(e)`, `(e,x)`, `(e),y`, `(e,s),y`
    fn indirect(&mut self) {
        self.start(OperandIndirect);
        self.bump(); // (
        self.expr();
        self.skip_ws();
        if self.at(Comma) {
            self.bump();
            self.index_register();
        }
        self.skip_ws();
        self.expect(RParen, "expected `)`");
        self.skip_ws();
        if self.at(Comma) {
            self.bump();
            self.index_register();
        }
        self.finish();
    }

    /// `[e]`, `[e],y`
    fn indirect_long(&mut self) {
        self.start(OperandIndirectLong);
        self.bump(); // [
        self.expr();
        self.skip_ws();
        self.expect(RBracket, "expected `]`");
        self.skip_ws();
        if self.at(Comma) {
            self.bump();
            self.index_register();
        }
        self.finish();
    }

    /// `[prefix] e [,x|,y|,s]`, or `e,e` (block move).
    /// From the comma of `src, dst`.
    fn block_move_rest(&mut self) {
        self.bump();
        self.skip_ws();
        self.block_move_after_comma();
    }

    /// The second operand, and any more (a macro call with three arguments: the lowerer refuses
    /// them for a real instruction). Each may have a `#`, which means nothing here.
    fn block_move_after_comma(&mut self) {
        loop {
            if self.at(Hash) {
                self.bump();
            }
            self.expr();
            self.skip_ws();
            if !self.at(Comma) {
                break;
            }
            self.bump();
            self.skip_ws();
        }
    }

    fn plain(&mut self) {
        let checkpoint = self.builder.checkpoint();
        let mut node = OperandPlain;
        if matches!(self.peek(), Some(Lt | Bang | Gt)) {
            self.start_at(checkpoint, OperandPlain);
            self.start(SizePrefix);
            self.bump();
            self.finish();
            self.expr();
        } else if self.at_ca65_prefix() {
            // ca65's `a:`, `f:` and `z:`: force absolute, long or direct page.
            self.start_at(checkpoint, OperandPlain);
            self.start(SizePrefix);
            self.bump();
            self.bump();
            self.finish();
            self.expr();
        } else {
            self.expr();
            self.skip_ws();
            // Is the part after a comma an index register, or a second expression?
            if self.at(Comma) && !self.comma_is_index() {
                node = OperandBlockMove;
            }
            self.start_at(checkpoint, node);
        }
        self.skip_ws();
        if self.at(Comma) {
            self.bump();
            self.skip_ws();
            if node == OperandBlockMove {
                self.block_move_after_comma();
            } else {
                self.index_register();
            }
        }
        self.finish();
    }

    /// After a comma: is the next thing `x`, `y` or `s` (and nothing longer)?
    fn comma_is_index(&self) -> bool {
        let mut rest = self.tokens[self.pos..]
            .iter()
            .filter(|t| t.kind != Whitespace)
            .skip(1);
        match rest.next() {
            Some(t) if t.kind == Ident => {
                matches!(t.text.to_ascii_lowercase().as_str(), "x" | "y" | "s")
            }
            _ => false,
        }
    }

    fn index_register(&mut self) {
        self.skip_ws();
        if self.at(Ident) {
            self.bump();
        } else {
            self.error_here("expected an index register (x, y or s)");
        }
    }

    fn expect(&mut self, kind: SyntaxKind, message: &str) {
        if self.at(kind) {
            self.bump();
        } else {
            self.error_here(message);
        }
    }

    // --- expressions ---

    fn start_at(&mut self, checkpoint: Checkpoint, kind: SyntaxKind) {
        self.builder.start_node_at(checkpoint, kind.into());
    }

    fn expr(&mut self) {
        self.expr_bp(0);
    }

    fn expr_bp(&mut self, min_bp: u8) {
        let checkpoint = self.builder.checkpoint();
        self.skip_ws();
        match self.peek() {
            Some(Minus | Plus) if self.rules.anonymous_labels && self.anonymous_run() => {
                self.start_at(checkpoint, NameRef);
                let first = self.peek();
                while self.peek() == first {
                    self.bump();
                }
                self.finish();
            }
            Some(Minus | Plus | Tilde | Lt | Gt | Caret | Bang) => {
                self.start_at(checkpoint, Unary);
                self.bump();
                self.expr_bp(PREFIX_BP);
                self.finish();
            }
            Some(Number | Char) => {
                self.start_at(checkpoint, Literal);
                self.bump();
                self.finish();
            }
            Some(Ident)
                if (self.rules.any_name_calls
                    || crate::expr::is_native_call(self.tokens[self.pos].text))
                    && self
                        .tokens
                        .get(self.pos + 1)
                        .is_some_and(|t| t.kind == LParen) =>
            {
                // `name(arg, ...)`
                self.start_at(checkpoint, Call);
                self.bump();
                self.bump(); // (
                self.skip_ws();
                if !self.at(RParen) {
                    loop {
                        self.expr();
                        self.skip_ws();
                        if self.at(Comma) {
                            self.bump();
                        } else {
                            break;
                        }
                    }
                }
                self.skip_ws();
                self.expect(RParen, "expected `)`");
                self.finish();
            }
            Some(Colon) if self.rules.bank_prefix => {
                // asar's `:label` is the bank of the label.
                self.start_at(checkpoint, Unary);
                self.bump();
                self.expr_bp(PREFIX_BP);
                self.finish();
            }
            Some(Ident | DotIdent) => {
                self.start_at(checkpoint, NameRef);
                self.bump();
                // asar: `a.b.c` is one name (a struct member, say).
                while self.rules.sub_labels && self.at(DotIdent) {
                    self.bump();
                }
                self.finish();
            }
            Some(Star) => {
                self.start_at(checkpoint, PcRef);
                self.bump();
                self.finish();
            }
            Some(Str) => {
                self.start_at(checkpoint, StringLit);
                self.bump();
                self.finish();
            }
            Some(LParen) => {
                self.start_at(checkpoint, Paren);
                self.bump();
                self.expr();
                self.skip_ws();
                self.expect(RParen, "expected `)`");
                self.finish();
            }
            _ => {
                self.error_here("expected an expression");
                self.start_at(checkpoint, ErrorNode);
                if !matches!(self.peek(), None | Some(Newline | Comment | Comma)) {
                    self.bump();
                }
                self.finish();
                return;
            }
        }
        loop {
            self.skip_ws();
            let Some((left_bp, right_bp)) = self.peek().and_then(|k| binding_power(k, self.rules))
            else {
                break;
            };
            if left_bp < min_bp {
                break;
            }
            self.start_at(checkpoint, Binary);
            self.bump();
            self.expr_bp(right_bp);
            self.finish();
        }
    }
}

/// Unary operators bind tighter than every binary one (the loosest binary level is 9, whose
/// binding power is 18 and 19).
const PREFIX_BP: u8 = 22;

/// Left and right binding power of a binary operator (all left-associative).
fn binding_power(kind: SyntaxKind, rules: ParserRules) -> Option<(u8, u8)> {
    if rules.ca65_precedence {
        // ca65's levels: `+ - |` bind looser than `* / % & ^ << >>`, and comparisons looser still.
        let level = match kind {
            OrOr => 1,
            AndAnd => 2,
            Eq | EqEq | NotEq | Lt | Gt | LtEq | GtEq => 3,
            Plus | Minus | Pipe => 4,
            Star | Slash | Percent | Amp | Caret | Shl | Shr => 5,
            StarStar => 6,
            _ => return None,
        };
        return Some((level * 2, level * 2 + 1));
    }
    let level = match kind {
        OrOr => 1,
        AndAnd => 2,
        // A lone `=` compares too, as in ca65 (`.if debug = 1`).
        Eq | EqEq | NotEq | Lt | Gt | LtEq | GtEq => 3,
        Pipe => 4,
        Caret => 5,
        Amp => 6,
        Shl | Shr => 7,
        Plus | Minus => 8,
        Star | Slash | Percent => 9,
        StarStar => 10,
        _ => return None,
    };
    Some((level * 2, level * 2 + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tree as indented text, without whitespace tokens.
    fn dump(source: &str) -> String {
        fn walk(node: &SyntaxNode, depth: usize, out: &mut String) {
            use rowan::NodeOrToken::*;
            for child in node.children_with_tokens() {
                match child {
                    Node(n) => {
                        out.push_str(&format!("{}{:?}\n", "  ".repeat(depth), n.kind()));
                        walk(&n, depth + 1, out);
                    }
                    Token(t) if t.kind() != Whitespace && t.kind() != Newline => {
                        out.push_str(&format!(
                            "{}{:?} {:?}\n",
                            "  ".repeat(depth),
                            t.kind(),
                            t.text()
                        ));
                    }
                    Token(_) => {}
                }
            }
        }
        let parse = parse(source);
        let mut out = String::new();
        walk(&parse.syntax(), 0, &mut out);
        out
    }

    fn errors(source: &str) -> Vec<String> {
        parse(source)
            .errors
            .into_iter()
            .map(|e| e.message)
            .collect()
    }

    fn kinds_of_lines(source: &str) -> Vec<Vec<SyntaxKind>> {
        parse(source)
            .syntax()
            .children()
            .map(|line| line.children().map(|c| c.kind()).collect())
            .collect()
    }

    #[test]
    fn the_tree_is_lossless() {
        for source in [
            "",
            "start: lda #$12 ; hi\n  sta $2100,x\n\n.org $8000\nx = 1+2*3\n",
            "lda ( $10 ) , y",
            "bad ` stuff\n(((\n",
            "\r\nlda\r\n",
        ] {
            assert_eq!(
                parse(source).syntax().text().to_string(),
                source,
                "{source:?}"
            );
        }
    }

    #[test]
    fn labels_instructions_directives_assignments() {
        use SyntaxKind::*;
        assert_eq!(
            kinds_of_lines(
                "start:\nloop: nop\n  nop\n.org $8000\nname = 5\nbare_label\n    lda #1\n"
            ),
            [
                vec![Label],
                vec![Label, Instruction],
                vec![Instruction],
                vec![Directive],
                vec![Assign],
                vec![Label],
                vec![Instruction],
            ]
        );
    }

    #[test]
    fn a_label_in_column_zero_needs_no_colon_but_indented_names_are_instructions() {
        use SyntaxKind::*;
        assert_eq!(
            kinds_of_lines("name\n name\n name: nop"),
            [vec![Label], vec![Instruction], vec![Label, Instruction]]
        );
    }

    #[test]
    fn operand_forms() {
        use SyntaxKind::*;
        let operand_kind = |text: &str| {
            let tree = parse(text).syntax();
            let instr = tree
                .descendants()
                .find(|n| n.kind() == Instruction)
                .unwrap();
            instr.children().next().map(|n| n.kind())
        };
        assert_eq!(operand_kind(" nop"), None);
        assert_eq!(operand_kind(" lda #1"), Some(OperandImmediate));
        assert_eq!(operand_kind(" lda $10"), Some(OperandPlain));
        assert_eq!(operand_kind(" lda $10,x"), Some(OperandPlain));
        assert_eq!(operand_kind(" lda <$10"), Some(OperandPlain));
        assert_eq!(operand_kind(" lda ($10)"), Some(OperandIndirect));
        assert_eq!(operand_kind(" lda ($10,x)"), Some(OperandIndirect));
        assert_eq!(operand_kind(" lda ($10),y"), Some(OperandIndirect));
        assert_eq!(operand_kind(" lda ($10,s),y"), Some(OperandIndirect));
        assert_eq!(operand_kind(" lda [$10]"), Some(OperandIndirectLong));
        assert_eq!(operand_kind(" lda [$10],y"), Some(OperandIndirectLong));
        assert_eq!(operand_kind(" mvn $7e,$7f"), Some(OperandBlockMove));
        assert_eq!(operand_kind(" lda.w $10"), Some(OperandPlain));
    }

    #[test]
    fn expression_precedence_and_associativity() {
        assert_eq!(
            dump("x = 1+2*3\n"),
            "Line\n  Assign\n    Ident \"x\"\n    Eq \"=\"\n    Binary\n      Literal\n        Number \"1\"\n      Plus \"+\"\n      Binary\n        Literal\n          Number \"2\"\n        Star \"*\"\n        Literal\n          Number \"3\"\n"
        );
        // 8-2-1 is (8-2)-1: the left operand of the outer `-` is a Binary.
        let tree = parse("x = 8-2-1").syntax();
        let outer = tree.descendants().find(|n| n.kind() == Binary).unwrap();
        assert_eq!(outer.first_child().unwrap().kind(), Binary);
        assert_eq!(outer.last_child().unwrap().kind(), Literal);
        // `a | b & c` is `a | (b & c)`: & binds tighter.
        let tree = parse("x = 1|2&3").syntax();
        let outer = tree.descendants().find(|n| n.kind() == Binary).unwrap();
        assert_eq!(outer.last_child().unwrap().kind(), Binary);
    }

    #[test]
    fn unary_paren_and_pc() {
        assert!(errors("x = -(1+2)*3\n").is_empty());
        assert!(errors("x = <label+*\n").is_empty());
        assert!(errors(" lda #<label\n lda #>label\n lda #^label\n").is_empty());
        assert!(errors(" bra *+4\n").is_empty());
    }

    #[test]
    fn directives_take_expressions_and_strings() {
        assert!(errors(".db 1, $2, \"hi\", 'c'\n.dw label, label+1\n").is_empty());
        let tree = parse(".db \"hi\"").syntax();
        assert!(tree.descendants().any(|n| n.kind() == StringLit));
    }

    #[test]
    fn directive_arguments_may_be_immediates_for_macros() {
        let tree = parse(".mymac #1, label, \"s\"").syntax();
        let directive = tree.descendants().find(|n| n.kind() == Directive).unwrap();
        let kinds: Vec<_> = directive.children().map(|c| c.kind()).collect();
        assert_eq!(kinds, [OperandImmediate, NameRef, StringLit]);
    }

    #[test]
    fn errors_are_reported_and_parsing_continues() {
        assert_eq!(errors(" lda ($10\n nop\n"), ["expected `)`"]);
        assert_eq!(errors(" lda [$10\n"), ["expected `]`"]);
        assert_eq!(errors(" lda $10,\n"), ["expected an expression"]);
        assert_eq!(
            errors(" lda ($10,)\n"),
            ["expected an index register (x, y or s)"]
        );
        assert_eq!(errors(" lda #\n"), ["expected an expression"]);
        assert_eq!(
            errors(" lda $10 $20\n"),
            ["unexpected text at the end of the line"]
        );
        assert_eq!(errors(" lda 1 +\n"), ["expected an expression"]);
        // A bad line does not stop the next one.
        let parse = parse(" lda ($10\n nop\n");
        assert_eq!(parse.syntax().children().count(), 2);
        assert_eq!(parse.errors.len(), 1);
    }

    #[test]
    fn error_ranges_point_at_the_problem() {
        let result = parse("nop\n lda #\n");
        assert_eq!(result.errors.len(), 1);
        // The error is at the newline after `#`, offset 10.
        assert_eq!(u32::from(result.errors[0].range.start()), 10);
    }

    #[test]
    fn a_stray_token_in_an_expression_is_consumed() {
        let result = parse(" lda #`\n nop\n");
        assert_eq!(result.errors.len(), 1);
        assert_eq!(result.syntax().text().to_string(), " lda #`\n nop\n");
    }
}
