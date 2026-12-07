//! Diagnostics: what the assembler has to say, and where it goes.
//!
//! The assembler reports to a [`DiagnosticSink`]. The command line renders them to the terminal,
//! a language server turns them into LSP diagnostics, tests collect them in [`Diagnostics`].

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Note,
    Warning,
    Error,
}

/// Which source file (an index handed out by the assembler's file table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileId(pub u32);

/// A byte range in a source file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub file: FileId,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Diagnostic {
    pub severity: Severity,
    /// A stable identifier, e.g. `"E0001"`, for `--allow`/`--deny` and documentation.
    pub code: &'static str,
    pub message: String,
    pub span: Option<Span>,
}

impl Diagnostic {
    pub fn new(severity: Severity, code: &'static str, message: impl Into<String>) -> Self {
        Diagnostic {
            severity,
            code,
            message: message.into(),
            span: None,
        }
    }

    pub fn error(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(Severity::Error, code, message)
    }

    pub fn warning(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(Severity::Warning, code, message)
    }

    pub fn with_span(mut self, span: Span) -> Self {
        self.span = Some(span);
        self
    }
}

/// Receives diagnostics as the assembler finds them.
pub trait DiagnosticSink {
    fn report(&mut self, diagnostic: Diagnostic);
}

/// `&mut sink` is a sink too, so a sink can be lent to a call and used again afterwards.
impl<S: DiagnosticSink + ?Sized> DiagnosticSink for &mut S {
    fn report(&mut self, diagnostic: Diagnostic) {
        (**self).report(diagnostic);
    }
}

/// A sink that keeps everything it is given, in order.
#[derive(Clone, Debug, Default)]
pub struct Diagnostics {
    items: Vec<Diagnostic>,
}

impl DiagnosticSink for Diagnostics {
    fn report(&mut self, diagnostic: Diagnostic) {
        self.items.push(diagnostic);
    }
}

impl Diagnostics {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Diagnostic> {
        self.items.iter()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// How many diagnostics have exactly this severity.
    pub fn count(&self, severity: Severity) -> usize {
        self.items.iter().filter(|d| d.severity == severity).count()
    }

    pub fn has_errors(&self) -> bool {
        self.count(Severity::Error) > 0
    }

    pub fn into_vec(self) -> Vec<Diagnostic> {
        self.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report_two(sink: &mut impl DiagnosticSink) {
        sink.report(Diagnostic::warning("W0001", "careful"));
        sink.report(Diagnostic::error("E0001", "broken"));
    }

    #[test]
    fn collects_in_order_and_counts_by_severity() {
        let mut sink = Diagnostics::new();
        assert!(sink.is_empty() && !sink.has_errors());
        report_two(&mut sink);
        assert!(!sink.is_empty());
        assert_eq!(sink.len(), 2);
        assert!(sink.has_errors());
        assert_eq!(sink.count(Severity::Warning), 1);
        assert_eq!(sink.count(Severity::Error), 1);
        assert_eq!(sink.count(Severity::Note), 0);
        let codes: Vec<_> = sink.iter().map(|d| d.code).collect();
        assert_eq!(codes, ["W0001", "E0001"]);
        assert_eq!(sink.into_vec()[1].message, "broken");
    }

    #[test]
    fn warnings_alone_are_not_errors() {
        let mut sink = Diagnostics::new();
        sink.report(Diagnostic::warning("W0001", "careful"));
        assert!(!sink.has_errors());
    }

    #[test]
    fn a_borrowed_sink_is_a_sink() {
        let mut sink = Diagnostics::new();
        report_two(&mut &mut sink);
        report_two(&mut sink);
        assert_eq!(sink.len(), 4);
    }

    #[test]
    fn spans_and_ordering() {
        let span = Span {
            file: FileId(3),
            start: 4,
            end: 9,
        };
        let d = Diagnostic::new(Severity::Note, "N0001", "fyi").with_span(span);
        assert_eq!(d.span, Some(span));
        assert_eq!(Diagnostic::error("E", "x").span, None);
        assert!(Severity::Note < Severity::Warning && Severity::Warning < Severity::Error);
    }
}
