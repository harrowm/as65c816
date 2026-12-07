//! Lowering: from the syntax trees of the entry file and everything it includes, to a flat list of
//! statements the assembler passes can run over. This is where `.include` and `.incbin` are
//! resolved (through the [`SourceLoader`]) and where every "this is not valid here" is reported.

use rowan::{NodeOrToken, TextRange};

use crate::diag::{Diagnostic, DiagnosticSink, FileId, Span};
use crate::expr::{BinOp, Expr, UnOp, parse_number, unescape};
use crate::opcodes_ext::Force;
use crate::parser::parse;
use crate::source::SourceLoader;
use crate::syntax::{SyntaxKind, SyntaxNode, SyntaxToken};
use m65c816_isa::names;
use m65c816_isa::opcodes::{Mnemonic, Mode};

/// Includes nested deeper than this are an error (a cycle is caught earlier).
const MAX_INCLUDE_DEPTH: usize = 32;

/// A source file that was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
}

impl SourceFile {
    /// The 1-based line and column (in characters) of a byte offset.
    pub fn line_col(&self, offset: u32) -> (usize, usize) {
        let offset = (offset as usize).min(self.text.len());
        let before = &self.text[..offset];
        let line = before.matches('\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        (line, before[line_start..].chars().count() + 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Loc {
    pub file: FileId,
    pub range: TextRange,
}

impl Loc {
    pub fn span(self) -> Span {
        Span {
            file: self.file,
            start: self.range.start().into(),
            end: self.range.end().into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Index {
    X,
    Y,
    S,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndirectKind {
    /// `(e)`
    Plain,
    /// `(e,x)`
    X,
    /// `(e),y`
    Y,
    /// `(e,s),y`
    StackY,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Operand {
    None,
    Immediate(Expr),
    Plain {
        force: Option<Force>,
        expr: Expr,
        index: Option<Index>,
    },
    Indirect {
        expr: Expr,
        kind: IndirectKind,
    },
    IndirectLong {
        expr: Expr,
        y: bool,
    },
    BlockMove(Expr, Expr),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Instr {
    pub mnemonic: Mnemonic,
    /// Set by an alias that fixes the mode (`INA` is `INC A`).
    pub mode: Option<Mode>,
    /// From a `.b`/`.w`/`.l` suffix on the mnemonic.
    pub suffix: Option<Force>,
    pub operand: Operand,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DataItem {
    Value(Expr),
    Bytes(Vec<u8>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WidthChange {
    A8,
    A16,
    I8,
    I16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    Label(String),
    Assign(String, Expr),
    Org(Expr),
    Data { width: u8, items: Vec<DataItem> },
    Space { count: Expr, fill: Option<Expr> },
    Width(WidthChange),
    Bytes(Vec<u8>),
    Instr(Instr),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stmt {
    pub loc: Loc,
    pub item: Item,
}

pub(crate) struct Lowered {
    pub files: Vec<SourceFile>,
    pub stmts: Vec<Stmt>,
    pub errors: usize,
}

/// Read `entry` and everything it includes.
pub(crate) fn lower(
    entry: &str,
    loader: &dyn SourceLoader,
    sink: &mut dyn DiagnosticSink,
) -> Lowered {
    let mut lowerer = Lowerer {
        loader,
        sink,
        files: Vec::new(),
        stmts: Vec::new(),
        errors: 0,
        stack: Vec::new(),
    };
    lowerer.file(entry, None, None);
    Lowered {
        files: lowerer.files,
        stmts: lowerer.stmts,
        errors: lowerer.errors,
    }
}

struct Lowerer<'a> {
    loader: &'a dyn SourceLoader,
    sink: &'a mut dyn DiagnosticSink,
    files: Vec<SourceFile>,
    stmts: Vec<Stmt>,
    errors: usize,
    /// The names of the files being included, outermost first.
    stack: Vec<String>,
}

fn is_expr(kind: SyntaxKind) -> bool {
    use SyntaxKind::*;
    matches!(
        kind,
        Literal | NameRef | PcRef | StringLit | Unary | Binary | Paren | ErrorNode
    )
}

/// The first token child that is not whitespace, a comment or a newline.
fn first_significant(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .find(|t| !t.kind().is_trivia() && t.kind() != SyntaxKind::Newline)
}

fn token_of(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .find(|t| t.kind() == kind)
}

fn strip_quotes(text: &str) -> &str {
    text.get(1..text.len().saturating_sub(1)).unwrap_or("")
}

impl Lowerer<'_> {
    fn error(&mut self, code: &'static str, message: impl Into<String>, loc: Option<Loc>) {
        let mut diagnostic = Diagnostic::error(code, message);
        if let Some(loc) = loc {
            diagnostic = diagnostic.with_span(loc.span());
        }
        self.errors += 1;
        self.sink.report(diagnostic);
    }

    fn file(&mut self, request: &str, including: Option<&str>, at: Option<Loc>) {
        if self.stack.len() >= MAX_INCLUDE_DEPTH {
            self.error(
                "E0005",
                format!("includes are nested more than {MAX_INCLUDE_DEPTH} deep"),
                at,
            );
            return;
        }
        let loaded = match self.loader.load(request, including) {
            Ok(loaded) => loaded,
            Err(e) => {
                self.error("E0004", e.to_string(), at);
                return;
            }
        };
        if self.stack.contains(&loaded.name) {
            self.error("E0005", format!("`{}` includes itself", loaded.name), at);
            return;
        }
        let Ok(text) = String::from_utf8(loaded.bytes) else {
            self.error("E0004", format!("`{}` is not valid UTF-8", loaded.name), at);
            return;
        };
        let id = FileId(u32::try_from(self.files.len()).unwrap_or(u32::MAX));
        self.files.push(SourceFile {
            name: loaded.name.clone(),
            text,
        });
        self.stack.push(loaded.name.clone());

        let text = self.files[id.0 as usize].text.clone();
        let parsed = parse(&text);
        for e in &parsed.errors {
            self.error(
                "E0001",
                e.message.clone(),
                Some(Loc {
                    file: id,
                    range: e.range,
                }),
            );
        }
        for line in parsed.syntax().children() {
            for node in line.children() {
                let loc = Loc {
                    file: id,
                    range: node.text_range(),
                };
                if let Some(item) = self.statement(&node, loc, &loaded.name) {
                    self.stmts.push(Stmt { loc, item });
                }
            }
        }
        self.stack.pop();
    }

    fn statement(&mut self, node: &SyntaxNode, loc: Loc, current: &str) -> Option<Item> {
        match node.kind() {
            SyntaxKind::Label => Some(Item::Label(first_significant(node)?.text().to_string())),
            SyntaxKind::Assign => {
                let name = first_significant(node)?.text().to_string();
                let value = self.expr(&node.children().next()?, loc)?;
                Some(Item::Assign(name, value))
            }
            SyntaxKind::Instruction => self.instruction(node, loc),
            SyntaxKind::Directive => self.directive(node, loc, current),
            // An ErrorNode: already reported by the parser.
            _ => None,
        }
    }

    // --- instructions ---

    fn instruction(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Item> {
        let name = first_significant(node)?;
        let Some(resolved) = names::lookup(name.text()) else {
            self.error(
                "E0002",
                format!("unknown instruction `{}`", name.text()),
                Some(loc),
            );
            return None;
        };
        let suffix = match token_of(node, SyntaxKind::DotIdent) {
            None => None,
            Some(t) => match t.text().to_ascii_lowercase().as_str() {
                ".b" => Some(Force::Direct),
                ".w" => Some(Force::Absolute),
                ".l" => Some(Force::Long),
                other => {
                    self.error(
                        "E0003",
                        format!("unknown size suffix `{other}` (use .b, .w or .l)"),
                        Some(loc),
                    );
                    return None;
                }
            },
        };
        let operand = match node.children().find(|c| !is_expr(c.kind())) {
            None => Operand::None,
            Some(op) => self.operand(&op, loc)?,
        };
        Some(Item::Instr(Instr {
            mnemonic: resolved.mnemonic,
            mode: resolved.mode,
            suffix,
            operand,
        }))
    }

    fn index(&mut self, token: &SyntaxToken, loc: Loc) -> Option<Index> {
        match token.text().to_ascii_lowercase().as_str() {
            "x" => Some(Index::X),
            "y" => Some(Index::Y),
            "s" => Some(Index::S),
            other => {
                self.error(
                    "E0003",
                    format!("`{other}` is not an index register (use x, y or s)"),
                    Some(loc),
                );
                None
            }
        }
    }

    /// The identifier tokens (index registers) of an operand node, split at the closing bracket:
    /// those inside it, and those after it.
    fn registers(&mut self, node: &SyntaxNode, loc: Loc) -> Option<(Vec<Index>, Vec<Index>)> {
        let (mut inside, mut after) = (Vec::new(), Vec::new());
        let mut closed = false;
        for token in node
            .children_with_tokens()
            .filter_map(NodeOrToken::into_token)
        {
            match token.kind() {
                SyntaxKind::RParen | SyntaxKind::RBracket => closed = true,
                SyntaxKind::Ident => {
                    let index = self.index(&token, loc)?;
                    if closed {
                        after.push(index)
                    } else {
                        inside.push(index)
                    }
                }
                _ => {}
            }
        }
        Some((inside, after))
    }

    fn operand(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Operand> {
        use SyntaxKind::*;
        let exprs: Vec<SyntaxNode> = node.children().filter(|c| is_expr(c.kind())).collect();
        match node.kind() {
            OperandImmediate => Some(Operand::Immediate(self.expr(exprs.first()?, loc)?)),
            OperandBlockMove => {
                let (a, b) = (
                    self.expr(exprs.first()?, loc)?,
                    self.expr(exprs.get(1)?, loc)?,
                );
                Some(Operand::BlockMove(a, b))
            }
            OperandPlain => {
                let force = node
                    .children()
                    .find(|c| c.kind() == SizePrefix)
                    .and_then(|p| first_significant(&p))
                    .map(|t| match t.kind() {
                        Lt => Force::Direct,
                        Bang => Force::Absolute,
                        _ => Force::Long,
                    });
                let expr = self.expr(exprs.first()?, loc)?;
                let (_, after) = self.registers_plain(node, loc)?;
                Some(Operand::Plain {
                    force,
                    expr,
                    index: after,
                })
            }
            OperandIndirect => {
                let expr = self.expr(exprs.first()?, loc)?;
                let (inside, after) = self.registers(node, loc)?;
                let kind = match (inside.as_slice(), after.as_slice()) {
                    ([], []) => IndirectKind::Plain,
                    ([Index::X], []) => IndirectKind::X,
                    ([], [Index::Y]) => IndirectKind::Y,
                    ([Index::S], [Index::Y]) => IndirectKind::StackY,
                    _ => {
                        self.error(
                            "E0003",
                            "not an addressing mode: use (e), (e,x), (e),y or (e,s),y",
                            Some(loc),
                        );
                        return None;
                    }
                };
                Some(Operand::Indirect { expr, kind })
            }
            OperandIndirectLong => {
                let expr = self.expr(exprs.first()?, loc)?;
                let (inside, after) = self.registers(node, loc)?;
                match (inside.as_slice(), after.as_slice()) {
                    ([], []) => Some(Operand::IndirectLong { expr, y: false }),
                    ([], [Index::Y]) => Some(Operand::IndirectLong { expr, y: true }),
                    _ => {
                        self.error(
                            "E0003",
                            "not an addressing mode: use [e] or [e],y",
                            Some(loc),
                        );
                        None
                    }
                }
            }
            _ => None,
        }
    }

    /// For a plain operand the index register, if any, is the identifier after the comma.
    fn registers_plain(
        &mut self,
        node: &SyntaxNode,
        loc: Loc,
    ) -> Option<(Vec<Index>, Option<Index>)> {
        let mut index = None;
        for token in node
            .children_with_tokens()
            .filter_map(NodeOrToken::into_token)
        {
            if token.kind() == SyntaxKind::Ident {
                index = Some(self.index(&token, loc)?);
            }
        }
        Some((Vec::new(), index))
    }

    // --- directives ---

    fn directive(&mut self, node: &SyntaxNode, loc: Loc, current: &str) -> Option<Item> {
        let name = first_significant(node)?;
        let name = name.text().to_ascii_lowercase();
        let args: Vec<SyntaxNode> = node.children().collect();
        // How many arguments each directive takes.
        let (min, max) = match name.as_str() {
            ".org" | ".include" => (1, 1),
            ".a8" | ".a16" | ".i8" | ".i16" => (0, 0),
            ".ds" | ".space" => (1, 2),
            ".incbin" => (1, 3),
            ".db" | ".byte" | ".dw" | ".word" | ".dl" | ".long" => (1, usize::MAX),
            _ => {
                self.error("E0002", format!("unknown directive `{name}`"), Some(loc));
                return None;
            }
        };
        if !(min..=max).contains(&args.len()) {
            let wanted = if min == max {
                format!("{min}")
            } else if max == usize::MAX {
                format!("at least {min}")
            } else {
                format!("{min} to {max}")
            };
            self.error(
                "E0003",
                format!("`{name}` takes {wanted} argument(s), not {}", args.len()),
                Some(loc),
            );
            return None;
        }
        match name.as_str() {
            ".org" => Some(Item::Org(self.expr(&args[0], loc)?)),
            ".a8" => Some(Item::Width(WidthChange::A8)),
            ".a16" => Some(Item::Width(WidthChange::A16)),
            ".i8" => Some(Item::Width(WidthChange::I8)),
            ".i16" => Some(Item::Width(WidthChange::I16)),
            ".ds" | ".space" => {
                let count = self.expr(&args[0], loc)?;
                let fill = match args.get(1) {
                    Some(node) => Some(self.expr(node, loc)?),
                    None => None,
                };
                Some(Item::Space { count, fill })
            }
            ".db" | ".byte" | ".dw" | ".word" | ".dl" | ".long" => {
                let width = match name.as_str() {
                    ".db" | ".byte" => 1,
                    ".dw" | ".word" => 2,
                    _ => 3,
                };
                let mut items = Vec::new();
                for arg in &args {
                    if arg.kind() == SyntaxKind::StringLit {
                        if width != 1 {
                            self.error(
                                "E0003",
                                format!("a string is only allowed in .db, not `{name}`"),
                                Some(loc),
                            );
                            return None;
                        }
                        items.push(DataItem::Bytes(self.string(arg)?.into_bytes()));
                    } else {
                        items.push(DataItem::Value(self.expr(arg, loc)?));
                    }
                }
                Some(Item::Data { width, items })
            }
            ".include" => {
                let file = self.string_arg(&args[0], loc, "a file name in quotes")?;
                self.file(&file, Some(current), Some(loc));
                None // the included file's statements were added in place
            }
            ".incbin" => {
                let file = self.string_arg(&args[0], loc, "a file name in quotes")?;
                let number =
                    |this: &mut Self, node: Option<&SyntaxNode>| -> Option<Option<usize>> {
                        let Some(node) = node else { return Some(None) };
                        match this.expr(node, loc)? {
                            Expr::Num { value, .. } if value >= 0 => Some(Some(value as usize)),
                            _ => {
                                this.error(
                                "E0003",
                                "an .incbin offset and length must be plain non-negative numbers",
                                Some(loc),
                            );
                                None
                            }
                        }
                    };
                let offset = number(self, args.get(1))?.unwrap_or(0);
                let length = number(self, args.get(2))?;
                let loaded = match self.loader.load(&file, Some(current)) {
                    Ok(loaded) => loaded,
                    Err(e) => {
                        self.error("E0004", e.to_string(), Some(loc));
                        return None;
                    }
                };
                let bytes = loaded.bytes;
                let end = length.map_or(bytes.len(), |l| offset.saturating_add(l));
                if offset > bytes.len() || end > bytes.len() {
                    self.error(
                        "E0004",
                        format!("`{}` has only {} byte(s)", loaded.name, bytes.len()),
                        Some(loc),
                    );
                    return None;
                }
                Some(Item::Bytes(bytes[offset..end].to_vec()))
            }
            _ => None,
        }
    }

    fn string(&mut self, node: &SyntaxNode) -> Option<String> {
        let token = first_significant(node)?;
        Some(unescape(strip_quotes(token.text())))
    }

    fn string_arg(&mut self, node: &SyntaxNode, loc: Loc, what: &str) -> Option<String> {
        if node.kind() == SyntaxKind::StringLit {
            self.string(node)
        } else {
            self.error("E0003", format!("expected {what}"), Some(loc));
            None
        }
    }

    // --- expressions ---

    fn expr(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Expr> {
        use SyntaxKind::*;
        match node.kind() {
            Literal => {
                let token = first_significant(node)?;
                if token.kind() == Char {
                    let body = unescape(strip_quotes(token.text()));
                    return Some(Expr::Num {
                        value: i64::from(u32::from(body.chars().next()?)),
                        digits: None,
                    });
                }
                match parse_number(token.text()) {
                    Some((value, digits)) => Some(Expr::Num { value, digits }),
                    None => {
                        self.error(
                            "E0006",
                            format!("`{}` is not a valid number", token.text()),
                            Some(loc),
                        );
                        None
                    }
                }
            }
            NameRef => Some(Expr::Name(first_significant(node)?.text().to_string())),
            PcRef => Some(Expr::Pc),
            Paren => self.expr(&node.children().next()?, loc),
            Unary => {
                let op = match first_significant(node)?.kind() {
                    Minus => UnOp::Neg,
                    Plus => UnOp::Plus,
                    Tilde => UnOp::Not,
                    Lt => UnOp::Low,
                    Gt => UnOp::High,
                    _ => UnOp::Bank,
                };
                Some(Expr::Unary(
                    op,
                    Box::new(self.expr(&node.children().next()?, loc)?),
                ))
            }
            Binary => {
                let op = match first_significant(node)?.kind() {
                    Plus => BinOp::Add,
                    Minus => BinOp::Sub,
                    Star => BinOp::Mul,
                    Slash => BinOp::Div,
                    Amp => BinOp::And,
                    Pipe => BinOp::Or,
                    Caret => BinOp::Xor,
                    Shl => BinOp::Shl,
                    _ => BinOp::Shr,
                };
                let mut operands = node.children();
                let left = self.expr(&operands.next()?, loc)?;
                let right = self.expr(&operands.next()?, loc)?;
                Some(Expr::Binary(op, Box::new(left), Box::new(right)))
            }
            StringLit => {
                self.error(
                    "E0003",
                    "a string is only allowed in .db, .include and .incbin",
                    Some(loc),
                );
                None
            }
            _ => None,
        }
    }
}
