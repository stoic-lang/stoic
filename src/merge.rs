//! `stoic merge-lock`: a 3-way merge of two locks by key, git's merge driver
//! for `stoic.lock`, and the check that finds write skew once the specs are
//! merged (docs/design/ENFORCEMENT.md P4; docs/research/02 §3.5).
//!
//! The lock is derived from the specs, so a merge of two is a starting
//! point, never trusted as it is. [`merge`] works on the JSON, so a field
//! this module doesn't name (`fences`) still merges, by its keys, as long as
//! [`Lock`] writes it. [`combination`] recomputes: a test whose hash neither
//! side locked changed only when both sides were combined, and nobody
//! verified it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::lock::{Lock, LockedTest, TestLines, Thing};
use crate::resolve::FsLoader;
use crate::segments::{self, Layout, Segments};
use crate::span::LineIndex;

/// What a conflict is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    File(String),
    Def {
        file: String,
        name: String,
    },
    Test {
        file: String,
        id: String,
    },
    /// A key of another field that is an object (`fences`).
    Entry {
        field: String,
        key: String,
    },
    /// A field merged whole (`version`, `roots`).
    Field(String),
}

/// How the two sides changed an entry, differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Both,
    AddedBoth,
    RemovedOurs,
    RemovedTheirs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub what: What,
    pub how: How,
}

impl std::fmt::Display for What {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            What::File(p) => write!(f, "file {p}"),
            What::Def { file, name } => write!(f, "definition `{name}` ({file})"),
            What::Test { id, .. } => write!(f, "test `{id}`"),
            What::Entry { field, key } => write!(f, "{field} entry `{key}`"),
            What::Field(name) => write!(f, "field `{name}`"),
        }
    }
}

impl std::fmt::Display for How {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            How::Both => "changed on both sides",
            How::AddedBoth => "added on both sides",
            How::RemovedOurs => "removed on ours, changed on theirs",
            How::RemovedTheirs => "changed on ours, removed on theirs",
        })
    }
}

/// A merge, written or not.
#[derive(Debug)]
pub struct Merged {
    pub lock: Lock,
    /// What `stoic lock` would write for `lock`.
    pub text: String,
    /// Files first, then definitions, tests and other fields, each in lock
    /// order. Our side of each is in `lock`.
    pub conflicts: Vec<Conflict>,
    /// Entries each side changed against the base.
    pub ours_changed: usize,
    pub theirs_changed: usize,
    /// Top-level fields merged that [`Lock`] doesn't write, so they're left
    /// out.
    pub dropped: Vec<String>,
}

/// One side of a merge, read: `Err` says why it isn't a lock. `empty_ok`
/// lets an empty text stand for a lock with nothing in it (git's BASE when
/// both sides added the file).
pub fn read_side(text: &str, empty_ok: bool) -> Result<Value, String> {
    if empty_ok && text.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    // Read as a lock where it is (`from_value` would need a copy).
    Lock::deserialize(&v).map_err(|e| e.to_string())?;
    for field in LISTS {
        let mut seen = HashSet::new();
        for e in v[field].as_array().into_iter().flatten() {
            if let Some(k) = key_of(field, e)
                && !seen.insert(k)
            {
                return Err(format!("it has {} twice", what_of(field, e)));
            }
        }
    }
    Ok(v)
}

/// The lists merged by a key of their entries, `files` first: definitions
/// and tests are ordered by it.
const LISTS: [&str; 3] = ["files", "defs", "tests"];

fn text(e: &Value, k: &str) -> String {
    e[k].as_str().unwrap_or("").to_string()
}

fn key_of(field: &str, e: &Value) -> Option<String> {
    match field {
        "files" => Some(text(e, "path")),
        "defs" => Some(format!(
            "{}\0{}\0{}",
            text(e, "file"),
            text(e, "top"),
            text(e, "name")
        )),
        "tests" => Some(text(e, "id")),
        _ => None,
    }
}

fn what_of(field: &str, e: &Value) -> What {
    match field {
        "files" => What::File(text(e, "path")),
        "defs" => What::Def {
            file: text(e, "file"),
            name: text(e, "name"),
        },
        _ => What::Test {
            file: text(e, "file"),
            id: text(e, "id"),
        },
    }
}

/// The 3-way rule for one entry: what the merge holds, and the conflict if
/// both sides changed it differently (our side is kept).
fn pick<'a>(
    b: Option<&'a Value>,
    o: Option<&'a Value>,
    t: Option<&'a Value>,
) -> (Option<&'a Value>, Option<How>) {
    if o == t {
        (o, None)
    } else if o == b {
        (t, None)
    } else if t == b {
        (o, None)
    } else {
        let how = match (b, o, t) {
            (None, _, _) => How::AddedBoth,
            (Some(_), None, _) => How::RemovedOurs,
            (Some(_), _, None) => How::RemovedTheirs,
            _ => How::Both,
        };
        (o, Some(how))
    }
}

/// Counts and conflicts gathered while merging.
#[derive(Default)]
struct Tally {
    ours: usize,
    theirs: usize,
    /// Each with where it sorts: its field's rank, then its place in the
    /// merged list (or after it).
    conflicts: Vec<((usize, usize), Conflict)>,
}

impl Tally {
    fn count(&mut self, b: Option<&Value>, o: Option<&Value>, t: Option<&Value>) {
        self.ours += usize::from(o != b);
        self.theirs += usize::from(t != b);
    }
}

/// Merge one keyed list. With `files` (the merged files' paths, in order),
/// entries are grouped by their file in that order, and within a file
/// theirs' own go after the entry before them in theirs of that file.
fn merge_list<'a>(
    field: &str,
    rank: usize,
    sides: [&'a Value; 3],
    files: Option<&[String]>,
    tally: &mut Tally,
) -> Vec<Value> {
    // Entries are borrowed from the sides; only the merged ones are copied.
    let list = |v: &'a Value| -> &'a [Value] { v[field].as_array().map_or(&[], Vec::as_slice) };
    let [base, ours, theirs] = sides.map(list);
    let keyed = |l: &'a [Value]| -> HashMap<String, &'a Value> {
        l.iter()
            .filter_map(|e| Some((key_of(field, e)?, e)))
            .collect()
    };
    let (bm, om, tm) = (keyed(base), keyed(ours), keyed(theirs));
    let file_of = |e: &Value| text(e, "file");
    let mut keys: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for e in ours.iter().chain(theirs).chain(base) {
        if let Some(k) = key_of(field, e)
            && seen.insert(k.clone())
        {
            keys.push(k);
        }
    }
    let mut result: HashMap<String, &Value> = HashMap::new();
    let mut pending: Vec<(String, Conflict)> = Vec::new();
    for k in &keys {
        let (b, o, t) = (bm.get(k).copied(), om.get(k).copied(), tm.get(k).copied());
        tally.count(b, o, t);
        let (kept, how) = pick(b, o, t);
        if let Some(how) = how {
            let any = o.or(t).or(b).expect("a key is on some side");
            pending.push((
                k.clone(),
                Conflict {
                    what: what_of(field, any),
                    how,
                },
            ));
        }
        if let Some(v) = kept {
            result.insert(k.clone(), v);
        }
    }
    // Ours' order, then each of theirs' own after the entry before it in
    // theirs (of the same file, when grouped).
    let mut order: Vec<String> = ours
        .iter()
        .filter_map(|e| key_of(field, e))
        .filter(|k| result.contains_key(k))
        .collect();
    let mut ordered: HashSet<String> = order.iter().cloned().collect();
    for (i, e) in theirs.iter().enumerate() {
        let Some(k) = key_of(field, e) else { continue };
        if !result.contains_key(&k) || ordered.contains(&k) {
            continue;
        }
        ordered.insert(k.clone());
        let at = theirs[..i]
            .iter()
            .rev()
            .filter(|p| files.is_none() || file_of(p) == file_of(e))
            .filter_map(|p| key_of(field, p))
            .find_map(|p| order.iter().position(|o| *o == p))
            .map_or(0, |p| p + 1);
        order.insert(at, k);
    }
    let mut out: Vec<Value> = order
        .iter()
        .map(|k| result.remove(k).expect("in the result").clone())
        .collect();
    if let Some(files) = files {
        // Each file's place: the first, if it's listed twice.
        let mut place: HashMap<&str, usize> = HashMap::new();
        for (i, p) in files.iter().enumerate() {
            place.entry(p.as_str()).or_insert(i);
        }
        out.sort_by_cached_key(|e| {
            place
                .get(file_of(e).as_str())
                .copied()
                .unwrap_or(usize::MAX)
        });
    } else if field == "files" {
        let sorted = |l: &[Value]| {
            l.windows(2)
                .all(|w| Path::new(&text(&w[0], "path")) <= Path::new(&text(&w[1], "path")))
        };
        if sorted(ours) && sorted(theirs) {
            out.sort_by(|a, b| Path::new(&text(a, "path")).cmp(Path::new(&text(b, "path"))));
        }
    }
    for (k, c) in pending {
        let place = out
            .iter()
            .position(|e| key_of(field, e).as_deref() == Some(&k))
            .unwrap_or(usize::MAX);
        tally.conflicts.push(((rank, place), c));
    }
    out
}

/// Merge `ours` and `theirs`, each read with [`read_side`], against `base`.
pub fn merge(base: &Value, ours: &Value, theirs: &Value) -> Result<Merged, String> {
    let mut tally = Tally::default();
    let mut out = Map::new();
    let files = merge_list("files", 0, [base, ours, theirs], None, &mut tally);
    let paths: Vec<String> = files.iter().map(|f| text(f, "path")).collect();
    // Every top-level field, in ours' order, then theirs', then base's.
    let mut fields: Vec<String> = Vec::new();
    for side in [ours, theirs, base] {
        for k in side.as_object().into_iter().flat_map(|m| m.keys()) {
            if !fields.contains(k) {
                fields.push(k.clone());
            }
        }
    }
    for (i, field) in fields.iter().enumerate() {
        let rank = 3 + i;
        let merged = match field.as_str() {
            "files" => Some(Value::Array(files.clone())),
            "defs" => Some(Value::Array(merge_list(
                "defs",
                1,
                [base, ours, theirs],
                Some(&paths),
                &mut tally,
            ))),
            "tests" => Some(Value::Array(merge_list(
                "tests",
                2,
                [base, ours, theirs],
                Some(&paths),
                &mut tally,
            ))),
            _ => merge_field(field, rank, [base, ours, theirs], &mut tally),
        };
        if let Some(v) = merged {
            out.insert(field.clone(), v);
        }
    }
    let out = Value::Object(out);
    let lock = Lock::deserialize(&out).map_err(|e| format!("the merge isn't a lock: {e}"))?;
    let text = serde_json::to_string_pretty(&lock).expect("json") + "\n";
    // The fields the lock writes, read back from what it writes (rather
    // than from another copy of it all).
    let written: HashMap<String, serde::de::IgnoredAny> =
        serde_json::from_str(&text).expect("json");
    let empty = |v: &Value| match v {
        Value::Null => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    };
    let dropped = out
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| !written.contains_key(k.as_str()) && !empty(v))
        .map(|(k, _)| k.clone())
        .collect();
    tally.conflicts.sort_by_key(|(at, _)| *at);
    Ok(Merged {
        text,
        lock,
        conflicts: tally.conflicts.into_iter().map(|(_, c)| c).collect(),
        ours_changed: tally.ours,
        theirs_changed: tally.theirs,
        dropped,
    })
}

/// A field other than the keyed lists: by its keys when it is an object on
/// each side that has it (`fences`, by segment), else whole.
fn merge_field(field: &str, rank: usize, sides: [&Value; 3], tally: &mut Tally) -> Option<Value> {
    let [b, o, t] = sides.map(|s| s.get(field));
    let present: Vec<&Value> = [b, o, t].into_iter().flatten().collect();
    if !present.is_empty() && present.iter().all(|v| v.is_object()) {
        let obj = |v: Option<&Value>| v.and_then(Value::as_object).cloned().unwrap_or_default();
        let (bm, om, tm) = (obj(b), obj(o), obj(t));
        let mut out = Map::new();
        let mut keys: Vec<&String> = Vec::new();
        for k in om.keys().chain(tm.keys()).chain(bm.keys()) {
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        for (i, k) in keys.into_iter().enumerate() {
            let (vb, vo, vt) = (bm.get(k), om.get(k), tm.get(k));
            tally.count(vb, vo, vt);
            let (kept, how) = pick(vb, vo, vt);
            if let Some(how) = how {
                tally.conflicts.push((
                    (rank, i),
                    Conflict {
                        what: What::Entry {
                            field: field.to_string(),
                            key: k.clone(),
                        },
                        how,
                    },
                ));
            }
            if let Some(v) = kept {
                out.insert(k.clone(), v.clone());
            }
        }
        // Removed on both sides (or kept removed): the field is gone too.
        return (o.is_some() || t.is_some() || !out.is_empty()).then_some(Value::Object(out));
    }
    tally.count(b, o, t);
    let (kept, how) = pick(b, o, t);
    if let Some(how) = how {
        tally.conflicts.push((
            (rank, 0),
            Conflict {
                what: What::Field(field.to_string()),
                how,
            },
        ));
    }
    kept.cloned()
}

// ---------------------------------------------------------------- combination

/// How a test changed only in combination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skew {
    /// Its own part is as a side locked it: what it tests changed.
    Target,
    /// Its own part is as neither side locked it.
    Changed,
    /// Neither side has it.
    New,
}

/// A test whose recomputed hash neither side locked.
#[derive(Debug, Clone, PartialEq)]
pub struct Combined {
    pub test: LockedTest,
    /// 1-based, where it is written now.
    pub line: usize,
    pub how: Skew,
    /// Its target and the definitions it reads whose hash neither side
    /// locked either, target first, then reads in order.
    pub through: Vec<String>,
}

/// The tests of `now` (recomputed from the merged specs, written at
/// `lines`) whose hash neither `ours` nor `theirs` locked.
pub fn combination(now: &Lock, lines: &[TestLines], ours: &Lock, theirs: &Lock) -> Vec<Combined> {
    let tests = |l: &Lock| -> HashMap<String, LockedTest> {
        l.tests.iter().map(|t| (t.id.clone(), t.clone())).collect()
    };
    let (ot, tt) = (tests(ours), tests(theirs));
    // A definition's hash, by name, as each side locked it.
    let def_locked = |name: &str, hash: &str| {
        [ours, theirs]
            .iter()
            .any(|l| l.defs.iter().any(|d| d.name == name && d.hash == hash))
    };
    let mut out = Vec::new();
    for (i, t) in now.tests.iter().enumerate() {
        let sides: Vec<&LockedTest> = [ot.get(&t.id), tt.get(&t.id)]
            .into_iter()
            .flatten()
            .collect();
        if sides.iter().any(|s| s.hash == t.hash) {
            continue;
        }
        let how = if sides.is_empty() {
            Skew::New
        } else if t.own.is_some() && sides.iter().any(|s| s.own == t.own) {
            Skew::Target
        } else {
            Skew::Changed
        };
        let mut through = Vec::new();
        for name in t.target.iter().chain(&t.reads) {
            let def = now
                .defs
                .iter()
                .find(|d| d.name == *name && d.file == t.file)
                .or_else(|| now.defs.iter().find(|d| d.name == *name));
            if let Some(d) = def
                && !def_locked(&d.name, &d.hash)
                && !through.contains(name)
            {
                through.push(name.clone());
            }
        }
        out.push(Combined {
            test: t.clone(),
            line: lines.get(i).map_or(0, |l| l.test),
            how,
            through,
        });
    }
    out
}

// ---------------------------------------------------------------- the command

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn lock_dir(lock: &Path) -> PathBuf {
    lock.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// stoic.segments beside `lock`, if it is there and reads cleanly.
fn segments_of(lock: &Path) -> Option<Segments> {
    segments::load(lock, None).ok().flatten()
}

/// What a relock of the entries in `segs` should say: `(its owner: stoic
/// lock … --as OWNER)`, the owner filled in when they have one. A relock
/// without --as can't change what an owner holds, and an owner's relock
/// changes what no one owns too; when no entry has an owner, any relock
/// may: `(stoic lock …)`.
fn relock_hint(
    segs: Option<&Segments>,
    found: &[Option<&segments::Segment>],
    lock: &Lock,
    path: &Path,
    whose: &str,
) -> String {
    let relock = crate::coverage::relock_command(lock, path);
    let Some(_) = segs else {
        return format!("({relock})");
    };
    let mut owners: Vec<&str> = Vec::new();
    for o in found
        .iter()
        .filter_map(|s| s.and_then(|s| s.owner.as_deref()))
    {
        if !owners.contains(&o) {
            owners.push(o);
        }
    }
    let owner = match owners.as_slice() {
        [] => return format!("({relock})"),
        [o] => o.to_string(),
        _ => "OWNER".to_string(),
    };
    format!("({whose} owner: {relock} --as {owner})")
}

/// `stoic merge-lock BASE OURS THEIRS [PATH]`: the exit status.
pub fn merge_cmd(base: &Path, ours: &Path, theirs: &Path, path: Option<&Path>) -> u8 {
    let path = path.unwrap_or(ours);
    let read = |p: &Path, empty_ok: bool| -> Result<Value, String> {
        let text = std::fs::read_to_string(p)
            .map_err(|e| format!("error: can't read {}: {e}; nothing was merged", p.display()))?;
        read_side(&text, empty_ok).map_err(|why| {
            format!(
                "error: {} isn't a lock: {why}; nothing was merged",
                p.display()
            )
        })
    };
    let sides = read(base, true).and_then(|b| Ok((b, read(ours, false)?, read(theirs, false)?)));
    let (b, o, t) = match sides {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let merged = match merge(&b, &o, &t) {
        Ok(m) => m,
        Err(e) => {
            eprintln!(
                "error: can't merge {}: {e}; nothing was merged",
                path.display()
            );
            return 1;
        }
    };
    for f in &merged.dropped {
        eprintln!(
            "warning: {}: this stoic doesn't know the lock field `{f}`; the merge leaves it out",
            path.display()
        );
    }
    if let Err(e) = crate::lock::write_atomic(ours, &merged.text) {
        eprintln!("error: can't write {}: {e}", ours.display());
        return 1;
    }
    let p = path.display();
    if merged.conflicts.is_empty() {
        println!(
            "merged {p} by key: {}, with {} changed on ours and {} on theirs",
            plural(merged.lock.tests.len(), "test", "tests"),
            plural(merged.ours_changed, "entry", "entries"),
            merged.theirs_changed
        );
        let lock = if path == Path::new("stoic.lock") {
            String::new()
        } else {
            format!(" --lock {p}")
        };
        println!(
            "next: once the specs are merged too, stoic merge-lock --check{lock} finds the tests \
             whose merged hash neither side locked"
        );
        return 0;
    }
    // Whose each conflict is, from every side's layout.
    let locks: Vec<Lock> = [&o, &t, &b]
        .iter()
        .map(|v| Lock::deserialize(*v).unwrap_or_default())
        .collect();
    let mut all: Vec<&Lock> = vec![&merged.lock];
    all.extend(locks.iter());
    let layout = Layout::new(&all);
    let segs = segments_of(path);
    // A file's rest can be in several segments (all its tests'); a conflict
    // line names the first, as the relock hint does.
    let seg_of = |c: &Conflict| -> Option<&segments::Segment> {
        let segs = segs.as_ref()?;
        match &c.what {
            What::File(f) => first_segment(layout.segments_of(segs, &Thing::Rest(f.clone()))),
            What::Def { file, name } => {
                first_segment(layout.segments_of(segs, &Thing::Def(file.clone(), name.clone())))
            }
            What::Test { file, id } => {
                first_segment(layout.segments_of(segs, &Thing::Test(file.clone(), id.clone())))
            }
            What::Entry { field, key } if field == "fences" => {
                segs.list.iter().find(|s| s.name == *key)
            }
            _ => None,
        }
    };
    eprintln!(
        "error: can't merge {p} cleanly: {} changed on both sides, differently:",
        plural(merged.conflicts.len(), "entry", "entries")
    );
    let mut found = Vec::new();
    for c in &merged.conflicts {
        let s = seg_of(c);
        found.push(s);
        match &segs {
            Some(_) => eprintln!("  {} ({}): {}", c.what, segments::who(s), c.how),
            None => eprintln!("  {}: {}", c.what, c.how),
        }
    }
    eprintln!(
        "{p} keeps our side of each, so it parses, but no one locked these merged. Merge the \
         specs first, then relock what conflicts {}; don't pick a side by editing {p}.",
        relock_hint(segs.as_ref(), &found, &merged.lock, path, "its")
    );
    1
}

/// Print `diags` of `file` (shown as `name`), as compiling does.
fn print_diagnostics(file: &Path, name: &str, diags: &[crate::span::Diagnostic]) {
    let src = std::fs::read_to_string(file).unwrap_or_default();
    let index = LineIndex::new(&src);
    for d in diags {
        eprint!("{}", index.render(name, d));
    }
}

/// `stoic merge-lock --check [OURS THEIRS] [--lock LOCK]`: the exit status.
pub fn check_cmd(sides: Option<(&str, &str)>, lock_path: &Path) -> u8 {
    let lp = lock_path.display();
    let dir = lock_dir(lock_path);
    // The three questions, when it's asking, asked of git at once.
    let said = sides
        .is_none()
        .then(|| crate::lock::work_tree_with_refs(&dir, &["MERGE_HEAD", "HEAD^2"]));
    let refs = match (sides, said) {
        (Some((o, t)), _) => (o.to_string(), t.to_string()),
        (None, Some((false, _))) | (None, None) => {
            eprintln!(
                "error: stoic merge-lock --check reads the sides' locks from git, and {lp} isn't \
                 in a git repository; name them: stoic merge-lock --check OURS THEIRS"
            );
            return 1;
        }
        (None, Some((_, has))) if has[0] => ("HEAD".into(), "MERGE_HEAD".into()),
        (None, Some((_, has))) if has[1] => ("HEAD^1".into(), "HEAD^2".into()),
        (None, Some(_)) => {
            eprintln!(
                "error: there's no merge to check (no MERGE_HEAD, and HEAD isn't a merge \
                 commit); name the sides: stoic merge-lock --check OURS THEIRS"
            );
            return 1;
        }
    };
    let side = |what: &str, r: &str| -> Result<Lock, String> {
        let text = if Path::new(r).is_file() {
            std::fs::read_to_string(r).map_err(|e| e.to_string())
        } else {
            crate::lock::lock_at_ref(lock_path, r)
        };
        text.and_then(|t| serde_json::from_str::<Lock>(&t).map_err(|e| e.to_string()))
            .map_err(|why| format!("error: can't read {what} side of {lp}: {why}"))
    };
    // Both sides read at once (each a few git runs, none writing); ours
    // is still the one reported when both fail.
    let read = std::thread::scope(|s| {
        let theirs = s.spawn(|| side("their", &refs.1));
        let ours = side("our", &refs.0);
        let theirs = theirs
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p));
        ours.and_then(|o| Ok((o, theirs?)))
    });
    let merged = std::fs::read_to_string(lock_path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str::<Lock>(&t).map_err(|e| e.to_string()))
        .map_err(|why| format!("error: {lp} isn't a lock: {why}"));
    let ((ours, theirs), merged) = match (read, merged) {
        (Ok(s), Ok(m)) => (s, m),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("{e}");
            return 1;
        }
    };
    // The locked files as paths from here, and as messages name them.
    let shown = |f: &str| {
        if dir == Path::new(".") {
            PathBuf::from(f)
        } else {
            dir.join(f)
        }
    };
    let files: Vec<PathBuf> = merged.files.iter().map(|f| shown(&f.path)).collect();
    let built = match crate::lock::build_with_targets(&files, &dir, &FsLoader) {
        Ok(b) => b,
        Err(crate::lock::BuildError::Compile(file, d)) => {
            let name = file.display().to_string();
            print_diagnostics(&file, &name, &d);
            eprintln!("error: {name} doesn't compile; finish merging the specs, then check again");
            return 1;
        }
        Err(crate::lock::BuildError::Duplicate(d)) => {
            eprintln!("error: {d}");
            return 1;
        }
        Err(crate::lock::BuildError::Names(clashes)) => {
            for c in &clashes {
                eprintln!("error: {c}");
            }
            return 1;
        }
        Err(crate::lock::BuildError::Path(_, e)) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let now = built.lock;
    let found = combination(&now, &built.lines, &ours, &theirs);
    if found.is_empty() {
        println!(
            "no test changed only in combination: each of the {} has a hash ours or theirs locked",
            plural(now.tests.len(), "test", "tests")
        );
        return 0;
    }
    let layout = Layout::new(&[&now, &merged, &ours, &theirs]);
    let segs = segments_of(lock_path);
    println!(
        "changed only in combination: {} whose hash, recomputed from the merged specs, neither \
         side locked:",
        plural(found.len(), "test", "tests")
    );
    let mut owners = Vec::new();
    for c in &found {
        let t = &c.test;
        let s = segs.as_ref().and_then(|segs| layout.test_segment(segs, t));
        owners.push(s);
        let who = match &segs {
            Some(_) => format!(" ({})", segments::who(s)),
            None => String::new(),
        };
        let through = if c.through.is_empty() {
            String::new()
        } else {
            let names: Vec<String> = c.through.iter().map(|n| format!("`{n}`")).collect();
            format!(", through {}", segments::and_list(&names))
        };
        let (sign, how) = match c.how {
            Skew::Target => ('~', format!("what it tests changed{through}")),
            Skew::Changed => ('~', format!("changed{through}")),
            Skew::New => ('+', "neither side has it".to_string()),
        };
        println!("  {sign} {}{who}: {how} ({}:{})", t.id, t.file, c.line);
    }
    println!(
        "No one verified these merged: each side's change was fine alone, and together they \
         change what these test. Run them on the merged code and review what they test, then \
         relock them {}.",
        relock_hint(segs.as_ref(), &owners, &merged, lock_path, "their")
    );
    1
}

/// A path for `sh`, in single quotes.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The binary's path as the merge driver's command names it. Git runs the
/// driver through `sh`, which on Windows is Git for Windows' own: a path
/// there is written with `/` (`C:/Program Files/stoic/stoic.exe`), and
/// without the `\\?\` prefix of a verbatim path, which it can't run.
fn driver_exe(exe: &str, windows: bool) -> String {
    if !windows {
        return exe.to_string();
    }
    let exe = exe.strip_prefix(r"\\?\").unwrap_or(exe);
    let exe = match exe.strip_prefix(r"UNC\") {
        Some(unc) => format!(r"\\{unc}"),
        None => exe.to_string(),
    };
    exe.replace('\\', "/")
}

/// `stoic merge-lock --install [--lock LOCK]`: the exit status.
pub fn install_cmd(lock_path: &Path) -> u8 {
    let dir = lock_dir(lock_path);
    if !crate::lock::in_git_work_tree(&dir) {
        eprintln!(
            "error: stoic merge-lock --install needs a git repository; nothing was installed"
        );
        return 1;
    }
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("error: can't tell where this stoic is: {e}; nothing was installed");
            return 1;
        }
    };
    let name = lock_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "stoic.lock".into());
    let driver = format!(
        "{} merge-lock %O %A %B %P",
        sh_quote(&driver_exe(&exe.to_string_lossy(), cfg!(windows)))
    );
    let line = format!("{name} merge=stoic");
    let result = (|| -> Result<String, String> {
        crate::lock::git(&dir, &["config", "merge.stoic.name", "stoic lock merge"])?;
        crate::lock::git(&dir, &["config", "merge.stoic.driver", &driver])?;
        let attrs = crate::lock::git(&dir, &["rev-parse", "--git-path", "info/attributes"])?;
        let attrs = attrs.trim().to_string();
        let file = dir.join(&attrs);
        let had = std::fs::read_to_string(&file).unwrap_or_default();
        if !had.lines().any(|l| l.trim() == line) {
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let sep = if had.is_empty() || had.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            std::fs::write(&file, format!("{had}{sep}{line}\n")).map_err(|e| e.to_string())?;
        }
        Ok(attrs)
    })();
    match result {
        Ok(attrs) => {
            println!(
                "installed stoic merge-lock as the merge driver for {name}, in this clone only:"
            );
            println!("  git config merge.stoic.driver: {driver}");
            println!("  {attrs}: {line}");
            println!(
                "keep `{name} merge=binary` in .gitattributes: a clone without the driver falls \
                 back to it"
            );
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

/// The first segment of `found` that is one.
fn first_segment(found: Vec<Option<&segments::Segment>>) -> Option<&segments::Segment> {
    found.into_iter().flatten().next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lock(files: &[&str], tests: &[(&str, &str, &str)]) -> Value {
        json!({
            "version": 1,
            "files": files.iter().map(|f| json!({"path": f, "spec": format!("s-{f}")})).collect::<Vec<_>>(),
            "tests": tests.iter().map(|(id, file, hash)| json!({"id": id, "file": file, "hash": hash, "summary": ""})).collect::<Vec<_>>(),
        })
    }

    fn ids(m: &Merged) -> Vec<&str> {
        m.lock.tests.iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn the_driver_names_a_windows_binary_as_git_s_sh_runs_it() {
        let quoted = |exe: &str, windows| sh_quote(&driver_exe(exe, windows));
        assert_eq!(
            quoted(r"C:\Program Files\stoic\stoic.exe", true),
            "'C:/Program Files/stoic/stoic.exe'"
        );
        assert_eq!(
            quoted(r"\\?\C:\Users\o'neil\stoic.exe", true),
            r"'C:/Users/o'\''neil/stoic.exe'"
        );
        assert_eq!(
            quoted(r"\\?\UNC\srv\tools\stoic.exe", true),
            "'//srv/tools/stoic.exe'"
        );
        // Elsewhere a backslash is part of a name.
        assert_eq!(quoted(r"/opt/a\b/stoic", false), r"'/opt/a\b/stoic'");
    }

    #[test]
    fn theirs_own_go_after_their_predecessor_in_the_same_file() {
        let base = lock(&["a", "b"], &[("a1", "a", "h"), ("b1", "b", "h")]);
        // Ours adds at the end of a, theirs at the start of b: both in the
        // gap between a1 and b1.
        let ours = lock(
            &["a", "b"],
            &[("a1", "a", "h"), ("a2", "a", "h"), ("b1", "b", "h")],
        );
        let theirs = lock(
            &["a", "b"],
            &[("a1", "a", "h"), ("b0", "b", "h"), ("b1", "b", "h")],
        );
        let m = merge(&base, &ours, &theirs).unwrap();
        assert_eq!(ids(&m), ["a1", "a2", "b0", "b1"]);
        let m = merge(&base, &theirs, &ours).unwrap();
        assert_eq!(ids(&m), ["a1", "a2", "b0", "b1"]);
    }

    #[test]
    fn new_files_sort_by_path_when_both_sides_do() {
        let base = lock(&["b"], &[]);
        let ours = lock(&["b", "c"], &[]);
        let theirs = lock(&["a", "b"], &[]);
        let m = merge(&base, &ours, &theirs).unwrap();
        let paths: Vec<&str> = m.lock.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["a", "b", "c"]);
    }

    #[test]
    fn removals_and_conflicts() {
        let base = lock(
            &["a"],
            &[("t1", "a", "h"), ("t2", "a", "h"), ("t3", "a", "h")],
        );
        let ours = lock(&["a"], &[("t1", "a", "o"), ("t3", "a", "o")]);
        let theirs = lock(&["a"], &[("t1", "a", "t"), ("t2", "a", "h")]);
        let m = merge(&base, &ours, &theirs).unwrap();
        // t2 removed on ours only; t3 changed on ours, removed on theirs.
        assert_eq!(ids(&m), ["t1", "t3"]);
        let got: Vec<(String, How)> = m
            .conflicts
            .iter()
            .map(|c| (c.what.to_string(), c.how))
            .collect();
        assert_eq!(
            got,
            [
                ("test `t1`".to_string(), How::Both),
                ("test `t3`".to_string(), How::RemovedTheirs),
            ]
        );
        assert_eq!(m.lock.tests[0].hash, "o", "our side is kept");
    }

    #[test]
    fn other_object_fields_merge_by_key() {
        // `fences`, by segment: one per side merges; one segment both sides
        // fenced differently conflicts.
        let mut base = lock(&["a"], &[]);
        base["fences"] = json!({"billing": {"token": 1}});
        let mut ours = base.clone();
        ours["fences"] = json!({"billing": {"token": 2}, "cart": {"token": 3}});
        let mut theirs = base.clone();
        theirs["fences"] = json!({"billing": {"token": 1}, "tax": {"token": 4}});
        let mut tally = Tally::default();
        let got = merge_field("fences", 9, [&base, &ours, &theirs], &mut tally);
        assert_eq!(
            got,
            Some(json!({"billing": {"token": 2}, "cart": {"token": 3}, "tax": {"token": 4}}))
        );
        assert!(tally.conflicts.is_empty());
        theirs["fences"]["billing"] = json!({"token": 5});
        let mut tally = Tally::default();
        merge_field("fences", 9, [&base, &ours, &theirs], &mut tally);
        let what: Vec<String> = tally
            .conflicts
            .iter()
            .map(|(_, c)| c.what.to_string())
            .collect();
        assert_eq!(what, ["fences entry `billing`"]);
    }

    #[test]
    fn a_field_this_stoic_does_not_write_is_dropped() {
        let base = lock(&["a"], &[]);
        let mut ours = base.clone();
        ours["from_the_future"] = json!({"billing": {"token": 2}});
        let m = merge(&base, &ours, &base).unwrap();
        assert_eq!(m.dropped, ["from_the_future"]);
        // A field `Lock` writes (`fences`, once it has them) is kept.
        let mut ours = base.clone();
        ours["fences"] = json!({"billing": {"token": 2, "holder": "agent-a"}});
        let m = merge(&base, &ours, &base).unwrap();
        let kept = serde_json::to_value(&m.lock)
            .unwrap()
            .get("fences")
            .is_some();
        assert_eq!(m.dropped.is_empty(), kept);
    }

    #[test]
    fn a_side_with_a_key_twice_is_refused() {
        let twice = lock(&["a"], &[("t1", "a", "h"), ("t1", "a", "h")]).to_string();
        assert_eq!(
            read_side(&twice, false),
            Err("it has test `t1` twice".into())
        );
        assert_eq!(read_side("  \n", true), Ok(json!({})));
    }
}
