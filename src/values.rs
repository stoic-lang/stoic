//! Stoic values: the notation checked values are compared in.
//!
//! A checked value (`=>="…"`) and what a test observed for it (`pass ID =
//! …`) are each read as one value, and compared as values: numbers by
//! value, strings whichever quotes they use, objects by key set. The
//! notation is Stoic's own, no programming language's:
//!
//! ```text
//! null  true  false
//! 0  -12  1.50            (no +, no exponent; 1.0 is 1, -0 is 0)
//! 'text'  "text"          (escapes \\ \' \" \n \t \uXXXX, and no others)
//! [1, 'a', null]
//! { ok: false, 'two words': 1 }   (keys bare names or strings, each once)
//! ```
//!
//! Text that isn't exactly one value (prose, `1e3`, a trailing comma) is
//! no value: the caller compares it as normalised text (see
//! [`crate::results::normalize`]).
//! [`Value`]'s `Display` is the canonical form: what a WRONG line shows,
//! and what `stoic harness`'s reporters write.

use std::fmt;

/// One value.
#[derive(Debug, Clone)]
pub enum Value {
    Null,
    Bool(bool),
    /// In canonical form: `-`, if negative and not zero, then the integer
    /// digits (no leading zero but a lone `0`), then `.` and the fraction
    /// without trailing zeros, if any is left.
    Number(String),
    String(String),
    Array(Vec<Value>),
    /// The keys in the order written; each once.
    Object(Vec<(String, Value)>),
}

impl PartialEq for Value {
    /// The same value: objects with the same keys and equal values, in
    /// any order.
    fn eq(&self, other: &Value) -> bool {
        first_difference(self, other).is_none()
    }
}

/// `text`, trimmed, as one value; `None` when it isn't exactly one.
pub fn parse(text: &str) -> Option<Value> {
    let mut p = Parser {
        chars: text.chars().collect(),
        at: 0,
    };
    let v = p.value(0)?;
    p.space();
    (p.at == p.chars.len()).then_some(v)
}

/// How deep arrays and objects may nest: deeper text is no value, rather
/// than a stack overflow.
const MAX_DEPTH: usize = 256;

struct Parser {
    chars: Vec<char>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    /// Skip whitespace, then take `c` if it's next.
    fn eat(&mut self, c: char) -> bool {
        self.space();
        if self.peek() == Some(c) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.space();
        match self.peek()? {
            '\'' | '"' => self.string().map(Value::String),
            '[' => {
                self.at += 1;
                let mut items = Vec::new();
                if self.eat(']') {
                    return Some(Value::Array(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    if self.eat(']') {
                        return Some(Value::Array(items));
                    }
                    if !self.eat(',') {
                        return None;
                    }
                }
            }
            '{' => {
                self.at += 1;
                let mut pairs: Vec<(String, Value)> = Vec::new();
                if self.eat('}') {
                    return Some(Value::Object(pairs));
                }
                loop {
                    let key = self.key()?;
                    if pairs.iter().any(|(k, _)| *k == key) || !self.eat(':') {
                        return None;
                    }
                    pairs.push((key, self.value(depth + 1)?));
                    if self.eat('}') {
                        return Some(Value::Object(pairs));
                    }
                    if !self.eat(',') {
                        return None;
                    }
                }
            }
            '-' | '0'..='9' => self.number(),
            _ => match self.name()?.as_str() {
                "null" => Some(Value::Null),
                "true" => Some(Value::Bool(true)),
                "false" => Some(Value::Bool(false)),
                _ => None,
            },
        }
    }

    /// A bare name: a letter or `_`, then letters, digits or `_`.
    fn name(&mut self) -> Option<String> {
        let start = self.at;
        if !self.peek().is_some_and(|c| c.is_alphabetic() || c == '_') {
            return None;
        }
        while self.peek().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            self.at += 1;
        }
        Some(self.chars[start..self.at].iter().collect())
    }

    fn key(&mut self) -> Option<String> {
        self.space();
        match self.peek()? {
            '\'' | '"' => self.string(),
            _ => self.name(),
        }
    }

    fn digits(&mut self) -> String {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        self.chars[start..self.at].iter().collect()
    }

    fn number(&mut self) -> Option<Value> {
        let negative = self.peek() == Some('-');
        if negative {
            self.at += 1;
        }
        let int = self.digits();
        if int.is_empty() || (int.len() > 1 && int.starts_with('0')) {
            return None;
        }
        let mut frac = String::new();
        if self.peek() == Some('.') {
            self.at += 1;
            frac = self.digits();
            if frac.is_empty() {
                return None;
            }
        }
        // `1e3`, `1x`: not a number, and not anything else either.
        if self
            .peek()
            .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.')
        {
            return None;
        }
        let frac = frac.trim_end_matches('0');
        let mut out = String::new();
        if negative && (int != "0" || !frac.is_empty()) {
            out.push('-');
        }
        out.push_str(&int);
        if !frac.is_empty() {
            out.push('.');
            out.push_str(frac);
        }
        Some(Value::Number(out))
    }

    fn string(&mut self) -> Option<String> {
        let quote = self.peek()?;
        self.at += 1;
        let mut out = String::new();
        loop {
            match self.peek()? {
                c if c == quote => {
                    self.at += 1;
                    return Some(out);
                }
                '\\' => {
                    self.at += 1;
                    let c = self.peek()?;
                    self.at += 1;
                    out.push(match c {
                        '\\' | '\'' | '"' => c,
                        'n' => '\n',
                        't' => '\t',
                        'u' => {
                            let hex: String =
                                self.chars.get(self.at..self.at + 4)?.iter().collect();
                            if !hex.chars().all(|h| h.is_ascii_hexdigit()) {
                                return None;
                            }
                            self.at += 4;
                            // A surrogate is no character on its own.
                            char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
                        }
                        _ => return None,
                    });
                }
                c => {
                    self.at += 1;
                    out.push(c);
                }
            }
        }
    }
}

/// A key written bare in canonical form: an ASCII name.
fn bare_key(key: &str) -> bool {
    let mut chars = key.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The value of `key` in an object's `pairs`.
fn get<'a>(pairs: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// `s` as a canonical string: single-quoted, escaping only `\`, `'`, a
/// newline, a tab, and the other control characters as `\u00XX`.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

impl fmt::Display for Value {
    /// The canonical form: `{ ok: false, error: 'QTY' }`, `[1, 2]`, `1.5`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => f.write_str("null"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Number(n) => f.write_str(n),
            Value::String(s) => f.write_str(&quote(s)),
            Value::Array(items) => {
                f.write_str("[")?;
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{v}")?;
                }
                f.write_str("]")
            }
            Value::Object(pairs) if pairs.is_empty() => f.write_str("{}"),
            Value::Object(pairs) => {
                f.write_str("{ ")?;
                for (i, (k, v)) in pairs.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    if bare_key(k) {
                        write!(f, "{k}: {v}")?;
                    } else {
                        write!(f, "{}: {v}", quote(k))?;
                    }
                }
                f.write_str(" }")
            }
        }
    }
}

/// One step into an array or object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Index(usize),
    Key(String),
}

/// A path as a WRONG line shows it: `.items[1].qty`, `['two words']`.
pub fn path(steps: &[Step]) -> String {
    steps
        .iter()
        .map(|s| match s {
            Step::Index(i) => format!("[{i}]"),
            Step::Key(k) if bare_key(k) => format!(".{k}"),
            Step::Key(k) => format!("[{}]", quote(k)),
        })
        .collect()
}

/// Where `expected` and `observed` first differ: `None` when they are the
/// same value, an empty path when they differ as a whole (another kind,
/// another number or string). Arrays are walked index by index, objects
/// through the expected value's keys in their order, then the keys only
/// the observed one has.
pub fn first_difference(expected: &Value, observed: &Value) -> Option<Vec<Step>> {
    let inside = |step: Step, e: &Value, o: &Value| {
        first_difference(e, o).map(|mut rest| {
            rest.insert(0, step);
            rest
        })
    };
    match (expected, observed) {
        (Value::Null, Value::Null) => None,
        (Value::Bool(a), Value::Bool(b)) if a == b => None,
        (Value::Number(a), Value::Number(b)) if a == b => None,
        (Value::String(a), Value::String(b)) if a == b => None,
        (Value::Array(a), Value::Array(b)) => {
            for i in 0..a.len().max(b.len()) {
                match (a.get(i), b.get(i)) {
                    (Some(e), Some(o)) => {
                        if let Some(p) = inside(Step::Index(i), e, o) {
                            return Some(p);
                        }
                    }
                    _ => return Some(vec![Step::Index(i)]),
                }
            }
            None
        }
        (Value::Object(a), Value::Object(b)) => {
            for (k, e) in a {
                match get(b, k) {
                    Some(o) => {
                        if let Some(p) = inside(Step::Key(k.clone()), e, o) {
                            return Some(p);
                        }
                    }
                    None => return Some(vec![Step::Key(k.clone())]),
                }
            }
            b.iter()
                .find(|(k, _)| get(a, k).is_none())
                .map(|(k, _)| vec![Step::Key(k.clone())])
        }
        _ => Some(Vec::new()),
    }
}

/// How verify compares a checked value: what's wrong with
/// `observed` for `expected`, as a WRONG line goes on after `NAME: `, or
/// `None` when they match. Two values compare as values, and a mismatch
/// shows both canonically with the path to the first difference; when
/// either side is no value they compare as normalised text (see
/// [`crate::results::normalize`]), and a mismatch says which side wasn't
/// a value when the other was.
pub fn mismatch(expected: &str, observed: &str) -> Option<String> {
    use crate::results::normalize;
    // The same text is the same value, or the same text normalised: no
    // need to read either (what most passing reports are).
    if expected == observed {
        return None;
    }
    match (parse(expected), parse(observed)) {
        (Some(e), Some(o)) => first_difference(&e, &o).map(|at| {
            let at = if at.is_empty() {
                String::new()
            } else {
                format!(" (at {})", path(&at))
            };
            format!("expected {e}, observed {o}{at}")
        }),
        (e, o) => {
            if normalize(expected) == normalize(observed) {
                return None;
            }
            let note = match (e, o) {
                (None, Some(_)) => {
                    " (the expected value isn't a Stoic value, so they were compared as text)"
                }
                (Some(_), None) => {
                    " (the observed value isn't a Stoic value, so they were compared as text)"
                }
                _ => "",
            };
            Some(format!(
                "expected {}, observed {}{note}",
                one_line(expected),
                observed.trim()
            ))
        }
    }
}

/// `expected` as a WRONG line shows it: canonical when
/// it's a value, else on one line as written.
pub fn shown(expected: &str) -> String {
    match parse(expected) {
        Some(v) => v.to_string(),
        None => one_line(expected),
    }
}

/// Whether two checked values are the same, as [`mismatch`] compares them.
pub fn same(a: &str, b: &str) -> bool {
    mismatch(a, b).is_none()
}

/// Each run of whitespace (line breaks included) as one space, trimmed.
fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `mismatch` doesn't read text that's the same on both sides: right
    /// only if every value equals itself, which this checks for each kind.
    #[test]
    fn a_value_is_never_a_mismatch_with_itself() {
        for text in [
            "null",
            "true",
            "-0",
            "1.50",
            "\"a\"",
            "[1, [2, {}]]",
            "{\"a\": 1, \"b\": [null]}",
            "{ ok: true, n: 2 }",
            "NaN",
            "not a value",
            "",
            "  x  y ",
            "[1,",
            "\"\\u00e9\"",
        ] {
            let (e, o) = (parse(text), parse(text));
            let read = match (&e, &o) {
                (Some(e), Some(o)) => first_difference(e, o).is_none(),
                _ => crate::results::normalize(text) == crate::results::normalize(text),
            };
            assert!(read, "{text:?}");
            assert_eq!(mismatch(text, text), None);
        }
    }

    fn canon(text: &str) -> String {
        parse(text)
            .unwrap_or_else(|| panic!("{text:?} isn't a value"))
            .to_string()
    }

    #[test]
    fn reads_every_kind() {
        for (text, want) in [
            ("null", "null"),
            (" true ", "true"),
            ("false", "false"),
            ("0", "0"),
            ("-0", "0"),
            ("-0.000", "0"),
            ("1.50", "1.5"),
            ("1.0", "1"),
            ("-12.340", "-12.34"),
            (
                "123456789012345678901234567890",
                "123456789012345678901234567890",
            ),
            ("'a'", "'a'"),
            ("\"it's\"", "'it\\'s'"),
            (
                r#"'\\ \' \" \n \t é \u0007 \u007F'"#,
                r#"'\\ \' " \n \t é \u0007 \u007f'"#,
            ),
            ("[]", "[]"),
            ("[ 1 ,2,[ ] ]", "[1, 2, []]"),
            ("{}", "{}"),
            (
                "{ a:1, 'b c' : \"x\", _d: null }",
                "{ a: 1, 'b c': 'x', _d: null }",
            ),
            ("{ 名前: 1 }", "{ '名前': 1 }"),
            ("{ true: 1, 'null': 2 }", "{ true: 1, null: 2 }"),
            ("{a:[{b:{}}]}", "{ a: [{ b: {} }] }"),
        ] {
            assert_eq!(canon(text), want, "{text:?}");
        }
    }

    #[test]
    fn canonical_form_reads_back_as_itself() {
        for text in [
            "{ ok: false, error: 'QTY' }",
            "[1, -2.5, 'x\\ny', null, { 'a b': [] }]",
            "'\\u0000\\u001f'",
        ] {
            assert_eq!(canon(&canon(text)), canon(text));
            assert_eq!(canon(text), text);
        }
    }

    #[test]
    fn rejects_what_isnt_one_value() {
        for text in [
            "",
            " ",
            "+1",
            "1e3",
            "1E3",
            ".5",
            "1.",
            "01",
            "-",
            "--1",
            "1.2.3",
            "NaN",
            "Infinity",
            "undefined",
            "True",
            "None",
            "nul",
            "QTY",
            "saved 3 items",
            "1 2",
            "[1,]",
            "[,]",
            "[1 2]",
            "[",
            "{a:1,}",
            "{a:1,a:2}",
            "{1:2}",
            "{a}",
            "{a:}",
            "{'a' 1}",
            "'a",
            "\"a'",
            "'\\x41'",
            "'\\u12'",
            "'\\u12G4'",
            "'\\ud800'",
            "'\\'",
            "1x",
            "1_000",
            "{ ok: false, error: QTY }",
        ] {
            assert!(parse(text).is_none(), "{text:?} read as {:?}", parse(text));
        }
        let deep = "[".repeat(MAX_DEPTH + 2) + &"]".repeat(MAX_DEPTH + 2);
        assert!(parse(&deep).is_none());
        let ok = "[".repeat(MAX_DEPTH) + &"]".repeat(MAX_DEPTH);
        assert!(parse(&ok).is_some());
    }

    #[test]
    fn equal_as_values() {
        for (a, b) in [
            ("1", "1.000"),
            ("0", "-0"),
            ("'QTY'", "\"QTY\""),
            ("'é'", "'\\u00e9'"),
            (
                "{ ok: false, error: 'QTY' }",
                "{\"error\":\"QTY\",\"ok\":false}",
            ),
            ("[{a: 1, b: [2]}]", "[{ b: [2.0], 'a': 1 }]"),
        ] {
            assert_eq!(parse(a), parse(b), "{a} vs {b}");
        }
        for (a, b) in [
            ("1", "'1'"),
            ("null", "'null'"),
            ("true", "1"),
            ("[1, 2]", "[2, 1]"),
            ("{ a: 1 }", "{ a: 1, b: null }"),
            ("'QTY'", "'qty'"),
            ("[]", "{}"),
        ] {
            assert_ne!(parse(a), parse(b), "{a} vs {b}");
        }
    }

    #[test]
    fn says_where_they_first_differ() {
        let at = |a: &str, b: &str| {
            first_difference(&parse(a).unwrap(), &parse(b).unwrap()).map(|p| path(&p))
        };
        assert_eq!(at("1", "1"), None);
        assert_eq!(at("1", "2"), Some(String::new()));
        assert_eq!(at("[1]", "{ a: 1 }"), Some(String::new()));
        assert_eq!(at("{ a: 1, b: 2 }", "{ b: 3, a: 1 }"), Some(".b".into()));
        assert_eq!(at("{ a: 1, b: 2 }", "{ b: 3 }"), Some(".a".into()));
        assert_eq!(at("{ a: 1 }", "{ z: 0, a: 1, y: 0 }"), Some(".z".into()));
        assert_eq!(at("[1, 2, 3]", "[1, 2]"), Some("[2]".into()));
        assert_eq!(at("[1]", "[1, 2]"), Some("[1]".into()));
        assert_eq!(
            at("{ x: [{ 'a b': 1 }] }", "{ x: [{ 'a b': 2 }] }"),
            Some(".x[0]['a b']".into())
        );
    }

    #[test]
    fn mismatch_lines() {
        assert_eq!(mismatch("{ ok: false }", "{\"ok\":false}"), None);
        assert_eq!(mismatch("saved 3  items", "saved 3 items"), None);
        assert_eq!(
            mismatch("{ok:false,error:'QTY'}", "{error:\"STOCK\",ok:false}").unwrap(),
            "expected { ok: false, error: 'QTY' }, observed { error: 'STOCK', ok: false } (at .error)"
        );
        assert_eq!(
            mismatch("QTY", "'QTY'").unwrap(),
            "expected QTY, observed 'QTY' (the expected value isn't a Stoic value, so they were compared as text)"
        );
        assert_eq!(
            mismatch("1", " 1e0 ").unwrap(),
            "expected 1, observed 1e0 (the observed value isn't a Stoic value, so they were compared as text)"
        );
        assert_eq!(
            mismatch("a b", "a c").unwrap(),
            "expected a b, observed a c"
        );
        assert!(same("1.0", "1"));
        assert!(same("{a:1}", "{ a:1 }"));
        assert!(!same("'1'", "1"));
    }
}
