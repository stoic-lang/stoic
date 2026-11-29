//! `stoic review --as OWNER`: the owner's side of the owner gate (see
//! [`crate::segments`]). A ticket can legitimately touch what an owner
//! holds; the implementer can't relock it, so it reports `dispute ID: why`
//! or leaves WRONG lines. [`pending`] says what waits for the owner in its
//! own segments, and [`accept`] and [`rewrite`] take a test's observed
//! values into the spec's source, which the owner then relocks as itself.
//! Nothing here changes what the gate allows: the relock is `stoic lock
//! --as OWNER`'s.

use crate::ast::Node;
use crate::checks::Check;
use crate::lock::{self, Built, Case, Lock, LockedTest, Outcome, Status, ValueChange};
use crate::segments::{self, Fresh, Layout, Segments};

/// What waits for an owner's decision, in its segments only.
#[derive(Debug, Default)]
pub struct Pending {
    /// Each change since the lock that a relock as anyone else would
    /// refuse because it is the owner's (see [`segments::held_changes`]).
    pub changes: Vec<String>,
    /// Each checked value of the owner's tests that changed since the lock.
    pub values: Vec<ValueChange>,
    /// The owner's tests the results dispute.
    pub disputes: Vec<Waiting>,
    /// The owner's tests that passed with other values than the spec's.
    pub wrong: Vec<Waiting>,
}

/// One of the owner's tests a result asks about.
#[derive(Debug)]
pub struct Waiting {
    pub id: String,
    /// The dispute's reason, or each WRONG line (`ID: expected …`).
    pub said: Vec<String>,
    /// What the spec checks now (see [`expects`]).
    pub expects: String,
    /// What the lock checks, when it has the test; else `expects`.
    pub locked: String,
    /// `FILE:LINE`, where the test starts.
    pub at: String,
}

impl Pending {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
            && self.values.is_empty()
            && self.disputes.is_empty()
            && self.wrong.is_empty()
    }

    /// Whether a relock would change anything of the owner's.
    pub fn changed(&self) -> bool {
        !self.changes.is_empty() || !self.values.is_empty()
    }

    /// `2 CHANGE, 1 VALUE, 1 WRONG`: each kind listed (WRONG by line).
    pub fn counts(&self) -> String {
        let wrong: usize = self.wrong.iter().map(|w| w.said.len()).sum();
        [
            ("CHANGE", self.changes.len()),
            ("VALUE", self.values.len()),
            ("DISPUTE", self.disputes.len()),
            ("WRONG", wrong),
        ]
        .iter()
        .filter(|(_, n)| *n > 0)
        .map(|(k, n)| format!("{n} {k}"))
        .collect::<Vec<_>>()
        .join(", ")
    }
}

/// What test `t` checks, for a reader: `expects = V` for one unlabelled
/// value, `expects L = V, M = W` for labelled ones (each canonical when it
/// is a Stoic value), or its summary when it checks none.
pub fn expects(t: &LockedTest) -> String {
    if t.checks.is_empty() {
        return t.summary.clone();
    }
    let each: Vec<String> = t
        .checks
        .iter()
        .map(|c| match &c.label {
            Some(l) => format!("{l} = {}", crate::values::shown(&c.value)),
            None => format!("= {}", crate::values::shown(&c.value)),
        })
        .collect();
    format!("expects {}", each.join(", "))
}

/// Whether `t` (as `layout` places it) is in a segment `owner` holds.
fn holds(layout: &Layout, segs: &Segments, owner: &str, t: &LockedTest) -> bool {
    layout
        .test_segment(segs, t)
        .is_some_and(|s| s.holder() == Some(owner))
}

/// What waits for `owner` in its segments of `segs`: `built` (the specs
/// `old` covers, compiled now) against `old`, and the reported `cases`.
pub fn pending(old: &Lock, built: &Built, segs: &Segments, owner: &str, cases: &[Case]) -> Pending {
    let test_lines: Vec<usize> = built.lines.iter().map(|l| l.test).collect();
    let fresh = Fresh {
        lock: &built.lock,
        def_lines: &built.def_lines,
        test_lines: &test_lines,
    };
    let mut out = Pending {
        changes: segments::held_changes(old, &fresh, segs, owner),
        ..Pending::default()
    };
    let layout = Layout::new(&[&built.lock, old]);
    let locked = |id: &str| old.tests.iter().find(|t| t.id == id);
    let none = lock::TestLines::default();
    for (i, t) in built.lock.tests.iter().enumerate() {
        if !holds(&layout, segs, owner, t) {
            continue;
        }
        if let Some(o) = locked(&t.id) {
            let at = built.lines.get(i).unwrap_or(&none);
            out.values.extend(lock::value_changes(
                &t.id, &o.checks, &t.checks, &t.file, at,
            ));
        }
    }
    let (results, _) = lock::outcomes(&built.lock.tests, cases);
    for (i, (t, outcome)) in results.iter().enumerate() {
        if !holds(&layout, segs, owner, t) {
            continue;
        }
        let said = match outcome {
            Outcome::Disputed(why) => vec![why.clone()],
            Outcome::Wrong(lines) => lines.clone(),
            _ => continue,
        };
        let now = expects(t);
        let waiting = Waiting {
            id: t.id.clone(),
            said,
            locked: locked(&t.id).map_or(now.clone(), expects),
            expects: now,
            at: format!("{}:{}", t.file, built.lines.get(i).map_or(0, |l| l.test)),
        };
        match outcome {
            Outcome::Disputed(_) => out.disputes.push(waiting),
            _ => out.wrong.push(waiting),
        }
    }
    out
}

/// A test whose observed values [`accept`] takes into the spec.
#[derive(Debug)]
pub struct Accepted {
    pub id: String,
    /// Its file, relative to the lock's folder.
    pub file: String,
    /// Each checked value to rewrite: its label, and the value to write.
    pub values: Vec<(Option<String>, String)>,
    /// The same, as `NAME: OLD -> NEW (FILE:LINE)`.
    pub changes: Vec<ValueChange>,
    /// Whether its own part is as `old` locked it: then a change to it
    /// came only through what it tests.
    pub own_as_locked: bool,
}

/// What accepting test `id`'s observed values in `cases` means for
/// `owner`: each checked value they report otherwise than the spec, to be
/// written as observed; or why it can't be, a message for `error: `.
/// `lock_name` is how the lock is named.
pub fn accept(
    old: &Lock,
    built: &Built,
    segs: &Segments,
    owner: &str,
    cases: &[Case],
    id: &str,
    lock_name: &str,
) -> Result<Accepted, String> {
    let Some(i) = built.lock.tests.iter().position(|t| t.id == id) else {
        return Err(format!(
            "`{id}` isn't a test of the specs {lock_name} covers"
        ));
    };
    let t = &built.lock.tests[i];
    let was = old.tests.iter().find(|o| o.id == id);
    // The owner's in the spec now, and in the lock: a test rebound into
    // the owner's segment isn't the owner's to rewrite.
    let now = Layout::new(&[&built.lock, old]);
    let then = Layout::new(&[old]);
    let segments = [
        Some(now.test_segment(segs, t)),
        was.map(|o| then.test_segment(segs, o)),
    ];
    for seg in segments.into_iter().flatten() {
        if seg.and_then(|s| s.holder()) != Some(owner) {
            return Err(format!(
                "`{id}` isn't {owner}'s to accept: it's in {}",
                segments::who(seg)
            ));
        }
    }
    // What its `pass` lines observed, by label.
    let observed: Vec<&crate::results::Observed> = cases
        .iter()
        .filter(|c| c.name == id && c.status == Status::Passed)
        .filter_map(|c| c.observed.as_ref())
        .collect();
    let mut values = Vec::new();
    let mut changes = Vec::new();
    let none = lock::TestLines::default();
    let lines = built.lines.get(i).unwrap_or(&none);
    for (k, check) in t.checks.iter().enumerate() {
        let name = check.name(id);
        let mut seen: Vec<&str> = Vec::new();
        for o in observed.iter().filter(|o| o.label == check.label) {
            if !seen.iter().any(|s| crate::values::same(s, &o.value)) {
                seen.push(&o.value);
            }
        }
        let value = match seen.as_slice() {
            [] => {
                return Err(format!(
                    "`{name}` has no observed value in the results: only a `pass` line with ` = \
                     VALUE` reports one"
                ));
            }
            [one] => *one,
            many => {
                return Err(format!(
                    "`{name}` was reported with different values ({}), so none is accepted",
                    many.join("; ")
                ));
            }
        };
        if crate::values::same(&check.value, value) {
            continue;
        }
        let written = crate::values::shown(value);
        changes.push(ValueChange {
            name,
            old: Some(check.value.clone()),
            new: Some(written.clone()),
            file: t.file.clone(),
            line: lines.checks.get(k).copied().unwrap_or(lines.test),
        });
        values.push((check.label.clone(), written));
    }
    if values.is_empty() {
        return Err(format!(
            "`{id}` already reports what its spec checks: nothing to accept"
        ));
    }
    // With the values rewritten, its `pass` lines must pass.
    let mut tests = built.lock.tests.clone();
    for (label, v) in &values {
        if let Some(c) = tests[i].checks.iter_mut().find(|c| &c.label == label) {
            *c = Check {
                label: label.clone(),
                value: v.clone(),
            };
        }
    }
    let passes: Vec<Case> = cases
        .iter()
        .filter(|c| c.name == id && c.status == Status::Passed)
        .cloned()
        .collect();
    let (results, _) = lock::outcomes(&tests, &passes);
    match &results[i].1 {
        Outcome::Passed(_) => {}
        Outcome::Wrong(lines) => {
            return Err(format!(
                "`{id}` still wouldn't pass with what it observed: {}",
                lines.first().map_or("", String::as_str)
            ));
        }
        _ => {
            return Err(format!("`{id}` still wouldn't pass with what it observed"));
        }
    }
    Ok(Accepted {
        id: id.to_string(),
        file: t.file.clone(),
        values,
        changes,
        own_as_locked: was.is_some_and(|o| o.own.is_some() && o.own == t.own),
    })
}

/// `src` with test `id`'s checked `values` (label, value) written in its
/// own element, each in place of its `=>LABEL="…"` (`=>="…"`), quoted as
/// `stoic fmt` quotes, and nothing else changed; formatted after when
/// `src` was formatted, so it still is.
pub fn rewrite(
    src: &str,
    id: &str,
    values: &[(Option<String>, String)],
) -> Result<Rewritten, Unwritable> {
    let (doc, diags) = crate::parser::parse(src);
    if diags.iter().any(|d| d.level == crate::span::Level::Error) {
        return Err(Unwritable::Unreadable);
    }
    fn find<'n>(nodes: &'n [Node], id: &str, out: &mut Vec<&'n Node>) {
        for n in nodes {
            if n.name.as_ref().is_some_and(|i| i.name == id) && !n.expects.is_empty() {
                out.push(n);
            }
            find(&n.children, id, out);
        }
    }
    let mut found = Vec::new();
    find(&doc.nodes, id, &mut found);
    let [node] = found.as_slice() else {
        let label = values.first().and_then(|(l, _)| l.clone());
        return Err(Unwritable::NotItsOwn(label));
    };
    let mut edits: Vec<(crate::span::Span, String)> = Vec::new();
    for (label, value) in values {
        let at: Vec<_> = node
            .expects
            .iter()
            .filter(|e| {
                e.exact
                    && !e.negated
                    && e.label.as_ref().map(|l| l.name.as_str()) == label.as_deref()
            })
            .collect();
        let [e] = at.as_slice() else {
            return Err(Unwritable::NotItsOwn(label.clone()));
        };
        let text = format!(
            "=>{}={}",
            label.as_deref().unwrap_or(""),
            crate::fmt::quote(value)
        );
        edits.push((e.span, text));
    }
    edits.sort_by_key(|(s, _)| std::cmp::Reverse(s.start));
    let mut out = src.to_string();
    for (span, text) in &edits {
        out.replace_range(span.start..span.end, text);
    }
    if crate::fmt::format(src).is_ok_and(|f| f == src) {
        out = crate::fmt::format(&out).map_err(|_| Unwritable::Unreadable)?;
    }
    // It reads back as written: the test's values are the observed ones.
    let (doc, diags) = crate::parser::parse(&out);
    let mut again = Vec::new();
    find(&doc.nodes, id, &mut again);
    if diags.iter().any(|d| d.level == crate::span::Level::Error) || again.len() != 1 {
        return Err(Unwritable::Unreadable);
    }
    let index = crate::span::LineIndex::new(&out);
    let mut lines = Vec::new();
    for (label, value) in values {
        let e = again[0]
            .expects
            .iter()
            .find(|e| {
                e.exact
                    && e.label.as_ref().map(|l| l.name.as_str()) == label.as_deref()
                    && &e.text == value
            })
            .ok_or(Unwritable::Unreadable)?;
        lines.push(index.line_col(e.span.start).0 + 1);
    }
    Ok(Rewritten { text: out, lines })
}

/// A spec [`rewrite`] wrote.
#[derive(Debug, PartialEq, Eq)]
pub struct Rewritten {
    pub text: String,
    /// Where each value is written now, 1-based, in the order given.
    pub lines: Vec<usize>,
}

/// Why [`rewrite`] can't write a value.
#[derive(Debug, PartialEq, Eq)]
pub enum Unwritable {
    /// The value with this label (`None`: unlabelled) isn't written exactly
    /// once in the test's own element: a field's example's, one it takes
    /// through `->`, or a test named twice.
    NotItsOwn(Option<String>),
    /// The file doesn't parse, before or after.
    Unreadable,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_only_the_value() {
        let src = "<module:m @go />\n<test:t=m @go =>total=\"1\" =>note=\"x\" />\n";
        let out = rewrite(src, "t", &[(Some("total".into()), "2".into())]).unwrap();
        assert_eq!(out.text, src.replace("=>total=\"1\"", "=>total=\"2\""));
        assert_eq!(out.lines, vec![2]);
    }

    #[test]
    fn quotes_what_it_writes() {
        let src = "<module:m @go />\n<test:t=m @go =>=\"''\" />\n";
        let v = "'say \"hi\" \\\\ bye'";
        let out = rewrite(src, "t", &[(None, v.into())]).unwrap();
        assert!(
            out.text.contains(r#"=>="'say \"hi\" \\\\ bye'""#),
            "{}",
            out.text
        );
    }

    #[test]
    fn keeps_a_formatted_file_formatted() {
        let src = "<module:m @go />\n<test:t=m @go =>=\"1\" />\n";
        let long = format!("'{}'", "x".repeat(100));
        let out = rewrite(src, "t", &[(None, long.clone())]).unwrap();
        assert_eq!(crate::fmt::format(&out.text).unwrap(), out.text);
        assert_eq!(out.lines, vec![4], "{}", out.text);
        // A file that wasn't formatted stays as it was, but the value.
        let loose = "<module:m   @go />\n<test:t=m @go =>=\"1\" />\n";
        let out = rewrite(loose, "t", &[(None, long.clone())]).unwrap();
        assert_eq!(out.text, loose.replace("\"1\"", &format!("\"{long}\"")));
    }

    #[test]
    fn refuses_what_it_cant_find() {
        let src = "<module:m #x(+\"y\", +=>=\"ok\") @go />\n";
        assert_eq!(
            rewrite(src, "m_x_accepts_y", &[(None, "'a'".into())]),
            Err(Unwritable::NotItsOwn(None))
        );
        let twice = "<module:m @go />\n<test:t=m @go =>a=\"1\" =>a=\"2\" />\n";
        assert_eq!(
            rewrite(twice, "t", &[(Some("a".into()), "3".into())]),
            Err(Unwritable::NotItsOwn(Some("a".into())))
        );
    }
}
