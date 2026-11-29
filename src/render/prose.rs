//! Deterministic English prose.

use std::collections::{HashMap, HashSet};

use crate::ast::{Cmp, Speed, Strictness};
use crate::sema::{Element, Event, Example, Field, Props, Rule};

/// A paragraph per top-level element, then the shared-state sentences, then
/// the file-level kept comments (`notes`), one plain sentence each.
pub fn render(elements: &[Element], notes: &[String]) -> String {
    let mut out = String::new();
    for el in elements {
        let mut sentences = Vec::new();
        element(el, None, &mut sentences);
        out.push_str(&sentences.join(" "));
        out.push('\n');
    }
    for link in links(elements) {
        out.push_str(&link);
        out.push('\n');
    }
    for n in notes {
        out.push_str(&file_note(n));
        out.push('\n');
    }
    out
}

/// A kept comment as one line of prose: its whitespace (line breaks too)
/// collapsed to single spaces.
pub fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An element's kept comment as a sentence: `Note: left open: trimming.`
pub fn element_note(text: &str) -> String {
    format!("Note: {}", end_sentence(&collapse(text)))
}

/// A file-level kept comment as a plain sentence: `Left open: trimming.`
pub fn file_note(text: &str) -> String {
    capitalize(&end_sentence(&collapse(text)))
}

/// The same description as [`render`], laid out to scan: each top-level
/// element is a block of its own (separated by a blank line) whose first
/// line introduces it, followed by one bullet per event and per field, with
/// its children as indented bullets of their own. Tests stay one sentence.
/// The shared-state sentences follow, one per line.
pub fn outline(elements: &[Element]) -> String {
    outline_with(elements, true)
}

/// [`outline`] without the test elements, for `stoic brief`, whose test list
/// already states every test: each would otherwise be said twice.
pub fn outline_without_tests(elements: &[Element]) -> String {
    outline_with(elements, false)
}

/// The kept comments on each test element, by the test's name, as `Note:`
/// sentences: [`outline_without_tests`] leaves them out with their tests.
pub fn test_notes(elements: &[Element]) -> Vec<(String, Vec<String>)> {
    fn walk(els: &[Element], out: &mut Vec<(String, Vec<String>)>) {
        for el in els {
            if let (false, Some(name), false) =
                (el.expects.is_empty(), &el.name, el.comments.is_empty())
            {
                out.push((
                    name.clone(),
                    el.comments.iter().map(|c| element_note(c)).collect(),
                ));
            }
            walk(&el.children, out);
        }
    }
    let mut out = Vec::new();
    walk(elements, &mut out);
    out
}

fn outline_with(elements: &[Element], tests: bool) -> String {
    let mut blocks = Vec::new();
    for el in elements {
        let mut lines = Vec::new();
        outline_element(el, None, 0, tests, &mut lines);
        if !lines.is_empty() {
            blocks.push(lines.join("\n"));
        }
    }
    let links = links(elements);
    if !links.is_empty() {
        blocks.push(links.join("\n"));
    }
    let mut out = blocks.join("\n\n");
    out.push('\n');
    out
}

/// `el`'s lines at `depth` (0: unbulleted; 1 and deeper: bullets indented
/// two spaces per level beyond the first).
fn outline_element(
    el: &Element,
    parent: Option<&Element>,
    depth: usize,
    tests: bool,
    out: &mut Vec<String>,
) {
    let line = |depth: usize, text: String| match depth {
        0 => text,
        d => format!("{}- {text}", "  ".repeat(d - 1)),
    };
    if !el.expects.is_empty() {
        if !tests {
            return;
        }
        out.push(line(depth, test(el, parent.is_some())));
        for c in &el.comments {
            out.push(line(depth + 1, element_note(c)));
        }
        return;
    }
    out.push(line(depth, head(el, parent, "")));
    for c in &el.comments {
        out.push(line(depth + 1, element_note(c)));
    }
    let others = el.events.len() > 1;
    for e in &el.events {
        let p = match (&e.handler, e.animation, e.background) {
            (None, None, false) if e.name == "*" && others => format!(
                "also handles every other event{}",
                tag_unless(e.strictness, el.strictness)
            ),
            _ => phrase(e, e.name == "*" && others, el.strictness),
        };
        out.push(line(depth + 1, format!("{}.", capitalize(&p))));
    }
    for f in &el.fields {
        out.push(line(depth + 1, field(f, el)));
    }
    for c in &el.children {
        outline_element(c, Some(el), depth + 1, tests, out);
    }
}

/// Connect elements that share state: one element binds to `x`
/// (`<text=x>`) and another's handler mentions it (`@click="increment x"`).
///
/// Only bindings are state. A name that is also an element's name or tag
/// (`<method:undo>`, `<test=remove>`) is something you call, not data, so it
/// never links, and tests are neither readers nor writers. A handler
/// mentions `x` when it has more than one word and one of them, without
/// surrounding punctuation, is `x`. A link needs a writer that isn't the
/// only reader: an element talking to itself shares nothing.
pub fn links(elements: &[Element]) -> Vec<String> {
    struct Use<'a> {
        id: usize,
        tag: &'a str,
        /// 1-based position among elements with the same tag.
        nth: usize,
        name: Option<&'a str>,
    }
    #[derive(Default)]
    struct Walk<'a> {
        next: usize,
        counts: HashMap<&'a str, usize>,
        /// Every element's name and tag: words that are never state.
        named: HashSet<&'a str>,
        readers: Vec<(&'a str, Use<'a>)>,
        /// (handler, element, event)
        writers: Vec<(&'a str, Use<'a>, &'a str)>,
    }
    fn walk<'a>(els: &'a [Element], w: &mut Walk<'a>) {
        for el in els {
            let id = w.next;
            w.next += 1;
            let nth = w.counts.entry(&el.tag).or_default();
            *nth += 1;
            let nth = *nth;
            w.named.insert(&el.tag);
            if let Some(n) = &el.name {
                w.named.insert(n);
            }
            let me = || Use {
                id,
                tag: &el.tag,
                nth,
                name: el.name.as_deref(),
            };
            // A test's binding is what it tests, and its events are steps.
            if el.expects.is_empty() {
                if let Some(b) = &el.binding {
                    w.readers.push((b, me()));
                }
                for e in &el.events {
                    if let Some(h) = &e.handler {
                        w.writers.push((h, me(), &e.name));
                    }
                }
            }
            walk(&el.children, w);
        }
    }
    let mut w = Walk::default();
    walk(elements, &mut w);
    let Walk {
        counts,
        named,
        readers,
        writers,
        ..
    } = w;
    // "the button", or "the second button" when there are several.
    let the = |u: &Use| -> String {
        if let Some(n) = u.name {
            format!("the {} `{n}`", u.tag)
        } else if counts[u.tag] > 1 {
            format!("the {} {}", ordinal(u.nth), u.tag)
        } else {
            format!("the {}", u.tag)
        }
    };

    // Each bound name once, in order of first appearance, with its readers.
    let mut names: Vec<&str> = Vec::new();
    let mut users_of: HashMap<&str, Vec<&Use>> = HashMap::new();
    for (n, u) in &readers {
        if named.contains(n) {
            continue;
        }
        users_of
            .entry(n)
            .or_insert_with(|| {
                names.push(n);
                Vec::new()
            })
            .push(u);
    }
    // Which writers mention each word, indexed once, in order.
    let mut mentioned_by: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, (h, _, _)) in writers.iter().enumerate() {
        for word in mentions(h) {
            let list = mentioned_by.entry(word).or_default();
            if list.last() != Some(&i) {
                list.push(i);
            }
        }
    }
    let mut out = Vec::new();
    for name in names {
        let users = &users_of[name];
        let Some(mentions) = mentioned_by.get(name) else {
            continue; // no writers: not a link
        };
        // Some writer must reach a reader other than itself.
        let crosses = mentions
            .iter()
            .any(|&i| users.iter().any(|u| u.id != writers[i].1.id));
        if !crosses {
            continue;
        }
        // Writers grouped by element, in order of appearance. An element's
        // writers sit next to each other: the walk pushes them together.
        let mut by_el: Vec<(usize, String, Vec<String>)> = Vec::new();
        for &i in mentions {
            let (h, u, ev) = &writers[i];
            let act = format!("{} {}", action(h), on(ev, false));
            match by_el.last_mut() {
                Some((id, _, acts)) if *id == u.id => acts.push(act),
                _ => by_el.push((u.id, the(u), vec![act])),
            }
        }
        let writes: Vec<String> = by_el
            .iter()
            // Quote what each handler does; it may read the state rather than
            // change it ("filter orders by query"), so don't claim either.
            .map(|(_, who, acts)| format!("{who} {}", join_and(acts)))
            .collect();
        let who: Vec<String> = users.iter().map(|u| the(u)).collect();
        let reads = format!(
            "{} {} bound to it",
            join_and(&who),
            if who.len() > 1 { "are" } else { "is" }
        );
        out.push(format!(
            "`{name}` is shared state: {}; {reads}.",
            writes.join("; ")
        ));
    }
    out
}

/// The words a handler mentions, without surrounding punctuation
/// (`"push item, then save"`: `push`, `item`, `then`, `save`). A one-word
/// handler is a verb, not a mention: it yields nothing.
fn mentions(h: &str) -> impl Iterator<Item = &str> {
    let several = h.split_whitespace().nth(1).is_some();
    h.split_whitespace()
        .filter(move |_| several)
        .map(|w| w.trim_matches(|c: char| !(c.is_alphanumeric() || c == '_')))
        .filter(|w| !w.is_empty())
}

fn ordinal(n: usize) -> String {
    const WORDS: [&str; 10] = [
        "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth",
        "tenth",
    ];
    match WORDS.get(n.wrapping_sub(1)) {
        Some(w) => w.to_string(),
        None => format!("{n}th"),
    }
}

/// How strictly a rule holds: "must", "must strictly" (`!`) or "should" (`?`).
pub fn must(s: Strictness) -> &'static str {
    match s {
        Strictness::Must => "must",
        Strictness::Strict => "must strictly",
        Strictness::Soft => "should",
    }
}

/// The negative of [`must`]: "must not", "must never", "should not".
pub fn must_not(s: Strictness) -> &'static str {
    match s {
        Strictness::Must => "must not",
        Strictness::Strict => "must never",
        Strictness::Soft => "should not",
    }
}

/// A short tag for what has no verb to carry it: " (strict)", " (can bend)".
pub fn strictness_tag(s: Strictness) -> &'static str {
    match s {
        Strictness::Must => "",
        Strictness::Strict => " (strict)",
        Strictness::Soft => " (can bend)",
    }
}

/// The tag, only where `s` differs from what it would inherit (`outer`):
/// everything inside a `<form!>` is strict without saying so each time.
fn tag_unless(s: Strictness, outer: Strictness) -> &'static str {
    if s == outer { "" } else { strictness_tag(s) }
}

/// Handlers are passed through untouched, in quotes: `"create account"`
/// reads as `does "create account"`. Interpreting them is the reader's job.
pub fn action(h: &str) -> String {
    format!("does \"{h}\"")
}

/// Describe one element (and its subtree) as a list of sentences.
///
/// Tag names are never interpreted. A child marked `*` (`<row*>`) repeats
/// once per entry ("Each row …").
pub fn element(el: &Element, parent: Option<&Element>, out: &mut Vec<String>) {
    if !el.expects.is_empty() {
        out.push(test(el, parent.is_some()));
        out.extend(el.comments.iter().map(|c| element_note(c)));
        return;
    }
    out.push(head(
        el,
        parent,
        &events_clause_in(&el.events, el.strictness),
    ));
    out.extend(el.comments.iter().map(|c| element_note(c)));
    for f in &el.fields {
        out.push(field(f, el));
    }
    for c in &el.children {
        element(c, Some(el), out);
    }
}

/// The sentence that introduces an element (not a test), with `ev`, its
/// events clause, if there is one: "A button that does "go" on click.",
/// "It contains an input.", "Each row …".
fn head(el: &Element, parent: Option<&Element>, ev: &str) -> String {
    let outer = parent.map_or(Strictness::Must, |p| p.strictness);
    let identity = |el: &Element| identity(el, outer);
    let mut s = match (el.repeated, parent.and_then(|p| p.binding.as_deref())) {
        (true, Some(data)) if ev.is_empty() => {
            format!(
                "It has one {}{} per entry in `{data}`",
                el.tag,
                identity(el)
            )
        }
        (true, _) if ev.is_empty() => format!("It has one {}{} per entry", el.tag, identity(el)),
        (true, _) => format!("Each {}{} {ev}", el.tag, identity(el)),
        (false, _) => {
            let mut s = match parent {
                None => capitalize(&with_article(&el.tag)),
                Some(_) => format!("It contains {}", with_article(&el.tag)),
            };
            s.push_str(&identity(el));
            if let Some(b) = &el.binding {
                s.push_str(&format!(" bound to `{b}`"));
            }
            if !ev.is_empty() {
                s.push_str(&format!(" that {ev}"));
            }
            s
        }
    };
    if el.repeated
        && let Some(b) = &el.binding
    {
        s.push_str(&format!(", bound to `{b}`"));
    }
    format!("{s}.")
}

/// `A test `ada_signs_up` of `signup`: given `username` = "ada", on submit,
/// expect "account exists" and must not "error shown".` Given steps come
/// before the inputs (`given ada signed up, and `username` = "ADA"`), and the
/// action's arguments after it (`on add with "'c', 199"`).
fn test(el: &Element, nested: bool) -> String {
    let mut s = if nested {
        format!("It contains {}", with_article(&el.tag))
    } else {
        capitalize(&with_article(&el.tag))
    };
    if let Some(n) = &el.name {
        s.push_str(&format!(" `{n}`"));
    }
    s.push_str(&note(el.note.as_deref()));
    if let Some(t) = &el.binding {
        s.push_str(&format!(" of `{t}`"));
    }
    let mut parts = Vec::new();
    let given: Vec<String> = el
        .givens
        .iter()
        .cloned()
        .chain(el.fields.iter().filter_map(|f| {
            let v = f
                .resolved
                .value
                .as_ref()
                .or(f.resolved.refers_to.as_ref())?;
            Some(format!("`{}` = {v:?}", f.name))
        }))
        .collect();
    if !given.is_empty() {
        parts.push(format!("given {}", join_and(&given)));
    }
    if let Some(e) = el.events.first() {
        let mut s = format!("{}{}", on(&e.name, false), note(e.note.as_deref()));
        if let Some(args) = &e.handler {
            s.push_str(&format!(" with {args:?}"));
        }
        parts.push(s);
    }
    let expects: Vec<String> = el.expects.iter().map(expect).collect();
    parts.push(join_and(&expects));
    format!("{s}: {}.", parts.join(", "))
}

/// How a test's expectation reads: [`expectation`], or for a checked value
/// `expect exactly "1800" (reported back and compared)` (``expect `total`
/// exactly …`` when labelled).
pub fn expect(x: &crate::sema::Expect) -> String {
    if !x.exact {
        return expectation(x.negated, &x.text);
    }
    let label = x
        .label
        .as_ref()
        .map(|l| format!(" `{l}`"))
        .unwrap_or_default();
    format!(
        "expect{label} exactly {:?} (reported back and compared)",
        x.text
    )
}

/// [`expect`] as a test's summary says it: an expectation that isn't a
/// checked value is marked `(not checked)`, since verify compares only
/// checked values and the rest is the test's own word.
pub fn summary_expect(x: &crate::sema::Expect) -> String {
    if x.exact {
        expect(x)
    } else {
        format!("{} (not checked)", expect(x))
    }
}

/// `expect "saved"`, or `must not "error shown"` for `=>!"error shown"`.
pub fn expectation(negated: bool, text: &str) -> String {
    if negated {
        format!("must not {text:?}")
    } else {
        format!("expect {text:?}")
    }
}

/// " `share` (like `buttons.like`)": the element's name and what it reuses,
/// and its strictness if it isn't `outer`'s.
fn identity(el: &Element, outer: Strictness) -> String {
    let mut s = String::new();
    if let Some(n) = &el.name {
        s.push_str(&format!(" `{n}`"));
    }
    if let Some(l) = &el.like {
        s.push_str(&format!(" (like `{l}`)"));
    }
    s.push_str(&note(el.note.as_deref()));
    s.push_str(tag_unless(el.strictness, outer));
    s
}

/// ` ("pill shaped")`: a note, verbatim, right after what it describes.
pub fn note(n: Option<&str>) -> String {
    n.map(|n| format!(" (\"{n}\")")).unwrap_or_default()
}

/// When an element has a repeated child, its actions apply to each one:
/// `<table #more([view])><row*/></table>` → "actions on each row".
pub fn actions_target(el: &Element) -> Option<&str> {
    el.children
        .iter()
        .find(|c| c.repeated)
        .map(|c| c.tag.as_str())
}

/// "on clk" — event names are used verbatim; `*` reads as "every event".
fn on(name: &str, others: bool) -> String {
    match (name, others) {
        ("*", false) => "on every event".into(),
        ("*", true) => "on every other event".into(),
        (n, _) => format!("on {n}"),
    }
}

/// The verb phrase for all of an element's events, e.g.
/// `does "increment" on click, and also handles every other event`.
pub fn events_clause(evs: &[Event]) -> String {
    events_clause_in(evs, Strictness::Must)
}

/// [`events_clause`] for events on an element whose strictness is `outer`.
fn events_clause_in(evs: &[Event], outer: Strictness) -> String {
    let mut parts: Vec<String> = evs
        .iter()
        .filter(|e| e.name != "*")
        .map(|e| phrase(e, false, outer))
        .collect();
    // "has an animation on hover and a quick animation on click": say "has" once
    // per run of animation-only events.
    for i in (1..parts.len()).rev() {
        if parts[i - 1].starts_with("has ") && parts[i].starts_with("has ") {
            parts[i] = parts[i]["has ".len()..].to_string();
        }
    }
    let Some(star) = evs.iter().find(|e| e.name == "*") else {
        return join_events(&parts);
    };
    if parts.is_empty() {
        return phrase(star, false, outer);
    }
    // The comma keeps the wildcard clause from running into the others.
    let wildcard = match (&star.handler, star.animation, star.background) {
        (None, None, false) => format!(
            "also handles every other event{}",
            tag_unless(star.strictness, outer)
        ),
        _ => format!("also {}", phrase(star, true, outer)),
    };
    format!("{}, and {wildcard}", join_events(&parts))
}

/// Like `join_and`, but two parts get a comma when the first already has one:
/// "on click, with a quick animation, and has an animation on hover".
fn join_events(parts: &[String]) -> String {
    match parts {
        [a, b] if a.contains(',') => format!("{a}, and {b}"),
        _ => join_and(parts),
    }
}

/// `does "increment" on click`, "has a quick animation on clk".
pub fn event(e: &Event) -> String {
    phrase(e, false, Strictness::Must)
}

/// `does "save" in the background on submit, with a quick animation`,
/// "has a slow animation on hover", "handles push in the background".
/// `does "create account" on submit (strict)` when it's stricter or softer
/// than `outer`, the element's.
fn phrase(e: &Event, others: bool, outer: Strictness) -> String {
    let tag = tag_unless(e.strictness, outer);
    let on = format!("{}{}{tag}", on(&e.name, others), note(e.note.as_deref()));
    let bg = if e.background {
        " in the background"
    } else {
        ""
    };
    match (&e.handler, e.animation) {
        (Some(h), None) => format!("{}{bg} {on}", action(h)),
        (Some(h), Some(sp)) => format!("{}{bg} {on}, with {}", action(h), animation(sp)),
        (None, Some(sp)) => format!(
            "has {} {on}{}",
            animation(sp),
            if e.background {
                ", in the background"
            } else {
                ""
            }
        ),
        (None, None) if e.name == "*" => format!("handles every event{bg}{tag}"),
        (None, None) => format!("handles {}{bg}{tag}", e.name),
    }
}

fn animation(sp: Speed) -> &'static str {
    match sp {
        Speed::Normal => "an animation",
        Speed::Fast => "a quick animation",
        Speed::Slow => "a slow animation",
    }
}

/// One sentence describing a field.
///
/// Its rules read "must strictly …" (`!`) or "should …" (`?`). Where that
/// isn't the element's strictness, a tag says so too, unless "must strictly"
/// already does: `Field `bio` should be at most 500 (can bend).`
pub fn field(f: &Field, owner: &Element) -> String {
    let noun = "Field";
    let target = actions_target(owner);
    let s = f.strictness;
    let (clauses, modal) = match &f.inherits {
        Some(base) => {
            let mut clauses = vec![format!("follows the same rules as `{base}`")];
            let (extra, modal) = clauses_in(&f.own, target, s);
            if !extra.is_empty() {
                clauses.push(format!("additionally {}", join_clauses(&extra)));
            }
            (clauses, modal)
        }
        None => clauses_in(&f.resolved, target, s),
    };
    let tag = match s {
        Strictness::Strict if modal => "",
        _ => tag_unless(s, owner.strictness),
    };
    if clauses.is_empty() {
        // Nothing to require: the note alone says what the field is for.
        return match f.note.as_deref() {
            Some(n) => format!("{noun} `{}`{tag}: {}", f.name, end_sentence(n)),
            None => format!("It has a field `{}`{tag}.", f.name),
        };
    }
    format!(
        "{noun} `{}`{} {}{tag}.{}",
        f.name,
        note(f.note.as_deref()),
        join_clauses(&clauses),
        examples_note(f)
    )
}

/// What a field's sentence adds about the examples it lists: how each one
/// is tried (its `^` steps, inherited ones too), and, when some are bare,
/// that quoted means text. Empty when it lists none.
fn examples_note(f: &Field) -> String {
    let listed = if f.inherits.is_some() {
        &f.own
    } else {
        &f.resolved
    };
    let examples: Vec<&Example> = listed.accepts.iter().chain(&listed.rejects).collect();
    if examples.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    if !f.resolved.givens.is_empty() {
        out.push_str(&format!(
            " Each example is tried given {}.",
            f.resolved.givens.join(", ")
        ));
    }
    // What they report: checked values their tests compare.
    let v = &f.resolved.verdicts;
    match (&v.accepted, &v.rejected) {
        (Some(a), Some(r)) => out.push_str(&format!(
            " Each accepted example reports exactly {:?}; each rejected one, exactly {:?}.",
            a.value, r.value
        )),
        (Some(a), None) => out.push_str(&format!(
            " Each accepted example reports exactly {:?}.",
            a.value
        )),
        (None, Some(r)) => out.push_str(&format!(
            " Each rejected example reports exactly {:?}.",
            r.value
        )),
        (None, None) => {}
    }
    if examples.iter().any(|e| e.literal) {
        out.push_str(" A quoted example is text; a bare one is that value.");
    }
    out
}

/// `s` with a full stop, unless it already ends a sentence.
fn end_sentence(s: &str) -> String {
    let s = s.trim_end();
    if s.ends_with(['.', '!', '?']) {
        s.to_string()
    } else {
        format!("{s}.")
    }
}

/// The clauses for `p`, with its rules as strict as its own marker says.
pub fn props_clauses(p: &Props, actions_on: Option<&str>) -> Vec<String> {
    clauses_in(p, actions_on, p.strictness.unwrap_or_default()).0
}

/// The clauses for `p` with rules as strict as `s`, and whether any of them
/// is a rule (says "must", "must strictly" or "should").
fn clauses_in(p: &Props, actions_on: Option<&str>, s: Strictness) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut modal = false;

    if let Some(v) = &p.value {
        out.push(format!("is `{v}`"));
    }
    if let Some(r) = &p.refers_to {
        out.push(format!("refers to `{r}`"));
    }

    // Capabilities are free words, passed through verbatim like event
    // names: "supports `sort` ("newest first") and `pin`".
    if !p.capabilities.is_empty() {
        let words: Vec<String> = p
            .capabilities
            .iter()
            .map(|c| format!("`{c}`{}", note(p.notes.get(c).map(String::as_str))))
            .collect();
        out.push(format!("supports {}", join_and(&words)));
    }

    if !p.actions.is_empty() {
        let what = match actions_on {
            Some(child) => format!("actions on each {child}"),
            None => "actions".to_string(),
        };
        let actions: Vec<String> = p
            .actions
            .iter()
            .map(|a| format!("{a}{}", note(p.notes.get(a).map(String::as_str))))
            .collect();
        out.push(format!("provides {what}: {}", join_and(&actions)));
    }

    // Limits collapse into one clause: "must be more than 1 and at most 32".
    // Whether that's a length, a count or a value is for the reader to infer.
    let limits: Vec<String> = p
        .rules
        .iter()
        .filter_map(|r| match r {
            Rule::Limit { cmp, value } => Some(limit(*cmp, *value)),
            _ => None,
        })
        .collect();
    if !limits.is_empty() {
        out.push(format!("{} be {}", must(s), join_and(&limits)));
        modal = true;
    }

    let forbidden: Vec<String> = p
        .rules
        .iter()
        .filter_map(|r| match r {
            Rule::NotContains { value } => Some(forbidden_name(value)),
            _ => None,
        })
        .collect();
    if !forbidden.is_empty() {
        out.push(format!("{} contain {}", must_not(s), join_or(&forbidden)));
        modal = true;
    }

    for r in &p.rules {
        if let Rule::Matches { value } = r {
            out.push(format!("{} match \"{value}\"", must(s)));
            modal = true;
        }
    }

    // `|null`: an exception to the rules above, so it ends the last of
    // them: "must be at least 1, or null". Without any, it's said alone.
    let or: Vec<String> = p
        .rules
        .iter()
        .filter_map(|r| match r {
            Rule::Or { value } => Some(value.clone()),
            _ => None,
        })
        .collect();
    if !or.is_empty() {
        match out.last_mut() {
            Some(last) if modal => last.push_str(&format!(", or {}", join_or(&or))),
            _ => out.push(format!("may be {}", join_or(&or))),
        }
    }

    if let Some(t) = &p.transform {
        out.push(transform(t));
    }
    // An example that reports its own verdict says so where it's listed.
    let one = |e: &Example| match &e.reports {
        Some(r) => format!("{} (which reports exactly {:?})", e.shown(), r.value),
        None => e.shown(),
    };
    let shown = |vs: &[Example]| join_and(&vs.iter().map(one).collect::<Vec<_>>());
    if !p.accepts.is_empty() {
        out.push(format!("accepts {}", shown(&p.accepts)));
    }
    if !p.rejects.is_empty() {
        out.push(format!("rejects {}", shown(&p.rejects)));
    }
    (out, modal)
}

fn limit(cmp: Cmp, n: u32) -> String {
    match cmp {
        Cmp::Gt => format!("more than {n}"),
        Cmp::Ge => format!("at least {n}"),
        Cmp::Lt => format!("less than {n}"),
        Cmp::Le => format!("at most {n}"),
        Cmp::Eq => format!("exactly {n}"),
    }
}

fn forbidden_name(s: &str) -> String {
    match s {
        " " => "spaces".into(),
        "\t" => "tabs".into(),
        "\n" => "line breaks".into(),
        _ => format!("`{s}`"),
    }
}

/// Transforms are passed through untouched, like handlers.
fn transform(t: &str) -> String {
    format!("is transformed by \"{t}\"")
}

/// "a button", "an input"; plural-looking tags go bare: "dependencies".
pub fn with_article(noun: &str) -> String {
    let plural = noun.ends_with('s') && !["ss", "us", "is"].iter().any(|e| noun.ends_with(e));
    if plural {
        return noun.to_string();
    }
    let vowel = noun
        .chars()
        .next()
        .is_some_and(|c| "aeiouAEIOU".contains(c));
    format!("{} {noun}", if vowel { "an" } else { "a" })
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn join_with(items: &[String], word: &str) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        2 => format!("{} {word} {}", items[0], items[1]),
        n => format!("{}, {word} {}", items[..n - 1].join(", "), items[n - 1]),
    }
}

pub fn join_and(items: &[String]) -> String {
    join_with(items, "and")
}

fn join_or(items: &[String]) -> String {
    join_with(items, "or")
}

/// A field's clauses, joined as [`join_and`] does, except that two of them
/// get a comma before the "and" when the first ends in an `|…` exception:
/// "must be at least 1, or null, and accepts null", not "…or null and
/// accepts null".
pub fn join_clauses(clauses: &[String]) -> String {
    match clauses {
        [a, b] if a.contains(", or ") => format!("{a}, and {b}"),
        _ => join_and(clauses),
    }
}

#[cfg(test)]
mod tests {
    fn prose(src: &str) -> String {
        let out = crate::compile(src, crate::Format::Prose);
        out.text
            .unwrap_or_else(|| panic!("{:?}", out.diagnostics))
            .trim_end()
            .to_string()
    }

    #[test]
    fn checked_values_say_they_are_reported_back() {
        assert_eq!(
            prose(
                r#"<m:add @call /><test:t=add @call =>"saved" =>total="1800" =>tax='0' =>!"error" />"#
            ),
            "A m `add` that handles call.\nA test `t` of `add`: on call, expect \"saved\", \
             expect `total` exactly \"1800\" (reported back and compared), \
             expect `tax` exactly \"0\" (reported back and compared), and must not \"error\"."
        );
    }

    #[test]
    fn capabilities_pass_through_verbatim() {
        assert_eq!(
            prose(r#"<t #id(sort, filter, pin) #c(sort"newest first", edit) #one(search) />"#),
            "A t. Field `id` supports `sort`, `filter`, and `pin`. Field `c` supports `sort` (\"newest first\") and `edit`. Field `one` supports `search`."
        );
    }

    #[test]
    fn strict_and_soft_rules() {
        assert_eq!(
            prose(r#"<form #email!("email") #bio?(<=500) #name(!" ")/>"#),
            "A form. Field `email` must strictly match \"email\". Field `bio` should be at most 500 (can bend). Field `name` must not contain spaces."
        );
        assert_eq!(
            prose(r#"<f #a!(!" ") #b?(!" ") #c!->"trimmed" #d?"note" />"#),
            "A f. Field `a` must never contain spaces. Field `b` should not contain spaces (can bend). Field `c` is transformed by \"trimmed\" (strict). Field `d` (can bend): note."
        );
    }

    #[test]
    fn strict_and_soft_events_and_elements() {
        assert_eq!(
            prose(r#"<form @submit!="create account" @~hover? @push? @*! />"#),
            "A form that does \"create account\" on submit (strict), has an animation on hover (can bend), and handles push (can bend), and also handles every other event (strict)."
        );
        // Everything inside a marked element follows it, so only what
        // differs from it is tagged; rules still say how strictly they hold.
        assert_eq!(
            prose(r#"<form!:signup @submit=go @x? #a(>1) #b?(<3)><input #c("u") /><p? /></form>"#),
            "A form `signup` (strict) that does \"go\" on submit and handles x (can bend). Field `a` must strictly be more than 1. Field `b` should be less than 3 (can bend). It contains an input. Field `c` must strictly match \"u\". It contains a p (can bend)."
        );
        assert_eq!(
            prose(r#"<form? #a(>1) #b!(<3) />"#),
            "A form (can bend). Field `a` should be more than 1. Field `b` must strictly be less than 3."
        );
    }

    #[test]
    fn how_examples_are_tried_and_what_kind_they_are() {
        assert_eq!(
            prose(
                r#"<cart #qty"whole"(^"on a fresh cart", ^"add('penny', value)", >=1, +"1", -=-1, -=1.5) />"#
            ),
            "A cart. Field `qty` (\"whole\") must be at least 1, accepts \"1\", and rejects -1 and 1.5. \
             Each example is tried given on a fresh cart, add('penny', value). \
             A quoted example is text; a bare one is that value."
        );
        // Steps without examples, or examples that are all text: no extra sentence.
        assert_eq!(
            prose(r#"<cart #qty(^"on a fresh cart", >=1) #n(+"1") />"#),
            "A cart. Field `qty` must be at least 1. Field `n` accepts \"1\"."
        );
        // Inherited steps apply to the inheriting field's own examples.
        assert_eq!(
            prose(r#"<cart #qty(^"on a fresh cart", >=1) #max(+=5)->qty />"#),
            "A cart. Field `qty` must be at least 1. Field `max` follows the same rules as \
             `qty` and additionally accepts 5. Each example is tried given on a fresh cart. \
             A quoted example is text; a bare one is that value."
        );
    }

    #[test]
    fn kept_comments_read_as_notes() {
        let src = "<!--! left open: whether emails are trimmed —\n     your choice -->

<form:signup #email @submit=save>
  <!--! the email is the account's ID -->
  <input #e />
</form>
<!--! each test uses a fresh service -->
<test:ok=signup @submit =>\"saved\" />
<!--! all in UTC -->";
        assert_eq!(
            prose(src),
            "A form `signup` that does \"save\" on submit. It has a field `email`. \
             It contains an input. Note: the email is the account's ID. It has a field `e`.
A test `ok` of `signup`: on submit, expect \"saved\". Note: each test uses a fresh service.
Left open: whether emails are trimmed — your choice.
All in UTC."
        );
        let out = crate::compile(src, crate::Format::Prose);
        assert!(
            out.diagnostics.iter().all(|d| d.is_enforcement()),
            "{:?}",
            out.diagnostics
        );
        let doc = crate::parser::parse(src).0;
        let els = crate::sema::analyze(&doc).0;
        assert_eq!(
            super::outline(&els),
            "A form `signup`.
- Does \"save\" on submit.
- It has a field `email`.
- It contains an input.
  - Note: the email is the account's ID.
  - It has a field `e`.

A test `ok` of `signup`: on submit, expect \"saved\".
- Note: each test uses a fresh service.
"
        );
    }

    #[test]
    fn tests_read_the_same_whatever_the_marker() {
        let src = r#"<form!:signup #u?(+"ada") @submit />
<test!:ok=signup #u="ada" @submit! =>"account exists" =>!"error" />"#;
        let text = prose(src);
        assert!(
            text.ends_with(
                "A test `ok` of `signup`: given `u` = \"ada\", on submit, expect \"account exists\" and must not \"error\"."
            ),
            "{text}"
        );
    }
}
