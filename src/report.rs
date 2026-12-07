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
}
