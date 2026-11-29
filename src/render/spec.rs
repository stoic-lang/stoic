//! Structured spec: an indented bullet tree, one fact per line.

use crate::ast::Strictness;
use crate::render::prose::note;
use crate::sema::{Element, Props, Rule};

/// The elements, then the file-level kept comments (`notes`) as
/// `- note: …` lines.
pub fn render(elements: &[Element], notes: &[String]) -> String {
    let mut out = String::new();
    for el in elements {
        element(el, 0, Strictness::Must, &mut out);
    }
    comments(&mut out, 0, notes);
    out
}

/// Kept comments, verbatim: `note: left open: trimming`.
fn comments(out: &mut String, depth: usize, cs: &[String]) {
    for c in cs {
        line(out, depth, format!("note: {c}"));
    }
}

/// `strictness: strict` / `strictness: soft`, where `s` isn't what it
/// would inherit from `outer` (everything inside an element follows it).
fn strictness(out: &mut String, depth: usize, s: Strictness, outer: Strictness) {
    let word = match s {
        Strictness::Must => "must",
        Strictness::Strict => "strict",
        Strictness::Soft => "soft",
    };
    if s != outer {
        line(out, depth, format!("strictness: {word}"));
    }
}

fn line(out: &mut String, depth: usize, text: impl AsRef<str>) {
    out.push_str(&"  ".repeat(depth));
    out.push_str("- ");
    out.push_str(text.as_ref());
    out.push('\n');
}

fn element(el: &Element, depth: usize, outer: Strictness, out: &mut String) {
    if !el.expects.is_empty() {
        let name = el.name.as_deref().unwrap_or(&el.tag);
        let target = el.binding.as_deref().unwrap_or("?");
        line(
            out,
            depth,
            format!("test `{name}` of {target}{}", note(el.note.as_deref())),
        );
        for g in &el.givens {
            line(out, depth + 1, format!("given {g:?}"));
        }
        for f in &el.fields {
            if let Some(v) = f.resolved.value.as_ref().or(f.resolved.refers_to.as_ref()) {
                line(out, depth + 1, format!("given {}: {v:?}", f.name));
            }
        }
        if let Some(e) = el.events.first() {
            match &e.handler {
                Some(args) => line(out, depth + 1, format!("on {} with {args:?}", e.name)),
                None => line(out, depth + 1, format!("on {}", e.name)),
            }
        }
        for x in &el.expects {
            if x.exact {
                let label = x
                    .label
                    .as_ref()
                    .map(|l| format!(" `{l}`"))
                    .unwrap_or_default();
                line(
                    out,
                    depth + 1,
                    format!(
                        "expect{label} exactly {:?} (reported back and compared)",
                        x.text
                    ),
                );
            } else if x.negated {
                line(out, depth + 1, format!("must not: {:?}", x.text));
            } else {
                line(out, depth + 1, format!("expect {:?}", x.text));
            }
        }
        comments(out, depth + 1, &el.comments);
        return;
    }
    let mut head = el.tag.clone();
    if el.repeated {
        head.push_str(" (one per entry)");
    }
    if let Some(n) = &el.name {
        head.push_str(&format!(" `{n}`"));
    }
    let mut notes = Vec::new();
    if let Some(l) = &el.like {
        notes.push(format!("like {l}"));
    }
    if let Some(b) = &el.binding {
        notes.push(format!("data: {b}"));
    }
    if !notes.is_empty() {
        head.push_str(&format!(" ({})", notes.join(", ")));
    }
    head.push_str(&note(el.note.as_deref()));
    line(out, depth, head);
    strictness(out, depth + 1, el.strictness, outer);
    comments(out, depth + 1, &el.comments);

    if !el.events.is_empty() {
        line(out, depth + 1, "events");
        for e in &el.events {
            let mut parts = Vec::new();
            if let Some(h) = &e.handler {
                parts.push(format!("does \"{h}\""));
            }
            if e.background {
                parts.push("in the background".into());
            }
            if let Some(sp) = e.animation {
                parts.push(
                    match sp {
                        crate::ast::Speed::Normal => "animation",
                        crate::ast::Speed::Fast => "quick animation",
                        crate::ast::Speed::Slow => "slow animation",
                    }
                    .into(),
                );
            }
            if parts.is_empty() {
                parts.push("handled".into());
            }
            line(
                out,
                depth + 2,
                format!(
                    "{}{}: {}",
                    if e.name == "*" {
                        "* (every event)"
                    } else {
                        &e.name
                    },
                    note(e.note.as_deref()),
                    parts.join(", ")
                ),
            );
            strictness(out, depth + 3, e.strictness, el.strictness);
        }
    }

    if !el.fields.is_empty() {
        let noun = "fields";
        line(out, depth + 1, noun);
        for f in &el.fields {
            match &f.inherits {
                Some(b) => line(
                    out,
                    depth + 2,
                    format!("{}{} (inherits {b})", f.name, note(f.note.as_deref())),
                ),
                None => line(
                    out,
                    depth + 2,
                    format!("{}{}", f.name, note(f.note.as_deref())),
                ),
            }
            strictness(out, depth + 3, f.strictness, el.strictness);
            props(&f.resolved, depth + 3, out);
        }
    }

    for c in &el.children {
        element(c, depth + 1, el.strictness, out);
    }
}

fn with_notes(words: &[String], p: &Props) -> String {
    words
        .iter()
        .map(|w| format!("{w}{}", note(p.notes.get(w).map(String::as_str))))
        .collect::<Vec<_>>()
        .join(", ")
}

fn props(p: &Props, depth: usize, out: &mut String) {
    if let Some(v) = &p.value {
        line(out, depth, format!("is: {v}"));
    }
    if let Some(r) = &p.refers_to {
        line(out, depth, format!("refers to: {r}"));
    }
    if !p.capabilities.is_empty() {
        line(
            out,
            depth,
            format!("capabilities: {}", with_notes(&p.capabilities, p)),
        );
    }
    if !p.actions.is_empty() {
        line(
            out,
            depth,
            format!("actions: {}", with_notes(&p.actions, p)),
        );
    }
    let limits: Vec<String> = p
        .rules
        .iter()
        .filter_map(|r| match r {
            Rule::Limit { cmp, value } => Some(format!("{} {value}", cmp.symbol())),
            _ => None,
        })
        .collect();
    if !limits.is_empty() {
        line(out, depth, format!("limits: {}", limits.join(", ")));
    }
    for r in &p.rules {
        match r {
            Rule::NotContains { value } => line(out, depth, format!("must not contain: {value:?}")),
            Rule::Matches { value } => line(out, depth, format!("matches: {value:?}")),
            Rule::Or { value } => line(out, depth, format!("or: {value}")),
            Rule::Limit { .. } => {}
        }
    }
    if let Some(t) = &p.transform {
        line(out, depth, format!("transform: {t}"));
    }
    for g in &p.givens {
        line(out, depth, format!("examples given: {g:?}"));
    }
    let shown = |v: &crate::sema::Example| match &v.reports {
        Some(r) => format!("{} (reports exactly {:?})", v.shown(), r.value),
        None => v.shown(),
    };
    for v in &p.accepts {
        line(out, depth, format!("accepts: {}", shown(v)));
    }
    for v in &p.rejects {
        line(out, depth, format!("rejects: {}", shown(v)));
    }
    if let Some(v) = &p.verdicts.accepted {
        line(
            out,
            depth,
            format!("accepted examples report: {:?}", v.value),
        );
    }
    if let Some(v) = &p.verdicts.rejected {
        line(
            out,
            depth,
            format!("rejected examples report: {:?}", v.value),
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn strictness_lines_where_it_changes() {
        let src = r#"<form! @submit=go @x? #a(>1) #b?(<3)><input #c /><p? /></form>"#;
        let out = crate::compile(src, crate::Format::Spec).text.unwrap();
        assert_eq!(
            out,
            "- form
  - strictness: strict
  - events
    - submit: does \"go\"
    - x: handled
      - strictness: soft
  - fields
    - a
      - limits: > 1
    - b
      - strictness: soft
      - limits: < 3
  - input
    - fields
      - c
  - p
    - strictness: soft
"
        );
        let out = crate::compile("<a #b @c />", crate::Format::Spec)
            .text
            .unwrap();
        assert!(!out.contains("strictness"), "{out}");
    }

    #[test]
    fn checked_values_are_their_own_lines() {
        let src = r#"<m:add @call /><test:t=add @call =>"saved" =>="{ ok: true }" =>!"error" />
<test:u=add @call =>total="1800" =>cycles='2' />"#;
        let out = crate::compile(src, crate::Format::Spec).text.unwrap();
        assert!(
            out.ends_with(
                "- test `t` of add
  - on call
  - expect \"saved\"
  - expect exactly \"{ ok: true }\" (reported back and compared)
  - must not: \"error\"
- test `u` of add
  - on call
  - expect `total` exactly \"1800\" (reported back and compared)
  - expect `cycles` exactly \"2\" (reported back and compared)
"
            ),
            "{out}"
        );
    }

    #[test]
    fn kept_comments_are_note_lines() {
        let src = "<!--! left open: trimming -->\n\n<form:f @go>\n  <!--!\n    one\n    two\n  -->\n  <input />\n</form>\n<!--! fresh -->\n<test:t=f @go =>\"ok\" />";
        let out = crate::compile(src, crate::Format::Spec).text.unwrap();
        assert_eq!(
            out,
            "- form `f`
  - events
    - go: handled
  - input
    - note: one
    two
- test `t` of f
  - on go
  - expect \"ok\"
  - note: fresh
- note: left open: trimming
"
        );
    }
}
