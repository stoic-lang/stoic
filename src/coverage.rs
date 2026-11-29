//! What a lock covers.
//!
//! A lock records its *roots*: the folders `stoic lock` was given, relative
//! to the lock's folder as its file paths are. Every `.stoic` file under a
//! root is meant to be in the lock, and no other lock is meant to lock any
//! of them, so one `stoic verify` gates them all.
//!
//! And the files of one lock define each name once. A *definition* is a
//! named element that isn't a test (an element with an expectation is one),
//! at the top of a file or nested; its identity is its name alone, whatever
//! its tag, since `->` and `=` find an element by name. Two definitions of a
//! name in one lock must be one: every one but the first must reuse another
//! with `->` (directly, or through others that do), or a test bound to one
//! never sees a change to the other.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::ast::{Ident, Node, Ref};
use crate::lock::{Lock, absolute, relative, walk_ext};
use crate::resolve::{Resolver, Session, file_key, normalize};
use crate::span::LineIndex;

// ---------------------------------------------------------------- names

/// Where a name is defined.
#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    /// The file, as the lock names it.
    pub file: String,
    /// 1-based.
    pub line: usize,
    /// The element's tag: `command` in `<command:compile>`.
    pub tag: String,
}

/// A name defined by more than one file of a lock, none of them reusing
/// another.
#[derive(Debug, Clone, PartialEq)]
pub struct Clash {
    pub name: String,
    /// Each definition that stands on its own, in lock order.
    pub defs: Vec<Definition>,
    /// How the second can reuse the first, or the first the second, when
    /// a reference from one file can say where the other is.
    pub reuse: Option<Reuse>,
}

/// One definition of a clash written to reuse another.
#[derive(Debug, Clone, PartialEq)]
pub struct Reuse {
    /// Its tag and name: `m:compile`.
    pub element: String,
    /// The other, from its file: `a.compile`.
    pub reference: String,
}

impl std::fmt::Display for Clash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let at: Vec<String> = self
            .defs
            .iter()
            .map(|d| format!("{}:{}", d.file, d.line))
            .collect();
        let (last, rest) = at.split_last().expect("a clash has two definitions");
        write!(
            f,
            "`{}` is defined in {} and {last}; tests of one don't see changes to the {}. ",
            self.name,
            rest.join(", "),
            if self.defs.len() > 2 {
                "others"
            } else {
                "other"
            }
        )?;
        // Reusing it copies its examples, and their IDs with them, so a
        // test in another file binds to it across files instead.
        match &self.reuse {
            Some(r) => write!(
                f,
                "Define it once and reuse it (`<{}->{}>`) or bind tests to it (`={}`)",
                r.element, r.reference, r.reference
            )?,
            None => write!(
                f,
                "Define it once and reuse it with `->` or bind tests to it with `=`"
            )?,
        }
        write!(f, ", or give them different names.")
    }
}

/// One named element as written, for [`clashes`].
struct Named<'d> {
    /// Index into the files.
    file: usize,
    ident: &'d Ident,
    tag: &'d str,
    /// What it reuses: the file key and name of its `->`.
    base: Option<(String, String)>,
}

/// The names that more than one of `files` (each its name as the lock says
/// it, and its path) define on their own, in the order they're first
/// defined. Read through `session`, which has parsed every file already
/// when called after compiling them; a file that can't be read defines
/// nothing.
pub fn clashes(files: &[(String, PathBuf)], session: &Session) -> Vec<Clash> {
    /// Where it looks: the file's folder and key, and each other file's
    /// key, looked up on disk once per path.
    struct At<'k> {
        dir: PathBuf,
        key: &'k str,
        keys: HashMap<PathBuf, String>,
    }
    fn walk<'d>(nodes: &'d [Node], file: usize, at: &mut At, out: &mut Vec<Named<'d>>) {
        for n in nodes {
            if let Some(ident) = &n.name
                && n.expects.is_empty()
            {
                let base = n.base.as_ref().map(|r: &Ref| match r.file() {
                    Some(rel) => {
                        let path = at.dir.join(rel);
                        let key = at.keys.entry(path).or_insert_with_key(|p| file_key(p));
                        (key.clone(), r.name().to_string())
                    }
                    None => (at.key.to_string(), r.name().to_string()),
                });
                out.push(Named {
                    file,
                    ident,
                    tag: &n.tag.name,
                    base,
                });
            }
            walk(&n.children, file, at, out);
        }
    }
    let parsed: Vec<_> = files.iter().map(|(_, p)| session.parsed(p)).collect();
    let keys: Vec<String> = files.iter().map(|(_, p)| file_key(p)).collect();
    let mut named = Vec::new();
    let mut looked_up = HashMap::new();
    for (i, p) in parsed.iter().enumerate() {
        if let Some(p) = p {
            let mut at = At {
                dir: Resolver::dir_of(Some(&files[i].1)),
                key: &keys[i],
                keys: std::mem::take(&mut looked_up),
            };
            walk(&p.doc.nodes, i, &mut at, &mut named);
            looked_up = at.keys;
        }
    }
    let mut groups: Vec<(&str, Vec<&Named>)> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for n in &named {
        let name = n.ident.name.as_str();
        match index.get(name) {
            Some(&g) => groups[g].1.push(n),
            None => {
                index.insert(name, groups.len());
                groups.push((name, vec![n]));
            }
        }
    }
    let mut lines: HashMap<usize, Option<String>> = HashMap::new();
    let mut line_of = |file: usize, offset: usize| -> usize {
        let text = lines
            .entry(file)
            .or_insert_with(|| session.loader.load(&files[file].1));
        text.as_deref()
            .map(|t| LineIndex::new(t).line_col(offset).0 + 1)
            .unwrap_or(1)
    };
    let mut out = Vec::new();
    for (name, defs) in groups {
        if defs.len() < 2 {
            continue;
        }
        // A reuse of another definition of the name in the lock is that
        // definition; names are unique within a file, so its file says which.
        let original = |n: &&Named| {
            !n.base.as_ref().is_some_and(|(key, base)| {
                base == name && defs.iter().any(|d| keys[d.file] == *key)
            })
        };
        let alone: Vec<&Named> = defs.iter().copied().filter(original).collect();
        if alone.len() < 2 {
            continue;
        }
        let reuse = reuse(alone[1], alone[0], files).or_else(|| reuse(alone[0], alone[1], files));
        out.push(Clash {
            name: name.to_string(),
            defs: alone
                .iter()
                .map(|n| Definition {
                    file: files[n.file].0.clone(),
                    line: line_of(n.file, n.ident.span.start),
                    tag: n.tag.to_string(),
                })
                .collect(),
            reuse,
        });
    }
    out
}

/// `from` written to reuse `to`, when a reference from `from`'s file can
/// reach `to`'s (it can't climb out of its folder).
fn reuse(from: &Named, to: &Named, files: &[(String, PathBuf)]) -> Option<Reuse> {
    let dir = Resolver::dir_of(Some(&files[from.file].1));
    let rel = relative(&files[to.file].1, &dir).ok()?;
    let rel = rel.strip_suffix(".stoic")?;
    let mut parts: Vec<Ident> = Vec::new();
    for part in rel.split('/') {
        if part == ".." || part == "." || part.is_empty() {
            return None;
        }
        parts.push(Ident {
            name: part.to_string(),
            span: Default::default(),
        });
    }
    parts.push(to.ident.clone());
    let r = Ref {
        parts,
        span: Default::default(),
    };
    Some(Reuse {
        element: format!("{}:{}", from.tag, from.ident.name),
        reference: r.text(),
    })
}

// ---------------------------------------------------------------- roots

/// The roots of a lock built from `inputs` into a lock in `lock_dir`: each
/// input that is a folder, relative to `lock_dir` (`.` for the folder
/// itself), once each, in the order given. Files given aren't roots: a lock
/// of files alone covers just those files, as every lock did before roots.
pub fn roots_of(inputs: &[PathBuf], lock_dir: &Path) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for input in inputs.iter().filter(|i| i.is_dir()) {
        let rel = relative(input, lock_dir)?;
        let rel = if rel.is_empty() { ".".to_string() } else { rel };
        if !out.contains(&rel) {
            out.push(rel);
        }
    }
    Ok(out)
}

/// `lock`'s roots, absolute, for a lock in `lock_dir`.
fn root_dirs(lock: &Lock, lock_dir: &Path) -> Vec<PathBuf> {
    lock.roots
        .iter()
        .map(|r| absolute(&lock_dir.join(r)))
        .collect()
}

/// `lock`'s files, absolute, for a lock in `lock_dir`.
fn locked_files(lock: &Lock, lock_dir: &Path) -> Vec<PathBuf> {
    lock.files
        .iter()
        .map(|f| absolute(&lock_dir.join(&f.path)))
        .collect()
}

/// The `.stoic` files under `lock`'s roots (searched as `stoic lock`
/// searches a folder) that it doesn't list, relative to `lock_dir` as in the
/// lock, sorted. Their tests aren't enforced. Empty for a lock without
/// roots.
pub fn unlocked_under_roots(lock: &Lock, lock_dir: &Path) -> Vec<String> {
    let locked = locked_files(lock, lock_dir);
    let mut out = Vec::new();
    for root in root_dirs(lock, lock_dir) {
        let mut found = Vec::new();
        // A root that's gone or unreadable holds no spec to miss.
        let _ = walk_ext(&root, "stoic", &mut found);
        for f in found {
            if !locked.contains(&absolute(&f)) {
                out.push(relative(&f, lock_dir).unwrap_or_else(|_| f.display().to_string()));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Another lock that locks specs under a lock's roots.
#[derive(Debug, Clone, PartialEq)]
pub struct OtherLock {
    /// Its path, relative to the first lock's folder.
    pub path: String,
    /// The specs it locks under the first lock's roots, relative to the
    /// first lock's folder, in its order.
    pub files: Vec<String>,
}

impl std::fmt::Display for OtherLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} also locks specs under this lock's roots ({}); keep one lock per root, \
             so one verify gates them all",
            self.path,
            self.files.join(", ")
        )
    }
}

/// The other locks of specs under `lock`'s roots: every `*.lock` file under
/// its roots or beside it (`lock_path`) that reads as a Stoic lock, other
/// than `lock_path` itself, and locks a `.stoic` file under one of the
/// roots. Each verify gates only its own lock, so a spec locked there isn't
/// gated by this one. Sorted by path; empty for a lock without roots.
pub fn other_locks(lock: &Lock, lock_path: &Path) -> Vec<OtherLock> {
    if lock.roots.is_empty() {
        return Vec::new();
    }
    let lock_dir = lock_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let roots = root_dirs(lock, lock_dir);
    let mut candidates: Vec<PathBuf> = Vec::new();
    for root in &roots {
        let _ = walk_ext(root, "lock", &mut candidates);
    }
    if let Ok(entries) = std::fs::read_dir(lock_dir) {
        candidates.extend(
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "lock") && p.is_file()),
        );
    }
    let me = absolute(lock_path);
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut out = Vec::new();
    for c in candidates {
        let abs = absolute(&c);
        if abs == me || seen.contains(&abs) {
            continue;
        }
        seen.push(abs.clone());
        // Cargo.lock, a guard (`stoic.lock.lock`) or anything else that
        // isn't a Stoic lock is none of its business.
        let Some(other) = std::fs::read_to_string(&abs)
            .ok()
            .and_then(|s| serde_json::from_str::<Lock>(&s).ok())
        else {
            continue;
        };
        let other_dir = abs.parent().unwrap_or(Path::new("."));
        let files: Vec<String> = other
            .files
            .iter()
            .map(|f| absolute(&other_dir.join(&f.path)))
            .filter(|f| roots.iter().any(|r| f.starts_with(r)))
            .map(|f| relative(&f, lock_dir).unwrap_or_else(|_| f.display().to_string()))
            .collect();
        if !files.is_empty() {
            out.push(OtherLock {
                path: relative(&abs, lock_dir).unwrap_or_else(|_| abs.display().to_string()),
                files,
            });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// What `lock` at `lock_path` (as given on the command line) covers, as
/// paths from the current folder with `/` between folders on every platform:
/// its roots, then its files outside them. What [`relock_command`] relocks.
pub fn relock_paths(lock: &Lock, lock_path: &Path) -> Vec<String> {
    let lock_dir = lock_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let roots = root_dirs(lock, lock_dir);
    let mut args: Vec<String> = lock
        .roots
        .iter()
        .map(|r| crate::lock::slashed(&normalize(&lock_dir.join(r))))
        .collect();
    for (f, abs) in lock.files.iter().zip(locked_files(lock, lock_dir)) {
        if !roots.iter().any(|r| abs.starts_with(r)) {
            args.push(crate::lock::slashed(&normalize(&lock_dir.join(&f.path))));
        }
    }
    args
}

/// The command that relocks `lock` at `lock_path` (as given on the command
/// line) with what it covers: its roots, then its files outside them, as
/// paths from the current folder, and `--lock` unless it's the default
/// `stoic.lock`. `stoic lock spec --lock spec/stoic.lock`. Its paths have `/`
/// between folders on every platform, so it pastes into any shell.
pub fn relock_command(lock: &Lock, lock_path: &Path) -> String {
    let mut args = relock_paths(lock, lock_path);
    if lock_path != Path::new("stoic.lock") {
        args.push("--lock".into());
        args.push(crate::lock::slashed(lock_path));
    }
    format!("stoic lock {}", args.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::MapLoader;

    /// The clashes among `files` (path, text), each named by its path.
    fn clashes_in(files: &[(&str, &str)]) -> Vec<String> {
        let loader = MapLoader(
            files
                .iter()
                .map(|(p, t)| (PathBuf::from(p), t.to_string()))
                .collect(),
        );
        let session = Session::new(&loader);
        let named: Vec<(String, PathBuf)> = files
            .iter()
            .map(|(p, _)| (p.to_string(), PathBuf::from(p)))
            .collect();
        clashes(&named, &session)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_name_two_files_define_is_a_clash() {
        assert_eq!(
            clashes_in(&[
                ("a.stoic", "<m:compile @run />\n"),
                ("b.stoic", "\n<m:compile @go />\n")
            ]),
            vec![
                "`compile` is defined in a.stoic:1 and b.stoic:2; tests of one don't see changes \
                 to the other. Define it once and reuse it (`<m:compile->a.compile>`) or bind tests \
                 to it (`=a.compile`), or give \
                 them different names."
            ]
        );
        // Nested, under another tag, three times.
        assert_eq!(
            clashes_in(&[
                ("a.stoic", "<cli:s>\n  <command:x />\n</cli>\n"),
                ("b.stoic", "<page:x />\n"),
                ("c.stoic", "<m:x />\n"),
            ]),
            vec![
                "`x` is defined in a.stoic:2, b.stoic:1 and c.stoic:1; tests of one don't see \
                 changes to the others. Define it once and reuse it (`<page:x->a.x>`) or bind tests to it \
                 (`=a.x`), or give \
                 them different names."
            ]
        );
    }

    #[test]
    fn reuse_tests_and_other_names_dont_clash() {
        // Reuse, directly and through a chain, of another file's `x`.
        assert!(
            clashes_in(&[
                ("sub/a.stoic", "<m:x @go />\n"),
                ("b.stoic", "<m:x->sub.a.x #f />\n"),
                ("c.stoic", "<m:x->b.x />\n"),
                ("d.stoic", "<m:x->a.x />\n"),
                ("a.stoic", "<m:x->sub.a.x />\n"),
            ])
            .is_empty()
        );
        // Order doesn't matter: the one that stands alone may come last.
        assert!(clashes_in(&[("a.stoic", "<m:x->b.x />\n"), ("b.stoic", "<m:x />\n")]).is_empty());
        // A test is named by its ID, and isn't a definition.
        assert!(
            clashes_in(&[
                ("a.stoic", "<m:f @go />\n<test:x=f @go =>\"ok\" />\n"),
                ("b.stoic", "<m:x />\n"),
            ])
            .is_empty()
        );
        // Unnamed elements define nothing; a local reuse is another name.
        assert!(
            clashes_in(&[
                ("a.stoic", "<m:y />\n<m:z->y />\n<list=items />\n"),
                ("b.stoic", "<m:w />\n<list=items />\n"),
            ])
            .is_empty()
        );
    }

    #[test]
    fn reusing_something_else_is_still_a_definition() {
        // b's `x` reuses lib's, which isn't one of the files: two of its own.
        let found = clashes_in(&[("a.stoic", "<m:x />\n"), ("b.stoic", "<m:x->lib.x />\n")]);
        assert_eq!(found.len(), 1);
        assert!(found[0].starts_with("`x` is defined in a.stoic:1 and b.stoic:1;"));
        // Nor does reusing another name of the first file make it one.
        let found = clashes_in(&[
            ("a.stoic", "<m:x />\n<m:y />\n"),
            ("b.stoic", "<m:x->a.y />\n"),
        ]);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn the_reuse_suggested_is_one_a_reference_can_write() {
        // From a sub folder, the reference can't climb: the other way round.
        assert_eq!(
            clashes_in(&[("a.stoic", "<m:x />\n"), ("ui/b.stoic", "<n:x />\n")]),
            vec![
                "`x` is defined in a.stoic:1 and ui/b.stoic:1; tests of one don't see changes \
                 to the other. Define it once and reuse it (`<m:x->ui.b.x>`) or bind tests to it \
                 (`=ui.b.x`), or give them \
                 different names."
            ]
        );
        // Neither can reach the other; names that need it are quoted.
        assert_eq!(
            clashes_in(&[("x/a.stoic", "<m:x />\n"), ("y/b v2.stoic", "<m:x />\n")]),
            vec![
                "`x` is defined in x/a.stoic:1 and y/b v2.stoic:1; tests of one don't see \
                 changes to the other. Define it once and reuse it with `->` or bind tests to it with `=`, or \
                 give them \
                 different names."
            ]
        );
        assert!(
            clashes_in(&[("b v2.stoic", "<m:x />\n"), ("a.stoic", "<m:x />\n")])[0]
                .contains("(`<m:x->\"b v2\".x>`) or bind tests to it (`=\"b v2\".x`)")
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("stoic-coverage-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn roots_are_the_folders_given_relative_to_the_lock() {
        let dir = scratch("roots");
        std::fs::create_dir_all(dir.join("spec/sub")).unwrap();
        std::fs::write(dir.join("spec/a.stoic"), "<a />\n").unwrap();
        std::fs::write(dir.join("b.stoic"), "<b />\n").unwrap();
        let spec = dir.join("spec");
        let inputs = [
            spec.clone(),
            dir.join("b.stoic"),
            spec.join("sub"),
            spec.clone(),
        ];
        assert_eq!(
            roots_of(&inputs, &spec).unwrap(),
            vec![".".to_string(), "sub".to_string()]
        );
        assert_eq!(roots_of(&inputs, &dir).unwrap(), vec!["spec", "spec/sub"]);
        assert_eq!(
            roots_of(&[dir.join("b.stoic")], &dir).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            roots_of(std::slice::from_ref(&spec), &dir.join("locks")).unwrap(),
            vec!["../spec"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn lock_of(roots: &[&str], files: &[&str]) -> Lock {
        Lock {
            version: 1,
            roots: roots.iter().map(|r| r.to_string()).collect(),
            files: files
                .iter()
                .map(|f| crate::lock::LockedFile {
                    path: f.to_string(),
                    spec: String::new(),
                    rest: None,
                })
                .collect(),
            ..Lock::default()
        }
    }

    #[test]
    fn specs_under_the_roots_that_the_lock_lacks() {
        let dir = scratch("unlocked");
        for f in [
            "spec/a.stoic",
            "spec/sub/b.stoic",
            "spec/.hidden/c.stoic",
            "spec/target/d.stoic",
            "other/e.stoic",
        ] {
            let path = dir.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "<a />\n").unwrap();
        }
        let spec = dir.join("spec");
        assert_eq!(
            unlocked_under_roots(&lock_of(&["."], &["a.stoic"]), &spec),
            vec!["sub/b.stoic"]
        );
        assert_eq!(
            unlocked_under_roots(&lock_of(&["spec"], &["spec/sub/b.stoic"]), &dir),
            vec!["spec/a.stoic"]
        );
        // Without roots a lock covers its files alone, as before roots.
        assert!(unlocked_under_roots(&lock_of(&[], &["spec/a.stoic"]), &dir).is_empty());
        // A root that's gone holds nothing to miss.
        assert!(unlocked_under_roots(&lock_of(&["gone"], &[]), &dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn other_locks_of_specs_under_the_roots() {
        let dir = scratch("others");
        let write = |rel: &str, text: &str| {
            let path = dir.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let json = |l: &Lock| serde_json::to_string(l).unwrap();
        write("spec/a.stoic", "<a />\n");
        write("spec/b.stoic", "<b />\n");
        write("lib/c.stoic", "<c />\n");
        let main = lock_of(&["spec"], &["spec/a.stoic", "spec/b.stoic"]);
        write("stoic.lock", &json(&main));
        // In a root, beside the lock, and one that locks nothing under it.
        write("spec/gaps.lock", &json(&lock_of(&[], &["b.stoic"])));
        write(
            "other.lock",
            &json(&lock_of(&[], &["spec/a.stoic", "lib/c.stoic"])),
        );
        write("lib/lib.lock", &json(&lock_of(&[], &["c.stoic"])));
        // Not Stoic locks.
        write("Cargo.lock", "# not JSON\n");
        write("stoic.lock.lock", "pid 1\n");
        let found = other_locks(&main, &dir.join("stoic.lock"));
        assert_eq!(
            found,
            vec![
                OtherLock {
                    path: "other.lock".into(),
                    files: vec!["spec/a.stoic".into()],
                },
                OtherLock {
                    path: "spec/gaps.lock".into(),
                    files: vec!["spec/b.stoic".into()],
                },
            ]
        );
        assert_eq!(
            found[1].to_string(),
            "spec/gaps.lock also locks specs under this lock's roots (spec/b.stoic); \
             keep one lock per root, so one verify gates them all"
        );
        // A lock without roots claims nothing beyond its files.
        let old = lock_of(&[], &["spec/a.stoic", "spec/b.stoic"]);
        assert!(other_locks(&old, &dir.join("stoic.lock")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_relock_command_names_roots_then_files_outside_them() {
        let lock = lock_of(&["."], &["a.stoic", "sub/b.stoic"]);
        assert_eq!(
            relock_command(&lock, Path::new("spec/stoic.lock")),
            "stoic lock spec --lock spec/stoic.lock"
        );
        let lock = lock_of(&["spec"], &["spec/a.stoic", "extra/x.stoic"]);
        assert_eq!(
            relock_command(&lock, Path::new("stoic.lock")),
            "stoic lock spec extra/x.stoic"
        );
        let lock = lock_of(&["."], &[]);
        assert_eq!(
            relock_command(&lock, Path::new("stoic.lock")),
            "stoic lock ."
        );
        let lock = lock_of(&["../spec"], &[]);
        assert_eq!(
            relock_command(&lock, Path::new("locks/stoic.lock")),
            "stoic lock spec --lock locks/stoic.lock"
        );
    }
}
