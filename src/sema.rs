//! Semantic analysis: lowers the AST into a resolved model.
//!
//! - Event names are kept verbatim (`@clk` is fine); `@*` means "every event".
//! - `#a->b` copies `b`'s rules and transform onto `a` (after `b` is resolved).
//! - `<x->y>` merges element `y` (here or in another file) into `x`; see `resolve`.
//! - Duplicates, unknown references and cycles are reported.

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use crate::ast::{self, ArgKind, Cmp, EventName, Speed, Strictness, Transform};
use crate::resolve::{FsLoader, Loader, Resolver, Session, check_unique_names};
use crate::span::{Diagnostic, Span};

#[derive(Debug, Clone, Serialize)]
pub struct Element {
    pub tag: String,
    /// `<button"pill shaped">`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Kept comments (`<!--! … -->`) on the element, verbatim (trimmed):
    /// guidance for the implementer, never part of a test.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<String>,
    /// `<form!>` / `<form?>`, or else the enclosing element's: the default
    /// for the fields, events and children inside it.
    #[serde(skip_serializing_if = "Strictness::is_default")]
    pub strictness: Strictness,
    /// `=>"account exists"`: this element is a test of what it's bound to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub expects: Vec<Expect>,
    /// `^"ada signed up"`: a test's steps before its action, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub givens: Vec<String>,
    /// `<row*>`: one per entry of the parent's data.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub repeated: bool,
    /// `<button:like>`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `->buttons.like`, as written. Its content is already merged in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub like: Option<String>,
    /// The name `like` reuses (`like` in `->buttons.like`): what the
    /// lock's `reads` record. Never serialized, so no hash changes.
    #[serde(skip)]
    pub like_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<Event>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Field>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Element>,
    #[serde(skip)]
    pub span: Span,
    /// Copied in from a base by `->`.
    #[serde(skip)]
    pub inherited: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handler: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub animation: Option<Speed>,
    /// `@&push`: runs in the background.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    /// `@submit!` / `@~hover?`, or else the element's.
    #[serde(skip_serializing_if = "Strictness::is_default")]
    pub strictness: Strictness,
    /// `@click"debounce 300ms"`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Expect {
    /// The words, or for a checked value (`exact`) the value as written.
    pub text: String,
    /// `=>!"…"`: must not happen.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub negated: bool,
    /// `=>="…"` / `=>total="…"`: an exact value the test reports back as
    /// observed, which `stoic verify` compares with this one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exact: bool,
    /// `total` in `=>total="1800"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Rule {
    /// `>1`, `<=32`: a bound; whether on a length or a value is for the reader.
    Limit {
        cmp: Cmp,
        value: u32,
    },
    NotContains {
        value: String,
    },
    /// `"email"`, `"eu-west-1"`: passed through verbatim.
    Matches {
        value: String,
    },
    /// `|null`, `|0`: a literal (as written) the field also takes, whatever
    /// its limits say. Not a constraint: an exception to the others.
    Or {
        value: String,
    },
}

impl Rule {
    /// Whether example `e` is a value an `|…` rule among `rules` allows: a
    /// literal written the same, or the same number (`|0` allows `+=0.0`).
    /// The `|…` as written, if so.
    pub fn allowing<'r>(rules: &'r [Rule], e: &Example) -> Option<&'r str> {
        if !e.literal {
            return None;
        }
        rules.iter().find_map(|r| match r {
            Rule::Or { value } if same_literal(value, &e.value) => Some(value.as_str()),
            _ => None,
        })
    }
}

/// Two literals as written are the same value: equal text, or numbers that
/// compare equal (`0` and `0.0`, `1e3` and `1000`).
fn same_literal(a: &str, b: &str) -> bool {
    a == b
        || matches!(
            (a.parse::<f64>(), b.parse::<f64>()),
            (Ok(x), Ok(y)) if x == y
        )
}

/// A field's example: `+"1.5"` is the text "1.5", `+=1.5` the value 1.5
/// (a number, or `true`, `false`, `null`, `NaN`, `Infinity`).
///
/// Two examples are the same example when their value and kind are,
/// whatever they report.
#[derive(Debug, Clone)]
pub struct Example {
    /// The text, or the literal as written (`1.5`, `-1`, `1e3`, `NaN`).
    pub value: String,
    /// Written bare, after `+=`/`-=`: a value, not text.
    pub literal: bool,
    /// `-=1.5=>="VALIDATION_ERROR"`: what this example reports, over its
    /// field's [`Verdicts`].
    pub reports: Option<Verdict>,
}

impl PartialEq for Example {
    fn eq(&self, other: &Example) -> bool {
        self.value == other.value && self.literal == other.literal
    }
}

impl Eq for Example {}

/// What an example reports, as written (`=>="{ ok: true }"`): a checked
/// value its test compares. Serializes as the value alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub value: String,
    /// Where it's written.
    pub span: Span,
}

impl Serialize for Verdict {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.value)
    }
}

/// `+=>="…"` and `-=>="…"`: what each of a field's accepted and rejected
/// examples reports, unless the example says its own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Verdicts {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted: Option<Verdict>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rejected: Option<Verdict>,
}

impl Verdicts {
    pub fn is_empty(&self) -> bool {
        self.accepted.is_none() && self.rejected.is_none()
    }

    /// The verdict for the accepted examples, or the rejected ones.
    pub fn of(&self, accepted: bool) -> Option<&Verdict> {
        if accepted {
            self.accepted.as_ref()
        } else {
            self.rejected.as_ref()
        }
    }
}

impl Example {
    /// A quoted (text) example.
    pub fn text(value: impl Into<String>) -> Example {
        Example {
            value: value.into(),
            literal: false,
            reports: None,
        }
    }

    /// A bare (literal) example: `+=1.5` is the value 1.5.
    pub fn literal(value: impl Into<String>) -> Example {
        Example {
            value: value.into(),
            literal: true,
            reports: None,
        }
    }

    /// As prose and summaries show it: text quoted (`"1.5"`), a literal
    /// bare (`1.5`).
    pub fn shown(&self) -> String {
        if self.literal {
            self.value.clone()
        } else {
            format!("{:?}", self.value)
        }
    }

    /// As written in a spec: `+"1.5"`, `-=1.5`.
    pub fn written(&self, accepted: bool) -> String {
        let sign = if accepted { '+' } else { '-' };
        if self.literal {
            format!("{sign}={}", self.value)
        } else {
            format!("{sign}{:?}", self.value)
        }
    }
}

/// Text examples serialize as plain strings, as they always have (so the
/// JSON, and every lock hash built from it, is unchanged), and literals as
/// `{"literal": "1.5"}`. One that reports its own verdict is an object with
/// it: `{"text": "x", "reports": "…"}`, `{"literal": "1.5", "reports": "…"}`.
impl Serialize for Example {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        if !self.literal && self.reports.is_none() {
            return s.serialize_str(&self.value);
        }
        let mut m = s.serialize_map(Some(1 + usize::from(self.reports.is_some())))?;
        m.serialize_entry(if self.literal { "literal" } else { "text" }, &self.value)?;
        if let Some(r) = &self.reports {
            m.serialize_entry("reports", r)?;
        }
        m.end()
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Props {
    /// `#react="^19"`: a plain value, as written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// `#author=users`: a value that names an element (here or in another file).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refers_to: Option<String>,
    /// The value as a reference, for deciding between the two above.
    #[serde(skip)]
    target: Option<ast::Ref>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transform: Option<String>,
    /// `^"on a fresh cart"`: how each example is tried, in order. Inherited
    /// with `->field` along with the rules (the base's steps first).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub givens: Vec<String>,
    /// `+"ada"`: values that must be accepted (each one is a test).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub accepts: Vec<Example>,
    /// `-"a b"`: values that must be rejected (each one is a test).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rejects: Vec<Example>,
    /// `+=>="…"` / `-=>="…"`: what its examples report. Inherited with
    /// `->field`, each side unless the field says its own.
    #[serde(skip_serializing_if = "Verdicts::is_empty")]
    pub verdicts: Verdicts,
    /// `#email!`: the field's own marker, or the one it inherits with `->`.
    /// The element's default applies when neither gives one.
    #[serde(skip)]
    pub strictness: Option<Strictness>,
    /// Notes on capabilities and actions: `sort"newest first"`.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub notes: std::collections::BTreeMap<String, String>,
}

impl Props {
    pub fn is_empty(&self) -> bool {
        self.value.is_none()
            && self.refers_to.is_none()
            && self.capabilities.is_empty()
            && self.actions.is_empty()
            && self.rules.is_empty()
            && self.givens.is_empty()
            && self.accepts.is_empty()
            && self.rejects.is_empty()
            && self.verdicts.is_empty()
            && self.transform.is_none()
    }

    /// `self` layered over `base`: lists are concatenated, own transform wins.
    fn over(&self, base: &Props) -> Props {
        let mut out = base.clone();
        for c in &self.capabilities {
            if !out.capabilities.contains(c) {
                out.capabilities.push(c.clone());
            }
        }
        for a in &self.actions {
            if !out.actions.contains(a) {
                out.actions.push(a.clone());
            }
        }
        out.rules.extend(self.rules.iter().cloned());
        out.notes.extend(self.notes.clone());
        out.givens.extend(self.givens.iter().cloned());
        out.accepts.extend(self.accepts.iter().cloned());
        out.rejects.extend(self.rejects.iter().cloned());
        if self.verdicts.accepted.is_some() {
            out.verdicts.accepted = self.verdicts.accepted.clone();
        }
        if self.verdicts.rejected.is_some() {
            out.verdicts.rejected = self.verdicts.rejected.clone();
        }
        if self.target.is_some() {
            out.value = self.value.clone();
            out.refers_to = self.refers_to.clone();
            out.target = self.target.clone();
        }
        if self.transform.is_some() {
            out.transform = self.transform.clone();
        }
        out.strictness = self.strictness.or(base.strictness);
        out
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Field {
    pub name: String,
    /// `#email!` / `#bio?`, or else the element's.
    #[serde(skip_serializing_if = "Strictness::is_default")]
    pub strictness: Strictness,
    /// `#email"company domain only"`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// `#lastname->firstname` inherits from `firstname`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inherits: Option<String>,
    /// What was written on this field itself.
    #[serde(skip_serializing_if = "Props::is_empty")]
    pub own: Props,
    /// Own props layered over everything inherited.
    pub resolved: Props,
    #[serde(skip)]
    pub span: Span,
    /// Copied in from a base by `->`.
    #[serde(skip)]
    pub inherited: bool,
}

/// A whole file's model as the lock hashes it (its spec hash): its elements,
/// or, when it has file-level kept comments, `{"comments": […], "elements":
/// […]}`. Frozen, so every lock written so far still verifies: what
/// `--format json` prints is [`Output`], which may grow.
pub struct Model<'a> {
    pub notes: &'a [String],
    pub elements: &'a [Element],
}

impl Serialize for Model<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        if self.notes.is_empty() {
            return self.elements.serialize(s);
        }
        let mut m = s.serialize_struct("Model", 2)?;
        m.serialize_field("comments", self.notes)?;
        m.serialize_field("elements", self.elements)?;
        m.end()
    }
}

/// A whole file's model as `stoic FILE --format json` prints it: always an
/// object, `{"elements": […]}`, with `"comments": […]` after them when the
/// file has file-level kept comments. One shape whatever the file holds, so
/// tooling reads `elements` and never has to check for an array.
#[derive(Serialize)]
pub struct Output<'a> {
    pub elements: &'a [Element],
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    pub comments: &'a [String],
}

/// The text of a document's file-level kept comments.
pub fn notes(doc: &ast::Document) -> Vec<String> {
    doc.comments.iter().map(|c| c.text.clone()).collect()
}

impl Element {
    /// `self` without kept comments, at any depth: what a test's definition
    /// covers, so editing guidance never changes a test. Serializes as a
    /// copy with them taken out would, without copying.
    pub fn without_comments(&self) -> Trimmed<'_> {
        Trimmed {
            element: self,
            comments: false,
            tests: true,
        }
    }

    /// `self` without the tests among its children, at any depth: what a
    /// definition's hash covers. Serializes as a copy without them would.
    pub fn without_tests(&self) -> Trimmed<'_> {
        Trimmed {
            element: self,
            comments: true,
            tests: false,
        }
    }
}

/// An element as it serializes with, at every depth, its kept comments
/// (unless `comments`) and the children that are tests (unless `tests`)
/// left out: byte for byte what serializing a copy with them removed
/// gives, without making the copy.
#[derive(Clone, Copy)]
pub struct Trimmed<'e> {
    pub element: &'e Element,
    pub comments: bool,
    pub tests: bool,
}

impl Trimmed<'_> {
    /// The children it keeps.
    fn children(&self) -> impl Iterator<Item = Trimmed<'_>> + Clone {
        let keep = *self;
        self.element
            .children
            .iter()
            .filter(move |c| keep.tests || c.expects.is_empty())
            .map(move |c| Trimmed { element: c, ..keep })
    }
}

impl Serialize for Trimmed<'_> {
    /// What `#[derive(Serialize)]` on [`Element`] writes, field for field
    /// (the same names, order and `skip_serializing_if`s), with the left-out
    /// comments and children gone. Every field is named, so a new one
    /// doesn't compile until it's written here too.
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        struct Seq<I>(I);
        impl<I: Iterator<Item = T> + Clone, T: Serialize> Serialize for Seq<I> {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_seq(self.0.clone())
            }
        }
        let Element {
            tag,
            note,
            comments,
            strictness,
            expects,
            givens,
            repeated,
            name,
            like,
            like_name: _,
            binding,
            events,
            fields,
            children: _,
            span: _,
            inherited: _,
        } = self.element;
        let comments: &[String] = if self.comments { comments } else { &[] };
        let children = self.children();
        let mut st = s.serialize_struct("Element", 14)?;
        st.serialize_field("tag", tag)?;
        macro_rules! field {
            ($key:literal, $value:expr, $skip:expr) => {
                if $skip {
                    st.skip_field($key)?;
                } else {
                    st.serialize_field($key, $value)?;
                }
            };
        }
        field!("note", note, note.is_none());
        field!("comments", comments, comments.is_empty());
        field!("strictness", strictness, Strictness::is_default(strictness));
        field!("expects", expects, expects.is_empty());
        field!("givens", givens, givens.is_empty());
        field!("repeated", repeated, !*repeated);
        field!("name", name, name.is_none());
        field!("like", like, like.is_none());
        field!("binding", binding, binding.is_none());
        field!("events", events, events.is_empty());
        field!("fields", fields, fields.is_empty());
        field!(
            "children",
            &Seq(children.clone()),
            children.clone().next().is_none()
        );
        st.end()
    }
}

/// Where each named element sits in a resolved tree, as the child positions
/// leading to it: the first one in document order, as a walk would find it.
/// Built once, so looking an element up by name doesn't walk the tree.
#[derive(Debug, Default)]
pub struct ElementIndex(HashMap<String, Vec<usize>>);

impl ElementIndex {
    pub fn new(els: &[Element]) -> Self {
        fn walk(els: &[Element], path: &mut Vec<usize>, out: &mut HashMap<String, Vec<usize>>) {
            for (i, e) in els.iter().enumerate() {
                path.push(i);
                if let Some(n) = &e.name
                    && !out.contains_key(n)
                {
                    out.insert(n.clone(), path.clone());
                }
                walk(&e.children, path, out);
                path.pop();
            }
        }
        let mut out = HashMap::new();
        walk(els, &mut Vec::new(), &mut out);
        ElementIndex(out)
    }

    /// The element named `name` in `els`, the tree this index was built from.
    pub fn get<'e>(&self, els: &'e [Element], name: &str) -> Option<&'e Element> {
        let (first, rest) = self.0.get(name)?.split_first()?;
        let mut e = els.get(*first)?;
        for &i in rest {
            e = e.children.get(i)?;
        }
        Some(e)
    }
}

/// Analyze a document on its own; `->file.name` references resolve against
/// the working directory on disk.
pub fn analyze(doc: &ast::Document) -> (Vec<Element>, Vec<Diagnostic>) {
    analyze_in(doc, None, &FsLoader)
}

/// Analyze a document located at `origin` (references resolve next to it),
/// loading other files through `loader`.
pub fn analyze_in(
    doc: &ast::Document,
    origin: Option<&Path>,
    loader: &dyn Loader,
) -> (Vec<Element>, Vec<Diagnostic>) {
    let session = Session::new(loader);
    session.enter(origin);
    let a = analyze_with(doc, origin, &session);
    (a.elements, a.diags)
}

/// A document's analysis.
pub struct Analysis {
    /// The document with every `->` applied.
    pub nodes: Vec<ast::Node>,
    pub elements: Vec<Element>,
    pub diags: Vec<Diagnostic>,
    /// Problems in other files it uses, at the `->` that uses them.
    pub deps: Vec<(Span, String)>,
}

/// [`analyze_in`] within a [`Session`] shared with the files it uses.
pub fn analyze_with(doc: &ast::Document, origin: Option<&Path>, session: &Session) -> Analysis {
    let mut diags = Vec::new();
    check_unique_names(doc, &mut diags);

    let root = Resolver::root(origin, doc);
    let mut resolver = Resolver::new(session, &root);
    let mut resolved: Vec<ast::Node> = doc
        .nodes
        .iter()
        .map(|n| resolver.resolve(n, &root, &mut diags))
        .collect();
    // Inherited values were classified in their own file; these are ours.
    resolver.classify(&mut resolved, &root);

    // Problems inside inherited content belong to the file that defines it,
    // so lowering only reports on what this file wrote.
    let elements: Vec<Element> = resolved
        .iter()
        .map(|n| element(n, Strictness::Must, &mut diags))
        .collect();

    diags.sort_by_key(|d| d.span.start);
    diags.dedup();
    Analysis {
        nodes: resolved,
        elements,
        diags,
        deps: resolver.deps,
    }
}

/// Lower `node`, whose enclosing element's strictness is `outer`.
fn element(node: &ast::Node, outer: Strictness, diags: &mut Vec<Diagnostic>) -> Element {
    let strictness = node.strictness.unwrap_or(outer);
    if node.expects.is_empty() && !node.inherited {
        for g in &node.givens {
            diags.push(Diagnostic::error(
                g.span,
                "`^` (a given step) only makes sense on a test element",
            ));
        }
    }
    Element {
        tag: node.tag.name.clone(),
        note: node.note.clone(),
        comments: node.comments.iter().map(|c| c.text.clone()).collect(),
        strictness,
        expects: node
            .expects
            .iter()
            .map(|e| Expect {
                text: e.text.clone(),
                negated: e.negated,
                exact: e.exact,
                label: e.label.as_ref().map(|l| l.name.clone()),
            })
            .collect(),
        givens: node.givens.iter().map(|g| g.text.clone()).collect(),
        repeated: node.repeated,
        name: node.name.as_ref().map(|i| i.name.clone()),
        like: node.base.as_ref().map(|r| r.text()),
        like_name: node.base.as_ref().map(|r| r.name().to_string()),
        binding: node.binding.as_ref().map(|(b, _)| b.clone()),
        events: lower_events(node, strictness, diags),
        fields: lower_fields(node, strictness, diags),
        children: node
            .children
            .iter()
            .map(|c| element(c, strictness, diags))
            .collect(),
        span: node.span,
        inherited: node.inherited,
    }
}

fn lower_events(node: &ast::Node, outer: Strictness, diags: &mut Vec<Diagnostic>) -> Vec<Event> {
    let mut out: Vec<Event> = Vec::new();
    for e in &node.events {
        let name = match &e.name {
            EventName::Named(id) => id.name.as_str(),
            EventName::All(_) => "*",
        };
        // `@click="toggle" @~click` is one event with a handler and an
        // animation; only a real clash (two handlers, two animations) warns.
        if let Some(prev) = out.iter_mut().find(|x| x.name == name) {
            let mut clash = Vec::new();
            match (&prev.handler, &e.handler) {
                (Some(_), Some(_)) => clash.push("handler"),
                (None, Some((h, _))) => prev.handler = Some(h.clone()),
                _ => {}
            }
            match (prev.animation, e.anim) {
                (Some(_), Some(_)) => clash.push("animation"),
                (None, Some(a)) => prev.animation = Some(a),
                _ => {}
            }
            prev.background |= e.background;
            if let Some(m) = e.strictness {
                prev.strictness = m;
            }
            if prev.note.is_none() {
                prev.note = e.note.clone();
            }
            let message = if clash.is_empty() {
                format!(
                    "`@{name}` is split in two; write it once as `{}`",
                    spelled(prev)
                )
            } else {
                format!(
                    "`@{name}` already has a {}; this one is ignored",
                    clash.join(" and an ")
                )
            };
            if !e.inherited {
                diags.push(Diagnostic::warning(e.span, message));
            }
            continue;
        }
        out.push(Event {
            name: name.to_string(),
            handler: e.handler.as_ref().map(|(h, _)| h.clone()),
            animation: e.anim,
            background: e.background,
            strictness: e.strictness.unwrap_or(outer),
            note: e.note.clone(),
        });
    }
    out
}

/// How an event is written in source: `@&~+click="add draft"`.
pub fn spelled(e: &Event) -> String {
    let anim = match e.animation {
        None => "",
        Some(Speed::Normal) => "~",
        Some(Speed::Fast) => "~+",
        Some(Speed::Slow) => "~-",
    };
    let anim = format!("{}{anim}", if e.background { "&" } else { "" });
    let handler = match &e.handler {
        None => String::new(),
        Some(h) if h.chars().all(crate::lexer::is_ident_char) => format!("={h}"),
        Some(h) => format!("={h:?}"),
    };
    format!("@{anim}{}{handler}", e.name)
}

fn own_props(f: &ast::Field, diags: &mut Vec<Diagnostic>) -> Props {
    let mut p = Props::default();
    for a in &f.args {
        p.notes.extend(a.notes.iter().cloned());
        match &a.kind {
            ArgKind::Capability(c) => p.capabilities.push(c.name.clone()),
            ArgKind::Actions(list) => p.actions.extend(list.iter().map(|i| i.name.clone())),
            ArgKind::Limit(cmp, n) => {
                let before = contradiction(&p.rules);
                p.rules.push(Rule::Limit {
                    cmp: *cmp,
                    value: *n,
                });
                // Reported once, on the limit that leaves nothing.
                if before.is_none()
                    && let Some(c) = contradiction(&p.rules)
                {
                    diags.push(
                        Diagnostic::error(
                            a.span,
                            format!("the limits on `{}` contradict each other: {c}", f.name.name),
                        )
                        .with_code(crate::span::code::CONTRADICTORY_LIMITS),
                    );
                }
            }
            ArgKind::NotContains(s) => {
                if s.is_empty() {
                    diags.push(Diagnostic::warning(a.span, "`!\"\"` forbids nothing"));
                }
                p.rules.push(Rule::NotContains { value: s.clone() });
            }
            ArgKind::Matches(s) => p.rules.push(Rule::Matches { value: s.clone() }),
            ArgKind::Given(s) => p.givens.push(s.clone()),
            ArgKind::Or(v) => p.rules.push(Rule::Or { value: v.clone() }),
            ArgKind::Verdict { accepted, value } => {
                let slot = if *accepted {
                    &mut p.verdicts.accepted
                } else {
                    &mut p.verdicts.rejected
                };
                let (sign, which) = if *accepted {
                    ('+', "an accepted")
                } else {
                    ('-', "a rejected")
                };
                match slot {
                    Some(first) => diags.push(Diagnostic::error(
                        a.span,
                        format!(
                            "`#{}` already says what {which} example reports ({sign}=>={:?}); give it once, and say an example's own right after it: `{sign}=V=>=\"…\"`",
                            f.name.name, first.value
                        ),
                    )),
                    None => {
                        *slot = Some(Verdict {
                            value: value.clone(),
                            span: a.span,
                        })
                    }
                }
            }
            ArgKind::Example {
                accepted,
                value,
                literal,
                reports,
            } => {
                let example = Example {
                    value: value.clone(),
                    literal: *literal,
                    reports: reports.as_ref().map(|r| Verdict {
                        value: r.clone(),
                        span: a.span,
                    }),
                };
                if *accepted {
                    p.accepts.push(example);
                } else {
                    p.rejects.push(example);
                }
            }
        }
    }
    if let Some(Transform::Describe(t, _)) = &f.transform {
        p.transform = Some(t.clone());
    }
    // A value that names an element is a reference; anything else is a value.
    let shown = f.value.as_ref().map(ast::Ref::display);
    if f.refers == Some(true) {
        p.refers_to = shown;
    } else {
        p.value = shown;
    }
    p.target = f.value.clone();
    p.strictness = f.strictness;
    p
}

fn lower_fields(node: &ast::Node, outer: Strictness, diags: &mut Vec<Diagnostic>) -> Vec<Field> {
    // First declaration of each name wins; later ones are reported.
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut decls: Vec<&ast::Field> = Vec::new();
    for f in &node.fields {
        if index.contains_key(f.name.name.as_str()) {
            if f.inherited {
                continue;
            }
            diags.push(Diagnostic::warning(
                f.name.span,
                format!("`#{}` is declared more than once", f.name.name),
            ));
            continue;
        }
        index.insert(&f.name.name, decls.len());
        decls.push(f);
    }

    let own: Vec<Props> = decls
        .iter()
        .map(|f| {
            let mut found = Vec::new();
            let p = own_props(f, &mut found);
            if !f.inherited {
                diags.append(&mut found);
            }
            p
        })
        .collect();
    let mut resolved: Vec<Option<Props>> = vec![None; decls.len()];

    // Resolve each field by walking its inheritance chain. Problems on an
    // inherited field's own `->` were reported where it's defined.
    for i in 0..decls.len() {
        let mut found = Vec::new();
        resolve(
            i,
            &decls,
            &index,
            &own,
            &mut resolved,
            &mut Vec::new(),
            &mut found,
        );
        if !decls[i].inherited {
            diags.append(&mut found);
        }
    }

    // `#b(<5)->a` with `#a(>10)`: fine apart, contradictory together.
    for (i, f) in decls.iter().enumerate() {
        let Some(Transform::Inherit(target)) = &f.transform else {
            continue;
        };
        let (Some(&j), Some(all)) = (index.get(target.name.as_str()), &resolved[i]) else {
            continue;
        };
        let base_ok = resolved[j]
            .as_ref()
            .is_none_or(|b| contradiction(&b.rules).is_none());
        // Reported on what this file wrote: the field, or else what it inherits.
        let at = [f, decls[j]].into_iter().find(|f| !f.inherited);
        if let Some(at) = at
            && base_ok
            && contradiction(&own[i].rules).is_none()
            && let Some(c) = contradiction(&all.rules)
        {
            diags.push(
                Diagnostic::error(
                    at.span,
                    format!(
                        "the limits on `{}` contradict the ones it inherits from `{}`: {c}",
                        f.name.name, target.name
                    ),
                )
                .with_code(crate::span::code::CONTRADICTORY_LIMITS),
            );
        }
    }

    decls
        .iter()
        .zip(own)
        .zip(resolved)
        .map(|((f, own), resolved)| Field {
            name: f.name.name.clone(),
            strictness: resolved
                .as_ref()
                .unwrap_or(&own)
                .strictness
                .unwrap_or(outer),
            note: f.note.clone(),
            inherits: match &f.transform {
                Some(Transform::Inherit(id)) if index.contains_key(id.name.as_str()) => {
                    Some(id.name.clone())
                }
                _ => None,
            },
            resolved: resolved.unwrap_or_else(|| own.clone()),
            own,
            span: f.span,
            inherited: f.inherited,
        })
        .collect()
}

/// One side of the range a field's limits leave: `>5` is `5`, strict; `>=5`
/// is `5`, not strict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bound {
    pub value: u32,
    pub strict: bool,
}

/// Limits nothing can satisfy: the tightest lower and upper bound, which
/// leave no value between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Contradiction {
    pub lower: Bound,
    pub upper: Bound,
}

impl std::fmt::Display for Contradiction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (lo, hi) = (self.lower, self.upper);
        write!(
            f,
            "nothing is both {} {} and {} {}",
            if lo.strict { "more than" } else { "at least" },
            lo.value,
            if hi.strict { "less than" } else { "at most" },
            hi.value
        )
    }
}

/// The bounds `rules`' limits leave, if nothing fits them.
///
/// A limit holds for a value that meets it as a length *or* as a number
/// (see [`crate::checks::violations`]), and numbers include decimals and
/// negatives: `5.5` meets `>5, <6` and `-1` meets `<0`. So limits contradict
/// only when no real number lies between them: the lower bound is above the
/// upper one, or they meet at a value one of them excludes (`>5, <=5`).
/// Lengths, being whole numbers, never fit where no number does.
pub fn contradiction(rules: &[Rule]) -> Option<Contradiction> {
    let mut lower: Option<Bound> = None;
    let mut upper: Option<Bound> = None;
    // The tighter of two bounds: further in, or strict at the same value.
    let tighter = |old: Option<Bound>, new: Bound, below: bool| match old {
        Some(o) if o.value == new.value => Some(Bound {
            value: o.value,
            strict: o.strict || new.strict,
        }),
        Some(o) if (o.value > new.value) == below => Some(o),
        _ => Some(new),
    };
    for r in rules {
        if let Rule::Limit { cmp, value } = r {
            let at = |strict| Bound {
                value: *value,
                strict,
            };
            match cmp {
                Cmp::Gt => lower = tighter(lower, at(true), true),
                Cmp::Ge => lower = tighter(lower, at(false), true),
                Cmp::Lt => upper = tighter(upper, at(true), false),
                Cmp::Le => upper = tighter(upper, at(false), false),
                Cmp::Eq => {
                    lower = tighter(lower, at(false), true);
                    upper = tighter(upper, at(false), false);
                }
            }
        }
    }
    let (lower, upper) = (lower?, upper?);
    let empty =
        lower.value > upper.value || (lower.value == upper.value && (lower.strict || upper.strict));
    empty.then_some(Contradiction { lower, upper })
}

fn resolve(
    i: usize,
    decls: &[&ast::Field],
    index: &HashMap<&str, usize>,
    own: &[Props],
    resolved: &mut Vec<Option<Props>>,
    stack: &mut Vec<usize>,
    diags: &mut Vec<Diagnostic>,
) {
    if resolved[i].is_some() {
        return;
    }
    let result = match &decls[i].transform {
        Some(Transform::Inherit(target)) => match index.get(target.name.as_str()) {
            None => {
                let names: Vec<_> = decls
                    .iter()
                    .map(|d| d.name.name.as_str())
                    .filter(|n| *n != decls[i].name.name)
                    .collect();
                let hint = if names.is_empty() {
                    String::new()
                } else {
                    format!(" (fields here: {})", names.join(", "))
                };
                diags.push(Diagnostic::error(
                    target.span,
                    format!("unknown field `{}`{hint}", target.name),
                ));
                own[i].clone()
            }
            Some(&j) if j == i || stack.contains(&j) => {
                let mut chain: Vec<&str> =
                    stack.iter().map(|&k| decls[k].name.name.as_str()).collect();
                chain.push(&decls[i].name.name);
                chain.push(&target.name);
                diags.push(Diagnostic::error(
                    target.span,
                    format!("circular inheritance: {}", chain.join(" -> ")),
                ));
                own[i].clone()
            }
            Some(&j) => {
                stack.push(i);
                resolve(j, decls, index, own, resolved, stack, diags);
                stack.pop();
                own[i].over(resolved[j].as_ref().expect("just resolved"))
            }
        },
        _ => own[i].clone(),
    };
    resolved[i] = Some(result);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    fn run(src: &str) -> (Vec<Element>, Vec<Diagnostic>) {
        let (doc, d) = parse(src);
        assert!(d.is_empty(), "{d:?}");
        analyze(&doc)
    }

    /// Hashes are of these bytes: a [`Trimmed`] view must serialize as a
    /// copy with the same things removed does, for every element of every
    /// spec at hand, in each of its four ways.
    #[test]
    fn a_trimmed_element_serializes_as_a_trimmed_copy() {
        fn copy(e: &Element, comments: bool, tests: bool) -> Element {
            let mut e = e.clone();
            fn strip(e: &mut Element, comments: bool, tests: bool) {
                if !comments {
                    e.comments.clear();
                }
                if !tests {
                    e.children.retain(|c| c.expects.is_empty());
                }
                e.children
                    .iter_mut()
                    .for_each(|c| strip(c, comments, tests));
            }
            strip(&mut e, comments, tests);
            e
        }
        fn each(els: &[Element], seen: &mut usize) {
            for e in els {
                for (comments, tests) in
                    [(true, true), (false, true), (true, false), (false, false)]
                {
                    let view = Trimmed {
                        element: e,
                        comments,
                        tests,
                    };
                    assert_eq!(
                        serde_json::to_string(&view).unwrap(),
                        serde_json::to_string(&copy(e, comments, tests)).unwrap(),
                    );
                    assert_eq!(
                        serde_json::to_string_pretty(&view).unwrap(),
                        serde_json::to_string_pretty(&copy(e, comments, tests)).unwrap(),
                    );
                }
                *seen += 1;
                each(&e.children, seen);
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        for dir in ["spec", "tests/fixtures", "examples/results"] {
            crate::lock::walk_ext(&root.join(dir), "stoic", &mut files).unwrap();
        }
        let mut seen = 0;
        for f in &files {
            let src = std::fs::read_to_string(f).unwrap();
            let (doc, _) = parse(&src);
            let (els, _) = analyze_in(&doc, Some(f), &FsLoader);
            each(&els, &mut seen);
        }
        // Every kind of field: comments, tests among children, notes,
        // strictness, repeats, reuse, bindings, events.
        let (els, _) = run(r#"<!--! file -->
<form!"note":f=accounts #a(+"x", -"y") @submit?="save" @~hover>
  <!--! inside -->
  <row* #b />
  <test:t=f @submit =>"saved" />
  <list:l->f #-a />
</form>
<test:u=f #a="x" @submit =>"ok" =>n="1" />"#);
        each(&els, &mut seen);
        assert!(seen > 500, "only {seen} elements compared");
    }

    #[test]
    fn event_names_pass_through() {
        let (els, d) = run(r#"<button @clk="increment" @swipe_left @* />"#);
        assert!(d.is_empty(), "{d:?}");
        let names: Vec<_> = els[0].events.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["clk", "swipe_left", "*"]);
    }

    #[test]
    fn same_event_merges_handler_and_animation() {
        let (els, d) = run(r#"<button @click="toggle playing" @~+click />"#);
        assert_eq!(d.len(), 1);
        assert!(
            d[0].message.contains(r#"`@~+click="toggle playing"`"#),
            "{d:?}"
        );
        assert_eq!(els[0].events.len(), 1);
        assert_eq!(els[0].events[0].handler.as_deref(), Some("toggle playing"));
        assert_eq!(els[0].events[0].animation, Some(Speed::Fast));

        let (_, d) = run(r#"<button @click=a @click=b />"#);
        assert_eq!(d.len(), 1);
        assert!(d[0].message.contains("already has a handler"));
    }

    #[test]
    fn given_steps_belong_to_tests() {
        let (els, d) = run(r#"<a @go /><test:t=a ^"one" ^"two" @go =>"ok" />"#);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(els[1].givens, ["one", "two"]);
        let json = serde_json::to_value(&els[1]).unwrap();
        assert_eq!(json["givens"], serde_json::json!(["one", "two"]));
        assert!(
            serde_json::to_value(&els[0])
                .unwrap()
                .get("givens")
                .is_none()
        );

        let (_, d) = run(r#"<form ^"ada signed up" @go />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(
            d[0].message,
            "`^` (a given step) only makes sense on a test element"
        );
        assert_eq!(d[0].span, Span::new(6, 22));
    }

    #[test]
    fn given_steps_on_fields_are_fine_and_inherited() {
        let (els, d) = run(
            r#"<cart #qty(^"on a fresh cart", >=1, ^"add('penny', value)", +=1) #max(^"then checkout", <=9)->qty #n />"#,
        );
        assert!(d.is_empty(), "{d:?}");
        let f = &els[0].fields;
        assert_eq!(
            f[0].resolved.givens,
            ["on a fresh cart", "add('penny', value)"]
        );
        // Inherited along with the rules, the base's steps first.
        assert_eq!(f[1].own.givens, ["then checkout"]);
        assert_eq!(
            f[1].resolved.givens,
            ["on a fresh cart", "add('penny', value)", "then checkout"]
        );
        let json = serde_json::to_value(&f[0]).unwrap();
        assert_eq!(
            json["resolved"]["givens"],
            serde_json::json!(["on a fresh cart", "add('penny', value)"])
        );
        assert_eq!(
            json["resolved"]["accepts"],
            serde_json::json!([{ "literal": "1" }])
        );
        assert!(
            serde_json::to_value(&f[2]).unwrap()["resolved"]
                .get("givens")
                .is_none()
        );
    }

    #[test]
    fn inheritance_chains() {
        let (els, d) = run(r#"<form #a(>1)->"trimmed" #b->a #c("email")->b />"#);
        assert!(d.is_empty(), "{d:?}");
        let c = &els[0].fields[2];
        assert_eq!(c.inherits.as_deref(), Some("b"));
        assert_eq!(c.resolved.rules.len(), 2);
        assert_eq!(c.resolved.transform.as_deref(), Some("trimmed"));
    }

    #[test]
    fn forward_reference_works() {
        let (els, d) = run(r#"<form #b->a #a(sort) />"#);
        assert!(d.is_empty());
        assert_eq!(els[0].fields[0].resolved.capabilities, vec!["sort"]);
    }

    #[test]
    fn cycle_and_unknown() {
        let (_, d) = run(r#"<form #a->b #b->a #c->nope />"#);
        assert_eq!(d.len(), 2, "{d:?}");
        assert!(d.iter().any(|x| x.message.contains("circular")));
        assert!(d.iter().any(|x| x.message.contains("unknown field `nope`")));
    }

    #[test]
    fn strictness_defaults_to_the_enclosing_element() {
        let (els, d) = run(
            r#"<form! #a #b?(<=5) @submit @hover?><input #c @x /><input? #d! @y /></form><p #e @z />"#,
        );
        assert!(d.is_empty(), "{d:?}");
        let f = &els[0];
        assert_eq!(f.strictness, Strictness::Strict);
        let fields = |el: &Element| el.fields.iter().map(|f| f.strictness).collect::<Vec<_>>();
        let events = |el: &Element| el.events.iter().map(|e| e.strictness).collect::<Vec<_>>();
        use Strictness::*;
        assert_eq!(fields(f), vec![Strict, Soft]);
        assert_eq!(events(f), vec![Strict, Soft]);
        assert_eq!(f.children[0].strictness, Strict);
        assert_eq!(fields(&f.children[0]), vec![Strict]);
        assert_eq!(events(&f.children[0]), vec![Strict]);
        assert_eq!(f.children[1].strictness, Soft);
        assert_eq!(fields(&f.children[1]), vec![Strict]);
        assert_eq!(events(&f.children[1]), vec![Soft]);
        assert_eq!(els[1].strictness, Must);
        assert_eq!(fields(&els[1]), vec![Must]);

        // A split event takes the marker it was given.
        let (els, _) = run(r#"<b @click=go @~click! />"#);
        assert_eq!(events(&els[0]), vec![Strict]);

        // JSON names it only when it isn't the default.
        let json = serde_json::to_string(&els).unwrap();
        assert!(json.contains(r#""strictness":"strict""#), "{json}");
        let (els, _) = run("<b #x @y />");
        let json = serde_json::to_string(&els).unwrap();
        assert!(!json.contains("strictness"), "{json}");
    }

    #[test]
    fn inherited_fields_carry_markers() {
        let (els, d) = run(r#"<form #a!(>1) #b->a #c?->a #d->c #e />"#);
        assert!(d.is_empty(), "{d:?}");
        let got: Vec<_> = els[0].fields.iter().map(|f| f.strictness).collect();
        use Strictness::*;
        assert_eq!(got, vec![Strict, Strict, Soft, Soft, Must]);
    }

    #[test]
    fn contradictory_limits() {
        let (_, d) = run(r#"<form #a(>10, <5) />"#);
        assert_eq!(d.len(), 1);
        // Reported once, on the limit that leaves nothing.
        let (_, d) = run(r#"<form #a(>10, <5, <3) />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].span, Span::new(14, 16));
    }

    #[test]
    fn limits_contradict_only_when_no_number_fits() {
        let limit = |cmp, value| Rule::Limit { cmp, value };
        let msg = |rules: &[Rule]| contradiction(rules).map(|c| c.to_string());
        use Cmp::*;
        for (rules, want) in [
            // 5.5 fits; so does any number in between.
            (vec![limit(Gt, 5), limit(Lt, 6)], None),
            (vec![limit(Ge, 5), limit(Le, 5)], None),
            (vec![limit(Eq, 5), limit(Ge, 5), limit(Le, 5)], None),
            // -1 is a number, and less than 0.
            (vec![limit(Lt, 0)], None),
            (vec![limit(Gt, u32::MAX)], None),
            (vec![limit(Le, 0), limit(Ge, 0)], None),
            (
                vec![limit(Gt, 5), limit(Lt, 5)],
                Some("nothing is both more than 5 and less than 5"),
            ),
            (
                vec![limit(Ge, 5), limit(Lt, 5)],
                Some("nothing is both at least 5 and less than 5"),
            ),
            (
                vec![limit(Gt, 5), limit(Le, 5)],
                Some("nothing is both more than 5 and at most 5"),
            ),
            (
                vec![limit(Eq, 5), limit(Gt, 5)],
                Some("nothing is both more than 5 and at most 5"),
            ),
            (
                vec![limit(Eq, 3), limit(Eq, 4)],
                Some("nothing is both at least 4 and at most 3"),
            ),
            // The tightest bound on each side is the one quoted.
            (
                vec![limit(Gt, 2), limit(Ge, 10), limit(Lt, 7), limit(Le, 5)],
                Some("nothing is both at least 10 and at most 5"),
            ),
            (
                vec![limit(Ge, 5), limit(Gt, 5), limit(Le, 5)],
                Some("nothing is both more than 5 and at most 5"),
            ),
        ] {
            assert_eq!(msg(&rules).as_deref(), want, "{rules:?}");
        }
    }

    #[test]
    fn inherited_limits_can_contradict() {
        let (_, d) = run(r#"<f #a(>10) #b(<5)->a />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(
            d[0].message,
            "the limits on `b` contradict the ones it inherits from `a`: nothing is both more than 10 and less than 5"
        );
        assert_eq!(d[0].span, Span::new(11, 20));
        // Through a chain, reported where the clash appears.
        let (_, d) = run(r#"<f #a(>10) #b->a #c(=3)->b />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains("`c`"), "{d:?}");
        // A base that contradicts itself is reported once, on the base.
        let (_, d) = run(r#"<f #a(>10, <5) #b(<3)->a />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        // Compatible limits are fine, with only decimals between them too.
        let (_, d) = run(r#"<f #a(>1) #b(<5)->a />"#);
        assert!(d.is_empty(), "{d:?}");
        let (_, d) = run(r#"<f #a(>5) #b(<6)->a />"#);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(contradiction(&[]), None);
    }

    #[test]
    fn limits_up_to_the_largest_whole_number_are_fine() {
        // Numbers above it, and below 0, meet these.
        let (_, d) = run(r#"<form #a(>4294967295) #b(>=4294967295) #c(<=4294967295) #d(<0) />"#);
        assert!(d.is_empty(), "{d:?}");
        // A larger one is one error, quoting the limit as written.
        let (doc, d) = parse("<form #a(>99999999999) #b(<=4294967296, >5) />");
        assert!(analyze(&doc).1.is_empty());
        let got: Vec<_> = d.iter().map(|d| (d.message.as_str(), d.span)).collect();
        assert_eq!(
            got,
            vec![
                (
                    "`>99999999999` is too large: limits go up to 4294967295",
                    Span::new(9, 21)
                ),
                (
                    "`<=4294967296` is too large: limits go up to 4294967295",
                    Span::new(26, 38)
                ),
            ]
        );
        // As part of a reference it's just text.
        let (_, d) = run("<b->x-99999999999 />");
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(
            d[0].message
                .starts_with("no element named `x-99999999999` in this file"),
            "{d:?}"
        );
    }
}
