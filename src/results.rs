//! Test results in Stoic's own format: one line per test, named by its ID.
//!
//! ```text
//! # results.txt
//! pass ada_signs_up
//! fail spaces_rejected: shows no error
//! skip gmail_rejected: waiting on the mail stub
//! ```
//!
//! The implementation's tests write this file, in whatever language they're
//! in. Stoic doesn't know or care which test runner produced it: an ID is
//! matched exactly, never by prefix or naming convention. The format is
//! strict: blank lines and `#` comments are allowed, any other line must be
//! `pass`, `fail`, `skip` or `dispute`, then an ID, then optionally `:
//! message` (or an observed value, below). A `dispute` needs its message:
//! why the test, or the spec, looks wrong or impossible.
//! Anything else is an error with its line number, so a garbled or truncated
//! file never verifies.
//!
//! The same ID may be reported more than once: a test that ran twice, or
//! several results files whose runs overlap. The worst report counts, in
//! the order dispute > fail > skip > pass (see [`worst`]): a `dispute`
//! anywhere makes the test DISPUTED, otherwise a `fail` anywhere makes it
//! FAILED, otherwise a `skip` anywhere makes it SKIPPED, and it passes only
//! when every report of it is a `pass`.
//!
//! ```text
//! dispute fee_rounding: the ticket says round half up; the spec says half even
//! ```
//!
//! A dispute is the legitimate exit for a test that looks wrong or
//! impossible: it never passes, but verify lists it first and counts it
//! apart, for an owner to settle, so the test needn't be weakened or
//! skipped to get past it.
//!
//! A test with checked values (`=>="…"`, `=>total="…"`) also reports what
//! it observed, after `=`, to the end of the line, one line per value:
//!
//! ```text
//! pass merge_cap = { ok: false, error: 'QTY' }
//! pass checkout total = 1800
//! pass checkout cycles = 1
//! ```
//!
//! `stoic verify` compares each with the locked value as a Stoic value
//! (see [`crate::values`]), or after [`normalize`] when either isn't one.

use std::fmt;

/// One reported outcome. The same ID may appear more than once; the
/// [`worst`] report counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    pub name: String,
    pub status: Status,
    /// `pass ID = …` / `pass ID total = …`: a value the test observed.
    pub observed: Option<Observed>,
}

/// What a test observed for one of its checked values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observed {
    /// `total` in `pass checkout total = 1800`; `None` for `pass ID = …`.
    pub label: Option<String>,
    /// Everything after the `=`, trimmed.
    pub value: String,
}

/// A value as it's compared: trimmed, and each run of whitespace dropped,
/// except between two word characters (letters and digits in any script,
/// and `_`), where it becomes one space. So `{ ok: false }` equals
/// `{ok:false}`, but `'Q TY'` isn't `'QTY'`. Nothing else is interpreted:
/// quotes, case and punctuation compare as written. Verify compares this
/// way only when a side isn't a Stoic value (see [`crate::values`]).
pub fn normalize(value: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(value.len());
    let mut gap = false;
    for c in value.trim().chars() {
        if c.is_whitespace() {
            gap = true;
            continue;
        }
        if gap && out.chars().next_back().is_some_and(word) && word(c) {
            out.push(' ');
        }
        gap = false;
        out.push(c);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Passed,
    Failed(String),
    Skipped(String),
    /// `dispute ID: why`: the test, or the spec, looks wrong or impossible.
    Disputed(String),
}

impl Status {
    /// Precedence when one ID is reported several times: higher wins.
    fn severity(&self) -> u8 {
        match self {
            Status::Passed => 0,
            Status::Skipped(_) => 1,
            Status::Failed(_) => 2,
            Status::Disputed(_) => 3,
        }
    }
}

/// The status that counts for an ID reported with each of `statuses`:
/// dispute > fail > skip > pass, and among equals the first reported (so its message
/// is the one shown). `None` when there are none.
pub fn worst<'a>(statuses: impl IntoIterator<Item = &'a Status>) -> Option<&'a Status> {
    statuses.into_iter().fold(None, |best, s| match best {
        Some(b) if b.severity() >= s.severity() => Some(b),
        _ => Some(s),
    })
}

/// A line that isn't a valid result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultsError {
    /// 1-based.
    pub line: usize,
    pub message: String,
}

impl fmt::Display for ResultsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

/// Read a results file. Fails on the first line that isn't a result.
pub fn parse(text: &str) -> Result<Vec<Case>, ResultsError> {
    parse_bytes(text.as_bytes())
}

/// Read a results file as it is on disk. Fails on the first line that isn't
/// a result, a line that isn't UTF-8 among them (`line 2: not valid UTF-8`),
/// so a garbled byte names its line and the file still proves nothing.
pub fn parse_bytes(bytes: &[u8]) -> Result<Vec<Case>, ResultsError> {
    let mut cases = Vec::new();
    // Lines as `str::lines` splits them: at `\n`, less a `\r` before it.
    for (i, raw) in bytes.split(|&b| b == b'\n').enumerate() {
        let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
        let err = |message: String| ResultsError {
            line: i + 1,
            message,
        };
        let line = std::str::from_utf8(raw).map_err(|_| err("not valid UTF-8".into()))?;
        if let Some(case) = parse_line(line.trim()).map_err(err)? {
            cases.push(case);
        }
    }
    Ok(cases)
}

/// One trimmed line: `None` for a blank line or a comment, or why it isn't
/// a result.
fn parse_line(line: &str) -> Result<Option<Case>, String> {
    if line.is_empty() || line.starts_with('#') {
        return Ok(None);
    }
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    // A line that doesn't start with a status isn't a result at all, so
    // say that before anything about what follows it.
    if !matches!(word, "pass" | "fail" | "skip" | "dispute") {
        return Err(format!(
            "expected `pass`, `fail`, `skip` or `dispute`, found `{word}`"
        ));
    }
    let rest = rest.trim_start();
    // The ID runs to the first whitespace, `:` or `=`; a message may
    // follow `:`, an observed value `=` (after a label, maybe).
    let id_end = rest
        .find(|c: char| c.is_whitespace() || c == ':' || c == '=')
        .unwrap_or(rest.len());
    let (id, after) = rest.split_at(id_end);
    let after = after.trim_start();
    let label_end = after
        .find(|c: char| !crate::lexer::is_ident_char(c))
        .unwrap_or(after.len());
    let (label, past_label) = after.split_at(label_end);
    let mut observed = None;
    let message = match after.strip_prefix(':') {
        Some(m) => m.trim().to_string(),
        None if after.is_empty() => String::new(),
        None => match past_label.trim_start().strip_prefix('=') {
            Some(value) => {
                observed = Some(Observed {
                    label: (!label.is_empty()).then(|| label.to_string()),
                    value: value.trim().to_string(),
                });
                String::new()
            }
            None => {
                return Err(format!(
                    "expected `:` before the message after `{id}`, found `{after}`"
                ));
            }
        },
    };
    if id.is_empty() {
        return Err(format!(
            "`{word}` needs a test ID, like `{word} ada_signs_up`"
        ));
    }
    if word == "dispute" && (message.is_empty() || observed.is_some()) {
        return Err(format!(
            "`dispute` needs a reason, like `dispute {id}: why the test looks wrong`"
        ));
    }
    let status = match word {
        "pass" => Status::Passed,
        "dispute" => Status::Disputed(message),
        "fail" => Status::Failed(if message.is_empty() {
            "failed".into()
        } else {
            message
        }),
        _ => Status::Skipped(if message.is_empty() {
            "skipped".into()
        } else {
            message
        }),
    };
    Ok(Some(Case {
        name: id.to_string(),
        status,
        observed,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(name: &str, status: Status) -> Case {
        Case {
            name: name.into(),
            status,
            observed: None,
        }
    }

    fn observed(label: Option<&str>, value: &str) -> Option<Observed> {
        Some(Observed {
            label: label.map(String::from),
            value: value.into(),
        })
    }

    #[test]
    fn observed_values_follow_an_equals_sign() {
        let text = "\
pass merge_cap = { ok: false, error: 'QTY' }
pass checkout total = 1800
pass checkout cycles=1
pass tight=x: y # z
pass empty =
fail checkout total = 1700
pass plain
";
        let got: Vec<(String, Option<Observed>)> = parse(text)
            .unwrap()
            .into_iter()
            .map(|c| (c.name, c.observed))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "merge_cap".into(),
                    observed(None, "{ ok: false, error: 'QTY' }")
                ),
                ("checkout".into(), observed(Some("total"), "1800")),
                ("checkout".into(), observed(Some("cycles"), "1")),
                // The value runs to the end of the line: `:` and `#` are in it.
                ("tight".into(), observed(None, "x: y # z")),
                ("empty".into(), observed(None, "")),
                ("checkout".into(), observed(Some("total"), "1700")),
                ("plain".into(), None),
            ]
        );
        // A `fail` with a value is still a fail.
        assert_eq!(
            parse("fail t = 1\n").unwrap()[0].status,
            Status::Failed("failed".into())
        );
        // A message's `=` is just text.
        assert_eq!(
            parse("fail t: a = b\n").unwrap()[0],
            Case {
                name: "t".into(),
                status: Status::Failed("a = b".into()),
                observed: None,
            }
        );
        // A label with no `=` is still an error, as any stray word was.
        let e = parse("pass t total\n").unwrap_err();
        assert_eq!(
            e.message,
            "expected `:` before the message after `t`, found `total`"
        );
        assert!(parse("pass t a b = 1\n").is_err());
    }

    #[test]
    fn values_compare_with_whitespace_normalised() {
        for (a, b) in [
            ("{ ok: false, error: 'QTY' }", "{ok:false,error:'QTY'}"),
            ("  1800 ", "1800"),
            ("a  \t b", "a b"),
            ("[1, -1]", "[1,-1]"),
            ("line one\nline two", "line one line two"),
            ("日本 語", "日本\u{3000}語"),
        ] {
            assert_eq!(normalize(a), normalize(b), "{a:?} vs {b:?}");
        }
        for (a, b) in [
            ("'Q TY'", "'QTY'"),
            ("ab", "a b"),
            ("'QTY'", "\"QTY\""),
            ("True", "true"),
            ("1800", "1,800"),
        ] {
            assert_ne!(normalize(a), normalize(b), "{a:?} vs {b:?}");
        }
        assert_eq!(normalize(" { a :  b_c  d } "), "{a:b_c d}");
    }

    #[test]
    fn reads_pass_fail_and_skip() {
        let text = "\
# results from the signup suite

pass ada_signs_up
fail spaces_rejected: shows no error
skip gmail_rejected: waiting on the mail stub
fail bare
skip   later
pass   padded_id   :   a note on a pass is allowed
";
        assert_eq!(
            parse(text).unwrap(),
            vec![
                case("ada_signs_up", Status::Passed),
                case("spaces_rejected", Status::Failed("shows no error".into())),
                case(
                    "gmail_rejected",
                    Status::Skipped("waiting on the mail stub".into())
                ),
                case("bare", Status::Failed("failed".into())),
                case("later", Status::Skipped("skipped".into())),
                case("padded_id", Status::Passed),
            ]
        );
    }

    #[test]
    fn a_dispute_says_why() {
        assert_eq!(
            parse("dispute fee500: the ticket says 45\ndispute   t :  spaced  \n").unwrap(),
            vec![
                case("fee500", Status::Disputed("the ticket says 45".into())),
                case("t", Status::Disputed("spaced".into())),
            ]
        );
        for text in ["dispute t\n", "dispute t:\n", "dispute t = 5\n"] {
            assert_eq!(
                parse(text).unwrap_err().message,
                "`dispute` needs a reason, like `dispute t: why the test looks wrong`",
                "{text:?}"
            );
        }
        assert_eq!(
            parse("dispute\n").unwrap_err().message,
            "`dispute` needs a test ID, like `dispute ada_signs_up`"
        );
    }

    #[test]
    fn ids_are_taken_verbatim() {
        // Unicode IDs (non-ASCII example values keep their letters) and
        // messages with colons of their own.
        let cases = parse("pass form_u_accepts_日本\nfail x: expected a: got b\n").unwrap();
        assert_eq!(cases[0].name, "form_u_accepts_日本");
        assert_eq!(cases[1].status, Status::Failed("expected a: got b".into()));
    }

    #[test]
    fn anything_else_is_an_error_with_its_line() {
        for (text, line, needle) in [
            (
                "pass a\nok b\n",
                2,
                "expected `pass`, `fail`, `skip` or `dispute`, found `ok`",
            ),
            ("PASS a\n", 1, "found `PASS`"),
            ("pass\n", 1, "`pass` needs a test ID"),
            ("fail : boom\n", 1, "`fail` needs a test ID"),
            (
                "pass a b\n",
                1,
                "expected `:` before the message after `a`, found `b`",
            ),
            (
                "<testcase name=\"a\"/>\n",
                1,
                "expected `pass`, `fail`, `skip` or `dispute`",
            ),
            // The status comes first, before what follows it.
            (
                "second\n",
                1,
                "expected `pass`, `fail`, `skip` or `dispute`, found `second`",
            ),
            (
                "ok a b\n",
                1,
                "expected `pass`, `fail`, `skip` or `dispute`, found `ok`",
            ),
            ("done: a\n", 1, "found `done:`"),
        ] {
            let e = parse(text).unwrap_err();
            assert_eq!(e.line, line, "{text:?}");
            assert!(e.message.contains(needle), "{text:?}: {e}");
        }
    }

    #[test]
    fn a_repeated_id_counts_its_worst_report() {
        let pass = Status::Passed;
        let skip = |m: &str| Status::Skipped(m.into());
        let fail = |m: &str| Status::Failed(m.into());
        let cases: Vec<(Vec<Status>, Option<Status>)> = vec![
            (vec![], None),
            (vec![pass.clone(), pass.clone()], Some(pass.clone())),
            // fail > skip > pass, in whatever order they're reported.
            (vec![pass.clone(), skip("s")], Some(skip("s"))),
            (vec![skip("s"), pass.clone()], Some(skip("s"))),
            (vec![pass.clone(), fail("f")], Some(fail("f"))),
            (vec![fail("f"), skip("s")], Some(fail("f"))),
            (vec![skip("s"), pass.clone(), fail("f")], Some(fail("f"))),
            // Among equals, the first reported keeps its message.
            (vec![fail("first"), fail("second")], Some(fail("first"))),
            (vec![skip("first"), skip("second")], Some(skip("first"))),
            // A dispute counts over everything else.
            (
                vec![fail("f"), Status::Disputed("d".into()), pass.clone()],
                Some(Status::Disputed("d".into())),
            ),
        ];
        for (statuses, want) in cases {
            assert_eq!(worst(&statuses).cloned(), want, "{statuses:?}");
        }
    }

    #[test]
    fn bytes_that_arent_utf8_name_their_line() {
        let e = parse_bytes(b"pass a\r\npass \xff\npass b\n").unwrap_err();
        assert_eq!(e.to_string(), "line 2: not valid UTF-8");
        // The first bad line is the one reported, whatever is wrong with it.
        let e = parse_bytes(b"ok a\npass \xff\n").unwrap_err();
        assert_eq!(e.line, 1);
        let e = parse_bytes(b"# \xfe comment\n").unwrap_err();
        assert_eq!(e.line, 1);
        // Lines split as `str::lines` does: CRLF and a missing last newline.
        assert_eq!(
            parse_bytes(b"pass a\r\nfail b: x\r\n\r\nskip c").unwrap(),
            parse("pass a\r\nfail b: x\r\n\r\nskip c").unwrap()
        );
        assert_eq!(parse_bytes(b"pass a\r\nskip c").unwrap().len(), 2);
    }

    #[test]
    fn empty_input_is_no_results() {
        assert_eq!(parse("").unwrap(), vec![]);
        assert_eq!(parse("# nothing ran\n\n").unwrap(), vec![]);
    }
}
