//! asar's SPC700 blocks (`spcblock`, `endspcblock`, `arch spc700-inline`).

use super::*;

impl Lowerer<'_> {
    pub(super) fn spc_push(&mut self, loc: Loc, item: Item) {
        self.stmts.push(Stmt { loc, item });
    }

    /// Open a block that runs at `dest`: its length (found at the end), its address, and the code.
    /// The label that marks the end.
    pub(super) fn spc_open(&mut self, dest: Expr, loc: Loc) -> String {
        self.asar.spc_count += 1;
        let start = format!("\u{4}spc{}s", self.asar.spc_count);
        let end = format!("\u{4}spc{}e", self.asar.spc_count);
        let length = Expr::Binary(
            crate::expr::BinOp::Sub,
            Box::new(Expr::Name(end.clone())),
            Box::new(Expr::Name(start.clone())),
        );
        self.names.known.insert(start.clone());
        self.names.known.insert(end.clone());
        let word = |e| Item::Data {
            width: 2,
            items: vec![DataItem::Value(e)],
        };
        self.spc_push(loc, word(length));
        self.spc_push(loc, word(dest.clone()));
        self.spc_push(loc, Item::Rom(RomItem::Base(dest)));
        self.spc_push(loc, Item::Label(start));
        end
    }

    /// Close a block: its end is here.
    pub(super) fn spc_close(&mut self, end: String, loc: Loc) {
        self.spc_push(loc, Item::Label(end));
        self.spc_push(loc, Item::Rom(RomItem::BaseOff));
    }

    /// `spcblock address [nspc]`. (`spcblock address custom macro` is checked as asar checks it, and
    /// refused as asar refuses it: asar itself has not built custom blocks yet.)
    pub(super) fn asar_spcblock(&mut self, rest: &str, loc: Loc) {
        let words: Vec<&str> = rest.split_whitespace().collect();
        let (address, kind, macro_name) = match words.as_slice() {
            [address] => (*address, None, None),
            [address, kind] => (*address, Some(*kind), None),
            [address, kind, name] => (*address, Some(*kind), Some(*name)),
            [] => {
                self.error("E0003", "too few arguments to `spcblock`", Some(loc));
                return;
            }
            _ => {
                self.error("E0003", "too many arguments to `spcblock`", Some(loc));
                return;
            }
        };
        let custom = kind.is_some_and(|k| k.eq_ignore_ascii_case("custom"));
        let problem = match (kind, macro_name) {
            (Some(k), None) if k.eq_ignore_ascii_case("nspc") => None,
            (Some(_), None) if custom => {
                Some("a custom `spcblock` must name a macro: `spcblock address custom macro`")
            }
            (Some(_), None) => Some("unknown `spcblock` type (the types are `nspc` and `custom`)"),
            (_, Some(_)) if !custom => {
                Some("only the `custom` type of `spcblock` takes a fourth argument")
            }
            (_, Some(name)) => match self.asar.macros.get(&name.to_ascii_lowercase()) {
                None => Some("the macro named for a custom `spcblock` does not exist"),
                Some(m) if !m.variadic => Some(
                    "a custom `spcblock` macro must be variadic (end its arguments with `...`)",
                ),
                Some(m) if m.params.len() != 3 => {
                    Some("a custom `spcblock` macro must have three fixed arguments")
                }
                Some(_) => Some(
                    "custom `spcblock` types are not supported (asar does not support them either)",
                ),
            },
            (None, None) => None,
        };
        if let Some(problem) = problem {
            self.error("E0003", problem, Some(loc));
            return;
        }
        let Some(dest) = self.expr_text(address, loc) else {
            return;
        };
        let end = self.spc_open(dest, loc);
        // Labels in the block are in a namespace of their own (asar: `:SPCBLOCK:_` before the
        // namespace there was): they do not clash with the program's, and the program does not see
        // them. Names that are not found in it are looked for outside, as in any namespace.
        let outer = (self.shared.rom.ns_list.clone(), self.shared.rom.ns_nested);
        let inner = format!(":SPCBLOCK:_{}", self.asar_prefix());
        self.shared.rom.ns_list = vec![inner.strip_suffix('_').unwrap_or(&inner).to_string()];
        self.shared.rom.ns_nested = false;
        self.asar
            .spc_blocks
            .push((self.machine.arch, end, loc, outer));
        self.set_arch(Arch::Spc700);
    }

    /// `endspcblock [execute address]`
    pub(super) fn asar_endspcblock(&mut self, rest: &str, loc: Loc) {
        let Some((back, end, _, outer)) = self.asar.spc_blocks.pop() else {
            self.error("E0003", "`endspcblock` without an `spcblock`", Some(loc));
            return;
        };
        self.spc_close(end, loc);
        let words: Vec<&str> = rest.split_whitespace().collect();
        // The address to execute is read inside the block, where its labels are visible.
        let execute = match words.as_slice() {
            [] => Some(None),
            ["execute", address] => self.expr_text(address, loc).map(Some),
            _ => {
                self.error(
                    "E0003",
                    "`endspcblock` is `endspcblock` or `endspcblock execute address`",
                    Some(loc),
                );
                Some(None)
            }
        };
        (self.shared.rom.ns_list, self.shared.rom.ns_nested) = outer;
        self.set_arch(back);
        if let Some(Some(address)) = execute {
            // The end of the data: a zero length, then where to start.
            let word = |e| Item::Data {
                width: 2,
                items: vec![DataItem::Value(e)],
            };
            let zero = Expr::Num {
                value: 0,
                digits: None,
            };
            self.spc_push(loc, word(zero));
            self.spc_push(loc, word(address));
        }
    }

    /// Inside `arch spc700-inline`: `org` starts a block, `startpos` is where the data ends up
    /// starting.
    pub(super) fn asar_spc_inline_word(&mut self, word: &str, rest: &str, loc: Loc) {
        match word {
            "org" => {
                let Some(dest) = self.expr_text(rest, loc) else {
                    return;
                };
                if let Some(inline) = &mut self.asar.spc_inline
                    && let Some(end) = inline.open.take()
                {
                    self.spc_close(end, loc);
                }
                let end = self.spc_open(dest, loc);
                if let Some(inline) = &mut self.asar.spc_inline {
                    inline.open = Some(end);
                    inline.loc = loc;
                }
            }
            "startpos" => {
                if let Some(expr) = self.expr_text(rest, loc)
                    && let Some(inline) = &mut self.asar.spc_inline
                {
                    inline.startpos = expr;
                }
            }
            _ => self.error(
                "E0003",
                format!("`{word}` cannot be used in `arch spc700-inline`"),
                Some(loc),
            ),
        }
    }

    /// Leaving `arch spc700-inline`: the block ends, and a zero length and the start position
    /// follow.
    pub(super) fn asar_spc_leave_inline(&mut self) {
        let Some(inline) = self.asar.spc_inline.take() else {
            return;
        };
        let loc = inline.loc;
        if let Some(end) = inline.open {
            self.spc_close(end, loc);
        }
        let word = |e| Item::Data {
            width: 2,
            items: vec![DataItem::Value(e)],
        };
        let zero = Expr::Num {
            value: 0,
            digits: None,
        };
        self.spc_push(loc, word(zero));
        self.spc_push(loc, word(inline.startpos));
    }

    /// At the end of the program: an inline block is finished, and an `spcblock` still open is a
    /// mistake.
    pub(super) fn asar_spc_finish(&mut self) {
        self.asar_spc_leave_inline();
        if let Some(&(_, _, loc, _)) = self.asar.spc_blocks.last() {
            self.error("E0003", "`spcblock` without an `endspcblock`", Some(loc));
        }
    }
}
