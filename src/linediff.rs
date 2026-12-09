//! A line-by-line difference between two texts, for `fmt --diff` and the size of a reformat.

/// One line of the difference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op<'a> {
    Same(&'a str),
    Removed(&'a str),
    Added(&'a str),
}

/// The lines that turn `old` into `new`, shortest first (the longest common subsequence). A very
/// large change is not worked out line by line: what is left after the common start and end is
/// then called all removed and all added.
#[must_use]
pub fn diff<'a>(old: &'a str, new: &'a str) -> Vec<Op<'a>> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[start..]
        .iter()
        .rev()
        .zip(b[start..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&a[start..a.len() - end], &b[start..b.len() - end]);
    let mut ops: Vec<Op> = a[..start].iter().map(|l| Op::Same(l)).collect();
    if ma.len().saturating_mul(mb.len()) > 25_000_000 {
        ops.extend(ma.iter().map(|l| Op::Removed(l)));
        ops.extend(mb.iter().map(|l| Op::Added(l)));
    } else {
        // lcs[i][j]: the common length of ma[i..] and mb[j..].
        let width = mb.len() + 1;
        let mut lcs = vec![0u32; (ma.len() + 1) * width];
        for i in (0..ma.len()).rev() {
            for j in (0..mb.len()).rev() {
                lcs[i * width + j] = if ma[i] == mb[j] {
                    lcs[(i + 1) * width + j + 1] + 1
                } else {
                    lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < ma.len() || j < mb.len() {
            if i < ma.len() && j < mb.len() && ma[i] == mb[j] {
                ops.push(Op::Same(ma[i]));
                i += 1;
                j += 1;
            } else if i < ma.len()
                && (j == mb.len() || lcs[(i + 1) * width + j] >= lcs[i * width + j + 1])
            {
                ops.push(Op::Removed(ma[i]));
                i += 1;
            } else {
                ops.push(Op::Added(mb[j]));
                j += 1;
            }
        }
    }
    ops.extend(a[a.len() - end..].iter().map(|l| Op::Same(l)));
    ops
}

/// How many lines of the old text are removed, and how many new lines are added.
#[must_use]
pub fn counts(ops: &[Op]) -> (usize, usize) {
    let removed = ops.iter().filter(|o| matches!(o, Op::Removed(_))).count();
    let added = ops.iter().filter(|o| matches!(o, Op::Added(_))).count();
    (removed, added)
}

/// The share of the lines that change, in percent: the larger of the lines removed and the lines
/// added, over the lines of the old text (at least one).
#[must_use]
pub fn percent_changed(old: &str, ops: &[Op]) -> f64 {
    let (removed, added) = counts(ops);
    let lines = old.lines().count().max(1);
    removed.max(added) as f64 * 100.0 / lines as f64
}

/// A unified diff with `context` lines around each change, or nothing if there is none.
#[must_use]
pub fn unified(ops: &[Op], from: &str, to: &str, context: usize) -> String {
    if counts(ops) == (0, 0) {
        return String::new();
    }
    // The line number in each text at every op.
    let mut at = Vec::with_capacity(ops.len());
    let (mut a, mut b) = (1usize, 1usize);
    for op in ops {
        at.push((a, b));
        match op {
            Op::Same(_) => {
                a += 1;
                b += 1;
            }
            Op::Removed(_) => a += 1,
            Op::Added(_) => b += 1,
        }
    }
    let changed: Vec<usize> = (0..ops.len())
        .filter(|&i| !matches!(ops[i], Op::Same(_)))
        .collect();
    let mut out = format!("--- {from}\n+++ {to}\n");
    let mut k = 0;
    while k < changed.len() {
        // One hunk: changes closer together than twice the context share it.
        let first = changed[k];
        let mut last = first;
        while k + 1 < changed.len() && changed[k + 1] <= last + 2 * context + 1 {
            k += 1;
            last = changed[k];
        }
        k += 1;
        let (lo, hi) = (
            first.saturating_sub(context),
            (last + context + 1).min(ops.len()),
        );
        let old_n = ops[lo..hi]
            .iter()
            .filter(|o| !matches!(o, Op::Added(_)))
            .count();
        let new_n = ops[lo..hi]
            .iter()
            .filter(|o| !matches!(o, Op::Removed(_)))
            .count();
        out.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            at[lo].0, old_n, at[lo].1, new_n
        ));
        for op in &ops[lo..hi] {
            match op {
                Op::Same(l) => out.push_str(&format!(" {l}\n")),
                Op::Removed(l) => out.push_str(&format!("-{l}\n")),
                Op::Added(l) => out.push_str(&format!("+{l}\n")),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_texts_have_no_change() {
        let ops = diff("a\nb\n", "a\nb\n");
        assert_eq!(counts(&ops), (0, 0));
        assert_eq!(unified(&ops, "x", "y", 3), "");
        assert!(percent_changed("a\nb\n", &ops) < f64::EPSILON);
    }

    #[test]
    fn a_changed_line_is_one_removed_and_one_added() {
        let ops = diff("a\nb\nc\n", "a\nB\nc\n");
        assert_eq!(counts(&ops), (1, 1));
        let percent = percent_changed("a\nb\nc\n", &ops);
        assert!((percent - 100.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn an_inserted_line_does_not_disturb_the_rest() {
        let ops = diff("a\nb\nc\n", "a\nb\nnew\nc\n");
        assert_eq!(counts(&ops), (0, 1));
    }

    #[test]
    fn the_unified_diff_has_hunks_with_context() {
        let old = (1..=20).map(|n| format!("l{n}\n")).collect::<String>();
        let new = old.replace("l10\n", "ten\n");
        let text = unified(&diff(&old, &new), "old", "new", 2);
        assert_eq!(
            text,
            "--- old\n+++ new\n@@ -8,5 +8,5 @@\n l8\n l9\n-l10\n+ten\n l11\n l12\n"
        );
    }

    #[test]
    fn two_far_apart_changes_are_two_hunks() {
        let old = (1..=30).map(|n| format!("l{n}\n")).collect::<String>();
        let new = old.replace("l3\n", "x\n").replace("l28\n", "y\n");
        let text = unified(&diff(&old, &new), "o", "n", 1);
        assert_eq!(
            text.lines().filter(|l| l.starts_with("@@")).count(),
            2,
            "{text}"
        );
    }
}
