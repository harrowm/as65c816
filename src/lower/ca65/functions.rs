//! ca65's pseudo-functions (`.ident`, `.sprintf`, `.xmatch`, `.blank`, ...) on token lists.

use super::tokens::*;
use super::*;

impl Lowerer<'_> {
    pub(super) fn ca_function(
        &mut self,
        name: &str,
        args: Vec<Vec<Tk>>,
    ) -> Result<Vec<Tk>, String> {
        let need = |n: usize| -> Result<(), String> {
            if args.len() == n {
                Ok(())
            } else {
                Err(expansion::arity_message(
                    &format!("`.{name}`"),
                    &n.to_string(),
                    args.len(),
                ))
            }
        };
        match name {
            "ident" => {
                need(1)?;
                let text = unquote(&args[0]).unwrap_or_else(|| render(trimmed(&args[0])));
                if text.is_empty() {
                    return Err("`.ident` needs a name".into());
                }
                Ok(vec![Tk::new(SyntaxKind::Ident, text)])
            }
            "string" => {
                need(1)?;
                if let Some(s) = unquote(&args[0]) {
                    return Ok(vec![string_token(&s)]);
                }
                let text: String = words(&args[0]).iter().map(|t| t.text.as_str()).collect();
                Ok(vec![string_token(&text)])
            }
            "concat" => {
                let mut text = String::new();
                for a in &args {
                    text.push_str(
                        &unquote(a).ok_or_else(|| "`.concat` needs strings".to_string())?,
                    );
                }
                Ok(vec![string_token(&text)])
            }
            "sprintf" => {
                let format = args
                    .first()
                    .and_then(|a| unquote(a))
                    .ok_or_else(|| "`.sprintf` needs a format string first".to_string())?;
                let mut values = Vec::new();
                for a in &args[1..] {
                    values.push(match unquote(a) {
                        Some(s) => Printf::Text(s),
                        None => Printf::Number(self.ca_number(a, ".sprintf")?),
                    });
                }
                Ok(vec![string_token(&format_printf(&format, &values)?)])
            }
            "strlen" => {
                need(1)?;
                let s = unquote(&args[0]).ok_or_else(|| "`.strlen` needs a string".to_string())?;
                Ok(number_tokens(s.chars().count() as i64))
            }
            "strat" => {
                need(2)?;
                let s = unquote(&args[0]).ok_or_else(|| "`.strat` needs a string".to_string())?;
                let at = usize::try_from(self.ca_number(&args[1], ".strat")?)
                    .map_err(|_| "`.strat` needs an index of 0 or more".to_string())?;
                let c = s
                    .chars()
                    .nth(at)
                    .ok_or_else(|| format!("`.strat`: the string has no character {at}"))?;
                Ok(number_tokens(i64::from(u32::from(c))))
            }
            "tcount" => {
                need(1)?;
                Ok(number_tokens(words(&args[0]).len() as i64))
            }
            "blank" => {
                need(1)?;
                Ok(truth(words(&args[0]).is_empty()))
            }
            "xmatch" | "match" => {
                need(2)?;
                let (a, b) = (words(&args[0]), words(&args[1]));
                let same = a.len() == b.len()
                    && a.iter().zip(&b).all(|(x, y)| {
                        if name == "xmatch" {
                            same_token(x, y)
                        } else {
                            x.kind == y.kind
                        }
                    });
                Ok(truth(same))
            }
            "defined" | "def" => {
                need(1)?;
                let text: String = words(&args[0])
                    .iter()
                    .map(|t| t.text.as_str())
                    .collect::<String>()
                    .trim_start_matches(':')
                    .to_string();
                Ok(truth(self.names.known.contains(&self.scoped(&text))))
            }
            "const" => {
                need(1)?;
                Ok(truth(self.ca_value(&render(&args[0])).is_some()))
            }
            "left" | "right" => {
                need(2)?;
                let n = usize::try_from(self.ca_number(&args[0], &format!(".{name}"))?)
                    .map_err(|_| format!("`.{name}` needs a count of 0 or more"))?;
                let count = words(&args[1]).len();
                let (from, len) = if name == "left" {
                    (0, n)
                } else {
                    (count.saturating_sub(n), n)
                };
                Ok(pick(&args[1], from, len))
            }
            "mid" => {
                need(3)?;
                let from = usize::try_from(self.ca_number(&args[0], ".mid")?)
                    .map_err(|_| "`.mid` needs a start of 0 or more".to_string())?;
                let len = usize::try_from(self.ca_number(&args[1], ".mid")?)
                    .map_err(|_| "`.mid` needs a count of 0 or more".to_string())?;
                Ok(pick(&args[2], from, len))
            }
            "lobyte" | "hibyte" | "bankbyte" => {
                need(1)?;
                let op = match name {
                    "lobyte" => "<",
                    "hibyte" => ">",
                    _ => "^",
                };
                let mut out = tokens(&format!("{op}("));
                out.extend(args[0].iter().cloned());
                out.push(Tk::new(SyntaxKind::RParen, ")"));
                Ok(out)
            }
            "loword" | "hiword" => {
                need(1)?;
                let mut out = tokens(if name == "loword" { "((" } else { "(((" });
                out.extend(args[0].iter().cloned());
                out.extend(tokens(if name == "loword" {
                    ") & $ffff)"
                } else {
                    ") >> 16) & $ffff)"
                }));
                Ok(out)
            }
            "max" | "min" => {
                need(2)?;
                // Whichever is larger (or smaller): a + (b - a) * (b > a), with each written out.
                let (a, b) = (render(&args[0]), render(&args[1]));
                let cmp = if name == "max" { ">" } else { "<" };
                Ok(tokens(&format!(
                    "(({a}) + ((({b}) - ({a})) * (({b}) {cmp} ({a}))))"
                )))
            }
            "sizeof" => {
                need(1)?;
                let text: String = words(&args[0]).iter().map(|t| t.text.as_str()).collect();
                let size = format!("{text}::size");
                if self.names.known.contains(&self.scoped(&size)) {
                    Ok(tokens(&size))
                } else {
                    Err(format!(
                        "`.sizeof`: `{text}` is not a struct (only structs have a size here)"
                    ))
                }
            }
            "bank" => {
                need(1)?;
                let mut out = tokens("^(");
                out.extend(args[0].iter().cloned());
                out.push(Tk::new(SyntaxKind::RParen, ")"));
                Ok(out)
            }
            // How many bytes an address takes: one for a value below $100, three above $FFFF, and
            // two otherwise (and for anything not known yet).
            "addrsize" => {
                need(1)?;
                let size = match self.ca_value(&render(&args[0])) {
                    Some(v) if (0..0x100).contains(&v) => 1,
                    Some(v) if v > 0xFFFF => 3,
                    _ => 2,
                };
                Ok(number_tokens(size))
            }
            "ismnemonic" | "ismnem" => {
                need(1)?;
                let text: String = words(&args[0]).iter().map(|t| t.text.as_str()).collect();
                Ok(truth(self.machine.arch.has_mnemonic(&text)))
            }
            "ref" | "referenced" => {
                need(1)?;
                let text: String = words(&args[0]).iter().map(|t| t.text.as_str()).collect();
                Ok(truth(self.was_referenced(&text)))
            }
            "definedmacro" => {
                need(1)?;
                let text: String = words(&args[0]).iter().map(|t| t.text.as_str()).collect();
                Ok(truth(self.macros.contains_key(&text.to_ascii_lowercase())))
            }
            _ => Err(format!("`.{name}` is not supported")),
        }
    }

    /// The value of a pseudo-variable.
    pub(super) fn ca_variable(&self, name: &str) -> i64 {
        match name {
            // What ca65 2.18 gives for these.
            "version" => 0x0320,
            "time" => std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0)),
            "asize" => self.machine.asize,
            "isize" => self.machine.isize,
            _ => match self.machine.cpu {
                CpuLevel::Nmos6502 => 0x02,
                CpuLevel::Cmos65C02 => 0x1a,
                _ => 0x3a,
            },
        }
    }
}
