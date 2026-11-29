//! Positions and edits: LSP `line`/`character` pairs to byte offsets and
//! back, in the encoding agreed at `initialize`, over line starts that each
//! open document keeps and updates per edit instead of rescanning.

use std::borrow::Cow;

use serde_json::Value;

use crate::span::Span;

/// What a position's `character` counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    /// Bytes: the server's own offsets, so nothing to convert.
    Utf8,
    /// UTF-16 code units: the protocol's default, which every client supports.
    #[default]
    Utf16,
}

impl Encoding {
    /// The one to use for a client's `initialize` params: utf-8 if its
    /// `general.positionEncodings` offers it, else utf-16 (mandatory).
    pub fn negotiate(params: &Value) -> Encoding {
        let offered = params["capabilities"]["general"]["positionEncodings"]
            .as_array()
            .is_some_and(|l| l.iter().any(|e| e == "utf-8"));
        if offered {
            Encoding::Utf8
        } else {
            Encoding::Utf16
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "utf-8",
            Encoding::Utf16 => "utf-16",
        }
    }
}

/// Where each line of a text starts, and whether the text is all ASCII
/// (then every encoding's `character` is a byte count).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lines {
    starts: Vec<usize>,
    /// True only if the text is ASCII (false may be stale-conservative
    /// after an edit removed the last non-ASCII character).
    ascii: bool,
}

impl Lines {
    pub fn new(text: &str) -> Lines {
        let mut starts = vec![0];
        starts.extend(newlines(text.as_bytes(), 0));
        Lines {
            starts,
            ascii: text.is_ascii(),
        }
    }

    /// Update for `text[start..end]` having been replaced by `new`.
    pub fn edit(&mut self, start: usize, end: usize, new: &str) {
        // Starts in (start, end] came from line breaks in the old range.
        let first = self.starts.partition_point(|&s| s <= start);
        let last = self.starts.partition_point(|&s| s <= end);
        let delta = new.len() as isize - (end - start) as isize;
        let added: Vec<usize> = newlines(new.as_bytes(), start).collect();
        self.starts.splice(first..last, added.iter().copied());
        for s in &mut self.starts[first + added.len()..] {
            *s = (*s as isize + delta) as usize;
        }
        self.ascii &= new.is_ascii();
    }
}

/// Offsets just past each `\n` in `bytes`, shifted by `base`.
fn newlines(bytes: &[u8], base: usize) -> impl Iterator<Item = usize> + '_ {
    bytes
        .iter()
        .enumerate()
        .filter(|&(_, &b)| b == b'\n')
        .map(move |(i, _)| base + i + 1)
}

/// A text with its line starts, converting positions in one encoding.
pub struct Index<'a> {
    text: &'a str,
    lines: Cow<'a, Lines>,
    encoding: Encoding,
}

impl<'a> Index<'a> {
    /// For a text whose lines are already known (an open document).
    pub fn with(text: &'a str, lines: &'a Lines, encoding: Encoding) -> Index<'a> {
        debug_assert_eq!(lines.starts, Lines::new(text).starts);
        Index {
            text,
            lines: Cow::Borrowed(lines),
            encoding,
        }
    }

    /// For any other text (another file, read for a definition).
    pub fn new(text: &'a str, encoding: Encoding) -> Index<'a> {
        Index {
            text,
            lines: Cow::Owned(Lines::new(text)),
            encoding,
        }
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    fn line_of(&self, offset: usize) -> usize {
        self.lines.starts.partition_point(|&s| s <= offset) - 1
    }

    /// Line `line`'s text, without its line break (`\n` or `\r\n`).
    fn line_text(&self, line: usize) -> &'a str {
        let start = self.lines.starts[line];
        let end = self
            .lines
            .starts
            .get(line + 1)
            .map_or(self.text.len(), |e| e - 1);
        self.text[start..end].trim_end_matches('\r')
    }

    /// Zero-based line and character of a byte offset (clamped to the text,
    /// and to the start of a character it falls inside).
    pub fn position(&self, offset: usize) -> (u32, u32) {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        let line = self.line_of(offset);
        let before = &self.text[self.lines.starts[line]..offset];
        let character = if self.encoding == Encoding::Utf8 || self.lines.ascii || before.is_ascii()
        {
            before.len()
        } else {
            before.chars().map(char::len_utf16).sum()
        };
        (line as u32, character as u32)
    }

    /// The byte offset of a position. A line past the last is the end of the
    /// text, a character past the line's end is its end (before the line
    /// break), and one inside a character is that character's end.
    pub fn offset(&self, line: u32, character: u32) -> usize {
        let line = line as usize;
        if line >= self.lines.starts.len() {
            return self.text.len();
        }
        let start = self.lines.starts[line];
        let text = self.line_text(line);
        let character = character as usize;
        if self.encoding == Encoding::Utf8 || self.lines.ascii || text.is_ascii() {
            let mut at = character.min(text.len());
            while !text.is_char_boundary(at) {
                at += 1;
            }
            return start + at;
        }
        let mut units = 0;
        for (i, ch) in text.char_indices() {
            if units >= character {
                return start + i;
            }
            units += ch.len_utf16();
        }
        start + text.len()
    }

    /// An LSP `Position` object's offset (missing or bad parts are 0, huge
    /// ones saturate).
    pub fn offset_of(&self, pos: &Value) -> usize {
        let part = |v: &Value| {
            v.as_u64()
                .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
        };
        self.offset(part(&pos["line"]), part(&pos["character"]))
    }

    /// [`Index::range`], written as JSON text onto `out`.
    pub fn push_range(&self, out: &mut String, span: Span) {
        use std::fmt::Write;
        let (sl, sc) = self.position(span.start);
        let (el, ec) = self.position(span.end);
        let _ = write!(
            out,
            r#"{{"start":{{"line":{sl},"character":{sc}}},"end":{{"line":{el},"character":{ec}}}}}"#
        );
    }

    /// An LSP `Range` object for `span`.
    pub fn range(&self, span: Span) -> Value {
        let (sl, sc) = self.position(span.start);
        let (el, ec) = self.position(span.end);
        serde_json::json!({
            "start": { "line": sl, "character": sc },
            "end": { "line": el, "character": ec },
        })
    }
}

/// `s` as a JSON string, onto `out`: `"` and `\` escaped, control
/// characters as `\n`, `\r`, `\t` or `\u00XX`, everything else as is.
pub fn push_str(out: &mut String, s: &str) {
    use std::fmt::Write;
    out.reserve(s.len() + 2);
    out.push('"');
    let mut plain = 0;
    for (i, b) in s.bytes().enumerate() {
        let escaped = match b {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0..0x20 => "",
            _ => continue,
        };
        out.push_str(&s[plain..i]);
        if escaped.is_empty() {
            let _ = write!(out, "\\u{b:04x}");
        } else {
            out.push_str(escaped);
        }
        plain = i + 1;
    }
    out.push_str(&s[plain..]);
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strings_are_written_as_json_reads_them() {
        for s in [
            "",
            "plain",
            "q\"uote\\",
            "tab\tnl\nr\r",
            "\u{1}\u{1f}",
            "é😀 `x`",
            "\u{7f}",
        ] {
            let mut out = String::new();
            push_str(&mut out, s);
            assert_eq!(serde_json::from_str::<String>(&out).unwrap(), s, "{out}");
        }
    }

    #[test]
    fn utf16_counts_code_units_and_utf8_bytes() {
        let text = "ab\nçé𝄞x\r\nend";
        let x = text.find('x').unwrap();
        let lines = Lines::new(text);
        let u16 = Index::with(text, &lines, Encoding::Utf16);
        assert_eq!(u16.position(x), (1, 4)); // 𝄞 is two units
        assert_eq!(u16.offset(1, 4), x);
        // Inside 𝄞's pair: that character's end.
        assert_eq!(u16.offset(1, 3), x);
        // Past the line's end: before `\r\n`.
        assert_eq!(u16.offset(1, 99), x + 1);
        assert_eq!(u16.offset(9, 0), text.len());
        let u8 = Index::with(text, &lines, Encoding::Utf8);
        assert_eq!(u8.position(x), (1, 8));
        assert_eq!(u8.offset(1, 8), x);
        // A byte inside é: its end.
        assert_eq!(u8.offset(1, 3), text.find('é').unwrap() + 2);
        // An offset inside a character is clamped to its start.
        assert_eq!(u16.position(x - 1), (1, 2));
    }

    #[test]
    fn negotiation_prefers_utf8_when_offered() {
        let offer = |l: Value| json!({ "capabilities": { "general": { "positionEncodings": l } } });
        assert_eq!(Encoding::negotiate(&json!({})), Encoding::Utf16);
        assert_eq!(
            Encoding::negotiate(&offer(json!(["utf-16", "utf-8"]))),
            Encoding::Utf8
        );
        assert_eq!(
            Encoding::negotiate(&offer(json!(["utf-32"]))),
            Encoding::Utf16
        );
    }

    #[test]
    fn edits_keep_line_starts_as_a_rescan_would() {
        let mut text = String::from("one\ntwo\r\nthree\n\nfour");
        let mut lines = Lines::new(&text);
        // A small deterministic generator: no dependency for randomness.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        let pieces = ["", "x", "\n", "a\nb", "\r\n", "é\n😀", "\n\n"];
        for _ in 0..2000 {
            let mut a = next(text.len() + 1);
            let mut b = next(text.len() + 1);
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            while !text.is_char_boundary(a) {
                a -= 1;
            }
            while !text.is_char_boundary(b) {
                b += 1;
            }
            let new = pieces[next(pieces.len())];
            text.replace_range(a..b, new);
            lines.edit(a, b, new);
            assert_eq!(lines.starts, Lines::new(&text).starts, "{text:?}");
            assert!(!lines.ascii || text.is_ascii());
        }
    }
}
