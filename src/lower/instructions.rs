//! Instructions and their operands (including the other CPUs' instructions).

use super::*;

impl Lowerer<'_> {
    /// From here on the instructions are for `arch`.
    pub(super) fn set_arch(&mut self, arch: Arch) {
        self.machine.arch = arch;
        self.cache.raw = arch != Arch::W65816;
    }

    /// An instruction of the SPC700 or the Super FX: its operand is text, which the CPU's module
    /// reads; what comes back is the ways to encode it, with the expressions read here.
    pub(super) fn other_cpu(
        &mut self,
        node: &SyntaxNode,
        mnemonic: &str,
        loc: Loc,
    ) -> Option<Item> {
        let suffix = match token_of(node, SyntaxKind::DotIdent) {
            None => None,
            Some(t) => match t.text().to_ascii_lowercase().as_str() {
                ".b" => Some(1),
                ".w" => Some(2),
                other => {
                    self.error(
                        "E0003",
                        format!("unknown size suffix `{other}` (use .b or .w)"),
                        Some(loc),
                    );
                    return None;
                }
            },
        };
        let operand = node
            .children()
            .find(|c| c.kind() == SyntaxKind::OperandRaw)
            .map(|c| c.text().to_string())
            .unwrap_or_default();
        let templates =
            match crate::arch::encode(self.machine.arch, mnemonic, suffix, operand.trim()) {
                Ok(templates) => templates,
                Err(message) => {
                    self.error("E0014", message, Some(loc));
                    return None;
                }
            };
        let mut candidates = Vec::new();
        for template in templates {
            let mut fields = Vec::new();
            for field in template.fields {
                fields.push(CandidateField {
                    expr: self.expr_text(&field.src, loc)?,
                    width: field.width,
                    kind: field.kind,
                });
            }
            candidates.push(Candidate {
                bytes: template.bytes,
                fields,
            });
        }
        Some(Item::Fields(candidates))
    }

    /// An expression written as text (the part of an operand that a CPU module cut out).
    pub(super) fn expr_text(&mut self, text: &str, loc: Loc) -> Option<Expr> {
        let saved = std::mem::replace(&mut self.cache.raw, false);
        let dot = self.rules.directive_prefix;
        let parsed = self.cache.parse(&format!("{dot}db {text}\n"));
        self.cache.raw = saved;
        if !parsed.errors.is_empty() {
            self.error("E0003", format!("`{text}` is not an expression"), Some(loc));
            return None;
        }
        let syntax = parsed.syntax();
        let expr = syntax
            .descendants()
            .find(|n| n.kind() == SyntaxKind::Directive)?
            .children()
            .next()?;
        self.expr(&expr, loc)
    }

    /// `rep #$20` and `sep #$30`: the register widths that `.asize` and `.isize` report.
    pub(super) fn follow_widths(&mut self, node: &SyntaxNode) {
        let Some(word) = first_significant(node) else {
            return;
        };
        let up = match word.text().to_ascii_lowercase().as_str() {
            "rep" => 16,
            "sep" => 8,
            _ => return,
        };
        let text = node.text().to_string();
        let Some(operand) = text.trim().get(3..).map(str::trim) else {
            return;
        };
        let Some(operand) = operand.strip_prefix('#') else {
            return;
        };
        let Some(bits) = self.ca_value(operand) else {
            return;
        };
        if bits & 0x20 != 0 {
            self.machine.asize = up;
        }
        if bits & 0x10 != 0 {
            self.machine.isize = up;
        }
    }

    pub(super) fn instruction(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Item> {
        let name = first_significant(node)?;
        if self.macros.contains_key(&name.text().to_ascii_lowercase()) {
            let operand = node.children().find(|c| !is_expr(c.kind()));
            let args = operand.map_or_else(Vec::new, |o| Self::split_args(&o.text().to_string()));
            self.invoke(name.text(), args, loc);
            return None;
        }
        if self.machine.arch != Arch::W65816 {
            return self.other_cpu(node, name.text(), loc);
        }
        let word_lower = name.text().to_ascii_lowercase();
        let alias_refused = Mnemonic::parse(name.text()).is_none()
            && !self.rules.aliases.contains(&word_lower.as_str());
        let Some(resolved) = names::lookup(name.text()).filter(|_| !alias_refused) else {
            let word = name.text().to_ascii_lowercase();
            let hint = if crate::dialect::DIRECTIVES.contains(&word.as_str()) && !self.dotless() {
                format!(
                    " (`{word}` is a directive: write `.{word}`, or drop `--no-dotless` / `dotless = false` to write it without the dot)"
                )
            } else {
                String::new()
            };
            self.error(
                "E0002",
                format!("unknown instruction `{}`{hint}", name.text()),
                Some(loc),
            );
            return None;
        };
        if !self.rules.size_suffixes && token_of(node, SyntaxKind::DotIdent).is_some() {
            self.error(
                "E0003",
                format!("`{}` has no size suffix in this language", name.text()),
                Some(loc),
            );
            return None;
        }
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
        // asar reads a size suffix on a branch and ignores it.
        let suffix = if self.rules.branch_suffix_ignored
            && matches!(
                resolved.mnemonic,
                Mnemonic::BRA
                    | Mnemonic::BRL
                    | Mnemonic::BCC
                    | Mnemonic::BCS
                    | Mnemonic::BEQ
                    | Mnemonic::BNE
                    | Mnemonic::BMI
                    | Mnemonic::BPL
                    | Mnemonic::BVC
                    | Mnemonic::BVS
            ) {
            None
        } else {
            suffix
        };
        let operand = match node.children().find(|c| !is_expr(c.kind())) {
            None => Operand::None,
            Some(op) => self.operand(&op, loc)?,
        };
        // A form the language refuses (the real assembler does).
        let form = {
            let name = word_lower.as_str();
            let suffixed = token_of(node, SyntaxKind::DotIdent).map_or(name.to_string(), |t| {
                format!("{name}{}", t.text().to_ascii_lowercase())
            });
            let hash = node.text().to_string().contains('#');
            [
                Some(suffixed),
                matches!(
                    (&operand, resolved.mnemonic),
                    (Operand::Immediate(_), Mnemonic::PEA)
                        | (Operand::BlockMove(..), Mnemonic::MVN | Mnemonic::MVP)
                )
                .then_some(())
                .filter(|_| hash)
                .map(|_| format!("{name} #")),
                matches!(operand, Operand::None).then(|| format!("{name} <none>")),
                matches!(operand, Operand::IndirectLong { .. }).then(|| format!("{name} []")),
            ]
        };
        if let Some(refused) = form
            .into_iter()
            .flatten()
            .find(|f| self.rules.refused_forms.contains(&f.as_str()))
        {
            self.error(
                "E0014",
                format!("this language has no `{refused}`"),
                Some(loc),
            );
            return None;
        }
        // `brk`, `cop` and `wdm` take a signature byte, which ca65 writes without a `#`.
        let operand = match operand {
            Operand::Plain {
                force: None,
                expr,
                index: None,
            } if self.rules.bare_signature
                && matches!(
                    resolved.mnemonic,
                    Mnemonic::BRK | Mnemonic::COP | Mnemonic::WDM
                ) =>
            {
                Operand::Immediate(expr)
            }
            other => other,
        };
        // A dialect may give the instruction a meaning of its own (asar's `inx #3`).
        let operand = match frontend::for_dialect(self.cache.dialect).pseudo_opcode(
            self,
            resolved.mnemonic,
            resolved.mode,
            suffix,
            operand,
            loc,
        ) {
            frontend::Pseudo::Plain(operand) => operand,
            frontend::Pseudo::Done(item) => return item,
        };
        Some(Item::Instr(Instr {
            mnemonic: resolved.mnemonic,
            mode: resolved.mode,
            suffix,
            operand,
        }))
    }

    pub(super) fn index(&mut self, token: &SyntaxToken, loc: Loc) -> Option<Index> {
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
    pub(super) fn registers(
        &mut self,
        node: &SyntaxNode,
        loc: Loc,
    ) -> Option<(Vec<Index>, Vec<Index>)> {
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

    pub(super) fn operand(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Operand> {
        use SyntaxKind::*;
        let exprs: Vec<SyntaxNode> = node.children().filter(|c| is_expr(c.kind())).collect();
        match node.kind() {
            OperandImmediate => Some(Operand::Immediate(self.expr(exprs.first()?, loc)?)),
            OperandBlockMove if exprs.len() > 2 => {
                self.error("E0003", "too many operands", Some(loc));
                None
            }
            OperandBlockMove => {
                let (a, b) = (
                    self.expr(exprs.first()?, loc)?,
                    self.expr(exprs.get(1)?, loc)?,
                );
                Some(Operand::BlockMove(a, b))
            }
            OperandPlain => {
                let prefix = node
                    .children()
                    .find(|c| c.kind() == SizePrefix)
                    .and_then(|p| first_significant(&p));
                let force = prefix.as_ref().map(|t| match (t.kind(), t.text()) {
                    (Lt, _) => Force::Direct,
                    (Bang, _) => Force::Absolute,
                    (Ident, "z" | "Z") => Force::Direct,
                    (Ident, "a" | "A") => Force::Absolute,
                    _ => Force::Long,
                });
                let mut expr = self.expr(exprs.first()?, loc)?;
                // `<x` is the low byte of x, as in ca65, and addresses direct page. (`z:x` only
                // says which mode, and leaves the value alone.)
                if prefix.is_some_and(|t| t.kind() == Lt) {
                    expr = Expr::Unary(UnOp::Low, Box::new(expr));
                }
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
    pub(super) fn registers_plain(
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
}
