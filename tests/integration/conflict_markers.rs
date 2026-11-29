//! A `.stoic` file left with unresolved git conflict markers: one clear error
//! per conflict, from the compiler, `stoic lock`, `stoic fmt` and the
//! language server alike, both for hand-written conflicts and for the ones a
//! real `git merge` writes.

use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};
use stoic::lsp::{read_message, write_message};

const STOIC: &str = env!("CARGO_BIN_EXE_stoic");

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stoic-conflict-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Git sees none of the user's config: no signing, hooks or templates.
fn isolate(cmd: &mut Command) -> &mut Command {
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
}

fn git(dir: &Path, args: &[&str]) -> Output {
    isolate(Command::new("git").arg("-C").arg(dir))
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "user.name=stoic agent",
            "-c",
            "user.email=agent@stoic.invalid",
        ])
        .args(args)
        .output()
        .expect("git runs")
}

fn git_ok(dir: &Path, args: &[&str]) {
    let o = git(dir, args);
    assert!(o.status.success(), "git {args:?}: {o:?}");
}

fn have_git() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn stoic(dir: &Path, args: &[&str]) -> Output {
    Command::new(STOIC)
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

/// The `error: …` lines a run printed.
fn errors(o: &Output) -> Vec<String> {
    String::from_utf8_lossy(&o.stderr)
        .lines()
        .filter_map(|l| l.strip_prefix("error: "))
        .map(str::to_string)
        .collect()
}

const BASE: &str = "\
<form:signup #username(>=3) @submit />
<test:ada_signs_up=signup #username=\"ada\" @submit =>\"account exists\" />
";

/// A spec with one conflict whose sides define different tests.
const HAND_WRITTEN: &str = "\
<form:signup #username(>=3) @submit />
<<<<<<< HEAD
<test:ada_signs_up=signup #username=\"ada\" @submit =>\"account exists\" />
=======
<test:bob_signs_up=signup #username=\"bob\" @submit =>\"account exists\" />
>>>>>>> agent-b
<button:help @click />
";

#[test]
fn a_hand_written_conflict_is_one_error_everywhere() {
    let root = scratch("hand");
    std::fs::write(root.join("spec.stoic"), HAND_WRITTEN).unwrap();

    let o = stoic(&root, &["spec.stoic"]);
    assert!(!o.status.success());
    assert_eq!(
        errors(&o),
        ["unresolved git conflict (lines 2–6): resolve it, then relock"]
    );
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("spec.stoic:2:1"), "{err}");

    // `stoic lock` refuses it and writes no lock.
    let o = stoic(&root, &["lock", "spec.stoic"]);
    assert!(!o.status.success());
    assert_eq!(
        errors(&o),
        [
            "unresolved git conflict (lines 2–6): resolve it, then relock",
            "spec.stoic doesn't compile; nothing was locked",
        ]
    );
    assert!(!root.join("stoic.lock").exists());

    // `stoic fmt` refuses it and leaves it as it was.
    for args in [
        &["fmt", "spec.stoic"][..],
        &["fmt", "--check", "spec.stoic"],
    ] {
        let o = stoic(&root, args);
        assert!(!o.status.success(), "{args:?}");
        assert_eq!(
            errors(&o),
            [
                "unresolved git conflict (lines 2–6): resolve it, then relock",
                "spec.stoic has syntax errors; left unchanged",
            ],
            "{args:?}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(root.join("spec.stoic")).unwrap(),
        HAND_WRITTEN
    );

    // Resolved (one side kept), it compiles and locks.
    let resolved: String = HAND_WRITTEN
        .lines()
        .filter(|l| !l.starts_with("<<<<<<<") && !l.starts_with(">>>>>>>"))
        .take_while(|l| !l.starts_with("======="))
        .chain(std::iter::once("<button:help @click />"))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(root.join("spec.stoic"), resolved).unwrap();
    assert!(stoic(&root, &["lock", "spec.stoic"]).status.success());
    std::fs::remove_dir_all(&root).unwrap();
}

/// Two branches change the same test differently and merge: git writes the
/// markers (in diff3 style too, with the base between `|||||||` and
/// `=======`).
fn merge_conflict(name: &str, style: &str) -> (PathBuf, String) {
    let root = scratch(name);
    git_ok(&root, &["init", "-q"]);
    git_ok(&root, &["config", "merge.conflictStyle", style]);
    std::fs::write(root.join("spec.stoic"), BASE).unwrap();
    assert!(stoic(&root, &["lock", "spec.stoic"]).status.success());
    git_ok(&root, &["add", "."]);
    git_ok(&root, &["commit", "-q", "-m", "base"]);
    for (branch, expect) in [("a", "welcome shown"), ("b", "email queued")] {
        git_ok(&root, &["checkout", "-q", "-b", branch, "main"]);
        std::fs::write(
            root.join("spec.stoic"),
            BASE.replace("account exists", expect),
        )
        .unwrap();
        git_ok(&root, &["commit", "-q", "-am", branch]);
    }
    git_ok(&root, &["checkout", "-q", "a"]);
    let o = git(&root, &["merge", "-q", "b"]);
    assert!(!o.status.success(), "the merge should conflict: {o:?}");
    let text = std::fs::read_to_string(root.join("spec.stoic")).unwrap();
    assert!(
        text.contains("<<<<<<< HEAD") && text.contains(">>>>>>> b"),
        "{text}"
    );
    (root, text)
}

#[test]
fn a_real_merge_conflict_is_one_error_plus_its_duplicate() {
    if !have_git() {
        eprintln!("skipping: git isn't available");
        return;
    }
    for style in ["merge", "diff3"] {
        let (root, text) = merge_conflict(style, style);
        assert_eq!(text.contains("|||||||"), style == "diff3", "{text}");
        let lock_before = std::fs::read_to_string(root.join("stoic.lock")).unwrap();
        let o = stoic(&root, &["spec.stoic"]);
        assert!(!o.status.success());
        let errs = errors(&o);
        // The conflict, then what both sides defining `ada_signs_up` causes
        // (the base section of diff3 is skipped, so it adds nothing).
        assert_eq!(
            errs[0],
            format!(
                "unresolved git conflict (lines 2–{}): resolve it, then relock",
                if style == "diff3" { 8 } else { 6 }
            ),
            "{style}: {errs:#?}"
        );
        assert!(
            errs[1..].iter().all(|e| e.contains("ada_signs_up")),
            "{style}: {errs:#?}"
        );
        assert!(errs.len() <= 3, "{style}: {errs:#?}");

        let o = stoic(&root, &["lock", "spec.stoic"]);
        assert!(!o.status.success());
        assert!(errors(&o)[0].starts_with("unresolved git conflict"));
        assert_eq!(
            std::fs::read_to_string(root.join("stoic.lock")).unwrap(),
            lock_before,
            "{style}: the lock changed"
        );
        let o = stoic(&root, &["fmt", "spec.stoic"]);
        assert!(!o.status.success());
        assert_eq!(
            std::fs::read_to_string(root.join("spec.stoic")).unwrap(),
            text
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn the_language_server_shows_the_single_error() {
    let mut child = Command::new(STOIC)
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn stoic lsp");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut send = |v: Value| write_message(&mut stdin, &v).unwrap();
    send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }));
    assert_eq!(read_message(&mut stdout).unwrap().unwrap()["id"], 1);
    send(json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    send(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": "file:///conflict.stoic", "languageId": "stoic",
                    "version": 1, "text": HAND_WRITTEN } },
    }));
    let msg = read_message(&mut stdout).unwrap().unwrap();
    assert_eq!(msg["method"], "textDocument/publishDiagnostics");
    // Warnings about what verify can't enforce aren't part of the cascade.
    let diags: Vec<&Value> = msg["params"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| {
            d["code"]
                .as_str()
                .is_none_or(|c| !stoic::span::code::ENFORCEMENT.contains(&c))
        })
        .collect();
    assert_eq!(diags.len(), 1, "{diags:#?}");
    assert_eq!(
        diags[0]["message"],
        "unresolved git conflict (lines 2–6): resolve it, then relock"
    );
    assert_eq!(diags[0]["severity"], 1);
    assert_eq!(
        diags[0]["range"]["start"],
        json!({ "line": 1, "character": 0 })
    );
    assert_eq!(
        diags[0]["range"]["end"],
        json!({ "line": 1, "character": 12 })
    );

    send(json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown" }));
    assert_eq!(read_message(&mut stdout).unwrap().unwrap()["id"], 2);
    send(json!({ "jsonrpc": "2.0", "method": "exit" }));
    stdin.flush().unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
}
