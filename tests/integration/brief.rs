//! `stoic brief` golden checks: the briefs for `tests/fixtures/signup_tests.stoic`,
//! `methods.stoic` and `checked.stoic` are compared with `signup_tests.brief.md`,
//! `methods.brief.md` and `checked.brief.md`.
//! Run with `UPDATE_GOLDEN=1 cargo test` to rewrite the expected files.

use std::path::Path;

use stoic::brief::{Against, brief, file_brief};
use stoic::resolve::FsLoader;

/// Compare the brief for `tests/fixtures/{name}.stoic` with `{name}.brief.md`.
fn golden(name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let src = dir.join(format!("{name}.stoic"));
    let shown = format!("tests/fixtures/{name}.stoic");
    let f = file_brief(&src, &shown, &FsLoader).expect("compiles");
    let actual = brief(&[f], None, Against::DEFAULT);
    let expected_path = dir.join(format!("{name}.brief.md"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&expected_path, &actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&expected_path).unwrap_or_else(|_| {
        panic!(
            "{} is missing (run with UPDATE_GOLDEN=1)",
            expected_path.display()
        )
    });
    assert_eq!(
        expected,
        actual,
        "brief drifted from {}",
        expected_path.display()
    );
}

#[test]
fn signup_brief_matches_golden() {
    golden("signup_tests");
}

/// Checked values: the brief adds the rule about reporting them.
#[test]
fn checked_brief_matches_golden() {
    golden("checked");
}

/// Kept comments reach the brief (as notes on their element, and a Notes
/// section for the file's); ordinary comments never do.
#[test]
fn kept_comments_brief_matches_golden() {
    golden("kept_comments");
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/kept_comments.brief.md"),
    )
    .unwrap();
    assert!(text.contains("\n### Notes\n\n- Left open:"), "{text}");
    assert!(text.contains("- Note: Shown newest first"), "{text}");
    assert!(!text.contains("private"), "{text}");
    assert!(!text.contains("<!--"), "{text}");
}

/// Methods whose handlers mention each other: a block each, and no
/// "shared state" sentence pairing them.
#[test]
fn methods_brief_matches_golden() {
    golden("methods");
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/methods.brief.md"),
    )
    .unwrap();
    assert!(!text.contains("shared"), "{text}");
    assert!(!text.contains("no rules"), "{text}");
}

fn stoic(args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_stoic"))
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run stoic")
}

#[test]
fn cli_prints_the_golden_brief() {
    // The golden brief is a repository's with an `origin/main` to trust.
    let out = stoic(&[
        "brief",
        "tests/fixtures/signup_tests.stoic",
        "--against",
        "origin/main",
    ]);
    assert!(out.status.success());
    let expected = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/signup_tests.brief.md"),
    )
    .unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
}

#[test]
fn cli_brief_says_ci_runs_the_tests_itself() {
    let out = stoic(&["brief", "tests/fixtures/signup_tests.stoic"]);
    let text = String::from_utf8(out.stdout).unwrap();
    let verify = text
        .find("stoic verify results.txt")
        .expect("verify command");
    let run = text
        .find("`--run \"<your test command>\"`")
        .expect("--run note");
    assert!(run > verify, "the --run note follows the verify command");
    assert!(text.contains("only accepts a fresh one, so the tests must really write it"));
}

#[test]
fn cli_emits_json() {
    let out = stoic(&[
        "brief",
        "tests/fixtures/signup_tests.stoic",
        "tests/fixtures/button.stoic",
        "--format",
        "json",
        "--against",
        "origin/main",
    ]);
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        v["verify"],
        "stoic verify results.txt --strict --against origin/main"
    );
    assert_eq!(v["files"][0]["path"], "tests/fixtures/signup_tests.stoic");
    assert_eq!(v["files"][0]["tests"].as_array().unwrap().len(), 10);
    assert_eq!(v["files"][1]["tests"], serde_json::json!([]));
}

#[test]
fn cli_takes_another_ref() {
    let out = stoic(&[
        "brief",
        "tests/fixtures/signup_tests.stoic",
        "--against",
        "upstream/release",
    ]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("stoic verify results.txt --strict --against upstream/release\n"),
        "{text}"
    );
    assert!(text.contains("committed in `upstream/release`"));
}

#[test]
fn cli_can_leave_against_out() {
    let out = stoic(&["brief", "tests/fixtures/signup_tests.stoic", "--no-against"]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("```sh\nstoic verify results.txt --strict\n```\n"),
        "{text}"
    );
    assert!(!text.contains("--against"), "{text}");
    assert!(text.contains("It checks against the working copy's lock."));

    let out = stoic(&[
        "brief",
        "tests/fixtures/signup_tests.stoic",
        "--no-against",
        "--format",
        "json",
    ]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["verify"], "stoic verify results.txt --strict");

    // Both at once is a mistake, not a choice.
    let out = stoic(&[
        "brief",
        "tests/fixtures/signup_tests.stoic",
        "--no-against",
        "--against",
        "origin/main",
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("contradict")
    );
}

/// A copy of the signup spec in a fresh folder outside any git repository,
/// or `None` when the temp folder happens to be inside one.
fn outside_git(name: &str) -> Option<std::path::PathBuf> {
    let dir = std::env::temp_dir().join(format!("stoic-brief-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let in_git = std::process::Command::new("git")
        .arg("-C")
        .arg(&dir)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .is_ok_and(|o| o.status.success());
    if in_git {
        eprintln!("skipped: {} is inside a git repository", dir.display());
        return None;
    }
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/signup_tests.stoic"),
        dir.join("signup_tests.stoic"),
    )
    .unwrap();
    Some(dir)
}

#[test]
fn cli_leaves_against_out_outside_git_and_says_why() {
    let Some(dir) = outside_git("nogit") else {
        return;
    };
    let spec = dir.join("signup_tests.stoic");
    let out = stoic(&["brief", spec.to_str().unwrap()]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("```sh\nstoic verify results.txt --strict\n```\n"),
        "{text}"
    );
    assert!(!text.contains("--against"), "{text}");
    assert!(text.contains(
        "\nNote: this folder isn't a git repository, so verify uses the working copy's lock.\n"
    ));
    assert!(!text.contains("committed in"));

    let out = stoic(&["brief", spec.to_str().unwrap(), "--format", "json"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["verify"], "stoic verify results.txt --strict");
    assert!(
        v["note"]
            .as_str()
            .unwrap()
            .contains("isn't a git repository")
    );

    // An explicit ref still wins.
    let out = stoic(&["brief", spec.to_str().unwrap(), "--against", "origin/main"]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("stoic verify results.txt --strict --against origin/main\n"));
    assert!(!text.contains("isn't a git repository"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A fresh git repository holding the signup spec, committed; with
/// `origin`, an `origin/main` ref points at that commit.
fn git_repo(name: &str, origin: bool) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("stoic-brief-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/signup_tests.stoic"),
        dir.join("signup_tests.stoic"),
    )
    .unwrap();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "spec"]);
    if origin {
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    }
    dir
}

#[test]
fn cli_keeps_against_inside_git() {
    // A repository with an `origin/main`: the default ref stays, with no note.
    let dir = git_repo("origin", true);
    let spec = dir.join("signup_tests.stoic");
    let out = stoic(&["brief", spec.to_str().unwrap(), "--format", "json"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        v["verify"],
        "stoic verify results.txt --strict --against origin/main"
    );
    assert!(v.get("note").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_leaves_against_out_without_origin_main_and_says_why() {
    // In git but with no remote, `--against origin/main` could only fail.
    let dir = git_repo("noremote", false);
    let spec = dir.join("signup_tests.stoic");
    let out = stoic(&["brief", spec.to_str().unwrap()]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("```sh\nstoic verify results.txt --strict\n```\n"),
        "{text}"
    );
    assert!(
        text.contains("Note: this repository has no `origin/main`"),
        "{text}"
    );
    let out = stoic(&["brief", spec.to_str().unwrap(), "--format", "json"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["verify"], "stoic verify results.txt --strict");
    assert!(v["note"].as_str().unwrap().contains("no `origin/main`"));
    // An explicit ref still wins.
    let out = stoic(&["brief", spec.to_str().unwrap(), "--against", "HEAD"]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("--against HEAD\n"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_fails_on_files_that_dont_compile() {
    let out = stoic(&["brief", "tests/fixtures/does_not_exist.stoic"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("doesn't compile"), "{err}");

    let out = stoic(&["brief"]);
    assert_eq!(out.status.code(), Some(2));
}
