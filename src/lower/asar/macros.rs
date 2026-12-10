//! asar's macros (`macro`, `%name(...)`, `<arg>`, `...`) and user functions.

use super::*;

/// The `?labels` of one run of a macro: names of its own, and `?-` / `?+` that look back and
/// forward only within it.
pub(super) struct MacroLabels {
    id: usize,
    last: String,
    minus: usize,
    plus: usize,
}

impl MacroLabels {
    pub(super) fn new(id: usize) -> Self {
        MacroLabels {
            id,
            last: String::new(),
            minus: 0,
            plus: 0,
        }
    }

    /// The statement with each `?name` made unique to this run.
    pub(super) fn rewrite(&mut self, stmt: &str) -> String {
        if !stmt.contains('?') || stmt.trim_start().starts_with("global") {
            return stmt.to_string();
        }
        let chars: Vec<char> = stmt.chars().collect();
        let mut out = String::new();
        let mut quote = false;
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '"' {
                quote = !quote;
            }
            let before_ok = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
            if c == '?' && !quote && before_ok && i + 1 < chars.len() {
                let next = chars[i + 1];
                let defines = |from: usize| chars.get(from) == Some(&':');
                if next == '-' || next == '+' {
                    let run = chars[i + 1..].iter().take_while(|x| **x == next).count();
                    let defining = defines(i + 1 + run);
                    let counter = if next == '-' {
                        &mut self.minus
                    } else {
                        &mut self.plus
                    };
                    // A label is made by `?-:`; `?-` looks at the last of them, and `?+` the next.
                    let n = if defining || next == '+' {
                        if defining {
                            *counter += 1;
                        }
                        *counter + usize::from(!defining)
                    } else {
                        (*counter + 1).saturating_sub(run)
                    };
                    let kind = if next == '-' { 'm' } else { 'p' };
                    let name = format!("__m{}_{kind}{n}", self.id);
                    if defining {
                        out.push('#');
                    }
                    out.push_str(&name);
                    i += 1 + run;
                    continue;
                }
                if next.is_alphabetic() || next == '_' || next == '.' {
                    let mut j = i + 1;
                    let sub = next == '.';
                    if sub {
                        j += 1;
                    }
                    let start = j;
                    while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                        j += 1;
                    }
                    let word: String = chars[start..j].iter().collect();
                    let full = if sub {
                        format!("{}_{word}", self.last)
                    } else {
                        word.clone()
                    };
                    let name = format!("__m{}_{full}", self.id);
                    let defining = chars.get(j) == Some(&':');
                    if defining {
                        out.push('#');
                        if !sub {
                            self.last = word;
                        }
                    }
                    out.push_str(&name);
                    i = j;
                    continue;
                }
            }
            out.push(c);
            i += 1;
        }
        out
    }
}

impl Lowerer<'_> {
    /// `macro name(a, b)`
    pub(super) fn asar_define_macro(
        &mut self,
        ctx: &mut Ctx,
        head: &str,
        body: &[Line],
        line: usize,
        current: &str,
    ) {
        let loc = self.line_loc(ctx.id, line);
        let (name, params) = match head.split_once('(') {
            Some((name, rest)) => (name.trim(), rest.trim_end().trim_end_matches(')')),
            None => (head.trim(), ""),
        };
        if name.is_empty() {
            self.error("E0003", "a `macro` needs a name", Some(loc));
            return;
        }
        let mut params: Vec<String> = Self::split_args(params)
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect();
        let variadic = params.last().is_some_and(|p| p == "...");
        if variadic {
            params.pop();
        }
        self.asar.macros.insert(
            name.to_ascii_lowercase(),
            AsarMacro {
                variadic,
                file: current.to_string(),
                params,
                body: body.iter().map(|(_, s)| s.clone()).collect(),
            },
        );
    }

    /// `function name(a, b) = expression`
    pub(super) fn asar_function(&mut self, rest: &str, loc: Loc) {
        let Some((head, body)) = rest.split_once('=') else {
            self.error(
                "E0003",
                "a `function` looks like `function f(a, b) = a + b`",
                Some(loc),
            );
            return;
        };
        let Some((name, params)) = head.split_once('(') else {
            self.error(
                "E0003",
                "a `function` needs parentheses after its name",
                Some(loc),
            );
            return;
        };
        let params: Vec<String> = Self::split_args(params.trim_end().trim_end_matches(')'))
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect();
        self.asar.functions.insert(
            name.trim().to_ascii_lowercase(),
            (params, body.trim().to_string()),
        );
    }

    /// `%name(args)`
    pub(super) fn asar_call(
        &mut self,
        ctx: &mut Ctx,
        call: &str,
        line: usize,
        current: &str,
        depth: usize,
    ) {
        self.flush(ctx, current); // an included file may define it
        let loc = self.line_loc(ctx.id, line);
        let (name, args) = match call.split_once('(') {
            Some((name, rest)) => (name.trim(), rest.trim_end().trim_end_matches(')')),
            None => (call.trim(), ""),
        };
        let Some(def) = self.asar.macros.get(&name.to_ascii_lowercase()).cloned() else {
            self.error("E0002", format!("unknown macro `{name}`"), Some(loc));
            return;
        };
        let mut args: Vec<String> = Self::split_args(args)
            .into_iter()
            .map(|a| {
                if a.len() >= 2 && a.starts_with('"') && a.ends_with('"') {
                    a[1..a.len() - 1].replace("\"\"", "\"")
                } else {
                    a
                }
            })
            .collect();
        if args.len() == 1 && args[0].is_empty() {
            args.clear();
        }
        let fixed = def.params.len();
        if args.len() < fixed || (args.len() > fixed && !def.variadic) {
            self.error(
                "E0003",
                super::super::expansion::arity_message(
                    &format!("macro `{name}`"),
                    &format!("{}{fixed}", if def.variadic { "at least " } else { "" }),
                    args.len(),
                ),
                Some(loc),
            );
            return;
        }
        self.flush(ctx, current);
        let rest: Vec<String> = args.split_off(fixed);
        let mut body: Vec<Line> = Vec::new();
        self.asar.macro_calls += 1;
        let mut labels = MacroLabels::new(self.asar.macro_calls);
        let saved_sublabels = self.asar.sublabels.clone();
        for stmt in &def.body {
            let stmt = labels.rewrite(stmt);
            let text = self.macro_text(&stmt, &def.params, &args, &rest);
            body.extend(statements_of(&text).into_iter().map(|s| (line, s)));
        }
        self.asar.macro_rest.push(rest);
        let file = def.file.clone();
        if file != current {
            // Its file names are relative to its own file.
            self.flush(ctx, current);
            self.exec(ctx, &body, &file, depth + 1);
            self.flush(ctx, &file);
        } else {
            self.exec(ctx, &body, &file, depth + 1);
        }
        self.flush(ctx, &file); // its labels are made before the `.sub` context is put back
        self.asar.macro_rest.pop();
        self.asar.sublabels = saved_sublabels;
    }

    /// `<...[n]>` and `<!define>` in a macro's line, when the line is run (the defines and the
    /// index may change while the macro does).
    pub(super) fn resolve_varargs(
        &mut self,
        ctx: &mut Ctx,
        text: &str,
        line: usize,
        current: &str,
    ) -> Option<String> {
        if !text.contains('<') || self.asar.macro_rest.is_empty() {
            return None;
        }
        let mut out = String::new();
        let mut at = 0;
        let mut changed = false;
        while let Some(open) = text[at..].find("<...[").map(|i| i + at) {
            let Some(close) = text[open..].find("]>").map(|i| i + open) else {
                break;
            };
            self.flush(ctx, current);
            let index = self.expand_defines(&text[open + 5..close], 0);
            let value = self
                .asar_eval(ctx.id, line, &index)
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| self.asar.macro_rest.last().and_then(|r| r.get(i).cloned()));
            out.push_str(&text[at..open]);
            match value {
                Some(v) => {
                    out.push_str(&v);
                    changed = true;
                }
                None => out.push_str(&text[open..close + 2]),
            }
            at = close + 2;
        }
        out.push_str(&text[at..]);
        // The old spelling of a define in a macro: `<!name>`.
        let mut result = String::new();
        let mut rest = out.as_str();
        while let Some(open) = rest.find("<!") {
            let Some(close) = rest[open..].find('>').map(|i| i + open) else {
                break;
            };
            result.push_str(&rest[..open]);
            let index = self.expand_defines(&rest[open + 1..close], 0);
            self.flush(ctx, current);
            let value = self
                .asar_eval(ctx.id, line, &index)
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| self.asar.macro_rest.last().and_then(|r| r.get(i).cloned()));
            result.push_str(&value.unwrap_or(index));
            rest = &rest[close + 1..];
            changed = true;
        }
        result.push_str(rest);
        changed.then_some(result)
    }

    /// A macro's line with the arguments in: `<name>`, `<...>`, `<...[n]>`, and `sizeof(...)`.
    pub(super) fn macro_text(
        &mut self,
        stmt: &str,
        params: &[String],
        args: &[String],
        rest: &[String],
    ) -> String {
        let text = stmt.replace("sizeof(...)", &rest.len().to_string());
        let mut out = String::new();
        let mut at = 0;
        while let Some(open) = text[at..].find('<').map(|i| i + at) {
            out.push_str(&text[at..open]);
            let Some(close) = text[open..].find('>').map(|i| i + open) else {
                at = open;
                break;
            };
            let inner = text[open + 1..close].trim();
            let value = if let Some(p) = params.iter().position(|p| p == inner) {
                Some(args[p].clone())
            } else if inner == "..." {
                Some(rest.join(","))
            } else {
                None
            };
            match value {
                Some(v) => {
                    out.push_str(&v);
                    at = close + 1;
                }
                None => {
                    out.push('<');
                    at = open + 1;
                }
            }
        }
        out.push_str(&text[at..]);
        out
    }

    /// A user function's value: its text with the arguments in place of the parameters.
    pub(in crate::lower) fn asar_function_text(
        &self,
        name: &str,
        args: &[String],
    ) -> Option<String> {
        let (params, body) = self.asar.functions.get(name)?;
        if params.len() != args.len() {
            return None;
        }
        Some(super::expansion::substitute_words(body, |word| {
            let i = params.iter().position(|p| p == word)?;
            // (A string goes in as it is; anything else in parentheses, so that it binds as one.)
            Some(if args[i].trim_start().starts_with('"') {
                args[i].clone()
            } else {
                format!("({})", args[i])
            })
        }))
    }
}
