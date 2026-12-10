//! WLA-DX link files (what `wlalink` reads): the object files and libraries of a program, its
//! definitions, header and footer, and where sections are moved to.
//!
//! This assembler does not write or read WLA's binary `.o` and `.lib` files: a program is built
//! from its sources in one go. So a link file is read for what it says about the program (which
//! sources, which library goes in which bank and slot, which definitions, which sections move) and
//! an `x.o` or `x.lib` in it stands for the source `x.s` (or `x.asm`) beside it.

/// A library: its sections are placed in this bank and slot (with this `.BASE`, if one is given).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Library {
    pub file: String,
    pub bank: u32,
    pub slot: u32,
    pub base: Option<u32>,
}

/// Where a section goes, as a link file says it: the words before the name (`bank 0 slot 1 org
/// $100 force`) and the section's name. Applied over what the section's own `.SECTION` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectionRule {
    pub name: String,
    pub words: Vec<String>,
}

/// What a link file says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkPlan {
    pub objects: Vec<String>,
    pub libraries: Vec<Library>,
    /// `name value`, the value as written (`$150`, `128`).
    pub definitions: Vec<(String, String)>,
    pub header: Vec<String>,
    pub footer: Vec<String>,
    pub sections: Vec<SectionRule>,
    pub ram_sections: Vec<SectionRule>,
    /// Groups this assembler does not act on (the write orders): named so that it can say so.
    pub unsupported: Vec<String>,
    /// `wlalink -d`: drop the sections nothing refers to. Not part of the file.
    pub discard_unused: bool,
}

fn number(text: &str) -> Option<u32> {
    let t = text.trim();
    if let Some(hex) = t.strip_prefix('$').or_else(|| t.strip_prefix("0x")) {
        u32::from_str_radix(hex, 16).ok()
    } else {
        t.parse().ok()
    }
}

/// The words of a line, a `"quoted name"` being one word (without its quotes).
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut word = String::new();
            for d in chars.by_ref() {
                if d == '"' {
                    break;
                }
                word.push(d);
            }
            out.push(format!("\"{word}\""));
        } else {
            let mut word = String::new();
            while let Some(&d) = chars.peek() {
                if d.is_whitespace() {
                    break;
                }
                word.push(d);
                chars.next();
            }
            out.push(word);
        }
    }
    out
}

impl LinkPlan {
    /// Read a link file.
    pub fn parse(text: &str) -> Result<LinkPlan, String> {
        let mut plan = LinkPlan::default();
        let mut group = String::new();
        for (index, raw) in text.lines().enumerate() {
            let line = raw.split(';').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let at = |message: String| format!("line {}: {message}", index + 1);
            if let Some(name) = line.strip_prefix('[') {
                group = name.trim_end_matches(']').trim().to_ascii_lowercase();
                if !matches!(
                    group.as_str(),
                    "objects"
                        | "libraries"
                        | "header"
                        | "footer"
                        | "definitions"
                        | "ramsections"
                        | "sections"
                        | "sectionwriteorder"
                        | "ramsectionwriteorder"
                ) {
                    return Err(at(format!("`[{group}]` is not a link file group")));
                }
                if group.ends_with("writeorder") {
                    plan.unsupported.push(format!("[{group}]"));
                }
                continue;
            }
            match group.as_str() {
                "objects" => plan.objects.push(line.to_string()),
                "header" => plan.header.push(line.to_string()),
                "footer" => plan.footer.push(line.to_string()),
                "definitions" => {
                    let mut parts = line.split_whitespace();
                    match (parts.next(), parts.next()) {
                        (Some(name), Some(value)) => {
                            plan.definitions.push((name.to_string(), value.to_string()));
                        }
                        _ => return Err(at("a definition is `name value`".to_string())),
                    }
                }
                "libraries" => plan.libraries.push(Self::library(line).map_err(at)?),
                "sections" => plan.sections.push(Self::rule(line).map_err(at)?),
                "ramsections" => plan.ram_sections.push(Self::rule(line).map_err(at)?),
                "" => return Err(at("a line before any `[group]`".to_string())),
                _ => {}
            }
        }
        Ok(plan)
    }

    fn library(line: &str) -> Result<Library, String> {
        let w = words(line);
        let (mut bank, mut slot, mut base, mut file) = (None, None, None, None);
        let mut i = 0;
        while i < w.len() {
            match w[i].to_ascii_lowercase().as_str() {
                key @ ("bank" | "slot" | "base") => {
                    i += 1;
                    let value = w
                        .get(i)
                        .and_then(|v| number(v))
                        .ok_or_else(|| format!("`{key}` needs a number"))?;
                    match key {
                        "bank" => bank = Some(value),
                        "slot" => slot = Some(value),
                        _ => base = Some(value),
                    }
                }
                _ => file = Some(w[i].clone()),
            }
            i += 1;
        }
        match (file, bank, slot) {
            (Some(file), Some(bank), Some(slot)) => Ok(Library {
                file,
                bank,
                slot,
                base,
            }),
            (None, _, _) => Err("a library needs a file name".to_string()),
            _ => Err("a library needs its `bank` and `slot`".to_string()),
        }
    }

    fn rule(line: &str) -> Result<SectionRule, String> {
        let mut w = words(line);
        // The name is the last word; two names follow `appendto` and `after` (the target, then the
        // section).
        let name = w
            .pop()
            .filter(|n| n.starts_with('"'))
            .ok_or_else(|| "a section rule ends with the section's name in quotes".to_string())?;
        Ok(SectionRule {
            name: name.trim_matches('"').to_string(),
            words: w,
        })
    }

    /// The rule for a section, if the link file moves it.
    #[must_use]
    pub fn section_rule(&self, name: &str, ram: bool) -> Option<&SectionRule> {
        let rules = if ram {
            &self.ram_sections
        } else {
            &self.sections
        };
        rules.iter().find(|r| r.name == name)
    }

    /// The library that the source file `name` is, if it is one (by the name it was given, ignoring
    /// the extension and the directory it is in).
    #[must_use]
    pub fn library_for(&self, name: &str) -> Option<&Library> {
        let stem = |s: &str| {
            let file = s.rsplit(['/', '\\']).next().unwrap_or(s);
            file.rsplit_once('.').map_or(file, |(a, _)| a).to_string()
        };
        let wanted = stem(name);
        self.libraries.iter().find(|l| stem(&l.file) == wanted)
    }
}

/// The source an object or library file in a link file stands for: the same name with `.s`, `.asm`
/// or `.65816`, the first that `exists`.
pub fn source_for(file: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    let stem = file.rsplit_once('.').map_or(file, |(a, _)| a);
    ["s", "asm", "65816", "S", "ASM"]
        .iter()
        .map(|ext| format!("{stem}.{ext}"))
        .find(|candidate| exists(candidate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_file_is_read_group_by_group() {
        let plan = LinkPlan::parse(
            "[objects]\nmain.o\nvbi.o ; comment\n\n[libraries]\nbank 1 slot 0 base $80 speed.lib\n\
             [definitions]\ndebug 1\nstart $150\n[header]\nh.dat\n[footer]\nf.dat\n\
             [sections]\nbank 0 slot 1 org $100 force \"Name\"\n\
             [ramsections]\nbank 0 slot 3 appendto \"a\" \"b\"\n",
        )
        .unwrap();
        assert_eq!(plan.objects, ["main.o", "vbi.o"]);
        assert_eq!(
            plan.libraries,
            [Library {
                file: "speed.lib".into(),
                bank: 1,
                slot: 0,
                base: Some(0x80)
            }]
        );
        assert_eq!(plan.definitions[1], ("start".into(), "$150".into()));
        assert_eq!((plan.header.len(), plan.footer.len()), (1, 1));
        let rule = plan.section_rule("Name", false).unwrap();
        assert_eq!(
            rule.words,
            ["bank", "0", "slot", "1", "org", "$100", "force"]
        );
        assert_eq!(
            plan.ram_sections[0].words,
            ["bank", "0", "slot", "3", "appendto", "\"a\""]
        );
        assert!(plan.section_rule("Name", true).is_none());
    }

    #[test]
    fn mistakes_name_the_line() {
        for (text, says) in [
            ("main.o\n", "before any"),
            ("[nothing]\n", "not a link file group"),
            ("[libraries]\nspeed.lib\n", "bank"),
            ("[libraries]\nbank x slot 0 a.lib\n", "number"),
            ("[definitions]\nonly\n", "name value"),
            ("[sections]\nbank 0 slot 0 org 1 Name\n", "in quotes"),
        ] {
            let e = LinkPlan::parse(text).unwrap_err();
            assert!(e.contains(says) && e.starts_with("line "), "{text}: {e}");
        }
    }

    #[test]
    fn the_write_orders_are_noted_as_not_acted_on() {
        let plan = LinkPlan::parse("[sectionwriteorder]\nFORCE\n[objects]\na.o\n").unwrap();
        assert_eq!(plan.unsupported, ["[sectionwriteorder]"]);
    }

    #[test]
    fn libraries_and_sources_are_found_by_name() {
        let plan = LinkPlan::parse("[libraries]\nbank 0 slot 0 lib/speed.lib\n").unwrap();
        assert!(plan.library_for("src/speed.s").is_some());
        assert!(plan.library_for("other.s").is_none());
        let exists = |n: &str| n == "main.asm";
        assert_eq!(source_for("main.o", exists), Some("main.asm".to_string()));
        assert_eq!(source_for("nope.o", exists), None);
        assert_eq!(number("0x10"), Some(16));
        assert_eq!(number("12"), Some(12));
        assert_eq!(number("zz"), None);
    }
}
