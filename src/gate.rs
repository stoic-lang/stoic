//! `stoic gate`: spec first, at the moment an agent writes. Whether a path
//! may be written now: anything but implementation code always (see
//! [`crate::codepaths`]); implementation code only once this ticket's spec
//! change exists, compiles and is locked, or while a locked test fails (the
//! code is being brought to a spec that didn't change), or under a declared
//! refactor. [`crate::hooks`] translates agent tools' hook events into it.

use std::path::{Path, PathBuf};

use crate::codepaths::{self, Class};
use crate::lock::{self, Lock, Outcome};

/// What a refactor is declared in, beside the lock.
pub const REFACTOR_FILE: &str = "stoic.refactor";

/// What the gate is asked about, besides the paths.
#[derive(Debug, Clone)]
pub struct Options {
    /// The lock, as named on the command line (`stoic.lock` by default).
    pub lock: PathBuf,
    /// `--against REF`.
    pub against: Option<String>,
    /// The results a failing test is read from (`results.txt`).
    pub results: PathBuf,
}

/// One path's verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathVerdict {
    /// As given (or as the hook or git named it).
    pub path: String,
    pub allow: bool,
    /// `None` when `stoic.code` couldn't be read.
    pub implementation: Option<bool>,
    /// What follows `PATH: ` on its line.
    pub says: String,
}

/// Every path's verdict, and what to do when one is denied.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Verdict {
    pub paths: Vec<PathVerdict>,
    /// The `next: ` line's text, when a path is denied.
    pub next: Option<String>,
}

impl Verdict {
    pub fn allow(&self) -> bool {
        self.paths.iter().all(|p| p.allow)
    }

    /// The lines `stoic gate` prints: one per path, then `next: …`.
    pub fn lines(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .paths
            .iter()
            .map(|p| {
                let word = if p.allow { "allow " } else { "deny  " };
                format!("{word} {}: {}", p.path, p.says)
            })
            .collect();
        if let Some(n) = &self.next {
            out.push(format!("next: {n}"));
        }
        out
    }

    /// The first denied path's line and the next line, as one message for a
    /// hook that shows the agent a single reason.
    pub fn reason(&self) -> String {
        let denied = self.paths.iter().find(|p| !p.allow);
        match (denied, &self.next) {
            (Some(p), Some(n)) => format!("stoic gate: deny {}: {}\nnext: {n}", p.path, p.says),
            (Some(p), None) => format!("stoic gate: deny {}: {}", p.path, p.says),
            _ => String::new(),
        }
    }

    /// `--format json`.
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "allow": self.allow(),
            "paths": self.paths.iter().map(|p| serde_json::json!({
                "path": p.path,
                "allow": p.allow,
                "implementation": p.implementation,
                "says": p.says,
            })).collect::<Vec<_>>(),
            "next": self.next,
        })
    }
}

/// Whether implementation code may be written now, and why: the same for
/// every implementation path of one run.
#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    /// `, and …`.
    Allow(String),
    /// `, but …`, and the next line.
    Deny(String, String),
}

/// The base this ticket's spec change is measured from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Base {
    /// Not in git, or no commit yet.
    None,
    /// A commit: its full hash, and how it's written (`HEAD (1a2b3c4)`).
    Commit { sha: String, desc: String },
    /// `--against REF` names no commit.
    Bad(String),
}

/// The verdict on writing each of `paths` (as shown, and where it is).
pub fn gate(paths: &[(String, PathBuf)], o: &Options) -> Verdict {
    let dir = lock_dir(&o.lock);
    let code = codepaths::load(&o.lock);
    let lock_rel = code.as_ref().ok().and_then(|c| c.relative(&o.lock));
    let lock_name = o.lock.file_name().map(|n| n.to_string_lossy().into_owned());
    let mut state: Option<State> = None;
    let mut verdict = Verdict::default();
    let mut nexts: Vec<String> = Vec::new();
    for (shown, path) in paths {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let class = match &code {
            Ok(c) => {
                let rel = c.relative(path);
                if rel.is_some() && rel == lock_rel {
                    Ok(Class::Own)
                } else {
                    Ok(rel.map_or(Class::Outside, |r| c.classify(&r)))
                }
            }
            Err(e) => match name.as_deref() {
                Some(n) if n.ends_with(".stoic") => Ok(Class::Spec),
                Some(n) if codepaths::OWN_FILES.contains(&n) || name == lock_name => Ok(Class::Own),
                _ => Err(e.clone()),
            },
        };
        let class = match class {
            Ok(c) => c,
            Err(e) => {
                verdict.paths.push(PathVerdict {
                    path: shown.clone(),
                    allow: false,
                    implementation: None,
                    says: e,
                });
                nexts.push(format!(
                    "fix {}: one glob per line, relative to the project root.",
                    shown_in(&dir, codepaths::FILE_NAME)
                ));
                continue;
            }
        };
        let what = if class.is_implementation() {
            "implementation code"
        } else {
            "not implementation code"
        };
        let mut says = format!("{what} ({})", class.why());
        let mut allow = true;
        if class.is_implementation() {
            let s = state.get_or_insert_with(|| decide(o, &dir));
            match s {
                State::Allow(why) => says.push_str(&format!(", and {why}")),
                State::Deny(why, next) => {
                    says.push_str(&format!(", but {why}"));
                    allow = false;
                    nexts.push(next.clone());
                }
            }
        }
        verdict.paths.push(PathVerdict {
            path: shown.clone(),
            allow,
            implementation: Some(class.is_implementation()),
            says,
        });
    }
    verdict.next = nexts.into_iter().next();
    verdict
}

/// The lock's folder, `.` for a bare name.
pub fn lock_dir(lock: &Path) -> PathBuf {
    lock.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `name` in `dir`, as named from the current folder: bare in `.`.
fn shown_in(dir: &Path, name: &str) -> String {
    if dir == Path::new(".") {
        name.to_string()
    } else {
        dir.join(name).display().to_string().replace('\\', "/")
    }
}

/// `--lock LOCK` when `lock` isn't the default.
pub fn lock_arg(lock: &Path) -> String {
    if lock == Path::new("stoic.lock") {
        String::new()
    } else {
        format!(" --lock {}", lock::slashed(lock))
    }
}

/// Whether implementation code may be written now: the rules, in order.
fn decide(o: &Options, dir: &Path) -> State {
    let shown = o.lock.display().to_string();
    let text = match std::fs::read_to_string(&o.lock) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return State::Deny(
                format!("there is no {shown} yet"),
                format!(
                    "spec first: write this ticket's spec in .stoic files, then lock it: stoic lock {}{}",
                    lock::slashed(dir),
                    lock_arg(&o.lock)
                ),
            );
        }
        Err(e) => return unreadable(&shown, &e.to_string()),
    };
    let working: Lock = match serde_json::from_str(&text) {
        Ok(l) => l,
        Err(e) => return unreadable(&shown, &e.to_string()),
    };
    let paths = crate::coverage::relock_paths(&working, &o.lock).join(" ");
    let check = format!("stoic check {paths}{}", lock_arg(&o.lock));
    let relock = crate::coverage::relock_command(&working, &o.lock);

    let cases = read_results(&o.results);
    let mut report = lock::verify(&working, dir, &cases, &crate::resolve::FsLoader);
    report
        .errors
        .splice(0..0, lock::out_of_sight_errors(&working, dir, &shown));
    if let Some(broken) = report
        .drift
        .iter()
        .find(|d| d.contains(" doesn't compile: "))
    {
        return State::Deny(
            broken.clone(),
            format!("fix the spec first: {check} lists what is wrong."),
        );
    }
    if !report.errors.is_empty() {
        return State::Deny(
            format!("the specs {shown} covers have errors (stoic check lists them)"),
            format!("fix the spec first: {check} lists what is wrong."),
        );
    }
    if !report.drift.is_empty() || !crate::coverage::unlocked_under_roots(&working, dir).is_empty()
    {
        return State::Deny(
            format!("the spec changed since {shown} and isn't relocked"),
            format!("review the change with {check}, then relock: {relock}."),
        );
    }
    let (sha, desc) = match base(dir, o.against.as_deref()) {
        Base::None => {
            return State::Allow("the spec is locked, with no commit to compare it with".into());
        }
        Base::Bad(why) => {
            return State::Deny(
                why,
                "give --against a commit, branch or tag this repository has.".into(),
            );
        }
        Base::Commit { sha, desc } => (sha, desc),
    };
    let then = match lock::file_at_ref(&o.lock, &sha) {
        Ok(Some(t)) => serde_json::from_str::<Lock>(&t).ok(),
        Ok(None) => None,
        Err(e) => return unreadable(&shown, &e),
    };
    if then.is_none_or(|then| !same_spec(&then, &working)) {
        return State::Allow(format!("the spec changed since {desc} and is locked"));
    }
    if let Some(why) = refactor_at(dir, &sha) {
        return State::Allow(format!("a refactor is declared since {desc}: {why}"));
    }
    let results = o.results.display().to_string();
    let failing = report
        .results
        .iter()
        .filter(|(_, out)| matches!(out, Outcome::Failed(_) | Outcome::Wrong(_)))
        .count();
    if failing > 0 {
        return State::Allow(format!(
            "{failing} locked test(s) fail in {results}, so the code is being brought to the spec"
        ));
    }
    let evidence = if o.results.exists() {
        format!("no locked test fails in {results}")
    } else {
        format!("there is no {results}")
    };
    State::Deny(
        format!("the spec hasn't changed since {desc} and {evidence}"),
        format!(
            "spec first: write this ticket's change in the spec, review it with {check} and \
             relock with {relock}; if the code must change to meet the spec as it is, run the \
             tests so {results} shows the failing locked test; if nothing it does changes, \
             stoic gate --refactor \"WHY\"{}.",
            lock_arg(&o.lock)
        ),
    )
}

fn unreadable(lock: &str, why: &str) -> State {
    State::Deny(
        format!("{lock} can't be read: {why}"),
        format!("restore {lock}, or relock it: stoic lock"),
    )
}

/// The test results in `path`, none when it's missing or unreadable.
fn read_results(path: &Path) -> Vec<lock::Case> {
    std::fs::read(path)
        .ok()
        .and_then(|b| crate::results::parse_bytes(&b).ok())
        .unwrap_or_default()
}

/// Whether two locks lock the same spec: their files' specs, definitions
/// and tests (not their roots or fences).
fn same_spec(a: &Lock, b: &Lock) -> bool {
    a.files == b.files && a.defs == b.defs && a.tests == b.tests
}

/// Git in `dir`, stdout trimmed.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    lock::git(dir, args).ok().map(|s| s.trim().to_string())
}

/// The base: the first of `--against`, the last ticket commit (by its
/// subject), origin/main's merge base and then main's (each when it isn't
/// HEAD), and HEAD.
fn base(dir: &Path, against: Option<&str>) -> Base {
    if !lock::in_git_work_tree(dir) {
        return Base::None;
    }
    let commit = |r: &str| {
        git(
            dir,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{r}^{{commit}}"),
            ],
        )
    };
    let short = |sha: &str| sha.chars().take(7).collect::<String>();
    if let Some(r) = against {
        return match commit(r).filter(|_| !r.starts_with('-')) {
            Some(sha) => {
                let desc = format!("{r} ({})", short(&sha));
                Base::Commit { sha, desc }
            }
            None => Base::Bad(format!("`{r}` names no commit here")),
        };
    }
    let Some(head) = commit("HEAD") else {
        return Base::None;
    };
    // `--grep` matches any line of a message; only the subject makes a
    // ticket commit, so of the commits it lists, the first whose subject
    // starts T<digit>.
    if let Some(sha) = git(dir, &["log", "--format=%H %s", "--grep=^T[0-9]", "HEAD"])
        .unwrap_or_default()
        .lines()
        .find_map(|l| {
            let (sha, subject) = l.split_once(' ')?;
            let mut c = subject.chars();
            (c.next() == Some('T') && c.next().is_some_and(|d| d.is_ascii_digit()))
                .then(|| sha.to_string())
        })
    {
        let desc = format!("the last ticket commit ({})", short(&sha));
        return Base::Commit { sha, desc };
    }
    for (r, name) in [
        ("refs/remotes/origin/main", "origin/main"),
        ("refs/heads/main", "main"),
    ] {
        if commit(r).is_some()
            && let Some(mb) = git(dir, &["merge-base", "HEAD", r])
            && !mb.is_empty()
            && mb != head
        {
            let desc = format!("the merge base with {name} ({})", short(&mb));
            return Base::Commit { sha: mb, desc };
        }
    }
    let desc = format!("HEAD ({})", short(&head));
    Base::Commit { sha: head, desc }
}

/// The reason `stoic.refactor` in `dir` declares, when it declares `sha`.
fn refactor_at(dir: &Path, sha: &str) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(REFACTOR_FILE)).ok()?;
    let against = text.lines().find_map(|l| l.strip_prefix("against "))?;
    if against.trim() != sha {
        return None;
    }
    Some(
        text.lines()
            .find_map(|l| l.strip_prefix("why "))
            .unwrap_or("")
            .trim()
            .to_string(),
    )
}

/// `stoic gate --refactor WHY`: write `stoic.refactor` against the base.
/// `Ok` is the line to print.
pub fn declare_refactor(o: &Options, why: &str) -> Result<String, String> {
    let dir = lock_dir(&o.lock);
    let (sha, desc) = match base(&dir, o.against.as_deref()) {
        Base::Commit { sha, desc } => (sha, desc),
        Base::Bad(why) => return Err(why),
        Base::None => {
            return Err(
                "there is no commit to declare a refactor against; with no base, the \
                        gate allows code once the spec is locked"
                    .into(),
            );
        }
    };
    let path = dir.join(REFACTOR_FILE);
    let text = format!(
        "# stoic gate --refactor: code may change without a spec change since this commit.\n\
         against {sha}\nwhy {why}\n"
    );
    std::fs::write(&path, text).map_err(|e| format!("writing {}: {e}", path.display()))?;
    Ok(format!(
        "declared in {}: code may change without a spec change since {desc} ({why}); commit it \
         with the change, so its review sees it",
        shown_in(&dir, REFACTOR_FILE)
    ))
}

/// What git has staged in the repository holding the current folder: each
/// path as git names it (from the top folder), and where it is.
pub fn staged() -> Result<Vec<(String, PathBuf)>, String> {
    let here = Path::new(".");
    let top = lock::git(here, &["rev-parse", "--show-toplevel"])
        .map_err(|e| format!("stoic gate --staged needs a git repository: {e}"))?;
    let top = PathBuf::from(top.trim());
    let names = lock::git(here, &["diff", "--cached", "--name-only", "-z"])?;
    Ok(names
        .split('\0')
        .filter(|n| !n.is_empty())
        .map(|n| (n.to_string(), top.join(n)))
        .collect())
}
