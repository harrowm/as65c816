//! What the macro engines of the front ends (native, asar, WLA-DX) have in common: cutting an
//! argument list at its top-level separators, and the limit on how deep expansions nest. The rest
//! of a macro (how its parameters are written and put back) differs in every detail and stays
//! with each front end.

/// The deepest macro (or text expansion) nesting any front end allows.
pub(super) const MAX_NESTING: usize = 32;

/// The error for a nesting that goes on too long (`what` is the macro or file).
pub(super) fn too_deep(what: &str, limit: usize) -> String {
    format!("`{what}` is nested more than {limit} deep (does it call itself?)")
}

/// The message for a call with the wrong number of arguments. `subject` is what was called, as it
/// is to be shown (`` `.sizeof` ``, ``macro `m` ``); `wanted` is what it takes, such as `3`,
/// `at least 2` or `1 to 2`.
pub(super) fn arity_message(subject: &str, wanted: &str, given: usize) -> String {
    format!("{subject} takes {wanted} argument(s), not {given}")
}

/// Is a macro (or text expansion) being started `depth` levels down too deep? The message if so.
pub(super) fn nesting_error(depth: usize, what: &str) -> Option<String> {
    (depth >= MAX_NESTING).then(|| too_deep(what, MAX_NESTING))
}

/// What counts as a bracket or a quote when splitting.
#[derive(Clone, Copy)]
pub(super) struct SplitRules {
    /// `'...'` quotes as well as `"..."`.
    pub single_quotes: bool,
    /// `{...}` keeps its contents together (ca65).
    pub curly: bool,
    /// A piece that is empty is kept (`a,,b` is three arguments).
    pub keep_empty: bool,
}

/// `text` with each whole word (letters, digits, `_`) that `replace` gives a value for put in its
/// place. The one word-by-word substitution the macro and function engines share; each says what a
/// word becomes.
pub(super) fn substitute_words(text: &str, replace: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        match replace(word) {
            Some(value) => out.push_str(&value),
            None => out.push_str(word),
        }
        word.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// Cut `text` at each `sep` outside quotes and brackets. Pieces are trimmed.
pub(super) fn split_top_level(
    text: &str,
    sep: impl Fn(char) -> bool,
    rules: SplitRules,
) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let (mut out, mut cur) = (Vec::new(), String::new());
    let (mut depth, mut quote) = (0i32, None::<char>);
    let push = |cur: &mut String, out: &mut Vec<String>| {
        let piece = cur.trim();
        if rules.keep_empty || !piece.is_empty() {
            out.push(piece.to_string());
        }
        cur.clear();
    };
    for c in text.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"') => quote = Some(c),
            (None, '\'') if rules.single_quotes => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, '{') if rules.curly => depth += 1,
            (None, '}') if rules.curly => depth -= 1,
            (None, c) if depth == 0 && sep(c) => {
                push(&mut cur, &mut out);
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    push(&mut cur, &mut out);
    out
}

/// Is there a `sep` at the top level (outside quotes and brackets)?
pub(super) fn has_top_level(text: &str, sep: impl Fn(char) -> bool, rules: SplitRules) -> bool {
    // (Cutting finds it: a separator at the top level makes more than one piece, unless every
    // piece but one is empty and they are not kept.)
    let kept = SplitRules {
        keep_empty: true,
        ..rules
    };
    split_top_level(text, sep, kept).len() > 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arity_and_nesting_messages_name_what_was_called() {
        assert_eq!(
            arity_message("macro `m`", "at least 2", 1),
            "macro `m` takes at least 2 argument(s), not 1"
        );
        assert!(nesting_error(MAX_NESTING - 1, "m").is_none());
        assert!(
            nesting_error(MAX_NESTING, "m")
                .unwrap()
                .contains("nested more than")
        );
    }

    #[test]
    fn whole_words_are_replaced_and_parts_of_words_are_not() {
        let r = |w: &str| (w == "x").then(|| "(1)".to_string());
        assert_eq!(substitute_words("x+xy+x_+x", r), "(1)+xy+x_+(1)");
    }

    const NATIVE: SplitRules = SplitRules {
        single_quotes: true,
        curly: true,
        keep_empty: true,
    };
    const WLA: SplitRules = SplitRules {
        single_quotes: false,
        curly: false,
        keep_empty: false,
    };

    #[test]
    fn cuts_at_top_level_commas_only() {
        let comma = |c| c == ',';
        assert_eq!(
            split_top_level("a, f(1, 2), \"x,y\", {p, q}", comma, NATIVE),
            ["a", "f(1, 2)", "\"x,y\"", "{p, q}"]
        );
        assert_eq!(split_top_level("a,,b", comma, NATIVE), ["a", "", "b"]);
        assert_eq!(split_top_level("a,,b", comma, WLA), ["a", "b"]);
        assert!(split_top_level("   ", comma, NATIVE).is_empty());
    }

    #[test]
    fn quotes_follow_the_rules_of_the_language() {
        let comma = |c| c == ',';
        assert_eq!(split_top_level("'a,b', 1", comma, NATIVE), ["'a,b'", "1"]);
        // WLA-DX has no single quotes: the comma inside is a separator.
        assert_eq!(split_top_level("'a,b', 1", comma, WLA), ["'a", "b'", "1"]);
        // Curly braces keep together only where the language says so.
        assert_eq!(split_top_level("{a,b}", comma, WLA), ["{a", "b}"]);
    }

    #[test]
    fn a_top_level_separator_is_found() {
        let comma = |c| c == ',';
        assert!(has_top_level("1, 2", comma, WLA));
        assert!(!has_top_level("f(1, 2)", comma, WLA));
        assert!(!has_top_level("\"a,b\"", comma, WLA));
    }

    #[test]
    fn the_nesting_message_names_the_macro_and_the_limit() {
        assert_eq!(
            too_deep("m", MAX_NESTING),
            "`m` is nested more than 32 deep (does it call itself?)"
        );
    }
}
