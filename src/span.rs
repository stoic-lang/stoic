//! Source spans, line/column lookup and diagnostics.

use serde::Serialize;

/// A half-open byte range `[start, end)` into the source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Span { start, end }
    }

    pub fn to(self, other: Span) -> Span {
        Span::new(self.start.min(other.start), self.end.max(other.end))
    }

    /// True if `offset` lies inside the span (end inclusive, so a cursor
    /// placed right after a token still "touches" it).
    pub fn contains(&self, offset: usize) -> bool {
        self.start <= offset && offset <= self.end
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub level: Level,
    pub message: String,
    pub span: Span,
    /// A stable name for the kind of problem (see [`code`]), for tools that
    /// must tell diagnostics apart without matching their wording. `None`
    /// for kinds that don't have one yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<&'static str>,
}

/// Stable diagnostic codes. Messages may be reworded; these don't change.
pub mod code {
    /// A `->file.name` or `=file.name` names a file that can't be loaded.
    pub const MISSING_FILE: &str = "missing-file";
    /// A reference names no element in its file.
    pub const UNKNOWN_ELEMENT: &str = "unknown-element";
    /// Reuse goes around in a circle.
    pub const CIRCULAR_REUSE: &str = "circular-reuse";
    /// A field's limits can't all hold at once.
    pub const CONTRADICTORY_LIMITS: &str = "contradictory-limits";
    /// A test input names a field its target doesn't have.
    pub const UNKNOWN_FIELD: &str = "unknown-field";
    /// A test action names an event its target doesn't have.
    pub const UNKNOWN_EVENT: &str = "unknown-event";
    /// Two elements in a file share a name.
    pub const DUPLICATE_NAME: &str = "duplicate-name";
    /// Two tests (or examples) map to the same ID.
    pub const DUPLICATE_TEST_ID: &str = "duplicate-test-id";
    /// An example breaks its own field's rules, or nothing can reject it.
    pub const INVALID_EXAMPLE: &str = "invalid-example";
    /// A reference into another file that has problems of its own.
    pub const PROBLEMS_IN_DEPENDENCY: &str = "problems-in-dependency";
    /// Unresolved git conflict markers (`<<<<<<<`, `=======`, `>>>>>>>`).
    pub const GIT_CONFLICT: &str = "git-conflict";
    /// A test element that checks no value (`=>="…"`, `=>label="…"`):
    /// verify sees only its pass or fail. A warning; an error in `stoic
    /// verify --strict`.
    pub const UNCHECKED_TEST: &str = "unchecked-test";
    /// A field whose accepted (or rejected) examples report nothing verify
    /// can compare (no `+=>="…"`, `-=>="…"` or example's own): each is a
    /// pass or fail the test decides. A warning; an error in `stoic verify
    /// --strict`.
    pub const UNCHECKED_EXAMPLES: &str = "unchecked-examples";
    /// A formal rule (a limit, `!"…"`, `|v`) of a field with examples that
    /// has no witness: no accepted example inside a limit and rejected one
    /// just outside it, no rejected example holding the forbidden text, no
    /// accepted example equal to the or-value. Dropping the rule would fail
    /// no test. A warning; an error in `stoic verify --strict`.
    pub const UNTESTED_RULE: &str = "untested-rule";

    /// Every warning about what `stoic verify` can't enforce: warnings
    /// wherever a spec is compiled or locked, and errors in `stoic verify
    /// --strict`. A spec compiles without heeding them, so tools may set
    /// them apart.
    pub const ENFORCEMENT: &[&str] = &[UNCHECKED_TEST, UNCHECKED_EXAMPLES, UNTESTED_RULE];
}

impl Diagnostic {
    /// Whether it's one of the [`code::ENFORCEMENT`] warnings.
    pub fn is_enforcement(&self) -> bool {
        self.code.is_some_and(|c| code::ENFORCEMENT.contains(&c))
    }
}

impl Diagnostic {
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        Diagnostic {
            level: Level::Error,
            message: message.into(),
            span,
            code: None,
        }
    }

    pub fn warning(span: Span, message: impl Into<String>) -> Self {
        Diagnostic {
            level: Level::Warning,
            message: message.into(),
            span,
            code: None,
        }
    }

    /// The diagnostic with a stable [`code`].
    pub fn with_code(mut self, code: &'static str) -> Self {
        self.code = Some(code);
        self
    }
}

/// Maps byte offsets to lines and columns (and back).
pub struct LineIndex<'a> {
    text: &'a str,
    line_starts: Vec<usize>,
}

impl<'a> LineIndex<'a> {
    pub fn new(text: &'a str) -> Self {
        let mut line_starts = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        LineIndex { text, line_starts }
    }

    fn line_of(&self, offset: usize) -> usize {
        match self.line_starts.binary_search(&offset) {
            Ok(l) => l,
            Err(l) => l - 1,
        }
    }

    fn line_text(&self, line: usize) -> &'a str {
        let start = self.line_starts[line];
        let end = self
            .line_starts
            .get(line + 1)
            .map(|e| e - 1)
            .unwrap_or(self.text.len());
        self.text[start..end].trim_end_matches('\r')
    }

    /// Zero-based line and column counted in chars (for CLI output).
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.text.len());
        let line = self.line_of(offset);
        let col = self.text[self.line_starts[line]..offset].chars().count();
        (line, col)
    }

    /// Zero-based line and column counted in UTF-16 code units (LSP positions).
    pub fn position(&self, offset: usize) -> (u32, u32) {
        let offset = floor_char_boundary(self.text, offset.min(self.text.len()));
        let line = self.line_of(offset);
        let col: usize = self.text[self.line_starts[line]..offset]
            .chars()
            .map(char::len_utf16)
            .sum();
        (line as u32, col as u32)
    }

    /// Inverse of [`LineIndex::position`]; clamps out-of-range input.
    pub fn offset(&self, line: u32, character: u32) -> usize {
        let line = line as usize;
        if line >= self.line_starts.len() {
            return self.text.len();
        }
        let start = self.line_starts[line];
        let mut units = 0u32;
        for (i, ch) in self.line_text(line).char_indices() {
            if units >= character {
                return start + i;
            }
            units += ch.len_utf16() as u32;
        }
        start + self.line_text(line).len()
    }

    /// Render a diagnostic rustc-style with a caret line.
    pub fn render(&self, file: &str, d: &Diagnostic) -> String {
        let (line, col) = self.line_col(d.span.start);
        let src = self.line_text(line);
        let (end_line, end_col) = self.line_col(d.span.end);
        let width = if end_line == line {
            end_col.saturating_sub(col).max(1)
        } else {
            1
        };
        let level = match d.level {
            Level::Error => "error",
            Level::Warning => "warning",
        };
        let gutter = format!("{}", line + 1).len();
        format!(
            "{level}: {msg}\n{pad}--> {file}:{l}:{c}\n{pad} |\n{ln} | {src}\n{pad} | {sp}{carets}\n",
            msg = d.message,
            pad = " ".repeat(gutter),
            l = line + 1,
            c = col + 1,
            ln = line + 1,
            sp = " ".repeat(col),
            carets = "^".repeat(width),
        )
    }
}

fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_roundtrip_utf16() {
        let text = "ab\nçé𝄞x\n";
        let idx = LineIndex::new(text);
        let x = text.find('x').unwrap();
        assert_eq!(idx.position(x), (1, 4)); // 𝄞 is two UTF-16 units
        assert_eq!(idx.offset(1, 4), x);
        assert_eq!(idx.line_col(x), (1, 3));
    }

    #[test]
    fn codes_are_optional_and_serialized_only_when_set() {
        let plain = Diagnostic::error(Span::new(0, 1), "oops");
        assert_eq!(plain.code, None);
        let v = serde_json::to_value(&plain).unwrap();
        assert!(v.get("code").is_none(), "{v}");

        let coded = plain.clone().with_code(code::MISSING_FILE);
        assert_eq!(coded.code, Some("missing-file"));
        assert_eq!(coded.message, plain.message);
        let v = serde_json::to_value(&coded).unwrap();
        assert_eq!(v["code"], "missing-file");
    }
}
