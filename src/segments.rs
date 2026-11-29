//! Segments: which agent owns which part of a spec, so parallel agents
//! each relock only their own (`stoic lock --as NAME`) and every failure
//! says whose it is (docs/design/ENFORCEMENT.md P1 and P2).
//!
//! `stoic.segments`, beside the lock, maps segment names to top-level
//! definitions, one segment per line:
//!
//! ```text
//! # segment [@owner]: element names
//! billing @agent-a: invoice money tax
//! cart @agent-b:    cart cart_item checkout
//! ```
//!
//! A nested definition belongs to the segment of the top-level one it is
//! in, and a test to the segment of what it tests (its lock `target`).
//! Anything in no segment is unassigned. A segment's owner, or the holder
//! of a claim on it on the `stoic-claims` branch (see [`crate::claims`]),
//! is the one agent whose relock may change it: every relock, `--as` an
//! agent or not, is refused a change to what another agent holds (see
//! [`relock`]). What no one holds, and what no segment holds, are open to
//! any relock. A relock as a segment's owner stamps the owner into the
//! lock's `fences`, so `stoic verify --against` can tell (see [`fencing`]).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::claims::{Claim, Fence};
use crate::lock::{About, Lock, LockedDef, LockedTest, Thing};

/// The file's name, in the lock's folder.
pub const FILE_NAME: &str = "stoic.segments";

/// Where the segments of the lock at `lock_path` are: `stoic.segments` in
/// its folder.
pub fn path_for(lock_path: &Path) -> PathBuf {
    match lock_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(dir) => dir.join(FILE_NAME),
        None => PathBuf::from(FILE_NAME),
    }
}

/// Whether `s` can name a segment or an agent: letters, digits, `-`, `_`
/// and `.`, at least one.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// One line of `stoic.segments`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub name: String,
    /// The agent that may relock it.
    pub owner: Option<String>,
    /// Top-level definitions, as listed.
    pub elements: Vec<String>,
    /// 1-based.
    pub line: usize,
    /// Its claim on the claims branch, when it has one: then the claim's
    /// holder holds it, not the owner.
    pub claim: Option<Claim>,
}

impl Segment {
    /// Who may relock it: its claim's holder, or else its owner.
    pub fn holder(&self) -> Option<&str> {
        match &self.claim {
            Some(c) => Some(&c.holder),
            None => self.owner.as_deref(),
        }
    }
}

/// `stoic.segments`, read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Segments {
    /// In file order.
    pub list: Vec<Segment>,
    /// Whether the repository has a claims branch: then claims are in use,
    /// and each segment's `claim` comes from it.
    pub claims: bool,
}

/// What a lock defines, to check the names `stoic.segments` lists.
#[derive(Debug, Default)]
pub struct Known {
    /// Top-level definitions.
    tops: HashSet<String>,
    /// Nested definitions, each with the top-level one it is in.
    nested: HashMap<String, String>,
    /// Test IDs.
    tests: HashSet<String>,
}

impl Known {
    /// What any of `locks` defines.
    pub fn of(locks: &[&Lock]) -> Known {
        let mut k = Known::default();
        for l in locks {
            for d in &l.defs {
                match &d.top {
                    None => {
                        k.tops.insert(d.name.clone());
                    }
                    Some(top) => {
                        k.nested.entry(d.name.clone()).or_insert(top.clone());
                    }
                }
            }
            k.tests.extend(l.tests.iter().map(|t| t.id.clone()));
        }
        k
    }

    /// The top-level definitions, in no order.
    pub fn tops(&self) -> impl Iterator<Item = &str> {
        self.tops.iter().map(String::as_str)
    }
}

impl Segments {
    /// Read `text`, checking each listed name against `known` when given.
    /// Each problem is its 1-based line and message, in line order (and
    /// within a line, element order); a line with a problem in its segment
    /// or owner is left out, as is an element listed before.
    pub fn read(text: &str, known: Option<&Known>) -> (Segments, Vec<(usize, String)>) {
        let mut segs = Segments::default();
        let mut problems = Vec::new();
        // Each element listed so far: its segment's index.
        let mut placed: HashMap<String, usize> = HashMap::new();
        let names = "use letters, digits, -, _ and .";
        for (i, raw) in text.lines().enumerate() {
            let line = i + 1;
            let text = raw.split('#').next().unwrap_or("").trim();
            if text.is_empty() {
                continue;
            }
            let Some((head, elements)) = text.split_once(':') else {
                problems.push((
                    line,
                    "expected `segment: element names` or `segment @owner: element names`"
                        .to_string(),
                ));
                continue;
            };
            let (name, owner) = match head.split_once('@') {
                Some((n, o)) => (n.trim(), Some(o.trim())),
                None => (head.trim(), None),
            };
            if !valid_name(name) {
                problems.push((line, format!("`{name}` isn't a segment name; {names}")));
                continue;
            }
            match owner {
                Some("") => {
                    problems.push((line, format!("`@` needs an owner's name after it; {names}")));
                    continue;
                }
                Some(o) if !valid_name(o) => {
                    problems.push((line, format!("`{o}` isn't an owner name; {names}")));
                    continue;
                }
                _ => {}
            }
            if let Some(other) = segs.list.iter().find(|s| s.name == name) {
                problems.push((
                    line,
                    format!("segment `{name}` is also on line {}", other.line),
                ));
                continue;
            }
            let at = segs.list.len();
            let mut listed = Vec::new();
            for e in elements
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|e| !e.is_empty())
            {
                if let Some(&j) = placed.get(e) {
                    let message = if j == at {
                        format!("`{e}` is listed twice in {name}")
                    } else {
                        let first = &segs.list[j];
                        format!(
                            "`{e}` is in both {} (line {}) and {name} (line {line}); an element belongs to one segment",
                            first.name, first.line
                        )
                    };
                    problems.push((line, message));
                    continue;
                }
                if let Some(k) = known
                    && !k.tops.contains(e)
                {
                    let message = if let Some(top) = k.nested.get(e) {
                        format!(
                            "`{e}` is nested in `{top}`; list top-level elements (nested ones follow their parent)"
                        )
                    } else if k.tests.contains(e) {
                        format!("`{e}` is a test; a test belongs to the segment of what it tests")
                    } else {
                        format!("no locked file defines `{e}`")
                    };
                    problems.push((line, message));
                    continue;
                }
                placed.insert(e.to_string(), at);
                listed.push(e.to_string());
            }
            segs.list.push(Segment {
                name: name.to_string(),
                owner: owner.map(str::to_string),
                elements: listed,
                line,
                claim: None,
            });
        }
        (segs, problems)
    }

    /// The segment that lists the top-level definition `top`.
    pub fn of_top(&self, top: &str) -> Option<&Segment> {
        self.list
            .iter()
            .find(|s| s.elements.iter().any(|e| e == top))
    }

    /// The segments `agent` holds (see [`Segment::holder`]), in file order.
    pub fn owned_by(&self, agent: &str) -> Vec<&Segment> {
        self.list
            .iter()
            .filter(|s| s.holder() == Some(agent))
            .collect()
    }

    /// Every holder, in file order, once each.
    pub fn owners(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for o in self.list.iter().filter_map(Segment::holder) {
            if !out.contains(&o) {
                out.push(o);
            }
        }
        out
    }

    /// Where `seg` is in the file, for ordering (`None` after every one).
    fn rank(&self, seg: Option<&Segment>) -> usize {
        seg.and_then(|s| self.list.iter().position(|x| x.name == s.name))
            .unwrap_or(usize::MAX)
    }
}

/// `stoic.segments` beside `lock_path`, each segment with its claim from
/// the claims branch of the repository holding it: `Ok(None)` when there
/// is none, `Err` with its problems (each `PATH:LINE: MESSAGE`) when it
/// can't be read or has some. Names are checked against `known` when
/// given.
pub fn load(lock_path: &Path, known: Option<&Known>) -> Result<Option<Segments>, Vec<String>> {
    load_with(lock_path, known, || {
        crate::claims::read(&crate::claims::lock_dir(lock_path))
    })
}

/// [`load`], with the claims from `claims` (what [`crate::claims::read`]
/// gives for the lock's folder), asked only when the file is sound: a
/// caller may have begun reading them already.
pub fn load_with(
    lock_path: &Path,
    known: Option<&Known>,
    claims: impl FnOnce() -> Result<Option<crate::claims::Board>, String>,
) -> Result<Option<Segments>, Vec<String>> {
    let path = path_for(lock_path);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(vec![format!("reading {}: {e}", path.display())]),
    };
    let (segs, problems) = Segments::read(&text, known);
    if problems.is_empty() {
        with_claims(segs, claims()).map(Some).map_err(|e| vec![e])
    } else {
        Err(problems
            .into_iter()
            .map(|(line, m)| format!("{}:{line}: {m}", path.display()))
            .collect())
    }
}

/// `segs` with each segment's claim from `board`, the claims branch of the
/// repository holding the lock, when it has one.
fn with_claims(
    mut segs: Segments,
    board: Result<Option<crate::claims::Board>, String>,
) -> Result<Segments, String> {
    if let Some(board) = board? {
        segs.claims = true;
        for s in &mut segs.list {
            s.claim = board.claims.get(&s.name).cloned();
        }
    }
    Ok(segs)
}

/// `stoic.segments` beside `lock_path` as the git ref `git_ref` has it,
/// each segment with its claim from the claims branch: who owns what by
/// that ref, for `stoic verify --against`. `None` when the ref has no such
/// file (or it can't be read). Its lines aren't checked: the ref's file was
/// reviewed, and a line it can't read names no segment.
pub fn load_at_ref(lock_path: &Path, git_ref: &str) -> Option<Segments> {
    let text = crate::lock::file_at_ref(&path_for(lock_path), git_ref).ok()??;
    let board = crate::claims::read(&crate::claims::lock_dir(lock_path));
    with_claims(read_loosely(&text), board).ok()
}

/// The segments of `text` read as `stoic.segments`, unchecked: what each
/// line says about who owns what, a line it can't read left out.
pub fn read_loosely(text: &str) -> Segments {
    Segments::read(text, None).0
}

/// `segment billing, held by agent-a, claim 3`, `segment billing, owned by
/// agent-a`, `segment tax, no owner` or `no segment`.
pub fn who(seg: Option<&Segment>) -> String {
    match seg {
        Some(Segment {
            name,
            claim: Some(c),
            ..
        }) => format!("segment {name}, held by {}, claim {}", c.holder, c.token),
        Some(Segment {
            name,
            owner: Some(o),
            ..
        }) => format!("segment {name}, owned by {o}"),
        Some(s) => format!("segment {}, no owner", s.name),
        None => "no segment".to_string(),
    }
}

/// `a`, `a and b`, `a, b and c`.
pub fn and_list<S: AsRef<str>>(words: &[S]) -> String {
    match words {
        [] => String::new(),
        [one] => one.as_ref().to_string(),
        [rest @ .., last] => format!(
            "{} and {}",
            rest.iter()
                .map(|w| w.as_ref())
                .collect::<Vec<_>>()
                .join(", "),
            last.as_ref()
        ),
    }
}

/// [`who`] for each of `segs`, joined by `; `.
fn who_all(segs: &[Option<&Segment>]) -> String {
    segs.iter().map(|s| who(*s)).collect::<Vec<_>>().join("; ")
}

/// Whether two lookups found the same segment (or both none).
fn same(a: Option<&Segment>, b: Option<&Segment>) -> bool {
    a.map(|s| &s.name) == b.map(|s| &s.name)
}

/// `names` as a sentence's subject, with its verb: `billing needs`,
/// `billing and cart need`.
fn subject(names: &[&str], one: &str, many: &str) -> String {
    let verb = if names.len() == 1 { one } else { many };
    format!("{} {verb}", and_list(names))
}

// ---------------------------------------------------------------- layout

/// Where definitions and tests are, from one or more locks (the first that
/// has an entry wins): what [`Segments`] needs to say whose each is.
pub struct Layout<'a> {
    pub locks: Vec<&'a Lock>,
    /// Indexes into `locks`, so a lookup doesn't walk them: definitions by
    /// file and name, and by name; tests by file and ID.
    defs: HashMap<(&'a str, &'a str), &'a LockedDef>,
    by_name: HashMap<&'a str, &'a LockedDef>,
    /// Each lock's version of a test, in `locks`' order.
    tests: HashMap<(&'a str, &'a str), Vec<&'a LockedTest>>,
}

impl<'a> Layout<'a> {
    pub fn new(locks: &[&'a Lock]) -> Layout<'a> {
        let mut defs = HashMap::new();
        let mut by_name = HashMap::new();
        let mut tests = HashMap::new();
        for l in locks {
            for d in &l.defs {
                defs.entry((d.file.as_str(), d.name.as_str())).or_insert(d);
                by_name.entry(d.name.as_str()).or_insert(d);
            }
            for t in &l.tests {
                tests
                    .entry((t.file.as_str(), t.id.as_str()))
                    .or_insert_with(Vec::new)
                    .push(t);
            }
        }
        Layout {
            locks: locks.to_vec(),
            defs,
            by_name,
            tests,
        }
    }

    fn def(&self, file: &str, name: &str) -> Option<&'a LockedDef> {
        self.defs.get(&(file, name)).copied()
    }

    /// The definition `name`, preferably in `file`.
    fn def_named(&self, name: &str, file: &str) -> Option<&'a LockedDef> {
        self.def(file, name)
            .or_else(|| self.by_name.get(name).copied())
    }

    /// Every lock's version of test `id` of `file`, in `locks`' order.
    fn tests_of(&self, file: &str, id: &str) -> Vec<&'a LockedTest> {
        self.tests.get(&(file, id)).cloned().unwrap_or_default()
    }

    /// The top-level definition `d` is (in).
    fn top(d: &LockedDef) -> &str {
        d.top.as_deref().unwrap_or(&d.name)
    }

    /// The top-level definition a test belongs to: its target's.
    fn test_top(&self, t: &LockedTest) -> Option<&'a str> {
        let target = t.target.as_deref()?;
        self.def_named(target, &t.file).map(Self::top)
    }

    /// The segment of the definition `name` (preferably in `file`).
    pub fn def_segment<'s>(
        &self,
        segs: &'s Segments,
        name: &str,
        file: &str,
    ) -> Option<&'s Segment> {
        segs.of_top(self.def_named(name, file).map_or(name, Self::top))
    }

    /// The segment of test `t`.
    pub fn test_segment<'s>(&self, segs: &'s Segments, t: &LockedTest) -> Option<&'s Segment> {
        segs.of_top(self.test_top(t)?)
    }

    /// The segments a file's rest belongs to: every segment its definitions
    /// and tests are in (per the first lock that has the file), in file
    /// order, with `None` too when one of them is in none, or it has none.
    pub fn file_segments<'s>(&self, segs: &'s Segments, file: &str) -> Vec<Option<&'s Segment>> {
        let Some(lock) = self
            .locks
            .iter()
            .find(|l| l.files.iter().any(|f| f.path == file))
        else {
            return vec![None];
        };
        let defs = lock
            .defs
            .iter()
            .filter(|d| d.file == file && d.top.is_none())
            .map(|d| segs.of_top(&d.name));
        let tests = lock
            .tests
            .iter()
            .filter(|t| t.file == file)
            .map(|t| self.test_segment(segs, t));
        let mut found: Vec<Option<&Segment>> = Vec::new();
        for s in defs.chain(tests) {
            if !found.iter().any(|f| same(*f, s)) {
                found.push(s);
            }
        }
        if found.is_empty() {
            found.push(None);
        }
        found.sort_by_key(|s| segs.rank(*s));
        found
    }

    /// The segments `thing` belongs to: one, but for a file's rest every
    /// one of [`Layout::file_segments`], and for a test the segment of what
    /// each lock's version of it tests (a test rebound to another target
    /// leaves one segment for another, so it changes both).
    pub fn segments_of<'s>(&self, segs: &'s Segments, thing: &Thing) -> Vec<Option<&'s Segment>> {
        match thing {
            Thing::Test(file, id) => {
                let mut found: Vec<Option<&Segment>> = Vec::new();
                for t in self.tests_of(file, id) {
                    let s = self.test_segment(segs, t);
                    if !found.iter().any(|f| same(*f, s)) {
                        found.push(s);
                    }
                }
                if found.is_empty() {
                    found.push(None);
                }
                found
            }
            Thing::Def(file, name) => vec![self.def_segment(segs, name, file)],
            Thing::Rest(file) => self.file_segments(segs, file),
        }
    }

    /// What verify adds to a line about `about`: `(segment billing)`,
    /// `(segments billing, cart)`, `(no segment)`, or `(segment billing,
    /// and no segment)` when part of it is in none. When one of them has a
    /// claim, each is named with its holder, if any: `(segment billing,
    /// held by agent-a; segment cart)`.
    pub fn suffix(&self, segs: &Segments, about: &About) -> String {
        let mut found: Vec<Option<&Segment>> = Vec::new();
        for t in about {
            for s in self.segments_of(segs, t) {
                if !found.iter().any(|f| same(*f, s)) {
                    found.push(s);
                }
            }
        }
        found.sort_by_key(|s| segs.rank(*s));
        let none = found.is_empty() || found.iter().any(Option::is_none);
        if found.iter().flatten().any(|s| s.claim.is_some()) {
            let mut parts: Vec<String> = found
                .iter()
                .flatten()
                .map(|s| match &s.claim {
                    Some(c) => format!("segment {}, held by {}", s.name, c.holder),
                    None => format!("segment {}", s.name),
                })
                .collect();
            if none {
                parts.push("no segment".to_string());
            }
            return format!("({})", parts.join("; "));
        }
        let names: Vec<&str> = found.iter().flatten().map(|s| s.name.as_str()).collect();
        match (names.as_slice(), none) {
            ([], _) => "(no segment)".to_string(),
            ([one], false) => format!("(segment {one})"),
            ([one], true) => format!("(segment {one}, and no segment)"),
            (many, false) => format!("(segments {})", many.join(", ")),
            (many, true) => format!("(segments {}, and no segment)", many.join(", ")),
        }
    }
}

/// A test's identity across locks: its file and ID (borrowed, so looking
/// one up copies nothing).
fn test_key(t: &LockedTest) -> (&str, &str) {
    (&t.file, &t.id)
}

/// A definition's identity across locks: its file and name.
fn def_key(d: &LockedDef) -> (&str, &str) {
    (&d.file, &d.name)
}

/// What differs between two locks, entry by entry: tests by file and ID,
/// definitions by file and name (by hash), and files' rests (a file whose
/// spec changed where none of its entries did counts as its rest). What `old`
/// doesn't record yet (definitions, or a file's rest, in a lock written
/// before them) isn't a difference: adding it is no change.
pub fn differences(old: &Lock, new: &Lock) -> About {
    let mut out = Vec::new();
    let old_tests: HashMap<_, &LockedTest> = old.tests.iter().map(|t| (test_key(t), t)).collect();
    let new_tests: HashMap<_, &LockedTest> = new.tests.iter().map(|t| (test_key(t), t)).collect();
    let old_defs: HashMap<_, &LockedDef> = old.defs.iter().map(|d| (def_key(d), d)).collect();
    let new_defs: HashMap<_, &LockedDef> = new.defs.iter().map(|d| (def_key(d), d)).collect();
    let defs_then = !(old.defs.is_empty() && !old.files.is_empty());
    for d in new.defs.iter().filter(|_| defs_then) {
        if old_defs.get(&def_key(d)).is_none_or(|o| o.hash != d.hash) {
            out.push(Thing::Def(d.file.clone(), d.name.clone()));
        }
    }
    for d in &old.defs {
        if !new_defs.contains_key(&def_key(d)) {
            out.push(Thing::Def(d.file.clone(), d.name.clone()));
        }
    }
    for t in &new.tests {
        if old_tests.get(&test_key(t)).is_none_or(|o| o.hash != t.hash) {
            out.push(Thing::Test(t.file.clone(), t.id.clone()));
        }
    }
    for t in &old.tests {
        if !new_tests.contains_key(&test_key(t)) {
            out.push(Thing::Test(t.file.clone(), t.id.clone()));
        }
    }
    for f in &new.files {
        let then = old.files.iter().find(|o| o.path == f.path);
        let rest_changed = then.is_none_or(|o| o.rest.is_some() && o.rest != f.rest);
        // A spec change no entry of the file explains is its rest's, as a
        // relock counts it (see `relock`).
        let unexplained = || {
            defs_then
                && then.is_some_and(|o| o.rest.is_some() && o.spec != f.spec)
                && !out.iter().any(|t| match t {
                    Thing::Def(file, _) | Thing::Test(file, _) | Thing::Rest(file) => {
                        *file == f.path
                    }
                })
        };
        if rest_changed || unexplained() {
            out.push(Thing::Rest(f.path.clone()));
        }
    }
    for f in &old.files {
        if !new.files.iter().any(|n| n.path == f.path) {
            out.push(Thing::Rest(f.path.clone()));
        }
    }
    out
}

// ---------------------------------------------------------------- stoic segments

/// What `stoic segments` prints for `lock`: a line per segment with its
/// elements and test count, the unassigned ones, then a line per reuse
/// edge between segments (`cart reads billing.money (cart, cart_total)`).
pub fn listing(lock: &Lock, segs: &Segments) -> Vec<String> {
    let now = crate::claims::now();
    let layout = Layout::new(&[lock]);
    let tests = |n: usize| {
        if n == 1 {
            "1 test".to_string()
        } else {
            format!("{n} tests")
        }
    };
    let segment_of: Vec<Option<&Segment>> = lock
        .tests
        .iter()
        .map(|t| layout.test_segment(segs, t))
        .collect();
    let mut out = Vec::new();
    for s in &segs.list {
        let n = segment_of
            .iter()
            .filter(|x| x.is_some_and(|x| x.name == s.name))
            .count();
        let owner = s
            .owner
            .as_ref()
            .map(|o| format!(" @{o}"))
            .unwrap_or_default();
        let held = match &s.claim {
            Some(c) if c.expired(now) => format!(
                ", held by {} (claim {}, expired {})",
                c.holder, c.token, c.expires
            ),
            Some(c) => format!(
                ", held by {} (claim {}, until {})",
                c.holder, c.token, c.expires
            ),
            None => String::new(),
        };
        out.push(format!(
            "{}{owner}: {} ({}){held}",
            s.name,
            s.elements.join(" "),
            tests(n)
        ));
    }
    let mut unassigned: Vec<&str> = Vec::new();
    for d in lock.defs.iter().filter(|d| d.top.is_none()) {
        if segs.of_top(&d.name).is_none() && !unassigned.contains(&d.name.as_str()) {
            unassigned.push(&d.name);
        }
    }
    let loose = segment_of.iter().filter(|s| s.is_none()).count();
    if !unassigned.is_empty() || loose > 0 {
        out.push(format!(
            "unassigned: {} ({})",
            unassigned.join(" "),
            tests(loose)
        ));
    }
    // Edges: (from, to, name) with their readers, in lock order.
    type Key = ((usize, String), (usize, String), String);
    let mut edges: Vec<(Key, Vec<String>)> = Vec::new();
    let side = |s: Option<&Segment>| {
        (
            segs.rank(s),
            s.map_or("unassigned".to_string(), |s| s.name.clone()),
        )
    };
    let mut edge = |from: Option<&Segment>, reads: &[String], file: &str, reader: &str| {
        for r in reads {
            if layout.def_named(r, file).is_none() {
                continue;
            }
            let to = layout.def_segment(segs, r, file);
            if from.map(|s| &s.name) == to.map(|s| &s.name) {
                continue;
            }
            let key = (side(from), side(to), r.clone());
            match edges.iter_mut().find(|(k, _)| *k == key) {
                Some((_, readers)) => readers.push(reader.to_string()),
                None => edges.push((key, vec![reader.to_string()])),
            }
        }
    };
    for d in &lock.defs {
        edge(segs.of_top(Layout::top(d)), &d.reads, &d.file, &d.name);
    }
    for (t, s) in lock.tests.iter().zip(&segment_of) {
        edge(*s, &t.reads, &t.file, &t.id);
    }
    edges.sort_by(|(a, _), (b, _)| (a.0.0, a.1.0, &a.2).cmp(&(b.0.0, b.1.0, &b.2)));
    for (((_, from), (_, to), name), readers) in edges {
        out.push(format!("{from} reads {to}.{name} ({})", readers.join(", ")));
    }
    out
}

// ---------------------------------------------------------------- relock

/// Why a relock writes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The paths given cover other files than the lock does (a relock for
    /// an agent).
    Paths,
    /// Something of the agent's reads a definition of a segment another
    /// agent holds that differs from the lock: each line, without the next
    /// steps.
    MidEdit {
        lines: Vec<String>,
        waits_on: Vec<String>,
    },
    /// It changes what another agent holds: the item lines, and the
    /// segments they are in that another agent holds, in stoic.segments'
    /// order.
    Owned {
        lines: Vec<String>,
        held: Vec<String>,
    },
}

/// What [`relock`] needs of the new lock beyond the lock itself.
pub struct Fresh<'a> {
    pub lock: &'a Lock,
    /// Where each of `lock.defs` starts.
    pub def_lines: &'a [usize],
    /// Where each of `lock.tests` starts.
    pub test_lines: &'a [usize],
}

/// What a relock writes.
#[derive(Debug)]
pub struct Relocked {
    pub lock: Lock,
    /// The segments no one holds whose entries it changed, in
    /// stoic.segments' order, then `None` when it changed what no segment
    /// holds.
    pub open: Vec<Option<String>>,
    /// Whether segments gated it: false for the relock that adds what
    /// segments need to a lock written before them.
    pub gated: bool,
}

/// The lock a relock writes over `old` (the current lock), `agent` being
/// the agent it is `--as` (none for a relock without `--as`); or why it
/// can't (see [`Refusal`]). Every relock is gated: a change to an entry of
/// a segment someone holds (its owner, or its claim's holder) is refused
/// unless `agent` holds it, and what no one holds is open to any relock.
/// A relock for an agent writes the entries it may change recomputed and
/// every other one as `old` has it; one without `--as` writes `fresh`'s.
pub fn relock(
    old: &Lock,
    fresh: &Fresh,
    segs: &Segments,
    agent: Option<&str>,
) -> Result<Relocked, Refusal> {
    // Whether this relock may change what is in `s`: what no one holds, or
    // what the agent does.
    let may = |s: Option<&Segment>| s.is_none_or(|s| s.holder().is_none() || s.holder() == agent);
    relock_gated(old, fresh, segs, agent, &may)
}

/// What a relock by anyone but `agent` would refuse because it is
/// `agent`'s: each change since `old` to an entry of a segment `agent`
/// holds, as [`Refusal::Owned`]'s item lines (without their indent), in
/// its order. What `stoic review --as AGENT` lists for the owner to settle;
/// empty over a lock written before segments, which nothing gates.
pub fn held_changes(old: &Lock, fresh: &Fresh, segs: &Segments, agent: &str) -> Vec<String> {
    let may = |s: Option<&Segment>| s.is_none_or(|s| s.holder() != Some(agent));
    match relock_gated(old, fresh, segs, None, &may) {
        Err(Refusal::Owned { lines, .. }) => lines
            .into_iter()
            .map(|l| l.trim_start().to_string())
            .collect(),
        _ => Vec::new(),
    }
}

/// [`relock`], `may` saying whether it may change what is in a segment.
fn relock_gated(
    old: &Lock,
    fresh: &Fresh,
    segs: &Segments,
    agent: Option<&str>,
    may: &dyn Fn(Option<&Segment>) -> bool,
) -> Result<Relocked, Refusal> {
    let new = fresh.lock;
    let no_defs = old.defs.is_empty() && !old.files.is_empty();
    if no_defs {
        // The relock that adds what segments need: nothing to compare yet.
        let mut lock = new.clone();
        lock.fences = coordinator_fences(old, new, Some(segs));
        return Ok(Relocked {
            lock,
            open: Vec::new(),
            gated: false,
        });
    }
    if agent.is_some()
        && (old.roots != new.roots
            || (old.roots.is_empty()
                && old.files.iter().map(|f| &f.path).collect::<HashSet<_>>()
                    != new.files.iter().map(|f| &f.path).collect::<HashSet<_>>()))
    {
        return Err(Refusal::Paths);
    }
    let is_mine = |s: Option<&Segment>| s.is_some_and(|s| agent.is_some() && s.holder() == agent);
    let now = Layout::new(&[new, old]);
    let then = Layout::new(&[old]);

    // What changed, entry by entry.
    let old_defs: HashMap<_, &LockedDef> = old.defs.iter().map(|d| (def_key(d), d)).collect();
    let old_tests: HashMap<_, &LockedTest> = old.tests.iter().map(|t| (test_key(t), t)).collect();
    let new_defs: HashSet<_> = new.defs.iter().map(def_key).collect();
    let new_tests: HashSet<_> = new.tests.iter().map(test_key).collect();
    let mut changed_names: HashSet<&str> = HashSet::new();
    for d in &new.defs {
        if old_defs.get(&def_key(d)).is_none_or(|o| o.hash != d.hash) {
            changed_names.insert(&d.name);
        }
    }
    for d in &old.defs {
        if !new_defs.contains(&def_key(d)) {
            changed_names.insert(&d.name);
        }
    }

    // Nothing of the agent's may freeze a change another agent is making.
    if agent.is_some() {
        let mut waits: Vec<String> = Vec::new();
        let mut waits_on: Vec<String> = Vec::new();
        let mut wait = |what: String, reads: &[String], file: &str, own: Option<&Segment>| {
            for r in reads.iter().filter(|r| changed_names.contains(r.as_str())) {
                let Some(theirs) = now.def_segment(segs, r, file) else {
                    continue;
                };
                if may(Some(theirs)) {
                    continue;
                }
                waits.push(format!(
                    "  {what} (segment {}, yours) reuses `{r}` ({}), which differs from LOCK",
                    own.map_or("", |s| s.name.as_str()),
                    who(Some(theirs))
                ));
                if !waits_on.contains(&theirs.name) {
                    waits_on.push(theirs.name.clone());
                }
            }
        };
        for d in &new.defs {
            let own = now.def_segment(segs, &d.name, &d.file);
            if is_mine(own) {
                wait(format!("definition `{}`", d.name), &d.reads, &d.file, own);
            }
        }
        for t in &new.tests {
            let own = now.test_segment(segs, t);
            if is_mine(own) {
                wait(format!("test `{}`", t.id), &t.reads, &t.file, own);
            }
        }
        if !waits.is_empty() {
            return Err(Refusal::MidEdit {
                lines: waits,
                waits_on,
            });
        }
    }

    // Nothing another agent holds may change.
    let mut lines = Vec::new();
    let mut held: Vec<String> = Vec::new();
    let mut hold = |found: &[Option<&Segment>]| {
        for s in found.iter().flatten() {
            if !may(Some(s)) && !held.contains(&s.name) {
                held.push(s.name.clone());
            }
        }
    };
    let through = |reads: &[String]| -> Vec<String> {
        reads
            .iter()
            .filter(|r| changed_names.contains(r.as_str()))
            .cloned()
            .collect()
    };
    let ticks =
        |names: &[String]| and_list(&names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>());
    for (i, d) in new.defs.iter().enumerate() {
        let seg = now.def_segment(segs, &d.name, &d.file);
        if may(seg) {
            continue;
        }
        let line = fresh.def_lines.get(i).copied().unwrap_or(0);
        match old_defs.get(&def_key(d)) {
            Some(o) if o.hash == d.hash => continue,
            Some(_) => {
                let via = through(&d.reads);
                let how = if via.is_empty() {
                    "its definition changed".to_string()
                } else {
                    format!("its definition changed through {}", ticks(&via))
                };
                lines.push(format!(
                    "  ~ {} ({}): {how} ({}:{line})",
                    d.name,
                    who(seg),
                    d.file
                ));
            }
            None => lines.push(format!(
                "  + {} ({}): a new definition ({}:{line})",
                d.name,
                who(seg),
                d.file
            )),
        }
        hold(&[seg]);
    }
    for d in &old.defs {
        if new_defs.contains(&def_key(d)) {
            continue;
        }
        let seg = then.def_segment(segs, &d.name, &d.file);
        if may(seg) {
            continue;
        }
        lines.push(format!(
            "  - {} ({}): its definition was removed ({})",
            d.name,
            who(seg),
            d.file
        ));
        hold(&[seg]);
    }
    for (i, t) in new.tests.iter().enumerate() {
        // A test rebound to another target leaves the segment of what it
        // tested: that one must be open to this relock too.
        let was = old_tests
            .get(&test_key(t))
            .filter(|o| o.hash != t.hash)
            .and_then(|o| then.test_segment(segs, o));
        let seg = match now.test_segment(segs, t) {
            s if !may(s) => s,
            _ if !may(was) => was,
            _ => continue,
        };
        let line = fresh.test_lines.get(i).copied().unwrap_or(0);
        match old_tests.get(&test_key(t)) {
            Some(o) if o.hash == t.hash => continue,
            Some(o) => {
                let own_same = o.own.is_some() && o.own == t.own;
                let via = through(&t.reads);
                let how = if !own_same {
                    "changed".to_string()
                } else if via.is_empty() {
                    "what it tests changed".to_string()
                } else {
                    format!("changed through {}", ticks(&via))
                };
                lines.push(format!(
                    "  ~ test `{}` ({}): {how} ({}:{line})",
                    t.id,
                    who(seg),
                    t.file
                ));
            }
            None => lines.push(format!(
                "  + test `{}` ({}): added ({}:{line})",
                t.id,
                who(seg),
                t.file
            )),
        }
        hold(&[seg]);
    }
    for t in &old.tests {
        if new_tests.contains(&test_key(t)) {
            continue;
        }
        let seg = then.test_segment(segs, t);
        if may(seg) {
            continue;
        }
        lines.push(format!(
            "  - test `{}` ({}): removed ({})",
            t.id,
            who(seg),
            t.file
        ));
        hold(&[seg]);
    }
    // Files: added, removed, or with a rest that changed (or a spec change
    // nothing else explains).
    let explained: HashSet<&str> = {
        let mut e = HashSet::new();
        for d in &new.defs {
            if old_defs.get(&def_key(d)).is_none_or(|o| o.hash != d.hash) {
                e.insert(d.file.as_str());
            }
        }
        for t in &new.tests {
            if old_tests.get(&test_key(t)).is_none_or(|o| o.hash != t.hash) {
                e.insert(t.file.as_str());
            }
        }
        for d in old.defs.iter().filter(|d| !new_defs.contains(&def_key(d))) {
            e.insert(d.file.as_str());
        }
        for t in old
            .tests
            .iter()
            .filter(|t| !new_tests.contains(&test_key(t)))
        {
            e.insert(t.file.as_str());
        }
        e
    };
    let all_may = |segs: &[Option<&Segment>]| segs.iter().all(|s| may(*s));
    for f in &new.files {
        let what = match old.files.iter().find(|o| o.path == f.path) {
            None => Some("added"),
            Some(o) if o.spec == f.spec => None,
            Some(o) => {
                let rest_changed = o.rest.is_some() && o.rest != f.rest;
                (rest_changed || !explained.contains(f.path.as_str())).then_some(
                    "its file-level kept comments, unnamed elements or kept comments on tests changed",
                )
            }
        };
        let Some(what) = what else { continue };
        // Only a file that changed needs its segments (every test's).
        let seg = now.file_segments(segs, &f.path);
        if all_may(&seg) {
            continue;
        }
        let sign = if what == "added" { '+' } else { '~' };
        lines.push(format!("  {sign} {} ({}): {what}", f.path, who_all(&seg)));
        hold(&seg);
    }
    for f in &old.files {
        if new.files.iter().any(|n| n.path == f.path) {
            continue;
        }
        let seg = then.file_segments(segs, &f.path);
        if all_may(&seg) {
            continue;
        }
        lines.push(format!("  - {} ({}): removed", f.path, who_all(&seg)));
        hold(&seg);
    }
    if !lines.is_empty() {
        held.sort_by_key(|h| segs.list.iter().position(|s| &s.name == h));
        return Err(Refusal::Owned { lines, held });
    }

    // Nothing another agent holds changed. For an agent, the entries it
    // may change recomputed and every other one as the current lock has
    // it; without --as, the new lock.
    let mut out = new.clone();
    if agent.is_some() {
        out.roots = old.roots.clone();
        for f in &mut out.files {
            if let Some(o) = old
                .files
                .iter()
                .find(|o| o.path == f.path && o.spec == f.spec)
            {
                *f = o.clone();
            }
        }
        for d in &mut out.defs {
            if !may(now.def_segment(segs, &d.name, &d.file))
                && let Some(o) = old_defs.get(&def_key(d))
            {
                *d = (*o).clone();
            }
        }
        for t in &mut out.tests {
            if !may(now.test_segment(segs, t))
                && let Some(o) = old_tests.get(&test_key(t))
            {
                *t = (*o).clone();
            }
        }
    }
    // Each of the agent's segments it changes carries its claim's token,
    // or without a claim its owner's fence; one no one holds that it
    // changes loses its fence.
    out.fences = old.fences.clone();
    let changed = changed_segments(old, &out, segs);
    let mut open = Vec::new();
    for s in &segs.list {
        let touched = changed.contains(&Some(s.name.clone()));
        if is_mine(Some(s)) {
            match &s.claim {
                Some(c) => {
                    if touched
                        || old
                            .fences
                            .get(&s.name)
                            .is_some_and(|f| f.token != Some(c.token))
                    {
                        out.fences.insert(s.name.clone(), Fence::of(c));
                    }
                }
                None if touched => {
                    out.fences
                        .insert(s.name.clone(), Fence::owner(agent.unwrap_or_default()));
                }
                None => {}
            }
        } else if touched {
            out.fences.remove(&s.name);
            open.push(Some(s.name.clone()));
        }
    }
    if changed.contains(&None) {
        open.push(None);
    }
    Ok(Relocked {
        lock: out,
        open,
        gated: true,
    })
}

/// The segments whose entries differ between `old` and `new` (by name;
/// `None` for what no segment holds), in no order.
pub fn changed_segments(old: &Lock, new: &Lock, segs: &Segments) -> HashSet<Option<String>> {
    let layout = Layout::new(&[new, old]);
    differences(old, new)
        .iter()
        .flat_map(|t| layout.segments_of(segs, t))
        .map(|s| s.map(|s| s.name.clone()))
        .collect()
}

/// The fences a relock without `--as` writes where no segment is held to
/// gate it: `old`'s, but for the segments whose entries it changes, which
/// no claim fenced. Without `segs`, none.
pub fn coordinator_fences(
    old: &Lock,
    new: &Lock,
    segs: Option<&Segments>,
) -> std::collections::BTreeMap<String, Fence> {
    let Some(segs) = segs else {
        return Default::default();
    };
    let changed = changed_segments(old, new, segs);
    old.fences
        .iter()
        .filter(|(s, _)| !changed.contains(&Some((*s).clone())))
        .map(|(s, f)| (s.clone(), f.clone()))
        .collect()
}

/// `S, owned by O` or `S, held by H (claim T)`, and who to ask: what a
/// refused relock and verify's next line say about a segment another agent
/// holds.
fn whose(seg: &Segment) -> (String, String) {
    match (&seg.claim, &seg.owner) {
        (Some(c), _) => (
            format!("{}, held by {} (claim {})", seg.name, c.holder, c.token),
            c.holder.clone(),
        ),
        (None, Some(o)) => (format!("{}, owned by {o}", seg.name), o.clone()),
        (None, None) => (seg.name.clone(), String::new()),
    }
}

/// What a refused relock's last line, and verify's next line, tell an
/// agent to do about a change to segments others own: `S, owned by O:
/// ask O (…); don't relock it as someone else`, each segment and each
/// owner joined as `A, and B` and `O and P`.
pub fn ask(segments: &[(String, String)]) -> String {
    let named: Vec<&str> = segments.iter().map(|(s, _)| s.as_str()).collect();
    let mut owners: Vec<&str> = Vec::new();
    for (_, o) in segments {
        if !owners.contains(&o.as_str()) {
            owners.push(o);
        }
    }
    format!("{}: {}", named.join(", and "), ask_of(&owners))
}

/// `ask O (or report each test as `dispute ID: why`); don't relock it as
/// someone else`, the owners joined as `O and P`.
fn ask_of<S: AsRef<str>>(owners: &[S]) -> String {
    format!(
        "ask {} (or report each test as `dispute ID: why`); don't relock it as someone else",
        and_list(owners)
    )
}

/// What a refused relock prints on stderr, line by line: what it would
/// change, and what to do instead. `agent` is the agent it is `--as`, and
/// `lock` how the lock is named.
pub fn refusal_lines(
    refusal: &Refusal,
    segs: &Segments,
    agent: Option<&str>,
    lock: &str,
) -> Vec<String> {
    let name = agent.unwrap_or_default();
    let mine: Vec<&str> = segs
        .list
        .iter()
        .filter(|s| agent.is_some() && s.holder() == agent)
        .map(|s| s.name.as_str())
        .collect();
    match refusal {
        Refusal::Paths => Vec::new(),
        Refusal::MidEdit { lines, waits_on } => {
            let waits = subject(&mine, "waits", "wait");
            let mut out = vec![format!(
                "error: {name}'s relock would freeze what another segment is changing:"
            )];
            out.extend(lines.iter().map(|l| l.replace("LOCK", lock)));
            let theirs = and_list(waits_on);
            let is = if waits_on.len() == 1 { "is" } else { "are" };
            out.push(format!(
                "Its owner may be changing it now; relocking would freeze that unfinished change \
                 into yours. Relock after {theirs} {is} relocked, or stop and report \"{waits} on {theirs}\"."
            ));
            out.push("nothing was locked".to_string());
            out
        }
        Refusal::Owned { lines, held } => {
            let how = match agent {
                Some(a) => format!("as {a}"),
                None => "without --as".to_string(),
            };
            let mut out = vec![format!(
                "error: this relock, {how}, changes what others own, so nothing was locked:"
            )];
            out.extend(lines.iter().cloned());
            for h in held {
                if let Some(seg) = segs.list.iter().find(|s| &s.name == h) {
                    out.push(format!("this changes {}", ask(&[whose(seg)])));
                }
            }
            out
        }
    }
}

/// The line a relock by `agent` ends with: the segments it holds, and
/// the open ones it changed (`relocked segment cart, segment tax (no
/// owner) and what no segment holds as agent-b; every other entry is
/// copied from stoic.lock`).
pub fn relocked_line(segs: &Segments, agent: &str, open: &[Option<String>], lock: &str) -> String {
    let mine: Vec<&str> = segs
        .owned_by(agent)
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    let mut parts: Vec<String> = Vec::new();
    match mine.as_slice() {
        [] => {}
        [one] => parts.push(format!("segment {one}")),
        many => parts.push(format!("segments {}", and_list(many))),
    }
    for o in open {
        parts.push(match o {
            Some(s) => format!("segment {s} (no owner)"),
            None => "what no segment holds".to_string(),
        });
    }
    let parts = if parts.is_empty() {
        "nothing".to_string()
    } else {
        and_list(&parts)
    };
    format!("relocked {parts} as {agent}; every other entry is copied from {lock}")
}

// ---------------------------------------------------------------- fences

/// What `stoic verify --against REF` finds about fences: the STALE and
/// SCOPE lines (without their tag), how many of each, the segments changed
/// without their owner (each with the owner, for verify's next line), and
/// an error when the lock has a claim's fence but there is no claims
/// branch to check it with.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Fencing {
    pub lines: Vec<(&'static str, String)>,
    pub stale: usize,
    /// What each STALE line says to report (`my claim 1 on billing was
    /// taken over`), for verify's next line.
    pub stale_reports: Vec<String>,
    /// `(S, H)` for each STALE line: its segment, and the holder of the
    /// claim it was relocked under, for the take-over verify's next line names.
    pub stale_claims: Vec<(String, String)>,
    pub scope: usize,
    /// `(S, owned by O, O)` for each segment an owner's SCOPE line names.
    pub asks: Vec<(String, String)>,
    pub error: Option<String>,
}

/// Check that every segment whose entries differ between `trusted` (the
/// lock in `against`) and `working` was changed by who may: a segment with
/// an owner and no claim by a relock as its owner (its owner's fence), and
/// when claims are in use (the claims branch exists), every other one by
/// its live claim. `segs` says who owns what (as `against` has it).
pub fn fencing(trusted: &Lock, working: &Lock, segs: &Segments, against: &str) -> Fencing {
    let mut out = Fencing::default();
    let claim_fenced = |l: &Lock| l.fences.values().any(|f| f.token.is_some());
    if !segs.claims && (claim_fenced(trusted) || claim_fenced(working)) {
        out.error = Some(format!(
            "the lock has fences, but there is no {} branch to check them against \
             (fetch it: git fetch origin {})",
            crate::claims::BRANCH,
            crate::claims::BRANCH
        ));
    }
    let layout = Layout::new(&[working, trusted]);
    // What changed, by segment, in stoic.segments' order and then none.
    let mut groups: Vec<(Option<&Segment>, Vec<String>)> = Vec::new();
    for t in differences(trusted, working) {
        let name = match &t {
            Thing::Def(_, n) | Thing::Test(_, n) | Thing::Rest(n) => n.clone(),
        };
        for s in layout.segments_of(segs, &t) {
            match groups.iter_mut().find(|(g, _)| same(*g, s)) {
                Some((_, items)) => {
                    if !items.contains(&name) {
                        items.push(name.clone());
                    }
                }
                None => groups.push((s, vec![name.clone()])),
            }
        }
    }
    groups.sort_by_key(|(s, _)| segs.rank(*s));
    for (seg, items) in groups {
        let items = items.join(", ");
        // A segment its owner holds: only its owner's relock changes it.
        if let Some(seg) = seg
            && seg.claim.is_none()
            && let Some(owner) = &seg.owner
        {
            let s = &seg.name;
            let why = match working.fences.get(s) {
                Some(f) if f.holder == *owner => continue,
                Some(f) => format!(
                    "{items} changed since {against}, relocked as {}, but its owner is {owner}",
                    f.holder
                ),
                None => format!(
                    "{items} changed since {against}, but no relock as its owner {owner} made \
                     the change"
                ),
            };
            let (named, who) = whose(seg);
            out.scope += 1;
            out.lines.push((
                "SCOPE",
                format!("segment {s}: {why}; {}.", ask_of(&[owner])),
            ));
            out.asks.push((named, who));
            continue;
        }
        // The rest is fenced by claims, when they are in use.
        if !segs.claims {
            continue;
        }
        let Some(seg) = seg else {
            out.scope += 1;
            out.lines.push((
                "SCOPE",
                format!(
                    "no segment: {items} changed since {against}, and no claim can fence what no \
                     segment holds; undo the change, or stop and report \"{items} changed outside \
                     every segment\"."
                ),
            ));
            continue;
        };
        let s = &seg.name;
        let Some((fence, token)) = working.fences.get(s).and_then(|f| f.token.map(|t| (f, t)))
        else {
            out.scope += 1;
            out.lines.push((
                "SCOPE",
                format!(
                    "segment {s}: {items} changed since {against}, but no claim on {s} fences them \
                     (it was relocked without one); undo the change, or stop and report \"{s} \
                     changed without a claim\"."
                ),
            ));
            continue;
        };
        let (why, gone) = match (trusted.fences.get(s), &seg.claim) {
            (Some(base), _) if base.token.is_some_and(|b| b > token) => (
                format!(
                    "{against}'s lock is already at claim {} ({})",
                    base.token.unwrap_or_default(),
                    base.holder
                ),
                false,
            ),
            (_, None) => (
                format!("{s} isn't claimed now (the claim was released)"),
                true,
            ),
            (_, Some(c)) if c.token != token => (
                format!("claim {} ({}) has taken {s} over", c.token, c.holder),
                false,
            ),
            _ => continue,
        };
        out.stale += 1;
        let report = if gone { "is gone" } else { "was taken over" };
        let report = format!("my claim {token} on {s} {report}");
        out.lines.push((
            "STALE",
            format!(
                "segment {s}: relocked under claim {token} ({}), but {why}; these {s} changes \
                 can't merge. Stop and report \"{report}\".",
                fence.holder
            ),
        ));
        out.stale_reports.push(report);
        out.stale_claims.push((s.clone(), fence.holder.clone()));
    }
    out
}

/// What changed in who owns what between `then` (stoic.segments at REF)
/// and `now`: each change, for its DRIFT line, and the elements they name,
/// for its attribution. Nothing when they say the same.
pub fn ownership_changes(then: &Segments, now: &Segments) -> (Vec<String>, Vec<String>) {
    let mut changes = Vec::new();
    let mut named: Vec<String> = Vec::new();
    let name = |elements: &[String], named: &mut Vec<String>| {
        for e in elements {
            if !named.contains(e) {
                named.push(e.clone());
            }
        }
    };
    let owner = |s: &Segment| s.owner.clone().unwrap_or_else(|| "none".to_string());
    for t in &then.list {
        let Some(n) = now.list.iter().find(|n| n.name == t.name) else {
            changes.push(match &t.owner {
                Some(o) => format!("{} removed (owned by {o})", t.name),
                None => format!("{} removed (no owner)", t.name),
            });
            name(&t.elements, &mut named);
            continue;
        };
        if t.owner != n.owner {
            changes.push(format!(
                "{}'s owner changed from {} to {}",
                t.name,
                owner(t),
                owner(n)
            ));
            name(&n.elements, &mut named);
        }
        let lost: Vec<String> = t
            .elements
            .iter()
            .filter(|e| !n.elements.contains(e))
            .cloned()
            .collect();
        let gained: Vec<String> = n
            .elements
            .iter()
            .filter(|e| !t.elements.contains(e))
            .cloned()
            .collect();
        if !lost.is_empty() {
            changes.push(format!("{} lost {}", t.name, lost.join(", ")));
            name(&lost, &mut named);
        }
        if !gained.is_empty() {
            changes.push(format!("{} gained {}", t.name, gained.join(", ")));
            name(&gained, &mut named);
        }
    }
    for n in now
        .list
        .iter()
        .filter(|n| !then.list.iter().any(|t| t.name == n.name))
    {
        // A line listing only elements held before it holds nothing.
        let owner = match &n.owner {
            Some(o) => format!("owned by {o}"),
            None => "no owner".to_string(),
        };
        changes.push(if n.elements.is_empty() {
            format!("{} added, {owner}, holding nothing", n.name)
        } else {
            format!("{} added, {owner}: {}", n.name, n.elements.join(" "))
        });
        name(&n.elements, &mut named);
    }
    (changes, named)
}

// ---------------------------------------------------------------- brief

/// The rule `stoic brief --as agent` adds to the contract: what the agent
/// owns, and every other element, which it must not change. `unassigned`
/// are the briefed files' top-level definitions in no segment; with
/// `relock`, how it relocks.
pub fn brief_rule(segs: &Segments, agent: &str, unassigned: &[String], relock: bool) -> String {
    let ticks =
        |names: &[String]| and_list(&names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>());
    let mine = segs.owned_by(agent);
    let owned: Vec<String> = mine.iter().flat_map(|s| s.elements.clone()).collect();
    let mut rule = match mine.as_slice() {
        [] => format!(
            "**You are {agent}, and you own no segment:** every element is someone else's: "
        ),
        _ => {
            let names: Vec<&str> = mine.iter().map(|s| s.name.as_str()).collect();
            let segments = if names.len() == 1 {
                format!("segment {}", names[0])
            } else {
                format!("segments {}", and_list(&names))
            };
            let elements = if owned.len() == 1 {
                format!("the element {} and its tests", ticks(&owned))
            } else {
                format!("the elements {} and their tests", ticks(&owned))
            };
            format!(
                "**You are {agent}, and you own {segments}:** {elements}. Every other element is someone else's: "
            )
        }
    };
    let mut others: Vec<String> = segs
        .list
        .iter()
        .filter(|s| s.holder() != Some(agent) && !s.elements.is_empty())
        .map(|s| format!("{} ({})", ticks(&s.elements), who(Some(s))))
        .collect();
    let loose: Vec<String> = unassigned
        .iter()
        .filter(|u| segs.of_top(u).is_none())
        .cloned()
        .collect();
    if !loose.is_empty() {
        others.push(format!("{} (no segment)", ticks(&loose)));
    }
    rule.push_str(
        "don't change it or its tests, even when one of them fails (fix your code so it passes, \
         or report the test's ID and owner)",
    );
    if others.is_empty() {
        rule.push('.');
    } else {
        rule.push_str(&format!(": {}.", others.join("; ")));
    }
    if relock {
        rule.push_str(&format!(
            " Relock with `stoic lock … --as {agent}`; it refuses any change to what others own."
        ));
    }
    // What a claim it holds means for it: a takeover fences it out.
    let held: Vec<String> = mine
        .iter()
        .filter_map(|s| {
            s.claim
                .as_ref()
                .map(|c| format!("{} under claim {}", s.name, c.token))
        })
        .collect();
    if !held.is_empty() {
        let (it, its) = if held.len() == 1 {
            ("it", "its")
        } else {
            ("one of them", "its")
        };
        rule.push_str(&format!(
            " You hold {}; if verify reports STALE for {it}, {its} claim was taken over: stop and report that.",
            and_list(&held)
        ));
    }
    rule
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_segments_with_owners_and_comments() {
        let (segs, problems) = Segments::read(
            "# who owns what\nbilling @agent-a: money, tax\n\ncart: cart # mine\n",
            None,
        );
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            segs.list,
            vec![
                Segment {
                    name: "billing".into(),
                    owner: Some("agent-a".into()),
                    elements: vec!["money".into(), "tax".into()],
                    line: 2,
                    claim: None,
                },
                Segment {
                    name: "cart".into(),
                    owner: None,
                    elements: vec!["cart".into()],
                    line: 4,
                    claim: None,
                },
            ]
        );
        assert_eq!(segs.owners(), vec!["agent-a"]);
        assert_eq!(segs.of_top("tax").map(|s| s.line), Some(2));
    }

    #[test]
    fn problems_name_their_line() {
        let lock = Lock {
            defs: vec![
                LockedDef {
                    name: "money".into(),
                    file: "a.stoic".into(),
                    ..Default::default()
                },
                LockedDef {
                    name: "p".into(),
                    file: "a.stoic".into(),
                    top: Some("money".into()),
                    ..Default::default()
                },
            ],
            tests: vec![LockedTest {
                id: "t".into(),
                file: "a.stoic".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let known = Known::of(&[&lock]);
        let text = "a: money\nb: money p t x\noops\na: y\nbad name: z\nc @: z\nd @x y: z\n";
        let (_, problems) = Segments::read(text, Some(&known));
        let lines: Vec<String> = problems.iter().map(|(l, m)| format!("{l}: {m}")).collect();
        assert_eq!(
            lines,
            vec![
                "2: `money` is in both a (line 1) and b (line 2); an element belongs to one segment",
                "2: `p` is nested in `money`; list top-level elements (nested ones follow their parent)",
                "2: `t` is a test; a test belongs to the segment of what it tests",
                "2: no locked file defines `x`",
                "3: expected `segment: element names` or `segment @owner: element names`",
                "4: segment `a` is also on line 1",
                "5: `bad name` isn't a segment name; use letters, digits, -, _ and .",
                "6: `@` needs an owner's name after it; use letters, digits, -, _ and .",
                "7: `x y` isn't an owner name; use letters, digits, -, _ and .",
            ]
        );
    }

    #[test]
    fn a_test_rebound_out_of_an_owned_segment_is_scope() {
        let (segs, _) = Segments::read("rules @product: refund\n", None);
        let def = |name: &str, file: &str| LockedDef {
            name: name.into(),
            file: file.into(),
            hash: name.into(),
            ..Default::default()
        };
        let test = |target: &str, hash: &str| LockedTest {
            id: "refund_window".into(),
            file: "rules.stoic".into(),
            target: Some(target.into()),
            hash: hash.into(),
            ..Default::default()
        };
        let lock = |t: LockedTest| Lock {
            defs: vec![def("checkout", "app.stoic"), def("refund", "rules.stoic")],
            tests: vec![t],
            ..Default::default()
        };
        let trusted = lock(test("refund", "a"));
        let working = lock(test("checkout", "b"));
        let f = fencing(&trusted, &working, &segs, "main");
        assert_eq!(f.scope, 1, "{:?}", f.lines);
        assert!(
            f.lines[0]
                .1
                .starts_with("segment rules: refund_window changed since main")
        );
        let layout = Layout::new(&[&working, &trusted]);
        let about = vec![Thing::Test("rules.stoic".into(), "refund_window".into())];
        assert_eq!(
            layout.suffix(&segs, &about),
            "(segment rules, and no segment)"
        );
    }

    #[test]
    fn a_spec_change_no_entry_explains_is_the_files_rest() {
        let (segs, _) = Segments::read("rules @product: refund\n", None);
        let lock = |spec: &str| Lock {
            files: vec![crate::lock::LockedFile {
                path: "rules.stoic".into(),
                spec: spec.into(),
                rest: Some("r".into()),
            }],
            defs: vec![LockedDef {
                name: "refund".into(),
                file: "rules.stoic".into(),
                hash: "d".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let (trusted, working) = (lock("a"), lock("b"));
        assert_eq!(
            differences(&trusted, &working),
            vec![Thing::Rest("rules.stoic".into())]
        );
        let f = fencing(&trusted, &working, &segs, "main");
        assert_eq!(f.scope, 1, "{:?}", f.lines);
        assert!(differences(&trusted, &trusted).is_empty());
    }

    #[test]
    fn suffixes_name_each_segment_once_in_file_order() {
        let (segs, _) = Segments::read("b: y\na: x\n", None);
        let lock = Lock {
            defs: ["x", "y", "z"]
                .iter()
                .map(|n| LockedDef {
                    name: n.to_string(),
                    file: "f.stoic".into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let layout = Layout::new(&[&lock]);
        let def = |n: &str| Thing::Def("f.stoic".into(), n.into());
        assert_eq!(layout.suffix(&segs, &vec![def("x")]), "(segment a)");
        assert_eq!(
            layout.suffix(&segs, &vec![def("x"), def("y"), def("x")]),
            "(segments b, a)"
        );
        assert_eq!(layout.suffix(&segs, &vec![def("z")]), "(no segment)");
        assert_eq!(
            layout.suffix(&segs, &vec![def("z"), def("x")]),
            "(segment a, and no segment)"
        );
        assert_eq!(layout.suffix(&segs, &Vec::new()), "(no segment)");
    }
}
