//! The tests `spec/verify.stoic` defines: the results format, verdicts and
//! their precedence, drift, `--run`, `--against`, `--watch` and a closed
//! stdout.

use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::support::{
    self, IT, Project, R, R_PASS, T1_SUMMARY, THEY, closed_stdout, dead_pid, many_examples,
    observe, same, wait_for,
};

/// `FC`: F with every test checking a value, which `--strict` asks for.
const FC: &str = "<form:f #u(>=3, +\"ada\", -\"ad\", +=>=\"ok\", -=>=\"too short\") @go />\n\
     <test:t1=f #u=\"ada\" @go =>shown=\"done\" />\n";
/// `RC`: every test of `FC`, passing with the values it checks.
const RC: &str =
    "pass f_u_accepts_ada = ok\npass f_u_rejects_ad = too short\npass t1 shown = done\n";

/// `FC locked`, with results.txt holding `results`.
fn fc_with(results: &str) -> Result<Project, String> {
    let p = Project::with_a(FC);
    p.stoic(&["lock", "a.stoic"]).exit(0)?;
    p.write("results.txt", results);
    Ok(p)
}

/// `F locked` with results.txt holding `results`.
fn f_with(results: &str) -> Result<Project, String> {
    let p = Project::f_locked()?;
    p.write("results.txt", results);
    Ok(p)
}

fn verify(p: &Project, extra: &[&str]) -> support::Run {
    let mut args = vec!["verify", "results.txt"];
    args.extend(extra);
    p.stoic(&args)
}

/// `s` as a double-quoted Stoic string.
fn text(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `items`, each already a Stoic value, as a Stoic array.
fn array<S: AsRef<str>>(items: &[S]) -> String {
    let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    format!("[{}]", items.join(", "))
}

/// `lines` as a Stoic array of strings.
fn texts<S: AsRef<str>>(lines: &[S]) -> String {
    array(&lines.iter().map(|l| text(l.as_ref())).collect::<Vec<_>>())
}

/// A run's DRIFT lines, as a Stoic array of strings.
fn drift(o: &support::Run) -> String {
    texts(&o.lines_starting("DRIFT"))
}

/// A run's stdout lines about test `id` (`FAILED   t1  boom`, `DISPUTE  t1:
/// why`), as a Stoic array of strings.
fn lines_of(o: &support::Run, id: &str) -> String {
    let lines: Vec<&str> = o
        .lines()
        .into_iter()
        .filter(|l| {
            l.split_whitespace()
                .nth(1)
                .is_some_and(|w| w.trim_end_matches(':') == id)
        })
        .collect();
    texts(&lines)
}

/// The IDs a run lists as MISSING, as a Stoic array of strings.
fn missing_ids(o: &support::Run) -> String {
    let ids: Vec<String> = o
        .lines_starting("MISSING")
        .iter()
        .filter_map(|l| l.split_whitespace().nth(1).map(str::to_string))
        .collect();
    texts(&ids)
}

/// stderr, without its final newline.
fn stderr(o: &support::Run) -> String {
    o.stderr.trim_end_matches('\n').to_string()
}

/// `verify.line` accepts L: read without an error. Reports `{ stderr,
/// listed }`: stderr, and how many locked tests got a line on stdout.
fn line_accepted(line: &str) -> R {
    let p = f_with(&format!("pass f_u_accepts_ada\n{line}\n"))?;
    let o = verify(&p, &[]);
    o.err_lacks("error:")?;
    o.out_lacks("isn't a valid results file")?;
    ensure!(
        o.verdict().contains("locked tests passed"),
        "no verdict\n{}",
        o.stdout
    );
    let listed = o
        .lines()
        .iter()
        .filter(|l| {
            ["pass ", "MISSING ", "FAILED ", "SKIPPED ", "DISPUTE "]
                .iter()
                .any(|s| l.starts_with(s))
        })
        .count();
    observe(
        "",
        &format!("{{ stderr: {}, listed: {listed} }}", text(&o.stderr)),
    )
}

/// `verify.line` rejects L: an error naming line 2, never verified.
/// Reports `{ exit, error_line, verdict }`, error_line being the line
/// number stderr's `error: results.txt: line N: …` names.
fn line_rejected(line: &str) -> R {
    let p = f_with(&format!("pass f_u_accepts_ada\n{line}\n"))?;
    let o = verify(&p, &[]);
    o.err_starts("error: results.txt: line 2: ")?;
    o.verdict_is("NOT verified: results.txt isn't a valid results file")?;
    o.exit(1)?;
    let n = o
        .stderr
        .strip_prefix("error: results.txt: line ")
        .and_then(|rest| rest.split(':').next())
        .ok_or_else(|| format!("stderr names no line: {}", o.stderr))?;
    observe(
        "",
        &format!(
            "{{ exit: {}, error_line: {n}, verdict: {} }}",
            o.code_value(),
            text(o.verdict())
        ),
    )
}

/// `verify.run_exit` accepts N: the command writes R, exits N; verified.
/// Reports `{ exit, verdict }`.
fn run_exit(n: i32) -> R {
    let p = Project::f_locked()?;
    let cmd = format!(
        "printf '{}' > results.txt; exit {n}",
        R_PASS.replace('\n', "\\n")
    );
    let o = verify(&p, &["--run", &cmd]);
    o.verdict_is("verified: 3/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested)")?;
    o.exit(0)?;
    if n != 0 {
        o.err_has(&format!("exited with exit status: {n}"))?;
    }
    observe(
        "",
        &format!(
            "{{ exit: {}, verdict: {} }}",
            o.code_value(),
            text(o.verdict())
        ),
    )
}

const SPEC_CHANGED: &str = "DRIFT    a.stoic: the spec changed since it was locked";

/// The project of `ver_drift_grouped`: f.stoic with t1 to t4, locked,
/// every test passing, then a rule tightened and t2 edited.
fn grouped() -> Result<Project, String> {
    let mut spec = String::from("<form:f #u(>=3, +\"ada\", -\"x\") @go />\n");
    for i in 1..=4 {
        spec.push_str(&format!("<test:t{i}=f #u=\"ada\" @go =>\"done {i}\" />\n"));
    }
    let p = Project::new();
    p.write("f.stoic", &spec);
    p.write(
        "results.txt",
        "pass f_u_accepts_ada\npass f_u_rejects_x\npass t1\npass t2\npass t3\npass t4\n",
    );
    p.stoic(&["lock", "f.stoic"]).exit(0)?;
    p.edit("f.stoic", ">=3", ">=2")?;
    p.edit("f.stoic", "=>\"done 2\"", "=>\"anything\"")?;
    Ok(p)
}

/// `F locked in a git project` with R, everything committed.
fn f_in_git() -> Result<Project, String> {
    let p = f_with(R_PASS)?;
    p.git_init()?;
    p.git_commit_all()?;
    Ok(p)
}

spec_tests! {
    fn verify_line_accepts_pass_t1() {
        line_accepted("pass t1")
    }
    fn verify_line_accepts_a_comment() {
        line_accepted("# a comment")
    }
    fn verify_line_accepts_space_skip_t1_later_space() {
        line_accepted("   skip   t1   :   later  ")
    }
    fn verify_line_rejects_pass_t1() {
        line_rejected("PASS t1")
    }
    fn verify_line_rejects_pass() {
        line_rejected("pass")
    }
    fn verify_line_rejects_pass_t1_extra() {
        line_rejected("pass t1 extra")
    }
    fn verify_line_rejects_testcase_name_t1() {
        line_rejected("<testcase name=\"t1\"/>")
    }
    fn verify_line_rejects_second() {
        line_rejected("second")
    }
    fn verify_line_rejects_ok_t1_twice() {
        line_rejected("ok t1 twice")
    }
    fn verify_line_accepts_dispute_t1_the_ticket_says_done() {
        line_accepted("dispute t1: the ticket says done!")
    }
    fn verify_line_rejects_dispute_t1() {
        line_rejected("dispute t1")
    }
    fn verify_run_exit_accepts_0() {
        run_exit(0)
    }
    fn verify_run_exit_accepts_3() {
        run_exit(3)
    }

    fn ver_line_errors() {
        let p = Project::f_locked()?;
        let mut exits = Vec::new();
        for (label, results, error) in [
            ("passed", "pass f_u_accepts_ada\nPASSED t1\n", "error: results.txt: line 2: expected `pass`, `fail`, `skip` or `dispute`, found `PASSED`"),
            ("no_id", "pass\n", "error: results.txt: line 1: `pass` needs a test ID, like `pass ada_signs_up`"),
            ("extra", "pass t1 extra\n", "error: results.txt: line 1: expected `:` before the message after `t1`, found `extra`"),
        ] {
            p.write("results.txt", results);
            let o = verify(&p, &[]);
            o.err_is(error)?;
            o.exit(1)?;
            observe(label, &stderr(&o))?;
            exits.push(o.code_value());
        }
        observe("exits", &array(&exits))
    }
    fn ver_line_starts_with_a_status() {
        let p = Project::f_locked()?;
        let mut exits = Vec::new();
        for (label, results, error) in [
            ("second", "second\n", "error: results.txt: line 1: expected `pass`, `fail`, `skip` or `dispute`, found `second`"),
            ("ok", "ok t1 twice\n", "error: results.txt: line 1: expected `pass`, `fail`, `skip` or `dispute`, found `ok`"),
        ] {
            p.write("results.txt", results);
            let o = verify(&p, &[]);
            o.err_is(error)?;
            o.exit(1)?;
            observe(label, &stderr(&o))?;
            exits.push(o.code_value());
        }
        observe("exits", &array(&exits))
    }
    fn ver_unknown_once() {
        let p = f_with(&format!(
            "{R_PASS}pass extra\npass other\nfail extra: x\nskip extra: y\n"
        ))?;
        let o = verify(&p, &["--strict"]);
        same(
            "the UNKNOWN lines",
            o.lines_starting("UNKNOWN"),
            vec![
                "UNKNOWN  extra  (not in the lock; reported 3 times)".to_string(),
                "UNKNOWN  other  (not in the lock)".to_string(),
            ],
        )?;
        o.exit(1)?;
        observe("unknown", &texts(&o.lines_starting("UNKNOWN")))?;
        observe("exit", &o.code_value())
    }
    fn ver_garbled_bytes_name_their_line() {
        let p = Project::f_locked()?;
        p.write_bytes("results.txt", b"pass f_u_accepts_ada\npass \xff\npass t1\n");
        let o = verify(&p, &[]);
        o.err_is("error: results.txt: line 2: not valid UTF-8")?;
        o.verdict_is("NOT verified: results.txt isn't a valid results file")?;
        o.exit(1)?;
        observe("stderr", &stderr(&o))?;
        observe("summary", o.verdict())?;
        observe("exit", &o.code_value())
    }
    fn ver_garbled_bytes_first_bad_line() {
        let p = Project::f_locked()?;
        p.write_bytes("results.txt", b"PASSED t1\npass \xff\npass t1\n");
        let o = verify(&p, &[]);
        o.err_is("error: results.txt: line 1: expected `pass`, `fail`, `skip` or `dispute`, found `PASSED`")?;
        o.exit(1)?;
        observe("stderr", &stderr(&o))?;
        observe("exit", &o.code_value())
    }
    fn ver_all_pass() {
        let p = f_with(R_PASS)?;
        let o = verify(&p, &[]);
        o.out_is(&[
            "pass     f_u_accepts_ada",
            "pass     f_u_rejects_x",
            "pass     t1",
            "",
            "verified: 3/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested)",
        ])?;
        o.exit(0)?;
        o.err_empty()?;
        observe("stdout", &texts(&o.lines()))?;
        observe("exit", &o.code_value())
    }
    fn ver_counts_what_a_pass_proves() {
        let p = Project::new();
        p.write(
            "c.stoic",
            "<form:f #u(>=3, <=9, +\"ada\", -\"x\") #n(|null) @go />\n\
             <test:t1=f #u=\"ada\" @go =>\"done\" />\n\
             <test:t2=f #u=\"ada\" @go =>shown=\"done\" />\n",
        );
        p.stoic(&["lock", "c.stoic"]).exit(0)?;
        let rest = "pass f_u_accepts_ada\npass f_u_rejects_x\npass t2 shown = done\n";
        p.write("results.txt", &format!("pass t1\n{rest}"));
        let o = verify(&p, &[]);
        o.exit(0)?;
        observe("passed", o.verdict())?;
        p.write("results.txt", &format!("fail t1\n{rest}"));
        let o = verify(&p, &[]);
        o.exit(1)?;
        observe("failed", o.verdict())
    }
    fn ver_missing() {
        let p = f_with("pass f_u_accepts_ada\npass f_u_rejects_x\n")?;
        let o = verify(&p, &[]);
        o.out_has(&format!("MISSING  t1  ({T1_SUMMARY})\n"))?;
        o.verdict_is("NOT verified: 2/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested)")?;
        o.exit(1)?;
        observe("missing", &o.line("MISSING")?)?;
        observe("summary", o.verdict())?;
        observe("exit", &o.code_value())
    }
    fn ver_failed() {
        let p = f_with(&R_PASS.replace("pass t1", "fail t1"))?;
        let o = verify(&p, &[]);
        o.out_has("FAILED   t1  failed\n")?;
        o.verdict_is("NOT verified: 2/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested)")?;
        o.exit(1)?;
        observe("failed", &o.line("FAILED")?)?;
        observe("summary", o.verdict())?;
        observe("exit", &o.code_value())
    }
    fn ver_skip_beats_pass() {
        let (mut t1, mut exits) = (Vec::new(), Vec::new());
        for results in [format!("skip t1: later\n{R_PASS}"), format!("{R_PASS}skip t1: later\n")] {
            let p = f_with(&results)?;
            let o = verify(&p, &[]);
            o.out_has("SKIPPED  t1  later\n")?;
            o.exit(1)?;
            t1.push(lines_of(&o, "t1"));
            exits.push(o.code_value());
        }
        observe("t1_lines", &array(&t1))?;
        observe("exits", &array(&exits))
    }
    fn ver_fail_beats_all() {
        let base = "pass f_u_accepts_ada\npass f_u_rejects_x\n";
        let (mut t1, mut exits) = (Vec::new(), Vec::new());
        for order in [
            ["pass t1", "fail t1: boom", "skip t1: later"],
            ["fail t1: boom", "pass t1", "skip t1: later"],
            ["skip t1: later", "fail t1: boom", "pass t1"],
            ["skip t1: later", "pass t1", "fail t1: boom"],
        ] {
            let p = f_with(&format!("{base}{}\n", order.join("\n")))?;
            let o = verify(&p, &[]);
            o.out_has("FAILED   t1  boom\n")?;
            o.exit(1)?;
            t1.push(lines_of(&o, "t1"));
            exits.push(o.code_value());
        }
        observe("t1_lines", &array(&t1))?;
        observe("exits", &array(&exits))
    }
    fn ver_dispute_listed_first() {
        let p = f_with("pass f_u_accepts_ada\npass f_u_rejects_x\ndispute t1: the ticket says done!\n")?;
        let o = verify(&p, &[]);
        o.exit(1)?;
        let first = o.lines().first().copied().unwrap_or("").to_string();
        let t1: Vec<&str> = o.lines().into_iter().filter(|l| l.contains(" t1")).collect();
        same("t1's lines", t1, vec![first.as_str()])?;
        observe("dispute", &first)?;
        observe("summary", o.verdict())
    }
    fn ver_dispute_beats_every_report() {
        let base = "pass f_u_accepts_ada\npass f_u_rejects_x\n";
        let (mut t1, mut exits) = (Vec::new(), Vec::new());
        for order in [
            ["pass t1", "dispute t1: wrong", "fail t1: boom"],
            ["fail t1: boom", "pass t1", "dispute t1: wrong"],
            ["dispute t1: wrong", "fail t1: boom", "pass t1"],
        ] {
            let p = f_with(&format!("{base}{}\n", order.join("\n")))?;
            let o = verify(&p, &[]);
            o.out_has("DISPUTE  t1: wrong\n")?;
            o.out_lacks("FAILED")?;
            o.exit(1)?;
            t1.push(lines_of(&o, "t1"));
            exits.push(o.code_value());
        }
        observe("t1_lines", &array(&t1))?;
        observe("exits", &array(&exits))
    }
    fn ver_dispute_needs_a_reason() {
        let p = f_with("pass f_u_accepts_ada\ndispute t1\n")?;
        let o = verify(&p, &[]);
        o.exit(1)?;
        observe("error", &o.line("error:")?)
    }
    fn ver_first_message_shown() {
        let p = f_with("pass f_u_accepts_ada\npass f_u_rejects_x\nfail t1: a\nfail t1: b\n")?;
        let o = verify(&p, &[]);
        o.out_has("FAILED   t1  a\n")?;
        o.out_lacks("FAILED   t1  b")?;
        observe("t1_lines", &lines_of(&o, "t1"))
    }
    fn ver_several_results_files() {
        let p = Project::f_locked()?;
        p.write("a.txt", "pass f_u_accepts_ada\npass t1\n");
        p.write("b.txt", "pass f_u_rejects_x\nskip t1: flaky\n");
        let mut exits = Vec::new();
        let o = p.stoic(&["verify", "a.txt", "b.txt"]);
        o.out_has("SKIPPED  t1  flaky\n")?;
        o.exit(1)?;
        observe("together", &o.line("SKIPPED")?)?;
        exits.push(o.code_value());
        p.write("b.txt", "pass f_u_rejects_x\n");
        let o = p.stoic(&["verify", "a.txt", "b.txt"]);
        o.verdict_is("verified: 3/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested)")?;
        o.exit(0)?;
        observe("without_skip", o.verdict())?;
        exits.push(o.code_value());
        let o = p.stoic(&["verify", "a.txt"]);
        o.out_has("MISSING  f_u_rejects_x")?;
        o.exit(1)?;
        observe("alone", &o.line("MISSING")?)?;
        exits.push(o.code_value());
        observe("exits", &array(&exits))
    }
    fn ver_exact_ids() {
        let (mut missing, mut unknown, mut exits) = (Vec::new(), Vec::new(), Vec::new());
        for lookalike in ["t1_extra", "suite_t1", "T1"] {
            let p = f_with(&R_PASS.replace("pass t1", &format!("pass {lookalike}")))?;
            let o = verify(&p, &["--strict"]);
            o.out_has("MISSING  t1")?;
            o.out_has(&format!("UNKNOWN  {lookalike}  (not in the lock)"))?;
            o.exit(1)?;
            missing.push(missing_ids(&o));
            unknown.push(texts(&o.lines_starting("UNKNOWN")));
            exits.push(o.code_value());
        }
        observe("missing", &array(&missing))?;
        observe("unknown", &array(&unknown))?;
        observe("exits", &array(&exits))
    }
    fn ver_unknown_without_strict() {
        let p = f_with(&format!("{R_PASS}pass extra\n"))?;
        let o = verify(&p, &[]);
        o.verdict_is("verified: 3/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested)")?;
        o.exit(0)?;
        ensure!(o.lines_starting("UNKNOWN").is_empty(), "{}", o.stdout);
        observe("summary", o.verdict())?;
        observe("unknown", &texts(&o.lines_starting("UNKNOWN")))?;
        observe("exit", &o.code_value())
    }
    fn ver_unknown_strict() {
        let p = fc_with(&format!("{RC}pass extra\n"))?;
        let o = verify(&p, &["--strict"]);
        o.out_has("UNKNOWN  extra  (not in the lock)\n")?;
        o.verdict_is("NOT verified: 3/3 locked tests passed (3 checked, 0 asserted only, 0 examples)")?;
        o.exit(1)?;
        observe("unknown", &o.line("UNKNOWN")?)?;
        observe("summary", o.verdict())?;
        observe("exit", &o.code_value())
    }

    fn ver_drift_spec_only() {
        let p = f_with(R_PASS)?;
        p.edit("a.stoic", "<form", "<!--! left open: trimming -->\n\n<form")?;
        let o = verify(&p, &[]);
        ensure!(
            o.stdout.starts_with("DRIFT    a.stoic: the spec changed since it was locked, but none of its tests did: review the change and relock\n"),
            "{}",
            o.stdout
        );
        o.verdict_is("NOT verified: 3/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested), 1 change(s) since the lock")?;
        o.exit(1)?;
        observe("first_line", o.lines().first().copied().unwrap_or(""))?;
        observe("summary", o.verdict())?;
        observe("exit", &o.code_value())
    }
    fn ver_drift_test_changed() {
        let p = f_with(R_PASS)?;
        p.edit("a.stoic", "=>\"done\"", "=>\"done!\"")?;
        let o = verify(&p, &[]);
        o.drift_is(&[SPEC_CHANGED, "DRIFT    test `t1` changed since it was locked"])?;
        o.verdict_is("NOT verified: 3/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested), 2 change(s) since the lock (tests: 1 changed, 0 only through their target, 0 added, 0 removed)")?;
        observe("drift", &drift(&o))?;
        observe("summary", o.verdict())
    }
    fn ver_drift_target_only() {
        let p = f_with(R_PASS)?;
        p.edit("a.stoic", "@go />\n<test", "@go! />\n<test")?;
        let o = verify(&p, &[]);
        o.drift_is(&[SPEC_CHANGED, &format!("DRIFT    test `t1`: {IT}")])?;
        o.verdict_ends("(tests: 0 changed, 1 only through their target, 0 added, 0 removed)")?;
        observe("drift", &drift(&o))?;
        observe("summary", o.verdict())
    }
    fn ver_drift_grouped() {
        let p = grouped()?;
        let o = verify(&p, &[]);
        o.drift_is(&[
            "DRIFT    f.stoic: the spec changed since it was locked",
            "DRIFT    test `t2` changed since it was locked",
            &format!("DRIFT    2 tests of `f.u`: {THEY}: f_u_accepts_ada, f_u_rejects_x"),
            &format!("DRIFT    3 tests of `f`: {THEY}: t1, t3, t4"),
        ])?;
        o.verdict_is("NOT verified: 6/6 locked tests passed (0 checked, 4 asserted only, 2 examples), 7 change(s) since the lock (tests: 1 changed, 5 only through their target, 0 added, 0 removed)")?;
        observe("drift", &drift(&o))?;
        observe("summary", o.verdict())
    }
    fn ver_drift_per_test() {
        let p = grouped()?;
        let o = verify(&p, &["--per-test"]);
        o.drift_is(&[
            "DRIFT    f.stoic: the spec changed since it was locked",
            &format!("DRIFT    test `f_u_accepts_ada`: {IT}"),
            &format!("DRIFT    test `f_u_rejects_x`: {IT}"),
            &format!("DRIFT    test `t1`: {IT}"),
            "DRIFT    test `t2` changed since it was locked",
            &format!("DRIFT    test `t3`: {IT}"),
            &format!("DRIFT    test `t4`: {IT}"),
        ])?;
        observe("drift", &drift(&o))
    }
    fn ver_drift_added_removed() {
        let p = f_with(R_PASS)?;
        p.edit("a.stoic", "<test:t1=f #u=\"ada\"", "<test:t2=f #u=\"adb\"")?;
        let o = verify(&p, &[]);
        o.drift_is(&[
            SPEC_CHANGED,
            "DRIFT    test `t1` was removed from a.stoic",
            "DRIFT    test `t2` in a.stoic isn't locked",
        ])?;
        o.verdict_ends("3 change(s) since the lock (tests: 0 changed, 0 only through their target, 1 added, 1 removed)")?;
        observe("drift", &drift(&o))?;
        observe("summary", o.verdict())
    }
    fn ver_drift_renamed() {
        let p = fc_with(RC)?;
        p.edit("a.stoic", "<test:t1=", "<test:t2=")?;
        p.edit("a.stoic", "=>shown=\"done\"", "=>shown=\"done!\"")?;
        let o = verify(&p, &[]);
        o.drift_is(&[
            SPEC_CHANGED,
            "DRIFT    test `t1` in a.stoic was renamed `t2` (same target and steps)",
        ])?;
        let values = o.lines_starting("VALUE");
        same("the VALUE lines", values.len(), 1)?;
        o.verdict_ends("(tests: 0 changed, 0 only through their target, 0 added, 0 removed, 1 renamed)")?;
        observe("drift", &drift(&o))?;
        observe("value", &values[0])?;
        observe("summary", o.verdict())
    }
    fn ver_drift_broken_spec() {
        let p = f_with(R_PASS)?;
        p.edit("a.stoic", "@go />\n<test", "@go\n<test")?;
        let o = verify(&p, &[]);
        o.drift_is(&["DRIFT    a.stoic doesn't compile: expected `>` or `/>` to close `<form`"])?;
        o.exit(1)?;
        observe("drift", &drift(&o))?;
        observe("exit", &o.code_value())
    }
    fn ver_drift_removed_file() {
        let p = f_with(R_PASS)?;
        std::fs::remove_file(p.path("a.stoic")).map_err(|e| e.to_string())?;
        let o = verify(&p, &[]);
        o.exit(1)?;
        observe("drift", &drift(&o))?;
        observe("exit", &o.code_value())
    }
    fn ver_drift_old_lock() {
        let p = f_with(R_PASS)?;
        p.strip_own()?;
        let o = verify(&p, &[]);
        o.verdict_is("verified: 3/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested)")?;
        o.exit(0)?;
        observe("before", o.verdict())?;
        p.edit("a.stoic", ">=3", ">=2")?;
        let o = verify(&p, &[]);
        o.drift_is(&[
            SPEC_CHANGED,
            "DRIFT    test `f_u_accepts_ada` changed since it was locked",
            "DRIFT    test `f_u_rejects_x` changed since it was locked",
            "DRIFT    test `t1` changed since it was locked",
        ])?;
        o.verdict_ends("(tests: 3 changed, 0 only through their target, 0 added, 0 removed)")?;
        observe("drift", &drift(&o))?;
        observe("after", o.verdict())
    }
    fn ver_must_not_wording() {
        let p = Project::with_a(
            "<form:f #u(>=3, +\"ada\") @go />\n<test:t1=f #u=\"ada\" @go =>\"done\" =>!\"error shown\" />\n",
        );
        // Written by a stoic from before `=>!` read "must not".
        p.write(
            "stoic.lock",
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
        );
        p.write("results.txt", "pass f_u_accepts_ada\npass t1\n");
        let o = verify(&p, &[]);
        o.verdict_is("verified: 2/2 locked tests passed (0 checked, 1 asserted only, 1 example; 1 rule untested)")?;
        o.exit(0)?;
        ensure!(o.lines_starting("DRIFT").is_empty(), "{}", o.stdout);
        observe("summary", o.verdict())?;
        observe("drift", &drift(&o))?;
        observe("exit", &o.code_value())
    }
    fn ver_duplicate_in_lock() {
        let p = f_with(R_PASS)?;
        let mut lock = p.lock_json("stoic.lock")?;
        let tests = lock["tests"].as_array_mut().ok_or("no tests")?;
        let t1 = tests[2].clone();
        tests.push(t1);
        p.write("stoic.lock", &serde_json::to_string_pretty(&lock).expect("json"));
        let o = verify(&p, &[]);
        o.out_has("DRIFT    test ID `t1` is locked twice in a.stoic\n")?;
        o.exit(1)?;
        observe("drift", &drift(&o))?;
        observe("exit", &o.code_value())
    }
    fn ver_unlocked_neighbour() {
        let p = fc_with(RC)?;
        p.write("b.stoic", "<page />\n");
        let o = verify(&p, &["--strict"]);
        o.out_has("WARNING  b.stoic isn't in the lock, so its tests aren't enforced (lock it to include it)\n")?;
        o.verdict_is("verified: 3/3 locked tests passed (3 checked, 0 asserted only, 0 examples)")?;
        o.exit(0)?;
        observe("warning", &o.line("WARNING")?)?;
        observe("summary", o.verdict())?;
        observe("exit", &o.code_value())
    }
    fn ver_lock_path_in_hidden_folder() {
        let p = f_with(R_PASS)?;
        p.write(".shadow/a.stoic", &p.read("a.stoic"));
        let lock = p.read("stoic.lock").replace("\"a.stoic\"", "\".shadow/a.stoic\"");
        p.write("stoic.lock", &lock);
        p.edit("a.stoic", "=>\"done\"", "=>\"anything\"")?;
        let o = verify(&p, &[]);
        o.exit(1)?;
        observe("error", &o.line("ERROR")?)?;
        observe("summary", o.verdict())
    }
    fn ver_lock_path_with_backslashes() {
        let p = f_with(R_PASS)?;
        p.write(".shadow/a.stoic", &p.read("a.stoic"));
        let lock = p.read("stoic.lock").replace("\"a.stoic\"", "\".shadow\\\\a.stoic\"");
        p.write("stoic.lock", &lock);
        p.edit("a.stoic", "=>\"done\"", "=>\"anything\"")?;
        let o = verify(&p, &[]);
        o.exit(1)?;
        observe("error", &o.line("ERROR")?)
    }
    fn ver_lock_path_outside_its_folder() {
        let p = f_with(R_PASS)?;
        let lock = p.read("stoic.lock").replace("\"a.stoic\"", "\"../a.stoic\"");
        p.write("sub/stoic.lock", &lock);
        std::fs::remove_file(p.path("stoic.lock")).map_err(|e| e.to_string())?;
        let o = verify(&p, &["--lock", "sub/stoic.lock"]);
        o.exit(1)?;
        observe("error", &o.line("ERROR")?)
    }
    fn ver_lock_path_through_a_symlink() {
        use std::os::unix::fs::symlink;
        // A path in stoic.lock through vis, a symlink to `to`, which holds a
        // copy of a.stoic before t1 changed.
        let through = |to: &str| -> Result<String, String> {
            let p = f_with(R_PASS)?;
            p.write(&format!("{to}/a.stoic"), &p.read("a.stoic"));
            symlink(to, p.path("vis")).map_err(|e| e.to_string())?;
            let lock = p.read("stoic.lock").replace("\"a.stoic\"", "\"vis/a.stoic\"");
            p.write("stoic.lock", &lock);
            p.edit("a.stoic", "=>\"done\"", "=>\"anything\"")?;
            let o = verify(&p, &[]);
            o.exit(1)?;
            o.line("ERROR")
        };
        let hidden = through(".shadow")?;
        let in_sight = through("real")?;
        // The locked file itself a symlink to a hidden copy.
        let p = f_with(R_PASS)?;
        p.write(".shadow/a.stoic", &p.read("a.stoic"));
        std::fs::remove_file(p.path("a.stoic")).map_err(|e| e.to_string())?;
        symlink(".shadow/a.stoic", p.path("a.stoic")).map_err(|e| e.to_string())?;
        let o = verify(&p, &[]);
        o.exit(1)?;
        observe("error", &hidden)?;
        observe("in_sight", &in_sight)?;
        observe("file", &o.line("ERROR")?)
    }
    fn ver_ignores_temp_files() {
        let p = f_with(R_PASS)?;
        p.write(&format!(".stoic.lock.{}-0.tmp", dead_pid()), "{ half a lo");
        let o = verify(&p, &[]);
        o.verdict_is("verified: 3/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested)")?;
        o.exit(0)?;
        observe("summary", o.verdict())?;
        observe("exit", &o.code_value())
    }
    fn ver_lock_in_subfolder() {
        let p = Project::new();
        p.write("results.txt", R_PASS);
        p.write("spec/a.stoic", crate::support::F);
        p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"]).exit(0)?;
        let o = verify(&p, &[]);
        o.exit(1)?;
        let os = std::fs::read(p.path("stoic.lock"))
            .err()
            .ok_or("stoic.lock exists")?
            .to_string();
        observe("stderr", &stderr(&o).replacen(&os, "OS_ERROR", 1))
    }
    fn ver_lock_missing() {
        let p = Project::new();
        p.write("results.txt", R_PASS);
        let o = verify(&p, &[]);
        o.err_starts("error: reading stoic.lock: ")?;
        ensure!(o.stderr.ends_with(" (create it with `stoic lock FILE...`)\n"), "stderr: {}", o.stderr);
        o.exit(1)?;
        // The operating system's wording is left open: name it OS_ERROR.
        let os = std::fs::read(p.path("stoic.lock"))
            .err()
            .ok_or("stoic.lock exists")?
            .to_string();
        observe("stderr", &stderr(&o).replacen(&os, "OS_ERROR", 1))?;
        observe("exit", &o.code_value())
    }
    fn ver_lock_invalid() {
        let p = Project::new();
        p.write("results.txt", R_PASS);
        p.write("bad.lock", "{");
        let o = verify(&p, &["--lock", "bad.lock"]);
        o.err_starts("error: bad.lock isn't a valid lock: ")?;
        o.exit(1)?;
        // The JSON parser's wording is left open: name it JSON_ERROR.
        let json = serde_json::from_str::<serde_json::Value>("{")
            .err()
            .ok_or("`{` parsed")?
            .to_string();
        observe("stderr", &stderr(&o).replacen(&json, "JSON_ERROR", 1))?;
        observe("exit", &o.code_value())
    }

    fn ver_run_needs_fresh_results() {
        let p = f_with(R_PASS)?;
        let o = verify(&p, &["--run", "true"]);
        o.err_is("error: `true` didn't write results.txt; the tests must write their results there (`stoic harness --lang node|python|sh` prints a reporter that does)")?;
        o.verdict_is("NOT verified: no fresh results")?;
        o.exit(1)?;
        ensure!(!p.exists("results.txt"), "results.txt is still there");
        observe("stderr", &stderr(&o))?;
        observe("summary", o.verdict())?;
        observe("exit", &o.code_value())?;
        observe("files", &texts(&p.names()))
    }
    fn ver_run_deletes_first() {
        let p = f_with(R_PASS)?;
        let o = verify(
            &p,
            &["--run", "test -e results.txt && echo stale > seen.txt; printf 'pass t1\\n' > results.txt"],
        );
        ensure!(!p.exists("seen.txt"), "results.txt was still there when the command ran");
        o.out_has("MISSING  f_u_accepts_ada")?;
        o.exit(1)?;
        observe("files", &texts(&p.names()))?;
        observe("missing", &missing_ids(&o))?;
        observe("exit", &o.code_value())
    }
    fn ver_run_names_the_results() {
        let p = Project::f_locked()?;
        p.mkdir("out");
        let cmd = "cd out && printf 'pass f_u_accepts_ada\\npass f_u_rejects_x\\npass t1\\n' >> \"$STOIC_RESULTS\"";
        let o = p.stoic(&["verify", "out/results-a.txt", "--run", cmd]);
        ensure!(!o.stderr.contains("didn't write"), "stderr: {}", o.stderr);
        observe("verdict", o.verdict())
    }
    fn ver_run_failing_tests() {
        let p = Project::f_locked()?;
        let cmd = "printf 'pass f_u_accepts_ada\\npass f_u_rejects_x\\nfail t1: no account\\n' > results.txt; exit 1";
        let o = verify(&p, &["--run", cmd]);
        o.out_has("FAILED   t1  no account\n")?;
        o.err_has(&format!("note: `{cmd}` exited with"))?;
        o.exit(1)?;
        observe("failed", &o.line("FAILED")?)?;
        observe("note", &o.line("note:")?.replacen(cmd, "CMD", 1))?;
        observe("exit", &o.code_value())
    }

    fn ver_against_trusts_the_ref() {
        let p = f_in_git()?;
        p.edit("a.stoic", "=>\"done\"", "=>\"anything\"")?;
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        let o = verify(&p, &[]);
        o.verdict_is("verified: 3/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested)")?;
        o.exit(0)?;
        observe("plain", o.verdict())?;
        let plain_exit = o.code_value();
        let o = verify(&p, &["--against", "HEAD"]);
        o.drift_is(&[
            SPEC_CHANGED,
            "DRIFT    test `t1` changed since it was locked",
            "DRIFT    stoic.lock differs from HEAD: relocking needs review",
        ])?;
        o.exit(1)?;
        observe("drift", &drift(&o))?;
        observe("exits", &array(&[plain_exit, o.code_value()]))
    }
    fn ver_against_compares_content() {
        let p = f_in_git()?;
        let lock = p.lock_json("stoic.lock")?;
        p.write("stoic.lock", &serde_json::to_string(&lock).expect("json"));
        let o = verify(&p, &["--against", "HEAD"]);
        o.verdict_is("verified: 3/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested)")?;
        ensure!(o.lines_starting("DRIFT").is_empty(), "{}", o.stdout);
        o.exit(0)?;
        observe("summary", o.verdict())?;
        observe("drift", &drift(&o))?;
        observe("exit", &o.code_value())
    }
    fn ver_against_old_lock_relocked() {
        let p = f_with(R_PASS)?;
        p.strip_own()?;
        p.git_init()?;
        p.git_commit_all()?;
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        ensure!(p.read("stoic.lock").contains("\"own\""), "relocking didn't add own hashes");
        let own = p.hashes()?.iter().filter(|(_, _, own)| !own.is_empty()).count();
        let o = verify(&p, &["--against", "HEAD"]);
        o.verdict_is("verified: 3/3 locked tests passed (0 checked, 1 asserted only, 2 examples; 1 rule untested)")?;
        o.exit(0)?;
        observe("own", &own.to_string())?;
        observe("summary", o.verdict())?;
        observe("exit", &o.code_value())
    }
    fn ver_against_missing_ref() {
        let p = f_in_git()?;
        p.git(&["remote", "add", "origin", "https://example.invalid/stoic.git"])?;
        let o = verify(&p, &["--against", "origin/main"]);
        o.err_is("error: git ref `origin/main` doesn't exist (fetch it with `git fetch origin main`; in GitHub Actions, check out with `fetch-depth: 0`)")?;
        o.exit(1)?;
        observe("stderr", &stderr(&o))?;
        observe("exit", &o.code_value())
    }
    fn ver_against_uncommitted_lock() {
        let p = f_in_git()?;
        let o = verify(&p, &["--against", "HEAD", "--lock", "other.lock"]);
        o.err_is("error: other.lock isn't committed in `HEAD` (lock it and commit it first)")?;
        o.exit(1)?;
        observe("stderr", &stderr(&o))?;
        observe("exit", &o.code_value())
    }
    fn ver_against_lock_in_subfolder() {
        let p = Project::new();
        p.write("spec/a.stoic", FC);
        p.write("results.txt", RC);
        p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"]).exit(0)?;
        p.git_init()?;
        p.git_commit_all()?;
        let sha = p.git_out(&["rev-parse", "HEAD"])?;
        let o = verify(&p, &["--lock", "spec/stoic.lock", "--strict", "--against", &sha]);
        o.verdict_is("verified: 3/3 locked tests passed (3 checked, 0 asserted only, 0 examples)")?;
        o.exit(0)?;
        observe("summary", o.verdict())?;
        observe("exit", &o.code_value())
    }
    fn ver_paths_from_here() {
        let p = Project::new();
        p.write("spec/a.stoic", FC);
        p.write("results.txt", RC);
        p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"]).exit(0)?;
        p.edit("spec/a.stoic", "=>shown=\"done\"", "=>shown=\"done!\"")?;
        let o = verify(&p, &["--lock", "spec/stoic.lock"]);
        o.exit(1)?;
        let inside = p.stoic_in("spec", &["verify", "../results.txt"]);
        inside.exit(1)?;
        let check = p.stoic(&["check", "spec", "--lock", "spec/stoic.lock"]);
        check.exit(1)?;
        let relock = p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"]);
        relock.exit(0)?;
        observe("drift", &drift(&o))?;
        observe("value", &o.line("VALUE")?)?;
        observe("inside", &inside.line("VALUE")?)?;
        observe("check", &check.line("VALUE")?)?;
        let value = relock.lines().into_iter().find(|l| l.starts_with("  value "));
        observe("relock", value.ok_or_else(|| format!("no value line:\n{}", relock.stdout))?)
    }
    fn ver_against_rename_needs_review() {
        let p = fc_with(RC)?;
        p.git_init()?;
        p.git_commit_all()?;
        p.edit("a.stoic", "<test:t1=", "<test:t2=")?;
        p.edit("a.stoic", "=>shown=\"done\"", "=>shown=\"done!\"")?;
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        let o = verify(&p, &["--strict", "--against", "HEAD"]);
        o.exit(1)?;
        let lines = o.lines();
        let tail = &lines[lines.len().saturating_sub(3)..];
        same("the second of the last 3 lines", tail.get(1).copied(), Some(o.verdict()))?;
        ensure!(tail.first() == Some(&""), "the last 3 lines don't start with a blank one\n{}", o.stdout);
        let values = o.lines_starting("VALUE");
        same("the VALUE lines", values.len(), 1)?;
        observe("tail", &texts(tail))?;
        observe("value", &values[0])
    }
    fn ver_against_rename_old_lock() {
        let p = fc_with(RC)?;
        // A lock written before skeletons, committed.
        let mut lock = p.lock_json("stoic.lock")?;
        for t in lock["tests"].as_array_mut().ok_or("no tests")? {
            t.as_object_mut().ok_or("not an object")?.remove("skeleton");
        }
        p.write("stoic.lock", &(serde_json::to_string_pretty(&lock).expect("json") + "\n"));
        p.git_init()?;
        p.git_commit_all()?;
        p.edit("a.stoic", "<test:t1=", "<test:t2=")?;
        p.edit("a.stoic", "=>shown=\"done\"", "=>shown=\"done!\"")?;
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        let o = verify(&p, &["--against", "HEAD"]);
        o.exit(1)?;
        o.out_lacks("was removed")?;
        o.out_lacks("isn't locked")?;
        observe("renamed", &o.line("DRIFT    test `t1`")?)?;
        observe("value", &o.line("VALUE")?)?;
        observe("verdict", o.verdict())
    }
    fn ver_next_lines() {
        // Each run's next line, checked to be last and right after the verdict.
        let next = |o: &support::Run| -> Result<String, String> {
            o.exit(1)?;
            let lines = o.lines();
            let n = lines.len();
            ensure!(
                n >= 2 && lines[n - 2] == o.verdict() && lines[n - 1].starts_with("next: "),
                "the verdict and a next line don't end stdout\n{}",
                o.stdout
            );
            Ok(lines[n - 1].to_string())
        };
        let p = fc_with(RC)?;
        p.edit("a.stoic", "=>shown=\"done\"", "=>shown=\"done!\"")?;
        observe("drift", &next(&verify(&p, &[]))?)?;
        let p = fc_with("pass f_u_accepts_ada = ok\nfail t1: boom\npass zz\n")?;
        observe("failing", &next(&verify(&p, &["--strict"]))?)?;
        let p = fc_with(
            "pass f_u_accepts_ada = ok\npass f_u_rejects_ad = too short\ndispute t1: the ticket says done!\n",
        )?;
        observe("dispute", &next(&verify(&p, &[]))?)?;
        let p = fc_with(&format!("{RC}pass zz\n"))?;
        observe("unknown", &next(&verify(&p, &["--strict"]))?)?;
        let p = f_with(R_PASS)?;
        observe("error", &next(&verify(&p, &["--strict"]))?)
    }
    fn ver_next_not_when_verified() {
        let p = fc_with(RC)?;
        let o = verify(&p, &["--strict"]);
        o.exit(0)?;
        same("the last line", o.lines().last().copied(), Some(o.verdict()))?;
        observe("last", o.lines().last().copied().unwrap_or(""))
    }

    fn ver_watch_reruns() {
        let p = Project::new();
        p.write("w.stoic", "<a:x @go />\n<test:t1=x @go =>\"ok\" />\n");
        p.stoic(&["lock", "w.stoic"]).exit(0)?;
        p.write("results.txt", "fail t1\n");
        let mut child = support::command(support::bin())
            .current_dir(&p.dir)
            .args(["verify", "results.txt", "--watch"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn stoic");
        let out = Arc::new(Mutex::new(String::new()));
        let mut stdout = child.stdout.take().expect("stdout");
        let reader = {
            let out = out.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = stdout.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    out.lock().unwrap().push_str(&String::from_utf8_lossy(&buf[..n]));
                }
            })
        };
        let text = || out.lock().unwrap().clone();
        let first = wait_for(Duration::from_secs(5), || text().contains("Ctrl-C to stop"));
        if first {
            p.write("results.txt", "pass t1\n");
        }
        let second = first && wait_for(Duration::from_secs(3), || text().contains("verified: 1/1 locked tests passed"));
        let _ = child.kill();
        let _ = child.wait();
        let _ = reader.join();
        let text = text();
        ensure!(first && second, "stdout:\n{text}");
        let want = [
            "──────── stoic verify",
            "NOT verified: 0/1 locked tests passed (0 checked, 1 asserted only, 0 examples)",
            "watching 3 file(s) for changes; Ctrl-C to stop",
            "──────── stoic verify",
            "verified: 1/1 locked tests passed (0 checked, 1 asserted only, 0 examples)",
        ];
        let mut rest = text.as_str();
        for w in want {
            let at = rest.find(w).ok_or_else(|| format!("{w:?} missing, in order, from:\n{text}"))?;
            rest = &rest[at + w.len()..];
        }
        let verdicts: Vec<&str> = text
            .lines()
            .filter(|l| l.starts_with("verified: ") || l.starts_with("NOT verified: "))
            .collect();
        observe("verdicts", &texts(&verdicts))?;
        let watching = text.lines().find(|l| l.starts_with("watching ")).unwrap_or("");
        observe("watching", watching)
    }
    fn ver_closed_stdout() {
        let p = Project::new();
        p.write("big.stoic", &many_examples(3000));
        p.stoic(&["lock", "big.stoic"]).exit(0)?;
        let results: String = (0..3000).map(|i| format!("pass e{i}_x_accepts_a{i}\n")).collect();
        p.write("results.txt", &results);
        let full = verify(&p, &[]).verdict().to_string();
        same("a full run's verdict", full.clone(), "verified: 3000/3000 locked tests passed (0 checked, 0 asserted only, 3000 examples)".to_string())?;
        let (code, err) = closed_stdout(&p.dir, &["verify", "results.txt"]);
        ensure!(!err.contains("panicked"), "stderr: {err}");
        same("the exit code", code, Some(141))?;
        observe("full_run", &full)?;
        observe("exit", &code.map_or("null".to_string(), |c| c.to_string()))
    }

    // ------------------------------------------------- enforcement, --strict
    fn ver_strict_unchecked_is_an_error() {
        let o = verify(&f_with(R_PASS)?, &["--strict"]);
        observe("error", &o.line("ERROR    a.stoic:2: test `t1`")?)?;
        observe("exit", &format!("{}", o.code.unwrap_or(-1)))
    }
    fn ver_unchecked_is_fine_without_strict() {
        let o = verify(&f_with(R_PASS)?, &[]);
        o.out_lacks("ERROR")?;
        o.out_lacks("nothing verify can compare")?;
        o.err_lacks("nothing verify can compare")?;
        observe("summary", o.verdict())?;
        observe("exit", &format!("{}", o.code.unwrap_or(-1)))
    }
    fn ver_strict_unchecked_examples_are_errors() {
        let o = verify(&f_with(R_PASS)?, &["--strict"]);
        observe("accepted", &o.line("ERROR    a.stoic:1: #u's accepted")?)?;
        observe("rejected", &o.line("ERROR    a.stoic:1: #u's rejected")?)
    }

    fn ver_strict_untested_rule_is_an_error() {
        let o = verify(&f_with(R_PASS)?, &["--strict"]);
        observe("error", &o.line("ERROR    a.stoic:1: untested-rule:")?)
    }
}
