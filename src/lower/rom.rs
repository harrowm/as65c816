//! The ROM-patching directives: asar's, and native syntax's with `--rom-directives`. They are the
//! same in both (namespaces, the `fill` and `pad` patterns, the memory map), so they belong to
//! neither front end: the state is [`RomState`] and the handler is `Lowerer::rom_directive`.

use super::*;

/// What the ROM-patching directives keep while reading.
pub(super) struct RomState {
    /// `fillbyte`/`fillword`/... and `padbyte`/...: the bytes `fill` and `pad` repeat.
    pub(super) fill_pattern: Vec<u8>,
    pub(super) pad_pattern: Vec<u8>,
    /// Namespaces (`namespace a`, nested or not) and those `pushns` saved.
    pub(super) ns_list: Vec<String>,
    pub(super) ns_nested: bool,
    pub(super) ns_saved: Vec<(Vec<String>, bool)>,
    /// The memory map as far as reading has got.
    pub(super) mapper: crate::rom::Mapper,
}

impl Default for RomState {
    fn default() -> Self {
        RomState {
            fill_pattern: vec![0],
            pad_pattern: vec![0],
            ns_list: Vec::new(),
            ns_nested: false,
            ns_saved: Vec::new(),
            mapper: crate::rom::Mapper::default(),
        }
    }
}

impl Lowerer<'_> {
    /// The memory map as far as reading has got.
    pub(super) fn rom_mapper(&self) -> crate::rom::Mapper {
        self.shared.rom.mapper
    }

    /// The ROM-patching directives (asar's; native syntax has them with `--rom-directives`): namespaces, the `fill` and `pad` patterns, and the
    /// memory map. (`node` and `args` are the directive's syntax; `name` is its canonical spelling.)
    pub(super) fn rom_directive(
        &mut self,
        name: &str,
        node: &SyntaxNode,
        args: &[SyntaxNode],
        loc: Loc,
    ) -> Option<Item> {
        match name {
            ".pushns" => {
                let saved = (
                    std::mem::take(&mut self.shared.rom.ns_list),
                    self.shared.rom.ns_nested,
                );
                self.shared.rom.ns_saved.push(saved);
                self.shared.rom.ns_nested = false;
                None
            }
            ".pullns" => {
                match self.shared.rom.ns_saved.pop() {
                    Some((list, nested)) => {
                        (self.shared.rom.ns_list, self.shared.rom.ns_nested) = (list, nested)
                    }
                    None => self.error("E0003", "`pullns` without a `pushns`", Some(loc)),
                }
                None
            }
            ".namespace" => {
                let words: Vec<String> = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .filter(|t| !t.kind().is_trivia() && t.kind() != SyntaxKind::Newline)
                    .skip(1)
                    .map(|t| t.text().trim_matches('"').to_string())
                    .collect();
                match words.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                    [] => {
                        self.error(
                            "E0003",
                            "a `namespace` is `namespace name`, `namespace off` or `namespace nested on|off`",
                            Some(loc),
                        );
                    }
                    ["off"] => {
                        if self.shared.rom.ns_nested {
                            self.shared.rom.ns_list.pop();
                        } else {
                            self.shared.rom.ns_list.clear();
                        }
                    }
                    ["nested", flag] => self.shared.rom.ns_nested = flag.eq_ignore_ascii_case("on"),
                    [name] => {
                        if !self.shared.rom.ns_nested {
                            self.shared.rom.ns_list.clear();
                        }
                        self.shared.rom.ns_list.push((*name).to_string());
                    }
                    _ => self.error("E0003", "a `namespace` is `namespace name`, `namespace off` or `namespace nested on|off`", Some(loc)),
                }
                None
            }
            ".fillbyte" | ".fillword" | ".filllong" | ".filldword" | ".padbyte" | ".padword"
            | ".padlong" | ".paddword" => {
                let value = self.expr(&args[0], loc)?;
                let value = self.known_value(&value, loc)?;
                let width = match name.trim_start_matches(".fill").trim_start_matches(".pad") {
                    "byte" => 1,
                    "word" => 2,
                    "long" => 3,
                    _ => 4,
                };
                let bytes: Vec<u8> = (0..width).map(|i| (value >> (8 * i)) as u8).collect();
                if name.starts_with(".fill") {
                    self.shared.rom.fill_pattern = bytes;
                } else {
                    self.shared.rom.pad_pattern = bytes;
                }
                None
            }
            ".fill" => {
                let count = self.expr(&args[0], loc)?;
                let count = self.known_value(&count, loc)?;
                let pattern = self.shared.rom.fill_pattern.clone();
                let bytes = (0..count.max(0) as usize)
                    .map(|i| pattern[i % pattern.len()])
                    .collect();
                Some(Item::Bytes(bytes))
            }
            ".pad" => {
                let target = self.expr(&args[0], loc)?;
                Some(Item::Rom(RomItem::Pad(
                    target,
                    self.shared.rom.pad_pattern.clone(),
                )))
            }
            ".sa1rom" if !args.is_empty() => {
                let mut banks = [0u8, 1, 2, 3];
                for (slot, arg) in banks.iter_mut().zip(args) {
                    let e = self.expr(arg, loc)?;
                    *slot = u8::try_from(self.known_value(&e, loc)?).unwrap_or(0);
                }
                self.shared.rom.mapper = crate::rom::Mapper::Sa1Rom(banks);
                Some(Item::Rom(RomItem::Mapper(self.shared.rom.mapper)))
            }
            ".lorom" | ".hirom" | ".exlorom" | ".exhirom" | ".sa1rom" | ".sfxrom" | ".norom" => {
                crate::rom::Mapper::from_directive(&name[1..])
                    .inspect(|m| self.shared.rom.mapper = *m)
                    .map(|m| Item::Rom(RomItem::Mapper(m)))
            }
            ".fullsa1rom" => {
                self.shared.rom.mapper = crate::rom::Mapper::BigSa1Rom;
                Some(Item::Rom(RomItem::Mapper(self.shared.rom.mapper)))
            }
            _ => None,
        }
    }
}
