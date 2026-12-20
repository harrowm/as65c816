//! The directives: what each `.directive` of the language lowers to.

use super::*;

impl Lowerer<'_> {
    pub(super) fn directive(&mut self, node: &SyntaxNode, loc: Loc, current: &str) -> Option<Item> {
        let name = first_significant(node)?;
        let name = canonical_directive(name.text());
        let args: Vec<SyntaxNode> = node.children().collect();
        if let Some(group) = crate::dialects::directive_group(&name)
            && !self.cache.dialect.directive_groups().contains(&group)
            && !(group == crate::dialects::DirectiveGroup::Rom && self.cache.rom_directives)
        {
            self.error(
                "E0002",
                format!(
                    "`{name}` is a {} directive, which this syntax does not read{}",
                    group.describe(),
                    if group == crate::dialects::DirectiveGroup::Rom {
                        " (`--rom-directives` allows it)"
                    } else {
                        ""
                    }
                ),
                Some(loc),
            );
            return None;
        }
        if let Some(known) = self.rules.directives
            && !known.contains(&name.as_str())
        {
            self.error(
                "E0002",
                format!("unknown directive `{name}` (this language does not have it)"),
                Some(loc),
            );
            return None;
        }
        if name == ".define" {
            self.define(node, loc);
            return None;
        }
        if name == ".arch" {
            let text = node.text().to_string();
            let wanted = text.trim_start().get(5..).unwrap_or("").trim();
            match Arch::parse(wanted) {
                Some(arch) => self.set_arch(arch),
                None => self.error(
                    "E0003",
                    format!("`.arch {wanted}`: the CPUs are 65816, spc700 and superfx"),
                    Some(loc),
                ),
            }
            return None;
        }
        // One file is one program, so there is nothing to link: these only say what other files
        // may see (`.export name: far`), and are accepted.
        if matches!(
            name.as_str(),
            ".export" | ".exportzp" | ".import" | ".importzp" | ".global" | ".globalzp"
        ) {
            return self.link_directive(node, &name, loc);
        }
        // How many arguments each directive takes.
        let (min, max) = match name.as_str() {
            ".org" | ".include" | ".segment" | ".error" | ".base" | ".pad" | ".fill" => (1, 1),
            ".namespace" | ".pushns" | ".pullns" | ".freespace" | ".freecode" | ".freedata" => {
                (0, usize::MAX)
            }
            ".scope" | ".proc" => (0, 1),
            ".endscope" | ".endproc" => (0, 0),
            ".prot" => (1, usize::MAX),
            ".freespacebyte" => (1, 1),
            ".autoclean" | ".autoclean_jml" | ".autoclean_jsl" | ".autoclean_dl" => (1, 1),
            ".fillbyte" | ".fillword" | ".filllong" | ".filldword" | ".padbyte" | ".padword"
            | ".padlong" | ".paddword" => (1, 1),
            ".assert" => (1, usize::MAX),
            ".assume" => (1, 2),
            ".test" => (1, 2),
            ".endtest" => (0, 0),
            ".require" => (1, 1),
            ".expect" => (2, 3),
            ".pushpc" | ".pullpc" | ".warnings" | ".check" | ".asar" | ".optimize" | ".warn"
            | ".print" | ".pushbase" | ".pullbase" => (0, usize::MAX),
            ".a8" | ".a16" | ".i8" | ".i16" | ".p02" | ".pc02" | ".p816" | ".reloc"
            | ".zeropage" | ".code" | ".data" | ".rodata" | ".bss" => (0, 0),
            ".setcpu" | ".skip" => (1, 1),
            ".asciiz" | ".dbyt" | ".lobytes" | ".hibytes" | ".bankbytes" => (1, usize::MAX),
            ".pushcpu" | ".popcpu" | ".pushseg" | ".popseg" | ".psc02" | ".p02x" | ".p4510"
            | ".p45gs02" | ".p6280" | ".pce02" | ".pdtv" | ".pm740" | ".psweet16" | ".pwc02" => {
                (0, 0)
            }
            ".case" => (1, 1),
            ".tag" => (1, 1),
            ".macpack" => (1, 1),
            ".end" => (0, 0),
            ".charmap" => (2, 2),
            ".pushcharmap" | ".popcharmap" => (0, 0),
            ".delmacro" => (1, 1),
            ".out" | ".warning" | ".fatal" => (1, 1),
            // Listing and linker details that change no byte of the output here.
            ".list" | ".listbytes" | ".pagelen" | ".pagelength" | ".debuginfo" | ".autoimport"
            | ".fileopt" | ".fopt" | ".forceimport" | ".localchar" | ".condes" | ".constructor"
            | ".destructor" | ".interruptor" | ".referto" | ".refto" => (0, usize::MAX),
            ".smart" => (0, 1),
            ".ds" | ".space" | ".res" | ".align" => (1, 2),
            ".incbin" => (1, 3),
            ".db" | ".byte" | ".dw" | ".word" | ".dl" | ".long" | ".dd" | ".faraddr" => {
                (1, usize::MAX)
            }
            // asar's memory map directives: they say how addresses map to the ROM file, which is
            // the business of whoever reads the image.
            ".lorom" | ".hirom" | ".exlorom" | ".exhirom" | ".sfxrom" | ".norom" | ".fastrom"
            | ".fullsa1rom" => (0, 0),
            ".sa1rom" => (0, 4),
            _ if self.macros.contains_key(&name[1..]) => {
                let args = args
                    .iter()
                    .map(|a| a.text().to_string().trim().to_string())
                    .collect();
                self.invoke(&name[1..], args, loc);
                return None;
            }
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
                expansion::arity_message(&format!("`{name}`"), &wanted, args.len()),
                Some(loc),
            );
            return None;
        }
        match name.as_str() {
            ".org" => Some(Item::Org(self.expr(&args[0], loc)?)),
            ".base"
                if args[0]
                    .text()
                    .to_string()
                    .trim()
                    .eq_ignore_ascii_case("off") =>
            {
                Some(Item::Rom(RomItem::BaseOff))
            }
            ".base" => Some(Item::Rom(RomItem::Base(self.expr(&args[0], loc)?))),
            ".freespace" | ".freecode" | ".freedata" => {
                let words: Vec<String> = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .filter(|t| {
                        !t.kind().is_trivia()
                            && t.kind() != SyntaxKind::Newline
                            && t.kind() != SyntaxKind::Comma
                    })
                    .skip(1)
                    .map(|t| t.text().to_ascii_lowercase())
                    .collect();
                let has = |w: &str| words.iter().any(|x| x == w);
                Some(Item::Rom(RomItem::FreeSpace {
                    code: name == ".freecode" || has("ram"),
                    align: has("align"),
                    banks: true,
                }))
            }
            ".freespacebyte" => {
                let value = self.expr(&args[0], loc)?;
                let value = self.known_value(&value, loc)?;
                Some(Item::Rom(RomItem::FreeSpaceByte(value as u8)))
            }
            ".prot" => {
                let labels: Option<Vec<Expr>> = args.iter().map(|a| self.expr(a, loc)).collect();
                Some(Item::Rom(RomItem::Prot(labels?)))
            }
            ".autoclean_jml" => Some(Item::Rom(RomItem::AutoClean(
                Some(0x5C),
                self.expr(&args[0], loc)?,
            ))),
            ".autoclean_jsl" => Some(Item::Rom(RomItem::AutoClean(
                Some(0x22),
                self.expr(&args[0], loc)?,
            ))),
            ".autoclean_dl" => Some(Item::Rom(RomItem::AutoClean(
                None,
                self.expr(&args[0], loc)?,
            ))),
            ".autoclean" => Some(Item::Rom(RomItem::FreeAt(self.expr(&args[0], loc)?))),
            ".pushpc" => Some(Item::Rom(RomItem::PushPc)),
            ".pullpc" => Some(Item::Rom(RomItem::PullPc)),
            ".pushbase" => Some(Item::Rom(RomItem::PushBase)),
            ".pullbase" => Some(Item::Rom(RomItem::PullBase)),
            ".warnings" | ".check" | ".asar" | ".optimize" => None,
            // The same message as asar's `print` and `warn`: strings, `hex(x)`, `dec(x)`, `pc`.
            ".warn" | ".print" => {
                let text: Vec<String> = args.iter().map(|a| a.text().to_string()).collect();
                let pieces = self.message_pieces(&text.join(","), loc)?;
                Some(Item::Message {
                    warn: name == ".warn",
                    pieces,
                })
            }
            ".scope" | ".proc" => {
                let given = args
                    .first()
                    .map(|a| a.text().to_string().trim().to_string());
                if name == ".proc" && given.is_none() {
                    self.error("E0003", "a `.proc` needs a name", Some(loc));
                }
                let label = given.as_ref().map(|g| {
                    let qualified = self.in_scope(g);
                    self.names.known.insert(qualified.clone());
                    qualified
                });
                let part = given.unwrap_or_else(|| {
                    self.scopes.anon_scopes += 1;
                    format!("__scope{}", self.scopes.anon_scopes)
                });
                self.scopes.scope_path.push(part);
                self.scopes.scope_opened.push(loc);
                if name == ".proc" {
                    if let Some(label) = &label {
                        self.scopes.scope = label.clone(); // `@local` names belong to it
                    }
                    return label.map(Item::Label);
                }
                None
            }
            ".endscope" | ".endproc" => {
                self.scopes.scope_opened.pop();
                if self.scopes.scope_path.pop().is_none() {
                    self.error(
                        "E0003",
                        format!("`{name}` without a `{}`", name.replace("end", "")),
                        Some(loc),
                    );
                }
                None
            }
            ".pushns" | ".pullns" | ".namespace" | ".fillbyte" | ".fillword" | ".filllong"
            | ".filldword" | ".padbyte" | ".padword" | ".padlong" | ".paddword" | ".fill"
            | ".pad" | ".sa1rom" | ".lorom" | ".hirom" | ".exlorom" | ".exhirom" | ".sfxrom"
            | ".norom" | ".fullsa1rom" => self.rom_directive(&name, node, &args, loc),
            ".assert" => {
                let cond = self.expr(&args[0], loc)?;
                // ca65: `.assert cond, action[, "message"]`; asar: `assert cond[, "message"]`.
                let mut rest = &args[1..];
                let mut warning = false;
                if let Some(action) = rest.first().filter(|a| a.kind() == SyntaxKind::NameRef) {
                    let word = action.text().to_string().trim().to_ascii_lowercase();
                    warning = matches!(word.as_str(), "warning" | "ldwarning");
                    if !matches!(word.as_str(), "warning" | "ldwarning" | "error" | "lderror") {
                        self.error(
                            "E0003",
                            format!("`{word}` is not an `.assert` action (use warning or error)"),
                            Some(loc),
                        );
                        return None;
                    }
                    rest = &rest[1..];
                }
                let message = match rest.first() {
                    Some(n) if n.kind() == SyntaxKind::StringLit => self.string(n)?,
                    _ => String::new(),
                };
                Some(Item::Assert(cond, message, warning))
            }
            ".assume" => {
                let word = args[0].text().to_string().trim().to_ascii_lowercase();
                match (word.as_str(), args.len()) {
                    ("off", 1) => Some(Item::Assume(word, None)),
                    ("dp" | "dbr", 2) => {
                        let value = self.expr(&args[1], loc)?;
                        Some(Item::Assume(word, Some(value)))
                    }
                    _ => {
                        self.error(
                            "E0003",
                            "`.assume` is `.assume dp, address`, `.assume dbr, bank` or `.assume off`",
                            Some(loc),
                        );
                        None
                    }
                }
            }
            ".test" => {
                let title = self.string(&args[0])?;
                let wide = match args
                    .get(1)
                    .map(|a| a.text().to_string().trim().to_ascii_lowercase())
                {
                    None => false,
                    Some(word) if word == "wide" => true,
                    Some(_) => {
                        self.error(
                            "E0003",
                            "`.test` is `.test \"name\"`, or `.test \"name\", wide` to start with 16-bit A, X and Y",
                            Some(loc),
                        );
                        return None;
                    }
                };
                Some(Item::TestStart(title, wide))
            }
            ".endtest" => Some(Item::TestEnd),
            ".require" => match args[0]
                .text()
                .to_string()
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "wide" => Some(Item::Require(true)),
                "any" => Some(Item::Require(false)),
                _ => {
                    self.error(
                        "E0003",
                        "`.require` is `.require wide` (16-bit registers only, from here) or `.require any` (no limit)",
                        Some(loc),
                    );
                    None
                }
            },
            ".expect" => {
                let word = args[0].text().to_string().trim().to_ascii_lowercase();
                let regs = [
                    "a", "x", "y", "s", "d", "p", "dbr", "pbr", "pc", "carry", "zero",
                ];
                if matches!(word.as_str(), "mem" | "mem16") && args.len() == 3 {
                    let at = self.expr(&args[1], loc)?;
                    let value = self.expr(&args[2], loc)?;
                    return Some(Item::Expect(word, Some(at), value));
                }
                if !regs.contains(&word.as_str()) || args.len() != 2 {
                    self.error(
                        "E0003",
                        "`.expect` is `.expect REG, value` (a, x, y, s, d, p, dbr, pbr, pc, carry, zero) or `.expect mem, address, value`",
                        Some(loc),
                    );
                    return None;
                }
                let value = self.expr(&args[1], loc)?;
                Some(Item::Expect(word, None, value))
            }
            ".reloc" => None,
            ".a8" | ".a16" | ".i8" | ".i16" => {
                match name.as_str() {
                    ".a8" => self.machine.asize = 8,
                    ".a16" => self.machine.asize = 16,
                    ".i8" => self.machine.isize = 8,
                    _ => self.machine.isize = 16,
                }
                Some(Item::Width(match name.as_str() {
                    ".a8" => WidthChange::A8,
                    ".a16" => WidthChange::A16,
                    ".i8" => WidthChange::I8,
                    _ => WidthChange::I16,
                }))
            }
            ".p02" => Some(Item::Cpu(CpuLevel::Nmos6502)),
            ".pc02" => Some(Item::Cpu(CpuLevel::Cmos65C02)),
            ".p816" => Some(Item::Cpu(CpuLevel::W65C816)),
            ".zeropage" | ".code" | ".data" | ".rodata" | ".bss" => {
                Some(Item::Segment(name[1..].to_ascii_uppercase()))
            }
            // ca65's `.setcpu "65816"` is `.p816`, `.p02` or `.pc02` by another name.
            ".setcpu" => {
                let cpu = self.string_arg(&args[0], loc, "a CPU name in quotes")?;
                // `.setcpu "none"`: no instructions, so that macros may take their names.
                self.machine.no_cpu = cpu.eq_ignore_ascii_case("none");
                if self.machine.no_cpu {
                    return None;
                }
                let level = match cpu.to_ascii_lowercase().as_str() {
                    "6502" => CpuLevel::Nmos6502,
                    "65c02" | "65sc02" => CpuLevel::Cmos65C02,
                    "65816" | "65c816" => CpuLevel::W65C816,
                    other => {
                        self.error(
                            "E0003",
                            format!(
                                "`{other}` is not a CPU this assembler has (6502, 65C02, 65816)"
                            ),
                            Some(loc),
                        );
                        return None;
                    }
                };
                Some(Item::Cpu(level))
            }
            // ca65's smart mode follows `rep` and `sep` to set the register widths, and so does
            // this assembler, always.
            ".smart" => None,
            // asar's `skip n`: move on without writing anything (the ROM keeps what it had there).
            ".skip" => Some(Item::Rom(RomItem::Skip(self.expr(&args[0], loc)?))),
            ".error" | ".fatal" => {
                let message = self.string_arg(&args[0], loc, "a message in quotes")?;
                self.error("E0023", message, Some(loc));
                None
            }
            ".pushcpu" => {
                self.machine.cpu_stack.push(self.machine.cpu);
                None
            }
            ".popcpu" => match self.machine.cpu_stack.pop() {
                Some(level) => Some(Item::Cpu(level)),
                None => {
                    self.error("E0003", "`.popcpu` without a `.pushcpu`", Some(loc));
                    None
                }
            },
            ".pushseg" => {
                self.machine.seg_stack.push(self.machine.segment.clone());
                None
            }
            ".popseg" => match self.machine.seg_stack.pop() {
                Some(Some(name)) => Some(Item::Segment(name)),
                Some(None) => None,
                None => {
                    self.error("E0003", "`.popseg` without a `.pushseg`", Some(loc));
                    None
                }
            },
            ".psc02" => Some(Item::Cpu(CpuLevel::Cmos65C02)),
            ".p02x" | ".p4510" | ".p45gs02" | ".p6280" | ".pce02" | ".pdtv" | ".pm740"
            | ".psweet16" | ".pwc02" => {
                self.error(
                    "E0003",
                    format!("`{name}` is a CPU this assembler does not have (6502, 65C02, 65816)"),
                    Some(loc),
                );
                None
            }
            // Names are case sensitive here; ca65's `.case off` is not offered.
            ".case" => {
                if args[0].text().to_string().trim().eq_ignore_ascii_case("on") {
                    None
                } else {
                    self.error(
                        "E0003",
                        "names are always case sensitive here: only `.case on` is accepted",
                        Some(loc),
                    );
                    None
                }
            }
            // `.charmap from, to`: what a character in a string stands for from now on.
            ".charmap" => {
                let from = self.expr(&args[0], loc)?;
                let to = self.expr(&args[1], loc)?;
                let (from, to) = (self.known_value(&from, loc)?, self.known_value(&to, loc)?);
                match u32::try_from(from).ok().and_then(char::from_u32) {
                    Some(c) if (0..256).contains(&to) => {
                        self.shared.char_table.insert(c, to);
                    }
                    _ => self.error(
                        "E0003",
                        "`.charmap` takes a character code and a byte (0 to 255)",
                        Some(loc),
                    ),
                }
                None
            }
            ".pushcharmap" => {
                self.shared.table_stack.push(self.shared.char_table.clone());
                None
            }
            ".popcharmap" => {
                match self.shared.table_stack.pop() {
                    Some(table) => self.shared.char_table = table,
                    None => {
                        self.error("E0003", "`.popcharmap` without a `.pushcharmap`", Some(loc))
                    }
                }
                None
            }
            // A package of macros: the cc65 files of that name, which are written in ca65's language.
            ".macpack" => {
                let package = args[0].text().to_string().trim().to_ascii_lowercase();
                let text = match package.as_str() {
                    "generic" => include_str!("macpack/generic.mac"),
                    "longbranch" => include_str!("macpack/longbranch.mac"),
                    "cpu" => include_str!("macpack/cpu.mac"),
                    "cbm" => include_str!("macpack/cbm.mac"),
                    "atari" => include_str!("macpack/atari.mac"),
                    "apple2" => include_str!("macpack/apple2.mac"),
                    "snes" => include_str!("macpack/snes.mac"),
                    "iigs" => include_str!("macpack/iigs.mac"),
                    _ => {
                        self.error(
                            "E0004",
                            format!("no macro package `{package}` (there are generic, longbranch, cpu, cbm, atari, apple2, snes and iigs)"),
                            Some(loc),
                        );
                        return None;
                    }
                };
                self.in_macpack = true;
                self.expand(&format!("macpack {package}"), text.to_string(), loc);
                self.in_macpack = false;
                None
            }
            // The rest of the file is not read.
            ".end" => {
                self.ended = true;
                None
            }
            // Room for a struct: as many zero bytes as it is big.
            ".tag" => {
                let other = args[0].text().to_string().trim().to_string();
                let Some(size) = self.names.consts.get(&format!("{other}::size")).copied() else {
                    self.error("E0003", "`.tag` needs the name of a struct", Some(loc));
                    return None;
                };
                Some(Item::Data {
                    width: 1,
                    items: vec![DataItem::Bytes(vec![0; usize::try_from(size).unwrap_or(0)])],
                })
            }
            ".delmacro" => {
                let key = args[0].text().to_string().trim().to_ascii_lowercase();
                if self.macros.remove(&key).is_none() {
                    self.error("E0003", format!("no macro `{key}` to delete"), Some(loc));
                }
                None
            }
            ".out" | ".warning" => {
                let message = self.string_arg(&args[0], loc, "a message in quotes")?;
                Some(Item::Message {
                    warn: name == ".warning",
                    pieces: vec![MessagePiece::Text(message)],
                })
            }
            ".list" | ".listbytes" | ".pagelen" | ".pagelength" | ".debuginfo" | ".autoimport"
            | ".fileopt" | ".fopt" | ".forceimport" | ".localchar" | ".condes" | ".constructor"
            | ".destructor" | ".interruptor" | ".referto" | ".refto" => None,
            // A string (or numbers) with a zero after it.
            ".asciiz" => {
                let mut items = Vec::new();
                for arg in &args {
                    if arg.kind() == SyntaxKind::StringLit {
                        items.push(DataItem::Bytes(self.string(arg)?.into_bytes()));
                    } else {
                        items.push(DataItem::Value(self.expr(arg, loc)?));
                    }
                }
                items.push(DataItem::Bytes(vec![0]));
                Some(Item::Data { width: 1, items })
            }
            // Words with the high byte first.
            ".dbyt" => {
                let mut items = Vec::new();
                for arg in &args {
                    let v = self.expr(arg, loc)?;
                    let lo = Expr::Binary(BinOp::And, Box::new(v.clone()), Box::new(num(0xFF)));
                    let hi = Expr::Binary(
                        BinOp::And,
                        Box::new(Expr::Binary(BinOp::Shr, Box::new(v), Box::new(num(8)))),
                        Box::new(num(0xFF)),
                    );
                    items.push(DataItem::Value(Expr::Binary(
                        BinOp::Or,
                        Box::new(Expr::Binary(BinOp::Shl, Box::new(lo), Box::new(num(8)))),
                        Box::new(hi),
                    )));
                }
                Some(Item::Data { width: 2, items })
            }
            // One byte of each value: the low, the high, or the bank.
            ".lobytes" | ".hibytes" | ".bankbytes" => {
                let shift = match name.as_str() {
                    ".lobytes" => 0,
                    ".hibytes" => 8,
                    _ => 16,
                };
                let mut items = Vec::new();
                for arg in &args {
                    let v = self.expr(arg, loc)?;
                    let shifted = Expr::Binary(BinOp::Shr, Box::new(v), Box::new(num(shift)));
                    items.push(DataItem::Value(Expr::Binary(
                        BinOp::And,
                        Box::new(shifted),
                        Box::new(num(0xFF)),
                    )));
                }
                Some(Item::Data { width: 1, items })
            }
            ".align" => {
                let boundary = self.expr(&args[0], loc)?;
                let fill = match args.get(1) {
                    Some(node) => Some(self.expr(node, loc)?),
                    None => None,
                };
                Some(Item::Align { boundary, fill })
            }
            ".ds" | ".space" | ".res" => {
                let count = self.expr(&args[0], loc)?;
                let fill = match args.get(1) {
                    Some(node) => Some(self.expr(node, loc)?),
                    None => None,
                };
                Some(Item::Space { count, fill })
            }
            ".fastrom" => None,
            ".db" | ".byte" | ".dw" | ".word" | ".dl" | ".long" | ".dd" | ".faraddr" => {
                let width = match name.as_str() {
                    ".db" | ".byte" => 1,
                    ".dw" | ".word" => 2,
                    ".dd" => 4,
                    _ => 3,
                };
                let mut items = Vec::new();
                for arg in &args {
                    if arg.kind() == SyntaxKind::StringLit
                        && ((self.rules.string_widths_and_tables && width != 1)
                            || !self.shared.char_table.is_empty())
                    {
                        // Each character is a value (through the table), as wide as the data.
                        for c in self.string(arg)?.chars() {
                            let value = self
                                .shared
                                .char_table
                                .get(&c)
                                .copied()
                                .unwrap_or_else(|| i64::from(u32::from(c)));
                            items.push(DataItem::Value(Expr::Num {
                                value: value & ((1i64 << (8 * width)) - 1),
                                digits: None,
                            }));
                        }
                    } else if arg.kind() == SyntaxKind::StringLit {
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
            ".segment" => {
                let name = if args[0].kind() == SyntaxKind::NameRef {
                    first_significant(&args[0]).map(|t| t.text().to_string())
                } else {
                    self.string_arg(&args[0], loc, "a segment name")
                };
                Some(Item::Segment(name?))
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

    /// `.export a, b: far`: names, each with an optional `: zp`, `: abs` or `: far`.
    pub(super) fn link_directive(
        &mut self,
        node: &SyntaxNode,
        name: &str,
        loc: Loc,
    ) -> Option<Item> {
        let (kind, default) = match name {
            ".export" => (LinkKind::Export, AddrSize::Absolute),
            ".exportzp" => (LinkKind::Export, AddrSize::Zero),
            ".import" => (LinkKind::Import, AddrSize::Absolute),
            ".importzp" => (LinkKind::Import, AddrSize::Zero),
            ".global" => (LinkKind::Global, AddrSize::Absolute),
            _ => (LinkKind::Global, AddrSize::Zero),
        };
        let mut names: Vec<(String, AddrSize)> = Vec::new();
        let mut state = 0; // 0 expect a name, 1 after a name, 2 expect a size, 3 after a size
        let tokens = node
            .children_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .filter(|t| t.kind() != SyntaxKind::Whitespace)
            .skip(1); // the directive itself
        for token in tokens {
            match (state, token.kind()) {
                (0, SyntaxKind::Ident) => {
                    names.push((token.text().to_string(), default));
                    state = 1;
                }
                (1, SyntaxKind::Colon) => state = 2,
                (2, SyntaxKind::Ident) => {
                    let size = match token.text().to_ascii_lowercase().as_str() {
                        "zp" | "zeropage" | "direct" => AddrSize::Zero,
                        "abs" | "absolute" | "near" => AddrSize::Absolute,
                        "far" | "long" => AddrSize::Far,
                        other => {
                            self.error(
                                "E0003",
                                format!("`{other}` is not an address size (use zp, abs or far)"),
                                Some(loc),
                            );
                            return None;
                        }
                    };
                    if let Some(last) = names.last_mut() {
                        last.1 = size;
                    }
                    state = 3;
                }
                (1 | 3, SyntaxKind::Comma) => state = 0,
                _ => {
                    self.error(
                        "E0003",
                        format!(
                            "`{name}` takes names, each with an optional `: zp`, `: abs` or `: far`"
                        ),
                        Some(loc),
                    );
                    return None;
                }
            }
        }
        if names.is_empty() || state == 0 || state == 2 {
            self.error(
                "E0003",
                format!("`{name}` takes names, each with an optional `: zp`, `: abs` or `: far`"),
                Some(loc),
            );
            return None;
        }
        for (n, _) in &names {
            self.names.known.insert(n.clone());
        }
        Some(Item::Link { kind, names })
    }
}
