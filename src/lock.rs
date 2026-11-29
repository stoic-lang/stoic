//! `stoic lock` and `stoic verify`: freeze the tests a spec defines, then check
//! a test run against them.
//!
//! The lock records a hash of each file's spec and of every test's exact
//! definition. Verification fails when anything drifted from the lock (a test
//! loosened, removed or added without relocking, or the spec changed), or when
//! the run's results are missing, skipping or failing any locked test.
//! Results are in Stoic's own format (see [`crate::results`]): one
//! `pass`/`fail`/`skip` line per test, matched to the lock by exact ID.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::checks::{Check, TestCase, collect_with, own_part};
use crate::resolve::{Loader, Session};
use crate::sema::analyze_with;
use crate::span::{Diagnostic, Level};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Lock {
    pub version: u32,
    /// The folders the lock was built from (`stoic lock spec`), relative to
    /// the lock's folder as `files` are: what it covers (see
    /// [`crate::coverage`]). Empty when only files were given, and in locks
    /// written before roots, which then cover only their files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<String>,
    pub files: Vec<LockedFile>,
    /// Every definition of the locked files, file by file in document
    /// order: what `stoic.segments` assigns, and what a scoped relock
    /// compares (see [`crate::segments`]). Empty in locks written before
    /// them, which read and verify as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defs: Vec<LockedDef>,
    /// By segment, the claim it was last relocked under (see
    /// [`crate::claims`]): what `stoic verify --against` checks against the
    /// live claims. Empty without claims.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fences: std::collections::BTreeMap<String, crate::claims::Fence>,
    pub tests: Vec<LockedTest>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LockedFile {
    /// Relative to the lock file's folder.
    pub path: String,
    /// sha256 of the file's resolved spec.
    pub spec: String,
    /// sha256 of what no definition or test of the file covers (see
    /// [`Snapshot::rest`]), so a scoped relock can tell it changed. Absent
    /// in locks written before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest: Option<String>,
}

/// A definition: a named element that isn't a test (see
/// [`crate::coverage`]), at the top of its file or nested.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LockedDef {
    pub name: String,
    pub file: String,
    /// For a nested definition, the top-level one it is in: whose segment
    /// it belongs to. Absent for a top-level one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<String>,
    /// The definitions outside it that its resolved spec copies in through
    /// `->`, directly or through further reuse, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<String>,
    /// sha256 of its resolved spec, without the tests inside it (each has
    /// its own entry).
    pub hash: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LockedTest {
    pub id: String,
    pub file: String,
    /// The definition it tests (see [`TestCase::element`]): what segment it
    /// belongs to. Absent for a test of an unnamed element, and in locks
    /// written before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// The definitions outside its target whose spec its hash covers
    /// through `->` reuse, directly or through further reuse, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<String>,
    /// sha256 of the test's whole definition: what verify enforces.
    pub hash: String,
    /// sha256 of the test's own part of its definition (see
    /// [`crate::checks::own_part`]): the definition without the `rules:` and
    /// `spec:` lines it takes from what it tests. Only used to say why a
    /// test's `hash` changed; never decides whether verify passes. Locks
    /// written before it existed don't have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own: Option<String>,
    /// sha256 of a test element's own part without its ID and checked
    /// values (see [`skeleton`]): a removed test and an added one with the
    /// same skeleton are one test renamed (see [`renamed`]). Only used to
    /// say so; never decides whether verify passes. Absent on a field's
    /// example, and in locks written before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skeleton: Option<String>,
    pub summary: String,
    /// The values a test element checks exactly (`=>="…"`, `=>total="…"`),
    /// in order. A copy, for people and tools reading the lock: `hash`
    /// covers the values (they're in the definition), so verify compares
    /// what a test observed with the spec's, never with these, and reports
    /// drift when these differ (a lock edited by hand). Absent for every
    /// other test, so locks without checked values read and write as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Check>,
}

/// Everything a file defines, freshly computed.
pub struct Snapshot {
    pub spec: String,
    pub tests: Vec<TestCase>,
    /// Where each of `tests` is written, in the same order.
    pub lines: Vec<TestLines>,
    /// How many of its fields' formal rules no example tests (see
    /// [`crate::checks::untested_rules`]).
    pub untested_rules: usize,
    /// Its warnings, each with the 1-based line it's on: what `stoic
    /// verify --strict` refuses is among them (see
    /// [`crate::span::code::ENFORCEMENT`]).
    pub warnings: Vec<(Diagnostic, usize)>,
    /// Its definitions, in document order (a nested one after the one it
    /// is in).
    pub defs: Vec<SnapDef>,
    /// sha256 of what no definition or test covers: its file-level kept
    /// comments, its unnamed top-level elements (without the definitions
    /// and tests inside them) and the kept comments on its tests.
    pub rest: String,
}

/// A definition a file holds, freshly computed (see [`LockedDef`]).
#[derive(Debug, Clone, PartialEq)]
pub struct SnapDef {
    pub name: String,
    pub top: Option<String>,
    pub hash: String,
    /// 1-based, where it starts.
    pub line: usize,
    /// What it reuses directly (see [`crate::checks::reused_outside`]).
    pub reads: Vec<String>,
}

/// The definitions in `elements` (a resolved file), and what [`Snapshot::rest`]
/// hashes: each unnamed top-level element without the definitions and tests
/// inside it, and each test's kept comments.
fn definitions(
    elements: &[crate::sema::Element],
    line: &dyn Fn(crate::span::Span) -> usize,
) -> (Vec<SnapDef>, serde_json::Value) {
    use crate::sema::Element;
    fn is_def(e: &Element) -> bool {
        !e.inherited && e.expects.is_empty() && e.name.is_some()
    }
    fn walk(
        els: &[Element],
        top: Option<&str>,
        line: &dyn Fn(crate::span::Span) -> usize,
        defs: &mut Vec<SnapDef>,
        notes: &mut Vec<serde_json::Value>,
    ) {
        for e in els {
            if !e.expects.is_empty() {
                if !e.inherited {
                    test_notes(e, notes);
                }
                continue;
            }
            if e.inherited {
                continue;
            }
            let mut inner = top;
            if is_def(e) {
                let name = e.name.clone().expect("named");
                defs.push(SnapDef {
                    name: name.clone(),
                    top: top.map(str::to_string),
                    hash: sha256_hex(
                        serde_json::to_string(&e.without_tests())
                            .expect("IR serializes")
                            .as_bytes(),
                    ),
                    line: line(e.span),
                    reads: crate::checks::reused_outside(e),
                });
                inner = top.or(e.name.as_deref());
            }
            walk(&e.children, inner, line, defs, notes);
        }
    }
    // A test's kept comments, with those of the elements inside it (the
    // test's hash leaves them out); then each test inside it, likewise.
    fn test_notes(e: &Element, notes: &mut Vec<serde_json::Value>) {
        fn gather<'e>(e: &'e Element, comments: &mut Vec<String>, tests: &mut Vec<&'e Element>) {
            for c in e.children.iter().filter(|c| !c.inherited) {
                if c.expects.is_empty() {
                    comments.extend(c.comments.iter().cloned());
                    gather(c, comments, tests);
                } else {
                    tests.push(c);
                }
            }
        }
        let mut comments = e.comments.clone();
        let mut tests = Vec::new();
        gather(e, &mut comments, &mut tests);
        if !comments.is_empty() {
            notes.push(serde_json::json!([e.name, comments]));
        }
        for t in tests {
            test_notes(t, notes);
        }
    }
    // An unnamed element as the rest covers it: what's left once the
    // definitions and tests inside are taken out (they have entries).
    fn loose(e: &Element) -> Element {
        let mut out = e.clone();
        out.children = e
            .children
            .iter()
            .filter(|c| c.expects.is_empty() && !is_def(c))
            .map(loose)
            .collect();
        out
    }
    let mut defs = Vec::new();
    let mut notes = Vec::new();
    walk(elements, None, line, &mut defs, &mut notes);
    let unnamed: Vec<Element> = elements
        .iter()
        .filter(|e| e.expects.is_empty() && !is_def(e))
        .map(loose)
        .collect();
    (
        defs,
        serde_json::json!({ "elements": unnamed, "tests": notes }),
    )
}

impl Snapshot {
    /// The warnings about what verify can't enforce, with their lines.
    pub fn enforcement(&self) -> impl Iterator<Item = &(Diagnostic, usize)> {
        self.warnings.iter().filter(|(d, _)| d.is_enforcement())
    }
}

/// Where a test is written in its file: 1-based lines, 0 when unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TestLines {
    /// Where the test starts.
    pub test: usize,
    /// Where each of its checked values is written, in order.
    pub checks: Vec<usize>,
}

/// Compile a file and gather its tests. `Err` carries the diagnostics when the
/// file doesn't compile: a broken spec can't be locked or verified.
pub fn snapshot(path: &Path, loader: &dyn Loader) -> Result<Snapshot, Vec<Diagnostic>> {
    snapshot_in(path, &Session::new(loader))
}

/// [`snapshot`] within a [`Session`] shared by every file of one lock or
/// verify run: each file is loaded and parsed once, and analyzed once as
/// the file being snapshotted (its tests are collected from that same
/// analysis rather than resolving it again).
pub fn snapshot_in(path: &Path, session: &Session) -> Result<Snapshot, Vec<Diagnostic>> {
    snapshot_model(path, session).map(|(snap, ..)| snap)
}

/// [`snapshot_in`], and the model it was taken from: the elements and
/// file-level kept comments [`crate::check_in`] finds for the file too.
pub fn snapshot_model(
    path: &Path,
    session: &Session,
) -> Result<(Snapshot, Vec<crate::sema::Element>, Vec<String>), Vec<Diagnostic>> {
    let Some(parsed) = session.parsed(path) else {
        return Err(vec![
            Diagnostic::error(Default::default(), format!("can't read {}", path.display()))
                .with_code(crate::span::code::MISSING_FILE),
        ]);
    };
    let mut diags: Vec<Diagnostic> = parsed.diags.as_ref().clone();
    session.enter(Some(path));
    let a = analyze_with(&parsed.doc, Some(path), session);
    let t = collect_with(&a.nodes, &a.elements, Some(path), session);
    session.leave(Some(path));
    diags.extend(a.diags);
    diags.extend(t.diags);
    if diags.iter().any(|d| d.level == Level::Error) {
        return Err(diags);
    }
    // Kept comments are part of the spec (not of any test): editing one is
    // spec drift.
    let notes = crate::sema::notes(&parsed.doc);
    let model = crate::sema::Model {
        notes: &notes,
        elements: &a.elements,
    };
    let spec = sha256_hex(
        serde_json::to_string(&model)
            .expect("IR serializes")
            .as_bytes(),
    );
    let line = |span: crate::span::Span| parsed.line(span.start);
    let (defs, rest) = definitions(&a.elements, &line);
    let rest = sha256_hex(
        serde_json::to_string(&serde_json::json!({ "comments": notes, "rest": rest }))
            .expect("json")
            .as_bytes(),
    );
    let lines = t
        .tests
        .iter()
        .map(|c| TestLines {
            test: line(c.span),
            checks: c.check_spans.iter().map(|s| line(*s)).collect(),
        })
        .collect();
    let warnings = diags
        .into_iter()
        .filter(|d| d.level == Level::Warning)
        .map(|d| {
            let at = line(d.span);
            (d, at)
        })
        .collect();
    let snap = Snapshot {
        spec,
        tests: t.tests,
        lines,
        untested_rules: crate::checks::untested_rules(&a.elements),
        warnings,
        defs,
        rest,
    };
    Ok((snap, a.elements, notes))
}

/// Why `stoic lock` refused to write a lock.
#[derive(Debug)]
pub enum BuildError {
    /// The file doesn't compile.
    Compile(PathBuf, Vec<Diagnostic>),
    /// The file has no path the lock may name: none relative to its folder
    /// (another drive), or one out of sight (see [`out_of_sight`]).
    Path(PathBuf, String),
    /// Two locked files define a test with the same ID.
    Duplicate(DuplicateId),
    /// Two locked files define the same name, neither reusing the other.
    Names(Vec<crate::coverage::Clash>),
}

/// Build the lock for `files`, with paths stored relative to `lock_dir`
/// (`/` separators, never absolute, never out of sight: see
/// [`out_of_sight`]).
pub fn build(files: &[PathBuf], lock_dir: &Path, loader: &dyn Loader) -> Result<Lock, BuildError> {
    build_with_targets(files, lock_dir, loader).map(|b| b.lock)
}

/// A lock just built, with what `stoic lock` says about it but doesn't
/// store: for each of `lock.tests`, in order, what it is bound to (its
/// [`TestCase::target`], which tests changed only through it are grouped
/// by) and where it is written (for the values that changed).
#[derive(Debug)]
pub struct Built {
    pub lock: Lock,
    pub targets: Vec<String>,
    pub lines: Vec<TestLines>,
    /// Where each of `lock.defs` starts, 1-based, in the same order.
    pub def_lines: Vec<usize>,
    /// Each file's warnings about what verify can't enforce (see
    /// [`Snapshot::enforcement`]), for files that have some: `stoic lock`
    /// prints them, and locks anyway.
    pub warnings: Vec<(PathBuf, Vec<Diagnostic>)>,
}

/// [`build`], with [`Built`]'s extras.
pub fn build_with_targets(
    files: &[PathBuf],
    lock_dir: &Path,
    loader: &dyn Loader,
) -> Result<Built, BuildError> {
    let mut targets = Vec::new();
    let mut lines = Vec::new();
    let mut warnings: Vec<(PathBuf, Vec<Diagnostic>)> = Vec::new();
    let mut def_lines = Vec::new();
    let mut lock = Lock {
        version: 1,
        ..Lock::default()
    };
    // One session for the whole run: a file used by several locked files
    // (or locked itself and used by another) is loaded once.
    let session = Session::new(loader);
    let mut named: Vec<(String, PathBuf)> = Vec::new();
    for f in files {
        let snap = snapshot_in(f, &session).map_err(|d| BuildError::Compile(f.clone(), d))?;
        let found: Vec<Diagnostic> = snap.enforcement().map(|(d, _)| d.clone()).collect();
        if !found.is_empty() {
            warnings.push((f.clone(), found));
        }
        let rel = relative(f, lock_dir).map_err(|e| BuildError::Path(f.clone(), e))?;
        if let Some(why) = out_of_sight(&rel) {
            let why = match why {
                OutOfSight::Outside => format!(
                    "it's outside the lock's folder ({}); {IN_SIGHT}, so put the lock above them",
                    lock_dir.display()
                ),
                OutOfSight::Hidden(name) if file_name(&rel) == name => {
                    format!("it's a hidden file ({name}); {IN_SIGHT}")
                }
                OutOfSight::Hidden(name) => format!("it's in a hidden folder ({name}); {IN_SIGHT}"),
                OutOfSight::Absolute => format!("it has no relative path; {IN_SIGHT}"),
            };
            return Err(BuildError::Path(
                f.clone(),
                format!("can't lock {}: {why}", f.display()),
            ));
        }
        named.push((rel.clone(), f.clone()));
        def_lines.extend(snap.defs.iter().map(|d| d.line));
        let (file, defs, tests) = entries(&rel, &snap);
        lock.files.push(file);
        lock.defs.extend(defs);
        lock.tests.extend(tests);
        lines.extend(snap.lines);
        targets.extend(snap.tests.into_iter().map(|t| t.target));
    }
    if let Some(dup) = duplicate_ids(&lock.tests).into_iter().next() {
        return Err(BuildError::Duplicate(dup));
    }
    // One definition per name, or a test bound to one never sees a change
    // to the other (see `crate::coverage`).
    let clashes = crate::coverage::clashes(&named, &session);
    if !clashes.is_empty() {
        return Err(BuildError::Names(clashes));
    }
    close_reads(&mut lock);
    Ok(Built {
        lock,
        targets,
        lines,
        def_lines,
        warnings,
    })
}

/// What a lock records of a file's snapshot, as `rel`: its entry, its
/// definitions and its tests, each `reads` only what it reuses directly
/// until [`close_reads`].
fn entries(rel: &str, snap: &Snapshot) -> (LockedFile, Vec<LockedDef>, Vec<LockedTest>) {
    let file = LockedFile {
        path: rel.to_string(),
        spec: snap.spec.clone(),
        rest: Some(snap.rest.clone()),
    };
    let defs = snap
        .defs
        .iter()
        .map(|d| LockedDef {
            name: d.name.clone(),
            file: rel.to_string(),
            top: d.top.clone(),
            reads: d.reads.clone(),
            hash: d.hash.clone(),
        })
        .collect();
    let tests = snap
        .tests
        .iter()
        .map(|t| LockedTest {
            id: t.id.clone(),
            file: rel.to_string(),
            target: t.element.clone(),
            reads: t.reads.clone(),
            hash: sha256_hex(t.definition.as_bytes()),
            own: Some(sha256_hex(own_part(&t.definition).as_bytes())),
            skeleton: skeleton(&t.definition),
            summary: t.summary.clone(),
            checks: t.checks.clone(),
        })
        .collect();
    (file, defs, tests)
}

/// Complete every definition's and test's `reads`, which hold what each
/// reuses directly: add what those reuse in turn, by name across the lock,
/// and sort them, leaving out the definition itself (a test's target).
pub fn close_reads(lock: &mut Lock) {
    let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
    for d in &lock.defs {
        by_name
            .entry(&d.name)
            .or_default()
            .extend(d.reads.iter().map(String::as_str));
    }
    let close = |start: &[String], me: Option<&str>| -> Vec<String> {
        let mut seen: std::collections::BTreeSet<&str> = Default::default();
        let mut todo: Vec<&str> = start.iter().map(String::as_str).collect();
        while let Some(n) = todo.pop() {
            if seen.insert(n)
                && let Some(more) = by_name.get(n)
            {
                todo.extend(more);
            }
        }
        seen.into_iter()
            .filter(|n| Some(*n) != me)
            .map(str::to_string)
            .collect()
    };
    let defs: Vec<Vec<String>> = lock
        .defs
        .iter()
        .map(|d| close(&d.reads, Some(&d.name)))
        .collect();
    let tests: Vec<Vec<String>> = lock
        .tests
        .iter()
        .map(|t| close(&t.reads, t.target.as_deref()))
        .collect();
    for (d, r) in lock.defs.iter_mut().zip(defs) {
        d.reads = r;
    }
    for (t, r) in lock.tests.iter_mut().zip(tests) {
        t.reads = r;
    }
}

/// A checked value that differs between two versions of a test: what
/// `stoic lock` lists when it relocks, and `stoic verify` against the lock
/// it trusts, so whoever comes next sees each expected value that moved,
/// even after a relock (04 O9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueChange {
    /// `fee500`, or `t total` for a labelled value.
    pub name: String,
    /// The value before, or `None` when the test didn't check it.
    pub old: Option<String>,
    /// The value now, or `None` when the test no longer checks it.
    pub new: Option<String>,
    /// Where it is (or for a value dropped, its test is) written now.
    pub file: String,
    pub line: usize,
}

impl std::fmt::Display for ValueChange {
    /// `fee500: 44 -> 45 (spec/fees.stoic:5)`, `nothing` for a side
    /// without the value.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let side = |v: &Option<String>| v.as_deref().map_or("nothing".to_string(), one_line);
        write!(
            f,
            "{}: {} -> {} ({}:{})",
            self.name,
            side(&self.old),
            side(&self.new),
            self.file,
            self.line
        )
    }
}

/// The hash of a test element's `definition` that stays the same when only
/// its ID and checked values change: its own part (see [`own_part`]) without
/// the `test ID` line, each `expect exactly [LABEL] "VALUE"` cut to `expect
/// exactly [LABEL]`. So the target, note, steps, inputs, action, unchecked
/// expectations and checked labels (in order) all count. `None` for a
/// field's example, whose ID is made of its value.
pub fn skeleton(definition: &str) -> Option<String> {
    let own = own_part(definition);
    let rest = own
        .strip_prefix("test ")?
        .split_once('\n')
        .map_or("", |(_, r)| r);
    // A value is written quoted, and a label holds no quote, so the value
    // starts at the line's first quote.
    let lines: Vec<&str> = rest
        .lines()
        .map(|l| match l.strip_prefix("expect exactly ") {
            Some(_) => l[..l.find('"').unwrap_or(l.len())].trim_end(),
            None => l,
        })
        .collect();
    Some(sha256_hex(lines.join("\n").as_bytes()))
}

/// The tests of `new` that are renamed tests of `old`: by index in `new`,
/// the test of `old` each was. A test only `old` has (by file and ID) and a
/// test only `new` has are one renamed when they have the same file, target
/// and [`skeleton`], and no other test only `old` or only `new` has shares
/// those. Nothing else pairs, and a test without a skeleton (an example, or
/// one locked before skeletons) never does.
pub fn renamed<'a>(old: &'a [LockedTest], new: &[LockedTest]) -> HashMap<usize, &'a LockedTest> {
    type Shape<'t> = (&'t str, Option<&'t str>, &'t str);
    fn key(t: &LockedTest) -> (&str, &str) {
        (&t.file, &t.id)
    }
    fn shape(t: &LockedTest) -> Option<Shape<'_>> {
        Some((&t.file, t.target.as_deref(), t.skeleton.as_deref()?))
    }
    let in_old: HashSet<(&str, &str)> = old.iter().map(key).collect();
    let in_new: HashSet<(&str, &str)> = new.iter().map(key).collect();
    // Each shape's tests only one side has: how many, and the first.
    let mut gone: HashMap<Shape, (usize, &LockedTest)> = HashMap::new();
    for t in old.iter().filter(|t| !in_new.contains(&key(t))) {
        if let Some(s) = shape(t) {
            gone.entry(s).and_modify(|e| e.0 += 1).or_insert((1, t));
        }
    }
    let mut came: HashMap<Shape, (usize, usize)> = HashMap::new();
    for (i, t) in new.iter().enumerate() {
        if !in_old.contains(&key(t))
            && let Some(s) = shape(t)
        {
            came.entry(s).and_modify(|e| e.0 += 1).or_insert((1, i));
        }
    }
    came.into_iter()
        .filter_map(|(s, (n, i))| match gone.get(&s) {
            Some(&(1, t)) if n == 1 => Some((i, t)),
            _ => None,
        })
        .collect()
}

/// How test `id`'s checked values went from `old` to `new` (written in
/// `file` at `lines`), matched by label: each one changed (as verify
/// compares them: see [`crate::values::same`]) or dropped, in `old`'s
/// order, then each one added, in `new`'s.
pub fn value_changes(
    id: &str,
    old: &[Check],
    new: &[Check],
    file: &str,
    lines: &TestLines,
) -> Vec<ValueChange> {
    let mut out = Vec::new();
    let change = |c: &Check, old: Option<&Check>, new: Option<(usize, &Check)>| ValueChange {
        name: c.name(id),
        old: old.map(|o| o.value.clone()),
        new: new.map(|(_, n)| n.value.clone()),
        file: file.to_string(),
        line: match new {
            Some((i, _)) => lines.checks.get(i).copied().unwrap_or(lines.test),
            None => lines.test,
        },
    };
    for o in old {
        match new.iter().enumerate().find(|(_, n)| n.label == o.label) {
            Some((_, n)) if crate::values::same(&o.value, &n.value) => {}
            found => out.push(change(o, Some(o), found)),
        }
    }
    for (i, n) in new.iter().enumerate() {
        if !old.iter().any(|o| o.label == n.label) {
            out.push(change(n, None, Some((i, n))));
        }
    }
    out
}

/// Every checked value `new` changes from `old`, test by test in `new`'s
/// order, matched by ID (unique in a lock), or [`renamed`] (named `OLD ->
/// NEW`), where `lines[i]` is where `new.tests[i]` is written: what `stoic
/// lock` prints after relocking. Other tests only one of them has are added
/// or removed, not changed values.
pub fn relock_values(old: &Lock, new: &Lock, lines: &[TestLines]) -> Vec<ValueChange> {
    let mut before: HashMap<&str, &LockedTest> = HashMap::new();
    for t in &old.tests {
        before.entry(t.id.as_str()).or_insert(t);
    }
    let renames = renamed(&old.tests, &new.tests);
    let none = TestLines::default();
    new.tests
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let at = lines.get(i).unwrap_or(&none);
            match renames.get(&i) {
                Some(p) => Some((format!("{} -> {}", p.id, t.id), t, *p, at)),
                None => Some((t.id.clone(), t, *before.get(t.id.as_str())?, at)),
            }
        })
        .flat_map(|(name, t, p, at)| value_changes(&name, &p.checks, &t.checks, &t.file, at))
        .collect()
}

/// A test ID locked more than once. Reports match tests by ID alone, so one
/// reported `ok` would satisfy every locked `ok`: IDs must be unique across
/// all the files in a lock.
#[derive(Debug, Clone, PartialEq)]
pub struct DuplicateId {
    pub id: String,
    /// The file of the first test with this ID.
    pub first: String,
    /// The file of a later test with the same ID (may equal `first` in a
    /// hand-edited lock).
    pub second: String,
}

impl std::fmt::Display for DuplicateId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.first == self.second {
            write!(f, "test ID `{}` is locked twice in {}", self.id, self.first)
        } else {
            write!(
                f,
                "test ID `{}` is defined in both {} and {}; IDs must be unique across locked files, \
                 since one reported test would satisfy both (rename one)",
                self.id, self.first, self.second
            )
        }
    }
}

/// Every test ID that appears again after its first occurrence in `tests`.
pub fn duplicate_ids(tests: &[LockedTest]) -> Vec<DuplicateId> {
    let mut first: HashMap<&str, &LockedTest> = HashMap::new();
    let mut out = Vec::new();
    for t in tests {
        match first.get(t.id.as_str()) {
            Some(f) => out.push(DuplicateId {
                id: t.id.clone(),
                first: f.file.clone(),
                second: t.file.clone(),
            }),
            None => {
                first.insert(&t.id, t);
            }
        }
    }
    out
}

/// How one test differs between an old lock and a new one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change<'a> {
    /// In the new lock only.
    Added(&'a LockedTest),
    /// In both, with a different hash: the new one. Its own part changed,
    /// or the old lock can't tell (written before `own` hashes).
    Changed(&'a LockedTest),
    /// In both, with a different hash but the same `own` hash: only what it
    /// tests changed. The new one.
    Target(&'a LockedTest),
    /// In the old lock only.
    Removed(&'a LockedTest),
    /// [`renamed`]: the old test, then the new one.
    Renamed(&'a LockedTest, &'a LockedTest),
}

/// What relocking from `old` to `new` changes, test by test, matched by
/// `(file, id)`: the added and changed tests in `new`'s order, then the
/// removed ones in `old`'s. Linear: `old` is indexed once.
pub fn diff<'a>(old: &'a Lock, new: &'a Lock) -> Vec<Change<'a>> {
    let key = |t: &'a LockedTest| (t.file.as_str(), t.id.as_str());
    let before: HashMap<(&str, &str), &LockedTest> =
        old.tests.iter().map(|t| (key(t), t)).collect();
    let after: HashSet<(&str, &str)> = new.tests.iter().map(key).collect();
    let renames = renamed(&old.tests, &new.tests);
    let mut out = Vec::new();
    for (i, t) in new.tests.iter().enumerate() {
        match before.get(&key(t)) {
            None => match renames.get(&i) {
                Some(p) => out.push(Change::Renamed(p, t)),
                None => out.push(Change::Added(t)),
            },
            // Only a lock with `own` hashes can tell; an older one is never
            // guessed at, as in `verify`.
            Some(p) if p.hash != t.hash && p.own.is_some() && p.own == t.own => {
                out.push(Change::Target(t))
            }
            Some(p) if p.hash != t.hash => out.push(Change::Changed(t)),
            Some(_) => {}
        }
    }
    let gone: HashSet<(&str, &str)> = renames.values().map(|p| key(p)).collect();
    for p in &old.tests {
        if !after.contains(&key(p)) && !gone.contains(&key(p)) {
            out.push(Change::Removed(p));
        }
    }
    out
}

/// What `stoic lock` prints about a relock: one line per change, and the
/// changes counted by kind.
#[derive(Debug, Clone, PartialEq)]
pub struct Relock {
    pub lines: Vec<String>,
    pub counts: TestDriftCounts,
}

impl Relock {
    /// The count line printed after the changes, when there are any:
    /// `tests: 1 changed, 42 only through their target, 0 added, 0 removed`.
    pub fn summary(&self) -> Option<String> {
        let n = self.counts;
        (n != TestDriftCounts::default()).then(|| n.to_string())
    }
}

/// The lines `stoic lock` prints for `changes` (from [`diff`] of the lock
/// it replaced and `new`), where `targets[i]` is what `new.tests[i]` is
/// bound to (from [`build_with_targets`]): `+ ID  summary`, `~ ID  summary`
/// for a test whose own text changed, `- ID  summary`, and `~ ID  what it
/// tests changed …` for one that changed only through its target. Unless
/// `per_test`, two or more of those of one target share a line, `~ N tests
/// of `target`: what they test changed …`, after the others (in the order
/// their targets first change), as `stoic verify` groups its drift.
pub fn relock(changes: &[Change], new: &Lock, targets: &[String], per_test: bool) -> Relock {
    let key = |t: &LockedTest| (t.file.clone(), t.id.clone());
    let target_of: HashMap<(String, String), &str> = new
        .tests
        .iter()
        .zip(targets)
        .map(|(t, target)| (key(t), target.as_str()))
        .collect();
    let target = |t: &LockedTest| target_of.get(&key(t)).copied().unwrap_or_default();
    let mut groups: Vec<(&str, usize)> = Vec::new();
    if !per_test {
        for c in changes {
            if let Change::Target(t) = c {
                match groups.iter_mut().find(|(g, _)| *g == target(t)) {
                    Some((_, n)) => *n += 1,
                    None => groups.push((target(t), 1)),
                }
            }
        }
        groups.retain(|(_, n)| *n > 1);
    }
    let mut counts = TestDriftCounts::default();
    let mut lines = Vec::new();
    for c in changes {
        let (sign, t, text) = match c {
            Change::Added(t) => {
                counts.added += 1;
                ('+', t, t.summary.as_str())
            }
            Change::Changed(t) => {
                counts.changed += 1;
                ('~', t, t.summary.as_str())
            }
            Change::Removed(t) => {
                counts.removed += 1;
                ('-', t, t.summary.as_str())
            }
            Change::Renamed(p, t) => {
                counts.renamed += 1;
                lines.push(format!("~ {} -> {}  {}", p.id, t.id, t.summary));
                continue;
            }
            Change::Target(t) => {
                counts.target += 1;
                if groups.iter().any(|(g, _)| *g == target(t)) {
                    continue;
                }
                ('~', t, TARGET_ONLY_IT)
            }
        };
        lines.push(format!("{sign} {}  {text}", t.id));
    }
    for (target, n) in groups {
        lines.push(format!("~ {n} tests of `{target}`: {TARGET_ONLY_THEY}"));
    }
    Relock { lines, counts }
}

// ---------------------------------------------------------------- lock file

/// Write `text` to `path` atomically: into a temporary file in the same
/// folder, flushed to disk, then renamed over `path`, and the folder flushed
/// too, so the rename itself survives a crash. A reader sees the old lock or
/// the new one, never an empty or half-written file. The temporary file is
/// removed if anything before the rename fails.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let name = path.file_name().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} isn't a file path", path.display()),
        )
    })?;
    let tmp = path.with_file_name(format!(
        ".{}.{}-{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        rename_over(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return result;
    }
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    sync_dir(dir).map_err(|e| {
        std::io::Error::new(
            e.kind(),
            format!("flushing {} after the rename: {e}", dir.display()),
        )
    })
}

/// Rename `from` over `to`. On Windows a file another program has open
/// without sharing deletion (a virus scanner or indexer looking at the
/// lock just written, an editor reading it) refuses to be replaced for a
/// moment, with "access denied": the rename is retried for up to about a
/// second before that counts. Elsewhere it's one rename.
fn rename_over(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut wait = std::time::Duration::from_millis(10);
    for _ in 0..7 {
        match std::fs::rename(from, to) {
            Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(wait);
                wait *= 2;
            }
            r => return r,
        }
    }
    std::fs::rename(from, to)
}

/// Flush `dir`'s entries to disk, so a file just renamed into it stays
/// renamed after a crash. Unix only: Windows can't open a folder as a file,
/// and its filesystems journal renames. A filesystem that can't flush a
/// folder (`EINVAL`) is left as it is.
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    if cfg!(windows) {
        return Ok(());
    }
    match std::fs::File::open(dir).and_then(|d| d.sync_all()) {
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => Ok(()),
        r => r,
    }
}

/// The pid in the name of a file [`write_atomic`] left beside `lock_name`
/// when its run was killed mid-write, `.<lock_name>.<pid>-<n>.tmp`, or that an
/// older stoic left while removing a stale guard, `<lock_name>.lock.stale-<pid>`.
fn leftover_pid(file_name: &str, lock_name: &str) -> Option<u32> {
    let pid = if let Some(rest) = file_name
        .strip_prefix('.')
        .and_then(|s| s.strip_prefix(lock_name))
        .and_then(|s| s.strip_prefix('.'))
        .and_then(|s| s.strip_suffix(".tmp"))
    {
        let (pid, seq) = rest.split_once('-')?;
        seq.parse::<u64>().ok()?;
        pid
    } else {
        file_name
            .strip_prefix(lock_name)?
            .strip_prefix(".lock.stale-")?
    };
    pid.parse().ok()
}

/// Held while `stoic lock` reads the old lock and writes the new one (only
/// then: see [`replace`]), so two runs can't interleave. It is an exclusive
/// OS file lock ([`std::fs::File::try_lock`]) on the file `<lock>.lock`
/// (`stoic.lock.lock`), which holds the run's pid, host and start time for
/// the messages of the runs it keeps out. The system releases the lock when
/// its process dies, however it dies, so whether a guard is held is never a
/// guess from a pid: a guard file no run holds was left by an interrupted
/// run and is taken over. The one exception is a guard naming another host,
/// since file locks may not reach across machines on a network filesystem
/// (see [`Guard::acquire_with`]).
///
/// On release the file is removed and then unlocked (on Windows, where a
/// file can't be told apart from its replacement, it is emptied and stays),
/// and a run that locks a file checks that it is still the one at the path,
/// so two runs never hold two different guard files at once.
///
/// Where the filesystem refuses file locks, `--force-unlock` falls back to
/// the file alone: created exclusively, removed when done.
#[derive(Debug)]
pub struct Guard {
    path: PathBuf,
    /// The guard file, locked for as long as this is alive (unless
    /// `file_only`).
    file: std::fs::File,
    /// Without a file lock, what this run wrote into the file: it's removed
    /// on release only while it still says so.
    file_only: Option<String>,
    /// Set when this run took over a guard another left, saying whose, or
    /// guards with the file alone.
    pub note: Option<String>,
}

/// How a guard file is locked: [`std::fs::File::try_lock`], but for tests
/// of a filesystem that refuses locks.
type TryLock = fn(&std::fs::File) -> Result<(), std::fs::TryLockError>;

/// How old (by its modification time) a guard naming another host must be
/// before `--force-unlock` removes it.
pub const FORCE_UNLOCK_AGE: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// What a guard file says about the run that wrote it.
#[derive(Debug, Clone, PartialEq)]
struct Holder {
    pid: u32,
    /// Absent in a guard an older stoic wrote, or when the host has no
    /// usable name.
    host: Option<String>,
    /// When it took the guard, in seconds since 1970.
    started: Option<f64>,
}

/// A guard file's content, as far as it can be read.
#[derive(Debug, Clone, PartialEq)]
enum Says {
    /// Empty: a run creates the file a moment before it locks it.
    Nothing,
    Run(Holder),
    /// Anything else, never shown: it could hold any bytes.
    Unreadable,
}

impl Holder {
    /// `pid N on HOST`, or `pid N`.
    fn who(&self) -> String {
        match &self.host {
            Some(h) => format!("pid {} on {h}", self.pid),
            None => format!("pid {}", self.pid),
        }
    }

    /// The host it names, when that is another machine's.
    fn other_host(&self) -> Option<&str> {
        let host = self.host.as_deref()?;
        let here = this_host()?;
        (!host.eq_ignore_ascii_case(here)).then_some(host)
    }
}

/// Parse a guard file: `pid N`, `host H` and `started T` lines, each once
/// (an older stoic wrote only `pid N`). Anything else is
/// [`Says::Unreadable`].
fn parse_guard(text: &str) -> Says {
    if text.trim().is_empty() {
        return Says::Nothing;
    }
    let (mut pid, mut host, mut started) = (None, None, None);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        let value = value.trim();
        let ok = match key {
            "pid" if pid.is_none() => {
                pid = value.parse::<u32>().ok().filter(|p| *p > 0);
                pid.is_some()
            }
            "host" if host.is_none() && valid_host(value) => {
                host = Some(value.to_string());
                true
            }
            "started" if started.is_none() => {
                started = value
                    .parse::<f64>()
                    .ok()
                    .filter(|t| t.is_finite() && *t >= 0.0);
                started.is_some()
            }
            _ => false,
        };
        if !ok {
            return Says::Unreadable;
        }
    }
    match pid {
        Some(pid) => Says::Run(Holder { pid, host, started }),
        None => Says::Unreadable,
    }
}

/// A host name safe to print and compare: visible ASCII, at most 253 bytes.
fn valid_host(h: &str) -> bool {
    (1..=253).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_graphic())
}

/// This machine's host name, when it has a usable one.
fn this_host() -> Option<&'static str> {
    static HOST: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    HOST.get_or_init(|| system_host().filter(|h| valid_host(h)))
        .as_deref()
}

#[cfg(unix)]
fn system_host() -> Option<String> {
    unsafe extern "C" {
        fn gethostname(name: *mut std::ffi::c_char, len: usize) -> std::ffi::c_int;
    }
    let mut buf = [0u8; 256];
    // SAFETY: `buf` is valid for `buf.len()` bytes, and gethostname writes
    // at most that many.
    if unsafe { gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    Some(std::str::from_utf8(&buf[..end]).ok()?.trim().to_string())
}

#[cfg(not(unix))]
fn system_host() -> Option<String> {
    std::env::var("COMPUTERNAME").ok()
}

/// Now, in seconds since 1970.
fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// What this run writes into the guard it holds.
fn guard_content() -> String {
    let host = this_host()
        .map(|h| format!("host {h}\n"))
        .unwrap_or_default();
    format!(
        "pid {}\n{host}started {:.3}\n",
        std::process::id(),
        now_secs()
    )
}

/// Open the guard file at `path` to read and write, creating it if needed;
/// the flag says whether this call created it. `Ok(None)` when it was
/// removed between the two tries.
fn open_guard(path: &Path) -> std::io::Result<Option<(std::fs::File, bool)>> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true);
    match options.clone().create_new(true).open(path) {
        Ok(f) => Ok(Some((f, true))),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => match options.open(path) {
            Ok(f) => Ok(Some((f, false))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            // Being deleted (Windows refuses to open such a file).
            Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied => Ok(None),
            Err(e) => Err(e),
        },
        Err(e) => Err(e),
    }
}

/// What the open guard file says. A held guard can't be read on Windows,
/// where the lock covers reads too: [`Says::Unreadable`].
fn read_guard(file: &mut std::fs::File) -> Says {
    use std::io::{Read, Seek};
    let mut bytes = Vec::new();
    let read = file
        .seek(std::io::SeekFrom::Start(0))
        .and_then(|_| file.take(4096).read_to_end(&mut bytes));
    match (read, String::from_utf8(bytes)) {
        (Ok(_), Ok(text)) => parse_guard(&text),
        _ => Says::Unreadable,
    }
}

/// `file` is the file at `path` now, not one removed (or replaced) since
/// it was opened.
#[cfg(unix)]
fn same_file(file: &std::fs::File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (file.metadata(), std::fs::metadata(path)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// On Windows a guard file is never removed (see [`Guard`]), so the file
/// at `path` is the one opened while it's there.
#[cfg(not(unix))]
fn same_file(_: &std::fs::File, path: &Path) -> bool {
    path.exists()
}

/// The age of the file's last modification.
fn modified_age(file: &std::fs::File) -> Option<std::time::Duration> {
    file.metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
}

/// Why a guard wasn't taken.
enum Refused {
    /// Another run holds it: worth waiting for.
    Held(Says),
    /// No run here holds it, but it names another host, where a run may
    /// hold it unseen: worth waiting for too, since a run there removes
    /// it within milliseconds. `age` is how long ago it was written.
    OtherHost {
        holder: Holder,
        age: Option<std::time::Duration>,
        force_unlock: bool,
    },
    /// The filesystem refuses file locks (`error`), and with
    /// `--force-unlock` a guard file that may be another run's is there,
    /// written `age` ago: worth waiting for, since such a run removes it
    /// within milliseconds.
    Unverifiable {
        says: Says,
        age: Option<std::time::Duration>,
        error: String,
    },
    /// The guard file couldn't be opened, locked or written.
    Failed(String),
}

impl Refused {
    /// The error for the guard at `path`, which this run asked for at
    /// `asked` (seconds since 1970) and then waited `waited` for.
    fn into_message(self, path: &Path, asked: f64, waited: std::time::Duration) -> String {
        let path = path.display();
        match self {
            Refused::Held(says) => {
                let who = match &says {
                    Says::Run(h) => {
                        // When it was taken against when this run first
                        // asked, so the wait doesn't count.
                        let started = h.started.map_or(String::new(), |t| {
                            format!(
                                ", started {}s before this run asked",
                                (asked - t).max(0.0) as u64
                            )
                        });
                        format!("{}{started}", h.who())
                    }
                    _ => "holder unknown".to_string(),
                };
                let held = if waited.is_zero() {
                    format!("it holds {path}")
                } else {
                    format!("it still held {path} after waiting {}s", waited.as_secs())
                };
                format!("another stoic lock is running ({who}): {held}; retry once it's done")
            }
            Refused::OtherHost {
                holder,
                age,
                force_unlock,
            } => {
                let host = holder.host.as_deref().unwrap_or_default();
                let ago = age.map_or(String::new(), |a| format!(" {}s ago", a.as_secs()));
                let minutes = FORCE_UNLOCK_AGE.as_secs() / 60;
                let then = if force_unlock {
                    format!(
                        "remove {path}; --force-unlock only removes it once it's over {minutes} minutes old"
                    )
                } else {
                    format!(
                        "remove {path}, or pass --force-unlock to remove it once it's over {minutes} minutes old"
                    )
                };
                format!(
                    "another stoic lock may be running on {host}: {path} was written there by \
                     pid {}{ago}, and file locks may not reach across machines (a network \
                     filesystem), so this run can't tell. If none is running there, {then}",
                    holder.pid
                )
            }
            Refused::Unverifiable { says, age, error } => {
                let by = match &says {
                    Says::Run(h) => format!(" by {}", h.who()),
                    _ => String::new(),
                };
                let ago = age.map_or(String::new(), |a| format!(" {}s ago", a.as_secs()));
                format!(
                    "can't tell whether another stoic lock is running: {path} can't be locked \
                     here ({error}) and was written{by}{ago}; --force-unlock only removes it \
                     once it's over {} minutes old",
                    FORCE_UNLOCK_AGE.as_secs() / 60
                )
            }
            Refused::Failed(m) => m,
        }
    }
}

impl Guard {
    /// The guard file for `lock_path`.
    pub fn path_for(lock_path: &Path) -> PathBuf {
        let mut name = lock_path.file_name().unwrap_or_default().to_os_string();
        name.push(".lock");
        lock_path.with_file_name(name)
    }

    /// Take the guard for `lock_path`, failing at once if it's held: see
    /// [`Guard::acquire_with`].
    pub fn acquire(lock_path: &Path) -> Result<Guard, String> {
        Self::acquire_with(lock_path, false)
    }

    /// Take the guard for `lock_path`, failing at once if another run holds
    /// it. A guard file no run holds is taken over, and [`Guard::note`]
    /// says whose it was, unless it names another host: a run there may
    /// hold it where this one can't see. That one is taken only with
    /// `force_unlock`, once it's older than [`FORCE_UNLOCK_AGE`]. A guard
    /// another run holds is never taken, `force_unlock` or not.
    ///
    /// Where the filesystem refuses file locks, it fails naming the guard,
    /// unless `force_unlock`: then the guard is the file alone, created
    /// exclusively, and an existing one is taken over only once it's older
    /// than [`FORCE_UNLOCK_AGE`].
    pub fn acquire_with(lock_path: &Path, force_unlock: bool) -> Result<Guard, String> {
        Self::acquire_using(
            lock_path,
            force_unlock,
            std::time::Duration::ZERO,
            std::fs::File::try_lock,
        )
    }

    /// [`Guard::acquire_with`], but while another run holds the guard, try
    /// again for up to `wait` before giving up. `stoic lock` holds it only
    /// for the few milliseconds it takes to read the old lock and write the
    /// new one, so a short wait turns a collision into a queue. Errors that
    /// aren't a held guard (the folder can't be written) fail at once.
    pub fn acquire_waiting(
        lock_path: &Path,
        force_unlock: bool,
        wait: std::time::Duration,
    ) -> Result<Guard, String> {
        Self::acquire_using(lock_path, force_unlock, wait, std::fs::File::try_lock)
    }

    /// [`Guard::acquire_waiting`], locking with `try_lock`.
    fn acquire_using(
        lock_path: &Path,
        force_unlock: bool,
        wait: std::time::Duration,
        try_lock: TryLock,
    ) -> Result<Guard, String> {
        let asked = now_secs();
        let deadline = std::time::Instant::now() + wait;
        let mut pause = std::time::Duration::from_millis(1);
        loop {
            match Self::try_acquire(lock_path, force_unlock, try_lock) {
                Ok(g) => return Ok(g),
                Err(
                    Refused::Held(_) | Refused::OtherHost { .. } | Refused::Unverifiable { .. },
                ) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(pause);
                    pause = (pause * 2).min(std::time::Duration::from_millis(25));
                }
                Err(r) => return Err(r.into_message(&Self::path_for(lock_path), asked, wait)),
            }
        }
    }

    fn try_acquire(
        lock_path: &Path,
        force_unlock: bool,
        try_lock: TryLock,
    ) -> Result<Guard, Refused> {
        use std::io::{Seek, Write};
        let path = Self::path_for(lock_path);
        // Each pass that fails found a guard released (and removed) between
        // opening and locking it, so another run got through: a few are
        // plenty.
        for _ in 0..16 {
            let (mut file, created) = match open_guard(&path) {
                Ok(Some(f)) => f,
                Ok(None) => continue,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let dir = path.parent().unwrap_or(Path::new("."));
                    return Err(Refused::Failed(format!(
                        "can't create {}: its folder {} doesn't exist",
                        path.display(),
                        dir.display()
                    )));
                }
                Err(e) => return Err(Refused::Failed(format!("creating {}: {e}", path.display()))),
            };
            match try_lock(&file) {
                Ok(()) => {}
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err(Refused::Held(read_guard(&mut file)));
                }
                Err(std::fs::TryLockError::Error(e)) if force_unlock => {
                    return Self::file_only(path, file, created, e);
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    drop(file);
                    if created {
                        let _ = std::fs::remove_file(&path);
                    }
                    return Err(Refused::Failed(format!(
                        "can't lock {}: {e}. Its filesystem may not support file locks (some \
                         network filesystems don't); if no other stoic lock can run on this \
                         lock meanwhile, pass --force-unlock to guard it with the file alone",
                        path.display()
                    )));
                }
            }
            if !same_file(&file, &path) {
                continue;
            }
            let note = match read_guard(&mut file) {
                Says::Nothing => None,
                Says::Run(h) => match h.other_host() {
                    None => Some(format!(
                        "removed a stale guard left by {}; no run held it",
                        h.who()
                    )),
                    Some(_) => {
                        let age = modified_age(&file);
                        if !(force_unlock && age.is_some_and(|a| a >= FORCE_UNLOCK_AGE)) {
                            return Err(Refused::OtherHost {
                                holder: h,
                                age,
                                force_unlock,
                            });
                        }
                        Some(format!(
                            "removed a guard left by {} {}s ago (--force-unlock)",
                            h.who(),
                            age.unwrap_or_default().as_secs()
                        ))
                    }
                },
                Says::Unreadable => Some(
                    "removed a stale guard that doesn't say whose it is; no run held it".into(),
                ),
            };
            let written = file
                .set_len(0)
                .and_then(|_| file.seek(std::io::SeekFrom::Start(0)))
                .and_then(|_| file.write_all(guard_content().as_bytes()));
            let guard = Guard {
                path,
                file,
                file_only: None,
                note,
            };
            if let Err(e) = written {
                let path = guard.path.display().to_string();
                drop(guard);
                return Err(Refused::Failed(format!("writing {path}: {e}")));
            }
            return Ok(guard);
        }
        Err(Refused::Held(Says::Nothing))
    }

    /// The guard as the file alone, `file` (just `created`, or not), since
    /// its filesystem refuses file locks with `error` and `--force-unlock`
    /// was given: this run's if it created it, or an existing one once it's
    /// older than [`FORCE_UNLOCK_AGE`]. Two runs taking over the same old
    /// file at once could both hold it: without a lock, nothing can say.
    fn file_only(
        path: PathBuf,
        mut file: std::fs::File,
        created: bool,
        error: std::io::Error,
    ) -> Result<Guard, Refused> {
        use std::io::{Seek, Write};
        let why = format!(
            "{} can't be locked here ({error}), so this run guards with the file alone \
             (--force-unlock)",
            path.display()
        );
        let note = if created {
            why
        } else {
            let says = read_guard(&mut file);
            let age = modified_age(&file);
            let Some(age) = age.filter(|a| *a >= FORCE_UNLOCK_AGE) else {
                return Err(Refused::Unverifiable {
                    says,
                    age,
                    error: error.to_string(),
                });
            };
            let whose = match &says {
                Says::Run(h) => format!(" left by {}", h.who()),
                _ => String::new(),
            };
            format!("removed a guard{whose} {}s old; {why}", age.as_secs())
        };
        let content = guard_content();
        let written = file
            .set_len(0)
            .and_then(|_| file.seek(std::io::SeekFrom::Start(0)))
            .and_then(|_| file.write_all(content.as_bytes()));
        let guard = Guard {
            path,
            file,
            file_only: Some(content),
            note: Some(note),
        };
        if let Err(e) = written {
            let path = guard.path.display().to_string();
            drop(guard);
            return Err(Refused::Failed(format!("writing {path}: {e}")));
        }
        Ok(guard)
    }
}

impl Guard {
    /// Remove the files killed runs left beside this guard's lock (see
    /// [`leftover_pid`]). Only a run holding the guard writes one, so while
    /// this run holds it, each is a leftover, whatever pid it names. Returns
    /// the removed paths, sorted.
    pub fn remove_leftovers(&self) -> Vec<PathBuf> {
        let name = self.path.file_name().and_then(|n| n.to_str());
        let Some(lock_name) = name.and_then(|n| n.strip_suffix(".lock")) else {
            return Vec::new();
        };
        let dir = match self.path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut removed: Vec<PathBuf> = entries
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| leftover_pid(n, lock_name).is_some())
            })
            .filter(|e| std::fs::remove_file(e.path()).is_ok())
            .map(|e| e.path())
            .collect();
        removed.sort();
        removed
    }
}

/// What [`sweep`] did.
#[derive(Debug, Default)]
pub struct Swept {
    /// The guard's note, when taking it took over one a killed run left.
    pub note: Option<String>,
    /// The temporary files removed (see [`Guard::remove_leftovers`]).
    pub removed: Vec<PathBuf>,
}

/// Clear what killed runs left beside the lock at `lock_path`, if its guard
/// can be taken at once: a guard no run holds, and temporary files. `stoic
/// lock` does this before it compiles, so a run whose spec doesn't compile
/// cleans up too. A guard another run holds is left alone, and so is
/// everything it guards.
pub fn sweep(lock_path: &Path, force_unlock: bool) -> Swept {
    match Guard::acquire_with(lock_path, force_unlock) {
        Ok(g) => Swept {
            removed: g.remove_leftovers(),
            note: g.note.clone(),
        },
        Err(_) => Swept::default(),
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(mine) = &self.file_only {
            if std::fs::read_to_string(&self.path).is_ok_and(|s| s == *mine) {
                let _ = std::fs::remove_file(&self.path);
            }
            return;
        }
        // Removed while still locked, and only while it's still this file,
        // so no run locks a file that's no longer the guard (see
        // `same_file`). The lock goes when `file` closes, after this.
        if cfg!(unix) {
            if same_file(&self.file, &self.path) {
                let _ = std::fs::remove_file(&self.path);
            }
        } else {
            let _ = self.file.set_len(0);
        }
    }
}

/// How long `stoic lock` waits for another run to release the guard.
pub const GUARD_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// What [`replace`] found and did.
#[derive(Debug)]
pub struct Replaced {
    /// The lock's text just before it was replaced, read under the guard:
    /// what the new lock should be compared with. `None` when there was no
    /// lock (or it couldn't be read).
    pub previous: Option<String>,
    /// `previous` differs from what the caller read before it compiled:
    /// another run relocked in between, and this one was written on top of
    /// it.
    pub changed_meanwhile: bool,
    /// The guard's note, when taking it removed a stale one.
    pub note: Option<String>,
    /// The temporary files killed runs left, removed under the guard.
    pub removed: Vec<PathBuf>,
}

/// Replace the lock at `lock_path` with `text`, holding its [`Guard`] only
/// while doing so: take the guard (waiting up to [`GUARD_WAIT`]), read the
/// current lock, write `text` atomically, release. `read_before` is the
/// lock as the caller read it before building `text`; when the lock no
/// longer says that, another run relocked meanwhile, and
/// [`Replaced::changed_meanwhile`] says so: the last writer wins, but never
/// silently. Nothing is written when the lock already says `text`.
pub fn replace(
    lock_path: &Path,
    text: &str,
    read_before: Option<&str>,
    force_unlock: bool,
) -> Result<Replaced, String> {
    replace_with(lock_path, read_before, force_unlock, |_| {
        Ok::<_, std::convert::Infallible>(text.to_string())
    })
    .map(|r| match r {
        Ok(r) => r,
        Err(never) => match never {},
    })
}

/// [`replace`], with the new lock made by `make` from the current one
/// (`None` when there is none), read under the guard: a scoped relock
/// (`stoic lock --as`) builds on exactly what it replaces, so a relock by
/// another agent in between is copied, never undone. When
/// `make` refuses, nothing is written, and its error comes back inside
/// `Ok` with what the guard said (its note and cleanup, which the caller
/// still reports); `Err` is a guard or write failure.
#[allow(clippy::type_complexity)]
pub fn replace_with<E>(
    lock_path: &Path,
    read_before: Option<&str>,
    force_unlock: bool,
    make: impl FnOnce(Option<&str>) -> Result<String, E>,
) -> Result<Result<Replaced, (E, Replaced)>, String> {
    let guard = Guard::acquire_waiting(lock_path, force_unlock, GUARD_WAIT)?;
    let removed = guard.remove_leftovers();
    let previous = std::fs::read_to_string(lock_path).ok();
    let changed_meanwhile = previous.as_deref() != read_before;
    let made = make(previous.as_deref());
    if let Ok(text) = &made
        && previous.as_deref() != Some(text.as_str())
    {
        write_atomic(lock_path, text)
            .map_err(|e| format!("writing {}: {e}", lock_path.display()))?;
    }
    let note = guard.note.clone();
    drop(guard);
    let replaced = Replaced {
        previous,
        changed_meanwhile,
        note,
        removed,
    };
    Ok(match made {
        Ok(_) => Ok(replaced),
        Err(e) => Err((e, replaced)),
    })
}

// ---------------------------------------------------------------- inputs

/// Folders never searched for specs: build output, dependencies and VCS data.
const SKIPPED_DIRS: &[&str] = &["target", "node_modules", ".git"];

/// Expand command-line inputs into `.stoic` files. A file is kept as given; a
/// folder is searched recursively for `*.stoic`, sorted, skipping hidden
/// folders, `target`, `node_modules` and `.git`. A file reached twice (`a.stoic
/// .`) is kept once, at its first position. `Err` names the input that can't
/// be read, or a folder that holds no spec.
pub fn collect_stoic_files(inputs: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    for input in inputs {
        let found = if input.is_dir() {
            let mut found = Vec::new();
            walk(input, &mut found).map_err(|e| format!("reading {}: {e}", input.display()))?;
            if found.is_empty() {
                return Err(format!("no .stoic files in {}", input.display()));
            }
            found.sort();
            found
        } else {
            vec![input.clone()]
        };
        for f in found {
            let key = std::fs::canonicalize(&f).unwrap_or_else(|_| f.clone());
            if !seen.contains(&key) {
                seen.push(key);
                out.push(forward(f));
            }
        }
    }
    Ok(out)
}

/// `path` as Stoic prints it. Windows takes either separator, so there each
/// `\` becomes `/` (as [`slashed`] prints it) and every line naming the file
/// reads as on Unix; a verbatim path (`\\?\…`) takes only `\` and is kept.
#[cfg(windows)]
fn forward(path: PathBuf) -> PathBuf {
    match path.to_str() {
        Some(s) if !s.starts_with(r"\\") => PathBuf::from(s.replace('\\', "/")),
        _ => path,
    }
}

/// `path` as Stoic prints it: on Unix as it is, `\` being part of a name.
#[cfg(not(windows))]
fn forward(path: PathBuf) -> PathBuf {
    path
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    walk_ext(dir, "stoic", out)
}

/// Every file named `*.EXT` under `dir`, skipping the folders a spec search
/// skips (hidden ones, `target`, `node_modules`, `.git`), unsorted.
pub(crate) fn walk_ext(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if entry.file_type()?.is_dir() {
            if !name.starts_with('.') && !SKIPPED_DIRS.contains(&name.as_ref()) {
                walk_ext(&path, ext, out)?;
            }
        } else if path.extension().is_some_and(|e| e == ext) {
            out.push(path);
        }
    }
    Ok(())
}

/// `path` with `/` between folders, as Stoic prints paths on every platform:
/// a command it prints then pastes into any shell, Windows' too.
pub fn slashed(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

/// `path` as the lock stores it: relative to `base`, climbing with `../` when
/// it lies outside, with `/` separators on every platform. Both are resolved
/// against the current folder and symlinks first, so `specs/a.stoic` locked
/// into `locks/stoic.lock` becomes `../specs/a.stoic`. `Err` when no relative
/// path exists (a different drive on Windows).
pub fn relative(path: &Path, base: &Path) -> Result<String, String> {
    use std::path::Component;
    let (p, b) = (absolute(path), absolute(base));
    let pc: Vec<Component> = p.components().collect();
    let bc: Vec<Component> = b.components().collect();
    let common = pc.iter().zip(&bc).take_while(|(x, y)| x == y).count();
    // Nothing shared, or only part of a Windows prefix: no relative path.
    if common == 0
        || pc[..common]
            .iter()
            .all(|c| matches!(c, Component::Prefix(_)))
    {
        return Err(format!(
            "{} has no path relative to {}",
            path.display(),
            base.display()
        ));
    }
    let mut parts: Vec<String> = vec!["..".to_string(); bc.len() - common];
    parts.extend(
        pc[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    Ok(parts.join("/"))
}

/// What every refusal of a path out of sight says.
const IN_SIGHT: &str = "a lock's specs must be in plain sight under its folder";

/// Why a lock may not name a path (as stored, relative to its folder).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutOfSight {
    /// It climbs out of the lock's folder (`../specs/a.stoic`).
    Outside,
    /// A folder on it, or the file itself, is hidden: its name starts with
    /// `.` (`.shadow/a.stoic`). Folder walks and most reviews pass over it.
    Hidden(String),
    /// It's absolute.
    Absolute,
}

/// Whether the lock may name `path` (as stored: relative to the lock's
/// folder, `/` separators): `None` when it may. A lock names only specs
/// under its own folder and outside hidden folders, so that what it checks
/// is what a reviewer sees, never a stale copy kept out of sight (04 H11).
/// `stoic lock` refuses such a path; `stoic verify` reports one in an
/// existing lock as an error.
pub fn out_of_sight(path: &str) -> Option<OutOfSight> {
    let p = Path::new(path);
    if p.is_absolute() || p.has_root() || path.starts_with(['/', '\\']) {
        return Some(OutOfSight::Absolute);
    }
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    if parts.contains(&"..") {
        return Some(OutOfSight::Outside);
    }
    // A Windows drive (`C:x`) is a root of its own.
    if parts.first().is_some_and(|c| c.contains(':')) {
        return Some(OutOfSight::Absolute);
    }
    parts
        .iter()
        .find(|c| c.starts_with('.') && **c != ".")
        .map(|c| OutOfSight::Hidden(c.to_string()))
}

/// What `stoic lock` warns about the stored `paths` (relative, `/`
/// separators) some platform can't check out, so a lock written on one
/// can't be verified there: a folder or file name Windows refuses, and two
/// paths that differ only in case, which a case-insensitive filesystem
/// (macOS, Windows) holds as one file. Once per path, in order.
pub fn unportable(paths: &[&str]) -> Vec<String> {
    const RENAME: &str = "so the lock verifies on every platform";
    let mut out = Vec::new();
    let mut seen: Vec<(String, &str)> = Vec::new();
    for &path in paths {
        if let Some(why) = path.split('/').find_map(windows_refuses) {
            out.push(format!(
                "{path} can't be checked out on Windows ({why}); rename it, {RENAME}"
            ));
        }
        let folded = path.to_lowercase();
        match seen.iter().find(|(f, p)| *f == folded && *p != path) {
            Some((_, other)) => out.push(format!(
                "{other} and {path} differ only in case, so macOS and Windows, whose \
                 filesystems ignore it, check out one file for both; rename one, {RENAME}"
            )),
            None => seen.push((folded, path)),
        }
    }
    out
}

/// Why Windows refuses `name` as a file or folder name, if it does.
fn windows_refuses(name: &str) -> Option<String> {
    const DEVICES: &[&str] = &["CON", "PRN", "AUX", "NUL"];
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let upper = stem.to_ascii_uppercase();
    let numbered = |p: &str| {
        upper
            .strip_prefix(p)
            .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
    };
    if DEVICES.contains(&upper.as_str()) || numbered("COM") || numbered("LPT") {
        return Some(format!("{stem} is a device name there"));
    }
    if let Some(c) = name
        .chars()
        .find(|c| c.is_control() || r#"\:*?"<>|"#.contains(*c))
    {
        let c = if c.is_control() {
            format!("\\u{:04x}", c as u32)
        } else {
            c.to_string()
        };
        return Some(format!("a name there can't hold `{c}`"));
    }
    match name.chars().last() {
        Some(c @ ('.' | ' ')) if name != "." && name != ".." => {
            Some(format!("a name there can't end in `{c}`"))
        }
        _ => None,
    }
}

/// The last part of a stored path.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The first part of `path` (as stored, relative to `lock_dir`) that is a
/// symlink in `lock_dir`: a folder on it, or the file itself. `stoic lock`
/// stores the path a symlink leads to, so a lock naming one was edited by
/// hand or the tree changed since, and what verify would read isn't what
/// the path shows a reviewer. `None` when no part is, as far as it exists.
pub fn symlinked(lock_dir: &Path, path: &str) -> Option<String> {
    let mut at = lock_dir.to_path_buf();
    for part in path
        .split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
    {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() => return Some(part.to_string()),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
    None
}

/// One error per path `lock` names that it may not (see [`out_of_sight`]),
/// or that goes through a symlink in `lock_dir` (see [`symlinked`]): its
/// roots, its files and its tests' files, each path once, in that order.
/// `lock_name` is how the lock is shown (`stoic.lock`, `spec/stoic.lock`).
pub fn out_of_sight_errors(lock: &Lock, lock_dir: &Path, lock_name: &str) -> Vec<String> {
    let mut seen: HashSet<&str> = HashSet::new();
    let paths = lock
        .roots
        .iter()
        .chain(lock.files.iter().map(|f| &f.path))
        .chain(lock.tests.iter().map(|t| &t.file));
    let mut out = Vec::new();
    for path in paths {
        if !seen.insert(path.as_str()) {
            continue;
        }
        let place = match out_of_sight(path) {
            None => match symlinked(lock_dir, path) {
                None => continue,
                Some(name) if file_name(path) == name => format!("a symlink ({name})"),
                Some(name) => format!("through a symlinked folder ({name})"),
            },
            Some(why) => match why {
                OutOfSight::Outside => "outside its folder".to_string(),
                OutOfSight::Hidden(name) if file_name(path) == name => {
                    format!("a hidden file ({name})")
                }
                OutOfSight::Hidden(name) => format!("in a hidden folder ({name})"),
                OutOfSight::Absolute => "an absolute path".to_string(),
            },
        };
        out.push(format!(
            "{lock_name} names {path}, {place}: {IN_SIGHT}; relock from them"
        ));
    }
    out
}

/// [`std::fs::canonicalize`] without Windows' verbatim prefix: `\\?\C:\x`
/// becomes `C:\x`, the form the current folder and other tools (git) use,
/// so canonical and non-canonical paths still share a prefix. UNC and other
/// verbatim forms are kept. Unchanged on other platforms.
pub(crate) fn canonical(p: &Path) -> std::io::Result<PathBuf> {
    let c = std::fs::canonicalize(p)?;
    let s = c.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\")
        && rest.as_bytes().get(1) == Some(&b':')
        && rest.as_bytes()[0].is_ascii_alphabetic()
    {
        return Ok(PathBuf::from(rest));
    }
    Ok(c)
}

/// `p` made absolute: canonical when it exists, else its canonical parent
/// joined with its name, else joined to the current folder with `.` and `..`
/// resolved by hand.
pub(crate) fn absolute(p: &Path) -> PathBuf {
    if let Ok(c) = canonical(p) {
        return c;
    }
    if let (Some(parent), Some(name)) = (p.parent(), p.file_name())
        && let Ok(c) = canonical(if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        })
    {
        return c.join(name);
    }
    let joined = std::env::current_dir().unwrap_or_default().join(p);
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------- verify

/// Why a test whose own part is as locked drifted, said of one test…
const TARGET_ONLY_IT: &str = "what it tests changed (its own steps and expectations didn't)";
/// …and of several.
const TARGET_ONLY_THEY: &str = "what they test changed (their own steps and expectations didn't)";

#[derive(Debug, Default)]
pub struct Report {
    /// Problems with what the lock covers, one line each: they fail verify
    /// whatever the results say (see [`crate::coverage`]).
    pub errors: Vec<String>,
    /// Lock drift: anything that changed since `stoic lock`, one line each
    /// (one per test for tests).
    pub drift: Vec<String>,
    /// The tests among `drift`, each with how it changed.
    pub test_drift: Vec<TestDrift>,
    /// The checked values of the drifted tests that changed since the
    /// lock: the lock's value, then the spec's (see [`ValueChange`]).
    pub values: Vec<ValueChange>,
    /// Locked tests, each with its outcome.
    pub results: Vec<(LockedTest, Outcome)>,
    /// Reported tests that match no locked ID.
    pub unknown: Vec<String>,
    /// How much of what the lock covers verify can enforce.
    pub enforced: Enforced,
    /// What the locked files say that verify can't enforce, one line each
    /// (`a.stoic:2: test `t` has nothing verify can compare; …`): the
    /// [`crate::span::code::ENFORCEMENT`] warnings compiling them gives.
    /// `stoic verify --strict` makes each an error.
    pub enforcement: Vec<String>,
    /// What each line of `drift` is about, in the same order: which
    /// definitions, tests and files' rests changed, to say whose they are
    /// (see [`crate::segments`]).
    pub drift_about: Vec<About>,
    /// What `stoic lock` would write now for the lock's files that compile
    /// (without roots): where verify finds each definition and test's
    /// target as the spec has it.
    pub now: Lock,
}

/// Something in a lock that a line of verify's output is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Thing {
    /// A test, by file and ID.
    Test(String, String),
    /// A definition, by file and name.
    Def(String, String),
    /// What no definition or test of a file covers (its
    /// [`LockedFile::rest`]).
    Rest(String),
}

/// Everything a line is about; empty for a line about none of them.
pub type About = Vec<Thing>;

/// How much of a lock verify enforces, for its verdict: the locked tests
/// by what a pass proves, and the spec's formal rules no example tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Enforced {
    /// Tests with checked values (test elements, and examples that report
    /// a verdict): verify compares what they observed, so an edited test
    /// body can't fake a pass.
    pub checked: usize,
    /// Test elements without any: verify sees only pass or fail.
    pub asserted: usize,
    /// A field's `+`/`-` examples that report no verdict: pass or fail too.
    pub examples: usize,
    /// Limits, `!"…"` and or-values of the locked files' fields that no
    /// example tests (see [`crate::checks::untested_rules`]).
    pub untested_rules: usize,
}

impl std::fmt::Display for Enforced {
    /// `227 checked, 101 asserted only, 55 examples`, then `; 3 rules
    /// untested` when there are any.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let plural =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        write!(
            f,
            "{} checked, {} asserted only, {}",
            self.checked,
            self.asserted,
            plural(self.examples, "example", "examples")
        )?;
        if self.untested_rules > 0 {
            write!(
                f,
                "; {} untested",
                plural(self.untested_rules, "rule", "rules")
            )?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Passed(usize),
    Missing,
    Failed(String),
    Skipped(String),
    /// Reported as `dispute ID: why`, whatever else was: the test or the
    /// spec looks wrong or impossible. Never a pass.
    Disputed(String),
    /// Every report passed, but the values it observed aren't the locked
    /// ones (or are missing, or aren't values it checks): one line each,
    /// `ID: expected X, observed Y` or `ID label: …`.
    Wrong(Vec<String>),
}

/// A locked test that drifted, and where `drift` says so.
#[derive(Debug, Clone, PartialEq)]
pub struct TestDrift {
    /// Its line in [`Report::drift`].
    pub line: usize,
    pub id: String,
    pub change: TestChange,
}

/// How a test drifted from the lock.
#[derive(Debug, Clone, PartialEq)]
pub enum TestChange {
    /// Its definition changed: its own part did, or the lock can't tell
    /// (written before `own` hashes).
    Changed,
    /// Its definition changed, but its own part (steps, inputs, action,
    /// expectations) is as locked: only what it tests changed, the target
    /// named here (`signup`, or `signup.username` for a field's example).
    Target(String),
    /// Not in the lock.
    Added,
    /// In the lock, gone from the spec.
    Removed,
    /// In the lock under another ID (see [`renamed`]).
    Renamed,
}

/// How many tests drifted, by [`TestChange`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TestDriftCounts {
    pub changed: usize,
    pub target: usize,
    pub added: usize,
    pub removed: usize,
    pub renamed: usize,
}

impl std::fmt::Display for TestDriftCounts {
    /// `tests: 1 changed, 3 only through their target, 1 added, 0 removed`,
    /// then `, 2 renamed` when some were.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "tests: {} changed, {} only through their target, {} added, {} removed",
            self.changed, self.target, self.added, self.removed
        )?;
        if self.renamed > 0 {
            write!(f, ", {} renamed", self.renamed)?;
        }
        Ok(())
    }
}

impl Report {
    /// The tests that drifted, counted by how.
    pub fn test_drift_counts(&self) -> TestDriftCounts {
        let mut n = TestDriftCounts::default();
        for t in &self.test_drift {
            match t.change {
                TestChange::Changed => n.changed += 1,
                TestChange::Target(_) => n.target += 1,
                TestChange::Added => n.added += 1,
                TestChange::Removed => n.removed += 1,
                TestChange::Renamed => n.renamed += 1,
            }
        }
        n
    }

    /// `drift` as `stoic verify` prints it. With `per_test`, exactly
    /// `drift`. Otherwise two or more tests of the same target that changed
    /// only through it share one line, naming the target, the count and the
    /// IDs; those lines come last (in the order their targets first drift),
    /// so the tests whose own text changed stand out above them.
    pub fn drift_lines(&self, per_test: bool) -> Vec<String> {
        self.drift_lines_about(per_test)
            .into_iter()
            .map(|(line, _)| line)
            .collect()
    }

    /// [`Self::drift_lines`], each with what it is about (see
    /// [`Report::drift_about`]): a grouped line is about its tests.
    pub fn drift_lines_about(&self, per_test: bool) -> Vec<(String, About)> {
        let about = |i: usize| self.drift_about.get(i).cloned().unwrap_or_default();
        if per_test {
            return self
                .drift
                .iter()
                .enumerate()
                .map(|(i, d)| (d.clone(), about(i)))
                .collect();
        }
        let mut groups: Vec<(&str, Vec<&TestDrift>)> = Vec::new();
        for t in &self.test_drift {
            if let TestChange::Target(target) = &t.change {
                match groups.iter_mut().find(|(g, _)| g == target) {
                    Some((_, ts)) => ts.push(t),
                    None => groups.push((target, vec![t])),
                }
            }
        }
        groups.retain(|(_, ts)| ts.len() > 1);
        let grouped: HashSet<usize> = groups
            .iter()
            .flat_map(|(_, ts)| ts.iter().map(|t| t.line))
            .collect();
        let mut out: Vec<(String, About)> = self
            .drift
            .iter()
            .enumerate()
            .filter(|(i, _)| !grouped.contains(i))
            .map(|(i, d)| (d.clone(), about(i)))
            .collect();
        for (target, ts) in groups {
            out.push((
                format!(
                    "{} tests of `{target}`: {TARGET_ONLY_THEY}: {}",
                    ts.len(),
                    ts.iter()
                        .map(|t| t.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                ts.iter().flat_map(|t| about(t.line)).collect(),
            ));
        }
        out
    }

    pub fn ok(&self, strict: bool) -> bool {
        self.errors.is_empty()
            && self.drift.is_empty()
            && self
                .results
                .iter()
                .all(|(_, o)| matches!(o, Outcome::Passed(_)))
            && (!strict || self.unknown.is_empty())
    }
}

/// `file`, a path `lock` records (relative to `lock_dir`, the lock's folder
/// as the command was given it), as the lines verify, check and lock print
/// name it: from the folder the command runs in. `spec/a.stoic` for a lock
/// in `spec`, and `file` alone for one in the current folder.
pub fn shown_path(lock_dir: &Path, file: &str) -> String {
    let dir = lock_dir.to_string_lossy();
    let dir = dir.trim_end_matches(['/', '\\']);
    if dir.is_empty() || dir == "." {
        return file.to_string();
    }
    format!("{dir}/{file}")
}

/// Check the files in `lock` against the lock, then the test `cases` the run
/// reported (read with [`parse_results`]) against the locked tests. The
/// lines name each file as the lock records it.
pub fn verify(lock: &Lock, lock_dir: &Path, cases: &[Case], loader: &dyn Loader) -> Report {
    verify_in(lock, lock_dir, cases, loader, None, Path::new("."))
}

/// [`verify`] as `stoic verify` and `stoic check` run it, its lines naming
/// each file from the folder the command runs in ([`shown_path`]), with
/// `then` giving the tests as the specs `lock` was written from have them
/// (see [`tests_at`]): where `lock` lacks a removed test's skeleton
/// (written before them), it is taken from there, so a renamed test still
/// pairs.
pub fn verify_with(
    lock: &Lock,
    lock_dir: &Path,
    cases: &[Case],
    loader: &dyn Loader,
    then: Option<&dyn Fn() -> Vec<LockedTest>>,
) -> Report {
    verify_in(lock, lock_dir, cases, loader, then, lock_dir)
}

/// [`verify_with`], its lines naming each file as [`shown_path`] does
/// from `shown_from`.
fn verify_in(
    lock: &Lock,
    lock_dir: &Path,
    cases: &[Case],
    loader: &dyn Loader,
    then: Option<&dyn Fn() -> Vec<LockedTest>>,
    shown_from: &Path,
) -> Report {
    let mut report = Report::default();
    let shown = |file: &str| shown_path(shown_from, file);

    // 0. A hand-edited lock may hold an ID twice: one report entry would
    // then satisfy both, so it's an error, never verified.
    for d in duplicate_ids(&lock.tests) {
        report.drift.push(d.to_string());
        report
            .drift_about
            .push(vec![Thing::Test(d.second.clone(), d.id.clone())]);
    }

    // 1. Has anything drifted since the lock?
    let mut current: Vec<(String, TestCase)> = Vec::new();
    // What `stoic lock` would write now, `now.tests` in `current`'s order.
    let mut now = Lock {
        version: lock.version,
        ..Lock::default()
    };
    // Where each of `current` is written, by (file, ID).
    let mut written: HashMap<(String, String), TestLines> = HashMap::new();
    let mut broken: Vec<&str> = Vec::new();
    // Files whose spec changed: where in `drift` that's said, and the file.
    let mut spec_changed: Vec<(usize, &str)> = Vec::new();
    let session = Session::new(loader);
    for f in &lock.files {
        match snapshot_in(&lock_dir.join(&f.path), &session) {
            Err(d) => {
                broken.push(&f.path);
                let first = d
                    .iter()
                    .find(|d| d.level == Level::Error)
                    .map(|d| d.message.clone());
                report.drift.push(if lock_dir.join(&f.path).exists() {
                    format!(
                        "{} doesn't compile: {}",
                        shown(&f.path),
                        first.unwrap_or_default()
                    )
                } else {
                    format!(
                        "{} was removed (or moved) since it was locked: restore it, or relock \
                         without it",
                        shown(&f.path)
                    )
                });
                report.drift_about.push(everything_in(lock, &f.path));
            }
            Ok(snap) => {
                report.enforced.untested_rules += snap.untested_rules;
                // What verify can't enforce, one line each where it's
                // written: errors with --strict (see `Report::enforcement`).
                report.enforcement.extend(
                    snap.enforcement()
                        .map(|(d, line)| format!("{}:{line}: {}", shown(&f.path), d.message)),
                );
                if snap.spec != f.spec {
                    spec_changed.push((report.drift.len(), &f.path));
                    report.drift.push(format!(
                        "{}: the spec changed since it was locked",
                        shown(&f.path)
                    ));
                    // Said once the tests are compared, below.
                    report.drift_about.push(Vec::new());
                }
                let (file, defs, tests) = entries(&f.path, &snap);
                now.files.push(file);
                now.defs.extend(defs);
                now.tests.extend(tests);
                for (t, at) in snap.tests.iter().zip(snap.lines) {
                    written.entry((f.path.clone(), t.id.clone())).or_insert(at);
                }
                current.extend(snap.tests.into_iter().map(|t| (f.path.clone(), t)));
            }
        }
    }
    close_reads(&mut now);
    // A name two locked files define on their own: tests of one don't see
    // changes to the other, whatever the hashes say.
    let named: Vec<(String, PathBuf)> = lock
        .files
        .iter()
        .filter(|f| !broken.contains(&f.path.as_str()))
        .map(|f| (f.path.clone(), lock_dir.join(&f.path)))
        .collect();
    report.errors.extend(
        crate::coverage::clashes(&named, &session)
            .iter()
            .map(ToString::to_string),
    );
    // Both sides indexed by (file, ID), so drift is linear in the tests.
    // The first test wins a duplicated key, as a linear search would.
    let mut spec: HashMap<(&str, &str), usize> = HashMap::new();
    for (i, (file, c)) in current.iter().enumerate() {
        spec.entry((file.as_str(), c.id.as_str())).or_insert(i);
    }
    let locked: HashSet<(&str, &str)> = lock
        .tests
        .iter()
        .map(|t| (t.file.as_str(), t.id.as_str()))
        .collect();
    // The tests of each file that were removed, changed or not locked.
    let mut tests_changed: HashMap<String, Vec<Thing>> = HashMap::new();
    let mut changed = |file: &str, id: &str| {
        let thing = Thing::Test(file.to_string(), id.to_string());
        tests_changed
            .entry(file.to_string())
            .or_default()
            .push(thing.clone());
        vec![thing]
    };
    // A removed test and an added one that are the same but for their IDs
    // and checked values: one change, with its values side by side. A lock
    // written before skeletons lacks them; `then` compiles the specs it was
    // written from, which have them, when a removed test needs one.
    let filled: Vec<LockedTest>;
    let old_tests: &[LockedTest] = match then {
        Some(then)
            if lock.tests.iter().any(|t| {
                t.skeleton.is_none() && !spec.contains_key(&(t.file.as_str(), t.id.as_str()))
            }) && now
                .tests
                .iter()
                .any(|t| !locked.contains(&(t.file.as_str(), t.id.as_str()))) =>
        {
            filled = with_skeletons(&lock.tests, &then());
            &filled
        }
        _ => &lock.tests,
    };
    let renames = renamed(old_tests, &now.tests);
    let renamed_from: HashSet<(&str, &str)> = renames
        .values()
        .map(|t| (t.file.as_str(), t.id.as_str()))
        .collect();
    // A file that doesn't compile is one problem, not one per test.
    for t in lock
        .tests
        .iter()
        .filter(|t| !broken.contains(&t.file.as_str()))
    {
        match spec.get(&(t.file.as_str(), t.id.as_str())) {
            // Said with the test it was renamed to, below.
            None if renamed_from.contains(&(t.file.as_str(), t.id.as_str())) => {}
            None => {
                report.test_drift.push(TestDrift {
                    line: report.drift.len(),
                    id: t.id.clone(),
                    change: TestChange::Removed,
                });
                report.drift.push(format!(
                    "test `{}` was removed from {}",
                    t.id,
                    shown(&t.file)
                ));
                report.drift_about.push(changed(&t.file, &t.id));
            }
            Some(&i) if now.tests[i].hash != t.hash => {
                let c = &current[i].1;
                // Only a lock with `own` hashes can tell; an older one is
                // never guessed at.
                let own_same = t.own.is_some() && t.own == now.tests[i].own;
                let (change, line) = if own_same {
                    (
                        TestChange::Target(c.target.clone()),
                        format!("test `{}`: {TARGET_ONLY_IT}", t.id),
                    )
                } else {
                    (
                        TestChange::Changed,
                        format!("test `{}` changed since it was locked", t.id),
                    )
                };
                report.test_drift.push(TestDrift {
                    line: report.drift.len(),
                    id: t.id.clone(),
                    change,
                });
                report.drift.push(line);
                report.drift_about.push(changed(&t.file, &t.id));
                let at = written
                    .get(&(t.file.clone(), t.id.clone()))
                    .cloned()
                    .unwrap_or_default();
                report.values.extend(value_changes(
                    &t.id,
                    &t.checks,
                    &c.checks,
                    &shown(&t.file),
                    &at,
                ));
            }
            // The definition is as locked, and it holds the checked values,
            // so the lock's copy of them must say the same. Nothing hashes
            // that copy: one that differs was edited by hand.
            Some(&i) if current[i].1.checks != t.checks => {
                report.drift.push(format!(
                    "test `{}`: its checked values in the lock don't match the spec; \
                     the lock was edited by hand: relock",
                    t.id
                ));
                report
                    .drift_about
                    .push(vec![Thing::Test(t.file.clone(), t.id.clone())]);
            }
            Some(_) => {}
        }
    }
    for (i, (file, c)) in current.iter().enumerate() {
        if let Some(p) = renames.get(&i) {
            report.test_drift.push(TestDrift {
                line: report.drift.len(),
                id: c.id.clone(),
                change: TestChange::Renamed,
            });
            report.drift.push(format!(
                "test `{}` in {} was renamed `{}` (same target and steps)",
                p.id,
                shown(file),
                c.id
            ));
            let mut about = changed(file, &p.id);
            about.extend(changed(file, &c.id));
            report.drift_about.push(about);
            let at = written
                .get(&(file.clone(), c.id.clone()))
                .cloned()
                .unwrap_or_default();
            report.values.extend(value_changes(
                &format!("{} -> {}", p.id, c.id),
                &p.checks,
                &c.checks,
                &shown(file),
                &at,
            ));
        } else if !locked.contains(&(file.as_str(), c.id.as_str())) {
            report.test_drift.push(TestDrift {
                line: report.drift.len(),
                id: c.id.clone(),
                change: TestChange::Added,
            });
            report
                .drift
                .push(format!("test `{}` in {} isn't locked", c.id, shown(file)));
            report.drift_about.push(changed(file, &c.id));
        }
    }
    // Only the description changed (an untested element, a kept comment):
    // say so, so it isn't mistaken for a loosened test.
    for (i, file) in spec_changed {
        let tests = tests_changed.get(file).cloned().unwrap_or_default();
        if tests.is_empty() {
            report.drift[i].push_str(", but none of its tests did: review the change and relock");
        }
        report.drift_about[i] = spec_change(lock, &now, file, tests);
    }

    // 2. Did every locked test run and pass? The values a test must report
    // are the spec's, never the lock's copy (step 1 says when they differ);
    // only a test the spec no longer has, or whose file doesn't compile,
    // keeps the lock's, and step 1 has already failed it.
    let tests: Vec<LockedTest> = lock
        .tests
        .iter()
        .map(|t| match spec.get(&(t.file.as_str(), t.id.as_str())) {
            Some(&i) => LockedTest {
                checks: current[i].1.checks.clone(),
                ..t.clone()
            },
            None => t.clone(),
        })
        .collect();
    // What a pass of each proves, by the spec where it still has the test.
    for t in &lock.tests {
        let n = &mut report.enforced;
        match spec
            .get(&(t.file.as_str(), t.id.as_str()))
            .map(|&i| &current[i].1)
        {
            Some(c) if !c.checks.is_empty() => n.checked += 1,
            Some(c) if c.group.is_some() => n.examples += 1,
            None if !t.checks.is_empty() => n.checked += 1,
            _ => n.asserted += 1,
        }
    }
    (report.results, report.unknown) = outcomes_of(tests, cases);
    report.now = now;
    report
}

/// `tests` with the skeleton (and target) each lacks taken from the test
/// of `then` with its file, ID and hash: the same test, compiled anew.
fn with_skeletons(tests: &[LockedTest], then: &[LockedTest]) -> Vec<LockedTest> {
    let by_key: HashMap<(&str, &str), &LockedTest> = then
        .iter()
        .map(|t| ((t.file.as_str(), t.id.as_str()), t))
        .collect();
    tests
        .iter()
        .map(|t| {
            let mut t = t.clone();
            if let Some(c) = by_key.get(&(t.file.as_str(), t.id.as_str()))
                && c.hash == t.hash
            {
                if t.skeleton.is_none() {
                    t.skeleton = c.skeleton.clone();
                }
                if t.target.is_none() {
                    t.target = c.target.clone();
                }
            }
            t
        })
        .collect()
}

/// Everything `lock` records of `file`: its definitions, tests and rest.
fn everything_in(lock: &Lock, file: &str) -> About {
    let defs = lock
        .defs
        .iter()
        .filter(|d| d.file == file)
        .map(|d| Thing::Def(d.file.clone(), d.name.clone()));
    let tests = lock
        .tests
        .iter()
        .filter(|t| t.file == file)
        .map(|t| Thing::Test(t.file.clone(), t.id.clone()));
    defs.chain(tests)
        .chain([Thing::Rest(file.to_string())])
        .collect()
}

/// What a change to `file`'s spec is about, `tests` being its tests that
/// drifted: the definitions whose hash changed between `lock` and `now`
/// (every one of the file's when `lock` records none), those tests, and
/// its rest when that changed, or when nothing else explains the change.
fn spec_change(lock: &Lock, now: &Lock, file: &str, tests: Vec<Thing>) -> About {
    let mut about = Vec::new();
    let then: Vec<&LockedDef> = lock.defs.iter().filter(|d| d.file == file).collect();
    let nows: Vec<&LockedDef> = now.defs.iter().filter(|d| d.file == file).collect();
    for d in &nows {
        let same = then.iter().any(|t| t.name == d.name && t.hash == d.hash);
        if lock.defs.is_empty() || !same {
            about.push(Thing::Def(file.to_string(), d.name.clone()));
        }
    }
    for t in then {
        if !nows.iter().any(|d| d.name == t.name) {
            about.push(Thing::Def(file.to_string(), t.name.clone()));
        }
    }
    about.extend(tests);
    let rest = |l: &Lock| {
        l.files
            .iter()
            .find(|f| f.path == file)
            .and_then(|f| f.rest.clone())
    };
    let rest_changed = matches!((rest(lock), rest(now)), (Some(a), Some(b)) if a != b);
    if rest_changed || about.is_empty() {
        about.push(Thing::Rest(file.to_string()));
    }
    about
}

/// Each locked test's outcome in the reported `cases`, and the IDs reported
/// that match no locked test. A case matches a locked test only when its ID
/// is exactly the same. Linear: the IDs are indexed once. Checked values
/// compare as Stoic values (see [`crate::values::mismatch`]).
pub fn outcomes(tests: &[LockedTest], cases: &[Case]) -> (Vec<(LockedTest, Outcome)>, Vec<String>) {
    outcomes_of(tests.to_vec(), cases)
}

/// [`outcomes`], keeping `tests` rather than copying them.
fn outcomes_of(
    tests: Vec<LockedTest>,
    cases: &[Case],
) -> (Vec<(LockedTest, Outcome)>, Vec<String>) {
    let (outcomes, unknown) = judged(&tests, cases);
    (tests.into_iter().zip(outcomes).collect(), unknown)
}

/// Each of `tests`' outcome, in order, and the names no test has.
fn judged(tests: &[LockedTest], cases: &[Case]) -> (Vec<Outcome>, Vec<String>) {
    let mut by_id: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, t) in tests.iter().enumerate() {
        by_id.entry(t.id.as_str()).or_default().push(i);
    }
    let mut matched: Vec<Vec<&Case>> = vec![Vec::new(); tests.len()];
    let mut unknown = Vec::new();
    for c in cases {
        match by_id.get(c.name.as_str()) {
            Some(hits) => hits.iter().for_each(|&i| matched[i].push(c)),
            None => unknown.push(c.name.clone()),
        }
    }
    // The labels each target's tests check: a test may report any of them
    // (every value its code returned) without being told it checks none.
    let mut labels: HashMap<&str, Vec<&Option<String>>> = HashMap::new();
    for t in tests {
        if let Some(target) = t.target.as_deref() {
            labels
                .entry(target)
                .or_default()
                .extend(t.checks.iter().map(|c| &c.label));
        }
    }
    let mut results = Vec::with_capacity(tests.len());
    for (t, matching) in tests.iter().zip(matched) {
        // A repeated ID: dispute > fail > skip > pass (see `results::worst`).
        let outcome = match crate::results::worst(matching.iter().map(|c| &c.status)) {
            None => Outcome::Missing,
            Some(Status::Failed(msg)) => Outcome::Failed(msg.clone()),
            Some(Status::Skipped(msg)) => Outcome::Skipped(msg.clone()),
            Some(Status::Disputed(msg)) => Outcome::Disputed(msg.clone()),
            Some(Status::Passed) => {
                let known = t
                    .target
                    .as_deref()
                    .and_then(|target| labels.get(target))
                    .map_or(&[][..], Vec::as_slice);
                let wrong = compare(t, &matching, known);
                if wrong.is_empty() {
                    Outcome::Passed(matching.len())
                } else {
                    Outcome::Wrong(wrong)
                }
            }
        };
        results.push(outcome);
    }
    (results, unknown)
}

/// What's wrong with the values a passing test reported, one line each (see
/// [`Outcome::Wrong`]); empty when every checked value was reported and
/// equals the locked one as a Stoic value, or as normalised text when
/// either isn't one (see [`crate::values::mismatch`]), and no other value
/// was reported but one under a label in `known`: the labels the other
/// tests of its target check, which a test reporting every value its code
/// returned reports too, and which nothing compares. A value reported more
/// than once must equal it every time.
fn compare(t: &LockedTest, cases: &[&Case], known: &[&Option<String>]) -> Vec<String> {
    let mut wrong: Vec<String> = Vec::new();
    let mut say = |line: String| {
        if !wrong.contains(&line) {
            wrong.push(line);
        }
    };
    let observed: Vec<&crate::results::Observed> =
        cases.iter().filter_map(|c| c.observed.as_ref()).collect();
    for check in &t.checks {
        let name = check.name(&t.id);
        let expected = crate::values::shown(&check.value);
        let mut values = observed
            .iter()
            .filter(|o| o.label == check.label)
            .peekable();
        if values.peek().is_none() {
            say(format!(
                "{name}: expected {expected}, observed nothing (report it: pass {name} = <observed>)"
            ));
        }
        for o in values {
            if let Some(why) = crate::values::mismatch(&check.value, &o.value) {
                say(format!("{name}: {why}"));
            }
        }
    }
    let checks = match t.checks.as_slice() {
        [] => "none".to_string(),
        [one] if one.label.is_none() => {
            format!("one value, reported as pass {} = <observed>", t.id)
        }
        all => format!(
            ": {}",
            all.iter()
                .map(|c| c.label.as_deref().unwrap_or("(unlabelled)"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    for o in observed {
        if !t.checks.iter().any(|c| c.label == o.label) && !known.contains(&&o.label) {
            let name = match &o.label {
                Some(l) => format!("{} {l}", t.id),
                None => t.id.clone(),
            };
            let sep = if checks.starts_with(':') { "" } else { " " };
            say(format!(
                "{name}: not a value this test checks (it checks{sep}{checks})"
            ));
        }
    }
    wrong
}

/// `value` on one line, for a message: each run of whitespace (line breaks
/// included) as one space, trimmed.
fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `.stoic` files in the folders of locked files (not their subfolders) that
/// the lock doesn't list: their tests aren't enforced, which is easy to miss
/// after adding a spec and forgetting to relock. Paths are relative to
/// `lock_dir`, as in the lock, sorted. A warning, not drift: a folder may
/// hold specs on purpose left out.
pub fn unlocked_neighbours(lock: &Lock, lock_dir: &Path) -> Vec<String> {
    let locked: Vec<PathBuf> = lock
        .files
        .iter()
        .map(|f| absolute(&lock_dir.join(&f.path)))
        .collect();
    let mut dirs: Vec<PathBuf> = locked
        .iter()
        .filter_map(|p| p.parent().map(Path::to_path_buf))
        .collect();
    dirs.sort();
    dirs.dedup();
    let mut out = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "stoic")
                && e.file_type().is_ok_and(|t| !t.is_dir())
                && !locked.contains(&absolute(&p))
            {
                out.push(relative(&p, lock_dir).unwrap_or_else(|_| p.display().to_string()));
            }
        }
    }
    out.sort();
    out
}

// ---------------------------------------------------------------- git

/// The text of the lock at `lock_path` as committed in `git_ref` (`HEAD`,
/// `origin/main`, a SHA…): the trusted lock for `stoic verify --against`, which
/// an agent can't rewrite by relocking in its working copy. `lock_path` need
/// not exist on disk, but its folder must be inside a git repository. `Err`
/// says which of git, the repository, the ref or the file is missing.
pub fn lock_at_ref(lock_path: &Path, git_ref: &str) -> Result<String, String> {
    let (root, rel) = in_repo(lock_path)?;
    shown_at(&root, git_ref, &rel)?
        .map_err(|_| format!("{rel} isn't committed in `{git_ref}` (lock it and commit it first)"))
}

/// The text of the file at `path` as committed in `git_ref`, as
/// [`lock_at_ref`] reads a lock: `Ok(None)` when the ref has no such file.
pub fn file_at_ref(path: &Path, git_ref: &str) -> Result<Option<String>, String> {
    let (root, rel) = in_repo(path)?;
    Ok(shown_at(&root, git_ref, &rel)?.ok())
}

/// `git show REF:REL` in the repository at `root`, once [`checked_ref`]
/// says `git_ref` names a commit (its error otherwise). Both are asked at
/// once, after the ref is checked for what git would take as an option.
fn shown_at(root: &Path, git_ref: &str, rel: &str) -> Result<Result<String, String>, String> {
    let commit = ref_arg(git_ref)?;
    let shown = format!("{git_ref}:{rel}");
    let [named, show] = git_all(
        root,
        [
            &["rev-parse", "--verify", "--quiet", commit.as_str()][..],
            &["show", shown.as_str()],
        ],
    )
    .try_into()
    .expect("two answers");
    named.map_err(|_| missing_ref(root, git_ref))?;
    Ok(show)
}

/// The git repository holding the file at `path` (which need not exist,
/// but its folder must), canonical, and the file's path in it, with `/`.
fn in_repo(path: &Path) -> Result<(PathBuf, String), String> {
    let name = path
        .file_name()
        .ok_or_else(|| format!("{} isn't a file path", path.display()))?;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir = canonical(dir).map_err(|e| format!("reading {}: {e}", dir.display()))?;

    let root = git(&dir, &["rev-parse", "--show-toplevel"]).map_err(|e| {
        if e.starts_with(NO_GIT) {
            e
        } else {
            format!("{} isn't in a git repository", dir.display())
        }
    })?;
    let root = canonical(Path::new(root.trim())).map_err(|e| format!("reading {root}: {e}"))?;
    let rel = dir
        .strip_prefix(&root)
        .map_err(|_| format!("{} is outside {}", dir.display(), root.display()))?
        .join(name);
    // Git paths use `/` on every platform.
    let rel: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    Ok((root, rel.join("/")))
}

/// `Ok` when `git_ref` names a commit of the repository at `root`, or the
/// error saying how to get it.
fn checked_ref(root: &Path, git_ref: &str) -> Result<(), String> {
    git(
        root,
        &["rev-parse", "--verify", "--quiet", &ref_arg(git_ref)?],
    )
    .map(|_| ())
    .map_err(|_| missing_ref(root, git_ref))
}

/// `REF^{commit}`, what asks git for the commit `git_ref` names; an error
/// for a ref git would read as an option, or no ref at all.
pub(crate) fn ref_arg(git_ref: &str) -> Result<String, String> {
    if git_ref.is_empty() || git_ref.starts_with('-') {
        return Err(format!("`{git_ref}` isn't a git ref"));
    }
    Ok(format!("{git_ref}^{{commit}}"))
}

/// Reads files as a git ref has them (`git show REF:PATH`), in memory:
/// the specs a lock committed there was written from, compiled without a
/// checkout (see [`tests_at`]). A file outside the repository, or one the
/// ref doesn't have, can't be read.
pub struct RefLoader {
    root: PathBuf,
    git_ref: String,
}

impl RefLoader {
    /// A loader of `git_ref` in the repository holding the lock at
    /// `lock_path`.
    pub fn new(lock_path: &Path, git_ref: &str) -> Result<RefLoader, String> {
        let (root, _) = in_repo(lock_path)?;
        checked_ref(&root, git_ref)?;
        Ok(RefLoader {
            root,
            git_ref: git_ref.to_string(),
        })
    }

    /// `path` from the repository's root, with `/`: the deepest folder of
    /// it that exists, made canonical (as the root is, so on Windows without
    /// the `\\?\` prefix the root lacks), then the rest.
    fn rel(&self, path: &Path) -> Option<String> {
        let abs = std::path::absolute(path).ok()?;
        let abs = crate::resolve::normalize(&abs);
        let mut base = abs.as_path();
        let mut rest: Vec<&std::ffi::OsStr> = Vec::new();
        let found = loop {
            if let Ok(c) = canonical(base) {
                break c;
            }
            rest.push(base.file_name()?);
            base = base.parent()?;
        };
        let mut full = found;
        full.extend(rest.iter().rev());
        let rel = full.strip_prefix(&self.root).ok()?;
        let parts: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        Some(parts.join("/"))
    }
}

impl Loader for RefLoader {
    fn load(&self, path: &Path) -> Option<String> {
        let rel = self.rel(path)?;
        git(&self.root, &["show", &format!("{}:{rel}", self.git_ref)]).ok()
    }
}

/// The tests of the files `lock` lists, in `lock_dir`, as `loader` has
/// them, each as a lock records it: what [`verify`] reads the skeletons a
/// lock written before them lacks from (with a [`RefLoader`], the specs
/// the lock was committed with). A file that doesn't compile has none.
pub fn tests_at(lock: &Lock, lock_dir: &Path, loader: &dyn Loader) -> Vec<LockedTest> {
    let session = Session::new(loader);
    let mut out = Vec::new();
    for f in &lock.files {
        if let Ok(snap) = snapshot_in(&lock_dir.join(&f.path), &session) {
            out.extend(entries(&f.path, &snap).2);
        }
    }
    out
}

/// Whether `dir` is inside a git work tree, so `--against REF` can read a
/// committed lock there. `false` too when git can't run.
pub fn in_git_work_tree(dir: &Path) -> bool {
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    git(dir, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|s| s.trim() == "true")
}

/// For each of `dirs`, [`in_git_work_tree`] and [`ref_exists`] of
/// `git_ref`, all asked of git at once.
pub fn work_trees_with_ref(dirs: &[PathBuf], git_ref: &str) -> Vec<(bool, bool)> {
    dirs.iter()
        .map(|d| {
            let (in_git, has) = work_tree_with_refs(d, &[git_ref]);
            (in_git, has[0])
        })
        .collect()
}

/// [`in_git_work_tree`] of `dir`, and [`ref_exists`] of each of `refs`
/// there, all asked of git at once.
pub fn work_tree_with_refs(dir: &Path, refs: &[&str]) -> (bool, Vec<bool>) {
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    // A ref git would take as an option is never asked about.
    let commits: Vec<Option<String>> = refs
        .iter()
        .map(|r| (!r.starts_with('-')).then(|| format!("{r}^{{commit}}")))
        .collect();
    let named: Vec<[&str; 4]> = commits
        .iter()
        .flatten()
        .map(|c| ["rev-parse", "--verify", "--quiet", c.as_str()])
        .collect();
    let inside: &[&str] = &["rev-parse", "--is-inside-work-tree"];
    let calls = std::iter::once(inside).chain(named.iter().map(|n| &n[..]));
    let mut said = git_all(dir, calls).into_iter();
    let in_git = said
        .next()
        .is_some_and(|s| s.is_ok_and(|s| s.trim() == "true"));
    let has = commits
        .iter()
        .map(|c| c.is_some() && said.next().is_some_and(|s| s.is_ok()))
        .collect();
    (in_git, has)
}

/// Whether `git_ref` names a commit in the repository holding `dir`. `false`
/// too outside git, or when git can't run.
pub fn ref_exists(dir: &Path, git_ref: &str) -> bool {
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    !git_ref.starts_with('-')
        && git(
            dir,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{git_ref}^{{commit}}"),
            ],
        )
        .is_ok()
}

/// With `--against`, a working-copy lock that differs from the trusted one is
/// itself drift: someone relocked, and that needs a person's review. Locks
/// compare by content, so formatting alone doesn't count, and neither do
/// `own` hashes the trusted lock doesn't have yet (one written before them,
/// relocked unchanged by a newer stoic): they only explain drift, never
/// loosen a test. Nor do roots a trusted lock without any lacks: they only
/// make verify stricter, and verify uses the trusted lock's anyway. `None`
/// when they match.
pub fn relock_drift(lock_path: &Path, git_ref: &str, trusted: &Lock) -> Option<String> {
    let working = std::fs::read_to_string(lock_path).ok();
    let same = working
        .as_deref()
        .and_then(|s| serde_json::from_str::<Lock>(s).ok())
        .is_some_and(|mut w| {
            if trusted.roots.is_empty() {
                w.roots.clear();
            }
            // Nor do the fields segments read (definitions, targets, reads,
            // rests): they only say whose a change is.
            if trusted.defs.is_empty() {
                w.defs.clear();
            }
            if w.files.len() == trusted.files.len() {
                for (w, t) in w.files.iter_mut().zip(&trusted.files) {
                    if t.rest.is_none() {
                        w.rest = None;
                    }
                }
            }
            if w.tests.len() == trusted.tests.len() {
                for (w, t) in w.tests.iter_mut().zip(&trusted.tests) {
                    if t.own.is_none() {
                        w.own = None;
                    }
                    if t.skeleton.is_none() {
                        w.skeleton = None;
                    }
                    if t.target.is_none() {
                        w.target = None;
                    }
                    if t.reads.is_empty() {
                        w.reads.clear();
                    }
                }
            }
            w == *trusted
        });
    (!same).then(|| {
        format!(
            "{} differs from {git_ref}: relocking needs review",
            lock_path.display()
        )
    })
}

/// The error for a ref git can't resolve, with how to get it: CI checkouts
/// are often shallow, single-branch clones that lack the base branch.
fn missing_ref(root: &Path, git_ref: &str) -> String {
    let shallow =
        git(root, &["rev-parse", "--is-shallow-repository"]).is_ok_and(|s| s.trim() == "true");
    let fetch = match git_ref.split_once('/') {
        Some((remote, branch))
            if !branch.is_empty()
                && git(root, &["remote"]).is_ok_and(|r| r.lines().any(|l| l == remote)) =>
        {
            format!("git fetch {remote} {branch}")
        }
        _ => "git fetch".to_string(),
    };
    format!(
        "git ref `{git_ref}` doesn't exist{} (fetch it with `{fetch}`; in GitHub Actions, check \
         out with `fetch-depth: 0`)",
        if shallow {
            " in this shallow clone"
        } else {
            ""
        }
    )
}

const NO_GIT: &str = "can't run git";

/// Run git in `dir`; `Ok` is stdout, `Err` the trimmed stderr.
pub(crate) fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let git = |git: &std::ffi::OsStr| {
        let mut c = std::process::Command::new(git);
        c.arg("-C").arg(dir).args(args);
        c
    };
    let out = crate::program::run("git", git, std::process::Command::output)
        .map_err(|e| format!("{NO_GIT}: {e}"))?;
    said(out)
}

/// What a git run said: `Ok` is stdout, `Err` the trimmed stderr.
fn said(out: std::process::Output) -> Result<String, String> {
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// [`git`] in `dir` with each of `calls`, all running at once: each is
/// started (as [`git`] starts it, `output()`'s way) before any is waited
/// for. Their results, in order. Only for runs that don't write.
fn git_all<'a>(
    dir: &Path,
    calls: impl IntoIterator<Item = &'a [&'a str]>,
) -> Vec<Result<String, String>> {
    use std::process::Stdio;
    let started: Vec<_> = calls
        .into_iter()
        .map(|args| {
            let git = |git: &std::ffi::OsStr| {
                let mut c = std::process::Command::new(git);
                c.arg("-C")
                    .arg(dir)
                    .args(args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                c
            };
            crate::program::run("git", git, std::process::Command::spawn)
        })
        .collect();
    // Each wait drains only its own run's pipes; one that fills a pipe
    // meanwhile just waits for its turn.
    started
        .into_iter()
        .map(
            |c| match c.and_then(std::process::Child::wait_with_output) {
                Ok(out) => said(out),
                Err(e) => Err(format!("{NO_GIT}: {e}")),
            },
        )
        .collect()
}

// ---------------------------------------------------------------- watch

/// What `stoic verify --watch` remembers about a file to notice it changed:
/// its modification time, size and content hash, or `None` while it doesn't
/// exist. The hash catches a same-size rewrite within one timestamp tick,
/// which mtime and size alone miss. Specs, locks and reports are small, so
/// hashing them twice a second is cheap.
pub type Stamp = Option<(std::time::SystemTime, u64, String)>;

/// The current stamp of each of `paths`, in order.
pub fn stamps(paths: &[PathBuf]) -> Vec<Stamp> {
    paths
        .iter()
        .map(|p| {
            let m = std::fs::metadata(p).ok()?;
            // Unreadable (a folder, no permission): mtime and size still count.
            let hash = std::fs::read(p).map(|b| sha256_hex(&b)).unwrap_or_default();
            Some((m.modified().ok()?, m.len(), hash))
        })
        .collect()
}

/// Whether any of `paths` was created, deleted, modified, resized or rewritten since
/// `before` was taken (with [`stamps`] over the same paths). One poll, no
/// waiting: the caller loops.
pub fn changed_since(paths: &[PathBuf], before: &[Stamp]) -> bool {
    stamps(paths) != before
}

// ---------------------------------------------------------------- results

pub use crate::results::{Case, ResultsError, Status, parse as parse_results};

// ---------------------------------------------------------------- SHA-256

/// SHA-256's round constants.
const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// SHA-256 (FIPS 180-4), hex-encoded.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    // Whole blocks are hashed where they are; only the last one or two,
    // padded, are copied (hashing a definition used to copy all of it).
    let whole = data.len() - data.len() % 64;
    sha256_blocks(&mut h, &data[..whole]);
    let rest = &data[whole..];
    let mut tail = [0u8; 128];
    tail[..rest.len()].copy_from_slice(rest);
    tail[rest.len()] = 0x80;
    let end = if rest.len() < 56 { 64 } else { 128 };
    let bit_len = (data.len() as u64).wrapping_mul(8);
    tail[end - 8..end].copy_from_slice(&bit_len.to_be_bytes());
    sha256_blocks(&mut h, &tail[..end]);

    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in h.iter().flat_map(|x| x.to_be_bytes()) {
        out.push(HEX[usize::from(byte >> 4)] as char);
        out.push(HEX[usize::from(byte & 0xf)] as char);
    }
    out
}

/// Whole 64-byte blocks of SHA-256 into the state `h`: with the CPU's
/// SHA-256 instructions where it has them (every 64-bit Arm Mac does),
/// else [`sha256_block`] by block. The two compute the same thing (the
/// tests check one against the other).
fn sha256_blocks(h: &mut [u32; 8], blocks: &[u8]) {
    debug_assert_eq!(blocks.len() % 64, 0);
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("sha2") {
        // SAFETY: the CPU has the instructions `sha256_blocks_arm` enables.
        unsafe { sha256_blocks_arm(h, blocks) };
        return;
    }
    for block in blocks.as_chunks::<64>().0 {
        sha256_block(h, &SHA256_K, block);
    }
}

/// [`sha256_blocks`] with the Armv8 SHA-256 instructions: four rounds per
/// instruction pair, and the message schedule four words at a time.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "sha2")]
unsafe fn sha256_blocks_arm(h: &mut [u32; 8], blocks: &[u8]) {
    use std::arch::aarch64::*;
    let k = &SHA256_K;
    // SAFETY (for the loads and stores): every pointer is to 16 bytes
    // within `h`, `k` or a 64-byte block.
    unsafe {
        let mut abcd = vld1q_u32(h.as_ptr());
        let mut efgh = vld1q_u32(h.as_ptr().add(4));
        for block in blocks.as_chunks::<64>().0 {
            let (abcd_was, efgh_was) = (abcd, efgh);
            let p = block.as_ptr();
            let mut w0 = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(p)));
            let mut w1 = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(p.add(16))));
            let mut w2 = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(p.add(32))));
            let mut w3 = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(p.add(48))));
            // Four rounds with the schedule words `w` and constants from `t`.
            let mut rounds = |w: uint32x4_t, t: usize| {
                let wk = vaddq_u32(w, vld1q_u32(k.as_ptr().add(t)));
                let was = abcd;
                abcd = vsha256hq_u32(was, efgh, wk);
                efgh = vsha256h2q_u32(efgh, was, wk);
            };
            rounds(w0, 0);
            rounds(w1, 4);
            rounds(w2, 8);
            rounds(w3, 12);
            for t in (16..64).step_by(16) {
                w0 = vsha256su1q_u32(vsha256su0q_u32(w0, w1), w2, w3);
                rounds(w0, t);
                w1 = vsha256su1q_u32(vsha256su0q_u32(w1, w2), w3, w0);
                rounds(w1, t + 4);
                w2 = vsha256su1q_u32(vsha256su0q_u32(w2, w3), w0, w1);
                rounds(w2, t + 8);
                w3 = vsha256su1q_u32(vsha256su0q_u32(w3, w0), w1, w2);
                rounds(w3, t + 12);
            }
            abcd = vaddq_u32(abcd, abcd_was);
            efgh = vaddq_u32(efgh, efgh_was);
        }
        vst1q_u32(h.as_mut_ptr(), abcd);
        vst1q_u32(h.as_mut_ptr().add(4), efgh);
    }
}

/// One 64-byte block of SHA-256 into the state `h`.
#[inline(always)]
fn sha256_block(h: &mut [u32; 8], k: &[u32; 64], chunk: &[u8]) {
    let mut w = [0u32; 64];
    for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
        w[i] = u32::from_be_bytes(*word);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ (!e & g);
        let t1 = hh
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(k[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        hh = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
        *x = x.wrapping_add(y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::MapLoader;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sha256_hex(
                b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmno\
                  ijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"
            ),
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
        );
        assert_eq!(
            sha256_hex(&[b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    /// Every length around the padding's edges (55, 56, 63, 64, 119, 120…)
    /// hashes as padding the whole message first, as hashes always were.
    #[test]
    fn sha256_pads_every_length_alike() {
        fn padded_whole(data: &[u8]) -> String {
            let mut msg = data.to_vec();
            msg.push(0x80);
            while msg.len() % 64 != 56 {
                msg.push(0);
            }
            msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
            // The blocks, hashed one after another from the initial state,
            // without sha256_hex's own padding: what's left is the state.
            let mut h: [u32; 8] = [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ];
            for block in msg.chunks(64) {
                sha256_block(&mut h, &SHA256_K, block);
            }
            h.iter().map(|x| format!("{x:08x}")).collect()
        }
        let data: Vec<u8> = (0..300u32).map(|i| (i * 7 + 3) as u8).collect();
        for n in 0..=data.len() {
            assert_eq!(
                sha256_hex(&data[..n]),
                padded_whole(&data[..n]),
                "length {n}"
            );
        }
    }

    /// A fresh, empty folder under the system temp dir, unique to this test.
    /// `f`'s answer once it has one. A child process another test thread
    /// forks shares this process's open files until it execs, and with them
    /// a guard file's lock, so a guard just released can look held for a
    /// moment. (The stoic binary spawns nothing while it holds one.)
    fn soon<T>(mut f: impl FnMut() -> Option<T>) -> T {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let Some(t) = f() {
                return t;
            }
            assert!(std::time::Instant::now() < deadline, "still held");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The error of `acquire`, once it's not that the guard is held: see
    /// [`soon`].
    fn refusal(mut acquire: impl FnMut() -> Result<Guard, String>) -> String {
        soon(|| {
            acquire()
                .err()
                .filter(|e| !e.starts_with("another stoic lock is running"))
        })
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("stoic-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "<page />\n").unwrap();
    }

    #[test]
    fn lock_files_are_replaced_atomically() {
        let dir = scratch("atomic");
        let path = dir.join("stoic.lock");
        write_atomic(&path, "first\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first\n");
        write_atomic(&path, "second\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second\n");
        // Nothing but the lock is left behind.
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["stoic.lock"]);
        // A folder that doesn't exist fails cleanly.
        assert!(write_atomic(&dir.join("missing/stoic.lock"), "x").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn own_hashes_round_trip_and_old_locks_still_read() {
        let (_, lock) = setup(SPEC);
        let json = serde_json::to_string_pretty(&lock).unwrap();
        assert_eq!(serde_json::from_str::<Lock>(&json).unwrap(), lock);
        // Written after `hash`, as the hash of the definition up to `rules:`.
        let t1 = lock.tests.iter().find(|t| t.id == "t1").unwrap();
        assert!(
            json.contains(&format!(
                "\"hash\": \"{}\",\n      \"own\": \"{}\",\n      \"skeleton\": \"{}\",\n      \"summary\"",
                t1.hash,
                t1.own.as_ref().unwrap(),
                t1.skeleton.as_ref().unwrap()
            )),
            "{json}"
        );
        assert_ne!(t1.own.as_ref(), Some(&t1.hash));
        // A lock from before them reads as having none, and writes none.
        let old = r#"{"version": 1, "files": [], "tests": [
            {"id": "t1", "file": "a.stoic", "hash": "ab", "summary": "s"}]}"#;
        let old: Lock = serde_json::from_str(old).unwrap();
        assert_eq!(old.tests[0].own, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("own"));
    }

    #[test]
    fn diff_matches_tests_by_file_and_id() {
        let t = |id: &str, file: &str, hash: &str| LockedTest {
            id: id.into(),
            file: file.into(),
            hash: hash.into(),
            own: None,
            summary: String::new(),
            checks: Vec::new(),
            ..Default::default()
        };
        let lock = |tests: Vec<LockedTest>| Lock {
            version: 1,
            tests,
            ..Lock::default()
        };
        let old = lock(vec![
            t("same", "a.stoic", "1"),
            t("loosened", "a.stoic", "1"),
            t("dropped", "a.stoic", "1"),
            t("moved", "a.stoic", "1"),
        ]);
        let new = lock(vec![
            t("moved", "b.stoic", "1"),
            t("same", "a.stoic", "1"),
            t("loosened", "a.stoic", "2"),
            t("new", "a.stoic", "1"),
        ]);
        let got: Vec<(char, &str, &str)> = diff(&old, &new)
            .into_iter()
            .map(|c| match c {
                Change::Added(t) => ('+', t.id.as_str(), t.file.as_str()),
                Change::Changed(t) => ('~', t.id.as_str(), t.file.as_str()),
                Change::Target(t) => ('≈', t.id.as_str(), t.file.as_str()),
                Change::Removed(t) => ('-', t.id.as_str(), t.file.as_str()),
                Change::Renamed(_, t) => ('>', t.id.as_str(), t.file.as_str()),
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ('+', "moved", "b.stoic"),
                ('~', "loosened", "a.stoic"),
                ('+', "new", "a.stoic"),
                ('-', "dropped", "a.stoic"),
                ('-', "moved", "a.stoic"),
            ]
        );
        assert!(diff(&new, &new).is_empty());
    }

    #[test]
    fn relock_groups_tests_changed_only_through_their_target() {
        let t = |id: &str, hash: &str, own: Option<&str>| LockedTest {
            id: id.into(),
            file: "a.stoic".into(),
            hash: hash.into(),
            own: own.map(Into::into),
            summary: format!("summary of {id}"),
            checks: Vec::new(),
            ..Default::default()
        };
        let lock = |tests: Vec<LockedTest>| Lock {
            version: 1,
            tests,
            ..Lock::default()
        };
        let old = lock(vec![
            t("a1", "1", Some("a1")),
            t("edited", "1", Some("e")),
            t("a2", "1", Some("a2")),
            t("b1", "1", Some("b1")),
            t("gone", "1", Some("g")),
            t("same", "1", Some("s")),
        ]);
        let new = lock(vec![
            t("a1", "2", Some("a1")),
            t("edited", "2", Some("e2")),
            t("a2", "2", Some("a2")),
            t("b1", "2", Some("b1")),
            t("added", "1", Some("n")),
            t("same", "1", Some("s")),
        ]);
        let targets: Vec<String> = ["f", "f", "f", "g.u", "f", "f"].map(Into::into).into();
        let changes = diff(&old, &new);
        let r = relock(&changes, &new, &targets, false);
        assert_eq!(
            r.lines,
            [
                "~ edited  summary of edited",
                &format!("~ b1  {TARGET_ONLY_IT}"),
                "+ added  summary of added",
                "- gone  summary of gone",
                &format!("~ 2 tests of `f`: {TARGET_ONLY_THEY}"),
            ]
        );
        assert_eq!(
            r.summary().as_deref(),
            Some("tests: 1 changed, 3 only through their target, 1 added, 1 removed")
        );
        // One line per test, in order.
        let r = relock(&changes, &new, &targets, true);
        assert_eq!(r.lines.len(), 6);
        assert_eq!(r.lines[0], format!("~ a1  {TARGET_ONLY_IT}"));
        assert_eq!(r.lines[2], format!("~ a2  {TARGET_ONLY_IT}"));
        // A lock without `own` hashes can't tell: changed, as ever.
        let mut older = old.clone();
        older.tests.iter_mut().for_each(|t| t.own = None);
        let r = relock(&diff(&older, &new), &new, &targets, false);
        assert_eq!(r.lines[0], "~ a1  summary of a1");
        assert_eq!(r.counts.target, 0);
        // Nothing changed: nothing to say.
        let r = relock(&diff(&new, &new), &new, &targets, false);
        assert!(r.lines.is_empty() && r.summary().is_none());
    }

    #[test]
    fn replace_reports_a_lock_that_changed_since_it_was_read() {
        let dir = scratch("replace");
        let path = dir.join("stoic.lock");
        // No lock yet, as read.
        let r = replace(&path, "one\n", None, false).unwrap();
        assert_eq!((r.previous, r.changed_meanwhile), (None, false));
        // Unchanged since read: the diff is against what was read.
        let r = replace(&path, "two\n", Some("one\n"), false).unwrap();
        assert_eq!(r.previous.as_deref(), Some("one\n"));
        assert!(!r.changed_meanwhile);
        // Another run wrote "three" after this one read "two": relocked on
        // top of it, and said so, with "three" as the lock replaced.
        write_atomic(&path, "three\n").unwrap();
        let r = replace(&path, "four\n", Some("two\n"), false).unwrap();
        assert_eq!(r.previous.as_deref(), Some("three\n"));
        assert!(r.changed_meanwhile);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "four\n");
        // A lock removed meanwhile counts as changed too.
        std::fs::remove_file(&path).unwrap();
        let r = replace(&path, "five\n", Some("four\n"), false).unwrap();
        assert_eq!((r.previous, r.changed_meanwhile), (None, true));
        // Neither the guard (on Windows, emptied) nor a temporary file is
        // left.
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| !(cfg!(windows) && n == "stoic.lock.lock"))
            .collect();
        assert_eq!(names, vec!["stoic.lock"]);
        if cfg!(windows) {
            assert_eq!(std::fs::read(Guard::path_for(&path)).unwrap(), b"");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn replace_waits_for_a_guard_held_briefly() {
        let dir = scratch("replace-wait");
        let path = dir.join("stoic.lock");
        let held = Guard::acquire(&path).unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(held);
        });
        let started = std::time::Instant::now();
        let r = replace(&path, "new\n", None, false).unwrap();
        assert!(started.elapsed() >= std::time::Duration::from_millis(100));
        assert!(!r.changed_meanwhile);
        release.join().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        // Without a wait, the same collision is refused at once.
        let _held = soon(|| Guard::acquire(&path).ok());
        let err = Guard::acquire_waiting(&path, false, std::time::Duration::ZERO).unwrap_err();
        assert!(err.starts_with("another stoic lock is running"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn atomic_writes_flush_their_folder() {
        let dir = scratch("sync-dir");
        sync_dir(&dir).unwrap();
        write_atomic(&dir.join("x.lock"), "one\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("x.lock")).unwrap(),
            "one\n"
        );
        // A real failure is an error (Windows doesn't flush folders).
        if cfg!(unix) {
            let err = sync_dir(&dir.join("gone")).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
        }
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["x.lock"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn leftover_temp_names_carry_their_pid() {
        let l = "stoic.lock";
        assert_eq!(leftover_pid(".stoic.lock.123-0.tmp", l), Some(123));
        assert_eq!(leftover_pid(".stoic.lock.45-17.tmp", l), Some(45));
        assert_eq!(leftover_pid("stoic.lock.lock.stale-9", l), Some(9));
        for other in [
            "stoic.lock",
            "stoic.lock.lock",
            ".stoic.lock.tmp",
            ".stoic.lock.x-0.tmp",
            ".stoic.lock.1-x.tmp",
            ".other.lock.1-0.tmp",
            ".stoic.lock.lock.1-0.tmp",
            ".a.stoic.1-0.tmp",
        ] {
            assert_eq!(leftover_pid(other, l), None, "{other}");
        }
    }

    #[test]
    fn leftover_temps_are_removed_under_the_guard_whatever_their_pid() {
        let dir = scratch("leftovers");
        let lock = dir.join("stoic.lock");
        let me = std::process::id();
        let names = [
            ".stoic.lock.123-0.tmp".to_string(),
            ".stoic.lock.123-3.tmp".to_string(),
            "stoic.lock.lock.stale-123".to_string(),
            // A running pid's (this process's): no run writes one without
            // the guard, so it's a leftover too.
            format!(".stoic.lock.{me}-0.tmp"),
            // Another lock's, a spec's (from `stoic fmt`), and a stranger.
            ".other.lock.123-0.tmp".to_string(),
            ".a.stoic.123-0.tmp".to_string(),
            ".stoic.lock.abc.tmp".to_string(),
        ];
        for n in &names {
            std::fs::write(dir.join(n), "x").unwrap();
        }
        let g = Guard::acquire(&lock).unwrap();
        let removed = g.remove_leftovers();
        drop(g);
        let mut want: Vec<PathBuf> = names[..4].iter().map(|n| dir.join(n)).collect();
        want.sort();
        assert_eq!(removed, want);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != "stoic.lock.lock")
            .collect();
        left.sort();
        let mut kept = names[4..].to_vec();
        kept.sort();
        assert_eq!(left, kept);

        // Swept before compiling, when the guard is free...
        std::fs::write(dir.join(&names[0]), "x").unwrap();
        let swept = soon(|| Some(sweep(&lock, false)).filter(|s| !s.removed.is_empty()));
        assert_eq!(
            (swept.note, swept.removed),
            (None, vec![dir.join(&names[0])])
        );
        // ...but never while another run holds it: it may be writing one.
        std::fs::write(dir.join(&names[0]), "x").unwrap();
        let held = soon(|| Guard::acquire(&lock).ok());
        assert!(sweep(&lock, false).removed.is_empty());
        assert!(dir.join(&names[0]).exists());
        drop(held);
        // A lock in a folder that doesn't exist: nothing to do, and the
        // guard names the folder.
        let missing = dir.join("missing/stoic.lock");
        assert!(sweep(&missing, false).removed.is_empty());
        let err = Guard::acquire(&missing).unwrap_err();
        assert!(err.starts_with("can't create "), "{err}");
        let folder = dir.join("missing");
        assert!(
            err.ends_with(&format!("its folder {} doesn't exist", folder.display())),
            "{err}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn one_guard_per_lock_at_a_time() {
        let dir = scratch("guard");
        let lock = dir.join("stoic.lock");
        let guard_path = dir.join("stoic.lock.lock");
        assert_eq!(Guard::path_for(&lock), guard_path);

        let g = Guard::acquire(&lock).unwrap();
        assert!(guard_path.exists());
        assert_eq!(g.note, None);
        let err = Guard::acquire(&lock).unwrap_err();
        assert!(err.starts_with("another stoic lock is running"), "{err}");
        if cfg!(unix) {
            // Windows' lock covers reads too, so there the holder is unknown.
            assert!(
                err.contains(&format!("pid {}", std::process::id())),
                "{err}"
            );
        }
        assert!(err.contains(&guard_path.display().to_string()), "{err}");
        // Held: never taken, even forced.
        assert!(Guard::acquire_with(&lock, true).is_err());
        // Another lock in the same folder has its own guard.
        drop(Guard::acquire(&dir.join("other.lock")).unwrap());

        drop(g);
        assert_eq!(guard_path.exists(), cfg!(windows));
        drop(soon(|| Guard::acquire(&lock).ok()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_guard_no_run_holds_is_taken_over_whatever_it_says() {
        let dir = scratch("guard-stale");
        let lock = dir.join("stoic.lock");
        let path = Guard::path_for(&lock);
        let me = std::process::id();
        let here = this_host()
            .map(|h| format!("host {h}\n"))
            .unwrap_or_default();
        let mine = match this_host() {
            Some(h) => format!("pid {me} on {h}"),
            None => format!("pid {me}"),
        };
        // This process's own pid, running: the pid isn't what counts.
        let cases = [
            (
                format!("pid {me}\n{here}started 1.5\n"),
                Some(format!(
                    "removed a stale guard left by {mine}; no run held it"
                )),
            ),
            // An older stoic's guard.
            (
                "pid 7\n".to_string(),
                Some("removed a stale guard left by pid 7; no run held it".to_string()),
            ),
            (String::new(), None),
            (
                "\u{1b}[31mpid 7".to_string(),
                Some("removed a stale guard that doesn't say whose it is; no run held it".into()),
            ),
        ];
        for (text, note) in cases {
            std::fs::write(&path, &text).unwrap();
            let g = soon(|| Guard::acquire(&lock).ok());
            assert_eq!(g.note, note, "{text:?}");
            if cfg!(unix) {
                let Says::Run(h) = parse_guard(&std::fs::read_to_string(&path).unwrap()) else {
                    panic!("the guard doesn't say whose it is");
                };
                assert_eq!((h.pid, h.host.as_deref()), (me, this_host()));
                assert!((now_secs() - h.started.unwrap()).abs() < 60.0);
            }
            drop(g);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_guard_from_another_host_needs_force_unlock_and_age() {
        let dir = scratch("guard-host");
        let lock = dir.join("stoic.lock");
        let path = Guard::path_for(&lock);
        std::fs::write(&path, "pid 4242\nhost elsewhere.invalid\nstarted 1.000\n").unwrap();
        let err = refusal(|| Guard::acquire(&lock));
        assert!(
            err.starts_with("another stoic lock may be running on elsewhere.invalid: "),
            "{err}"
        );
        assert!(
            err.ends_with("or pass --force-unlock to remove it once it's over 10 minutes old"),
            "{err}"
        );
        // Fresh: refused, even forced.
        let err = refusal(|| Guard::acquire_with(&lock, true));
        assert!(
            err.ends_with("--force-unlock only removes it once it's over 10 minutes old"),
            "{err}"
        );
        // Old: refused without the flag, taken with it.
        let old = std::time::SystemTime::now() - FORCE_UNLOCK_AGE * 2;
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(Guard::acquire(&lock).is_err());
        let g = soon(|| Guard::acquire_with(&lock, true).ok());
        let note = g.note.clone().unwrap();
        assert!(
            note.starts_with("removed a guard left by pid 4242 on elsewhere.invalid "),
            "{note}"
        );
        assert!(note.ends_with("s ago (--force-unlock)"), "{note}");
        drop(g);
        assert_eq!(path.exists(), cfg!(windows));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_guard_released_while_locking_it_is_not_held() {
        let dir = scratch("guard-gone");
        let path = dir.join("stoic.lock.lock");
        std::fs::write(&path, "").unwrap();
        let f = std::fs::File::open(&path).unwrap();
        assert!(same_file(&f, &path));
        if cfg!(unix) {
            // Removed by its holder after this run opened it: no longer it,
            // nor once another run has created the guard anew.
            std::fs::remove_file(&path).unwrap();
            assert!(!same_file(&f, &path));
            std::fs::write(&path, "").unwrap();
            assert!(!same_file(&f, &path));
        }
        drop(f);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn without_file_locks_the_guard_is_the_file_alone_and_only_forced() {
        fn refuse(_: &std::fs::File) -> Result<(), std::fs::TryLockError> {
            Err(std::fs::TryLockError::Error(std::io::Error::from(
                std::io::ErrorKind::Unsupported,
            )))
        }
        let dir = scratch("guard-nolocks");
        let lock = dir.join("stoic.lock");
        let path = Guard::path_for(&lock);
        let now = std::time::Duration::ZERO;
        // Not forced: refused at once, naming the guard, and nothing left.
        let err = Guard::acquire_using(&lock, false, now, refuse).unwrap_err();
        assert!(
            err.starts_with(&format!("can't lock {}: ", path.display())),
            "{err}"
        );
        assert!(
            err.ends_with("pass --force-unlock to guard it with the file alone"),
            "{err}"
        );
        assert!(!path.exists());
        // Forced: the file alone, said so.
        let g = Guard::acquire_using(&lock, true, now, refuse).unwrap();
        let note = g.note.clone().unwrap();
        assert!(
            note.ends_with("so this run guards with the file alone (--force-unlock)"),
            "{note}"
        );
        // Another run can't tell whether this one still holds it, and waits.
        let started = std::time::Instant::now();
        let wait = std::time::Duration::from_millis(100);
        let err = Guard::acquire_using(&lock, true, wait, refuse).unwrap_err();
        assert!(started.elapsed() >= wait);
        assert!(
            err.starts_with("can't tell whether another stoic lock is running: "),
            "{err}"
        );
        assert!(
            err.ends_with("--force-unlock only removes it once it's over 10 minutes old"),
            "{err}"
        );
        drop(g);
        assert!(!path.exists());
        // An old one is taken over, and while another run's file replaced
        // it, the one that drops leaves that alone.
        std::fs::write(&path, "pid 7\n").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - FORCE_UNLOCK_AGE * 2)
            .unwrap();
        let g = Guard::acquire_using(&lock, true, now, refuse).unwrap();
        let note = g.note.clone().unwrap();
        assert!(note.starts_with("removed a guard left by pid 7 "), "{note}");
        std::fs::write(&path, "pid 8\n").unwrap();
        drop(g);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "pid 8\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn guard_files_parse_strictly() {
        let run = |pid, host: Option<&str>, started| {
            Says::Run(Holder {
                pid,
                host: host.map(str::to_string),
                started,
            })
        };
        assert_eq!(parse_guard(""), Says::Nothing);
        assert_eq!(parse_guard(" \n"), Says::Nothing);
        assert_eq!(parse_guard("pid 12\n"), run(12, None, None));
        assert_eq!(
            parse_guard("pid 12\nhost a-b.c\nstarted 3.250\n"),
            run(12, Some("a-b.c"), Some(3.25))
        );
        for bad in [
            "garbage",
            "pid x",
            "pid 0",
            "pid 1\npid 2",
            "host h",
            "pid 1\nhost \u{1b}[31m",
            "pid 1\nstarted nan",
            "pid 1\nstarted -1",
            "pid 1\nwho knows",
        ] {
            assert_eq!(parse_guard(bad), Says::Unreadable, "{bad:?}");
        }
    }

    #[test]
    fn folders_expand_to_sorted_specs() {
        let root = scratch("collect");
        for f in [
            "b.stoic",
            "a.stoic",
            "notes.txt",
            "sub/c.stoic",
            ".hidden/x.stoic",
            "target/x.stoic",
            "node_modules/pkg/x.stoic",
            ".git/x.stoic",
        ] {
            touch(&root.join(f));
        }
        let got = collect_stoic_files(std::slice::from_ref(&root)).unwrap();
        let rel: Vec<String> = got
            .iter()
            .map(|p| {
                p.strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(rel, vec!["a.stoic", "b.stoic", "sub/c.stoic"]);

        // Files and folders mix; a file reached twice is kept once, first.
        let got = collect_stoic_files(&[root.join("sub/c.stoic"), root.clone()]).unwrap();
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], root.join("sub/c.stoic"));

        // A file is kept as given, even one that doesn't exist yet: reading
        // it later reports the error.
        let missing = root.join("missing.stoic");
        assert_eq!(
            collect_stoic_files(std::slice::from_ref(&missing)).unwrap(),
            vec![missing]
        );

        let empty = root.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        let err = collect_stoic_files(&[empty]).unwrap_err();
        assert!(err.contains("no .stoic files"), "{err}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn locking_a_folder_keeps_paths_relative_to_the_lock() {
        let root = scratch("lockdir");
        std::fs::write(root.join("a.stoic"), SPEC).unwrap();
        std::fs::create_dir_all(root.join("forms")).unwrap();
        std::fs::write(root.join("forms/b.stoic"), "<page />\n").unwrap();
        let files = collect_stoic_files(std::slice::from_ref(&root)).unwrap();
        let lock = build(&files, &root, &crate::resolve::FsLoader).unwrap();
        let paths: Vec<&str> = lock.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["a.stoic", "forms/b.stoic"]);
        let r = verify(&lock, &root, &[], &crate::resolve::FsLoader);
        assert!(r.drift.is_empty(), "{:?}", r.drift);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn canonical_and_missing_paths_share_a_prefix() {
        // `.` exists and canonicalizes; `no/such/a.stoic` (nor its folder)
        // doesn't, so it's joined to the current folder by hand. On Windows
        // that only works if the canonical form drops its `\\?\` prefix.
        let dir = canonical(Path::new(".")).unwrap();
        assert!(!dir.to_string_lossy().starts_with(r"\\?\"), "{dir:?}");
        assert_eq!(
            relative(Path::new("no/such/a.stoic"), Path::new(".")).unwrap(),
            "no/such/a.stoic"
        );
    }

    #[test]
    fn paths_are_relative_to_the_lock_and_never_outside_it() {
        let root = scratch("outside");
        std::fs::create_dir_all(root.join("specs/forms")).unwrap();
        std::fs::create_dir_all(root.join("locks/ci")).unwrap();
        std::fs::write(root.join("specs/a.stoic"), SPEC).unwrap();
        std::fs::write(root.join("specs/forms/b.stoic"), "<page />\n").unwrap();
        let fs = &crate::resolve::FsLoader;

        // As a path, relative to any folder, given relative or absolute.
        let locks = root.join("locks");
        let a = root.join("specs/a.stoic");
        assert_eq!(relative(&a, &locks).unwrap(), "../specs/a.stoic");
        assert_eq!(
            relative(&root.join("locks/../specs/./a.stoic"), &locks).unwrap(),
            "../specs/a.stoic"
        );
        assert_eq!(
            relative(&root.join("specs/forms/b.stoic"), &root.join("locks/ci")).unwrap(),
            "../../specs/forms/b.stoic"
        );
        assert_eq!(relative(&a, &root).unwrap(), "specs/a.stoic");
        assert_eq!(relative(&a, &root.join("specs")).unwrap(), "a.stoic");

        // But a lock names only what's under its folder.
        let files = collect_stoic_files(&[root.join("specs")]).unwrap();
        match build(&files, &locks, fs) {
            Err(BuildError::Path(f, e)) => {
                assert_eq!(f, files[0]);
                assert!(e.contains("it's outside the lock's folder"), "{e}");
            }
            other => panic!("built a lock outside its folder: {other:?}"),
        }
        let lock = build(&files, &root, fs).unwrap();
        let paths: Vec<&str> = lock.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["specs/a.stoic", "specs/forms/b.stoic"]);
        assert!(lock.tests.iter().all(|t| t.file == "specs/a.stoic"));
        assert!(
            !paths
                .iter()
                .any(|p| Path::new(p).is_absolute() || p.contains('\\'))
        );
        let r = verify(&lock, &root, &[], fs);
        assert!(r.drift.is_empty(), "{:?}", r.drift);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn paths_some_platform_cant_check_out_are_named() {
        let why = |p: &str| -> Vec<String> {
            unportable(&[p])
                .into_iter()
                .map(|w| w.split(['(', ')']).nth(1).unwrap_or("").to_string())
                .collect()
        };
        for ok in [
            "a.stoic",
            "specs/a b.stoic",
            "console.stoic",
            "com0.stoic",
            "x.y/a.stoic",
            "é.stoic",
        ] {
            assert_eq!(unportable(&[ok]), Vec::<String>::new(), "{ok}");
        }
        assert_eq!(why("nul.stoic"), ["nul is a device name there"]);
        assert_eq!(why("LPT9/a.stoic"), ["LPT9 is a device name there"]);
        assert_eq!(why("specs/Com1.tar.stoic"), ["Com1 is a device name there"]);
        assert_eq!(why("a:b.stoic"), ["a name there can't hold `:`"]);
        assert_eq!(why("a\\b.stoic"), ["a name there can't hold `\\`"]);
        assert_eq!(why("a\tb.stoic"), ["a name there can't hold `\\u0009`"]);
        assert_eq!(why("dir./a.stoic"), ["a name there can't end in `.`"]);
        assert_eq!(why("dir /a.stoic"), ["a name there can't end in ` `"]);
        // Paths that differ only in case: one warning, naming the first too.
        let w = unportable(&[
            "a.stoic",
            "Specs/É.stoic",
            "A.stoic",
            "specs/é.stoic",
            "a.stoic",
        ]);
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(
            w[0].starts_with("a.stoic and A.stoic differ only in case"),
            "{w:?}"
        );
        assert!(
            w[1].starts_with("Specs/É.stoic and specs/é.stoic differ only in case"),
            "{w:?}"
        );
    }

    #[test]
    fn a_lock_names_only_paths_in_sight() {
        for ok in ["a.stoic", "spec/a.stoic", ".", "spec/sub", "a..b.stoic"] {
            assert_eq!(out_of_sight(ok), None, "{ok}");
        }
        assert_eq!(out_of_sight("../a.stoic"), Some(OutOfSight::Outside));
        assert_eq!(
            out_of_sight("spec/../../a.stoic"),
            Some(OutOfSight::Outside)
        );
        assert_eq!(
            out_of_sight(".shadow/a.stoic"),
            Some(OutOfSight::Hidden(".shadow".into()))
        );
        assert_eq!(
            out_of_sight("spec/.old/a.stoic"),
            Some(OutOfSight::Hidden(".old".into()))
        );
        assert_eq!(
            out_of_sight("spec/.a.stoic"),
            Some(OutOfSight::Hidden(".a.stoic".into()))
        );
        assert_eq!(out_of_sight("/tmp/a.stoic"), Some(OutOfSight::Absolute));
        assert_eq!(out_of_sight("C:/x/a.stoic"), Some(OutOfSight::Absolute));

        let (_, mut lock) = setup(SPEC);
        assert!(out_of_sight_errors(&lock, Path::new("."), "stoic.lock").is_empty());
        lock.roots = vec![".".into()];
        lock.files[0].path = ".shadow/a.stoic".into();
        for t in &mut lock.tests {
            t.file = ".shadow/a.stoic".into();
        }
        lock.tests[0].file = "../a.stoic".into();
        assert_eq!(
            out_of_sight_errors(&lock, Path::new("."), "spec/stoic.lock"),
            [
                "spec/stoic.lock names .shadow/a.stoic, in a hidden folder (.shadow): a lock's \
                 specs must be in plain sight under its folder; relock from them",
                "spec/stoic.lock names ../a.stoic, outside its folder: a lock's specs must be in \
                 plain sight under its folder; relock from them",
            ]
        );
    }

    /// Run git in `dir` for a test, isolated from hooks and signing settings.
    fn git_in(dir: &Path, args: &[&str]) -> bool {
        std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// A temp git repo with `a.stoic` and its lock committed in `specs/`, or
    /// `None` when git isn't available.
    fn committed_repo(name: &str) -> Option<PathBuf> {
        let root = scratch(name);
        if !git_in(&root, &["init", "-q"]) {
            eprintln!("skipping: git isn't available");
            return None;
        }
        assert!(git_in(&root, &["config", "user.name", "stoic tests"]));
        assert!(git_in(
            &root,
            &["config", "user.email", "tests@stoic.invalid"]
        ));
        let specs = root.join("specs");
        std::fs::create_dir_all(&specs).unwrap();
        std::fs::write(specs.join("a.stoic"), SPEC).unwrap();
        let lock = build(&[specs.join("a.stoic")], &specs, &crate::resolve::FsLoader).unwrap();
        let json = serde_json::to_string_pretty(&lock).unwrap() + "\n";
        std::fs::write(specs.join("stoic.lock"), json).unwrap();
        assert!(git_in(&root, &["add", "."]));
        assert!(git_in(&root, &["commit", "-q", "-m", "lock"]));
        Some(root)
    }

    #[test]
    fn lock_is_read_from_a_git_ref() {
        let Some(root) = committed_repo("git-ref") else {
            return;
        };
        let lock_path = root.join("specs/stoic.lock");
        let committed = std::fs::read_to_string(&lock_path).unwrap();
        assert_eq!(lock_at_ref(&lock_path, "HEAD").unwrap(), committed);

        // Relocking in the working copy doesn't change what the ref holds.
        std::fs::write(&lock_path, "{}").unwrap();
        assert_eq!(lock_at_ref(&lock_path, "HEAD").unwrap(), committed);

        let err = lock_at_ref(&lock_path, "no-such-branch").unwrap_err();
        assert!(err.contains("doesn't exist"), "{err}");
        assert!(err.contains("`git fetch`"), "{err}");
        assert!(err.contains("fetch-depth: 0"), "{err}");
        let err = lock_at_ref(&lock_path, "--output=x").unwrap_err();
        assert!(err.contains("isn't a git ref"), "{err}");
        let err = lock_at_ref(&root.join("specs/other.lock"), "HEAD").unwrap_err();
        assert!(err.contains("specs/other.lock isn't committed"), "{err}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_ref_missing_from_a_shallow_clone_says_how_to_fetch_it() {
        let Some(origin) = committed_repo("shallow-origin") else {
            return;
        };
        let clone = scratch("shallow-clone");
        std::fs::remove_dir_all(&clone).unwrap();
        // `file:///tmp/x`, or `file:///C:/x` on Windows.
        let url = format!(
            "file:///{}",
            origin
                .display()
                .to_string()
                .replace('\\', "/")
                .trim_start_matches('/')
        );
        if !git_in(
            &origin,
            &["clone", "-q", "--depth=1", &url, clone.to_str().unwrap()],
        ) {
            eprintln!("skipping: shallow clone isn't supported here");
            std::fs::remove_dir_all(&origin).unwrap();
            return;
        }
        let err = lock_at_ref(&clone.join("specs/stoic.lock"), "origin/release").unwrap_err();
        assert!(
            err.starts_with("git ref `origin/release` doesn't exist in this shallow clone"),
            "{err}"
        );
        assert!(err.contains("`git fetch origin release`"), "{err}");
        assert!(err.contains("fetch-depth: 0"), "{err}");
        std::fs::remove_dir_all(&origin).unwrap();
        std::fs::remove_dir_all(&clone).unwrap();
    }

    #[test]
    fn relocking_in_the_working_copy_is_caught_against_a_ref() {
        let Some(root) = committed_repo("relock") else {
            return;
        };
        let specs = root.join("specs");
        let lock_path = specs.join("stoic.lock");
        let trusted: Lock =
            serde_json::from_str(&lock_at_ref(&lock_path, "HEAD").unwrap()).unwrap();

        // Reformatting the lock isn't a change.
        std::fs::write(&lock_path, serde_json::to_string(&trusted).unwrap()).unwrap();
        assert_eq!(relock_drift(&lock_path, "HEAD", &trusted), None);

        // Nor is relocking a lock from before `own` hashes unchanged, which
        // only adds them; changing one the trusted lock has is.
        let mut before_own = trusted.clone();
        before_own.tests.iter_mut().for_each(|t| t.own = None);
        assert!(trusted.tests.iter().all(|t| t.own.is_some()));
        assert_eq!(relock_drift(&lock_path, "HEAD", &before_own), None);
        let mut forged = trusted.clone();
        forged.tests[0].own = Some("0".repeat(64));
        std::fs::write(&lock_path, serde_json::to_string(&forged).unwrap()).unwrap();
        assert!(relock_drift(&lock_path, "HEAD", &trusted).is_some());
        std::fs::write(&lock_path, serde_json::to_string(&trusted).unwrap()).unwrap();

        // The agent loosens a test and relocks to hide it.
        let spec = specs.join("a.stoic");
        std::fs::write(&spec, SPEC.replace(r#"=>"done""#, r#"=>"anything""#)).unwrap();
        let relocked = build(&[spec], &specs, &crate::resolve::FsLoader).unwrap();
        std::fs::write(&lock_path, serde_json::to_string(&relocked).unwrap()).unwrap();
        let fs = &crate::resolve::FsLoader;
        assert!(verify(&relocked, &specs, &[], fs).drift.is_empty());

        // Against the committed lock, both the change and the relock show.
        let r = verify(&trusted, &specs, &[], fs);
        assert!(
            r.drift.iter().any(|d| d.contains("test `t1` changed")),
            "{:?}",
            r.drift
        );
        let d = relock_drift(&lock_path, "HEAD", &trusted).unwrap();
        assert!(
            d.ends_with("differs from HEAD: relocking needs review"),
            "{d}"
        );

        // A deleted working-copy lock differs too.
        std::fs::remove_file(&lock_path).unwrap();
        assert!(relock_drift(&lock_path, "HEAD", &trusted).is_some());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn watch_notices_edits_creation_and_deletion() {
        let dir = scratch("watch");
        let (a, b) = (dir.join("a.stoic"), dir.join("results.txt"));
        std::fs::write(&a, "<page />").unwrap();
        let paths = vec![a.clone(), b.clone()];

        let before = stamps(&paths);
        assert_eq!(before[1], None);
        assert!(!changed_since(&paths, &before));

        // Same size, new mtime: set it explicitly rather than sleep.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&a)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(changed_since(&paths, &before));
        let before = stamps(&paths);
        assert!(!changed_since(&paths, &before));

        // Same mtime, new size.
        std::fs::write(&a, "<page:p />").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&a)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(changed_since(&paths, &before));
        let before = stamps(&paths);

        // Same mtime, same size, new content: a rewrite within one tick.
        std::fs::write(&a, "<page:q />").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&a)
            .unwrap()
            .set_modified(later)
            .unwrap();
        let m = std::fs::metadata(&a).unwrap();
        let (mtime, len, _) = before[0].clone().unwrap();
        assert_eq!((m.modified().unwrap(), m.len()), (mtime, len));
        assert!(changed_since(&paths, &before));
        let before = stamps(&paths);

        // A report appearing, then a spec disappearing.
        std::fs::write(&b, "<testsuite/>").unwrap();
        assert!(changed_since(&paths, &before));
        let before = stamps(&paths);
        std::fs::remove_file(&a).unwrap();
        assert!(changed_since(&paths, &before));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lock_at_ref_outside_a_repo_says_so() {
        let dir = scratch("no-repo");
        if git_in(&dir, &["rev-parse"]) {
            // The temp dir itself is inside a repository; nothing to check.
            return;
        }
        if !git_in(&dir, &["--version"]) {
            return;
        }
        let err = lock_at_ref(&dir.join("stoic.lock"), "HEAD").unwrap_err();
        assert!(err.contains("isn't in a git repository"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn setup(spec: &str) -> (MapLoader, Lock) {
        let mut loader = MapLoader::default();
        loader.0.insert(PathBuf::from("/p/a.stoic"), spec.into());
        let lock = build(&[PathBuf::from("/p/a.stoic")], Path::new("/p"), &loader).unwrap();
        (loader, lock)
    }

    const SPEC: &str = r#"<form:f #u(>=3, +"ada", -"x") @go />
<test:t1=f #u="ada" @go =>"done" />"#;

    /// Each definition with the one it's nested in and what it reuses,
    /// each test with its target and what reuse puts in its hash, through
    /// chains of reuse, across files and through inherited tests.
    #[test]
    fn definitions_targets_and_reads_are_locked() {
        let mut loader = MapLoader::default();
        loader.0.insert(
            PathBuf::from("/p/a.stoic"),
            "<m:amount #c\"cents\" @go />\n<m:money->amount @add />\n\
             <m:outer>\n  <m:inner->money #x(+\"1\") @x />\n</m>\n\
             <s:s1>\n  <test:ok=amount @go =>v=\"1\" />\n</s>\n<s:s2->s1 />\n"
                .into(),
        );
        loader.0.insert(
            PathBuf::from("/p/b.stoic"),
            "<m:cart->a.money @checkout />\n<test:t=cart @checkout =>v=\"1\" />\n".into(),
        );
        let files = [PathBuf::from("/p/a.stoic"), PathBuf::from("/p/b.stoic")];
        let lock = build(&files, Path::new("/p"), &loader).unwrap();
        let defs: Vec<(&str, Option<&str>, Vec<&str>)> = lock
            .defs
            .iter()
            .map(|d| {
                let reads = d.reads.iter().map(String::as_str).collect();
                (d.name.as_str(), d.top.as_deref(), reads)
            })
            .collect();
        assert_eq!(
            defs,
            vec![
                ("amount", None, vec![]),
                ("money", None, vec!["amount"]),
                ("outer", None, vec!["amount", "money"]),
                ("inner", Some("outer"), vec!["amount", "money"]),
                ("s1", None, vec![]),
                ("s2", None, vec!["s1"]),
                ("cart", None, vec!["amount", "money"]),
            ]
        );
        let tests: Vec<(&str, Option<&str>, Vec<&str>)> = lock
            .tests
            .iter()
            .map(|t| {
                let reads = t.reads.iter().map(String::as_str).collect();
                (t.id.as_str(), t.target.as_deref(), reads)
            })
            .collect();
        assert_eq!(
            tests,
            vec![
                ("inner_x_accepts_1", Some("inner"), vec!["amount", "money"]),
                ("ok", Some("amount"), vec![]),
                ("s2_ok", Some("amount"), vec!["s1"]),
                ("t", Some("cart"), vec!["amount", "money"]),
            ]
        );
        // What no definition or test covers: a file-level note changes the
        // file's rest, an edit to a definition doesn't.
        let rest = |a: &str| {
            let mut l = MapLoader::default();
            l.0.insert(PathBuf::from("/p/a.stoic"), a.into());
            build(&files[..1], Path::new("/p"), &l).unwrap().files[0]
                .rest
                .clone()
        };
        let base = rest("<m:amount @go />\n");
        assert_eq!(rest("<m:amount @stop />\n"), base);
        assert_ne!(rest("<!--! Note. -->\n\n<m:amount @go />\n"), base);
    }

    /// A name two locked files define on their own: nothing is locked, and
    /// a lock that lists both (from before the check) never verifies.
    #[test]
    fn a_name_defined_in_two_locked_files_is_an_error() {
        let mut loader = MapLoader::default();
        loader.0.insert(PathBuf::from("/p/a.stoic"), SPEC.into());
        loader
            .0
            .insert(PathBuf::from("/p/b.stoic"), "<page:f @go />\n".into());
        let both = [PathBuf::from("/p/a.stoic"), PathBuf::from("/p/b.stoic")];
        let Err(BuildError::Names(clashes)) = build(&both, Path::new("/p"), &loader) else {
            panic!("locked a name defined twice");
        };
        assert_eq!(clashes.len(), 1);
        assert_eq!(clashes[0].name, "f");
        assert_eq!(
            clashes[0].reuse.as_ref().map(|r| r.reference.as_str()),
            Some("a.f")
        );

        let mut lock = build(&both[..1], Path::new("/p"), &loader).unwrap();
        lock.files
            .extend(build(&both[1..], Path::new("/p"), &loader).unwrap().files);
        let cases = parse_results("pass f_u_accepts_ada\npass f_u_rejects_x\npass t1\n").unwrap();
        let report = verify(&lock, Path::new("/p"), &cases, &loader);
        assert!(report.drift.is_empty(), "{:?}", report.drift);
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(!report.ok(false));

        // Reusing it instead is one definition (without examples, whose
        // IDs it would inherit).
        loader.0.insert(
            PathBuf::from("/p/a.stoic"),
            "<form:f @go />\n<test:t1=f @go =>\"done\" />\n".into(),
        );
        loader
            .0
            .insert(PathBuf::from("/p/b.stoic"), "<page:f->a.f />\n".into());
        assert!(build(&both, Path::new("/p"), &loader).is_ok());
    }

    const KEPT: &str = r#"<!--! left open: trimming -->

<form:f #u(+"ada") @go>
  <!--! a fresh form for each test -->
  <input />
</form>
<!--! t1 starts signed out -->
<test:t1=f #u="ada" @go =>"done" />
"#;

    /// Kept comments are guidance: editing one (file-level, on a tested
    /// element's child, or on the test) is spec drift, never a changed test.
    #[test]
    fn kept_comments_change_the_spec_but_no_test() {
        let (mut loader, lock) = setup(KEPT);
        let r = verify(&lock, Path::new("/p"), &[], &loader);
        assert!(r.drift.is_empty(), "{:?}", r.drift);
        for (from, to) in [
            ("trimming", "case"),
            ("a fresh form", "one form"),
            ("starts signed out", "starts signed in"),
            (
                "<!--! left open: trimming -->",
                "<!-- left open: trimming -->",
            ),
        ] {
            loader
                .0
                .insert(PathBuf::from("/p/a.stoic"), KEPT.replace(from, to));
            let r = verify(&lock, Path::new("/p"), &[], &loader);
            // Said as such, so a reviewer knows no test was loosened.
            assert_eq!(
                r.drift,
                [
                    "a.stoic: the spec changed since it was locked, but none of its tests did: \
                  review the change and relock"
                ],
                "{from}"
            );
        }
        // With a test changed too, the spec line is the usual one.
        loader.0.insert(
            PathBuf::from("/p/a.stoic"),
            KEPT.replace("trimming", "case").replace("done", "ok"),
        );
        let r = verify(&lock, Path::new("/p"), &[], &loader);
        assert_eq!(
            r.drift,
            [
                "a.stoic: the spec changed since it was locked",
                "test `t1` changed since it was locked"
            ]
        );
        // Ordinary comments are no part of anything.
        let plain = KEPT.replace("<!--!", "<!--");
        let (_, a) = setup(&plain);
        let (_, b) = setup(&plain.replace("trimming", "case"));
        assert_eq!(a, b);
    }

    #[test]
    fn verify_passes_only_when_everything_ran_and_passed() {
        let (loader, lock) = setup(SPEC);
        let ids: Vec<&str> = lock.tests.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["f_u_accepts_ada", "f_u_rejects_x", "t1"]);

        let all = "pass f_u_accepts_ada\npass f_u_rejects_x\npass t1\n";
        let r = verify(
            &lock,
            Path::new("/p"),
            &parse_results(all).unwrap(),
            &loader,
        );
        assert!(r.ok(true), "{r:?}");

        let partial = "pass f_u_accepts_ada\nfail t1: nope\npass extra\n";
        let r = verify(
            &lock,
            Path::new("/p"),
            &parse_results(partial).unwrap(),
            &loader,
        );
        assert!(!r.ok(false));
        assert_eq!(r.results[1].1, Outcome::Missing);
        assert_eq!(r.results[2].1, Outcome::Failed("nope".into()));
        assert_eq!(r.unknown, vec!["extra".to_string()]);
    }

    fn locked(id: &str) -> LockedTest {
        LockedTest {
            id: id.into(),
            file: "a.stoic".into(),
            hash: String::new(),
            own: None,
            summary: String::new(),
            checks: Vec::new(),
            ..Default::default()
        }
    }

    fn checking(id: &str, checks: &[(Option<&str>, &str)]) -> LockedTest {
        LockedTest {
            checks: checks
                .iter()
                .map(|(label, value)| Check {
                    label: label.map(String::from),
                    value: value.to_string(),
                })
                .collect(),
            ..locked(id)
        }
    }

    /// The outcome of the one test in `tests`, given results `text`.
    fn outcome(test: LockedTest, text: &str) -> Outcome {
        let (results, _) = outcomes(&[test], &parse_results(text).unwrap());
        results.into_iter().next().unwrap().1
    }

    fn wrong(lines: &[&str]) -> Outcome {
        Outcome::Wrong(lines.iter().map(|l| l.to_string()).collect())
    }

    #[test]
    fn checked_values_must_be_reported_and_equal() {
        let one = || checking("t", &[(None, "{ ok: false, error: 'QTY' }")]);
        assert_eq!(
            outcome(one(), "pass t = { ok: false, error: 'QTY' }\n"),
            Outcome::Passed(1)
        );
        // Whitespace between symbols aside.
        assert_eq!(
            outcome(one(), "pass t =  {ok:false,error:'QTY'}\n"),
            Outcome::Passed(1)
        );
        assert_eq!(
            outcome(one(), "pass t = { ok: false, error: 'STOCK' }\n"),
            wrong(&[
                "t: expected { ok: false, error: 'QTY' }, observed { ok: false, error: 'STOCK' } (at .error)"
            ])
        );
        assert_eq!(
            outcome(one(), "pass t\n"),
            wrong(&[
                "t: expected { ok: false, error: 'QTY' }, observed nothing (report it: pass t = <observed>)"
            ])
        );
        // Every report must match; the same wrong value is said once.
        assert_eq!(
            outcome(
                one(),
                "pass t = { ok: false, error: 'QTY' }\npass t = 1\npass t = 1\n"
            ),
            wrong(&["t: expected { ok: false, error: 'QTY' }, observed 1"])
        );
        // A fail or skip is that, whatever values came with it.
        assert_eq!(
            outcome(one(), "pass t = 1\nfail t: boom\n"),
            Outcome::Failed("boom".into())
        );
        assert_eq!(
            outcome(one(), "skip t: later\n"),
            Outcome::Skipped("later".into())
        );
        assert_eq!(
            outcome(
                one(),
                "pass t total = 1\npass t = { ok: false, error: 'QTY' }\n"
            ),
            wrong(&[
                "t total: not a value this test checks (it checks one value, reported as pass t = <observed>)"
            ])
        );
    }

    #[test]
    fn labelled_values_are_matched_by_label() {
        let two = || checking("t", &[(Some("total"), "1800"), (Some("cycles"), "2")]);
        assert_eq!(
            outcome(two(), "pass t cycles = 2\npass t total = 1800\n"),
            Outcome::Passed(2)
        );
        // The coupon case: the agent asserted 1 and reported it under the same ID.
        assert_eq!(
            outcome(two(), "pass t total = 1800\npass t cycles = 1\n"),
            wrong(&["t cycles: expected 2, observed 1"])
        );
        assert_eq!(
            outcome(two(), "pass t total = 1800\npass t = 2\npass t tax = 0\n"),
            wrong(&[
                "t cycles: expected 2, observed nothing (report it: pass t cycles = <observed>)",
                "t: not a value this test checks (it checks: total, cycles)",
                "t tax: not a value this test checks (it checks: total, cycles)",
            ])
        );
        // A test that checks nothing takes no values.
        assert_eq!(
            outcome(locked("p"), "pass p = 1\n"),
            wrong(&["p: not a value this test checks (it checks none)"])
        );
        assert_eq!(outcome(locked("p"), "pass p\n"), Outcome::Passed(1));
        // An expected value with line breaks is shown on one line.
        assert_eq!(
            outcome(checking("m", &[(None, "a\n  b")]), "pass m = a b c\n"),
            wrong(&["m: expected a b, observed a b c"])
        );
    }

    #[test]
    fn labels_another_test_of_the_target_checks_are_known() {
        let of = |id: &str, target: &str, checks: &[(Option<&str>, &str)]| LockedTest {
            target: Some(target.into()),
            ..checking(id, checks)
        };
        let tests = [
            of(
                "found",
                "resolve",
                &[(Some("ok"), "true"), (Some("version"), "'1.2.0'")],
            ),
            of(
                "none",
                "resolve",
                &[(Some("ok"), "false"), (Some("code"), "'NO_MATCH'")],
            ),
            of("other", "elsewhere", &[(Some("tax"), "1")]),
        ];
        let text = "pass found ok = true\npass found version = '1.2.0'\npass found code = null\n\
                    pass found tax = 1\npass none ok = false\npass none code = 'NO_MATCH'\n\
                    pass other tax = 1\n";
        let (results, _) = outcomes(&tests, &parse_results(text).unwrap());
        // `code` is resolve's (none checks it), `tax` another target's.
        assert_eq!(
            results[0].1,
            wrong(&["found tax: not a value this test checks (it checks: ok, version)"])
        );
        assert_eq!(results[1].1, Outcome::Passed(2));
        assert_eq!(results[2].1, Outcome::Passed(1));
    }

    #[test]
    fn checked_values_are_locked_and_part_of_the_hash() {
        let src =
            |v: &str| format!("<m:add @call />\n<test:t=add @call =>\"saved\" =>total=\"{v}\" />");
        let (loader, lock) = setup(&src("1800"));
        assert_eq!(
            lock.tests[0].checks,
            [Check {
                label: Some("total".into()),
                value: "1800".into()
            }]
        );
        let json = serde_json::to_string(&lock).unwrap();
        assert!(
            json.contains(r#""checks":[{"label":"total","value":"1800"}]"#),
            "{json}"
        );
        let r = verify(
            &lock,
            Path::new("/p"),
            &parse_results("pass t total = 1800\n").unwrap(),
            &loader,
        );
        assert!(r.ok(true), "{r:?}");
        // Editing the value is a changed test.
        let (_, edited) = setup(&src("1700"));
        assert_ne!(lock.tests[0].hash, edited.tests[0].hash);
        assert_ne!(lock.tests[0].own, edited.tests[0].own);
        // A lock without checks has no `checks` key at all.
        let (_, plain) = setup(SPEC);
        assert!(!serde_json::to_string(&plain).unwrap().contains("checks"));
    }

    /// A test that checks no value is locked anyway, with a warning for
    /// `stoic lock` to print, and verify lists it for `--strict` to refuse.
    #[test]
    fn unchecked_tests_are_locked_with_a_warning() {
        let mut loader = MapLoader::default();
        loader.0.insert(PathBuf::from("/p/a.stoic"), SPEC.into());
        let files = [PathBuf::from("/p/a.stoic")];
        let built = build_with_targets(&files, Path::new("/p"), &loader).unwrap();
        assert_eq!(built.lock.version, 1);
        let [(file, d)] = &built.warnings[..] else {
            panic!("{:?}", built.warnings);
        };
        assert_eq!(file, &files[0]);
        assert!(d.iter().all(Diagnostic::is_enforcement), "{d:?}");
        assert!(
            d.iter()
                .any(|d| d.message.starts_with("test `t1` has nothing")),
            "{d:?}"
        );
        let r = verify(&built.lock, Path::new("/p"), &[], &loader);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert!(
            r.enforcement.contains(
                &"a.stoic:2: test `t1` has nothing verify can compare; add =>label=\"…\" \
                  (what the test observes)"
                    .to_string()
            ),
            "{:?}",
            r.enforcement
        );
    }

    #[test]
    fn verify_counts_what_each_pass_proves() {
        // `>=3` is broken by -"x", `<=9` by nothing, `!" "` by -"a b";
        // `|null` is taken by +=null, `|0` by nothing; quoted rules are prose.
        let (loader, lock) = setup(
            "<form:f #u(>=3, <=9, !\" \", +\"ada\", -\"x\", -\"a b\") #n(|null, |0, +=null) \
             #e(\"email\") @go>\n  <form:g #k(>=1) />\n</form>\n\
             <test:t1=f #u=\"ada\" @go =>\"done\" />\n<test:t2=f #u=\"ada\" @go =>=\"done\" />",
        );
        let r = verify(&lock, Path::new("/p"), &[], &loader);
        let n = r.enforced;
        assert_eq!(
            (n.checked, n.asserted, n.examples, n.untested_rules),
            (1, 1, 4, 4),
            "{n:?}"
        );
        assert_eq!(
            n.to_string(),
            "1 checked, 1 asserted only, 4 examples; 4 rules untested"
        );
        let one = Enforced {
            checked: 0,
            asserted: 2,
            examples: 1,
            untested_rules: 1,
        };
        assert_eq!(
            one.to_string(),
            "0 checked, 2 asserted only, 1 example; 1 rule untested"
        );
        let none = Enforced::default();
        assert_eq!(none.to_string(), "0 checked, 0 asserted only, 0 examples");
    }

    #[test]
    fn changed_values_are_listed_by_label_with_where_they_are() {
        let check = |l: Option<&str>, v: &str| Check {
            label: l.map(String::from),
            value: v.into(),
        };
        let at = TestLines {
            test: 7,
            checks: vec![8, 9],
        };
        let old = [check(Some("total"), "1800"), check(Some("cycles"), "2")];
        let new = [check(Some("tax"), "5"), check(Some("total"), "1 900")];
        let got: Vec<String> = value_changes("t", &old, &new, "a.stoic", &at)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            got,
            [
                "t total: 1800 -> 1 900 (a.stoic:9)",
                "t cycles: 2 -> nothing (a.stoic:7)",
                "t tax: nothing -> 5 (a.stoic:8)",
            ]
        );
        // Whitespace between symbols aside, as verify compares, nothing moved.
        let same = [check(None, "{ ok: true }")];
        assert!(value_changes("t", &same, &[check(None, "{ok:true}")], "a", &at).is_empty());
        // The same value however it's written.
        let moved = |old: &str, new: &str| {
            value_changes("t", &[check(None, old)], &[check(None, new)], "a", &at).len()
        };
        assert_eq!(moved("{ ok: true, n: 1.0 }", "{\"n\": 1, \"ok\": true}"), 0);
        assert_eq!(moved("1.0", "1.5"), 1);
        assert_eq!(moved("QTY", "'QTY'"), 1);
        // A value on several lines is shown on one.
        let got = value_changes("t", &same, &[check(None, "{ ok:\n false }")], "a", &at);
        assert_eq!(got[0].to_string(), "t: { ok: true } -> { ok: false } (a:8)");

        // Relocking: by ID, with each test's lines; added tests aren't listed.
        let src = |v: &str| {
            format!(
                "<m:fee @call />\n<test:fee500=fee @call\n  =>=\"{v}\" />\n<test:x=fee @call =>=\"1\" />"
            )
        };
        let (_, before) = setup(&src("44"));
        let mut loader = MapLoader::default();
        loader.0.insert(PathBuf::from("/p/a.stoic"), src("45"));
        let built =
            build_with_targets(&[PathBuf::from("/p/a.stoic")], Path::new("/p"), &loader).unwrap();
        let mut old = before.clone();
        old.tests.retain(|t| t.id == "fee500");
        let got: Vec<String> = relock_values(&old, &built.lock, &built.lines)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(got, ["fee500: 44 -> 45 (a.stoic:3)"]);
        // Verify lists the same against the lock it trusts.
        let r = verify(&before, Path::new("/p"), &[], &loader);
        let got: Vec<String> = r.values.iter().map(ToString::to_string).collect();
        assert_eq!(got, ["fee500: 44 -> 45 (a.stoic:3)"]);
    }

    /// The lock's `checks` are a copy no hash covers: verify compares with
    /// the spec's values, and a lock whose copy differs (edited or dropped
    /// by hand) is drift, whatever the run reported.
    #[test]
    fn the_locks_copy_of_checked_values_is_never_trusted() {
        let (loader, lock) =
            setup("<m:fee @call=\"fee(amount)\" />\n<test:fee500=fee @call=\"500\" =>=\"44\" />");
        let drift = "test `fee500`: its checked values in the lock don't match the spec; \
                     the lock was edited by hand: relock";
        let mut edited = lock.clone();
        edited.tests[0].checks[0].value = "45".into();
        let mut dropped = lock.clone();
        dropped.tests[0].checks.clear();
        for hand in [edited, dropped] {
            for (reported, wrong) in [("45", true), ("44", false)] {
                let r = verify(
                    &hand,
                    Path::new("/p"),
                    &parse_results(&format!("pass fee500 = {reported}\n")).unwrap(),
                    &loader,
                );
                assert_eq!(r.drift, [drift], "{r:?}");
                assert!(r.test_drift.is_empty(), "{r:?}");
                assert_eq!(r.results[0].0.checks, lock.tests[0].checks);
                assert_eq!(matches!(r.results[0].1, Outcome::Wrong(_)), wrong, "{r:?}");
                assert!(!r.ok(false));
            }
        }
    }

    #[test]
    fn outcomes_combine_every_matching_case() {
        let tests = [locked("a"), locked("b"), locked("c")];
        // `a` ran twice; `b` passed once and failed once (a fail wins); a
        // name that merely contains an ID is not that ID.
        let text = "pass a\npass a\npass b\nfail b: flaky\npass suite_a\n";
        let (results, unknown) = outcomes(&tests, &parse_results(text).unwrap());
        let got: Vec<&Outcome> = results.iter().map(|(_, o)| o).collect();
        assert_eq!(
            got,
            vec![
                &Outcome::Passed(2),
                &Outcome::Failed("flaky".into()),
                &Outcome::Missing
            ]
        );
        assert_eq!(unknown, vec!["suite_a".to_string()]);
    }

    #[test]
    fn verify_scales_to_thousands_of_tests() {
        // Indexed by ID, so 5000 tests against 5000 cases is ~5000 lookups,
        // not 25 million comparisons.
        let n = 5000;
        let tests: Vec<LockedTest> = (0..n).map(|i| locked(&format!("test_{i}"))).collect();
        let mut text = String::new();
        for i in 0..n {
            text.push_str(&format!("pass test_{i}\n"));
        }
        text.push_str("pass extra\n");
        let cases = parse_results(&text).unwrap();
        let (results, unknown) = outcomes(&tests, &cases);
        assert_eq!(results.len(), n);
        assert!(results.iter().all(|(_, o)| *o == Outcome::Passed(1)));
        assert_eq!(unknown, vec!["extra".to_string()]);
    }

    /// A loader that counts how often each file is read.
    struct Counting(MapLoader, std::cell::RefCell<HashMap<PathBuf, usize>>);

    impl Loader for Counting {
        fn load(&self, path: &Path) -> Option<String> {
            *self.1.borrow_mut().entry(path.to_path_buf()).or_default() += 1;
            self.0.load(path)
        }
    }

    #[test]
    fn a_lock_run_loads_each_file_once() {
        // `a` and `b` are locked; both use `lib`, `a` also uses `b`, and a
        // test in `b` is bound to `lib`.
        let files = [
            (
                "/p/lib.stoic",
                "<button:like @go />\n<form:f #u(>=3) @go />",
            ),
            (
                "/p/b.stoic",
                "<button:b->lib.like />\n<test:tb=lib.f #u=\"ada\" @go =>\"ok\" />",
            ),
            (
                "/p/a.stoic",
                "<button:a->lib.like />\n<button:c->b.b />\n<test:ta=a @go =>\"done\" />",
            ),
        ];
        let loader = Counting(
            MapLoader(
                files
                    .iter()
                    .map(|(p, s)| (PathBuf::from(p), s.to_string()))
                    .collect(),
            ),
            Default::default(),
        );
        let locked = [PathBuf::from("/p/a.stoic"), PathBuf::from("/p/b.stoic")];
        let lock = build(&locked, Path::new("/p"), &loader).unwrap();
        let ids: Vec<&str> = lock.tests.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["ta", "tb"]);
        {
            let counts = loader.1.borrow();
            for (p, _) in files {
                assert_eq!(counts.get(Path::new(p)), Some(&1), "{p}: {counts:?}");
            }
        }

        // Verifying is one run too.
        loader.1.borrow_mut().clear();
        let r = verify(&lock, Path::new("/p"), &[], &loader);
        assert!(r.drift.is_empty(), "{:?}", r.drift);
        let counts = loader.1.borrow();
        for (p, _) in files {
            assert_eq!(counts.get(Path::new(p)), Some(&1), "{p}: {counts:?}");
        }
    }

    #[test]
    fn drift_scales_to_thousands_of_tests() {
        // Indexed by (file, ID): 3000 locked against 3000 current tests is
        // linear, not millions of comparisons.
        let n = 3000;
        let mut spec = String::from("<button:x @go />\n");
        for i in 0..n {
            spec.push_str(&format!("<test:t{i}=x @go =>\"done {i}\" />\n"));
        }
        let (mut loader, lock) = setup(&spec);
        assert_eq!(lock.tests.len(), n);
        let r = verify(&lock, Path::new("/p"), &[], &loader);
        assert!(r.drift.is_empty(), "{:?}", r.drift);

        // One test removed, one changed, one added.
        let edited = spec
            .replace("<test:t0=x @go =>\"done 0\" />\n", "")
            .replace("=>\"done 1\"", "=>\"anything\"")
            + "<test:extra=x @go =>\"new\" />\n";
        loader.0.insert(PathBuf::from("/p/a.stoic"), edited);
        let r = verify(&lock, Path::new("/p"), &[], &loader);
        assert_eq!(
            r.drift,
            vec![
                "a.stoic: the spec changed since it was locked".to_string(),
                "test `t0` was removed from a.stoic".to_string(),
                "test `t1` changed since it was locked".to_string(),
                "test `extra` in a.stoic isn't locked".to_string(),
            ]
        );
    }

    #[test]
    fn unlocked_specs_beside_locked_ones_are_listed() {
        let root = scratch("neighbours");
        std::fs::create_dir_all(root.join("specs/deep")).unwrap();
        std::fs::create_dir_all(root.join("specs/dir.stoic")).unwrap();
        for f in ["specs/a.stoic", "specs/b.stoic", "specs/deep/c.stoic"] {
            std::fs::write(root.join(f), "<page />\n").unwrap();
        }
        std::fs::write(root.join("specs/notes.txt"), "").unwrap();
        let fs = &crate::resolve::FsLoader;
        let lock = build(&[root.join("specs/a.stoic")], &root, fs).unwrap();
        // Same folder only: `deep/c.stoic` and the `dir.stoic` folder aren't listed.
        assert_eq!(unlocked_neighbours(&lock, &root), vec!["specs/b.stoic"]);

        let lock = build(
            &[root.join("specs/a.stoic"), root.join("specs/b.stoic")],
            &root,
            fs,
        )
        .unwrap();
        assert!(unlocked_neighbours(&lock, &root).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn test_ids_are_unique_across_locked_files() {
        let mut loader = MapLoader::default();
        let spec = "<button:x @go />\n<test:ok=x @go =>\"y\" />\n";
        loader.0.insert(PathBuf::from("/p/a.stoic"), spec.into());
        loader.0.insert(PathBuf::from("/p/b.stoic"), spec.into());
        let (a, b) = (PathBuf::from("/p/a.stoic"), PathBuf::from("/p/b.stoic"));

        let err = build(&[a.clone(), b.clone()], Path::new("/p"), &loader).unwrap_err();
        let BuildError::Duplicate(d) = err else {
            panic!("{err:?}")
        };
        assert_eq!(
            (d.id.as_str(), d.first.as_str(), d.second.as_str()),
            ("ok", "a.stoic", "b.stoic")
        );
        assert!(d.to_string().contains("in both a.stoic and b.stoic"), "{d}");

        // A lock hand-merged from two single-file locks still can't pass on
        // one reported `ok`.
        let mut lock = build(&[a], Path::new("/p"), &loader).unwrap();
        let other = build(&[b], Path::new("/p"), &loader).unwrap();
        lock.files.extend(other.files);
        lock.tests.extend(other.tests);
        let r = verify(
            &lock,
            Path::new("/p"),
            &parse_results("pass ok\n").unwrap(),
            &loader,
        );
        assert!(!r.ok(false));
        assert!(
            r.drift
                .iter()
                .any(|d| d.contains("`ok` is defined in both")),
            "{:?}",
            r.drift
        );

        // The same ID twice in one file, by hand.
        let mut lock = build(&[PathBuf::from("/p/a.stoic")], Path::new("/p"), &loader).unwrap();
        lock.tests.push(lock.tests[0].clone());
        let r = verify(&lock, Path::new("/p"), &[], &loader);
        assert!(
            r.drift
                .contains(&"test ID `ok` is locked twice in a.stoic".to_string()),
            "{:?}",
            r.drift
        );
    }

    #[test]
    fn loosening_a_test_is_drift() {
        let (mut loader, lock) = setup(SPEC);
        // The agent "fixes" the failing test by dropping its expectation…
        loader.0.insert(
            PathBuf::from("/p/a.stoic"),
            SPEC.replace(r#"=>"done""#, r#"=>"anything""#),
        );
        let r = verify(&lock, Path::new("/p"), &[], &loader);
        assert!(
            r.drift.iter().any(|d| d.contains("test `t1` changed")),
            "{:?}",
            r.drift
        );
        // …or loosens a rule in the spec.
        loader
            .0
            .insert(PathBuf::from("/p/a.stoic"), SPEC.replace(">=3", ">=2"));
        let r = verify(&lock, Path::new("/p"), &[], &loader);
        assert!(
            r.drift.iter().any(|d| d.contains("spec changed")),
            "{:?}",
            r.drift
        );
    }

    /// What `verify` says of each test of `SPEC` after `edit`, against a
    /// lock with `own` hashes or (`old`) one written before them.
    fn drift_after(edit: impl Fn(&str) -> String, old: bool) -> Report {
        let (mut loader, mut lock) = setup(SPEC);
        if old {
            lock.tests.iter_mut().for_each(|t| t.own = None);
        }
        loader.0.insert(PathBuf::from("/p/a.stoic"), edit(SPEC));
        verify(&lock, Path::new("/p"), &[], &loader)
    }

    const SPEC_CHANGED: &str = "a.stoic: the spec changed since it was locked";

    #[test]
    fn a_test_whose_target_alone_changed_says_so() {
        // A rule of the field changes the definition of every test of it…
        let r = drift_after(|s| s.replace(">=3", ">=2"), false);
        let target_only = |id: &str| {
            format!("test `{id}`: what it tests changed (its own steps and expectations didn't)")
        };
        assert_eq!(
            r.drift,
            [
                SPEC_CHANGED.to_string(),
                target_only("f_u_accepts_ada"),
                target_only("f_u_rejects_x"),
                target_only("t1"),
            ]
        );
        assert_eq!(
            r.test_drift
                .iter()
                .map(|t| (t.line, t.id.as_str(), t.change.clone()))
                .collect::<Vec<_>>(),
            [
                (1, "f_u_accepts_ada", TestChange::Target("f.u".into())),
                (2, "f_u_rejects_x", TestChange::Target("f.u".into())),
                (3, "t1", TestChange::Target("f".into())),
            ]
        );
        // …and it's still drift: the lock must be refreshed after review.
        assert!(!r.ok(false));
        // Two tests of one target share a line, after the rest.
        assert_eq!(
            r.drift_lines(false),
            [
                SPEC_CHANGED.to_string(),
                target_only("t1"),
                "2 tests of `f.u`: what they test changed (their own steps and expectations \
                 didn't): f_u_accepts_ada, f_u_rejects_x"
                    .to_string(),
            ]
        );
        assert_eq!(r.drift_lines(true), r.drift);
        assert_eq!(
            r.test_drift_counts(),
            TestDriftCounts {
                target: 3,
                ..Default::default()
            }
        );
    }

    #[test]
    fn a_test_whose_own_part_changed_is_changed() {
        // Its expectations, inputs, steps, note and target are its own.
        for (from, to) in [
            (r#"=>"done""#, r#"=>"anything""#),
            (r#"=>"done""#, r#"=>"done" =>!"error""#),
            (r#"#u="ada" @go"#, r#"#u="bob" @go"#),
            ("t1=f", r#"t1=f ^"signed in""#),
            ("t1=f", r#"t1"why"=f"#),
        ] {
            let r = drift_after(|s| s.replace(from, to), false);
            assert_eq!(
                r.drift,
                [SPEC_CHANGED, "test `t1` changed since it was locked"],
                "{to}"
            );
            assert_eq!(r.test_drift[0].change, TestChange::Changed);
            assert_eq!(r.drift_lines(false), r.drift);
        }
    }

    #[test]
    fn own_and_target_changes_together_are_told_apart() {
        let r = drift_after(
            |s| {
                s.replace(">=3", ">=2")
                    .replace(r#"=>"done""#, r#"=>"anything""#)
                    + "\n<test:t2=f #u=\"bob\" @go =>\"done\" />"
            },
            false,
        );
        assert_eq!(
            r.drift_lines(false),
            [
                SPEC_CHANGED,
                "test `t1` changed since it was locked",
                "test `t2` in a.stoic isn't locked",
                "2 tests of `f.u`: what they test changed (their own steps and expectations \
                 didn't): f_u_accepts_ada, f_u_rejects_x",
            ]
        );
        assert_eq!(
            r.test_drift_counts(),
            TestDriftCounts {
                changed: 1,
                target: 2,
                added: 1,
                removed: 0,
                renamed: 0,
            }
        );
        // t1 renamed t3, its steps as they were: one test renamed.
        let r = drift_after(|s| s.replace(">=3", ">=2").replace("t1", "t3"), false);
        assert_eq!(
            r.test_drift_counts(),
            TestDriftCounts {
                target: 2,
                renamed: 1,
                ..Default::default()
            }
        );
        // With an input changed too, it isn't: one removed, another added.
        let r = drift_after(|s| s.replace("t1=f #u=\"ada\"", "t3=f #u=\"adb\""), false);
        assert_eq!(
            r.test_drift_counts(),
            TestDriftCounts {
                added: 1,
                removed: 1,
                ..Default::default()
            }
        );
    }

    #[test]
    fn a_renamed_test_pairs_only_by_its_skeleton() {
        let checking =
            |id: &str, value: &str| format!("<test:{id}=f #u=\"ada\" @go =>shown=\"{value}\" />");
        let base = format!("{SPEC}\n{}\n{}", checking("a", "1"), checking("b", "2"));
        let (mut loader, lock) = setup(&base);
        let mut after = |spec: &str, lock: &Lock| {
            loader
                .0
                .insert(PathBuf::from("/p/a.stoic"), spec.to_string());
            verify(lock, Path::new("/p"), &[], &loader)
        };
        // One renamed, its value changed: one change, with both values.
        let r = after(
            &base
                .replace("<test:a=", "<test:c=")
                .replace("\"1\"", "\"9\""),
            &lock,
        );
        assert_eq!(
            r.drift[1],
            "test `a` in a.stoic was renamed `c` (same target and steps)"
        );
        assert_eq!(
            r.values.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["a -> c shown: 1 -> 9 (a.stoic:3)"]
        );
        // Both renamed while they share a skeleton: nothing pairs.
        let both = base
            .replace("<test:a=", "<test:c=")
            .replace("<test:b=", "<test:d=");
        let r = after(&both, &lock);
        assert_eq!(r.test_drift_counts().renamed, 0, "{:?}", r.drift);
        assert_eq!(r.test_drift_counts().removed, 2);
        // A lock without skeletons (written before them) pairs nothing.
        let mut old = lock.clone();
        old.tests.iter_mut().for_each(|t| t.skeleton = None);
        let r = after(&base.replace("<test:a=", "<test:c="), &old);
        assert_eq!(r.test_drift_counts().renamed, 0, "{:?}", r.drift);
        // Examples have none: their IDs are made of their values.
        assert!(
            lock.tests
                .iter()
                .all(|t| t.skeleton.is_some() == !t.id.starts_with("f_u_"))
        );
    }

    #[test]
    fn a_lock_without_own_hashes_says_changed_as_before() {
        // Written before `own` hashes: nothing to compare, so no guess.
        let r = drift_after(|s| s.replace(">=3", ">=2"), true);
        assert_eq!(
            r.drift,
            [
                SPEC_CHANGED,
                "test `f_u_accepts_ada` changed since it was locked",
                "test `f_u_rejects_x` changed since it was locked",
                "test `t1` changed since it was locked",
            ]
        );
        assert_eq!(r.drift_lines(false), r.drift);
        assert_eq!(
            r.test_drift_counts(),
            TestDriftCounts {
                changed: 3,
                ..Default::default()
            }
        );
        // Unchanged, it verifies as before.
        assert!(drift_after(str::to_string, true).drift.is_empty());
    }
}
