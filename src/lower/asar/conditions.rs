//! asar's conditions (`if`, `elseif`, `while`): terms joined by `&&` or `||`, each a number or a
//! comparison of two. The rules are asar's own, checked against it:
//!
//! - `&&` and `||` have one rank and stop at the first term that decides the answer, so
//!   `0 && 0 || 1` is false and `1 || 0 && 0` is true (it is not C's order);
//! - going on past a term with the other operator (`1==1 && 1==0 || 1==1`) is an error;
//! - a comparison is three words, `a == b` (`=`, `!=`, `<`, `>`, `<=` and `>=` as well), and
//!   cannot be chained: `2 > 1 == 1` is an error.

use super::*;

/// A value being compared: asar works in floating point, but whole numbers stay whole.
#[derive(Clone, Copy)]
enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    fn compare(self, other: Num) -> Option<std::cmp::Ordering> {
        match (self, other) {
            (Num::Int(a), Num::Int(b)) => Some(a.cmp(&b)),
            (a, b) => a.float().partial_cmp(&b.float()),
        }
    }
    fn float(self) -> f64 {
        match self {
            Num::Int(v) => v as f64,
            Num::Float(v) => v,
        }
    }
}

const COMPARISONS: [&str; 7] = ["==", "=", "!=", "<=", ">=", "<", ">"];

/// The words of a condition: cut at spaces, except inside quotes and brackets.
fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut current, mut depth, mut quote) = (String::new(), 0i32, false);
    for c in text.chars() {
        match c {
            '"' => quote = !quote,
            '(' | '[' if !quote => depth += 1,
            ')' | ']' if !quote => depth -= 1,
            c if c.is_whitespace() && !quote && depth <= 0 => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
                continue;
            }
            _ => {}
        }
        current.push(c);
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

impl Lowerer<'_> {
    /// Is the condition true? One that cannot be worked out is false, and an error is reported
    /// for one that is not well formed.
    pub(in crate::lower) fn asar_condition(
        &mut self,
        ctx_id: FileId,
        line: usize,
        text: &str,
    ) -> bool {
        let loc = self.line_loc(ctx_id, line);
        let words = words(text);
        // Cut into terms at `&&` and `||`.
        let mut terms: Vec<Vec<String>> = vec![Vec::new()];
        let mut joins: Vec<&str> = Vec::new();
        for word in &words {
            if word == "&&" || word == "||" {
                joins.push(if word == "&&" { "&&" } else { "||" });
                terms.push(Vec::new());
            } else if let Some(last) = terms.last_mut() {
                last.push(word.clone());
            }
        }
        if terms.iter().any(Vec::is_empty) {
            self.error("E0003", "broken condition".to_string(), Some(loc));
            return false;
        }
        let mut truth = false;
        for (i, term) in terms.iter().enumerate() {
            if i > 0 {
                let join = joins[i - 1];
                if join != joins[0] {
                    self.error("E0003", "invalid condition".to_string(), Some(loc));
                    return false;
                }
                // The answer is known: `false &&` and `true ||` end it.
                if (join == "&&" && !truth) || (join == "||" && truth) {
                    return truth;
                }
            }
            truth = self.asar_term(ctx_id, line, term, loc);
        }
        truth
    }

    /// One term: a number (true if not 0), or `a op b`.
    fn asar_term(&mut self, ctx_id: FileId, line: usize, term: &[String], loc: Loc) -> bool {
        let at: Vec<usize> = (0..term.len())
            .filter(|&i| COMPARISONS.contains(&term[i].as_str()))
            .collect();
        match at.as_slice() {
            [] => self.asar_truth(ctx_id, line, &term.join(" ")),
            [i] if *i > 0 && *i + 1 < term.len() => {
                let (left, right) = (term[..*i].join(" "), term[*i + 1..].join(" "));
                let (Some(a), Some(b)) = (
                    self.asar_number(ctx_id, line, &left),
                    self.asar_number(ctx_id, line, &right),
                ) else {
                    return false;
                };
                use std::cmp::Ordering::*;
                let order = a.compare(b);
                match term[*i].as_str() {
                    "==" | "=" => order == Some(Equal),
                    "!=" => order != Some(Equal),
                    "<" => order == Some(Less),
                    ">" => order == Some(Greater),
                    "<=" => matches!(order, Some(Less | Equal)),
                    _ => matches!(order, Some(Greater | Equal)),
                }
            }
            _ => {
                self.error("E0003", "broken condition".to_string(), Some(loc));
                false
            }
        }
    }

    /// The value of one side of a comparison: with `math round` off a fraction is kept.
    fn asar_number(&mut self, ctx_id: FileId, line: usize, text: &str) -> Option<Num> {
        let (node, loc) = self.asar_parse(ctx_id, line, text)?;
        if !self.rules.native_float_math
            && !self.math_mode().truncate
            && has_decimal_point(text)
            && let Some(f) = self.float_math(&node)
        {
            return Some(Num::Float(f));
        }
        let expr = self.expr(&node, loc)?;
        self.known_value(&expr, loc).map(Num::Int)
    }
}
