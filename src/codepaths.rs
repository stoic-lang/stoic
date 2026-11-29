//! Which files are implementation code: what `stoic gate` holds back until
//! the spec says it, and what `stoic verify --coverage` measures.
//!
//! Paths are relative to the project root: the top folder of the git work
//! tree holding the lock, or the lock's folder outside git. A file outside
//! the root is never implementation code.
//!
//! `stoic.code`, beside the lock, declares it: one glob per line, relative
//! to the root with `/` between folders (`*` and `?` match within one
//! name, `**` any number of folders, a glob ending in `/` everything under
//! it), `!glob` taking matches back out, `#` comment lines and blank lines
//! ignored. The last line a path matches decides; a path no line matches
//! isn't implementation.
//!
//! Without `stoic.code`, implementation is every file under the root but
//! specs (`*.stoic`), Stoic's own files (`stoic.lock`, `stoic.segments`,
//! `stoic.code`, `stoic.refactor`), tests (under a `test`, `tests`, `spec`
//! or `__tests__` folder, or named `*.test.*`, `*_test.*` or `test_*`),
//! docs (`*.md`), hidden paths (a name starting with `.`) and what git
//! ignores. Specs and Stoic's own files are never implementation, whatever
//! `stoic.code` says.

use std::path::{Path, PathBuf};

/// The file that declares implementation code, beside the lock.
pub const FILE_NAME: &str = "stoic.code";

/// Stoic's own files, by name: never implementation.
pub const OWN_FILES: &[&str] = &["stoic.lock", "stoic.segments", FILE_NAME, "stoic.refactor"];

/// Folders whose files are tests, without `stoic.code`.
const TEST_FOLDERS: &[&str] = &["test", "tests", "spec", "__tests__"];

/// What decides which files are implementation, for one lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodePaths {
    /// The project root, absolute.
    root: PathBuf,
    /// Whether the root is a git work tree's top (so git says what it
    /// ignores).
    git: bool,
    /// `stoic.code`'s lines, in order: (excluded, glob split at `/`).
    /// `None` without the file.
    lines: Option<Vec<(bool, Vec<String>)>>,
}

/// Why a path is implementation or not: [`CodePaths::classify`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// A spec, `*.stoic`.
    Spec,
    /// `stoic.lock`, `stoic.segments`, `stoic.code` or `stoic.refactor`.
    Own,
    /// Outside the project root.
    Outside,
    /// `stoic.code` has a line for it, the last one it matches.
    Listed,
    /// `stoic.code` has no line for it, or takes it back out.
    Unlisted,
    /// Without `stoic.code`: a name in its path starts with `.`.
    Hidden,
    /// Without `stoic.code`: a test, by its folder or its name.
    Test,
    /// Without `stoic.code`: `*.md`.
    Doc,
    /// Without `stoic.code`: git ignores it.
    Ignored,
    /// Without `stoic.code`: anything else.
    Code,
}

impl Class {
    /// Whether a path of this class is implementation code.
    pub fn is_implementation(self) -> bool {
        matches!(self, Class::Listed | Class::Code)
    }

    /// What `stoic gate` says of it, after `implementation code` or `not
    /// implementation code`.
    pub fn why(self) -> &'static str {
        match self {
            Class::Spec => "a spec",
            Class::Own => "Stoic's own file",
            Class::Outside => "outside the project",
            Class::Listed => "stoic.code lists it",
            Class::Unlisted => "stoic.code doesn't list it",
            Class::Hidden => "hidden",
            Class::Test => "a test",
            Class::Doc => "a doc",
            Class::Ignored => "ignored by git",
            Class::Code => "no stoic.code: not a spec, test, doc, hidden or ignored file",
        }
    }
}

/// The [`CodePaths`] of a lock: `lock_path_or_dir` is the lock's path, or
/// its folder when that's a folder that exists. `Err` says what's wrong
/// with `stoic.code`, by line.
pub fn load(lock_path_or_dir: &Path) -> Result<CodePaths, String> {
    let dir = if lock_path_or_dir.is_dir() {
        lock_path_or_dir.to_path_buf()
    } else {
        lock_path_or_dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    };
    let (root, git) = project_root(&dir);
    let path = dir.join(FILE_NAME);
    let shown = if dir == Path::new(".") {
        FILE_NAME.to_string()
    } else {
        path.display().to_string().replace('\\', "/")
    };
    let lines = match std::fs::read_to_string(&path) {
        Ok(text) => Some(parse_lines(&text).map_err(|e| format!("{shown}:{e}"))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("reading {shown}: {e}")),
    };
    Ok(CodePaths { root, git, lines })
}

/// The project root for a lock in `dir`: the top folder of the git work
/// tree `dir` (or, before it exists, its nearest existing folder) is in,
/// or else `dir`, absolute; and whether it's git's.
fn project_root(dir: &Path) -> (PathBuf, bool) {
    let abs = nearest_absolute(dir);
    let existing = abs.ancestors().find(|a| a.is_dir()).unwrap_or(&abs);
    if let Ok(top) = crate::lock::git(existing, &["rev-parse", "--show-toplevel"]) {
        let top = PathBuf::from(top.trim());
        if let Ok(c) = crate::lock::canonical(&top) {
            return (c, true);
        }
    }
    (abs, false)
}

/// `stoic.code`'s text read; `Err` is `LINE: what's wrong`.
fn parse_lines(text: &str) -> Result<Vec<(bool, Vec<String>)>, String> {
    let mut lines = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (excluded, glob) = match line.strip_prefix('!') {
            Some(rest) => (true, rest.trim()),
            None => (false, line),
        };
        let n = i + 1;
        if glob.is_empty() {
            return Err(format!("{n}: `!` needs a glob after it"));
        }
        if glob.contains('\\') {
            return Err(format!(
                "{n}: `{glob}` has a `\\`; separate folders with `/`"
            ));
        }
        if glob.starts_with('/') {
            return Err(format!(
                "{n}: `{glob}` starts with `/`; globs are relative to the project root"
            ));
        }
        if glob.split('/').any(|p| p == "..") {
            return Err(format!(
                "{n}: `{glob}` climbs out with `..`; globs are relative to the project root"
            ));
        }
        let mut glob = glob.trim_start_matches("./").to_string();
        if glob.ends_with('/') {
            glob.push_str("**");
        }
        let parts: Vec<String> = glob
            .split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .map(str::to_string)
            .collect();
        lines.push((excluded, parts));
    }
    Ok(lines)
}

impl CodePaths {
    /// The project root, absolute: what paths are relative to.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Whether `stoic.code` declares the implementation (else the default).
    pub fn declared(&self) -> bool {
        self.lines.is_some()
    }

    /// Whether the file at `rel_to_root` (`/`-separated, relative to the
    /// project root) is implementation code.
    pub fn is_implementation(&self, rel_to_root: &str) -> bool {
        self.classify(rel_to_root).is_implementation()
    }

    /// [`CodePaths::is_implementation`] of each path, asking git once
    /// about all of them.
    pub fn implementation_of(&self, rels: &[&str]) -> Vec<bool> {
        let ignored = self.ignored(rels);
        rels.iter()
            .zip(ignored)
            .map(|(r, ig)| self.classify_with(r, ig).is_implementation())
            .collect()
    }

    /// Whether `rel_to_root` is implementation code, and why.
    pub fn classify(&self, rel_to_root: &str) -> Class {
        let ignored = self.ignored(&[rel_to_root]).pop().unwrap_or(false);
        self.classify_with(rel_to_root, ignored)
    }

    /// Which of `rels` git ignores (none outside git, or with stoic.code,
    /// where it isn't asked).
    fn ignored(&self, rels: &[&str]) -> Vec<bool> {
        let mut out = vec![false; rels.len()];
        if !self.git || self.lines.is_some() {
            return out;
        }
        let asked: Vec<(usize, String)> = rels
            .iter()
            .enumerate()
            .map(|(i, r)| (i, normalized(r).join("/")))
            .filter(|(_, r)| !r.is_empty() && !r.starts_with(".."))
            .collect();
        if asked.is_empty() {
            return out;
        }
        let input: String = asked.iter().map(|(_, r)| format!("{r}\0")).collect();
        let said = crate::program::run(
            "git",
            |git| {
                let mut c = std::process::Command::new(git);
                c.arg("-C")
                    .arg(&self.root)
                    .args(["check-ignore", "--stdin", "-z"])
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::null());
                c
            },
            |c: &mut std::process::Command| {
                use std::io::Write;
                let mut child = c.spawn()?;
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(input.as_bytes());
                }
                child.wait_with_output()
            },
        );
        if let Ok(o) = said {
            let text = String::from_utf8_lossy(&o.stdout);
            for name in text.split('\0').filter(|s| !s.is_empty()) {
                for (i, r) in &asked {
                    if r == name {
                        out[*i] = true;
                    }
                }
            }
        }
        out
    }

    fn classify_with(&self, rel: &str, ignored: bool) -> Class {
        let parts = normalized(rel);
        let name = parts.last().map(String::as_str).unwrap_or("");
        if name.ends_with(".stoic") {
            return Class::Spec;
        }
        if OWN_FILES.contains(&name) {
            return Class::Own;
        }
        if parts.is_empty() || parts[0] == ".." {
            return Class::Outside;
        }
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        if let Some(lines) = &self.lines {
            let last = lines
                .iter()
                .rev()
                .find(|(_, glob)| matches_parts(glob, &parts));
            return match last {
                Some((false, _)) => Class::Listed,
                _ => Class::Unlisted,
            };
        }
        if parts.iter().any(|p| p.starts_with('.')) {
            return Class::Hidden;
        }
        let folders = &parts[..parts.len() - 1];
        if folders.iter().any(|f| TEST_FOLDERS.contains(f))
            || name.contains(".test.")
            || name.starts_with("test_")
            || name.contains("_test.")
        {
            return Class::Test;
        }
        if name.ends_with(".md") {
            return Class::Doc;
        }
        if ignored {
            return Class::Ignored;
        }
        Class::Code
    }

    /// `path` (absolute, or from the current folder) relative to the root,
    /// `/`-separated; `../` when it's outside.
    pub fn relative(&self, path: &Path) -> Option<String> {
        crate::lock::relative(&nearest_absolute(path), &self.root).ok()
    }
}

/// A relative path's names, `.` dropped and `..` folded where it can be.
fn normalized(rel: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in rel.split(['/', '\\']) {
        match p {
            "" | "." => {}
            ".." if out.last().is_some_and(|l| l != "..") => {
                out.pop();
            }
            _ => out.push(p.to_string()),
        }
    }
    out
}

/// `p` absolute: its nearest ancestor that exists made canonical, and the
/// rest joined to it (so a file not written yet works, and symlinked
/// folders compare by where they lead).
fn nearest_absolute(p: &Path) -> PathBuf {
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut at = joined.as_path();
    loop {
        if let Ok(c) = crate::lock::canonical(at) {
            let mut out = c;
            for name in rest.iter().rev() {
                if name == ".." {
                    out.pop();
                } else if name != "." {
                    out.push(name);
                }
            }
            return out;
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                at = parent;
            }
            _ => return crate::lock::absolute(&joined),
        }
    }
}

/// Whether a glob's parts match a path's.
fn matches_parts(glob: &[String], path: &[&str]) -> bool {
    match glob.split_first() {
        None => path.is_empty(),
        Some((g, rest)) if g == "**" => {
            (0..=path.len()).any(|skip| matches_parts(rest, &path[skip..]))
        }
        Some((g, rest)) => match path.split_first() {
            Some((p, more)) => {
                matches_name(g.as_bytes(), p.as_bytes()) && matches_parts(rest, more)
            }
            None => false,
        },
    }
}

/// Whether one name matches one part of a glob: `*` any run of
/// characters, `?` one.
fn matches_name(glob: &[u8], name: &[u8]) -> bool {
    match glob.split_first() {
        None => name.is_empty(),
        Some((b'*', rest)) => (0..=name.len()).any(|skip| matches_name(rest, &name[skip..])),
        Some((b'?', rest)) => {
            match std::str::from_utf8(name)
                .ok()
                .and_then(|s| s.chars().next())
            {
                Some(c) => matches_name(rest, &name[c.len_utf8()..]),
                None => false,
            }
        }
        Some((g, rest)) => name.first() == Some(g) && matches_name(rest, &name[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(lines: Option<&str>) -> CodePaths {
        CodePaths {
            root: PathBuf::from("/p"),
            git: false,
            lines: lines.map(|t| parse_lines(t).unwrap()),
        }
    }

    #[test]
    fn without_stoic_code_everything_but_specs_tests_docs_and_hidden_files_is_code() {
        let code = at(None);
        assert!(!code.declared());
        let got: Vec<Class> = [
            "src/main.rs",
            "a.stoic",
            "spec/x.stoic",
            "stoic.lock",
            "sub/stoic.segments",
            "stoic.code",
            "tests/a.rs",
            "src/__tests__/a.js",
            "spec/helper.rb",
            "src/a.test.ts",
            "pkg/a_test.go",
            "test_a.py",
            "README.md",
            ".github/workflows/ci.yml",
            "src/.cache/x",
            "../src/main.rs",
            "Cargo.toml",
            "latest.rs",
            "contest/a.rs",
            "src/../lib/a.rs",
        ]
        .iter()
        .map(|p| code.classify(p))
        .collect();
        use Class::*;
        assert_eq!(
            got,
            vec![
                Code, Spec, Spec, Own, Own, Own, Test, Test, Test, Test, Test, Test, Doc, Hidden,
                Hidden, Outside, Code, Code, Code, Code
            ]
        );
    }

    #[test]
    fn stoic_code_lists_globs_and_the_last_line_wins() {
        let code = at(Some(
            "# code\n\nsrc/**\n!src/generated/**\nsrc/generated/keep.rs\nlib/*.c\nbin/\nCargo.t?ml\n",
        ));
        assert!(code.declared());
        let got: Vec<bool> = [
            "src/main.rs",
            "src/a/b/c.rs",
            "src/generated/x.rs",
            "src/generated/keep.rs",
            "lib/a.c",
            "lib/sub/a.c",
            "bin/x/y",
            "Cargo.toml",
            "README.md",
            "src/x.stoic",
            "src/stoic.lock",
            "../src/a.rs",
        ]
        .iter()
        .map(|p| code.is_implementation(p))
        .collect();
        assert_eq!(
            got,
            vec![
                true, true, false, true, true, false, true, true, false, false, false, false
            ]
        );
    }

    #[test]
    fn star_stays_within_a_name_and_double_star_spans_folders() {
        let code = at(Some("*.rs\n**/*.go\n"));
        assert!(code.is_implementation("a.rs"));
        assert!(!code.is_implementation("src/a.rs"));
        assert!(code.is_implementation("a.go"));
        assert!(code.is_implementation("x/y/a.go"));
    }

    #[test]
    fn bad_lines_are_errors_with_their_number() {
        assert_eq!(
            parse_lines("src/**\n!\n").unwrap_err(),
            "2: `!` needs a glob after it"
        );
        assert_eq!(
            parse_lines("/src/**\n").unwrap_err(),
            "1: `/src/**` starts with `/`; globs are relative to the project root"
        );
        assert_eq!(
            parse_lines("src\\a.rs\n").unwrap_err(),
            "1: `src\\a.rs` has a `\\`; separate folders with `/`"
        );
        assert_eq!(
            parse_lines("../lib/**\n").unwrap_err(),
            "1: `../lib/**` climbs out with `..`; globs are relative to the project root"
        );
    }

    #[test]
    fn outside_git_the_root_is_the_lock_folder() {
        let dir = std::env::temp_dir().join(format!("stoic-codepaths-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("spec")).unwrap();
        std::fs::write(dir.join("spec/stoic.code"), "src/**\n").unwrap();
        let code = load(&dir.join("spec/stoic.lock")).unwrap();
        assert!(code.declared());
        if !code.git {
            assert_eq!(
                code.root(),
                crate::lock::canonical(&dir.join("spec")).unwrap()
            );
            let rel = code.relative(&dir.join("spec/src/new/mod.rs")).unwrap();
            assert_eq!(rel, "src/new/mod.rs");
            assert!(code.is_implementation(&rel));
            assert_eq!(code.relative(&dir.join("x.rs")).unwrap(), "../x.rs");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
