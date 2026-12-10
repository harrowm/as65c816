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
