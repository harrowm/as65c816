//! Conditional assembly: `.if` and its relatives, and the ones that must wait for an address.

use super::*;

impl Lowerer<'_> {
    /// The condition of an `.if` that is not known while reading (it names an address): the
    /// expression, to be decided by the assembler, if the dialect allows it.
    pub(super) fn late_condition(&mut self, node: Option<&SyntaxNode>, loc: Loc) -> Option<Expr> {
        if !self.cache.dialect.profile().placement.late_conditionals {
            return None;
        }
        let expr = self.expr(node?, loc)?;
        let pc = self.read_time_pc(&expr, loc);
        let env = Env {
            symbols: &self.names.consts,
            pc,
            lenient: false,
            funcs: None,
        };
        // (A name with no value yet, or a function only the assembler can answer.)
        matches!(
            expr.eval(&env, &mut false),
            Err(crate::expr::EvalError::Undefined(_) | crate::expr::EvalError::UnknownFunction(_))
        )
        .then_some(expr)
    }

    pub(super) fn push_late(&mut self, item: LateIf, loc: Loc) {
        self.stmts.push(Stmt {
            loc,
            item: Item::Late(item),
        });
    }

    pub(super) fn conditional(&mut self, name: &str, node: &SyntaxNode, loc: Loc) {
        let first_arg = node.children().next();
        match name {
            ".if" | ".ifdef" | ".ifndef" | ".ifblank" | ".ifnblank" | ".ifconst" | ".ifp02"
            | ".ifp02x" | ".ifpc02" | ".ifpsc02" | ".ifp816" | ".ifpce02" | ".ifpdtv"
            | ".ifpm740" | ".ifp4510" | ".ifp45gs02" | ".ifp6280" | ".ifpsweet16" | ".ifpwc02" => {
                let parent_active = self.active();
                let truth = if !parent_active {
                    false
                } else if name.starts_with(".ifp") {
                    // Is this the CPU now? (The 6502 family this assembler does not have are never.)
                    match name {
                        ".ifp02" => self.machine.cpu == CpuLevel::Nmos6502,
                        ".ifpc02" | ".ifpsc02" => self.machine.cpu == CpuLevel::Cmos65C02,
                        ".ifp816" => self.machine.cpu == CpuLevel::W65C816,
                        _ => false,
                    }
                } else if name == ".if" {
                    if let Some(expr) = self.late_condition(first_arg.as_ref(), loc) {
                        self.push_late(LateIf::If(expr), loc);
                        self.conds.open_late(parent_active);
                        return;
                    }
                    self.const_eval(first_arg.as_ref(), loc, ".if")
                        .is_some_and(|v| v != 0)
                } else {
                    if !matches!(name, ".ifdef" | ".ifndef") {
                        self.error(
                            "E0003",
                            format!("`{name}` is not supported here"),
                            Some(loc),
                        );
                        return;
                    }
                    let defined = first_arg
                        .as_ref()
                        .filter(|a| a.kind() == SyntaxKind::NameRef)
                        .and_then(first_significant)
                        .map(|t| self.names.known.contains(&self.scoped(t.text())));
                    match defined {
                        Some(d) => d == (name == ".ifdef"),
                        None => {
                            self.error("E0003", format!("`{name}` needs a name"), Some(loc));
                            false
                        }
                    }
                };
                self.conds.open(parent_active, truth);
            }
            ".elseif" | ".else" => {
                let Some(frame) = self.conds.last() else {
                    self.error(
                        "E0003",
                        format!("`{name}` without a matching `.if`"),
                        Some(loc),
                    );
                    return;
                };
                if frame.seen_else {
                    self.error("E0003", format!("`{name}` after `.else`"), Some(loc));
                    return;
                }
                let (parent_active, taken) = (frame.parent_active, frame.taken);
                if frame.late && parent_active {
                    if name == ".else" {
                        self.push_late(LateIf::Else, loc);
                        self.conds.last_mut().expect("checked").seen_else = true;
                    } else if let Some(expr) = self.late_condition(first_arg.as_ref(), loc) {
                        self.push_late(LateIf::ElseIf(expr), loc);
                    } else if let Some(v) = self.const_eval(first_arg.as_ref(), loc, ".elseif") {
                        // (Known while reading: the assembler gets it as a number.)
                        self.push_late(
                            LateIf::ElseIf(Expr::Num {
                                value: v,
                                digits: None,
                            }),
                            loc,
                        );
                    }
                    return;
                }
                let elseif = name == ".elseif";
                let truth = |this: &mut Self| {
                    if elseif {
                        this.const_eval(first_arg.as_ref(), loc, ".elseif")
                            .is_some_and(|v| v != 0)
                    } else {
                        true
                    }
                };
                // (The condition is only worked out where the branch could be taken.)
                let take = parent_active && !taken && truth(self);
                self.conds.next_branch(|| take, !elseif);
            }
            _ => match self.conds.close() {
                None => self.error("E0003", "`.endif` without a matching `.if`", Some(loc)),
                Some(frame) if frame.late && frame.parent_active => {
                    self.push_late(LateIf::End, loc);
                }
                Some(_) => {}
            },
        }
    }
}
