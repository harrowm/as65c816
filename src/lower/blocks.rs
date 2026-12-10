//! Blocks that are collected before they are used: `.struct`, `.enum`, `.macro` and `.rept`.

use super::*;

impl Lowerer<'_> {
    pub(super) fn start_block(
        &mut self,
        is_enum: bool,
        node: &SyntaxNode,
        loc: Loc,
    ) -> Option<Collect> {
        let name = node
            .children()
            .next()
            .filter(|n| n.kind() == SyntaxKind::NameRef)
            .and_then(|n| first_significant(&n))
            .map(|t| t.text().to_string());
        let Some(name) = name else {
            self.error(
                "E0003",
                "a name is needed: `.struct Name` or `.enum Name`",
                Some(loc),
            );
            let mut c = Self::discarded(false, loc);
            c.block = Some((is_enum, String::new()));
            return Some(c);
        };
        let mut c = Self::discarded(false, loc);
        c.block = Some((is_enum, name));
        Some(c)
    }

    /// Define the constants of a finished `.struct` (`Name::member` = offset, `Name::size`) or
    /// `.enum` (`Name::member` = value, `Name::count`).
    pub(super) fn finish_block(&mut self, done: Collect) {
        let Some((is_enum, name)) = done.block else {
            return;
        };
        if name.is_empty() {
            return; // refused when it started
        }
        let id = FileId(u32::try_from(self.files.len()).unwrap_or(u32::MAX));
        let label = format!(
            "{} body (at line {})",
            if is_enum { ".enum" } else { ".struct" },
            {
                self.files[done.loc.file.0 as usize]
                    .line_col(done.loc.range.start().into())
                    .0
            }
        );
        // An `.enum` lists its members as ca65 does: one a line or several with commas between,
        // indented or not. Each becomes a line of its own, a bare name as a label.
        let body = if is_enum {
            let mut out = String::new();
            for line in done.body.lines() {
                let (code, comment) = line.split_once(';').unwrap_or((line, ""));
                for piece in code.split(',') {
                    let piece = piece.trim();
                    let bare = piece.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                    match piece {
                        "" => {}
                        _ if bare && !self.machine.arch.has_mnemonic(piece) => {
                            out.push_str(&format!("{piece}:\n"));
                        }
                        _ => out.push_str(&format!(" {piece}\n")),
                    }
                }
                let _ = comment;
            }
            out
        } else {
            done.body.clone()
        };
        self.files.push(SourceFile::new(label, body.clone()));
        let parsed = self.cache.parse(&body);
        // Syntax errors in the body were reported when the file was read.
        let mut next = 0i64; // the next offset or value
        let mut members = 0i64;
        // Inside a `.union`: where it starts, and the largest member so far.
        let mut union: Option<(i64, i64)> = None;
        for line in parsed.syntax().children() {
            let loc = Loc {
                file: id,
                range: line.text_range(),
            };
            let errors_before = self.errors;
            let mut member: Option<String> = None;
            let mut value: Option<i64> = None;
            let mut size: Option<i64> = None;
            for node in line.children() {
                match node.kind() {
                    SyntaxKind::Label => {
                        member = first_significant(&node).map(|t| t.text().to_string());
                    }
                    SyntaxKind::Assign if is_enum => {
                        member = first_significant(&node).map(|t| t.text().to_string());
                        let expr = node.children().next().and_then(|n| self.expr(&n, loc));
                        value = expr.and_then(|e| self.known_value(&e, loc));
                        if value.is_none() {
                            member = None;
                        }
                    }
                    SyntaxKind::Directive if !is_enum => {
                        match first_significant(&node)
                            .map(|t| t.text().to_ascii_lowercase())
                            .as_deref()
                        {
                            Some(".union") => union = Some((next, 0)),
                            Some(".endunion") => match union.take() {
                                Some((start, widest)) => next = start + widest,
                                None => self.error(
                                    "E0003",
                                    "`.endunion` without a `.union`",
                                    Some(loc),
                                ),
                            },
                            _ => size = self.member_size(&node, loc),
                        }
                    }
                    SyntaxKind::ErrorNode => {}
                    _ => self.error(
                        "E0003",
                        if is_enum {
                            "an `.enum` holds only names, or `name = value`"
                        } else {
                            "a `.struct` holds only `name .ds N`, `.byte`, `.word` and `.long` members"
                        },
                        Some(loc),
                    ),
                }
            }
            if is_enum {
                let Some(member) = member else { continue };
                let at = value.unwrap_or(next);
                self.define_const(&format!("{name}::{member}"), at, loc);
                next = at + 1;
                members += 1;
            } else if let Some(size) = size {
                if let Some(member) = member {
                    self.define_const(&format!("{name}::{member}"), next, loc);
                }
                match union.as_mut() {
                    Some((_, widest)) => *widest = (*widest).max(size),
                    None => next += size,
                }
            } else if member.is_some() && self.errors == errors_before {
                self.error(
                    "E0003",
                    "a struct member needs a size: `name .ds N`",
                    Some(loc),
                );
            }
        }
        if union.is_some() {
            self.error(
                "E0003",
                "`.union` is never closed with `.endunion`",
                Some(done.loc),
            );
        }
        let (last, total) = if is_enum {
            ("count", members)
        } else {
            ("size", next)
        };
        self.define_const(&format!("{name}::{last}"), total, done.loc);
    }

    pub(super) fn start_macro(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Collect> {
        let args: Vec<SyntaxNode> = node.children().collect();
        let names: Option<Vec<String>> = args
            .iter()
            .map(|a| {
                (a.kind() == SyntaxKind::NameRef)
                    .then(|| first_significant(a).map(|t| t.text().to_string()))
                    .flatten()
            })
            .collect();
        let Some(mut names) = names.filter(|n| !n.is_empty()) else {
            self.error(
                "E0003",
                "`.macro` needs a name, then parameter names: `.macro name a, b`",
                Some(loc),
            );
            return Some(Self::discarded(true, loc));
        };
        let name = names.remove(0);
        if names::lookup(&name).is_some() && !self.machine.no_cpu {
            // A package may offer a name that is an instruction here (`bge`): the instruction does
            // the same, so it is the one that stays.
            if self.in_macpack {
                return Some(Self::discarded(true, loc));
            }
            self.error(
                "E0003",
                format!("`{name}` is an instruction; choose another macro name"),
                Some(loc),
            );
            return Some(Self::discarded(true, loc));
        }
        Some(Collect {
            macro_def: Some((name, names)),
            count: 0,
            body: String::new(),
            depth: 0,
            loc,
            block: None,
            counter: None,
        })
    }

    pub(super) fn start_rept(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Collect> {
        let Some(count) = self.const_eval(node.children().next().as_ref(), loc, ".rept") else {
            return Some(Self::discarded(false, loc));
        };
        if !(0..=65536).contains(&count) {
            self.error(
                "E0012",
                format!("`.rept` count {count} is out of range (0..65536)"),
                Some(loc),
            );
            return Some(Self::discarded(false, loc));
        }
        let counter = node
            .children()
            .nth(1)
            .and_then(|n| first_significant(&n))
            .filter(|t| t.kind() == SyntaxKind::Ident)
            .map(|t| t.text().to_string());
        Some(Collect {
            macro_def: None,
            count,
            body: String::new(),
            depth: 0,
            loc,
            block: None,
            counter,
        })
    }

    pub(super) fn repeat(&mut self, collect: Collect, _current: &str) {
        for n in 0..collect.count {
            let body = match &collect.counter {
                None => collect.body.clone(),
                Some(name) => lex(&collect.body)
                    .iter()
                    .map(|t| {
                        if t.kind == SyntaxKind::Ident && t.text == name {
                            n.to_string()
                        } else {
                            t.text.to_string()
                        }
                    })
                    .collect(),
            };
            self.expand("rept", body, collect.loc);
        }
    }
}
