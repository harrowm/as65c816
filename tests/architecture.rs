//! The layering rules, checked on the source text so that a change that breaks one fails here:
//! a front end does not use another front end's state, and the back end asks the `Profile`, never
//! the dialect.

use std::fs;
use std::path::Path;

fn source(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

fn files(dir: &str, prefix: &str) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(dir))
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with(prefix) && n.ends_with(".rs"))
        .map(|n| format!("{dir}/{n}"))
        .collect();
    found.sort();
    found
}

#[test]
fn the_wla_front_end_does_not_use_asar_state() {
    for file in files("src/lower", "wla") {
        let text = source(&file);
        assert!(
            !text.contains("self.asar.") && !text.contains("asar::"),
            "{file} uses asar's state: put what both need in `lower/shared.rs`"
        );
    }
}

#[test]
fn the_back_end_asks_the_profile_not_the_dialect() {
    let mut back_end = vec![
        "src/asm.rs".to_string(),
        "src/widths.rs".to_string(),
        "src/placement.rs".to_string(),
    ];
    back_end.extend(files("src/asm", ""));
    for file in back_end {
        let text = source(&file);
        let code: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        // (Only a comparison counts: `use` lines and `Options::dialect` fields are allowed.)
        assert!(
            !code.contains("== Dialect::")
                && !code.contains("!= Dialect::")
                && !code.contains("matches!(options.dialect"),
            "{file} tests the dialect: add a field to `Profile` instead"
        );
    }
}

#[test]
fn the_common_lowerer_does_not_use_asar_state() {
    let text = source("src/lower.rs");
    assert!(
        !text.contains("self.asar.") && !text.contains("asar_"),
        "src/lower.rs names asar: add a `Frontend` hook (lower/frontend.rs) and put the code in `lower/asar.rs`"
    );
}

#[test]
fn fractions_are_cut_in_one_place() {
    let mut all = files("src", "");
    all.extend(files("src/lower", ""));
    all.extend(files("src/asm", ""));
    for file in all.into_iter().filter(|f| f != "src/numeric.rs") {
        let text = source(&file);
        assert!(
            !text.contains("trunc() as i64"),
            "{file} cuts a fraction itself: use `numeric::truncate` (or one of its rules)"
        );
    }
}
