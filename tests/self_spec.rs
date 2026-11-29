//! Stoic specified by Stoic.
//!
//! `spec/*.stoic` specifies the CLI's observable behaviour and
//! `spec/stoic.lock`, the one lock of all of `spec/`, locks the tests it
//! defines. Each locked test is one function in `tests/self_spec/<file>.rs`,
//! named by its exact ID, that drives the real binary in a temporary folder.
//! Running them writes `target/self-spec/results.txt` (`pass ID`, `pass ID
//! label = observed` for each value a test checks, or `fail ID: why`), and
//! `stoic verify` gates it against the lock: the same contract Stoic puts
//! on every project that uses it.
//!
//! Tests in [`KNOWN_GAPS`] specify what the README promises but Stoic
//! doesn't do yet. They must fail, and verify must fail on exactly them,
//! so the suite stays green while the gaps stay visible. Fix one, and its
//! test passes, so this suite fails until it's taken off the list.
//!
//! `STOIC_SELF_SPEC_AGAINST=REF` makes the gate verify against the lock
//! committed in REF (CI sets the pull request's base) instead of the
//! working copy's.
//!
//! Unix only: the tests drive `sh`, named pipes and `kill -0` pids.
#![cfg(unix)]

use std::collections::BTreeSet;

/// Define each test as `fn ID() { … }` returning [`support::R`], and list
/// them all, by ID, in the module's `TESTS`.
macro_rules! spec_tests {
    ($( $(#[$meta:meta])* fn $id:ident() $body:block )*) => {
        $( $(#[$meta])* fn $id() -> $crate::support::R $body )*
        pub const TESTS: &[(&str, $crate::support::TestFn)] = &[$( (stringify!($id), $id) ),*];
    };
}

#[macro_use]
#[path = "self_spec/support.rs"]
mod support;

#[path = "self_spec/syntax.rs"]
mod syntax;

#[path = "self_spec/lock.rs"]
mod lock;

#[path = "self_spec/verify.rs"]
mod verify;

#[path = "self_spec/brief.rs"]
mod brief;

#[path = "self_spec/cli.rs"]
mod cli;

#[path = "self_spec/expectations.rs"]
mod expectations;

#[path = "self_spec/gaps.rs"]
mod gaps;

#[path = "self_spec/coverage.rs"]
mod coverage;

#[path = "self_spec/values.rs"]
mod values;

#[path = "self_spec/harness.rs"]
mod harness;

#[path = "self_spec/segments.rs"]
mod segments;

#[path = "self_spec/claims.rs"]
mod claims;

#[path = "self_spec/lsp.rs"]
mod lsp;

#[path = "self_spec/review.rs"]
mod review;

#[path = "self_spec/codepaths.rs"]
mod codepaths;

#[path = "self_spec/diffcov.rs"]
mod diffcov;
#[path = "self_spec/gate.rs"]
mod gate;

#[path = "self_spec/skill.rs"]
mod skill;

/// Locked tests that specify a promise Stoic doesn't keep yet, each with
/// why. They must fail; see the module docs.
const KNOWN_GAPS: &[(&str, &str)] = &[];

fn all_tests() -> Vec<(&'static str, support::TestFn)> {
    [
        syntax::TESTS,
        lock::TESTS,
        verify::TESTS,
        brief::TESTS,
        cli::TESTS,
        gaps::TESTS,
        expectations::TESTS,
        coverage::TESTS,
        values::TESTS,
        harness::TESTS,
        segments::TESTS,
        claims::TESTS,
        lsp::TESTS,
        review::TESTS,
        codepaths::TESTS,
        gate::TESTS,
        diffcov::TESTS,
        skill::TESTS,
    ]
    .concat()
}

/// `spec/stoic.lock`, parsed.
fn self_lock() -> serde_json::Value {
    let path = support::repo().join("spec/stoic.lock");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    serde_json::from_str(&text).expect("spec/stoic.lock is JSON")
}

/// The test IDs in `spec/stoic.lock`, in lock order.
fn locked_ids() -> Vec<String> {
    self_lock()["tests"]
        .as_array()
        .expect("the lock has tests")
        .iter()
        .map(|t| t["id"].as_str().expect("an id").to_string())
        .collect()
}

/// The lock covers all of `spec/`, so `verify --strict` fails on a spec
/// file left out of it, or locked by another lock.
#[test]
fn the_lock_covers_all_of_spec() {
    assert_eq!(
        self_lock()["roots"],
        serde_json::json!(["."]),
        "spec/stoic.lock must be locked from the folder: stoic lock spec --lock spec/stoic.lock"
    );
}

#[test]
fn every_locked_test_has_an_implementation() {
    let locked: BTreeSet<String> = locked_ids().into_iter().collect();
    let tests = all_tests();
    let implemented: BTreeSet<String> = tests.iter().map(|(id, _)| id.to_string()).collect();
    assert_eq!(implemented.len(), tests.len(), "an ID is implemented twice");
    let missing: Vec<_> = locked.difference(&implemented).collect();
    let extra: Vec<_> = implemented.difference(&locked).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "locked but not implemented: {missing:?}\nimplemented but not locked: {extra:?}\n\
         (copy each ID exactly from `stoic tests spec`; relock with \
         `stoic lock spec --lock spec/stoic.lock` after editing a spec)"
    );
    for (id, why) in KNOWN_GAPS {
        assert!(locked.contains(*id), "known gap {id} isn't locked");
        assert!(!why.is_empty(), "known gap {id} needs a reason");
    }
}

#[test]
fn stoic_verifies_itself() {
    let started = std::time::Instant::now();
    let outcomes = support::run_all(&all_tests());
    let elapsed = started.elapsed();
    // Each project removes itself; then the folder they lived in.
    let _ = std::fs::remove_dir_all(support::root());

    let mut results =
        String::from("# Written by tests/self_spec.rs; checked against spec/stoic.lock\n");
    for outcome in &outcomes {
        results.push_str(&outcome.results_lines());
    }
    let dir = support::repo().join("target/self-spec");
    std::fs::create_dir_all(&dir).expect("create target/self-spec");
    let results_path = dir.join("results.txt");
    std::fs::write(&results_path, &results).expect("write results.txt");
    support::save_durations(&outcomes);

    let mut slowest: Vec<_> = outcomes.iter().map(|o| (o.took, o.id)).collect();
    slowest.sort();
    slowest.reverse();
    eprintln!(
        "self-spec: {} tests in {:.1}s; slowest: {}",
        outcomes.len(),
        elapsed.as_secs_f64(),
        slowest
            .iter()
            .take(5)
            .map(|(d, id)| format!("{id} {:.1}s", d.as_secs_f64()))
            .collect::<Vec<_>>()
            .join(", ")
    );

    // The gate: stoic verify against the lock, as any project would run it.
    let against = std::env::var("STOIC_SELF_SPEC_AGAINST").unwrap_or_default();
    let mut args = vec![
        "verify",
        "target/self-spec/results.txt",
        "--lock",
        "spec/stoic.lock",
        "--strict",
    ];
    if against.is_empty() {
        args.push("--no-against");
    } else {
        args.extend(["--against", against.as_str()]);
    }
    let o = support::command(support::bin())
        .current_dir(support::repo())
        .args(&args)
        .output()
        .expect("run stoic verify");
    let stdout = String::from_utf8_lossy(&o.stdout);
    let stderr = String::from_utf8_lossy(&o.stderr);
    eprintln!("$ stoic {}\n{stdout}{stderr}", args.join(" "));

    let failed: BTreeSet<&str> = stdout
        .lines()
        .filter_map(|l| l.strip_prefix("FAILED   "))
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    let gaps: BTreeSet<&str> = KNOWN_GAPS.iter().map(|(id, _)| *id).collect();
    // Everything verify reports beyond `pass` and the verdict fails the
    // gate, `--strict`'s errors included: every test checks a value, every
    // field's examples report a verdict, and every rule has its witness.
    let other: Vec<&str> = stdout
        .lines()
        .filter(|l| {
            [
                "DISPUTE", "ERROR", "DRIFT", "VALUE", "WARNING", "MISSING", "SKIPPED", "UNKNOWN",
                "WRONG",
            ]
            .iter()
            .any(|k| l.starts_with(k))
        })
        .collect();
    let failures: Vec<String> = outcomes
        .iter()
        .filter_map(|o| match &o.result {
            Err(why) if !gaps.contains(o.id) => Some(format!("{}: {why}", o.id)),
            _ => None,
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} self-spec test(s) failed:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    let fixed: Vec<&&str> = gaps.difference(&failed).collect();
    assert!(
        fixed.is_empty(),
        "known gaps that now pass (take them off KNOWN_GAPS): {fixed:?}"
    );
    assert!(
        other.is_empty(),
        "stoic verify reported:\n{}",
        other.join("\n")
    );
    assert_eq!(failed, gaps, "verify must fail on exactly the known gaps");
    assert_eq!(
        o.status.code(),
        Some(if gaps.is_empty() { 0 } else { 1 }),
        "stoic verify's exit code"
    );
    assert!(stderr.is_empty(), "stoic verify wrote to stderr: {stderr}");
}
