//! The tests `spec/coverage.stoic` defines: one definition per name within
//! a lock, and the roots a lock covers.

use crate::support::{Project, R, Run, observe, same};

/// `D` in the spec.
const D: &str = "<m:compile @run />\n<test:t1=compile @run =>out=\"ok\" />\n";
/// `E` in the spec, b.stoic's text.
const E: &str = "<m:compile @go />\n";
/// spec/a.stoic in `S`.
const S_A: &str = "<m:f @go />\n<test:t1=f @go =>out=\"ok\" />\n";
/// `r.txt` in the spec.
const R_TXT: &str = "pass t1 out = ok\n";

/// What `stoic lock` says about `compile` in a.stoic:1 and b.stoic:1.
const TWICE: &str = "`compile` is defined in a.stoic:1 and b.stoic:1; tests of one don't see changes to the other. Define it once and reuse it (`<m:compile->a.compile>`) or bind tests to it (`=a.compile`), or give them different names.";

/// A temp project holding `files`, `(path, text)` each.
fn project(files: &[(&str, &str)]) -> Project {
    let p = Project::new();
    for (path, text) in files {
        p.write(path, text);
    }
    p
}

/// `S locked`, with r.txt.
fn s_locked() -> Result<Project, String> {
    let p = project(&[("spec/a.stoic", S_A), ("r.txt", R_TXT)]);
    p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"])
        .exit(0)?;
    Ok(p)
}

/// The lines of a verify run that start with `prefix`.
fn starting(o: &Run, prefix: &str) -> Vec<String> {
    o.lines_starting(prefix)
}

/// stdout has the line `want`.
fn has_line(o: &Run, want: &str) -> R {
    ensure!(
        o.lines().contains(&want),
        "stdout lacks the line {want:?}:\n{}",
        o.stdout
    );
    Ok(())
}

/// The `roots` of the lock at `rel`, `None` when it has none.
fn roots(p: &Project, rel: &str) -> Result<Option<Vec<String>>, String> {
    let lock = p.lock_json(rel)?;
    Ok(lock.get("roots").map(|r| {
        r.as_array()
            .map(|a| {
                a.iter()
                    .map(|v| v.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default()
    }))
}

/// `s` as a Stoic string, single-quoted.
fn q(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// `items` as a Stoic array of strings.
fn strings<S: AsRef<str>>(items: &[S]) -> String {
    let quoted: Vec<String> = items.iter().map(|s| q(s.as_ref())).collect();
    format!("[{}]", quoted.join(", "))
}

/// The locked test IDs of the lock at `rel`, in lock order, as a Stoic
/// array.
fn ids(p: &Project, rel: &str) -> Result<String, String> {
    let lock = p.lock_json(rel)?;
    let ids: Vec<&str> = lock["tests"]
        .as_array()
        .ok_or("the lock has no tests")?
        .iter()
        .map(|t| t["id"].as_str().unwrap_or(""))
        .collect();
    Ok(strings(&ids))
}

/// stdout's lines starting with `prefix`, sorted and joined by ` | `.
fn sorted_lines(o: &Run, prefix: &str) -> String {
    let mut lines = starting(o, prefix);
    lines.sort();
    lines.join(" | ")
}

/// Lines of `text`, each trimmed, joined by ` | `.
fn joined(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" | ")
}

/// `roots` as a Stoic value: an array of strings, or null.
fn roots_value(roots: &Option<Vec<String>>) -> String {
    roots.as_ref().map_or("null".to_string(), |r| strings(r))
}

/// The top-level keys of the lock at `rel`, in the order written.
fn keys_written(p: &Project, rel: &str) -> String {
    let keys: Vec<String> = p
        .read(rel)
        .lines()
        .filter_map(|l| l.strip_prefix("  \""))
        .filter_map(|l| l.split_once('"'))
        .map(|(k, _)| k.to_string())
        .collect();
    strings(&keys)
}

spec_tests! {
    fn cov_lock_refuses_a_name_defined_twice() {
        let p = project(&[("a.stoic", D), ("b.stoic", E)]);
        let o = p.stoic(&["lock", "."]);
        same(
            "stderr",
            o.stderr.as_str(),
            &format!(
                "error: {TWICE}\nerror: 1 name(s) defined in more than one file; nothing was locked\n"
            ),
        )?;
        o.exit(1)?;
        ensure!(!p.exists("stoic.lock"), "stoic.lock was written");
        observe("error", o.stderr.lines().next().unwrap_or(""))?;
        observe("files", &strings(&p.names()))
    }
    fn cov_lock_names_nested_definitions_by_line() {
        let p = project(&[
            ("a.stoic", "<cli:stoic>\n<command:compile @run />\n</cli>\n"),
            ("b.stoic", "<page:compile @go />\n"),
        ]);
        let o = p.stoic(&["lock", "a.stoic", "b.stoic"]);
        o.err_has("error: `compile` is defined in a.stoic:2 and b.stoic:1; tests of one don't see changes to the other. Define it once and reuse it (`<page:compile->a.compile>`) or bind tests to it (`=a.compile`), or give them different names.")?;
        o.exit(1)?;
        observe("error", &o.line("error: `compile`")?)?;
        observe("exit", &o.code_value())
    }
    fn cov_lock_names_every_definition() {
        let p = project(&[
            ("a.stoic", "<m:x />\n"),
            ("b.stoic", "<m:x />\n"),
            ("c.stoic", "<m:x />\n"),
        ]);
        let o = p.stoic(&["lock", "."]);
        o.err_has("error: `x` is defined in a.stoic:1, b.stoic:1 and c.stoic:1; tests of one don't see changes to the others. Define it once and reuse it (`<m:x->a.x>`) or bind tests to it (`=a.x`), or give them different names.")?;
        o.exit(1)?;
        observe("error", &o.line("error: `x`")?)?;
        observe("exit", &o.code_value())
    }
    fn cov_reuse_is_one_definition() {
        let p = project(&[
            ("a.stoic", D),
            (
                "b.stoic",
                "<m:compile->a.compile #extra />\n<test:t2=compile @run =>out=\"ok\" />\n",
            ),
            ("c.stoic", "<m:compile->b.compile />\n"),
        ]);
        let o = p.stoic(&["lock", "."]);
        o.out_is(&["locked 2 tests from 3 file(s) into stoic.lock"])?;
        o.err_empty()?;
        o.exit(0)?;
        observe("stdout", &o.stdout)?;
        observe("ids", &ids(&p, "stoic.lock")?)
    }
    fn cov_tests_bound_across_files_are_one_definition() {
        let p = project(&[
            ("a.stoic", "<m:compile #src(+\"x\") @run />\n"),
            ("b.stoic", "<test:t2=a.compile @run =>out=\"ok\" />\n"),
        ]);
        let o = p.stoic(&["lock", "."]);
        o.out_is(&["locked 2 tests from 2 file(s) into stoic.lock"])?;
        o.exit(0)?;
        observe("stdout", &o.stdout)?;
        observe("ids", &ids(&p, "stoic.lock")?)
    }
    fn cov_reuse_from_outside_the_lock_still_clashes() {
        let p = project(&[
            ("a.stoic", D),
            ("lib/c.stoic", E),
            ("b.stoic", "<m:compile->lib.c.compile />\n"),
        ]);
        let o = p.stoic(&["lock", "a.stoic", "b.stoic"]);
        o.err_has("error: `compile` is defined in a.stoic:1 and b.stoic:1; tests of one don't see changes to the other.")?;
        o.exit(1)?;
        observe("error", &o.line("error: `compile`")?)?;
        observe("exit", &o.code_value())
    }
    fn cov_tests_are_not_definitions() {
        let p = project(&[
            ("a.stoic", "<m:f @go />\n<test:compile=f @go =>out=\"ok\" />\n"),
            ("b.stoic", E),
        ]);
        let o = p.stoic(&["lock", "."]);
        o.out_is(&["locked 1 test from 2 file(s) into stoic.lock"])?;
        o.exit(0)?;
        observe("stdout", &o.stdout)?;
        observe("ids", &ids(&p, "stoic.lock")?)
    }
    fn cov_unrelated_locks_may_share_names() {
        let p = project(&[("x/a.stoic", D), ("y/b.stoic", D), ("r.txt", R_TXT)]);
        p.stoic(&["lock", "x", "--lock", "x/stoic.lock"]).exit(0)?;
        p.stoic(&["lock", "y", "--lock", "y/stoic.lock"]).exit(0)?;
        let (mut verdicts, mut exits) = (Vec::new(), Vec::new());
        for lock in ["x/stoic.lock", "y/stoic.lock"] {
            let o = p.stoic(&["verify", "r.txt", "--strict", "--lock", lock]);
            o.verdict_is("verified: 1/1 locked tests passed (1 checked, 0 asserted only, 0 examples)")?;
            o.exit(0)?;
            verdicts.push(o.verdict().to_string());
            exits.push(o.code_value());
        }
        observe("verdicts", &strings(&verdicts))?;
        observe("exits", &format!("[{}]", exits.join(", ")))
    }
    fn cov_compiling_one_file_doesnt_look_at_others() {
        let p = project(&[("a.stoic", D), ("b.stoic", E)]);
        let o = p.stoic(&["a.stoic"]);
        o.err_lacks("error")?;
        o.err_lacks("b.stoic")?;
        o.out_lacks("b.stoic")?;
        o.exit(0)?;
        observe("stdout", &joined(&o.stdout))?;
        observe("exit", &o.code_value())
    }
    fn cov_verify_reports_a_name_defined_twice() {
        let p = project(&[("a.stoic", D), ("b.stoic", E), ("r.txt", R_TXT)]);
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        p.stoic(&["lock", "b.stoic", "--lock", "b.lock"]).exit(0)?;
        let mut lock = p.lock_json("stoic.lock")?;
        let b = p.lock_json("b.lock")?;
        let entry = b["files"][0].clone();
        lock["files"]
            .as_array_mut()
            .ok_or("the lock has no files")?
            .push(entry);
        p.write(
            "stoic.lock",
            &(serde_json::to_string_pretty(&lock).expect("json") + "\n"),
        );
        std::fs::remove_file(p.path("b.lock")).map_err(|e| e.to_string())?;
        let o = p.stoic(&["verify", "r.txt"]);
        same(
            "the first line",
            o.lines().first().copied(),
            Some(format!("ERROR    {TWICE}").as_str()),
        )?;
        o.verdict_is("NOT verified: 1/1 locked tests passed (1 checked, 0 asserted only, 0 examples), 1 error(s)")?;
        ensure!(starting(&o, "DRIFT").is_empty(), "{}", o.stdout);
        o.exit(1)?;
        observe("first_line", o.lines().first().copied().unwrap_or(""))?;
        observe("verdict", o.verdict())
    }
    fn cov_lock_records_its_roots() {
        let p = project(&[("spec/a.stoic", S_A), ("c.stoic", "<m:g @go />\n")]);
        p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"])
            .exit(0)?;
        let first = roots(&p, "spec/stoic.lock")?;
        same("spec/stoic.lock's roots", first.clone(), Some(vec![".".to_string()]))?;
        let text = p.read("spec/stoic.lock");
        ensure!(
            text.starts_with("{\n  \"version\": 1,\n  \"roots\": ["),
            "roots doesn't come right after version:\n{text}"
        );
        let keys = keys_written(&p, "spec/stoic.lock");
        p.stoic(&["lock", "spec", "c.stoic"]).exit(0)?;
        let second = roots(&p, "stoic.lock")?;
        same("stoic.lock's roots", second.clone(), Some(vec!["spec".to_string()]))?;
        p.stoic(&["lock", "c.stoic"]).exit(0)?;
        let third = roots(&p, "stoic.lock")?;
        same("stoic.lock's roots", third.clone(), None)?;
        let all: Vec<String> = [first, second, third].iter().map(roots_value).collect();
        observe("roots", &format!("[{}]", all.join(", ")))?;
        observe("keys", &keys)
    }
    fn cov_strict_fails_on_an_unlocked_spec_under_a_root() {
        let p = s_locked()?;
        p.write("spec/sub/b.stoic", "<m:g @go />\n");
        let o = p.stoic(&["verify", "r.txt", "--lock", "spec/stoic.lock", "--strict"]);
        has_line(&o, "ERROR    sub/b.stoic isn't in the lock, so its tests aren't enforced; the lock covers its folder, so relock: stoic lock spec --lock spec/stoic.lock")?;
        o.verdict_is("NOT verified: 1/1 locked tests passed (1 checked, 0 asserted only, 0 examples), 1 error(s)")?;
        o.exit(1)?;
        observe("strict_error", &sorted_lines(&o, "ERROR"))?;
        observe("strict_verdict", o.verdict())?;
        let strict_exit = o.code_value();
        let o = p.stoic(&["verify", "r.txt", "--lock", "spec/stoic.lock"]);
        has_line(&o, "WARNING  sub/b.stoic isn't in the lock, so its tests aren't enforced (lock it to include it)")?;
        o.verdict_is("verified: 1/1 locked tests passed (1 checked, 0 asserted only, 0 examples)")?;
        o.exit(0)?;
        observe("warning", &sorted_lines(&o, "WARNING"))?;
        observe("verdict", o.verdict())?;
        observe("exits", &format!("[{strict_exit}, {}]", o.code_value()))
    }
    fn cov_strict_without_roots_still_warns() {
        let p = project(&[("spec/a.stoic", S_A), ("r.txt", R_TXT)]);
        p.stoic(&["lock", "spec/a.stoic", "--lock", "spec/stoic.lock"])
            .exit(0)?;
        p.write("spec/b.stoic", "<m:g @go />\n");
        let o = p.stoic(&["verify", "r.txt", "--lock", "spec/stoic.lock", "--strict"]);
        has_line(&o, "WARNING  b.stoic isn't in the lock, so its tests aren't enforced (lock it to include it)")?;
        o.verdict_is("verified: 1/1 locked tests passed (1 checked, 0 asserted only, 0 examples)")?;
        ensure!(starting(&o, "ERROR").is_empty(), "{}", o.stdout);
        o.exit(0)?;
        observe("warning", &sorted_lines(&o, "WARNING"))?;
        observe("verdict", o.verdict())?;
        observe("errors", &starting(&o, "ERROR").len().to_string())
    }
    fn cov_strict_fails_on_another_lock_under_a_root() {
        let p = s_locked()?;
        p.write("spec/b.stoic", "<m:g @go />\n<test:t2=g @go =>out=\"ok\" />\n");
        p.stoic(&["lock", "spec/b.stoic", "--lock", "spec/gaps.lock"])
            .exit(0)?;
        let unlocked = "b.stoic isn't in the lock, so its tests aren't enforced";
        let other = "gaps.lock also locks specs under this lock's roots (b.stoic); keep one lock per root, so one verify gates them all";
        let o = p.stoic(&["verify", "r.txt", "--lock", "spec/stoic.lock", "--strict"]);
        has_line(&o, &format!("ERROR    {unlocked}; the lock covers its folder, so relock: stoic lock spec --lock spec/stoic.lock"))?;
        has_line(&o, &format!("ERROR    {other}"))?;
        o.verdict_is("NOT verified: 1/1 locked tests passed (1 checked, 0 asserted only, 0 examples), 2 error(s)")?;
        o.exit(1)?;
        observe("strict_errors", &sorted_lines(&o, "ERROR"))?;
        observe("strict_verdict", o.verdict())?;
        let strict_exit = o.code_value();
        let o = p.stoic(&["verify", "r.txt", "--lock", "spec/stoic.lock"]);
        has_line(&o, &format!("WARNING  {unlocked} (lock it to include it)"))?;
        has_line(&o, &format!("WARNING  {other}"))?;
        o.verdict_is("verified: 1/1 locked tests passed (1 checked, 0 asserted only, 0 examples)")?;
        o.exit(0)?;
        observe("warnings", &sorted_lines(&o, "WARNING"))?;
        observe("verdict", o.verdict())?;
        observe("exits", &format!("[{strict_exit}, {}]", o.code_value()))
    }
    fn cov_against_ignores_roots_the_trusted_lock_lacks() {
        let p = project(&[("spec/a.stoic", S_A), ("r.txt", R_TXT)]);
        p.stoic(&["lock", "spec/a.stoic", "--lock", "spec/stoic.lock"])
            .exit(0)?;
        p.git_init()?;
        p.git_commit_all()?;
        p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"])
            .exit(0)?;
        ensure!(
            roots(&p, "spec/stoic.lock")?.is_some(),
            "relocking the folder added no roots"
        );
        let o = p.stoic(&[
            "verify",
            "r.txt",
            "--lock",
            "spec/stoic.lock",
            "--strict",
            "--against",
            "HEAD",
        ]);
        o.verdict_is("verified: 1/1 locked tests passed (1 checked, 0 asserted only, 0 examples)")?;
        ensure!(starting(&o, "DRIFT").is_empty(), "{}", o.stdout);
        o.exit(0)?;
        observe("verdict", o.verdict())?;
        observe("roots", &roots_value(&roots(&p, "spec/stoic.lock")?))?;
        observe("drift", &starting(&o, "DRIFT").len().to_string())
    }
}
