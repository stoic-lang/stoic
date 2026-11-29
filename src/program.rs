//! The programs stoic runs (git, and sh for `verify --run`), found on
//! `PATH` once per run.
//!
//! Started by name, each run searches `PATH` in the spawn itself: one
//! failed exec per folder before the one that has it. With git 14th of
//! 30 folders that was 0.35 ms per git run (0.47 ms to start one by name,
//! 0.13 by path), and a run of stoic starts up to a dozen.

use std::ffi::{OsStr, OsString};
use std::io;
use std::process::Command;
use std::sync::OnceLock;

/// `make(program)` run by `run` (spawning, or waiting for its output or
/// status), `program` being where `PATH` has `name`. When running it from
/// there fails to start, it's started by name, as it always was: what
/// would start by name still does.
pub fn run<T>(
    name: &'static str,
    make: impl Fn(&OsStr) -> Command,
    run: impl Fn(&mut Command) -> io::Result<T>,
) -> io::Result<T> {
    let make = |program: &OsStr| {
        let mut c = make(program);
        if name == "git" {
            c.envs(GIT_ENV.get().into_iter().flatten().map(|(k, v)| (k, v)));
        }
        c
    };
    let found = found(name);
    if found != name
        && let Ok(t) = run(&mut make(found))
    {
        return Ok(t);
    }
    run(&mut make(OsStr::new(name)))
}

/// What every git run gets in its environment: see [`pin_git_env`].
static GIT_ENV: OnceLock<Vec<(&'static str, OsString)>> = OnceLock::new();

/// Called once at start, from the folder stoic was started in: when
/// `GIT_DIR` is set without `GIT_WORK_TREE` (as git sets it for a linked
/// work tree's hooks), git takes the folder it runs in for the work tree's
/// top, so a run with `-C spec` would see `spec/` as the project. Pin
/// both, absolute, to what they mean here, so every git run means it.
pub fn pin_git_env() {
    GIT_ENV.get_or_init(|| {
        let (Some(dir), None) = (
            std::env::var_os("GIT_DIR"),
            std::env::var_os("GIT_WORK_TREE"),
        ) else {
            return Vec::new();
        };
        let Ok(here) = std::env::current_dir() else {
            return Vec::new();
        };
        let top = run(
            "git",
            |git| {
                let mut c = Command::new(git);
                c.args(["rev-parse", "--show-toplevel"]);
                c
            },
            Command::output,
        );
        match top {
            Ok(out) if out.status.success() => {
                let top = String::from_utf8_lossy(&out.stdout).trim().to_string();
                vec![
                    ("GIT_DIR", here.join(dir).into_os_string()),
                    ("GIT_WORK_TREE", here.join(top).into_os_string()),
                ]
            }
            _ => Vec::new(),
        }
    });
}

/// Where `PATH` has `name`, looked up once: the first of its folders with
/// an executable file by that name, as the spawn's own search finds it.
/// Just the name when there is none (or on Windows, where the search also
/// tries extensions).
fn found(name: &'static str) -> &'static OsStr {
    static GIT: OnceLock<OsString> = OnceLock::new();
    static SH: OnceLock<OsString> = OnceLock::new();
    let cell = match name {
        "git" => &GIT,
        "sh" => &SH,
        _ => return OsStr::new(name),
    };
    cell.get_or_init(|| search(name))
}

#[cfg(unix)]
fn search(name: &str) -> OsString {
    use std::os::unix::fs::PermissionsExt;
    let Some(path) = std::env::var_os("PATH") else {
        return name.into();
    };
    for dir in std::env::split_paths(&path) {
        // An empty entry is the current folder.
        let dir = if dir.as_os_str().is_empty() {
            std::path::PathBuf::from(".")
        } else {
            dir
        };
        let candidate = dir.join(name);
        if let Ok(m) = std::fs::metadata(&candidate)
            && m.is_file()
            && m.permissions().mode() & 0o111 != 0
        {
            return candidate.into_os_string();
        }
    }
    name.into()
}

#[cfg(not(unix))]
fn search(name: &str) -> OsString {
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_found_once_or_left_to_the_spawn() {
        let git = found("git");
        assert!(std::ptr::eq(git, found("git")), "looked up once");
        assert_eq!(found("other"), "other");
        // Whatever was found runs as the name would.
        let by = |p: &OsStr| {
            let mut c = Command::new(p);
            c.arg("--version");
            c
        };
        if let Ok(out) = run("git", by, Command::output) {
            let named = Command::new("git").arg("--version").output().unwrap();
            assert_eq!(out.stdout, named.stdout);
        }
    }

    #[test]
    fn what_cant_start_from_where_it_was_found_starts_by_name() {
        // `make` refuses the found path: the name is tried, once.
        let tried = std::cell::RefCell::new(Vec::new());
        let r = run(
            "git",
            |p| {
                tried.borrow_mut().push(p.to_owned());
                Command::new(if p == "git" {
                    p
                } else {
                    OsStr::new("/nonexistent/x")
                })
            },
            |c| c.arg("--version").output(),
        );
        let tried = tried.into_inner();
        assert_eq!(
            tried.last().map(OsString::as_os_str),
            Some(OsStr::new("git"))
        );
        assert_eq!(
            r.is_ok(),
            Command::new("git").arg("--version").output().is_ok()
        );
    }
}
