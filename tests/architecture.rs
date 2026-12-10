//! The layering rules, checked on the source text so that a change that breaks one fails here:
//! a front end does not use another front end's state, and the back end asks the `Profile`, never
//! the dialect.

use std::fs;
use std::path::Path;

fn source(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

/// The source with comments and all white space taken out, so that a rule cannot be dodged by
/// breaking a line (`self\n.asar\n.defines`).
fn squeezed(path: &str) -> String {
    let text = source(path);
    // (The unit tests at the end of a file may name anything.)
    let code = text.split("#[cfg(test)]").next().unwrap_or("");
    code.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<String>()
        .split_whitespace()
        .collect()
}

/// The files of the common lowerer: everything that is not one front end's own.
fn common_lowering() -> Vec<String> {
    let mut all = vec!["src/lower.rs".to_string()];
    for name in [
        "cond",
        "directives",
        "expansion",
        "expressions",
        "instructions",
        "shared",
        "text",
    ] {
        all.push(format!("src/lower/{name}.rs"));
    }
    all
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
    for file in files("src/lower/ca65", "")
        .into_iter()
        .chain(["src/lower/ca65.rs".to_string()])
    {
        let text = squeezed(&file);
        assert!(
            !text.contains("self.asar.") && !text.contains("self.wla."),
            "{file} uses another front end's state"
        );
    }
    for file in files("src/lower", "wla") {
        let text = squeezed(&file);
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
fn the_common_lowerer_does_not_name_a_front_end() {
    for file in common_lowering() {
        // (Module declarations and the link phase's `wla_object` are the exceptions: the link
        // phase is the one place the common code drives WLA-DX's multi-file model.)
        let text: String = squeezed(&file)
            .split(';')
            .filter(|s| !s.starts_with("modwla") && !s.starts_with("modasar"))
            .collect::<Vec<_>>()
            .join(";")
            .replace("wla_object::", "");
        for banned in ["self.asar.", "self.wla.", "asar_", "wla_"] {
            assert!(
                !text.contains(banned),
                "{file} mentions `{banned}`: add a `Frontend` hook (lower/frontend.rs) and put the \
                 code in the front end's own file"
            );
        }
    }
}

#[test]
fn the_common_lowerer_asks_the_dialect_only_for_data() {
    // What lowering needs to know about a language comes from `Frontend::rules()` or a hook; the
    // dialect itself is asked only for tables (not for behaviour).
    let allowed = ["profile", "directive_groups", "expr_rules", "parser_rules"];
    for file in common_lowering() {
        let text = squeezed(&file);
        let mut rest = text.as_str();
        while let Some(at) = rest.find("cache.dialect.") {
            rest = &rest[at + "cache.dialect.".len()..];
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            assert!(
                allowed.contains(&name.as_str()),
                "{file} asks the dialect `{name}`: make it a `LowerRules` field or a `Frontend` hook"
            );
        }
    }
}

#[test]
fn front_ends_do_not_reach_into_each_other() {
    let mut asar = vec!["src/lower/asar.rs".to_string()];
    asar.extend(files("src/lower/asar", ""));
    for file in asar {
        let text = squeezed(&file);
        assert!(
            !text.contains("self.wla.") && !text.contains("WlaState"),
            "{file} uses WLA-DX's state"
        );
    }
    for file in files("src/lower", "wla") {
        let text = squeezed(&file);
        assert!(
            !text.contains("self.asar.") && !text.contains("AsarState"),
            "{file} uses asar's state"
        );
    }
}

#[test]
fn the_common_lowerer_does_not_grow() {
    // A ratchet: lower these when the file shrinks, never raise them. New language-specific code
    // belongs in a front end's file.
    const LIMIT: usize = 1800;
    let lines = source("src/lower.rs").lines().count();
    assert!(
        lines <= LIMIT,
        "src/lower.rs is {lines} lines (limit {LIMIT}): split it"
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

#[test]
fn floating_point_is_worked_out_from_the_tree_except_where_the_text_is_all_there_is() {
    // The native and WLA-DX math reads the parse tree, so operators bind as the dialect says. Only
    // asar (its own order and rounding) and WLA-DX's macro text (before it is parsed) work on text.
    let allowed = [
        "src/expr.rs",
        "src/lower/expressions.rs",
        "src/lower/wla_macro.rs",
    ];
    let mut all = files("src", "");
    all.extend(files("src/lower", ""));
    for file in all {
        if allowed.contains(&file.as_str()) {
            continue;
        }
        let text = squeezed(&file);
        assert!(
            !text.contains("eval_float("),
            "{file} works floating point out from text: use the tree (`float_tree`) or `float_math_text`"
        );
    }
}

#[test]
fn whole_word_substitution_is_written_once() {
    // The macro and function engines share `expansion::substitute_words`; a second hand-written
    // word-splitting loop (flushing a `word` buffer) is the duplication this replaced.
    let mut all = files("src/lower", "");
    all.push("src/lower.rs".to_string());
    for file in all {
        // (`wla_define.rs` reads quotes and dotted names as it goes: a tokenizer of its own.)
        if file == "src/lower/expansion.rs" || file == "src/lower/wla_define.rs" {
            continue;
        }
        assert!(
            !squeezed(&file).contains("letwordmut=String::new()")
                && !squeezed(&file).contains("letmutword=String::new()"),
            "{file} splits text into words by hand: use `expansion::substitute_words`"
        );
    }
}

#[test]
fn the_common_lowerer_keeps_few_fields() {
    // A ratchet: state belongs in a group (`lower/state.rs`) or a front end's own state struct.
    const LIMIT: usize = 26;
    let text = source("src/lower.rs");
    let start = text.find("struct Lowerer<'a> {").unwrap();
    let body = &text[start..start + text[start..].find("\n}\n").unwrap()];
    let fields = body
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            l.starts_with("    ")
                && !l.starts_with("     ")
                && !t.starts_with("//")
                && t.contains(": ")
        })
        .count();
    assert!(
        fields <= LIMIT,
        "Lowerer has {fields} fields (limit {LIMIT}): group state in lower/state.rs or a front end's state"
    );
}

#[test]
fn rounds_until_nothing_changes_are_written_once() {
    // `fixpoint::settle` is the loop of the probe rounds and of the link phase; a hand-written
    // `for round in 0..MAX_ROUNDS` would be a third.
    for file in ["src/asm.rs", "src/lower.rs"] {
        let text = squeezed(file);
        assert!(
            !text.contains("forroundin") && !text.contains("0..=objects.len()"),
            "{file} has its own rounds loop: use `fixpoint::settle`"
        );
    }
}

#[test]
fn the_dialect_answers_with_tables_not_questions() {
    // `Dialect` gives the tables the parser, the lowerer and the back end read; what a language
    // *does* is the front end's (`LowerRules`, `Frontend` hooks). A new `is_x` / `has_x` method on
    // it is a switch in the wrong place.
    let text = source("src/dialects/mod.rs");
    for line in text.lines().filter(|l| l.starts_with("    pub fn ")) {
        let name = line
            .trim_start_matches("    pub fn ")
            .split('(')
            .next()
            .unwrap();
        assert!(
            !name.starts_with("is_") && !name.starts_with("has_") && !name.starts_with("shares_"),
            "Dialect::{name} is a question about behaviour: make it a `LowerRules` field or a `Frontend` hook"
        );
    }
}

#[test]
fn wrong_argument_counts_and_runaway_nesting_are_worded_in_one_place() {
    let mut all = files("src/lower", "");
    all.extend(files("src/lower/asar", ""));
    all.extend(files("src/lower/ca65", ""));
    all.push("src/lower.rs".to_string());
    for file in all {
        if file == "src/lower/expansion.rs" {
            continue;
        }
        let text = squeezed(&file);
        assert!(
            !text.contains("argument(s),not") && !text.contains("doesitcallitself"),
            "{file} words an argument-count or nesting error itself: use `expansion::arity_message` / `nesting_error`"
        );
    }
}
