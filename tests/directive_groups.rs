//! The directive families (`dialects::DIRECTIVES`): every directive is in exactly one, every one is
//! known to the lowerer, and a family that is off for a syntax is refused.

use as65c816::diag::Diagnostics;
use as65c816::dialects::{DIRECTIVES, Dialect, DirectiveGroup};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn messages(source: &str, dialect: Dialect, rom_directives: bool) -> Vec<String> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = dialect;
    options.inputs.rom = Some(vec![0; 0x8000]);
    options.language.rom_directives = rom_directives;
    let _ = assemble("t.s", &loader, &mut sink, &options);
    sink.iter().map(|d| d.message.clone()).collect()
}

#[test]
fn every_directive_is_in_one_family_only() {
    let mut seen = std::collections::HashSet::new();
    for (name, _) in DIRECTIVES {
        assert!(
            name.starts_with('.') && *name == name.to_lowercase(),
            "{name}"
        );
        assert!(seen.insert(*name), "{name} is listed twice");
    }
}

#[test]
fn every_listed_directive_is_one_the_lowerer_knows() {
    // Read in asar mode, where every family is on: none may come back "unknown directive".
    for (name, _) in DIRECTIVES {
        let found = messages(&format!("{name}\n"), Dialect::Asar, false);
        assert!(
            !found.iter().any(|m| m.contains("unknown directive")),
            "{name}: {found:?}"
        );
    }
}

#[test]
fn families_that_are_off_are_refused_and_the_rest_are_not() {
    for (name, group) in DIRECTIVES {
        let found = messages(&format!("{name}\n"), Dialect::Native, false);
        let refused = found
            .iter()
            .any(|m| m.contains("which this syntax does not read"));
        assert_eq!(refused, *group == DirectiveGroup::Rom, "{name}: {found:?}");
        // With the opt-in, nothing is refused for being in the wrong family.
        let found = messages(&format!("{name}\n"), Dialect::Native, true);
        assert!(
            !found
                .iter()
                .any(|m| m.contains("which this syntax does not read")),
            "{name}: {found:?}"
        );
    }
}

#[test]
fn the_lowerers_directive_table_and_the_families_list_the_same_names() {
    // A directive added to the table in `lower/directives.rs` and not to `DIRECTIVES` would escape the
    // family check, so the two are compared (reading the source: a plain scan of the table).
    let source = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/lower/directives.rs"
    ))
    .unwrap();
    let start = source
        .find("// How many arguments each directive takes.")
        .unwrap();
    let end = source[start..]
        .find("_ if self.macros.contains_key")
        .unwrap()
        + start;
    let mut in_table = std::collections::HashSet::new();
    let mut rest = &source[start..end];
    while let Some(at) = rest.find("\".") {
        let tail = &rest[at + 1..];
        let stop = tail.find('"').unwrap();
        in_table.insert(tail[..stop].to_string());
        rest = &tail[stop + 1..];
    }
    let listed: std::collections::HashSet<String> =
        DIRECTIVES.iter().map(|(n, _)| n.to_string()).collect();
    for name in &in_table {
        assert!(
            listed.contains(name),
            "{name} is in lower/directives.rs but in no family"
        );
    }
    // (`.arch`, `.define` and the linking ones are handled before the table.)
    for name in &listed {
        let before_table = [
            ".arch",
            ".define",
            ".export",
            ".exportzp",
            ".import",
            ".importzp",
            ".global",
            ".globalzp",
        ];
        assert!(
            in_table.contains(name) || before_table.contains(&name.as_str()),
            "{name} is listed but not read"
        );
    }
}
