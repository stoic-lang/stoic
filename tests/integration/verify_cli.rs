//! `stoic lock` and `stoic verify --against` end to end, in a temporary git
//! repository. Skipped when git isn't available.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SPEC: &str = r#"<form:f #u(>=3, +"ada", -"x") @go />
<test:t1=f #u="ada" @go =>"done" />
"#;
const RESULTS: &str = "pass f_u_accepts_ada\npass f_u_rejects_x\npass t1\n";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stoic-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn git(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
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

fn stoic(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_stoic"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn verify_against_a_ref_ignores_a_relocked_working_copy() {
    let root = scratch("against");
    if !git(&root, &["init", "-q"]) {
        eprintln!("skipping: git isn't available");
        return;
    }
    assert!(git(&root, &["config", "user.name", "stoic tests"]));
    assert!(git(&root, &["config", "user.email", "tests@stoic.invalid"]));
    std::fs::create_dir_all(root.join("forms")).unwrap();
    std::fs::write(root.join("forms/f.stoic"), SPEC).unwrap();
    std::fs::write(root.join("results.txt"), RESULTS).unwrap();

    // Before anything is committed, the ref has no lock to trust.
    let o = stoic(&root, &["lock", "."]);
    assert!(o.status.success(), "{}", text(&o));
    let o = stoic(&root, &["verify", "results.txt", "--against", "HEAD"]);
    assert!(!o.status.success());
    assert!(
        text(&o).contains("git ref `HEAD` doesn't exist"),
        "{}",
        text(&o)
    );

    assert!(git(&root, &["add", "."]));
    assert!(git(&root, &["commit", "-q", "-m", "lock"]));
    let o = stoic(&root, &["verify", "results.txt", "--against", "HEAD"]);
    assert!(o.status.success(), "{}", text(&o));

    // The agent loosens the test and relocks: plain verify is fooled…
    std::fs::write(
        root.join("forms/f.stoic"),
        SPEC.replace(r#"=>"done""#, r#"=>"anything""#),
    )
    .unwrap();
    assert!(stoic(&root, &["lock", "."]).status.success());
    assert!(stoic(&root, &["verify", "results.txt"]).status.success());

    // …but not verify against the committed lock.
    let o = stoic(&root, &["verify", "results.txt", "--against", "HEAD"]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("DRIFT    test `t1` changed"), "{out}");
    assert!(
        out.contains("DRIFT    stoic.lock differs from HEAD: relocking needs review"),
        "{out}"
    );

    let o = stoic(&root, &["verify", "results.txt", "--against", "nope"]);
    assert!(
        text(&o).contains("git ref `nope` doesn't exist"),
        "{}",
        text(&o)
    );
    let o = stoic(
        &root,
        &[
            "verify",
            "results.txt",
            "--against",
            "HEAD",
            "--lock",
            "x.lock",
        ],
    );
    assert!(
        text(&o).contains("x.lock isn't committed in `HEAD`"),
        "{}",
        text(&o)
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// The specs as a ref has them are found by their path from the repository's
/// root, however the path is spelled: on Windows, where canonical paths
/// carry a `\\?\` prefix and the temporary folder an 8.3 short name, this
/// read nothing at all once.
#[test]
fn a_ref_loader_reads_specs_as_the_ref_has_them() {
    use stoic::resolve::Loader;
    let root = scratch("ref-loader");
    if !git(&root, &["init", "-q"]) {
        eprintln!("skipping: git isn't available");
        return;
    }
    assert!(git(&root, &["config", "user.name", "stoic tests"]));
    assert!(git(&root, &["config", "user.email", "tests@stoic.invalid"]));
    std::fs::create_dir_all(root.join("forms")).unwrap();
    std::fs::write(root.join("forms/f.stoic"), SPEC).unwrap();
    assert!(git(&root, &["add", "."]));
    assert!(git(&root, &["commit", "-q", "-m", "spec"]));
    std::fs::write(root.join("forms/f.stoic"), "<edited />\n").unwrap();

    let loader = stoic::lock::RefLoader::new(&root.join("stoic.lock"), "HEAD").unwrap();
    for path in [
        root.join("forms/f.stoic"),
        root.join("forms/./f.stoic"),
        root.join("forms").join("..").join("forms").join("f.stoic"),
    ] {
        assert_eq!(
            loader.load(&path).as_deref(),
            Some(SPEC),
            "{}",
            path.display()
        );
    }
    // A file the ref doesn't have, even one on disk now, can't be read.
    std::fs::write(root.join("forms/new.stoic"), SPEC).unwrap();
    assert_eq!(loader.load(&root.join("forms/new.stoic")), None);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lock_refuses_an_id_defined_in_two_files() {
    let root = scratch("dup-ids");
    let spec = "<button:x @go />\n<test:ok=x @go =>\"y\" />\n";
    std::fs::write(root.join("a.stoic"), spec).unwrap();
    std::fs::write(root.join("b.stoic"), spec).unwrap();
    let o = stoic(&root, &["lock", "a.stoic", "b.stoic"]);
    assert!(!o.status.success());
    let t = text(&o);
    assert!(
        t.contains("`ok` is defined in both a.stoic and b.stoic"),
        "{t}"
    );
    assert!(t.contains("nothing was locked"), "{t}");
    assert!(!root.join("stoic.lock").exists());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn tests_and_lock_list_the_same_ids_across_files() {
    // Several files reusing one base (one session reads it once): `stoic
    // tests` names exactly what `stoic lock` locks, file by file.
    let root = scratch("tests-shared");
    std::fs::write(root.join("base.stoic"), SPEC).unwrap();
    for name in ["a", "b", "c"] {
        std::fs::write(
            root.join(format!("{name}.stoic")),
            format!(
                "<form:{name}f->base.f #v(+\"{name}{name}\") />\n\
                 <test:{name}_ok={name}f #u=\"ada\" @go =>\"done\" />\n"
            ),
        )
        .unwrap();
    }
    let o = stoic(&root, &["tests", ".", "--format", "json"]);
    assert!(o.status.success(), "{}", text(&o));
    let listed: Vec<(String, String)> = serde_json::from_slice::<Vec<serde_json::Value>>(&o.stdout)
        .unwrap()
        .iter()
        .map(|t| {
            let file = t["file"].as_str().unwrap().trim_start_matches("./");
            (file.to_string(), t["id"].as_str().unwrap().to_string())
        })
        .collect();
    let o = stoic(&root, &["lock", "."]);
    assert!(o.status.success(), "{}", text(&o));
    let lock: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("stoic.lock")).unwrap()).unwrap();
    let locked: Vec<(String, String)> = lock["tests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["file"].as_str().unwrap().to_string(),
                t["id"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(listed, locked);
    assert!(
        listed.contains(&("b.stoic".into(), "bf_v_accepts_bb".into())),
        "{listed:?}"
    );
    assert!(
        listed.contains(&("c.stoic".into(), "c_ok".into())),
        "{listed:?}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_lock_above_its_specs_finds_them_from_anywhere() {
    let root = scratch("lock-above");
    std::fs::create_dir_all(root.join("specs")).unwrap();
    std::fs::create_dir_all(root.join("locks")).unwrap();
    std::fs::write(root.join("specs/f.stoic"), SPEC).unwrap();
    std::fs::write(root.join("results.txt"), RESULTS).unwrap();

    // Relative to the current folder, and absolute: both stored as
    // `specs/f.stoic`, relative to the lock.
    let abs = root.join("specs/f.stoic");
    for input in ["specs/f.stoic", abs.to_str().unwrap()] {
        let o = stoic(&root, &["lock", input]);
        assert!(o.status.success(), "{}", text(&o));
        let lock = std::fs::read_to_string(root.join("stoic.lock")).unwrap();
        assert!(lock.contains(r#""path": "specs/f.stoic""#), "{lock}");
        assert!(!lock.contains(root.to_str().unwrap()), "{lock}");
        let o = stoic(&root, &["verify", "results.txt"]);
        assert!(o.status.success(), "{}", text(&o));
    }
    // From inside the specs' folder too.
    let o = stoic(
        &root.join("specs"),
        &["verify", "../results.txt", "--lock", "../stoic.lock"],
    );
    assert!(o.status.success(), "{}", text(&o));
    // A lock beside the specs' folder would have to climb out of its own.
    let o = stoic(
        &root,
        &["lock", "specs/f.stoic", "--lock", "locks/stoic.lock"],
    );
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(
        text(&o).contains("it's outside the lock's folder (locks)"),
        "{}",
        text(&o)
    );
    assert!(!root.join("locks/stoic.lock").exists());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn verify_warns_about_an_unlocked_spec_but_passes() {
    let root = scratch("unlocked");
    // Every test checks a value, which --strict asks for.
    std::fs::write(
        root.join("f.stoic"),
        "<form:f #u(>=3, +\"ada\", -\"ad\", +=>=\"ok\", -=>=\"short\") @go />\n\
         <test:t1=f #u=\"ada\" @go =>=\"done\" />\n",
    )
    .unwrap();
    std::fs::write(
        root.join("results.txt"),
        "pass f_u_accepts_ada = ok\npass f_u_rejects_ad = short\npass t1 = done\n",
    )
    .unwrap();
    assert!(stoic(&root, &["lock", "f.stoic"]).status.success());
    std::fs::write(root.join("new.stoic"), "<page />\n").unwrap();
    let o = stoic(&root, &["verify", "results.txt", "--strict"]);
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    assert!(
        t.contains("WARNING  new.stoic isn't in the lock, so its tests aren't enforced"),
        "{t}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// A locked project in a fresh folder, with `results.txt` holding `results`.
fn locked_with_results(name: &str, results: &str) -> PathBuf {
    let root = scratch(name);
    std::fs::write(root.join("f.stoic"), SPEC).unwrap();
    std::fs::write(root.join("results.txt"), results).unwrap();
    let o = stoic(&root, &["lock", "."]);
    assert!(o.status.success(), "{}", text(&o));
    root
}

#[test]
fn ids_must_match_exactly() {
    // Names that merely contain or decorate `t1` don't count as `t1`.
    for lookalike in ["t1_extra", "suite_t1", "T1"] {
        let results = format!("pass f_u_accepts_ada\npass f_u_rejects_x\npass {lookalike}\n");
        let root = locked_with_results(&format!("lookalike-{lookalike}"), &results);
        let o = stoic(&root, &["verify", "results.txt", "--strict"]);
        let out = text(&o);
        assert!(!o.status.success(), "{lookalike}\n{out}");
        assert!(out.contains("MISSING  t1"), "{out}");
        assert!(out.contains(&format!("UNKNOWN  {lookalike}")), "{out}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn a_malformed_results_file_fails_with_its_line() {
    for (name, results, needle) in [
        (
            "garbled",
            "pass f_u_accepts_ada\nPASSED t1\n",
            "error: results.txt: line 2: expected `pass`, `fail`, `skip` or `dispute`, found `PASSED`",
        ),
        (
            "xml",
            "<testsuite><testcase name=\"t1\"/></testsuite>\n",
            "error: results.txt: line 1: expected `pass`, `fail`, `skip` or `dispute`",
        ),
    ] {
        let root = locked_with_results(name, results);
        let o = stoic(&root, &["verify", "results.txt"]);
        let out = text(&o);
        assert!(!o.status.success(), "{out}");
        assert!(out.contains(needle), "{out}");
        assert!(
            out.contains("NOT verified: results.txt isn't a valid results file"),
            "{out}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

// The commands are `sh` one-liners (`printf`, `true`).
#[cfg(unix)]
#[test]
fn run_uses_only_fresh_results() {
    // The command writes passing results: verified.
    let root = locked_with_results("run-ok", "");
    let cmd = format!("printf '{}' > results.txt", RESULTS.replace('\n', "\\n"));
    let o = stoic(&root, &["verify", "results.txt", "--run", &cmd]);
    assert!(o.status.success(), "{}", text(&o));
    std::fs::remove_dir_all(&root).unwrap();

    // A stale passing file is deleted first, and a command that writes
    // nothing can't lean on it.
    let root = locked_with_results("run-stale", RESULTS);
    let o = stoic(&root, &["verify", "results.txt", "--run", "true"]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("`true` didn't write results.txt"), "{out}");
    assert!(!root.join("results.txt").exists());
    std::fs::remove_dir_all(&root).unwrap();

    // Failing tests: the command exits non-zero, the results say which.
    let root = locked_with_results("run-fail", "");
    let cmd = "printf 'pass f_u_accepts_ada\\npass f_u_rejects_x\\nfail t1: no account\\n' > results.txt; exit 1";
    let o = stoic(&root, &["verify", "results.txt", "--run", cmd]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("FAILED   t1  no account"), "{out}");
    assert!(out.contains("exited with"), "{out}");
    std::fs::remove_dir_all(&root).unwrap();
}

/// `--run` hands the command to the platform's shell as written: `sh -c`,
/// or on Windows `cmd /S /C`, quotes and redirections included. The
/// command reads the same in both (cmd's `echo` ends its lines in `\r\n`,
/// which results files may).
#[test]
fn run_passes_the_command_to_the_platform_shell_verbatim() {
    let root = locked_with_results("run-shell", "");
    let file = "my results.txt";
    let cmd = format!(
        "echo pass f_u_accepts_ada> \"{file}\" && echo pass f_u_rejects_x>> \"{file}\" && \
         echo pass t1>> \"{file}\""
    );
    let o = stoic(&root, &["verify", file, "--run", &cmd]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("verified: 3/3"), "{}", text(&o));
    std::fs::remove_dir_all(&root).unwrap();
}

/// A lock written before `=>!` read "must not" (its summary still says
/// `expect no`): the wording is rendering only, so the test's definition
/// hash is unchanged and verify finds no drift.
#[test]
fn a_lock_from_before_the_must_not_wording_still_verifies() {
    let root = scratch("must-not");
    std::fs::write(
        root.join("a.stoic"),
        "<form:f #u(>=3, +\"ada\") @go />\n\
         <test:t1=f #u=\"ada\" @go =>\"done\" =>!\"error shown\" />\n",
    )
    .unwrap();
    std::fs::write(
        root.join("stoic.lock"),
        r#"{
  "version": 1,
  "files": [
    {
      "path": "a.stoic",
      "spec": "6f58c7bf9ef0ad6d178fcb101146d7dbfa84f2a6024ca89b9a18b2519762d03c"
    }
  ],
  "tests": [
    {
      "id": "f_u_accepts_ada",
      "file": "a.stoic",
      "hash": "4e88e60605e8b2677ef6e18db8483782ce38a0c6d5567697debc882ed0856ed5",
      "summary": "`f.u` accepts \"ada\""
    },
    {
      "id": "t1",
      "file": "a.stoic",
      "hash": "f0fbd677896ef60620b408d29740ac70795d33db638839b9553526d3b6ff2a7b",
      "summary": "test of `f`: given u = \"ada\"; on go; expect \"done\"; expect no \"error shown\""
    }
  ]
}
"#,
    )
    .unwrap();
    std::fs::write(root.join("results.txt"), "pass f_u_accepts_ada\npass t1\n").unwrap();
    let o = stoic(&root, &["verify", "results.txt"]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!text(&o).contains("changed"), "{}", text(&o));
    // The test list reads the new wording; the lock is left as it was.
    let o = stoic(&root, &["tests", "a.stoic"]);
    assert!(
        text(&o).contains(r#"expect "done" (not checked); must not "error shown" (not checked)"#),
        "{}",
        text(&o)
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// The `DRIFT` lines of a verify run.
fn drift_lines(o: &Output) -> Vec<String> {
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter(|l| l.starts_with("DRIFT"))
        .map(str::to_string)
        .collect()
}

/// A spec writer tightens a field's rule (every test of the form and every
/// example of the field changes with it) and edits one test's expectation:
/// verify names the edited test on a line of its own, and the rest by target.
#[test]
fn verify_tells_edited_tests_from_ones_whose_target_changed() {
    let spec = format!(
        "<form:f #u(>=3, +\"ada\", -\"x\") @go />\n{}",
        (1..=4)
            .map(|i| format!("<test:t{i}=f #u=\"ada\" @go =>\"done {i}\" />\n"))
            .collect::<String>()
    );
    let results = "pass f_u_accepts_ada\npass f_u_rejects_x\npass t1\npass t2\npass t3\npass t4\n";
    let edited = spec
        .replace(">=3", ">=2")
        .replace(r#"=>"done 2""#, r#"=>"anything""#);
    let it = "what it tests changed (its own steps and expectations didn't)";
    let they = "what they test changed (their own steps and expectations didn't)";
    let spec_changed = "DRIFT    f.stoic: the spec changed since it was locked".to_string();

    let root = scratch("own-vs-target");
    std::fs::write(root.join("f.stoic"), &spec).unwrap();
    std::fs::write(root.join("results.txt"), results).unwrap();
    assert!(stoic(&root, &["lock", "."]).status.success());
    std::fs::write(root.join("f.stoic"), &edited).unwrap();

    let o = stoic(&root, &["verify", "results.txt"]);
    assert!(!o.status.success(), "{}", text(&o));
    assert_eq!(
        drift_lines(&o),
        [
            spec_changed.clone(),
            "DRIFT    test `t2` changed since it was locked".to_string(),
            format!("DRIFT    2 tests of `f.u`: {they}: f_u_accepts_ada, f_u_rejects_x"),
            format!("DRIFT    3 tests of `f`: {they}: t1, t3, t4"),
        ],
        "{}",
        text(&o)
    );
    assert!(
        text(&o).contains(
            "NOT verified: 6/6 locked tests passed (0 checked, 4 asserted only, 2 examples), \
             7 change(s) since the lock \
             (tests: 1 changed, 5 only through their target, 0 added, 0 removed)"
        ),
        "{}",
        text(&o)
    );

    // One line per test on request, in lock order.
    let o = stoic(&root, &["verify", "results.txt", "--per-test"]);
    assert!(!o.status.success(), "{}", text(&o));
    assert_eq!(
        drift_lines(&o),
        [
            spec_changed.clone(),
            format!("DRIFT    test `f_u_accepts_ada`: {it}"),
            format!("DRIFT    test `f_u_rejects_x`: {it}"),
            format!("DRIFT    test `t1`: {it}"),
            "DRIFT    test `t2` changed since it was locked".to_string(),
            format!("DRIFT    test `t3`: {it}"),
            format!("DRIFT    test `t4`: {it}"),
        ],
        "{}",
        text(&o)
    );

    // A lock written before `own` hashes: every test reads as changed, as
    // it always did.
    let path = root.join("stoic.lock");
    std::fs::write(root.join("f.stoic"), &spec).unwrap();
    assert!(stoic(&root, &["lock", "."]).status.success());
    let mut lock: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for t in lock["tests"].as_array_mut().unwrap() {
        assert!(t.as_object_mut().unwrap().remove("own").is_some());
    }
    std::fs::write(&path, serde_json::to_string_pretty(&lock).unwrap()).unwrap();
    let o = stoic(&root, &["verify", "results.txt"]);
    assert!(o.status.success(), "{}", text(&o));
    std::fs::write(root.join("f.stoic"), &edited).unwrap();
    let o = stoic(&root, &["verify", "results.txt"]);
    assert!(!o.status.success(), "{}", text(&o));
    let mut want = vec![spec_changed];
    for id in ["f_u_accepts_ada", "f_u_rejects_x", "t1", "t2", "t3", "t4"] {
        want.push(format!("DRIFT    test `{id}` changed since it was locked"));
    }
    assert_eq!(drift_lines(&o), want, "{}", text(&o));
    assert!(
        text(&o).contains("(tests: 6 changed, 0 only through their target, 0 added, 0 removed)"),
        "{}",
        text(&o)
    );
    std::fs::remove_dir_all(&root).unwrap();
}
