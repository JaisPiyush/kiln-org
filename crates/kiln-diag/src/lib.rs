//! Diagnostics shared by every Kiln compiler stage: spans, error codes and
//! plain-text rendering. This crate depends on nothing else in the workspace.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

/// A half-open byte range `start..end` into one source file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    /// Creates a span from byte offsets.
    pub fn new(start: usize, end: usize) -> Span {
        Span {
            start: start as u32,
            end: end as u32,
        }
    }

    /// The smallest span covering both `self` and `other`.
    pub fn to(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    /// The span as a `usize` range, for slicing source text.
    pub fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

/// How serious a diagnostic is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// One error or warning: a stable code, a primary span, a plain message and an optional help line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
    pub span: Span,
    pub help: Option<String>,
}

impl Diagnostic {
    /// Creates an error diagnostic.
    pub fn error(code: &'static str, span: Span, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            severity: Severity::Error,
            code,
            message: message.into(),
            span,
            help: None,
        }
    }

    /// Adds a help line telling the user what to do.
    pub fn with_help(mut self, help: impl Into<String>) -> Diagnostic {
        self.help = Some(help.into());
        self
    }
}

/// A source file with a line index, used to turn byte offsets into line and column.
pub struct SourceFile {
    pub name: String,
    pub text: String,
    line_starts: Vec<u32>,
}

impl SourceFile {
    /// Indexes the line starts of `text`.
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> SourceFile {
        let text = text.into();
        let mut line_starts = vec![0u32];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i as u32 + 1);
            }
        }
        SourceFile {
            name: name.into(),
            text,
            line_starts,
        }
    }

    /// One-based line and column (counted in characters) of a byte offset.
    pub fn line_col(&self, offset: u32) -> (usize, usize) {
        let line = match self.line_starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i - 1,
        };
        let start = self.line_starts[line] as usize;
        let end = (offset as usize).min(self.text.len());
        let col = self.text.get(start..end).map_or(0, |s| s.chars().count());
        (line + 1, col + 1)
    }

    /// The text of a one-based line, without its line ending.
    pub fn line_text(&self, line: usize) -> &str {
        let Some(&start) = self.line_starts.get(line - 1) else {
            return "";
        };
        let end = self
            .line_starts
            .get(line)
            .map_or(self.text.len(), |&e| e as usize);
        self.text[start as usize..end].trim_end_matches(['\n', '\r'])
    }
}

/// Renders a diagnostic as stable plain text (no colour), in the format of the developer guide.
pub fn render(diag: &Diagnostic, file: &SourceFile) -> String {
    let kind = match diag.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    let (line, col) = file.line_col(diag.span.start);
    let text = file.line_text(line);
    let width = line.to_string().len();
    let underline_len = if diag.span.end > diag.span.start {
        let (end_line, end_col) = file.line_col(diag.span.end);
        if end_line == line {
            end_col - col
        } else {
            text.chars().count().saturating_sub(col - 1)
        }
    } else {
        1
    }
    .max(1);
    let mut out = format!("{kind}[{}]: {}\n", diag.code, diag.message);
    out += &format!("{:width$}--> {}:{}:{}\n", "", file.name, line, col);
    out += &format!("{:width$} |\n", "");
    out += &format!("{line:>width$} | {text}\n");
    out += &format!(
        "{:width$} | {}{}\n",
        "",
        " ".repeat(col - 1),
        "^".repeat(underline_len)
    );
    if let Some(help) = &diag.help {
        out += &format!("{:width$} |\n{:width$} = help: {help}\n", "", "");
    }
    out
}

/// Reports an internal compiler error: a bug in Kiln, never the user's fault.
/// The CLI turns this into exit code 101 with a request to report the bug.
#[macro_export]
macro_rules! ice {
    ($($arg:tt)*) => {
        #[allow(clippy::panic)]
        {
            panic!("internal compiler error: {}", format_args!($($arg)*))
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_and_column() {
        let f = SourceFile::new("a.kn", "ab\ncde\n");
        assert_eq!(f.line_col(0), (1, 1));
        assert_eq!(f.line_col(4), (2, 2));
        assert_eq!(f.line_text(2), "cde");
    }

    #[test]
    fn renders_underline() {
        let f = SourceFile::new("a.kn", "val x = +\n");
        let d = Diagnostic::error("E0101", Span::new(8, 9), "expected an expression")
            .with_help("write a value");
        let r = render(&d, &f);
        assert!(r.contains("error[E0101]: expected an expression"));
        assert!(r.contains("--> a.kn:1:9"));
        assert!(r.contains("        ^"));
        assert!(r.contains("= help: write a value"));
    }
}
