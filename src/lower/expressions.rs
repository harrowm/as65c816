//! Expressions: names, calls and the arithmetic that is worked out while reading.

use super::*;

impl Lowerer<'_> {
    /// asar's `name(args)`: the functions that work at read time, or one the program defined.
    pub(super) fn call(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Expr> {
        let name = first_significant(node)?.text().to_ascii_lowercase();
        let args: Vec<SyntaxNode> = node.children().collect();
        let number = |value: i64| {
            Some(Expr::Num {
                value,
                digits: None,
            })
        };
        let text_of = |this: &mut Self, n: &SyntaxNode| match n.kind() {
            SyntaxKind::StringLit => this.string(n),
            _ => Some(n.text().to_string()),
        };
        match (name.as_str(), args.len()) {
            // The cycles from one label to another, in the order the code is written: the fewest
            // (`cycles`) or the most (`cycles_max`). The assembler keeps a running total at every
            // label, in a symbol of its own.
            // With one label it runs to the first `rts`, `rtl` or `rti` after it, return included.
            ("cycles" | "cycles_max", 1) => {
                let (from, to) = if name == "cycles" {
                    ("cyc", "cycr")
                } else {
                    ("cycx", "cycrx")
                };
                let Expr::Name(label) = self.expr(&args[0], loc)? else {
                    self.error(
                        "E0003",
                        format!("`{name}` takes a label: `{name}(routine)`"),
                        Some(loc),
                    );
                    return None;
                };
                let hide = |prefix: &str| {
                    Expr::Name(
                        label
                            .split('\u{2}')
                            .map(|c| format!("\u{4}{prefix}:{c}"))
                            .collect::<Vec<_>>()
                            .join("\u{2}"),
                    )
                };
                Some(Expr::Binary(
                    BinOp::Sub,
                    Box::new(hide(to)),
                    Box::new(hide(from)),
                ))
            }
            ("cycles" | "cycles_max", 2) => {
                let prefix = if name == "cycles" { "cyc" } else { "cycx" };
                let mut ends = Vec::new();
                for a in &args {
                    let Expr::Name(label) = self.expr(a, loc)? else {
                        self.error(
                            "E0003",
                            format!("`{name}` takes two labels: `{name}(from, to)`"),
                            Some(loc),
                        );
                        return None;
                    };
                    let hidden: Vec<String> = label
                        .split('\u{2}')
                        .map(|c| format!("\u{4}{prefix}:{c}"))
                        .collect();
                    ends.push(Expr::Name(hidden.join("\u{2}")));
                }
                let to = ends.pop()?;
                let from = ends.pop()?;
                Some(Expr::Binary(BinOp::Sub, Box::new(to), Box::new(from)))
            }
            ("defined", 1) => {
                let wanted = text_of(self, &args[0])?;
                let truth = self.names.known.contains(&self.scoped(&wanted))
                    || frontend::for_dialect(self.cache.dialect).is_text_defined(self, &wanted);
                number(i64::from(truth))
            }
            ("stringsequal" | "stringsequalnocase", 2) => {
                let (a, b) = (text_of(self, &args[0])?, text_of(self, &args[1])?);
                let equal = if name == "stringsequal" {
                    a == b
                } else {
                    a.eq_ignore_ascii_case(&b)
                };
                number(i64::from(equal))
            }
            (
                "readfile1" | "readfile2" | "readfile3" | "readfile4" | "canreadfile1"
                | "canreadfile2" | "canreadfile3" | "canreadfile4" | "canreadfile" | "filesize"
                | "getfilestatus",
                1..=3,
            ) if frontend::for_dialect(self.cache.dialect).reads_files() => {
                let file = text_of(self, &args[0])?;
                let mut numbers = Vec::new();
                for a in &args[1..] {
                    let e = self.expr(a, loc)?;
                    numbers.push(self.known_value(&e, loc)?);
                }
                let current = self.files[loc.file.0 as usize].name.clone();
                let bytes = self
                    .loader
                    .load(&file, Some(&current))
                    .ok()
                    .map(|l| l.bytes);
                let read = |width: usize, at: i64| -> Option<i64> {
                    let at = usize::try_from(at).ok()?;
                    let b = bytes.as_ref()?.get(at..at.checked_add(width)?)?;
                    Some(b.iter().rev().fold(0i64, |sum, b| sum << 8 | i64::from(*b)))
                };
                let width = name
                    .as_bytes()
                    .last()
                    .filter(|b| b.is_ascii_digit())
                    .map(|b| usize::from(b - b'0'));
                let value = match (name.as_str(), numbers.as_slice()) {
                    ("filesize", []) => bytes.as_ref().map_or(0, |b| b.len() as i64),
                    ("getfilestatus", []) => i64::from(bytes.is_none()),
                    ("canreadfile", [at, len]) => i64::from(bytes.as_ref().is_some_and(|b| {
                        usize::try_from(*at)
                            .ok()
                            .zip(usize::try_from(*len).ok())
                            .is_some_and(|(a, l)| a.saturating_add(l) <= b.len())
                    })),
                    (n, [at]) if n.starts_with("canreadfile") => {
                        i64::from(read(width?, *at).is_some())
                    }
                    (n, [at]) if n.starts_with("readfile") => match read(width?, *at) {
                        Some(v) => v,
                        None => {
                            self.error(
                                "E0004",
                                format!("cannot read from `{file}` at {at}"),
                                Some(loc),
                            );
                            return None;
                        }
                    },
                    (n, [at, default]) if n.starts_with("readfile") => {
                        read(width?, *at).unwrap_or(*default)
                    }
                    _ => {
                        self.error("E0003", format!("`{name}` is used wrongly"), Some(loc));
                        return None;
                    }
                };
                number(value)
            }
            ("bank", 1) => Some(Expr::Unary(UnOp::Bank, Box::new(self.expr(&args[0], loc)?))),
            ("pc", 0) => Some(Expr::Pc),
            ("sizeof" | "objectsize", 1) => {
                let key = text_of(self, &args[0])?;
                let key = key.trim();
                let Some((size, object)) =
                    frontend::for_dialect(self.cache.dialect).struct_sizes(self, key)
                else {
                    self.error("E0003", format!("there is no struct `{key}`"), Some(loc));
                    return None;
                };
                number(if name == "sizeof" { size } else { object })
            }
            _ => {
                let texts: Vec<String> = args.iter().map(|a| a.text().to_string()).collect();
                let Some(body) =
                    frontend::for_dialect(self.cache.dialect).function_text(self, &name, &texts)
                else {
                    // Something the evaluator knows, or a mistake it will report.
                    let mut out = Vec::new();
                    for (i, a) in args.iter().enumerate() {
                        // `select(0.1, a, b)`: a fraction is true (see `float_truth`).
                        let truth = (name == "select" && i == 0)
                            .then(|| self.float_truth(a))
                            .flatten();
                        out.push(match truth {
                            Some(t) => Expr::Num {
                                value: i64::from(t),
                                digits: None,
                            },
                            None => self.expr(a, loc)?,
                        });
                    }
                    return Some(Expr::Func(name, out));
                };
                let parsed = self.cache.parse(&format!("db {body}"));
                let syntax = parsed.syntax();
                let expr = syntax
                    .descendants()
                    .find(|n| n.kind() == SyntaxKind::Directive)?
                    .children()
                    .next()?;
                self.expr(&expr, loc)
            }
        }
    }

    pub(super) fn string(&mut self, node: &SyntaxNode) -> Option<String> {
        let token = first_significant(node)?;
        Some(unescape(strip_quotes(token.text())))
    }

    pub(super) fn string_arg(&mut self, node: &SyntaxNode, loc: Loc, what: &str) -> Option<String> {
        if node.kind() == SyntaxKind::StringLit {
            self.string(node)
        } else {
            self.error("E0003", format!("expected {what}"), Some(loc));
            None
        }
    }

    // --- expressions ---

    /// How asar is doing its math now: `math pri` and `math round`, as set or as the `asar 1.90`
    /// line made them the default.
    pub(super) fn math_mode(&self) -> crate::expr::MathMode {
        crate::expr::MathMode {
            pri: self.shared.math_pri || self.shared.default_math_pri,
            truncate: self.shared.math_round && !self.shared.default_math_round_off,
        }
    }

    /// The value of math that has to be worked out in floating point (a decimal, a function such as
    /// `sin`, or in asar a division with `math round` off); `None` for anything else. In the
    /// native syntax the operators have their usual priority, and a name that is a constant known
    /// by now (a `.repeat` counter, an `=` equate) has its value.
    pub(super) fn float_math(&self, node: &SyntaxNode) -> Option<f64> {
        let text = node.text().to_string();
        let text = text.as_str();
        if self.rules.native_float_math {
            if !(has_decimal_point(text)
                || crate::expr::calls_native_math(text)
                || self.uses_decimal_name(node))
            {
                return None;
            }
            return self.float_tree(node, false);
        }
        let mode = self.math_mode();
        // With priorities on, asar's operators bind as the dialect's table says: the tree gives
        // the same answer. Left to right (its default, as xkas did it) is the text's order.
        if mode.pri && has_decimal_point(text)
            || mode.pri && crate::expr::calls_float_function(text)
        {
            return self.float_tree(node, mode.truncate);
        }
        self.float_math_text(text)
    }

    /// A name with a whole value, known from now on and emitted as an assignment.
    pub(super) fn define_const(&mut self, name: &str, value: i64, loc: Loc) {
        self.names.known.insert(name.to_string());
        self.names.consts.insert(name.to_string(), value);
        let item = Item::Assign(
            name.to_string(),
            Expr::Num {
                value,
                digits: None,
            },
        );
        self.stmts.push(Stmt { loc, item });
    }

    /// The fractional value of an equate's expression (a decimal stays a decimal for the math that
    /// names it; the whole number is what an integer field takes).
    pub(super) fn decimal_value(&self, node: &SyntaxNode) -> Option<f64> {
        if self.rules.native_float_math {
            self.float_math(node).filter(|f| f.fract() != 0.0)
        } else {
            None
        }
    }

    /// Remember (or forget) that `name` holds a decimal.
    pub(super) fn set_decimal(&mut self, name: &str, decimal: Option<f64>) {
        match decimal {
            Some(f) => self.names.decimals.insert(name.to_string(), f),
            None => self.names.decimals.remove(name),
        };
    }

    /// The value of a constant the native syntax has (`pi`, `tau`, `e`, `sqrt2`), unless the
    /// program defines the name itself.
    fn builtin_constant(&self, name: &str) -> Option<f64> {
        if !self.rules.native_float_math || self.names.known.contains(name) {
            return None;
        }
        crate::expr::NATIVE_CONSTANTS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| *v)
    }

    /// Does the expression use a name that is a decimal equate (`TAU = 6.28`) or a built-in
    /// constant (`pi`)? Either one makes it floating point math.
    fn uses_decimal_name(&self, node: &SyntaxNode) -> bool {
        node.descendants()
            .filter(|n| n.kind() == SyntaxKind::NameRef)
            .any(|n| {
                let name = self.resolved_name(&n);
                self.names.decimals.contains_key(&name)
                    || (!self.names.consts.contains_key(&name)
                        && self.builtin_constant(&name).is_some())
            })
    }

    /// The name a `NameRef` stands for: scoped, and the setting of it in force (`.set`).
    fn resolved_name(&self, node: &SyntaxNode) -> String {
        let whole: String = node
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| !t.kind().is_trivia())
            .map(|t| t.text().to_string())
            .collect();
        let name = self.scoped(&whole);
        self.names.alias.get(&name).cloned().unwrap_or(name)
    }

    /// Is this number true, when it is a fraction? asar casts a value to a whole number, but a test
    /// (`if`, `while`, `select`) looks at the fraction once `math round` is off (`asar 1.90`): 0.1
    /// is true there. (With `math round` on every step has already been cut to a whole number.)
    pub(super) fn float_truth(&self, node: &SyntaxNode) -> Option<bool> {
        if self.rules.native_float_math || self.math_mode().truncate {
            return None;
        }
        if !has_decimal_point(&node.text().to_string()) {
            return None;
        }
        self.float_math(node).map(|f| f != 0.0)
    }

    /// The same for asar, which does its arithmetic on the text of the expression, in its own
    /// order and with its own rounding (`math pri`, `math round`).
    pub(super) fn float_math_text(&self, text: &str) -> Option<f64> {
        let mode = self.math_mode();
        let wanted = has_decimal_point(text)
            || crate::expr::calls_float_function(text)
            || !mode.pri
            || (!mode.truncate && text.contains('/'));
        if !wanted {
            return None;
        }
        crate::expr::eval_float(text, mode)
    }

    /// A number worked out in floating point from the syntax tree, so that the operators bind as
    /// the language's own table says (`None` for anything that is not a number by now: a label, a
    /// string, an operator it does not know). The functions and operators are
    /// [`crate::expr::float_function`] and [`crate::expr::float_operator`], the same as asar's.
    fn float_tree(&self, node: &SyntaxNode, truncate: bool) -> Option<f64> {
        use SyntaxKind::*;
        match node.kind() {
            Literal => {
                let token = first_significant(node)?;
                let text = token.text();
                if token.kind() == Char {
                    return None;
                }
                let value = if text.contains('.') {
                    text.parse::<f64>().ok()
                } else {
                    parse_number(text).map(|(v, _)| v as f64)
                }?;
                Some(if truncate { value.trunc() } else { value })
            }
            NameRef => {
                let name = self.resolved_name(node);
                match self.names.decimals.get(&name) {
                    Some(decimal) => Some(*decimal),
                    None => self
                        .names
                        .consts
                        .get(&name)
                        .map(|v| *v as f64)
                        .or_else(|| self.builtin_constant(&name)),
                }
            }
            Paren => self.float_tree(&node.children().next()?, truncate),
            Unary => {
                let rules = self.cache.dialect.expr_rules();
                let value = self.float_tree(&node.children().next()?, truncate)?;
                match rules.prefix_op(first_significant(node)?.kind())? {
                    crate::dialects::Prefix::Op(UnOp::Neg) => Some(-value),
                    crate::dialects::Prefix::Op(UnOp::Plus) => Some(value),
                    crate::dialects::Prefix::Op(UnOp::Not) => Some(!(value as i64) as f64),
                    _ => None,
                }
            }
            Binary => {
                let rules = self.cache.dialect.expr_rules();
                let op = rules.binary_op(first_significant(node)?.kind())?.op;
                let name = match op {
                    BinOp::Add => "+",
                    BinOp::Sub => "-",
                    BinOp::Mul => "*",
                    BinOp::Div => "/",
                    BinOp::Mod => "%",
                    BinOp::Pow => "**",
                    BinOp::And => "&",
                    BinOp::Or => "|",
                    BinOp::Xor => "^",
                    BinOp::Shl => "<<",
                    BinOp::Shr => ">>",
                    BinOp::Eq => "==",
                    BinOp::Ne => "!=",
                    BinOp::Lt => "<",
                    BinOp::Gt => ">",
                    BinOp::Le => "<=",
                    BinOp::Ge => ">=",
                    BinOp::LAnd => "&&",
                    BinOp::LOr => "||",
                };
                let mut operands = node.children();
                let mut left = self.float_tree(&operands.next()?, truncate)?;
                if truncate {
                    // (`math round`: the running result is cut to a whole number before each operator.)
                    left = left.trunc();
                }
                let right = self.float_tree(&operands.next()?, truncate)?;
                crate::expr::float_operator(name, left, right)
            }
            Call => {
                let name = first_significant(node)?.text().to_ascii_lowercase();
                // (A function the language does not have is left for `call` to report.)
                if self
                    .rules
                    .builtin_functions
                    .is_some_and(|known| !known.contains(&name.as_str()))
                {
                    return None;
                }
                let args = node
                    .children()
                    .map(|a| self.float_tree(&a, truncate))
                    .collect::<Option<Vec<_>>>()?;
                crate::expr::float_function(&name, &args)
            }
            _ => None,
        }
    }

    pub(super) fn expr(&mut self, node: &SyntaxNode, loc: Loc) -> Option<Expr> {
        use SyntaxKind::*;
        // asar does its math in floating point: a sum of decimals is worked out as one (and so is
        // a division, once `math round` is off: `7/2*2` is 7 there, and 6 with whole numbers).
        if matches!(node.kind(), Binary | Call | Paren | Unary)
            || (node.kind() == NameRef
                && self.rules.native_float_math
                && self.uses_decimal_name(node))
        {
            if let Some(known) = self.rules.builtin_functions {
                // A function the language does not have is an error, whoever works the math out
                // (unless the program defined one of that name).
                for call in node.descendants().filter(|n| n.kind() == Call) {
                    let name = first_significant(&call)?.text().to_ascii_lowercase();
                    let texts: Vec<String> =
                        call.children().map(|a| a.text().to_string()).collect();
                    if !known.contains(&name.as_str())
                        && frontend::for_dialect(self.cache.dialect)
                            .function_text(self, &name, &texts)
                            .is_none()
                    {
                        self.error(
                            "E0016",
                            format!("`{name}` is not a function of this language"),
                            Some(loc),
                        );
                        return None;
                    }
                }
            }
            let text = node.text().to_string();
            if let Some(f) = self.float_math(node) {
                // A whole number (give or take rounding) is that; anything else is at least one
                // away from zero, so that it still counts as "not zero". (What a trig or log
                // function, or a division of whole numbers, gives is cut off like a C cast,
                // which is what a table of them wants.)
                let value = if self.rules.native_float_math {
                    // A result that is a whole number give or take rounding (`sin(pi/2) * 256`) is
                    // that number; any other is cut off toward zero (`round()` is there for more).
                    crate::numeric::cut_toward_zero(f)
                } else {
                    crate::numeric::cut_asar(f, crate::expr::calls_float_function(&text))
                };
                return Some(Expr::Num {
                    value,
                    digits: None,
                });
            }
        }
        match node.kind() {
            Literal => {
                let token = first_significant(node)?;
                if token.kind() == Char {
                    let body = unescape(strip_quotes(token.text()));
                    let c = body.chars().next()?;
                    return Some(Expr::Num {
                        value: self
                            .shared
                            .char_table
                            .get(&c)
                            .copied()
                            .unwrap_or_else(|| i64::from(u32::from(c))),
                        digits: None,
                    });
                }
                // Where fractions are cut off (not rounded away from zero), `1.9` is 1.
                let cut = self.rules.native_float_math
                    && token.text().contains('.')
                    && token.text().parse::<f64>().is_ok();
                match parse_number(token.text()) {
                    Some(_) if cut => Some(Expr::Num {
                        value: crate::numeric::truncate(token.text().parse::<f64>().unwrap_or(0.0)),
                        digits: None,
                    }),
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
            NameRef
                if matches!(
                    first_significant(node)?.kind(),
                    SyntaxKind::Plus | SyntaxKind::Minus
                ) =>
            {
                // The nearest `-` before, or the next `+` after.
                let text: String = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .map(|t| t.text().to_string())
                    .collect();
                let defined = self.shared.anonymous.get(&text).copied().unwrap_or(0);
                let n = if text.starts_with('+') {
                    defined + 1
                } else {
                    defined
                };
                Some(Expr::Name(format!(
                    "\u{1}{}{text}{n}",
                    self.shared.anon_prefix
                )))
            }
            NameRef => {
                let whole: String = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .filter(|t| !t.kind().is_trivia())
                    .map(|t| t.text().to_string())
                    .collect();
                if let Some(name) =
                    frontend::for_dialect(self.cache.dialect).reference(self, &whole)
                {
                    return Some(Expr::Name(name));
                }
                let name = self.scoped(&whole);
                let name = self.in_scope_ref(&name);
                let name = self.names.alias.get(&name).cloned().unwrap_or(name);
                for part in name.split('\u{2}') {
                    self.names.used.insert(part.to_string());
                }
                if self.cache.auto_import
                    && !matches!(name.to_ascii_lowercase().as_str(), "a" | "x" | "y" | "s")
                    && self.names.referenced_set.insert(name.clone())
                {
                    self.names.referenced.push(name.clone());
                }
                Some(Expr::Name(name))
            }
            Call => self.call(node, loc),
            PcRef => Some(Expr::Pc),
            Paren => self.expr(&node.children().next()?, loc),
            Unary if first_significant(node)?.kind() == Bang => {
                // `!e` is 1 when `e` is 0.
                Some(Expr::Binary(
                    BinOp::Eq,
                    Box::new(self.expr(&node.children().next()?, loc)?),
                    Box::new(Expr::Num {
                        value: 0,
                        digits: None,
                    }),
                ))
            }
            Unary => {
                let rules = self.cache.dialect.expr_rules();
                let op = match rules.prefix_op(first_significant(node)?.kind()) {
                    Some(crate::dialects::Prefix::Op(op)) => op,
                    _ => UnOp::Bank,
                };
                Some(Expr::Unary(
                    op,
                    Box::new(self.expr(&node.children().next()?, loc)?),
                ))
            }
            Binary => {
                let op = self
                    .cache
                    .dialect
                    .expr_rules()
                    .binary_op(first_significant(node)?.kind())
                    .map_or(BinOp::LOr, |b| b.op);
                let mut operands = node.children();
                let left = self.expr(&operands.next()?, loc)?;
                let right = self.expr(&operands.next()?, loc)?;
                Some(Expr::Binary(op, Box::new(left), Box::new(right)))
            }
            OperandImmediate => {
                self.error(
                    "E0003",
                    "`#` is only allowed in an instruction or a macro call",
                    Some(loc),
                );
                None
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
