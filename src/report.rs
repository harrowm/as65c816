//! Turning diagnostics into text. This is the plain `file:line:col: severity[code]: message`
//! form that editors and CI log parsers understand; richer rendering comes later.

use crate::diag::{Diagnostic, Severity};
use crate::lower::SourceFile;

/// One diagnostic as a single line. `files` is [`crate::Assembly::files`].
pub fn render(diagnostic: &Diagnostic, files: &[SourceFile]) -> String {
    let severity = match diagnostic.severity {
        Severity::Note => "note",
        Severity::Warning => "warning",
        Severity::Error => "error",
    };
    let place = diagnostic
        .span
        .and_then(|span| {
            let file = files.get(span.file.0 as usize)?;
            let (line, column) = file.line_col(span.start);
            Some(format!("{}:{line}:{column}: ", file.name))
        })
        .unwrap_or_default();
    format!(
        "{place}{severity}[{}]: {}",
        diagnostic.code, diagnostic.message
    )
}

/// One diagnostic the way rustc shows it: the source line, with the span underlined.
/// `styled` adds terminal colours. Without a known location it is the one-line form.
pub fn render_snippet(diagnostic: &Diagnostic, files: &[SourceFile], styled: bool) -> String {
    use annotate_snippets::{AnnotationKind, Level, Renderer, Snippet};

    let located = diagnostic.span.and_then(|span| {
        let file = files.get(span.file.0 as usize)?;
        let len = file.text.len();
        let start = (span.start as usize).min(len);
        // Show at least one character, and never more than the line the span starts on.
        let line_end = file.text[start..].find('\n').map_or(len, |n| start + n);
        let end = (span.end as usize)
            .clamp(start + 1, line_end.max(start + 1))
            .min(len.max(start));
        Some((file, start, end.max(start)))
    });
    let Some((file, start, end)) = located else {
        return render(diagnostic, files);
    };
    let level = match diagnostic.severity {
        Severity::Note => Level::NOTE,
        Severity::Warning => Level::WARNING,
        Severity::Error => Level::ERROR,
    };
    let report = [level
        .primary_title(&diagnostic.message)
        .id(diagnostic.code)
        .element(
            Snippet::source(&file.text)
                .path(&file.name)
                .annotation(AnnotationKind::Primary.span(start..end)),
        )];
    let renderer = if styled {
        Renderer::styled()
    } else {
        Renderer::plain()
    };
    renderer.render(&report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diag::{FileId, Span};

    fn files() -> Vec<SourceFile> {
        vec![SourceFile {
            name: "a.s".into(),
            text: "nop\n  lda x\n".into(),
        }]
    }

    #[test]
    fn with_a_location() {
        let d = Diagnostic::error("E0011", "undefined symbol `x`").with_span(Span {
            file: FileId(0),
            start: 8,
            end: 9,
        });
        assert_eq!(
            render(&d, &files()),
            "a.s:2:5: error[E0011]: undefined symbol `x`"
        );
    }

    #[test]
    fn without_a_location_or_with_an_unknown_file() {
        let plain = Diagnostic::warning("W0001", "careful");
        assert_eq!(render(&plain, &files()), "warning[W0001]: careful");
        let lost = Diagnostic::new(Severity::Note, "N0001", "fyi").with_span(Span {
            file: FileId(7),
            start: 0,
            end: 0,
        });
        assert_eq!(render(&lost, &files()), "note[N0001]: fyi");
    }

    #[test]
    fn a_snippet_underlines_the_span() {
        let d = Diagnostic::error("E0011", "undefined symbol `x`").with_span(Span {
            file: FileId(0),
            start: 10,
            end: 11,
        });
        let text = render_snippet(&d, &files(), false);
        assert!(
            text.contains("error[E0011]: undefined symbol `x`"),
            "{text}"
        );
        assert!(text.contains("a.s:2:7"), "{text}");
        assert!(text.contains("lda x") && text.contains('^'), "{text}");
    }

    #[test]
    fn a_snippet_without_a_place_is_one_line() {
        let plain = Diagnostic::warning("W0001", "careful");
        assert_eq!(
            render_snippet(&plain, &files(), false),
            "warning[W0001]: careful"
        );
        let lost = Diagnostic::new(Severity::Note, "N1", "x").with_span(Span {
            file: FileId(9),
            start: 0,
            end: 0,
        });
        assert_eq!(render_snippet(&lost, &files(), false), "note[N1]: x");
    }

    #[test]
    fn spans_at_the_end_of_the_text_or_past_it_are_clamped() {
        for (start, end) in [(12, 12), (999, 1000), (0, 999), (4, 4)] {
            let d = Diagnostic::error("E0001", "m").with_span(Span {
                file: FileId(0),
                start,
                end,
            });
            let text = render_snippet(&d, &files(), false);
            assert!(text.contains("error[E0001]: m"), "{text}");
        }
        // Every severity has its own heading.
        for (severity, word) in [(Severity::Note, "note"), (Severity::Warning, "warning")] {
            let d = Diagnostic::new(severity, "N1", "m").with_span(Span {
                file: FileId(0),
                start: 0,
                end: 1,
            });
            assert!(render_snippet(&d, &files(), true).contains(word));
        }
    }
}
