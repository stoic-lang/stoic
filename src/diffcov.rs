//! Diff coverage: the lines of implementation changed since a git ref that
//! no locked test runs.
//!
//! The tests' run writes coverage in LCOV, which node, c8, coverage.py,
//! cargo-llvm-cov and Go's converters all write: per file a record `SF:PATH`,
//! `DA:LINE,HITS` per executable line, then `end_of_record`. Git says which
//! lines of the working copy were added or changed since the ref (`git
//! diff`, nothing checked out; files git doesn't track count as added
//! whole), in the files [`crate::codepaths`] calls implementation, by path
//! from the project root (the git work tree's top level), wherever the lock
//! is. A changed line the report has with no hits is unspecified, and so is
//! every changed line of a file the report lacks; a changed line without a
//! `DA` isn't code (a blank line, a comment) and doesn't count.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::codepaths;
use crate::lock;

/// One file's record in an LCOV report.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// `SF:`, as written.
    pub path: String,
    /// Each `DA` line's hits, by line number (1-based); repeats add up.
    pub lines: BTreeMap<u32, u64>,
}

/// An LCOV report's records, in order. `Err` is `line N: WHAT` for the
/// first line that can't be read: a report that can't be read whole proves
/// nothing.
pub fn parse(text: &str) -> Result<Vec<Record>, String> {
    let mut out = Vec::new();
    let mut open: Option<Record> = None;
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let n = i + 1;
        if line.is_empty() {
            continue;
        }
        if line == "end_of_record" {
            out.extend(open.take());
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            return Err(format!(
                "line {n}: expected KEY:VALUE or end_of_record, found `{line}`"
            ));
        };
        match key.trim() {
            "SF" => {
                out.extend(open.take());
                open = Some(Record {
                    path: value.trim().to_string(),
                    lines: BTreeMap::new(),
                });
            }
            "DA" => {
                let Some(rec) = open.as_mut() else {
                    return Err(format!(
                        "line {n}: DA before SF (each record starts with SF:PATH)"
                    ));
                };
                let mut parts = value.split(',').map(str::trim);
                let at = parts.next().and_then(|v| v.parse::<u32>().ok());
                let hits = parts.next().and_then(|v| v.parse::<u64>().ok());
                let (Some(at), Some(hits)) = (at, hits) else {
                    return Err(format!(
                        "line {n}: expected DA:LINE,HITS with whole numbers, found `{line}`"
                    ));
                };
                let h = rec.lines.entry(at).or_insert(0);
                *h = h.saturating_add(hits);
            }
            // TN, FN, FNDA, BRDA, LF, LH and the rest say nothing about
            // which lines ran.
            _ => {}
        }
    }
    out.extend(open);
    Ok(out)
}

/// What the report says of one changed file.
#[derive(Debug, Clone, PartialEq)]
pub enum Finding {
    /// Lines `from..=to` changed and no locked test runs them (`to` >=
    /// `from`); the lines between that aren't code are inside the range.
    Lines { file: String, from: u32, to: u32 },
    /// The file changed, and the report doesn't have it. `kind` is its
    /// extension, with whether the report has any file of that extension.
    Missing {
        file: String,
        kind: Option<(String, bool)>,
    },
}

/// Diff coverage since a ref.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    /// In path order, then line order.
    pub findings: Vec<Finding>,
    /// Implementation files with a changed line.
    pub files: usize,
    /// Changed lines that count: each with a `DA`, and every changed line
    /// of a file the report lacks.
    pub counted: usize,
    /// Of those, the ones a test ran.
    pub run: usize,
}

impl Outcome {
    /// The changed lines no locked test runs.
    pub fn unspecified(&self) -> usize {
        self.counted - self.run
    }
}

/// Where paths are, as text with `/`: the current folder and the project
/// root (see [`codepaths`]), for reading an `SF:` path the way it was meant.
pub struct Place {
    cwd: String,
    /// The project root, absolute: as given, and canonical.
    dirs: Vec<String>,
    root: std::path::PathBuf,
}

impl Place {
    pub fn new(root: &Path) -> Place {
        let cwd = std::env::current_dir().unwrap_or_default();
        let mut dirs = vec![slashed(&cwd.join(root).to_string_lossy(), "")];
        if let Ok(c) = lock::canonical(root) {
            dirs.push(slashed(&c.to_string_lossy(), ""));
        }
        Place {
            cwd: slashed(&cwd.to_string_lossy(), ""),
            dirs,
            root: root.to_path_buf(),
        }
    }

    /// `path` (absolute, or relative to the current folder, either
    /// separator) made absolute with `/` and `.` and `..` resolved.
    fn absolute(&self, path: &str) -> String {
        slashed(path, &self.cwd)
    }

    /// `path` relative to the project root, when it's under it.
    pub fn rel(&self, path: &str) -> Option<String> {
        let abs = self.absolute(path);
        self.under(&abs)
    }

    /// `abs` relative to the project root, when it's under it: as written,
    /// or once made canonical (a path through a symlink, `/var` for
    /// `/private/var`).
    fn under(&self, abs: &str) -> Option<String> {
        self.under_as_written(abs).or_else(|| {
            let c = lock::canonical(Path::new(abs)).ok()?;
            self.under_as_written(&slashed(&c.to_string_lossy(), ""))
        })
    }

    fn under_as_written(&self, abs: &str) -> Option<String> {
        let windows = has_drive(abs);
        self.dirs.iter().find_map(|d| {
            let head = abs.get(..d.len())?;
            let same = if windows {
                head.eq_ignore_ascii_case(d)
            } else {
                head == d
            };
            let rest = abs[d.len()..].strip_prefix('/')?;
            (same && !rest.is_empty()).then(|| rest.to_string())
        })
    }

    /// The changed file an `SF:` path names: the file it is under the
    /// project root, or, when it names no file there, the changed file it ends
    /// with at a `/`, the longest such.
    pub fn locate<V>(&self, sf: &str, changed: &BTreeMap<String, V>) -> Option<String> {
        let abs = self.absolute(sf);
        if let Some(rel) = self.under(&abs) {
            if changed.contains_key(&rel) {
                return Some(rel);
            }
            if self.root.join(&rel).is_file() {
                return None;
            }
        }
        changed
            .keys()
            .filter(|c| abs.ends_with(&format!("/{c}")))
            .max_by_key(|c| c.len())
            .cloned()
    }
}

/// `C:/…`.
fn has_drive(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// `path` with `/` for `\`, made absolute against `base` when it's
/// relative (and `base` isn't empty), with `.` and `..` resolved and
/// Windows' verbatim `//?/` dropped.
fn slashed(path: &str, base: &str) -> String {
    let p = path.replace('\\', "/");
    let p = p.strip_prefix("//?/").map(str::to_string).unwrap_or(p);
    let absolute = p.starts_with('/') || has_drive(&p);
    let full = if absolute || base.is_empty() {
        p
    } else {
        format!("{base}/{p}")
    };
    let (root, rest) = if has_drive(&full) {
        (full[..2].to_string() + "/", &full[2..])
    } else if full.starts_with('/') {
        ("/".to_string(), &full[..])
    } else {
        (String::new(), &full[..])
    };
    let mut parts: Vec<&str> = Vec::new();
    for c in rest.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    root + &parts.join("/")
}

/// The lines of the working copy under the project root `root` added or changed
/// since `git_ref`, by path relative to it (run from the root, so git
/// names every file of the work tree, wherever the lock is): `git diff` (renames followed,
/// so a file moved unchanged has none), and every line of each file git
/// doesn't track and doesn't ignore.
pub fn changed_since(root: &Path, git_ref: &str) -> Result<BTreeMap<String, Vec<u32>>, String> {
    let commit = lock::ref_arg(git_ref)?;
    let diff = lock::git(
        root,
        &[
            "-c",
            "core.quotepath=off",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-prefix",
            "--find-renames",
            "--relative",
            "--unified=0",
            commit.as_str(),
            "--",
        ],
    )
    .map_err(|e| format!("git diff {git_ref}: {e}"))?;
    let mut out = parse_diff(&diff);
    let others = lock::git(root, &["ls-files", "--others", "--exclude-standard", "-z"])
        .map_err(|e| format!("git ls-files: {e}"))?;
    for rel in others
        .split('\0')
        .filter(|p| !p.is_empty() && !p.ends_with('/'))
    {
        let n = std::fs::read(root.join(rel)).map_or(0, |b| line_count(&b));
        out.insert(rel.to_string(), (1..=n).collect());
    }
    out.retain(|_, lines| !lines.is_empty());
    Ok(out)
}

fn line_count(bytes: &[u8]) -> u32 {
    let n = bytes.iter().filter(|&&b| b == b'\n').count();
    let last = usize::from(bytes.last().is_some_and(|&b| b != b'\n'));
    u32::try_from(n + last).unwrap_or(u32::MAX)
}

/// The lines each file of a `git diff --no-prefix --unified=0` gained.
fn parse_diff(diff: &str) -> BTreeMap<String, Vec<u32>> {
    let mut out: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    let mut file: Option<String> = None;
    // A file's header runs from `diff --git` to its first hunk: only there
    // is a `+++ ` line the file's name, not an added line.
    let mut header = false;
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            header = true;
            file = None;
        } else if header && let Some(name) = line.strip_prefix("+++ ") {
            file = (name != "/dev/null").then(|| unquote(name));
        } else if let Some(hunk) = line.strip_prefix("@@ ") {
            header = false;
            let Some(f) = &file else { continue };
            let Some(new) = hunk.split_whitespace().find_map(|t| t.strip_prefix('+')) else {
                continue;
            };
            let (start, len) = match new.split_once(',') {
                Some((s, l)) => (s.parse::<u32>().ok(), l.parse::<u32>().ok()),
                None => (new.parse::<u32>().ok(), Some(1)),
            };
            if let (Some(start), Some(len)) = (start, len) {
                out.entry(f.clone())
                    .or_default()
                    .extend(start..start.saturating_add(len));
            }
        }
    }
    out
}

/// A path as git quotes one with unusual characters: `"a\tb"`, C escapes
/// and octal bytes.
fn unquote(name: &str) -> String {
    let Some(inner) = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')) else {
        return name.to_string();
    };
    let mut bytes = Vec::new();
    let mut it = inner.bytes().peekable();
    while let Some(b) = it.next() {
        if b != b'\\' {
            bytes.push(b);
            continue;
        }
        match it.next() {
            Some(b'n') => bytes.push(b'\n'),
            Some(b't') => bytes.push(b'\t'),
            Some(d @ b'0'..=b'7') => {
                let mut v = u32::from(d - b'0');
                for _ in 0..2 {
                    if let Some(&d @ b'0'..=b'7') = it.peek() {
                        v = v * 8 + u32::from(d - b'0');
                        it.next();
                    }
                }
                bytes.push(u8::try_from(v).unwrap_or(b'?'));
            }
            Some(other) => bytes.push(other),
            None => {}
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A file's extension, lowercased: `js` for `src/cart.js`.
fn extension(path: &str) -> Option<String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then(|| ext.to_ascii_lowercase())
}

/// What the reports say of the changed lines.
pub fn check(reports: &[Record], changed: &BTreeMap<String, Vec<u32>>, place: &Place) -> Outcome {
    let mut hits: BTreeMap<String, BTreeMap<u32, u64>> = BTreeMap::new();
    let mut kinds: BTreeSet<String> = BTreeSet::new();
    for r in reports {
        kinds.extend(extension(&r.path.replace('\\', "/")));
        if let Some(file) = place.locate(&r.path, changed) {
            let lines = hits.entry(file).or_default();
            for (&at, &h) in &r.lines {
                let e = lines.entry(at).or_insert(0);
                *e = e.saturating_add(h);
            }
        }
    }
    let mut out = Outcome::default();
    for (file, lines) in changed {
        out.files += 1;
        let Some(da) = hits.get(file) else {
            out.counted += lines.len();
            out.findings.push(Finding::Missing {
                file: file.clone(),
                kind: extension(file).map(|e| {
                    let known = kinds.contains(&e);
                    (e, known)
                }),
            });
            continue;
        };
        let mut range: Option<(u32, u32)> = None;
        for &at in lines {
            let Some(&h) = da.get(&at) else { continue };
            out.counted += 1;
            if h > 0 {
                out.run += 1;
                continue;
            }
            range = match range {
                // Only lines that aren't code lie between: one range.
                Some((from, to)) if da.range(to + 1..at).next().is_none() => Some((from, at)),
                Some((from, to)) => {
                    out.findings.push(Finding::Lines {
                        file: file.clone(),
                        from,
                        to,
                    });
                    Some((at, at))
                }
                None => Some((at, at)),
            };
        }
        if let Some((from, to)) = range {
            out.findings.push(Finding::Lines {
                file: file.clone(),
                from,
                to,
            });
        }
    }
    out
}

/// Diff coverage of the lock at `lock_path` since `git_ref`, by `reports`:
/// the implementation files of its project (see [`codepaths`]) changed (never one of `own`, the results and
/// reports verify was given, as paths from the current folder).
pub fn since(
    lock_path: &Path,
    git_ref: &str,
    reports: &[Record],
    own: &[String],
) -> Result<Outcome, String> {
    let code = codepaths::load(lock_path)?;
    let root = code.root();
    let place = Place::new(root);
    let own: BTreeSet<String> = own.iter().filter_map(|p| place.rel(p)).collect();
    let mut changed = changed_since(root, git_ref)?;
    // Git is asked once about all of them, not once a file.
    let names: Vec<String> = changed.keys().cloned().collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let code_files: BTreeSet<&str> = refs
        .iter()
        .zip(code.implementation_of(&refs))
        .filter_map(|(f, is)| is.then_some(*f))
        .collect();
    changed.retain(|f, _| code_files.contains(f.as_str()) && !own.contains(f));
    Ok(check(reports, &changed, &place))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lcov_records_add_up_and_other_keys_are_read_past() {
        let r = parse(
            "TN:\nSF:src/a.js\nFN:1,f\nDA:1,1\nDA:2,0,abc\nDA:1,2\nLF:2\nend_of_record\n\nSF:b.js\nDA:3,0",
        )
        .unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].lines, BTreeMap::from([(1, 3), (2, 0)]));
        assert_eq!(r[1].path, "b.js");
        assert_eq!(parse("").unwrap(), vec![]);
        assert!(parse("DA:1,1").unwrap_err().contains("DA before SF"));
        assert!(
            parse("SF:a\nDA:1,-1")
                .unwrap_err()
                .starts_with("line 2: expected DA:LINE,HITS")
        );
    }

    #[test]
    fn a_diff_gives_each_file_its_new_lines() {
        let diff = "diff --git a.js a.js\nindex 1..2 100644\n--- a.js\n+++ a.js\n@@ -2 +2,2 @@\n-x\n+++ y\n+z\n@@ -9,0 +11 @@\n+w\ndiff --git gone.js gone.js\n--- gone.js\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\ndiff --git \"sp ace\\tx.js\" \"sp ace\\tx.js\"\n+++ \"sp ace\\tx.js\"\n@@ -1,0 +1,0 @@\n";
        let d = parse_diff(diff);
        assert_eq!(d.get("a.js"), Some(&vec![2, 3, 11]));
        assert!(!d.contains_key("gone.js"));
        assert_eq!(d.get("sp ace\tx.js"), Some(&vec![]));
        assert_eq!(unquote("\"\\303\\251.js\""), "é.js");
    }

    #[test]
    fn paths_are_read_with_either_separator() {
        assert_eq!(slashed("C:\\a\\.\\b\\..\\c.js", ""), "C:/a/c.js");
        assert_eq!(slashed("src/../x.js", "/w"), "/w/x.js");
        assert_eq!(slashed("//?/C:/w/x.js", ""), "C:/w/x.js");
        assert_eq!(extension("src/a.JS"), Some("js".into()));
        assert_eq!(extension("Makefile"), None);
        assert_eq!(extension(".env"), None);
    }

    #[test]
    fn uncovered_lines_group_across_lines_that_arent_code() {
        let place = Place {
            cwd: "/w".into(),
            dirs: vec!["/w".into()],
            root: "/nonexistent-stoic-test".into(),
        };
        let changed = BTreeMap::from([("src/a.js".to_string(), vec![4, 5, 6, 7, 8, 9, 10])]);
        let rec = Record {
            path: "C:\\other\\src\\a.js".into(),
            lines: BTreeMap::from([(1, 0), (4, 0), (5, 1), (6, 0), (7, 0), (9, 0), (10, 2)]),
        };
        let o = check(&[rec], &changed, &place);
        assert_eq!(
            o.findings,
            vec![
                Finding::Lines {
                    file: "src/a.js".into(),
                    from: 4,
                    to: 4
                },
                Finding::Lines {
                    file: "src/a.js".into(),
                    from: 6,
                    to: 9
                },
            ]
        );
        assert_eq!((o.files, o.counted, o.run, o.unspecified()), (1, 6, 2, 4));
    }
}
