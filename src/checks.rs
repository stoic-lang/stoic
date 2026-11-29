//! Tests defined in `.stoic` files, validated against the spec.
//!
//! Two kinds:
//! - field examples: `#username(>=3, +"ada", -"a b")`: "ada" must be
//!   accepted, "a b" rejected;
//! - test elements: `<test:ok=signup #username="ada" @submit =>"account exists">`:
//!   an element with `=>` expectations, bound to what it tests.
//!
//! Each test gets a stable, identifier-safe ID (`signup_username_accepts_ada`,
//! `ok`) that the implementation must use as its test name, and a canonical
//! definition that `stoic lock` hashes so tests can't be loosened unnoticed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde::Serialize;

use crate::ast::{self, Cmp, Ref, Strictness};
use crate::resolve::{Loader, Report, Resolver, Session, problems_at};
use crate::sema::{Element, ElementIndex, Example, Field, Props, Rule, Verdict};
use crate::span::{Diagnostic, Span, code};

#[derive(Debug, Clone, Serialize)]
pub struct TestCase {
    /// What the test must be named in the implementation.
    pub id: String,
    /// One line for people and agents.
    pub summary: String,
    /// Canonical text; its hash goes in `stoic.lock`.
    pub definition: String,
    /// What the test is bound to: the target element of a test element
    /// (`signup`), the field of an example (`signup.username`). Empty unless
    /// summaries and definitions were written.
    #[serde(skip)]
    pub target: String,
    #[serde(skip)]
    pub span: Span,
    /// For a field example: the field and the raw value, to tell apart
    /// values whose IDs collide.
    #[serde(skip)]
    example: Option<(String, String)>,
    /// For a field example: what it shares with the field's other examples
    /// (the field and how examples are tried) and what is its own (`accepts
    /// 1`), so a list can state the shared part once. `None` otherwise.
    #[serde(skip)]
    pub group: Option<(String, String)>,
    /// A test element's checked values (`=>="…"`, `=>total="…"`), in order:
    /// what it must report back as observed. Empty for every other test.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Check>,
    /// Where each of `checks` is written, in order (what `stoic lock` and
    /// `stoic verify` point at when a value changes).
    #[serde(skip)]
    pub check_spans: Vec<Span>,
    /// The definition it tests, as the lock's `target` records it: a test
    /// element's bound element (`money`), a field example's nearest named
    /// element written here (not copied in by `->`). `None` for an example
    /// of an unnamed element, and unless summaries and definitions were
    /// written.
    #[serde(skip)]
    pub element: Option<String>,
    /// The definitions outside its target that its definition covers
    /// through `->` reuse, directly; what they reuse in turn is added when
    /// a lock is built (see [`crate::lock::build`]). Unsorted, may repeat.
    #[serde(skip)]
    pub reads: Vec<String>,
}

/// A value a test checks exactly: `=>="{ ok: true }"`, or `=>total="1800"`
/// with its label. The test reports what it observed (`pass ID = …`, `pass
/// ID total = …`) and `stoic verify` compares the two, whitespace aside
/// (see [`crate::results::normalize`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Check {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// As written in the spec.
    pub value: String,
}

impl Check {
    /// How the check is named in messages and results: `t`, or `t total`.
    pub fn name(&self, id: &str) -> String {
        match &self.label {
            Some(l) => format!("{id} {l}"),
            None => id.to_string(),
        }
    }
}

/// The line that starts the part of a definition taken from what the test
/// is bound to: `rules: …` (a field example's field rules; a test element's
/// input rules), followed in a test element by `spec: …` (its target's
/// resolved spec). It is the last line but one (test element) or the last
/// (example), and neither it nor the `spec:` line can hold a line break
/// (quoted values and JSON write one as `\n`), so the last match is it.
const TARGET_PART: &str = "\nrules: ";

/// The test's own part of `definition`: everything up to (not including) its
/// `rules:` line, so without the `rules:` and `spec:` lines. That's its ID,
/// target name, note, steps, inputs, action and expectations (an example's
/// field, verb and value, and steps). `stoic lock` stores its hash as the
/// test's `own` hash, so `stoic verify` can tell a test that was edited from
/// one whose target changed. A definition without a `rules:` line is all its
/// own.
pub fn own_part(definition: &str) -> &str {
    // Every match starts a line, and the `rules:` line is the last line or
    // the one before: looking at those two line starts finds the last
    // match without searching the `spec:` line (a whole spec) for it.
    let rules = &TARGET_PART[1..];
    if let Some(last) = definition.rfind('\n') {
        if definition[last + 1..].starts_with(rules) {
            return &definition[..last];
        }
        if let Some(before) = definition[..last].rfind('\n')
            && definition[before + 1..last].starts_with(rules)
        {
            return &definition[..before];
        }
    }
    match definition.rfind(TARGET_PART) {
        Some(i) => &definition[..i],
        None => definition,
    }
}

struct Ctx<'a, 's> {
    elements: &'a [Element],
    /// `elements` by name, so a test finds its target without a walk.
    index: ElementIndex,
    dir: PathBuf,
    session: &'a Session<'s>,
    /// Whether to write each test's summary and definition, or (for
    /// [`check_with`]) only what its ID and diagnostics need.
    full: bool,
    /// Warnings about problems in the files tests are bound to.
    deps: RefCell<Vec<(Span, String)>>,
    /// Each target's spec as a test's definition writes it, by the
    /// element: written once however many tests it has. With the report a
    /// target in another file is in, so the element stays where it is.
    specs: RefCell<HashMap<*const Element, Written>>,
}

/// A target's spec as written (see [`Ctx::spec_of`]), with what holds it.
type Written = (Option<Rc<Report>>, Rc<str>);

impl Ctx<'_, '_> {
    /// `target`'s whole resolved spec without kept comments, as JSON: what
    /// a test's definition (and so its hash) covers.
    fn spec_of(&self, target: &Target) -> Rc<str> {
        let written = |e: &Element| -> Rc<str> {
            serde_json::to_string(&e.without_comments())
                .expect("IR serializes")
                .into()
        };
        let (key, report) = match target {
            Target::Here(e) => (*e as *const Element, None),
            Target::There(report, _) => (&**target as *const Element, Some(Rc::clone(report))),
            // Made for this test alone.
            Target::Owned(e) => return written(e),
        };
        if let Some((_, spec)) = self.specs.borrow().get(&key) {
            return Rc::clone(spec);
        }
        let spec = written(target);
        self.specs
            .borrow_mut()
            .insert(key, (report, Rc::clone(&spec)));
        spec
    }
}

/// Collect and validate every test in a document. `elements` is its
/// analysis (from [`crate::sema::analyze_in`]).
pub fn collect(
    doc: &ast::Document,
    elements: &[Element],
    origin: Option<&Path>,
    loader: &dyn Loader,
) -> (Vec<TestCase>, Vec<Diagnostic>) {
    let session = Session::new(loader);
    session.enter(origin);
    // Tests are checked on the document as resolved, with `->` applied.
    let nodes = crate::sema::analyze_with(doc, origin, &session).nodes;
    let t = collect_with(&nodes, elements, origin, &session);
    (t.tests, t.diags)
}

/// The tests a document defines.
pub struct Tests {
    pub tests: Vec<TestCase>,
    pub diags: Vec<Diagnostic>,
    /// Problems in other files that tests are bound to.
    pub deps: Vec<(Span, String)>,
}

/// [`collect`] within a [`Session`] shared with the files it uses. `nodes`
/// is the document with every `->` applied, and `elements` its lowering.
pub fn collect_with(
    nodes: &[ast::Node],
    elements: &[Element],
    origin: Option<&Path>,
    session: &Session,
) -> Tests {
    run(nodes, elements, origin, session, true)
}

/// [`collect_with`] for the diagnostics alone (compiling, an editor):
/// `tests` comes back empty, and the definitions `stoic lock` hashes (each
/// test's target serialized whole) aren't written.
pub fn check_with(
    nodes: &[ast::Node],
    elements: &[Element],
    origin: Option<&Path>,
    session: &Session,
) -> Tests {
    let mut t = run(nodes, elements, origin, session, false);
    t.tests.clear();
    t
}

fn run(
    nodes: &[ast::Node],
    elements: &[Element],
    origin: Option<&Path>,
    session: &Session,
    full: bool,
) -> Tests {
    let ctx = Ctx {
        elements,
        index: ElementIndex::new(elements),
        dir: Resolver::dir_of(origin),
        session,
        full,
        deps: RefCell::default(),
        specs: RefCell::default(),
    };
    let mut tests = Vec::new();
    let mut diags = Vec::new();
    walk(
        nodes,
        elements,
        None,
        &Place::default(),
        &ctx,
        &mut tests,
        &mut diags,
    );

    // IDs are what implementations are matched by, so they must be unique.
    // An example whose value only slugs like another's (`Ada`, `ADA`) gets a
    // short suffix from its raw value.
    // Each ID taken so far, with the example (if any) that took it.
    let mut seen: HashMap<String, Option<(String, String)>> = HashMap::new();
    for t in &mut tests {
        if let Some(prev) = seen.get(&t.id)
            && let Some((_, raw)) = &t.example
            && *prev != t.example
        {
            let hash = crate::lock::sha256_hex(raw.as_bytes());
            let alt = format!("{}_{}", t.id, &hash[..6]);
            if !seen.contains_key(&alt) {
                t.id = alt;
            }
        }
        if !seen.contains_key(&t.id) {
            seen.insert(t.id.clone(), t.example.clone());
            continue;
        }
        let message = match &t.example {
            Some((field, _)) => format!(
                "two examples on `{field}` map to the same ID `{}`; drop the repeated one",
                t.id
            ),
            None => format!(
                "two tests have the ID `{}`; give the elements different names",
                t.id
            ),
        };
        diags.push(Diagnostic::error(t.span, message).with_code(code::DUPLICATE_TEST_ID));
    }
    Tests {
        tests,
        diags,
        deps: ctx.deps.into_inner(),
    }
}

/// Walk the resolved tree. Elements inherited through `->` are tested again
/// in the element that reuses them, so they're owned by it: `g.input`, with
/// IDs like `g_input_u_accepts_b` for `<form:g->f>` with an inherited `<input>`.
fn walk(
    nodes: &[ast::Node],
    elements: &[Element],
    prefix: Option<&str>,
    place: &Place,
    ctx: &Ctx,
    tests: &mut Vec<TestCase>,
    diags: &mut Vec<Diagnostic>,
) {
    for (n, e) in nodes.iter().zip(elements) {
        let base = e.name.as_deref().unwrap_or(&e.tag);
        let owner = match prefix {
            Some(p) if e.inherited => format!("{p}.{base}"),
            _ => base.to_string(),
        };
        // The nearest definition written here, which its fields' examples
        // test (an inherited copy belongs to the element reusing it).
        let named = if !e.inherited && e.expects.is_empty() && e.name.is_some() {
            e.name.as_deref()
        } else {
            place.named
        };
        // Where `e`'s inherited content came from: what copied `e` in, and
        // what `e` itself reuses.
        let mut origins: Vec<&str> = if e.inherited {
            place.origins.clone()
        } else {
            Vec::new()
        };
        origins.extend(e.like_name.as_deref());
        let start = tests.len();
        examples(e, &owner, ctx.full, tests, diags);
        if ctx.full {
            for t in &mut tests[start..] {
                t.element = named.map(str::to_string);
                t.reads = origins.iter().map(|o| o.to_string()).collect();
            }
        }
        if !e.expects.is_empty() {
            let start = tests.len();
            scenario(n, e, &owner, ctx, tests, diags);
            // An inherited test's own text came from where it was copied.
            if ctx.full && e.inherited {
                for t in &mut tests[start..] {
                    t.reads.extend(place.origins.iter().map(|o| o.to_string()));
                }
            }
        }
        let inner = if e.inherited {
            prefix
        } else {
            Some(owner.as_str())
        };
        let below = Place { named, origins };
        walk(&n.children, &e.children, inner, &below, ctx, tests, diags);
    }
}

/// Where [`walk`] is in the resolved tree.
#[derive(Default)]
struct Place<'a> {
    /// The nearest named element around it that is written in this file
    /// (not a test, not copied in by `->`).
    named: Option<&'a str>,
    /// When it is inherited, the names whose `->` reuse copied it in.
    origins: Vec<&'a str>,
}

/// The names `e` and the elements inside it reuse with `->`, except those
/// defined inside `e` itself: where its resolved spec copies something in
/// from. In document order, possibly repeated.
pub fn reused_outside(e: &Element) -> Vec<String> {
    fn names<'e>(e: &'e Element, out: &mut Vec<&'e str>) {
        out.extend(e.name.as_deref());
        e.children.iter().for_each(|c| names(c, out));
    }
    fn likes(e: &Element, out: &mut Vec<String>) {
        out.extend(e.like_name.clone());
        e.children.iter().for_each(|c| likes(c, out));
    }
    let mut inside = Vec::new();
    e.children.iter().for_each(|c| names(c, &mut inside));
    let mut out = Vec::new();
    likes(e, &mut out);
    out.retain(|n| !inside.contains(&n.as_str()));
    out
}

// ---------------------------------------------------------------- examples

/// The tests `e`'s fields' examples define; with `full`, their summaries
/// and definitions too.
fn examples(
    e: &Element,
    owner: &str,
    full: bool,
    tests: &mut Vec<TestCase>,
    out: &mut Vec<Diagnostic>,
) {
    for f in &e.fields {
        let mut diags = Vec::new();
        let p = &f.resolved;
        // The field's note and transform are part of what its examples
        // test (free text can be what rejects one; a transform runs before
        // the rules), written only when the field has them, so other
        // examples hash as they always have.
        let rules = if full {
            let mut r = rules_text(&p.rules, f.strictness);
            if let Some(n) = &f.note {
                r.push_str(&format!("; note {n:?}"));
            }
            if let Some(t) = &p.transform {
                r.push_str(&format!("; transform {t:?}"));
            }
            r
        } else {
            String::new()
        };
        for v in &p.accepts {
            let broken = example_violations(v, &p.rules);
            // A transform (`->"trimmed"`) runs before the rules, and Stoic
            // can't apply one in words: the example may be fine after it.
            if let Some(t) = &p.transform
                && !broken.is_empty()
            {
                diags.push(
                    Diagnostic::warning(
                        f.span,
                        format!(
                            "{} breaks {} as written; fine if `{t}` makes it valid",
                            v.written(true),
                            broken.join(", ")
                        ),
                    )
                    .with_code(code::INVALID_EXAMPLE),
                );
            } else if !broken.is_empty() {
                diags.push(
                    Diagnostic::error(
                        f.span,
                        format!(
                            "example {} breaks `{}`'s rule {}",
                            v.written(true),
                            f.name,
                            broken.join(", ")
                        ),
                    )
                    .with_code(code::INVALID_EXAMPLE),
                );
            }
            if p.rejects.contains(v) {
                diags.push(
                    Diagnostic::error(
                        f.span,
                        format!(
                            "{} is both accepted and rejected by `{}`",
                            v.shown(),
                            f.name
                        ),
                    )
                    .with_code(code::INVALID_EXAMPLE),
                );
            }
            tests.push(example_test(owner, f, v, true, &rules, full));
        }
        for v in &p.rejects {
            // Something has to be able to reject it: a formal rule it breaks,
            // or free text the reader applies (a quoted rule, a note, or a
            // transform, which may turn it into something the rules reject).
            let free_text = f.note.is_some()
                || p.transform.is_some()
                || p.rules.iter().any(|r| matches!(r, Rule::Matches { .. }));
            if let Some(or) = Rule::allowing(&p.rules, v) {
                // `|null` takes it whatever else the rules say, so no note
                // or transform can reject it either.
                diags.push(
                    Diagnostic::error(
                        f.span,
                        format!(
                            "example {} can't be rejected: {} is allowed by `|{or}`; drop one of them",
                            v.written(false),
                            v.shown()
                        ),
                    )
                    .with_code(code::INVALID_EXAMPLE),
                );
            } else if example_violations(v, &p.rules).is_empty() && !free_text {
                diags.push(Diagnostic::error(
                    f.span,
                    format!(
                        "nothing in `{}`'s rules rejects {}; add a rule it breaks, or a quoted rule or note that explains why",
                        f.name,
                        v.shown()
                    ),
                ).with_code(code::INVALID_EXAMPLE));
            }
            tests.push(example_test(owner, f, v, false, &rules, full));
        }
        // An example that reports nothing is a pass or fail its test body
        // decides; with a verdict, verify compares what it observed.
        for (accepted, vs) in [(true, &p.accepts), (false, &p.rejects)] {
            if vs.is_empty() || vs.iter().all(|v| verdict(p, v, accepted).is_some()) {
                continue;
            }
            let (which, sign, an) = if accepted {
                ("accepted", '+', "an accepted")
            } else {
                ("rejected", '-', "a rejected")
            };
            diags.push(
                Diagnostic::warning(
                    f.span,
                    format!(
                        "#{}'s {which} examples have nothing verify can compare; add {sign}=>=\"…\" (what {an} example reports)",
                        f.name
                    ),
                )
                .with_code(code::UNCHECKED_EXAMPLES),
            );
        }
        // Rules are prose and only examples are tests, so on a field whose
        // examples are tested, a rule with no witness among them isn't
        // checked: dropping it would fail no test. Said once its examples
        // are otherwise valid.
        let valid = diags.iter().all(Diagnostic::is_enforcement);
        if valid && (!p.accepts.is_empty() || !p.rejects.is_empty()) {
            for r in &p.rules {
                for m in missing_witnesses(r, p) {
                    diags.push(
                        Diagnostic::warning(
                            f.span,
                            format!("untested-rule: #{}'s rule {}", f.name, m),
                        )
                        .with_code(code::UNTESTED_RULE),
                    );
                }
            }
        }
        // An inherited field's examples are checked where they're written.
        if !f.inherited {
            out.append(&mut diags);
        }
    }
}

/// The test that example `v` of field `f` (on `owner`) defines: accepted,
/// or rejected. `rules` is the field's rules as text (empty unless `full`).
fn example_test(
    owner: &str,
    f: &Field,
    v: &Example,
    accepted: bool,
    rules: &str,
    full: bool,
) -> TestCase {
    let verb = if accepted { "accepts" } else { "rejects" };
    let reports = verdict(&f.resolved, v, accepted);
    // What it must report, as a test element's checked value reads.
    let checked = reports
        .map(|r| {
            format!(
                "; expect exactly {:?} (reported back and compared)",
                r.value
            )
        })
        .unwrap_or_default();
    let (summary, definition) = if full {
        let shown = v.shown();
        // The kind is part of the test: `+=1` (the number) isn't `+"1"`.
        let kind = if v.literal { "literal " } else { "" };
        let givens = &f.resolved.givens;
        // How it's tried (`^` steps, in order) comes first, as in a test
        // element's summary; without steps, it reads as it always has.
        let summary = if givens.is_empty() {
            format!("`{owner}.{}` {verb} {shown}{checked}", f.name)
        } else {
            format!(
                "`{owner}.{}`: given {}; {verb} {shown}{checked}",
                f.name,
                givens.join(", ")
            )
        };
        (
            summary,
            // Steps and a verdict are only written when there are some, so
            // examples without them hash as they always have.
            format!(
                "example {owner}.{} {verb} {kind}{shown}\n{}{}rules: {rules}",
                f.name,
                givens
                    .iter()
                    .map(|g| format!("step {g:?}\n"))
                    .collect::<String>(),
                reports
                    .map(|r| format!("expect exactly {:?}\n", r.value))
                    .unwrap_or_default()
            ),
        )
    } else {
        Default::default()
    };
    TestCase {
        id: format!(
            "{}_{}_{verb}_{}",
            slug(owner),
            slug(&f.name),
            slug(&v.value)
        ),
        group: full.then(|| {
            let head = if f.resolved.givens.is_empty() {
                format!("`{owner}.{}`", f.name)
            } else {
                format!(
                    "`{owner}.{}`, given {}",
                    f.name,
                    f.resolved.givens.join(", ")
                )
            };
            (head, format!("{verb} {}{checked}", v.shown()))
        }),
        summary,
        definition,
        target: if full {
            format!("{owner}.{}", f.name)
        } else {
            String::new()
        },
        span: f.span,
        checks: reports
            .map(|r| Check {
                label: None,
                value: r.value.clone(),
            })
            .into_iter()
            .collect(),
        check_spans: reports.map(|r| r.span).into_iter().collect(),
        element: None,
        reads: Vec::new(),
        // A literal is told apart from the same text: `+=1` isn't `+"1"`.
        example: Some((
            f.name.clone(),
            if v.literal {
                format!("={}", v.value)
            } else {
                v.value.clone()
            },
        )),
    }
}

/// What example `v` of a field with props `p` reports: its own verdict, or
/// else the field's for accepted (or rejected) examples.
fn verdict<'p>(p: &'p Props, v: &'p Example, accepted: bool) -> Option<&'p Verdict> {
    v.reports.as_ref().or(p.verdicts.of(accepted))
}

// ---------------------------------------------------------------- scenarios

fn scenario(
    n: &ast::Node,
    e: &Element,
    owner: &str,
    ctx: &Ctx,
    tests: &mut Vec<TestCase>,
    diags: &mut Vec<Diagnostic>,
) {
    let Some(_) = &e.name else {
        diags.push(Diagnostic::error(
            n.tag.span,
            format!(
                "a test needs a name, which becomes its ID: `<{}:my_test=…>`",
                n.tag.name
            ),
        ));
        return;
    };
    // A test's ID is its name (as written, so not slugged); an inherited
    // one's is prefixed with its owner's: `suite_ok`.
    let name = &owner.replace('.', "_");
    check_labels(n, name, diags);
    let Some(target_ref) = &n.binding_ref else {
        diags.push(Diagnostic::error(
            n.tag.span,
            format!(
                "a test is bound to what it tests: `<{}:{name}=signup …>`",
                n.tag.name
            ),
        ));
        return;
    };
    let found = match ctx.find(target_ref, diags) {
        Ok(t) => t,
        Err((kind, msg)) => {
            diags.push(Diagnostic::error(target_ref.span, msg).with_code(kind));
            return;
        }
    };
    let target: &Element = &found;
    let target_name = target_ref.text();

    // Inputs: `#field="value"`, each a real field of the target.
    let mut inputs: Vec<(String, String)> = Vec::new();
    // What else each input says (`#u"typed"!="ada"`), for the definition.
    let mut input_extras: Vec<String> = Vec::new();
    let mut input_rules: Vec<String> = Vec::new();
    let mut invalid: Option<(Span, String)> = None;
    for f in &n.fields {
        let Some(value) = &f.value else {
            diags.push(Diagnostic::error(
                f.span,
                format!("test inputs are values: `#{}=\"…\"`", f.name.name),
            ));
            continue;
        };
        let value = value.display();
        let Some(tf) = target.fields.iter().find(|x| x.name == f.name.name) else {
            let names: Vec<&str> = target.fields.iter().map(|x| x.name.as_str()).collect();
            diags.push(
                Diagnostic::error(
                    f.name.span,
                    format!(
                        "`{target_name}` has no field `{}` (fields: {})",
                        f.name.name,
                        list(&names)
                    ),
                )
                .with_code(code::UNKNOWN_FIELD),
            );
            continue;
        };
        let p: &Props = &tf.resolved;
        // Inputs are untyped: `#d=null` is the value `|null` allows.
        let allowed = Rule::allowing(&p.rules, &Example::literal(value.clone())).is_some();
        let mut broken = if allowed {
            Vec::new()
        } else {
            violations(&value, &p.rules)
        };
        if p.rejects.contains(&Example::text(value.clone())) {
            broken.push("its `-` examples".into());
        }
        if !broken.is_empty() && invalid.is_none() {
            invalid = Some((
                f.span,
                format!(
                    "`{}` = {value:?} breaks {}",
                    f.name.name,
                    broken.join(" and ")
                ),
            ));
        }
        if ctx.full {
            input_rules.push(format!("{}: {}", f.name.name, formal_rules(&p.rules)));
        }
        if ctx.full {
            input_extras.push(input_extra(f, e));
        }
        inputs.push((f.name.name.clone(), value));
    }

    // The action: exactly one event the target has.
    let actions: Vec<&ast::Event> = n.events.iter().collect();
    let action = match actions.as_slice() {
        [] => {
            diags.push(Diagnostic::error(
                n.tag.span,
                format!("test `{name}` needs one action, like `@submit`"),
            ));
            None
        }
        [one, rest @ ..] => {
            for extra in rest {
                diags.push(Diagnostic::error(
                    extra.span,
                    "a test has exactly one action",
                ));
            }
            let ev = match &one.name {
                ast::EventName::Named(id) => id.name.clone(),
                ast::EventName::All(_) => "*".into(),
            };
            let known = target.events.iter().any(|t| t.name == ev || t.name == "*");
            if !known {
                let names: Vec<&str> = target.events.iter().map(|t| t.name.as_str()).collect();
                diags.push(
                    Diagnostic::error(
                        one.span,
                        format!(
                            "`{target_name}` has no event `{ev}` (events: {})",
                            list(&names)
                        ),
                    )
                    .with_code(code::UNKNOWN_EVENT),
                );
            }
            // `@go"twice"`: how the action is done, as the prose says it;
            // only written when there is one, so other tests hash as they
            // always have. `@add="'c', 199"`: what it is called with,
            // verbatim.
            let how = one
                .note
                .as_ref()
                .map(|n| format!(" ({n:?})"))
                .unwrap_or_default();
            // `@&~go!`: in the background, animated, strict; for the
            // definition only, and only when written.
            let marked = format!("{}{ev}{}", event_prefix(one), marker(one.strictness));
            Some(match &one.handler {
                Some((args, _)) => (
                    format!("{ev}{how} with {args:?}"),
                    format!("{marked}{how} with {args:?}"),
                ),
                None => (format!("{ev}{how}"), format!("{marked}{how}")),
            })
        }
    };

    // An input that breaks a rule has to come with something that must not happen.
    if let Some((span, why)) = invalid
        && !e.expects.iter().any(|x| x.negated)
    {
        diags.push(Diagnostic::error(
            span,
            format!("{why}, so test `{name}` must say what must not happen: add `=>!\"…\"`"),
        ));
    }

    // Only a checked value is compared: without one, verify sees only the
    // test's own word (`pass`). Reported where the test is written.
    if !e.inherited && !e.expects.iter().any(|x| x.exact) {
        diags.push(
            Diagnostic::warning(
                n.tag.span,
                format!(
                    "test `{name}` has nothing verify can compare; add =>label=\"…\" (what the test observes)"
                ),
            )
            .with_code(code::UNCHECKED_TEST),
        );
    }

    if !ctx.full {
        tests.push(TestCase {
            id: name.to_string(),
            summary: String::new(),
            definition: String::new(),
            target: String::new(),
            span: n.open_span,
            example: None,
            group: None,
            checks: Vec::new(),
            check_spans: Vec::new(),
            element: None,
            reads: Vec::new(),
        });
        return;
    }
    let (action, action_def) = action.unwrap_or_default();
    let given: Vec<String> = inputs.iter().map(|(k, v)| format!("{k} = {v:?}")).collect();
    // `tag <check!*>`: the tag and its markers, when it isn't a plain test.
    let head = if n.tag.name != "test" || n.strictness.is_some() || n.repeated {
        format!(
            "tag <{}{}{}>\n",
            n.tag.name,
            marker(n.strictness),
            if n.repeated { "*" } else { "" }
        )
    } else {
        String::new()
    };
    // The elements inside it, but the tests among them (each has its own
    // entry), without kept comments (guidance, in the file's rest).
    let inside: Vec<crate::sema::Trimmed> = e
        .children
        .iter()
        .filter(|c| c.expects.is_empty())
        .map(|c| crate::sema::Trimmed {
            element: c,
            comments: false,
            tests: false,
        })
        .collect();
    let inside = if inside.is_empty() {
        String::new()
    } else {
        format!(
            "\ninside {}",
            serde_json::to_string(&inside).expect("IR serializes")
        )
    };
    // Steps come first, in order, then the inputs: what has happened, then
    // what's entered.
    let setup: Vec<String> = e.givens.iter().cloned().chain(given.clone()).collect();
    // The definition's wording is frozen in every lock (`expect no "…"`);
    // only the summary reads `must not "…"`.
    // A checked value adds `expect exactly "…"` (`expect exactly total
    // "…"`), a line no plain expectation can write.
    let expects: Vec<String> = e
        .expects
        .iter()
        .map(|x| match (x.exact, &x.label) {
            (true, Some(l)) => format!("expect exactly {l} {:?}", x.text),
            (true, None) => format!("expect exactly {:?}", x.text),
            (false, _) => format!("expect{} {:?}", if x.negated { " no" } else { "" }, x.text),
        })
        .collect();
    let expects_said: Vec<String> = e
        .expects
        .iter()
        .map(crate::render::prose::summary_expect)
        .collect();
    tests.push(TestCase {
        group: None,
        id: name.to_string(),
        summary: format!(
            "test of `{target_name}`{}: given {}; on {action}; {}",
            crate::render::prose::note(e.note.as_deref()),
            if setup.is_empty() {
                "nothing".to_string()
            } else {
                setup.join(", ")
            },
            expects_said.join("; ")
        ),
        // The target's whole resolved spec is part of the test: changing
        // what's tested (even in another, unlocked file) changes the hash.
        definition: format!(
            "test {name}\ntarget {target_name}\n{head}{}{}{}\naction {action_def}\n{}{inside}\nrules: {}\nspec: {}",
            e.note
                .as_ref()
                .map(|n| format!("note {n:?}\n"))
                .unwrap_or_default(),
            // Only written when there are steps, so tests without any hash
            // as they always have.
            e.givens
                .iter()
                .map(|g| format!("step {g:?}\n"))
                .collect::<String>(),
            given
                .iter()
                .zip(&input_extras)
                .map(|(g, x)| format!("given {g}{x}"))
                .collect::<Vec<_>>()
                .join("\n"),
            expects.join("\n"),
            input_rules.join("; "),
            // Kept comments are guidance, not part of the test.
            ctx.spec_of(&found),
        ),
        target: target_name.to_string(),
        span: n.open_span,
        example: None,
        checks: e
            .expects
            .iter()
            .filter(|x| x.exact)
            .map(|x| Check {
                label: x.label.clone(),
                value: x.text.clone(),
            })
            .collect(),
        check_spans: {
            // The element's expectations are the node's, in order; one
            // reused from elsewhere points at the test itself.
            let written: Vec<Span> = n
                .expects
                .iter()
                .filter(|x| x.exact)
                .map(|x| x.span)
                .collect();
            let n_checks = e.expects.iter().filter(|x| x.exact).count();
            if written.len() == n_checks {
                written
            } else {
                vec![n.open_span; n_checks]
            }
        },
        element: Some(target_ref.name().to_string()),
        reads: reused_outside(target),
    });
}

/// `!`, `?` or nothing: a marker as written.
fn marker(s: Option<Strictness>) -> &'static str {
    s.map_or("", |m| m.marker())
}

/// `&` (in the background) and `~`, `~+` or `~-` (animated), as written
/// before an event's name.
fn event_prefix(ev: &ast::Event) -> String {
    let anim = match ev.anim {
        None => "",
        Some(ast::Speed::Normal) => "~",
        Some(ast::Speed::Fast) => "~+",
        Some(ast::Speed::Slow) => "~-",
    };
    format!("{}{anim}", if ev.background { "&" } else { "" })
}

/// What a test's input `f` says beyond its name and value, for the
/// definition: its marker as written (`!`), then ` with {…}`, the rest of
/// the field (its note, arguments, …) as `e`, the test, resolved it.
/// Nothing for a plain input, so it hashes as it always has.
fn input_extra(f: &ast::Field, e: &Element) -> String {
    let mut out = marker(f.strictness).to_string();
    let Some(field) = e.fields.iter().find(|x| x.name == f.name.name) else {
        return out;
    };
    let Ok(serde_json::Value::Object(mut m)) = serde_json::to_value(field) else {
        return out;
    };
    // The name and value are written already; the strictness as resolved
    // also says the enclosing element's, so the marker stands for it.
    m.remove("name");
    m.remove("strictness");
    for k in ["own", "resolved"] {
        if let Some(serde_json::Value::Object(p)) = m.get_mut(k) {
            p.remove("value");
            p.remove("refers_to");
            if p.is_empty() {
                m.remove(k);
            }
        }
    }
    if !m.is_empty() {
        out.push_str(&format!(" with {}", serde_json::Value::Object(m)));
    }
    out
}

/// A test that checks several values must label each, differently, so its
/// reports (`pass ID label = …`) say which is which.
fn check_labels(n: &ast::Node, name: &str, diags: &mut Vec<Diagnostic>) {
    let checked: Vec<&ast::Expect> = n.expects.iter().filter(|x| x.exact).collect();
    if checked.len() > 1
        && let Some(x) = checked.iter().find(|x| x.label.is_none())
    {
        diags.push(Diagnostic::error(
            x.span,
            format!("test `{name}` checks several values, so each needs a label: `=>total=\"…\"`"),
        ));
    }
    let mut seen: Vec<&str> = Vec::new();
    for l in checked.iter().filter_map(|x| x.label.as_ref()) {
        if seen.contains(&l.name.as_str()) {
            diags.push(Diagnostic::error(
                l.span,
                format!(
                    "test `{name}` checks `{}` twice; give each value its own label",
                    l.name
                ),
            ));
        }
        seen.push(&l.name);
    }
}

impl Ctx<'_, '_> {
    /// The element a test is bound to: here, or in another file. Problems
    /// in that file are a warning at the binding, as with `->`.
    /// `Err` is the error's [`code`] and message.
    fn find(
        &self,
        r: &Ref,
        diags: &mut Vec<Diagnostic>,
    ) -> Result<Target<'_>, (&'static str, String)> {
        let unknown = |msg: String| (code::UNKNOWN_ELEMENT, msg);
        let Some(rel) = r.file() else {
            return self
                .index
                .get(self.elements, r.name())
                .map(Target::Here)
                .ok_or_else(|| unknown(format!("no element named `{}` to test", r.name())));
        };
        let path = self.dir.join(&rel);
        let missing = || {
            (
                code::MISSING_FILE,
                format!("can't find `{rel}` (expected at {})", path.display()),
            )
        };
        let found = match self.session.report(&path) {
            Some(report) => {
                if let Some(message) = problems_at(r, &rel, &report) {
                    diags.push(
                        Diagnostic::warning(r.span, message.clone())
                            .with_code(code::PROBLEMS_IN_DEPENDENCY),
                    );
                    self.deps.borrow_mut().push((r.span, message));
                }
                let name = r.name();
                report
                    .element(name)
                    .is_some()
                    .then(|| Target::There(report, name.to_string()))
            }
            // Already being analyzed further up: just its elements.
            None => {
                let parsed = self.session.parsed(&path).ok_or_else(missing)?;
                let a = crate::sema::analyze_with(&parsed.doc, Some(&path), self.session);
                find_element(&a.elements, r.name())
                    .cloned()
                    .map(|e| Target::Owned(Box::new(e)))
            }
        };
        found.ok_or_else(|| unknown(format!("no element named `{}` in {rel}", r.name())))
    }
}

/// What a test is bound to: an element here, in another file's report, or
/// (for a file already being analyzed further up) analyzed just for this.
enum Target<'a> {
    Here(&'a Element),
    There(std::rc::Rc<crate::resolve::Report>, String),
    Owned(Box<Element>),
}

impl std::ops::Deref for Target<'_> {
    type Target = Element;
    fn deref(&self) -> &Element {
        match self {
            Target::Here(e) => e,
            Target::There(report, name) => report.element(name).expect("found before"),
            Target::Owned(e) => e,
        }
    }
}

pub fn find_element<'e>(els: &'e [Element], name: &str) -> Option<&'e Element> {
    for e in els {
        if e.name.as_deref() == Some(name) {
            return Some(e);
        }
        if let Some(hit) = find_element(&e.children, name) {
            return Some(hit);
        }
    }
    None
}

// ---------------------------------------------------------------- rules

/// The formal rules `value` breaks. A limit counts as broken only if it fails
/// both as a length and (for numbers) as a value, since the spec doesn't say
/// which one it means.
pub fn violations(value: &str, rules: &[Rule]) -> Vec<String> {
    let len = value.chars().count() as f64;
    let num: Option<f64> = plain_number(value).then(|| value.parse().ok()).flatten();
    let mut out = Vec::new();
    for r in rules {
        match r {
            Rule::Limit { cmp, value: n } => {
                let n = *n as f64;
                let ok = holds(*cmp, len, n) || num.is_some_and(|x| holds(*cmp, x, n));
                if !ok {
                    out.push(format!("`{} {}`", cmp.symbol(), n));
                }
            }
            Rule::NotContains { value: bad } if !bad.is_empty() && value.contains(bad.as_str()) => {
                out.push(format!("`!{bad:?}`"));
            }
            _ => {}
        }
    }
    out
}

fn holds(cmp: Cmp, x: f64, n: f64) -> bool {
    match cmp {
        Cmp::Gt => x > n,
        Cmp::Ge => x >= n,
        Cmp::Lt => x < n,
        Cmp::Le => x <= n,
        Cmp::Eq => x == n,
    }
}

/// The formal rules example `e` breaks: [`violations`] for text, and for a
/// literal (`+=1.5`), its limits checked against the value alone. A literal
/// isn't text, so it has no length and `!"…"` doesn't apply; `NaN` compares
/// false with everything, and `true`, `false` and `null` aren't numbers, so
/// they break every limit.
pub fn example_violations(e: &Example, rules: &[Rule]) -> Vec<String> {
    if !e.literal {
        return violations(&e.value, rules);
    }
    // `|null`: a value the field takes whatever its limits say.
    if Rule::allowing(rules, e).is_some() {
        return Vec::new();
    }
    let num: Option<f64> = e.value.parse().ok();
    rules
        .iter()
        .filter_map(|r| match r {
            Rule::Limit { cmp, value: n } => {
                let n = *n as f64;
                (!num.is_some_and(|x| holds(*cmp, x, n)))
                    .then(|| format!("`{} {}`", cmp.symbol(), n))
            }
            _ => None,
        })
        .collect()
}

/// How many formal rules of `elements`' fields lack a witness among their
/// examples (see [`missing_witnesses`]): a field without examples has
/// none, so each of its limits, `!"…"` and or-values counts. Dropping such
/// a rule fails no test, so it is enforced only as prose. Fields copied in
/// by `->` count where they're written, and test elements' inputs aren't
/// rules. Quoted rules (`"email"`) are prose already and aren't counted.
pub fn untested_rules(elements: &[Element]) -> usize {
    let mut n = 0;
    for e in elements.iter().filter(|e| !e.inherited) {
        if e.expects.is_empty() {
            for f in e.fields.iter().filter(|f| !f.inherited) {
                let p = &f.resolved;
                n += p
                    .rules
                    .iter()
                    .filter(|r| !missing_witnesses(r, p).is_empty())
                    .count();
            }
        }
        n += untested_rules(&e.children);
    }
    n
}

/// What rule `r` of a field with props `p` lacks to be tested, each said
/// as the end of a sentence that starts "#field's rule ": which example is
/// missing, and the one to add. Empty when its examples witness it:
///
/// - a limit needs an accepted example that meets it, and a rejected one
///   that breaks it *just outside* the bound: within one unit of it on the
///   failing side (less than one for `>`/`<`, which fail at the bound
///   itself). For a whole bound that's the next integer outside it (`>= 1`
///   needs 0, `> 1` needs 1, `<= 99` needs 100, `= 5` needs 4 or 6); a
///   decimal counts too (`>= 1` takes `-=0.5`, not `-=-5`; `> 1` takes
///   `-=0.5`, not `-=0`). A text example counts
///   by its length (whole, so `"ab"` for `>= 3`) or, if it is a plain
///   number, by its value, and must break the limit as both (see
///   [`violations`]);
/// - `!"…"` needs a rejected text example that contains the text;
/// - `|v` needs an accepted example equal to `v`.
///
/// Quoted rules are prose, and need nothing.
pub fn missing_witnesses(r: &Rule, p: &Props) -> Vec<String> {
    let one = std::slice::from_ref(r);
    match r {
        Rule::Limit { cmp, value } => {
            let n = f64::from(*value);
            let mut out = Vec::new();
            let accepted = p.accepts.iter().any(|v| {
                Rule::allowing(&p.rules, v).is_none() && example_violations(v, one).is_empty()
            });
            if !accepted {
                let at = match cmp {
                    Cmp::Gt => n + 1.0,
                    Cmp::Lt => n - 1.0,
                    Cmp::Ge | Cmp::Le | Cmp::Eq => n,
                };
                out.push(format!(
                    "`{} {value}` has no accepted example at or inside it; add {}",
                    cmp.symbol(),
                    suggestion(p, true, at)
                ));
            }
            let rejected = p.rejects.iter().any(|v| {
                !example_violations(v, one).is_empty()
                    && measures(v).iter().any(|m| {
                        // Within one unit of the bound; for a strict bound,
                        // which fails at the bound itself, less than one.
                        let d = (m - n).abs();
                        !holds(*cmp, *m, n)
                            && if matches!(cmp, Cmp::Gt | Cmp::Lt) {
                                d < 1.0
                            } else {
                                d <= 1.0
                            }
                    })
            });
            if !rejected {
                let (side, at) = match cmp {
                    Cmp::Ge => ("below", n - 1.0),
                    Cmp::Gt => ("below", n),
                    Cmp::Le => ("above", n + 1.0),
                    Cmp::Lt => ("above", n),
                    Cmp::Eq => ("outside", n + 1.0),
                };
                out.push(format!(
                    "`{} {value}` has no rejected example just {side} it; add {}",
                    cmp.symbol(),
                    suggestion(p, false, at)
                ));
            }
            out
        }
        Rule::NotContains { value: bad } if !bad.is_empty() => {
            let witnessed = p
                .rejects
                .iter()
                .any(|v| !v.literal && v.value.contains(bad.as_str()));
            if witnessed {
                return Vec::new();
            }
            // An accepted text with the forbidden text in its middle.
            let base = p
                .accepts
                .iter()
                .find(|v| !v.literal)
                .map_or("xx", |v| v.value.as_str());
            let mid = base.chars().count() / 2;
            let (head, tail): (String, String) = (
                base.chars().take(mid).collect(),
                base.chars().skip(mid).collect(),
            );
            vec![format!(
                "`!{bad:?}` has no rejected example containing {bad:?}; add -{:?}",
                format!("{head}{bad}{tail}")
            )]
        }
        Rule::Or { value } => {
            if p.accepts.iter().any(|v| Rule::allowing(one, v).is_some()) {
                Vec::new()
            } else {
                vec![format!(
                    "`|{value}` has no accepted example equal to it; add +={value}"
                )]
            }
        }
        Rule::NotContains { .. } | Rule::Matches { .. } => Vec::new(),
    }
}

/// What a limit measures of example `v`: a literal's value; a text's
/// length and, if it's a plain number, its value.
fn measures(v: &Example) -> Vec<f64> {
    if v.literal {
        return v
            .value
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .into_iter()
            .collect();
    }
    let mut out = vec![v.value.chars().count() as f64];
    if plain_number(&v.value)
        && let Ok(x) = v.value.parse::<f64>()
    {
        out.push(x);
    }
    out
}

/// The example to add for a limit of a field with props `p`, measuring
/// `at`: a value where the field's examples are values (`-=100`), the
/// number as text where they're all numbers as text (`-"100"`), and
/// otherwise a text that long, made from an accepted text example's
/// characters (`-"ad"` beside `+"ada"`), or said in words past 32.
fn suggestion(p: &Props, accepted: bool, at: f64) -> String {
    let sign = if accepted { '+' } else { '-' };
    let all = || p.accepts.iter().chain(&p.rejects);
    let number = if at.fract() == 0.0 {
        format!("{}", at as i64)
    } else {
        format!("{at}")
    };
    if all().any(|v| v.literal) {
        return format!("{sign}={number}");
    }
    if all().all(|v| plain_number(&v.value)) {
        return format!("{sign}{number:?}");
    }
    if at < 0.0 {
        return format!("{sign}={number}");
    }
    let len = at as usize;
    if len > 32 {
        let which = if accepted {
            "an accepted"
        } else {
            "a rejected"
        };
        return format!("{which} example {len} characters long");
    }
    let base: Vec<char> = p
        .accepts
        .iter()
        .find(|v| !v.literal && !v.value.is_empty())
        .map_or_else(|| vec!['a'], |v| v.value.chars().collect());
    let text: String = base.iter().cycle().take(len).collect();
    format!("{sign}{text:?}")
}

/// `12`, `-3`, `0.5`: only plain decimals count as numbers, so `1e1`,
/// `inf`, `NaN`, ` 7` or `+7` are checked as text (by their length).
pub fn plain_number(s: &str) -> bool {
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    let s = s.strip_prefix('-').unwrap_or(s);
    match s.split_once('.') {
        Some((int, frac)) => digits(int) && digits(frac),
        None => digits(s),
    }
}

/// A field's `rules` as an example's definition states them, with how
/// firmly they hold (`>= 3 (strict)`) unless that's the default: changing
/// a field's strictness, or its element's, changes what its examples test.
fn rules_text(rules: &[Rule], strictness: Strictness) -> String {
    let how = match strictness {
        Strictness::Must => "",
        Strictness::Strict => " (strict)",
        Strictness::Soft => " (can bend)",
    };
    format!("{}{how}", formal_rules(rules))
}

fn formal_rules(rules: &[Rule]) -> String {
    if rules.is_empty() {
        return "none".into();
    }
    rules
        .iter()
        .map(|r| match r {
            Rule::Limit { cmp, value } => format!("{} {value}", cmp.symbol()),
            Rule::NotContains { value } => format!("not contains {value:?}"),
            Rule::Matches { value } => format!("matches {value:?}"),
            Rule::Or { value } => format!("or {value}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `"a b"` → `a_b`, `ada@acme.com` → `ada_acme_com`, `日本` → `日本`:
/// letters and digits (any script, lowercased) joined by `_`, safe as a test
/// name in languages with Unicode identifiers.
///
/// What would otherwise be lost keeps a word, so an ID still says what it
/// tests: a sign before a number (`-1` → `minus_1`, `+1` → `plus_1`, `-0.5`
/// → `minus_0_5`) and whitespace at either end (`" SAVE10"` →
/// `space_save10`, `"a "` → `a_space`). A decimal point is a `_` like any
/// other punctuation: `1.5` → `1_5`.
pub fn slug(s: &str) -> String {
    // Its parts, each after a `_`: `space`, `minus` or `plus`, the text's
    // letters and digits lowercased (each run of anything else one `_`),
    // `space`; `blank` when there are none. Written into one string.
    let body = s.trim_matches(char::is_whitespace);
    let mut out = String::with_capacity(s.len() + 8);
    let part = |out: &mut String, p: &str| {
        if !out.is_empty() {
            out.push('_');
        }
        out.push_str(p);
    };
    if !body.is_empty() && s.starts_with(char::is_whitespace) {
        part(&mut out, "space");
    }
    let numeric =
        |r: &str| r.starts_with(|c: char| c.is_ascii_digit()) || r.starts_with("Infinity");
    let mut rest = body;
    for (sign, word) in [('-', "minus"), ('+', "plus")] {
        if let Some(r) = rest.strip_prefix(sign).filter(|r| numeric(r)) {
            part(&mut out, word);
            rest = r;
            break;
        }
    }
    // In the text: whether a letter or digit came yet, and whether
    // anything else came since the last one.
    let (mut started, mut gap) = (false, false);
    for c in rest.chars().flat_map(char::to_lowercase) {
        if !c.is_alphanumeric() {
            gap = started;
            continue;
        }
        if gap || (!started && !out.is_empty()) {
            out.push('_');
        }
        started = true;
        gap = false;
        out.push(c);
    }
    if !body.is_empty() && s.ends_with(char::is_whitespace) {
        part(&mut out, "space");
    }
    if out.is_empty() {
        out.push_str("blank");
    }
    out
}

fn list(names: &[&str]) -> String {
    if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;
    use crate::resolve::MapLoader;
    use crate::sema::analyze_in;

    /// [`slug`] as it was written before it built one string: the parts
    /// in a Vec, joined. IDs are locked, so the two must always agree.
    fn slug_by_parts(s: &str) -> String {
        let body = s.trim_matches(char::is_whitespace);
        let mut parts: Vec<String> = Vec::new();
        if !body.is_empty() && s.starts_with(char::is_whitespace) {
            parts.push("space".into());
        }
        let numeric =
            |r: &str| r.starts_with(|c: char| c.is_ascii_digit()) || r.starts_with("Infinity");
        let mut rest = body;
        for (sign, word) in [('-', "minus"), ('+', "plus")] {
            if let Some(r) = rest.strip_prefix(sign).filter(|r| numeric(r)) {
                parts.push(word.into());
                rest = r;
                break;
            }
        }
        let mut core = String::new();
        for c in rest.chars().flat_map(char::to_lowercase) {
            if c.is_alphanumeric() {
                core.push(c);
            } else if !core.ends_with('_') {
                core.push('_');
            }
        }
        let core = core.trim_matches('_');
        if !core.is_empty() {
            parts.push(core.to_string());
        }
        if !body.is_empty() && s.ends_with(char::is_whitespace) {
            parts.push("space".into());
        }
        if parts.is_empty() {
            "blank".into()
        } else {
            parts.join("_")
        }
    }

    #[test]
    fn slug_gives_the_ids_it_always_gave() {
        let pieces = [
            "",
            " ",
            "  ",
            "a",
            "A b",
            "_",
            "__x__",
            "-1",
            "+1",
            "-x",
            "+Infinity",
            "-Infinity",
            "1.5",
            "-",
            "+",
            "İ",
            "ß",
            "日本",
            "a-b_c d",
            "\t",
            "x\n",
            "!!",
            "a!!b",
            "ÉCOLE",
            "-0",
            "--1",
            "+-1",
            "Ⅻ",
            "x̃",
        ];
        let mut inputs: Vec<String> = Vec::new();
        for a in pieces {
            for b in pieces {
                inputs.push(format!("{a}{b}"));
                inputs.push(format!(" {a}{b} "));
            }
        }
        // And some pseudo-random strings over a mixed alphabet.
        let alphabet: Vec<char> = " _-+.1aZé日\tİß!x".chars().collect();
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        for _ in 0..5000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let len = (seed % 9) as usize;
            let s: String = (0..len)
                .map(|i| alphabet[((seed >> (i * 4)) % alphabet.len() as u64) as usize])
                .collect();
            inputs.push(s);
        }
        for s in &inputs {
            assert_eq!(slug(s), slug_by_parts(s), "{s:?}");
        }
    }

    /// The tests `src` defines, and its diagnostics but the enforcement
    /// warnings (see [`run_all`]), which most tests here aren't about.
    fn run(src: &str) -> (Vec<TestCase>, Vec<Diagnostic>) {
        let (tests, mut d) = run_all(src);
        d.retain(|d| !d.is_enforcement());
        (tests, d)
    }

    /// The tests `src` defines, and all its diagnostics.
    fn run_all(src: &str) -> (Vec<TestCase>, Vec<Diagnostic>) {
        let loader = MapLoader::default();
        let (doc, d) = parse(src);
        assert!(d.is_empty(), "{d:?}");
        let (els, d) = analyze_in(&doc, None, &loader);
        assert!(d.is_empty(), "{d:?}");
        collect(&doc, &els, None, &loader)
    }

    const SIGNUP: &str = r#"<form:signup #username(>=3, <=20, !" ", +"ada", -"a b", -"x") #email"company domain only"("email", +"ada@acme.com", -"ada@gmail.com") @submit="create account" />
"#;

    #[test]
    fn examples_become_tests() {
        let (tests, d) = run(SIGNUP);
        assert!(d.is_empty(), "{d:?}");
        let ids: Vec<&str> = tests.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "signup_username_accepts_ada",
                "signup_username_rejects_a_b",
                "signup_username_rejects_x",
                "signup_email_accepts_ada_acme_com",
                "signup_email_rejects_ada_gmail_com",
            ]
        );
    }

    #[test]
    fn examples_are_checked_against_rules() {
        let (_, d) = run(r#"<f #u(>=3, !" ", +"a b", -"fine") />"#);
        let msgs: Vec<&str> = d.iter().map(|d| d.message.as_str()).collect();
        assert!(
            msgs.iter()
                .any(|m| m.contains(r#"example +"a b" breaks `u`'s rule `>= 3`"#)
                    || m.contains("`!\" \"`")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains(r#"nothing in `u`'s rules rejects "fine""#)),
            "{msgs:?}"
        );
        // A limit only fails when it fails as both a length and a number.
        let (_, d) = run(r#"<f #zip(=5, +"02134") #n(>=3, +"10") />"#);
        assert!(d.is_empty(), "{d:?}");
    }

    #[test]
    fn examples_on_a_transformed_field_are_checked_as_written_with_a_warning() {
        let (tests, d) = run(r#"<f #u(>=3, !" ", +"  ada  ", +"bob")->"trimmed" />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].level, crate::span::Level::Warning);
        assert_eq!(
            d[0].message,
            r#"+"  ada  " breaks `!" "` as written; fine if `trimmed` makes it valid"#
        );
        assert_eq!(d[0].code, Some(code::INVALID_EXAMPLE));
        // It's still a test.
        assert_eq!(tests[0].id, "f_u_accepts_space_ada_space");
        // Inherited transforms count too.
        let (_, d) = run(r#"<f #a(!" ")->"trimmed" #b(+" x")->a />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].level, crate::span::Level::Warning);

        // A transform is free text that could reject a `-` example.
        let (tests, d) = run(r#"<f #u(-"ADA")->"must already be lowercase" #v(-"ADA") />"#);
        let msgs: Vec<&str> = d.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            msgs,
            [
                r#"nothing in `v`'s rules rejects "ADA"; add a rule it breaks, or a quoted rule or note that explains why"#
            ]
        );
        assert_eq!(tests.len(), 2);
        // Without a transform, breaking a rule is still an error.
        let (_, d) = run(r#"<f #u(!" ", +"a b") />"#);
        assert_eq!(d[0].level, crate::span::Level::Error);
    }

    #[test]
    fn strictness_markers_leave_tests_alone() {
        // `?` bends the rule for the implementation, not for the tests: its
        // examples are still tests, still checked against the rules.
        let soft = r#"<form?:signup #u?(<=3, +"ada", -"abcd") @submit? />
<test!:ok=signup #u="ada" @submit! =>"account exists" />
"#;
        let (tests, d) = run(soft);
        assert!(d.is_empty(), "{d:?}");
        let marked: Vec<(String, String)> = tests
            .iter()
            .map(|t| (t.id.clone(), t.summary.clone()))
            .collect();
        let plain = soft.replace(['?', '!'], "");
        let (tests, d) = run(&plain);
        assert!(d.is_empty(), "{d:?}");
        let unmarked: Vec<(String, String)> = tests
            .iter()
            .map(|t| (t.id.clone(), t.summary.clone()))
            .collect();
        assert_eq!(marked, unmarked);
        assert_eq!(marked.len(), 3);
        assert_eq!(marked[1].0, "signup_u_rejects_abcd");

        // A soft rule still breaks an example or an input that fails it.
        let (_, d) = run(r#"<f #u?(<=3, +"abcd") />"#);
        assert!(d[0].message.contains("breaks `u`'s rule"), "{d:?}");
        let (_, d) = run(r#"<form:s #u?(<=3) @go />
<test:t=s #u="abcd" @go =>"saved" />"#);
        assert!(
            d[0].message.contains("must say what must not happen"),
            "{d:?}"
        );
    }

    #[test]
    fn scenarios_are_checked_against_their_target() {
        let src = format!(
            "{SIGNUP}{}",
            r#"<test:ada_signs_up=signup #username="ada" #email="ada@acme.com" @submit =>"account exists" />
<test:spaces=signup #username="a b" @submit =>"error shown" />
<test:spaces_ok=signup #username="a b" @submit =>!"account exists" />
<test:bad=signup #nickname="x" #username(sort) @click =>"y" />
<test=signup @submit =>"z" />
<test:lost=nowhere @submit =>"z" />"#
        );
        let (tests, d) = run(&src);
        let msgs: Vec<&str> = d.iter().map(|d| d.message.as_str()).collect();
        assert!(
            msgs.iter()
                .any(|m| m.contains("so test `spaces` must say what must not happen")),
            "{msgs:?}"
        );
        assert!(
            !msgs.iter().any(|m| m.contains("test `spaces_ok`")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("`signup` has no field `nickname` (fields: username, email)")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter().any(|m| m.contains("test inputs are values")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("`signup` has no event `click` (events: submit)")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter().any(|m| m.contains("a test needs a name")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("no element named `nowhere` to test")),
            "{msgs:?}"
        );
        let ok = tests.iter().find(|t| t.id == "ada_signs_up").unwrap();
        assert_eq!(
            ok.summary,
            r#"test of `signup`: given username = "ada", email = "ada@acme.com"; on submit; expect "account exists" (not checked)"#
        );
    }

    #[test]
    fn only_plain_decimals_are_numbers() {
        for yes in ["10", "-3", "0.5", "007", "-12.25"] {
            assert!(plain_number(yes), "{yes}");
        }
        for no in [
            "1e1", "inf", "NaN", "-inf", "+7", " 7", "1.", ".5", "", "-", "1_000", "0x10",
        ] {
            assert!(!plain_number(no), "{no}");
        }
        let eq10 = [Rule::Limit {
            cmp: Cmp::Eq,
            value: 10,
        }];
        assert!(violations("10", &eq10).is_empty());
        assert!(violations("10.0", &eq10).is_empty());
        assert_eq!(violations("1e1", &eq10), vec!["`= 10`"]);
        let gt3 = [Rule::Limit {
            cmp: Cmp::Gt,
            value: 3,
        }];
        // As text, "inf" and "NaN" are 3 long: not more than 3.
        assert!(!violations("inf", &gt3).is_empty());
        assert!(!violations("NaN", &gt3).is_empty());
        let (_, d) = run(r#"<f #n(=10, -"1e1", +"10") />"#);
        assert!(d.is_empty(), "{d:?}");
    }

    #[test]
    fn an_examples_rules_say_how_firmly_they_hold() {
        let rules = |src: &str| -> Vec<String> {
            run(src)
                .0
                .iter()
                .map(|t| t.definition.lines().last().unwrap_or("").to_string())
                .collect()
        };
        assert_eq!(rules(r#"<f:f #u(>=3, +"ada") />"#), ["rules: >= 3"]);
        assert_eq!(
            rules(r#"<f:f #u!(>=3, +"ada") />"#),
            ["rules: >= 3 (strict)"]
        );
        // The element's, when the field says none; the field's own wins.
        assert_eq!(rules(r#"<f?:f #u(+"ada") />"#), ["rules: none (can bend)"]);
        assert_eq!(rules(r#"<f?:f #u!(+"ada") />"#), ["rules: none (strict)"]);
    }

    #[test]
    fn literal_examples_are_checked_as_values() {
        // Numerically: `-=-1` breaks `>= 1` though "-1" is two characters long.
        let (tests, d) = run(
            r#"<cart:c #qty(>=1, <=99, +=1, +=99, -=0, -=-1, -=100, -=1e3, -=NaN, -=null, -=Infinity, +"1") />"#,
        );
        assert!(d.is_empty(), "{d:?}");
        let lines: Vec<String> = tests
            .iter()
            .map(|t| format!("{}  {}", t.id, t.summary))
            .collect();
        assert_eq!(
            lines,
            [
                "c_qty_accepts_1  `c.qty` accepts 1",
                "c_qty_accepts_99  `c.qty` accepts 99",
                &format!(
                    "c_qty_accepts_1_{}  `c.qty` accepts \"1\"",
                    &crate::lock::sha256_hex(b"1")[..6]
                ),
                "c_qty_rejects_0  `c.qty` rejects 0",
                "c_qty_rejects_minus_1  `c.qty` rejects -1",
                "c_qty_rejects_100  `c.qty` rejects 100",
                "c_qty_rejects_1e3  `c.qty` rejects 1e3",
                "c_qty_rejects_nan  `c.qty` rejects NaN",
                "c_qty_rejects_null  `c.qty` rejects null",
                "c_qty_rejects_infinity  `c.qty` rejects Infinity",
            ]
        );
        assert_eq!(
            tests[0].definition,
            "example c.qty accepts literal 1\nrules: >= 1, <= 99"
        );
        assert_eq!(
            tests[2].definition,
            "example c.qty accepts \"1\"\nrules: >= 1, <= 99"
        );

        let messages =
            |src: &str| -> Vec<String> { run(src).1.into_iter().map(|d| d.message).collect() };
        // A literal that breaks a limit as a number, and one nothing rejects.
        assert_eq!(
            messages(r#"<f #n(>=1, +=-1, -=5, +=true) />"#),
            [
                "example +=-1 breaks `n`'s rule `>= 1`",
                "example +=true breaks `n`'s rule `>= 1`",
                "nothing in `n`'s rules rejects 5; add a rule it breaks, or a quoted rule or note that explains why",
            ]
        );
        // `!"…"` is about text; a literal has none.
        assert_eq!(
            messages(r#"<f #n(!".", +=1.5, -"1.5") />"#),
            Vec::<String>::new()
        );
        assert_eq!(
            messages(r#"<f #n(!".", -=1.5) />"#)[0],
            "nothing in `n`'s rules rejects 1.5; add a rule it breaks, or a quoted rule or note that explains why"
        );
        // Only the same kind and value is both accepted and rejected.
        assert_eq!(messages(r#"<f #n"whole"(>1, +=5, -"5") />"#).len(), 0,);
        assert_eq!(
            messages(r#"<f #n"whole"(>1, +=5, -=5) />"#),
            ["5 is both accepted and rejected by `n`"]
        );
    }

    #[test]
    fn an_or_value_is_taken_whatever_the_limits_say() {
        let messages =
            |src: &str| -> Vec<String> { run(src).1.into_iter().map(|d| d.message).collect() };
        // `null` breaks every limit, unless `|null` allows it.
        assert_eq!(
            messages(r#"<f #d(>=1, +=null) />"#),
            ["example +=null breaks `d`'s rule `>= 1`"]
        );
        let (tests, d) = run(r#"<f #d(>=1, |null, +=null, +=3, -=0) />"#);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(tests.len(), 3);
        // It's part of the rules each example's test covers.
        assert_eq!(
            tests[0].definition,
            "example f.d accepts literal null\nrules: >= 1, or null"
        );
        // The same number, however it's written; text is still text.
        assert!(messages(r#"<f #d(>=1, |0, +=0.0, +=0e0) />"#).is_empty());
        assert_eq!(
            messages(r#"<f #d(>=5, |null, +"null") />"#),
            ["example +\"null\" breaks `d`'s rule `>= 5`"]
        );
        // What it allows can't be rejected, even with a note.
        assert_eq!(
            messages(r#"<f #d"whole cycles"(>=1, |null, -=null, -=0) />"#),
            ["example -=null can't be rejected: null is allowed by `|null`; drop one of them"]
        );
        // On a field with examples, an or-value no example takes isn't tested.
        let (_, d) = run_all(r#"<f #d(>=1, |null, +=3, -=0) />"#);
        let untested: Vec<&str> = d
            .iter()
            .filter(|d| d.code == Some(code::UNTESTED_RULE))
            .map(|d| d.message.as_str())
            .collect();
        assert_eq!(
            untested,
            ["untested-rule: #d's rule `|null` has no accepted example equal to it; add +=null"]
        );
        // Without examples, nothing of the field is tested, and nothing is said.
        assert!(messages(r#"<f #d(>=1, |null) />"#).is_empty());
        // A test's input that is the value is fine too.
        let (_, d) = run(r#"<m:p #d(>=10, |0) @go />
<test:t=p #d=0 @go =>"saved" />"#);
        assert!(d.is_empty(), "{d:?}");
    }

    #[test]
    fn given_steps_on_a_field_are_part_of_its_example_tests() {
        let src = |steps: &str| format!(r#"<cart:cart #qty({steps}>=1, <=99, +"1", -=-1) @add />"#);
        let (tests, d) = run(&src(r#"^"on a fresh cart, add('penny', value)", "#));
        assert!(d.is_empty(), "{d:?}");
        let lines: Vec<String> = tests
            .iter()
            .map(|t| format!("{}  {}", t.id, t.summary))
            .collect();
        assert_eq!(
            lines,
            [
                r#"cart_qty_accepts_1  `cart.qty`: given on a fresh cart, add('penny', value); accepts "1""#,
                r#"cart_qty_rejects_minus_1  `cart.qty`: given on a fresh cart, add('penny', value); rejects -1"#,
            ]
        );
        assert_eq!(
            tests[1].definition,
            "example cart.qty rejects literal -1\nstep \"on a fresh cart, add('penny', value)\"\nrules: >= 1, <= 99"
        );
        // Steps change the hash, and so does their order; without them the
        // definition is what it always was.
        let (plain, _) = run(&src(""));
        assert_eq!(plain[0].summary, r#"`cart.qty` accepts "1""#);
        assert_eq!(
            plain[0].definition,
            "example cart.qty accepts \"1\"\nrules: >= 1, <= 99"
        );
        let (two, _) = run(&src(r#"^"a", ^"b", "#));
        let (swapped, _) = run(&src(r#"^"b", ^"a", "#));
        assert_ne!(two[0].definition, swapped[0].definition);
        assert_ne!(two[0].definition, plain[0].definition);
        assert_eq!(two[0].id, plain[0].id);

        // Inherited with `->field`, and carried by `->` reuse.
        let (tests, d) = run(r#"<cart:c #qty(^"on a fresh cart", >=1) #max(+=5)->qty />
<cart:d->c />
<cart:e->c #qty(>=2, +=3) />"#);
        assert!(d.is_empty(), "{d:?}");
        let lines: Vec<String> = tests
            .iter()
            .map(|t| format!("{}  {}", t.id, t.summary))
            .collect();
        assert_eq!(
            lines,
            [
                "c_max_accepts_5  `c.max`: given on a fresh cart; accepts 5",
                "d_max_accepts_5  `d.max`: given on a fresh cart; accepts 5",
                // `e` redefines `qty` without steps: `max` inherits that one.
                "e_qty_accepts_3  `e.qty` accepts 3",
                "e_max_accepts_3  `e.max` accepts 3",
                "e_max_accepts_5  `e.max` accepts 5",
            ]
        );

        // `^` is fine on a field of any element; on the element itself it
        // still needs a test.
        let (_, d) = run(r#"<form #u(^"logged in", +"a") />"#);
        assert!(d.is_empty(), "{d:?}");
    }

    #[test]
    fn a_test_can_reuse_another() {
        let src = r#"<form:signup #u(>=3) @submit />
<test:a=signup #u="ada" @submit =>"ok" />
<test:b->a #u="bob" />"#;
        let (tests, d) = run(src);
        assert!(d.is_empty(), "{d:?}");
        let b = tests.iter().find(|t| t.id == "b").unwrap();
        assert_eq!(
            b.summary,
            r#"test of `signup`: given u = "bob"; on submit; expect "ok" (not checked)"#
        );

        // Problems with what it adds point at what it wrote.
        let src = r#"<form:signup #u(>=3) @submit />
<test:a=signup #u="ada" @submit =>"ok" />
<test:c->a #nope="x" />"#;
        let loader = MapLoader::default();
        let (doc, _) = parse(src);
        let (els, _) = analyze_in(&doc, None, &loader);
        let (_, mut d) = collect(&doc, &els, None, &loader);
        d.retain(|d| !d.is_enforcement());
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains("has no field `nope`"), "{d:?}");
        assert_eq!(&src[d[0].span.start..d[0].span.end], "nope");
    }

    #[test]
    fn inherited_children_have_their_examples_tested() {
        let (tests, d) = run(r#"<form:f #top(+"a")><input #u(+"b")/></form>
<form:g->f/>"#);
        assert!(d.is_empty(), "{d:?}");
        let ids: Vec<&str> = tests.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "f_top_accepts_a",
                "input_u_accepts_b",
                "g_top_accepts_a",
                "g_input_u_accepts_b"
            ]
        );
        assert_eq!(tests[3].summary, r#"`g.input.u` accepts "b""#);

        // Inherited tests get the reusing element's name as a prefix too.
        let (tests, d) = run(r#"<form:f @go /><suite:s><test:ok=f @go =>"y" /></suite>
<suite:s2->s />"#);
        assert!(d.is_empty(), "{d:?}");
        let ids: Vec<&str> = tests.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["ok", "s2_ok"]);

        // A broken inherited example is reported once, where it's written.
        let loader = MapLoader::default();
        let src = r#"<form:f><input #u(>3, +"b")/></form><form:g->f/>"#;
        let (doc, _) = parse(src);
        let (els, _) = analyze_in(&doc, None, &loader);
        let (tests, mut d) = collect(&doc, &els, None, &loader);
        d.retain(|d| !d.is_enforcement());
        assert_eq!(tests.len(), 2);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].span.end < src.find("<form:g").unwrap(), "{d:?}");
    }

    #[test]
    fn targets_in_files_with_problems_warn() {
        let loader = MapLoader(
            [
                (
                    PathBuf::from("/p/forms.stoic"),
                    "<form:signup #u(>10,<5) @submit />".to_string(),
                ),
                (
                    PathBuf::from("/p/t.stoic"),
                    r#"<test:ok=forms.signup #u="x" @submit =>!"y" />"#.to_string(),
                ),
            ]
            .into(),
        );
        let path = Path::new("/p/t.stoic");
        let out = crate::compile_in(
            &loader.0[path].clone(),
            crate::Format::Prose,
            Some(path),
            &loader,
        );
        let d: Vec<&Diagnostic> = out
            .diagnostics
            .iter()
            .filter(|d| !d.is_enforcement())
            .collect();
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].level, crate::span::Level::Warning);
        assert!(
            d[0].message
                .starts_with("`forms.signup` has problems in forms.stoic: the limits on `u`"),
            "{d:?}"
        );
        assert_eq!(d[0].span, Span::new(9, 21));
    }

    #[test]
    fn given_steps_are_part_of_a_test() {
        let src = |steps: &str| {
            format!(
                r#"<form:signup #u(>=3) @submit />
<test:t=signup {steps} #u="ada" @submit =>"ok" />"#
            )
        };
        let (tests, d) = run(&src(r#"^"ada signed up" ^"then bob signed up""#));
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(
            tests[0].summary,
            r#"test of `signup`: given ada signed up, then bob signed up, u = "ada"; on submit; expect "ok" (not checked)"#
        );
        let with = tests[0].definition.clone();
        assert!(
            with.contains("\nstep \"ada signed up\"\nstep \"then bob signed up\"\ngiven u"),
            "{with}"
        );
        // Steps change the hash, and so does their order.
        let (plain, _) = run(&src(""));
        let (swapped, _) = run(&src(r#"^"then bob signed up" ^"ada signed up""#));
        assert_ne!(plain[0].definition, with);
        assert_ne!(swapped[0].definition, with);
        // Without steps, the definition is what it always was.
        assert!(
            plain[0]
                .definition
                .starts_with("test t\ntarget signup\ngiven u = \"ada\"\naction submit\n")
        );

        let (tests, _) = run(r#"<form:f @go /><test:t=f ^"logged in" @go =>"ok" />"#);
        assert_eq!(
            tests[0].summary,
            r#"test of `f`: given logged in; on go; expect "ok" (not checked)"#
        );
    }

    #[test]
    fn examples_report_their_verdict() {
        let src = r#"<m:add #qty("whole", ^"add(v)", >=1, +=1, -=0, -=1.5=>="V", +=>="ok", -=>="QTY") @call />"#;
        let (tests, d) = run_all(src);
        assert!(d.is_empty(), "{d:?}");
        let checks: Vec<(&str, Vec<String>)> = tests
            .iter()
            .map(|t| {
                (
                    t.id.as_str(),
                    t.checks.iter().map(|c| c.value.clone()).collect(),
                )
            })
            .collect();
        assert_eq!(
            checks,
            [
                ("add_qty_accepts_1", vec!["ok".to_string()]),
                ("add_qty_rejects_0", vec!["QTY".to_string()]),
                ("add_qty_rejects_1_5", vec!["V".to_string()]),
            ]
        );
        assert_eq!(
            tests[1].summary,
            r#"`add.qty`: given add(v); rejects 0; expect exactly "QTY" (reported back and compared)"#
        );
        // The verdict is the example's own: before its field's rules.
        assert!(
            own_part(&tests[1].definition).ends_with("step \"add(v)\"\nexpect exactly \"QTY\""),
            "{}",
            tests[1].definition
        );
        // Without a verdict, an example hashes as it always has.
        let (plain, _) = run(r#"<m:add #qty(>=1, -=0) @call />"#);
        assert_eq!(
            plain[0].definition,
            "example add.qty rejects literal 0\nrules: >= 1"
        );
        assert!(plain[0].checks.is_empty());
    }

    #[test]
    fn examples_that_report_nothing_warn() {
        let (_, d) = run_all(r#"<f #u(>=1, +=1, -=0, -=-5=>="big") #v(+"a", +=>="ok") />"#);
        let msgs: Vec<&str> = d.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            msgs,
            [
                r#"#u's accepted examples have nothing verify can compare; add +=>="…" (what an accepted example reports)"#,
                r#"#u's rejected examples have nothing verify can compare; add -=>="…" (what a rejected example reports)"#,
            ]
        );
        assert!(d.iter().all(|d| d.code == Some(code::UNCHECKED_EXAMPLES)));
        // A field's verdict is inherited with its rules, each side on its own.
        let (tests, d) = run_all(r#"<f #a(>=1, +=1, -=0, +=>="ok", -=>="no") #b(-=>="NO")->a />"#);
        assert!(d.is_empty(), "{d:?}");
        let b: Vec<&str> = tests[2..]
            .iter()
            .map(|t| t.checks[0].value.as_str())
            .collect();
        assert_eq!(b, ["ok", "NO"]);
    }

    /// Every formal rule of a field with examples needs a witness: a limit
    /// an accepted example inside it and a rejected one just outside it.
    #[test]
    fn rules_need_a_witness_at_their_edge() {
        let untested = |src: &str| -> Vec<String> {
            let (_, d) = run_all(src);
            assert!(
                d.iter().all(|d| d.level == crate::span::Level::Warning),
                "{d:?}"
            );
            d.into_iter()
                .filter(|d| d.code == Some(code::UNTESTED_RULE))
                .map(|d| d.message)
                .collect()
        };
        // Integers: the bound's neighbour outside it.
        assert!(untested(r#"<f #q(>=1, <=99, +=1, +=99, -=0, -=100) />"#).is_empty());
        assert_eq!(
            untested(r#"<f #q(>=1, <=99, +=1, -=-1, -=101) />"#),
            [
                "untested-rule: #q's rule `>= 1` has no rejected example just below it; add -=0",
                "untested-rule: #q's rule `<= 99` has no rejected example just above it; add -=100",
            ]
        );
        // Strict bounds are outside at the bound itself; `=` on either side.
        assert!(untested(r#"<f #q(>1, <9, +=2, -=1, -=9) #e(=5, +=5, -=4) />"#).is_empty());
        assert_eq!(
            untested(r#"<f #q(>1, +=2, -=0) #e(=5, -=7) />"#),
            [
                "untested-rule: #q's rule `> 1` has no rejected example just below it; add -=1",
                "untested-rule: #e's rule `= 5` has no accepted example at or inside it; add +=5",
                "untested-rule: #e's rule `= 5` has no rejected example just outside it; add -=6",
            ]
        );
        // Decimals within one of the bound count; further ones don't.
        assert!(untested(r#"<f #p(>=1, +=1, -=0.5) />"#).is_empty());
        assert_eq!(untested(r#"<f #p(>=1, +=1, -=-0.5) />"#).len(), 1);
        // Text counts by its length, or its value when it's a number.
        assert!(untested(r#"<f #u(>=3, <=5, +"ada", -"ad", -"adaada") />"#).is_empty());
        assert!(untested(r#"<f #n(>=3, +"10", -"2") />"#).is_empty());
        assert_eq!(
            untested(r#"<f #u(>=3, <=5, +"ada", -"a", -"a b cd") />"#),
            ["untested-rule: #u's rule `>= 3` has no rejected example just below it; add -\"ad\""]
        );
        // `!"…"` needs a rejected text holding it; quoted rules need nothing.
        assert_eq!(
            untested(r#"<f #u("a name", !" ", +"ada", -"ADA") />"#),
            [
                "untested-rule: #u's rule `!\" \"` has no rejected example containing \" \"; add -\"a da\""
            ]
        );
        // A field without examples isn't warned about, only counted.
        assert!(untested(r#"<f #u(>=3, !" ", |null) />"#).is_empty());
        let (doc, _) = parse(r#"<f #u(>=3, !" ", |null) #v(>=1, +=1, -=0) />"#);
        let (els, _) = analyze_in(&doc, None, &MapLoader::default());
        assert_eq!(untested_rules(&els), 3);
    }

    #[test]
    fn a_test_that_checks_nothing_warns() {
        let (tests, d) = run_all(r#"<m:add @call /><test:t=add @call =>"saved" =>!"error" />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].level, crate::span::Level::Warning);
        assert_eq!(d[0].code, Some(code::UNCHECKED_TEST));
        assert_eq!(
            d[0].message,
            r#"test `t` has nothing verify can compare; add =>label="…" (what the test observes)"#
        );
        assert_eq!(
            tests[0].summary,
            r#"test of `add`: given nothing; on call; expect "saved" (not checked); must not "error" (not checked)"#
        );
        // One checked value is enough; the rest stays guidance.
        let (_, d) = run_all(r#"<m:add @call /><test:t=add @call =>"saved" =>="1" />"#);
        assert!(d.is_empty(), "{d:?}");
        // Reported where the test is written, not in what reuses it.
        let (_, d) =
            run_all(r#"<m:f @go /><suite:s><test:ok=f @go =>"y" /></suite><suite:s2->s />"#);
        assert_eq!(d.len(), 1, "{d:?}");
    }

    #[test]
    fn checked_values_are_part_of_a_test() {
        let src = |expects: &str| format!("<m:add @call />\n<test:t=add @call {expects} />");
        let (tests, d) = run(&src(r#"=>"saved" =>="{ ok: false }""#));
        assert!(d.is_empty(), "{d:?}");
        let t = &tests[0];
        assert_eq!(
            t.summary,
            r#"test of `add`: given nothing; on call; expect "saved" (not checked); expect exactly "{ ok: false }" (reported back and compared)"#
        );
        assert!(
            own_part(&t.definition)
                .ends_with("action call\nexpect \"saved\"\nexpect exactly \"{ ok: false }\""),
            "{}",
            t.definition
        );
        assert_eq!(
            t.checks,
            [Check {
                label: None,
                value: "{ ok: false }".into()
            }]
        );
        // The value, its label and a plain expectation with the same words
        // are all different tests.
        let defs: Vec<String> = [
            r#"=>"saved" =>="{ ok: true }""#,
            r#"=>"saved" =>v="{ ok: false }""#,
            r#"=>"saved" =>"{ ok: false }""#,
        ]
        .iter()
        .map(|x| run(&src(x)).0[0].definition.clone())
        .collect();
        for d in &defs {
            assert_ne!(*d, t.definition);
        }
        assert_ne!(defs[1], defs[2]);

        let (tests, d) = run(&src(r#"=>total="1800" =>cycles="2""#));
        assert!(d.is_empty(), "{d:?}");
        assert!(
            tests[0].summary.ends_with(
                "expect `total` exactly \"1800\" (reported back and compared); \
                 expect `cycles` exactly \"2\" (reported back and compared)"
            ),
            "{}",
            tests[0].summary
        );
        assert!(
            tests[0]
                .definition
                .contains("\nexpect exactly total \"1800\"\nexpect exactly cycles \"2\"\n")
        );
        let labels: Vec<Option<&str>> =
            tests[0].checks.iter().map(|c| c.label.as_deref()).collect();
        assert_eq!(labels, [Some("total"), Some("cycles")]);
        assert_eq!(tests[0].checks[1].name("t"), "t cycles");
    }

    #[test]
    fn several_checked_values_need_different_labels() {
        let errors = |expects: &str| -> Vec<String> {
            let src = format!("<m:add @call />\n<test:t=add @call {expects} />");
            let (doc, _) = parse(&src);
            let loader = MapLoader::default();
            let (els, _) = analyze_in(&doc, None, &loader);
            collect(&doc, &els, None, &loader)
                .1
                .into_iter()
                .map(|d| d.message)
                .collect()
        };
        let unlabelled =
            "test `t` checks several values, so each needs a label: `=>total=\"…\"`".to_string();
        assert_eq!(
            errors(r#"=>="1" =>="2""#),
            std::slice::from_ref(&unlabelled)
        );
        assert_eq!(errors(r#"=>a="1" =>="2""#), [unlabelled]);
        assert_eq!(
            errors(r#"=>a="1" =>a="2" =>a="3""#),
            [
                "test `t` checks `a` twice; give each value its own label",
                "test `t` checks `a` twice; give each value its own label"
            ]
        );
        // One value needs no label; plain expectations don't count.
        assert!(errors(r#"=>"x" =>"y" =>="1""#).is_empty());
        assert!(errors(r#"=>a="1" =>b="2""#).is_empty());
    }

    #[test]
    fn a_tests_action_keeps_its_arguments() {
        let src = |action: &str| {
            format!(
                r#"<cart:c #sku @add="add an item" />
<test:t=c #sku="c" {action} =>"one item" />"#
            )
        };
        let (tests, d) = run(&src(r#"@add="'c', 199""#));
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(
            tests[0].summary,
            r#"test of `c`: given sku = "c"; on add with "'c', 199"; expect "one item" (not checked)"#
        );
        let with = tests[0].definition.clone();
        assert!(with.contains("\naction add with \"'c', 199\"\n"), "{with}");
        let (other, _) = run(&src(r#"@add="'c', 200""#));
        let (bare, _) = run(&src("@add"));
        assert_ne!(other[0].definition, with);
        assert_ne!(bare[0].definition, with);
        assert!(bare[0].definition.contains("\naction add\n"));
    }

    #[test]
    fn a_tests_note_is_in_its_summary() {
        let src = |note: &str| format!(r#"<form:f @go /><test:t{note}=f @go =>"ok" />"#);
        let (tests, d) = run(&src(r#""after ada signed up""#));
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(
            tests[0].summary,
            r#"test of `f` ("after ada signed up"): given nothing; on go; expect "ok" (not checked)"#
        );
        let (plain, _) = run(&src(""));
        assert_eq!(
            plain[0].summary,
            r#"test of `f`: given nothing; on go; expect "ok" (not checked)"#
        );
        assert!(
            tests[0]
                .definition
                .contains("\nnote \"after ada signed up\"\n")
        );
        assert_ne!(plain[0].definition, tests[0].definition);
    }

    #[test]
    fn a_tests_definition_covers_its_target() {
        let definition = |forms: &str| {
            let loader = MapLoader(
                [
                    (PathBuf::from("/p/forms.stoic"), forms.to_string()),
                    (
                        PathBuf::from("/p/t.stoic"),
                        r#"<test:ok=forms.signup #u="ada" @submit =>"y" />"#.to_string(),
                    ),
                ]
                .into(),
            );
            let path = Path::new("/p/t.stoic");
            let (doc, _) = parse(&loader.0[path].clone());
            let (els, _) = analyze_in(&doc, Some(path), &loader);
            let (tests, d) = collect(&doc, &els, Some(path), &loader);
            assert!(d.iter().all(Diagnostic::is_enforcement), "{d:?}");
            tests[0].definition.clone()
        };
        let base = definition(r#"<form:signup #u(>=3) @submit="save" />"#);
        assert!(base.contains(r#""handler":"save""#), "{base}");
        for changed in [
            r#"<form:signup #u(>=3) @submit="discard" />"#,
            r#"<form:signup #u(>=3) #v @submit="save" />"#,
            r#"<form:signup=other #u(>=3) @submit="save" />"#,
            r#"<form!:signup #u(>=3) @submit="save" />"#,
            r#"<form:signup #u?(>=3) @submit="save" />"#,
        ] {
            let now = definition(changed);
            assert_ne!(now, base, "{changed}");
            // What it tests changed, not the test itself.
            assert_eq!(own_part(&now), own_part(&base), "{changed}");
        }
    }

    #[test]
    fn a_tests_own_part_leaves_out_what_it_tests() {
        let src = r#"<form:f #u(>=3, +"ada") @go />
<test:t1=f ^"signed out" #u="ada" @go =>"done" =>!"error" />"#;
        let own = |src: &str| {
            let (tests, d) = run(src);
            assert!(d.is_empty(), "{d:?}");
            tests
                .iter()
                .map(|t| (t.target.clone(), own_part(&t.definition).to_string()))
                .collect::<Vec<_>>()
        };
        let base = own(src);
        assert_eq!(
            base[0],
            ("f.u".into(), "example f.u accepts \"ada\"".into())
        );
        assert_eq!(base[1].0, "f");
        assert!(
            base[1].1.ends_with("expect \"done\"\nexpect no \"error\""),
            "{}",
            base[1].1
        );
        assert!(!base[1].1.contains("rules:") && !base[1].1.contains("spec:"));
        // A rule of the field: only what they test changed.
        assert_eq!(own(&src.replace(">=3", ">=2")), base);
        // The test's own steps, note, inputs and expectations are its own.
        for (from, to) in [
            ("signed out", "signed in"),
            ("t1=f", r#"t1"why"=f"#),
            (r#"#u="ada""#, r#"#u="bob""#),
            (r#"=>"done""#, r#"=>"ok""#),
            (r#"=>!"error""#, r#"=>!"crash""#),
        ] {
            let now = own(&src.replace(from, to));
            assert_ne!(now[1], base[1], "{from} -> {to}");
            assert_eq!(now[0], base[0], "{from} -> {to}");
        }
        // A definition with no `rules:` line is all its own.
        assert_eq!(own_part("example x.y accepts 1"), "example x.y accepts 1");
    }

    /// `own_part` looks at the last two line starts before searching the
    /// whole text: the same part as the last match of `\nrules: `, wherever
    /// it is.
    #[test]
    fn own_part_is_up_to_the_last_rules_line() {
        let by_search = |d: &str| match d.rfind(TARGET_PART) {
            Some(i) => d[..i].to_string(),
            None => d.to_string(),
        };
        let lines = [
            "test t",
            "rules: a",
            "spec: {}",
            "rules:",
            "x\nrules: y",
            "",
            "rules: ",
        ];
        let mut defs = Vec::new();
        for a in lines {
            for b in lines {
                for c in lines {
                    defs.push(format!("{a}\n{b}\n{c}"));
                    defs.push(format!("{a}\n{b}{c}"));
                }
            }
        }
        let (tests, _) = run_all(
            "<form:f #a(+\"x\", -\"\") @go>\n<test:t=f #a=\"x\" @go =>\"ok\" =>!\"no\" />\n</form>",
        );
        defs.extend(tests.into_iter().map(|t| t.definition));
        for d in &defs {
            assert_eq!(own_part(d), by_search(d), "{d:?}");
        }
    }

    #[test]
    fn duplicate_ids_are_errors() {
        // Values that only slug alike get a suffix from their raw value.
        let (tests, d) = run(r#"<s #u(+"Ada", +"ADA", +"a b", +"a-b", +"日本", +"中文") />"#);
        assert!(d.is_empty(), "{d:?}");
        let ids: Vec<&str> = tests.iter().map(|t| t.id.as_str()).collect();
        let hash = |v: &str| crate::lock::sha256_hex(v.as_bytes())[..6].to_string();
        assert_eq!(
            ids,
            vec![
                "s_u_accepts_ada".to_string(),
                format!("s_u_accepts_ada_{}", hash("ADA")),
                "s_u_accepts_a_b".to_string(),
                format!("s_u_accepts_a_b_{}", hash("a-b")),
                "s_u_accepts_日本".to_string(),
                "s_u_accepts_中文".to_string(),
            ]
        );

        // The same value twice can't be told apart.
        let (_, d) = run(r#"<f #u(+"a", +"a") />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(
            d[0].message
                .starts_with("two examples on `u` map to the same ID `f_u_accepts_a"),
            "{d:?}"
        );

        let (_, d) = run(r#"<f:t #u(+"a") @x /><t:t_u_accepts_a=t @x =>"y" />"#);
        assert!(
            d.iter().any(|d| d
                .message
                .contains("two tests have the ID `t_u_accepts_a`; give the elements")),
            "{d:?}"
        );
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("a b"), "a_b");
        assert_eq!(slug("Ada@Acme.com"), "ada_acme_com");
        assert_eq!(slug("  "), "blank");
        assert_eq!(slug("ünï"), "ünï");
        assert_eq!(slug("Ünï Çağ"), "ünï_çağ");
        assert_eq!(slug("日本"), "日本");
        assert_eq!(slug("🙂"), "blank");
        assert_eq!(slug(""), "blank");
    }

    #[test]
    fn slugs_keep_signs_points_and_edge_spaces() {
        assert_eq!(slug("-1"), "minus_1");
        assert_eq!(slug("+1"), "plus_1");
        assert_eq!(slug("1.5"), "1_5");
        assert_eq!(slug("-0.5"), "minus_0_5");
        assert_eq!(slug("-1e3"), "minus_1e3");
        assert_eq!(slug("-Infinity"), "minus_infinity");
        assert_eq!(slug(" SAVE10"), "space_save10");
        assert_eq!(slug("SAVE10 "), "save10_space");
        assert_eq!(slug("  ada  "), "space_ada_space");
        assert_eq!(slug(" -1"), "space_minus_1");
        // Only a sign right before a number is one.
        assert_eq!(slug("-a"), "a");
        assert_eq!(slug("- 1"), "1");
        assert_eq!(slug("a-1"), "a_1");
        assert_eq!(slug("1-2"), "1_2");
        assert_eq!(slug("-"), "blank");
        // A space alone is still blank.
        assert_eq!(slug("   "), "blank");
    }

    #[test]
    fn diagnostics_carry_stable_codes() {
        let src = r#"<form:signup #u(>=3, +"a", -"abcd") #n(>5, <2) @submit />
<form:dup #v(+"b", +"b") />
<test:t1=signup #nope="x" @click =>"y" />
<test:t2=nowhere @submit =>"y" />
<test:t3=other.x @submit =>"y" />"#;
        let path = Path::new("/p/a.stoic");
        let mut loader = MapLoader::default();
        loader.0.insert(path.to_path_buf(), src.into());
        let out = crate::compile_in(src, crate::Format::Json, Some(path), &loader);
        let code_of = |needle: &str| {
            let d = out
                .diagnostics
                .iter()
                .find(|d| d.message.contains(needle))
                .unwrap_or_else(|| panic!("no `{needle}` in {:?}", out.diagnostics));
            d.code
        };
        assert_eq!(code_of("has no field `nope`"), Some(code::UNKNOWN_FIELD));
        assert_eq!(code_of("has no event `click`"), Some(code::UNKNOWN_EVENT));
        assert_eq!(
            code_of("no element named `nowhere`"),
            Some(code::UNKNOWN_ELEMENT)
        );
        assert_eq!(
            code_of("can't find `other.stoic`"),
            Some(code::MISSING_FILE)
        );
        assert_eq!(
            code_of("example +\"a\" breaks"),
            Some(code::INVALID_EXAMPLE)
        );
        assert_eq!(
            code_of("nothing in `u`'s rules rejects"),
            Some(code::INVALID_EXAMPLE)
        );
        assert_eq!(
            code_of("contradict each other"),
            Some(code::CONTRADICTORY_LIMITS)
        );
        assert_eq!(code_of("map to the same ID"), Some(code::DUPLICATE_TEST_ID));
        // Messages are unchanged by the codes.
        let expected = format!(
            "can't find `other.stoic` (expected at {})",
            Path::new("/p").join("other.stoic").display()
        );
        assert!(
            out.diagnostics.iter().any(|d| d.message == expected),
            "{:?}",
            out.diagnostics
        );
    }
}
