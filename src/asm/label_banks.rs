//! Labels whose value is an address in the slot, with the bank kept beside it (WLA-DX).
//!
//! In that model `label - $8000` and `label >> 3` work on the 16-bit address alone, `:label` is the
//! bank, and a 24-bit field that holds an address gets the bank added on. So a label is defined
//! as four symbols: its address, and (under names no program can write) its bank and the slot it
//! is in, which is what carries `:(label + $8000)` into the next bank.

use std::collections::HashMap;

use crate::expr::{BinOp, Expr, UnOp};

fn key(kind: &str, name: &str) -> String {
    format!("\u{4}{kind}:{name}")
}

/// Define the extra symbols for a label at `pc` (a full address) in a slot of `slot` (start, size).
pub(super) fn define(
    symbols: &mut HashMap<String, i64>,
    name: &str,
    pc: i64,
    slot: (i64, i64),
    base: i64,
) {
    symbols.insert(key("bank", name), pc >> 16);
    symbols.insert(key("base", name), base);
    symbols.insert(key("slot", name), slot.0);
    symbols.insert(key("size", name), slot.1.max(1));
}

/// Give `name` (a constant defined from an expression) the bank of the first label in `expr`:
/// `.DEFINE X label+1` is still an address in that label's bank.
pub(super) fn inherit(symbols: &mut HashMap<String, i64>, name: &str, expr: &Expr) {
    let mut names = Vec::new();
    expr.names(&mut names);
    let Some(from) = names
        .into_iter()
        .find(|n| symbols.contains_key(&key("bank", n)))
    else {
        return;
    };
    for kind in ["bank", "base", "slot", "size"] {
        let value = symbols[&key(kind, from)];
        symbols.insert(key(kind, name), value);
    }
}

/// The bank of the first name in `expr` that is an address, as a number to add to a 24-bit field.
pub(super) fn bank_to_add(symbols: &HashMap<String, i64>, expr: &Expr) -> i64 {
    let mut names = Vec::new();
    expr.names(&mut names);
    names
        .into_iter()
        .find_map(|n| symbols.get(&key("bank", n)))
        .map_or(0, |bank| bank << 16)
}

/// `:expr`, written out so that the plain evaluator can do it: the bank of the first address in
/// `expr`, plus one for each slot's worth the expression goes past that address's slot start.
/// Without an address in it, `:expr` is the third byte of the number.
pub(super) fn rewrite(
    expr: &Expr,
    symbols: &HashMap<String, i64>,
    here: (i64, (i64, i64)),
) -> Expr {
    let again = |e: &Expr| Box::new(rewrite(e, symbols, here));
    match expr {
        Expr::Unary(UnOp::Bank, inner) => {
            let mut names = Vec::new();
            inner.names(&mut names);
            let first = names
                .into_iter()
                .find(|n| symbols.contains_key(&key("bank", n)));
            let inner = again(inner);
            match first {
                Some(n) => {
                    let name = |kind| Box::new(Expr::Name(key(kind, n)));
                    let past = Expr::Binary(BinOp::Sub, inner, name("slot"));
                    Expr::Binary(
                        BinOp::Add,
                        name("bank"),
                        Box::new(Expr::Binary(BinOp::Div, Box::new(past), name("size"))),
                    )
                }
                // `:*` is the bank the program counter is in.
                None if inner.uses_pc() => {
                    let num = |value| {
                        Box::new(Expr::Num {
                            value,
                            digits: None,
                        })
                    };
                    let (pc, (start, size)) = here;
                    let past = Expr::Binary(BinOp::Sub, inner, num(start));
                    Expr::Binary(
                        BinOp::Add,
                        num(pc >> 16),
                        Box::new(Expr::Binary(BinOp::Div, Box::new(past), num(size.max(1)))),
                    )
                }
                None => Expr::Unary(UnOp::Bank, inner),
            }
        }
        // `base(label)`: the `.BASE` that was in force where the label is.
        Expr::Func(name, args) if name == "wla_base" && args.len() == 1 => {
            let mut names = Vec::new();
            args[0].names(&mut names);
            match names
                .into_iter()
                .find(|n| symbols.contains_key(&key("base", n)))
            {
                Some(n) => Expr::Name(key("base", n)),
                None => expr.clone(),
            }
        }
        Expr::Unary(op, e) => Expr::Unary(*op, again(e)),
        Expr::Binary(op, a, b) => Expr::Binary(*op, again(a), again(b)),
        Expr::Func(name, args) => Expr::Func(
            name.clone(),
            args.iter().map(|a| rewrite(a, symbols, here)).collect(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::Env;

    fn num(value: i64) -> Box<Expr> {
        Box::new(Expr::Num {
            value,
            digits: None,
        })
    }
    fn name(n: &str) -> Box<Expr> {
        Box::new(Expr::Name(n.to_string()))
    }
    fn eval(expr: &Expr, symbols: &HashMap<String, i64>) -> i64 {
        let env = Env {
            symbols,
            pc: 0,
            lenient: false,
            funcs: None,
        };
        expr.eval(&env, &mut false).unwrap()
    }

    /// `t` at $8010 in bank $22 (slot at $8000, $8000 long); `ram` at 0 in bank $9E (slot at 0).
    fn world() -> HashMap<String, i64> {
        let mut s = HashMap::new();
        s.insert("t".to_string(), 0x8010);
        define(&mut s, "t", 0x22_8010, (0x8000, 0x8000), 0);
        s.insert("ram".to_string(), 0);
        define(&mut s, "ram", 0x9E_0000, (0, 0x8000), 0);
        s
    }

    #[test]
    fn the_bank_of_a_label_is_its_bank_and_goes_up_by_a_slot_at_a_time() {
        let s = world();
        let bank = |e: Expr| {
            eval(
                &rewrite(&Expr::Unary(UnOp::Bank, Box::new(e)), &s, (0, (0, 1))),
                &s,
            )
        };
        assert_eq!(bank(*name("t")), 0x22);
        assert_eq!(bank(Expr::Binary(BinOp::Add, name("t"), num(0x8000))), 0x23);
        assert_eq!(
            bank(Expr::Binary(BinOp::Add, name("t"), num(0x18000))),
            0x25
        );
        assert_eq!(
            bank(Expr::Binary(BinOp::Add, name("ram"), num(0x8000))),
            0x9F
        );
    }

    #[test]
    fn the_bank_of_a_plain_number_is_its_third_byte() {
        let s = world();
        let e = Expr::Unary(UnOp::Bank, num(0x11_2233));
        assert_eq!(eval(&rewrite(&e, &s, (0, (0, 1))), &s), 0x11);
    }

    #[test]
    fn the_bank_of_the_program_counter_is_the_bank_it_is_in() {
        let s = world();
        let e = Expr::Unary(UnOp::Bank, Box::new(Expr::Pc));
        let rewritten = rewrite(&e, &s, (0xC0_8123, (0x8000, 0x8000)));
        // The evaluator sees the 16-bit counter.
        let env = Env {
            symbols: &s,
            pc: 0x8123,
            lenient: false,
            funcs: None,
        };
        assert_eq!(rewritten.eval(&env, &mut false).unwrap(), 0xC0);
    }

    #[test]
    fn a_constant_made_from_a_label_has_that_labels_bank() {
        let mut s = world();
        let e = Expr::Binary(BinOp::Add, name("t"), num(1));
        inherit(&mut s, "k", &e);
        assert_eq!(bank_to_add(&s, &Expr::Name("k".into())), 0x22 << 16);
        inherit(
            &mut s,
            "plain",
            &Expr::Num {
                value: 1,
                digits: None,
            },
        );
        assert_eq!(bank_to_add(&s, &Expr::Name("plain".into())), 0);
    }
}
