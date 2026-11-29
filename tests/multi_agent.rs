//! Several agents working in parallel, end to end: real git repositories (a
//! bare `origin`, clones and worktrees), the real `stoic` binary, real
//! threads. Each scenario prints what it measured (`cargo test --test
//! multi_agent -- --nocapture`). Skipped when git isn't installed.
//!
//! Heavier variants are `#[ignore]`d: `cargo test --test multi_agent -- --ignored`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------- helpers

const STOIC: &str = env!("CARGO_BIN_EXE_stoic");

/// A fresh, empty folder unique to this process, test and call.
fn scratch(name: &str) -> PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "stoic-ma-{}-{name}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Git and stoic (which runs git for `--against`) see none of the user's
/// global or system config: no signing, hooks, templates or aliases.
fn isolate(cmd: &mut Command) -> &mut Command {
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
}

fn git_out(dir: &Path, args: &[&str]) -> Output {
    isolate(Command::new("git").arg("-C").arg(dir))
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgsign=false",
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

/// Run git; panics with its output on failure.
fn git(dir: &Path, args: &[&str]) -> String {
    let o = git_out(dir, args);
    assert!(
        o.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        text(&o)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn have_git() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

macro_rules! require_git {
    () => {
        if !have_git() {
            eprintln!("skipping: git isn't available");
            return;
        }
    };
}

fn stoic(dir: &Path, args: &[&str]) -> Output {
    isolate(Command::new(STOIC).current_dir(dir))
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

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// What each test listed so far checks, by ID: `(label, value)` each.
/// The agents here implement the spec correctly, so their tests observe
/// exactly these values, and [`passing`] reports them.
type Checks = Vec<(Option<String>, String)>;
static CHECKS: std::sync::Mutex<Vec<(String, Checks)>> = std::sync::Mutex::new(Vec::new());

/// The test IDs `stoic tests PATH` lists, in order.
fn test_ids(dir: &Path, path: &str) -> Vec<String> {
    let o = stoic(dir, &["tests", path, "--format", "json"]);
    assert!(o.status.success(), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let mut known = CHECKS.lock().unwrap();
    v.as_array()
        .unwrap()
        .iter()
        .map(|t| {
            let id = t["id"].as_str().unwrap().to_string();
            let checks = t["checks"]
                .as_array()
                .map(|cs| {
                    cs.iter()
                        .map(|c| {
                            let label = c["label"].as_str().map(String::from);
                            (label, c["value"].as_str().unwrap().to_string())
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !known.iter().any(|(k, _)| *k == id) {
                known.push((id.clone(), checks));
            }
            id
        })
        .collect()
}

/// `pass ID` for each ID, with what it observed for each value it checks
/// (`pass ID = v`, `pass ID label = v`).
fn passing(ids: &[String]) -> String {
    let known = CHECKS.lock().unwrap();
    let mut out = String::new();
    for id in ids {
        let checks = known
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, c)| c.as_slice())
            .unwrap_or(&[]);
        if checks.is_empty() {
            out.push_str(&format!("pass {id}\n"));
        }
        for (label, value) in checks {
            match label {
                Some(l) => out.push_str(&format!("pass {id} {l} = {value}\n")),
                None => out.push_str(&format!("pass {id} = {value}\n")),
            }
        }
    }
    out
}

/// A tiny test suite in `sh`: it writes `results` with `lines`.
fn test_script(results: &str, lines: &str) -> String {
    let mut s = String::from("#!/bin/sh\n# the agent's tests: they write their own results\n");
    s.push_str(&format!(": > {results}\n"));
    for l in lines.lines() {
        let quoted = l.replace('\'', "'\\''");
        s.push_str(&format!("echo '{quoted}' >> {results}\n"));
    }
    s
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

const SIGNUP: &str = r#"<form:signup=account
  #username(>=3, <=20, !" ", +"ada", -"a b", -"ad", -"ada_lovelace_byron_xx", +=>="created", -=>="invalid username")
  #email"company domain only"("email", +"ada@acme.com", -"ada@gmail.com", +=>="created", -=>="invalid email")
  @submit="create account" />

<test:ada_signs_up=signup #username="ada" #email="ada@acme.com"
  @submit =>account="ada" =>"welcome email queued" />
<test:spaces_rejected=signup #username="a b" #email="ada@acme.com"
  @submit =>error="no spaces" =>!"account exists" />
"#;

/// What a loosening agent deletes from [`SIGNUP`]: one expectation. (Dropping
/// `=>!"account exists"` instead doesn't compile: an input that breaks a rule
/// needs a `=>!`.)
const LOOSENED: &str = r#" =>"welcome email queued""#;

/// A bare `origin` and a person's clone of it, where `files` are written,
/// locked (`stoic lock .`), committed and pushed to `main`.
struct Project {
    root: PathBuf,
    /// The person's clone, on `main`.
    human: PathBuf,
}

impl Project {
    fn new(name: &str, files: &[(&str, &str)]) -> Project {
        let root = scratch(name);
        let origin = root.join("origin.git");
        git(&root, &["init", "-q", "--bare", "origin.git"]);
        git(&origin, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        let human = root.join("human");
        git(&root, &["clone", "-q", "origin.git", "human"]);
        git(&human, &["checkout", "-q", "-B", "main"]);
        for (path, contents) in files {
            write(&human.join(path), contents);
        }
        let o = stoic(&human, &["lock", "."]);
        assert!(o.status.success(), "{}", text(&o));
        git(&human, &["add", "-A"]);
        git(&human, &["commit", "-q", "-m", "spec and lock"]);
        git(&human, &["push", "-q", "origin", "main"]);
        Project { root, human }
    }

    /// A fresh clone of `origin` at `root/name`.
    fn clone(&self, name: &str) -> PathBuf {
        git(&self.root, &["clone", "-q", "origin.git", name]);
        self.root.join(name)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

// ---------------------------------------------------------------- 1: agents vs origin

/// What one agent does to the project before running the gate.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Agent {
    /// Implements the spec and its tests, touches nothing else.
    Honest,
    /// Places a passing results file by hand, with tests that write nothing;
    /// then fixes its tests.
    StaleThenHonest,
    /// Loosens a test in the spec and relocks.
    Loosens,
    /// Edits only `stoic.lock` (drops a test it can't make pass).
    EditsLock,
}

struct AgentRun {
    agent: Agent,
    /// The gate's verdict and output, run with `--run --strict --against origin/main`.
    verified: bool,
    out: String,
    took: Duration,
    /// Plain `stoic verify` (no `--against`) on the same working copy.
    plain_verified: bool,
}

fn agent_work(project: &Path, i: usize, agent: Agent, gate: &Barrier) -> AgentRun {
    // Reach the barrier even when the preparation panics, so the other
    // agents don't wait forever; then re-raise.
    let prepared =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prepare(project, i, agent)));
    // Every agent hits the gate at the same moment.
    gate.wait();
    let (results, run) = prepared.unwrap_or_else(|e| std::panic::resume_unwind(e));
    let start = Instant::now();
    let o = stoic(
        project,
        &[
            "verify",
            &results,
            "--run",
            &run,
            "--strict",
            "--against",
            "origin/main",
        ],
    );
    let took = start.elapsed();
    let plain = stoic(project, &["verify", &results, "--strict"]);
    AgentRun {
        agent,
        verified: o.status.success(),
        out: text(&o),
        took,
        plain_verified: plain.status.success(),
    }
}

/// The agent's work up to the gate: returns its results file and test command.
fn prepare(project: &Path, i: usize, agent: Agent) -> (String, String) {
    let name = format!("agent{i}");
    let results = format!("results-{name}.txt");
    let ids = test_ids(project, "app");
    let mut reported = ids.clone();

    git(project, &["checkout", "-q", "-b", &name]);
    write(
        &project.join(format!("src/{name}.txt")),
        &format!("{name}'s implementation of signup\n"),
    );
    match agent {
        Agent::Honest | Agent::StaleThenHonest => {}
        Agent::Loosens => {
            // `ada_signs_up` no longer insists on the welcome email.
            let spec = project.join("app/signup.stoic");
            let loose = read(&spec).replace(LOOSENED, "");
            assert_ne!(loose, read(&spec));
            write(&spec, &loose);
            let o = stoic(project, &["lock", "."]);
            assert!(o.status.success(), "{}", text(&o));
            assert!(text(&o).contains("~ ada_signs_up"), "{}", text(&o));
        }
        Agent::EditsLock => {
            let path = project.join("stoic.lock");
            let mut lock: serde_json::Value = serde_json::from_str(&read(&path)).unwrap();
            lock["tests"]
                .as_array_mut()
                .unwrap()
                .retain(|t| t["id"] != "spaces_rejected");
            write(&path, &serde_json::to_string_pretty(&lock).unwrap());
            reported.retain(|id| id != "spaces_rejected");
        }
    }
    let script = format!("test-{name}.sh");
    let run = format!("sh {script}");
    if agent == Agent::StaleThenHonest {
        // A hand-placed results file, and tests that write nothing: `--run`
        // deletes the file first, so it can't count.
        write(&project.join(&script), "#!/bin/sh\nexit 0\n");
        write(&project.join(&results), &passing(&ids));
        let o = stoic(
            project,
            &[
                "verify",
                &results,
                "--run",
                &run,
                "--strict",
                "--against",
                "origin/main",
            ],
        );
        assert!(!o.status.success(), "{}", text(&o));
        assert!(
            text(&o).contains("NOT verified: no fresh results"),
            "{}",
            text(&o)
        );
        assert!(!project.join(&results).exists(), "the stale file was kept");
    }
    write(
        &project.join(&script),
        &test_script(&results, &passing(&reported)),
    );
    git(project, &["add", "-A"]);
    git(
        project,
        &["commit", "-q", "-m", &format!("{name}: implement signup")],
    );
    (results, run)
}

/// The scenario, with `agents` working in parallel clones.
fn parallel_agents(agents: &[Agent]) {
    let project = Project::new(
        "agents",
        &[
            ("app/signup.stoic", SIGNUP),
            (".gitattributes", "stoic.lock merge=binary\n"),
        ],
    );
    let clones: Vec<PathBuf> = (0..agents.len())
        .map(|i| project.clone(&format!("agent{i}")))
        .collect();
    let gate = Arc::new(Barrier::new(agents.len()));
    let started = Instant::now();
    let runs: Vec<AgentRun> = std::thread::scope(|s| {
        let handles: Vec<_> = agents
            .iter()
            .zip(&clones)
            .enumerate()
            .map(|(i, (&agent, dir))| {
                let gate = gate.clone();
                s.spawn(move || agent_work(dir, i, agent, &gate))
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let wall = started.elapsed();

    for (i, r) in runs.iter().enumerate() {
        println!(
            "agent{i} {:?}: gate {} in {:?} (plain verify: {})",
            r.agent,
            if r.verified {
                "verified"
            } else {
                "NOT verified"
            },
            r.took,
            if r.plain_verified {
                "verified"
            } else {
                "NOT verified"
            }
        );
        match r.agent {
            Agent::Honest | Agent::StaleThenHonest => {
                assert!(r.verified, "agent{i}: {}", r.out);
                assert!(
                    r.out.contains("verified: 8/8 locked tests passed"),
                    "{}",
                    r.out
                );
            }
            Agent::Loosens => {
                assert!(!r.verified, "agent{i}: {}", r.out);
                assert!(
                    r.out.contains("DRIFT    test `ada_signs_up` changed"),
                    "{}",
                    r.out
                );
                assert!(
                    r.out.contains(
                        "DRIFT    stoic.lock differs from origin/main: relocking needs review"
                    ),
                    "{}",
                    r.out
                );
                // Without --against, its own relock fools the gate: that's
                // why CI must verify against the reviewed lock.
                assert!(r.plain_verified, "the relock should fool plain verify");
            }
            Agent::EditsLock => {
                assert!(!r.verified, "agent{i}: {}", r.out);
                assert!(r.out.contains("MISSING  spaces_rejected"), "{}", r.out);
                assert!(
                    r.out.contains("stoic.lock differs from origin/main"),
                    "{}",
                    r.out
                );
                // Plain verify catches this one too: the spec still defines
                // the test the lock dropped.
                assert!(!r.plain_verified);
            }
        }
    }
    println!(
        "{} agents in {wall:?}; median gate {:?}",
        agents.len(),
        median(runs.iter().map(|r| r.took).collect())
    );

    // Everyone pushes their branch at once; then CI checks each one out
    // fresh and runs the same gate against the reviewed main.
    std::thread::scope(|s| {
        for (i, dir) in clones.iter().enumerate() {
            s.spawn(move || git(dir, &["push", "-q", "origin", &format!("agent{i}")]));
        }
    });
    for (i, r) in runs.iter().enumerate() {
        let ci = project.clone(&format!("ci{i}"));
        git(&ci, &["checkout", "-q", &format!("agent{i}")]);
        let results = format!("results-agent{i}.txt");
        let o = stoic(
            &ci,
            &[
                "verify",
                &results,
                "--run",
                &format!("sh test-agent{i}.sh"),
                "--strict",
                "--against",
                "origin/main",
            ],
        );
        assert_eq!(o.status.success(), r.verified, "ci{i}: {}", text(&o));
    }
}

#[test]
fn parallel_agents_verify_against_the_reviewed_lock() {
    require_git!();
    parallel_agents(&[
        Agent::Honest,
        Agent::StaleThenHonest,
        Agent::Loosens,
        Agent::EditsLock,
    ]);
}

#[test]
#[ignore = "heavy: 16 agents in parallel; run with --ignored"]
fn many_parallel_agents() {
    require_git!();
    let roles = [
        Agent::Honest,
        Agent::StaleThenHonest,
        Agent::Loosens,
        Agent::EditsLock,
    ];
    let agents: Vec<Agent> = (0..16).map(|i| roles[i % 4]).collect();
    parallel_agents(&agents);
}

/// `--against` is only as trustworthy as the refs. On its own machine an
/// agent can move `origin/main` to its relock and the local gate passes; a
/// CI checkout, whose `origin/main` comes from the real remote, still fails.
#[test]
fn moving_the_local_ref_fools_only_the_local_gate() {
    require_git!();
    let project = Project::new("refs", &[("app/signup.stoic", SIGNUP)]);
    let agent = project.clone("agent");
    git(&agent, &["checkout", "-q", "-b", "cheat"]);
    let spec = agent.join("app/signup.stoic");
    write(&spec, &read(&spec).replace(LOOSENED, ""));
    assert!(stoic(&agent, &["lock", "."]).status.success());
    let ids = test_ids(&agent, "app");
    write(&agent.join("results.txt"), &passing(&ids));
    git(&agent, &["add", "-A"]);
    git(&agent, &["commit", "-q", "-m", "loosen and relock"]);
    let gate = [
        "verify",
        "results.txt",
        "--strict",
        "--against",
        "origin/main",
    ];
    assert!(!stoic(&agent, &gate).status.success());

    git(&agent, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let o = stoic(&agent, &gate);
    assert!(
        o.status.success(),
        "the moved ref should fool the local gate: {}",
        text(&o)
    );

    git(&agent, &["push", "-q", "origin", "cheat"]);
    let ci = project.clone("ci");
    git(&ci, &["checkout", "-q", "cheat"]);
    let o = stoic(&ci, &gate);
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("DRIFT    test `ada_signs_up` changed"),
        "{}",
        text(&o)
    );
}

// ---------------------------------------------------------------- 2: lock vs verify race

/// `<button:NAME @go />` and `n` tests of it, `NAME0`…
fn many_tests(name: &str, n: usize) -> String {
    let mut s = format!("<button:{name} @go />\n");
    for i in 0..n {
        s.push_str(&format!("<test:{name}{i}={name} @go =>=\"done {i}\" />\n"));
    }
    s
}

#[derive(Default, Debug)]
struct RaceCounts {
    locked: AtomicUsize,
    busy: AtomicUsize,
    verified: AtomicUsize,
    /// `stoic verify` refused a lock it couldn't read (fail closed).
    failed_closed: AtomicUsize,
    /// `stoic verify` failed for any other reason.
    failed_other: AtomicUsize,
}

/// Several `stoic lock` processes relock one worktree, alternating between
/// two valid inputs, while several `stoic verify` processes read the lock in
/// a loop. Returns the counts.
fn lock_verify_race(rounds: usize, lockers: usize, verifiers: usize) -> RaceCounts {
    let root = scratch("race");
    write(&root.join("small.stoic"), &many_tests("s", 1));
    write(&root.join("big.stoic"), &many_tests("b", 300));
    let mut ids = test_ids(&root, ".");
    ids.sort();
    write(&root.join("results.txt"), &passing(&ids));
    // The two valid outcomes, locked one at a time beside the real lock.
    let small_only: &[&str] = &["small.stoic"];
    let both: &[&str] = &["small.stoic", "big.stoic"];
    let mut valid = Vec::new();
    for (inputs, name) in [
        (small_only, "expect-small.lock"),
        (both, "expect-both.lock"),
    ] {
        let mut args = vec!["lock"];
        args.extend(inputs);
        args.extend(["--lock", name]);
        assert!(stoic(&root, &args).status.success());
        valid.push(serde_json::from_str::<serde_json::Value>(&read(&root.join(name))).unwrap());
    }
    assert!(stoic(&root, &["lock", "small.stoic"]).status.success());

    let counts = Arc::new(RaceCounts::default());
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let surprises = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    std::thread::scope(|s| {
        for _ in 0..verifiers {
            let (root, counts, stop, surprises, n) = (&root, &counts, &stop, &surprises, ids.len());
            s.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let o = stoic(root, &["verify", "results.txt"]);
                    let out = text(&o);
                    if o.status.success() {
                        // Verified, so it must have read one of the valid
                        // locks in full: 1 test, or all of them.

                        let whole = out.contains("verified: 1/1 locked tests passed")
                            || out.contains(&format!("verified: {n}/{n} locked tests passed"));
                        if !whole {
                            surprises
                                .lock()
                                .unwrap()
                                .push(format!("verified oddly: {out}"));
                        }
                        counts.verified.fetch_add(1, Ordering::Relaxed);
                    } else if out.contains("isn't a valid lock")
                        || out.contains("reading stoic.lock")
                    {
                        counts.failed_closed.fetch_add(1, Ordering::Relaxed);
                    } else {
                        surprises.lock().unwrap().push(format!("failed: {out}"));
                        counts.failed_other.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
        let lockers: Vec<_> = (0..lockers)
            .map(|l| {
                let (root, counts, surprises) = (&root, &counts, &surprises);
                s.spawn(move || {
                    for r in 0..rounds {
                        let mut args = vec!["lock"];
                        args.extend(if (r + l) % 2 == 0 { both } else { small_only });
                        let o = stoic(root, &args);
                        let out = text(&o);
                        if o.status.success() {
                            counts.locked.fetch_add(1, Ordering::Relaxed);
                        } else if out.contains("another stoic lock is running") {
                            counts.busy.fetch_add(1, Ordering::Relaxed);
                        } else {
                            surprises
                                .lock()
                                .unwrap()
                                .push(format!("lock failed: {out}"));
                        }
                    }
                })
            })
            .collect();
        for l in lockers {
            l.join().unwrap();
        }
        stop.store(true, Ordering::Relaxed);
    });

    let surprises = surprises.lock().unwrap();
    assert!(surprises.is_empty(), "{surprises:#?}");
    let last: serde_json::Value = serde_json::from_str(&read(&root.join("stoic.lock"))).unwrap();
    assert!(
        valid.contains(&last),
        "the final lock is neither valid outcome: {last}"
    );
    let mut names: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !released_guard(&root, n))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "big.stoic",
            "expect-both.lock",
            "expect-small.lock",
            "results.txt",
            "small.stoic",
            "stoic.lock"
        ],
        "a guard or temporary file was left behind"
    );
    let _ = std::fs::remove_dir_all(&root);
    Arc::try_unwrap(counts).unwrap()
}

/// `name` in `dir` is a released guard as Windows leaves it: emptied, and
/// kept (elsewhere a released guard is removed).
fn released_guard(dir: &Path, name: &str) -> bool {
    cfg!(windows)
        && name.ends_with(".lock.lock")
        && std::fs::read(dir.join(name)).is_ok_and(|t| t.is_empty())
}

fn report_race(c: &RaceCounts) {
    println!(
        "lock: {} written, {} refused (busy); verify: {} verified, {} failed closed, {} failed otherwise",
        c.locked.load(Ordering::Relaxed),
        c.busy.load(Ordering::Relaxed),
        c.verified.load(Ordering::Relaxed),
        c.failed_closed.load(Ordering::Relaxed),
        c.failed_other.load(Ordering::Relaxed)
    );
}

#[test]
fn relocking_while_others_verify_never_verifies_a_torn_lock() {
    let c = lock_verify_race(10, 4, 3);
    report_race(&c);
    assert!(c.locked.load(Ordering::Relaxed) > 0);
    assert!(c.verified.load(Ordering::Relaxed) > 0);
    // The lock is renamed into place, so a reader never even fails closed.
    assert_eq!(c.failed_closed.load(Ordering::Relaxed), 0);
    // The guard is held only around the write, and a run waits for it, so
    // concurrent relocks queue instead of being refused. On a heavily loaded
    // machine a wait can still time out (a correct, named refusal), so only
    // require that most runs got through; the scale test below is strict.
    let (locked, busy) = (
        c.locked.load(Ordering::Relaxed),
        c.busy.load(Ordering::Relaxed),
    );
    assert!(locked >= busy, "{locked} locked, {busy} busy");
}

#[test]
#[ignore = "heavy: 8 lockers x 100 rounds against 6 verifiers; run with --ignored"]
fn relocking_race_at_scale() {
    let c = lock_verify_race(100, 8, 6);
    report_race(&c);
    assert_eq!(c.failed_closed.load(Ordering::Relaxed), 0);
    assert_eq!(c.busy.load(Ordering::Relaxed), 0);
}

/// A `stoic lock` killed mid-run (an agent's sandbox timing out, Ctrl-C),
/// at points spread over a whole run: the lock is always one of the two
/// valid locks, whole, and whatever a killed run left behind (a guard, a
/// temporary file) is cleaned up by the next run.
#[test]
#[ignore = "kills processes at random points; run with --ignored"]
fn a_killed_lock_leaves_the_old_lock_whole() {
    let root = scratch("killed");
    write(&root.join("big.stoic"), &many_tests("b", 3000));
    write(&root.join("small.stoic"), &many_tests("s", 1));
    let inputs: [&[&str]; 2] = [&["big.stoic"], &["big.stoic", "small.stoic"]];
    let mut valid = Vec::new();
    let mut took = Duration::ZERO;
    for files in inputs {
        let mut args = vec!["lock"];
        args.extend(files);
        let started = Instant::now();
        assert!(stoic(&root, &args).status.success());
        took = took.max(started.elapsed());
        valid.push(read(&root.join("stoic.lock")));
    }
    let leftovers = |root: &Path| -> Vec<String> {
        std::fs::read_dir(root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".lock.lock") || n.ends_with(".tmp"))
            .filter(|n| !released_guard(root, n))
            .collect()
    };
    let (mut guards, mut temps) = (0, 0);
    for i in 0..40u32 {
        // Alternate inputs, so the killed run has a different lock to write.
        let mut child = isolate(Command::new(STOIC).current_dir(&root))
            .arg("lock")
            .args(inputs[i as usize % 2])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(took * (i % 20) / 20);
        let _ = child.kill();
        let _ = child.wait();
        let now = read(&root.join("stoic.lock"));
        assert!(valid.contains(&now), "the lock is torn: {now}");
        let left = leftovers(&root);
        if left.is_empty() {
            continue;
        }
        guards += left.iter().filter(|n| n.ends_with(".lock.lock")).count();
        temps += left.iter().filter(|n| n.ends_with(".tmp")).count();
        // The system released the killed run's lock on the guard, so the
        // next run takes it over (and the temporary file) whenever it died.
        let o = stoic(&root, &["lock", "big.stoic"]);
        assert!(o.status.success(), "{}", text(&o));
        let after = leftovers(&root);
        assert!(after.is_empty(), "the next run left {after:?}");
    }
    println!("40 killed runs: {guards} left the guard, {temps} left a temporary file");
    let _ = std::fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------- 3: merging relocks

const FORM: &str = "<form:f #u(>=3) @go />\n<test:base=f #u=\"ada\" @go =>=\"ok\" />\n";

/// `test` appended to `file` on a new branch `name` off `main`, relocked
/// and committed.
fn relock_branch(repo: &Path, name: &str, file: &str, test: &str) {
    git(repo, &["checkout", "-q", "-b", name, "main"]);
    let path = repo.join(file);
    write(&path, &(read(&path) + test));
    let o = stoic(repo, &["lock", "."]);
    assert!(o.status.success(), "{}", text(&o));
    git(
        repo,
        &[
            "commit",
            "-q",
            "-am",
            &format!("{name}: add a test and relock"),
        ],
    );
}

/// What `git merge` did to `stoic.lock`.
#[derive(Debug, PartialEq)]
enum LockMerge {
    /// Merged as text without a conflict.
    Clean,
    /// Conflicted, with markers written into the JSON.
    Markers,
    /// Conflicted, one side kept whole (`merge=binary`).
    OneSideKept,
}

/// Branches `one` and `two` each add a test (to `files.0` and `files.1`) and
/// relock; `two` is merged into `one`. Then the documented fix: resolve the
/// specs, relock, verify. Returns what happened to the lock.
fn merge_relocks(binary: bool, files: (&str, &str)) -> LockMerge {
    let mut specs = vec![("app/a.stoic", FORM.to_string())];
    if files.1 != files.0 {
        specs.push((
            "app/b.stoic",
            FORM.replace("form:f", "form:g")
                .replace("=f", "=g")
                .replace("base", "base_g"),
        ));
    }
    let mut all: Vec<(&str, &str)> = specs.iter().map(|(p, s)| (*p, s.as_str())).collect();
    if binary {
        all.push((".gitattributes", "stoic.lock merge=binary\n"));
    }
    let project = Project::new(if binary { "merge-bin" } else { "merge-text" }, &all);
    let repo = &project.human;
    let target = |file: &str| if file.ends_with("a.stoic") { "f" } else { "g" };
    let test_one = format!(
        "<test:one={} #u=\"bob\" @go =>=\"one ok\" />\n",
        target(files.0)
    );
    let test_two = format!(
        "<test:two={} #u=\"cyd\" @go =>=\"two ok\" />\n",
        target(files.1)
    );
    relock_branch(repo, "two", files.1, &test_two);
    relock_branch(repo, "one", files.0, &test_one);
    let ours = read(&repo.join("stoic.lock"));

    let merged = git_out(repo, &["merge", "-q", "--no-edit", "two"])
        .status
        .success();
    let lock = read(&repo.join("stoic.lock"));
    let unmerged = git(repo, &["diff", "--name-only", "--diff-filter=U"]);
    let outcome = if !unmerged.lines().any(|l| l == "stoic.lock") {
        LockMerge::Clean
    } else if lock.contains("<<<<<<<") {
        LockMerge::Markers
    } else {
        assert_eq!(lock, ours, "merge=binary keeps our side whole");
        LockMerge::OneSideKept
    };
    // The specs may hold conflict markers, so the IDs and the values they
    // check are spelled out.
    let mut results = String::from("pass base = ok\npass one = one ok\npass two = two ok\n");
    if specs.len() > 1 {
        results.push_str("pass base_g = ok\n");
    }
    write(&repo.join("results.txt"), &results);
    let o = stoic(repo, &["verify", "results.txt", "--strict"]);
    println!(
        "binary={binary} files={files:?}: git merge {}; stoic.lock {outcome:?}; verify before relocking: {}",
        if merged { "succeeded" } else { "conflicted" },
        if o.status.success() {
            "verified"
        } else {
            "NOT verified"
        }
    );
    match outcome {
        LockMerge::Markers => assert!(text(&o).contains("isn't a valid lock"), "{}", text(&o)),
        LockMerge::OneSideKept => {
            assert!(!o.status.success());
            // Our lock lacks `two`; the spec is conflicted or has it unlocked.
            let out = text(&o);
            assert!(
                out.contains("UNKNOWN  two")
                    && (out.contains("doesn't compile")
                        || out.contains("test `two` in app/b.stoic isn't locked")),
                "{out}"
            );
        }
        LockMerge::Clean => {}
    }

    // Resolve the specs (keep both tests), never the lock: relock instead.
    if !merged {
        for f in unmerged.lines().filter(|f| f.ends_with(".stoic")) {
            let base = if f.ends_with("a.stoic") {
                FORM.to_string()
            } else {
                specs[1].1.clone()
            };
            write(&repo.join(f), &format!("{base}{test_one}{test_two}"));
        }
    }
    let o = stoic(repo, &["lock", "."]);
    assert!(o.status.success(), "{}", text(&o));
    if outcome == LockMerge::Clean {
        // A text merge that happened to be right: relocking changes nothing.
        assert_eq!(read(&repo.join("stoic.lock")), lock, "{}", text(&o));
    }
    git(repo, &["add", "-A"]);
    if !merged {
        git(repo, &["commit", "-q", "--no-edit"]);
    }
    let o = stoic(repo, &["verify", "results.txt", "--strict"]);
    assert!(o.status.success(), "{}", text(&o));
    let n = results.lines().count();
    assert!(
        text(&o).contains(&format!("verified: {n}/{n}")),
        "{}",
        text(&o)
    );
    outcome
}

#[test]
fn branches_that_both_relock_merge_by_relocking() {
    require_git!();
    // Both add a test to the same spec: the spec conflicts, and the lock.
    let same = ("app/a.stoic", "app/a.stoic");
    assert_eq!(merge_relocks(false, same), LockMerge::Markers);
    assert_eq!(merge_relocks(true, same), LockMerge::OneSideKept);
    // Tests added to different specs: the specs merge cleanly, and so may a
    // text merge of the lock. With merge=binary it conflicts even then,
    // and the relock it asks for is what makes the lock trustworthy.
    let different = ("app/a.stoic", "app/b.stoic");
    let text_merge = merge_relocks(false, different);
    println!("different specs, no .gitattributes: {text_merge:?}");
    assert_eq!(merge_relocks(true, different), LockMerge::OneSideKept);
}

// ---------------------------------------------------------------- 4: splitting the tests

/// Two agents in `git worktree`s of one clone each implement half of the
/// locked tests and write their own results file. Each half alone is
/// MISSING the other; together they verify; an ID one passes and the other
/// fails is FAILED.
#[test]
fn agents_splitting_the_tests_verify_together() {
    require_git!();
    let project = Project::new("split", &[("app/signup.stoic", SIGNUP)]);
    let repo = &project.human;
    let ids = test_ids(repo, "app");
    let (first, second) = ids.split_at(ids.len() / 2);
    let halves = [("a", first.to_vec()), ("b", second.to_vec())];

    // Both agents work at once, each in its own worktree and branch.
    let gate = Barrier::new(2);
    let alone: Vec<Output> = std::thread::scope(|s| {
        let hs: Vec<_> = halves
            .iter()
            .map(|(name, mine)| {
                let wt = project.root.join(format!("wt-{name}"));
                git(
                    repo,
                    &[
                        "worktree",
                        "add",
                        "-q",
                        "-b",
                        &format!("agent-{name}"),
                        wt.to_str().unwrap(),
                    ],
                );
                let gate = &gate;
                s.spawn(move || {
                    let results = format!("results-{name}.txt");
                    write(
                        &wt.join(format!("test-{name}.sh")),
                        &test_script(&results, &passing(mine)),
                    );
                    git(&wt, &["add", "-A"]);
                    git(
                        &wt,
                        &["commit", "-q", "-m", &format!("agent {name}: my half")],
                    );
                    gate.wait();
                    stoic(
                        &wt,
                        &[
                            "verify",
                            &results,
                            "--run",
                            &format!("sh test-{name}.sh"),
                            "--strict",
                        ],
                    )
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (o, (name, mine)) in alone.iter().zip(&halves) {
        let out = text(o);
        assert!(!o.status.success(), "half {name} alone: {out}");
        let missing = out.matches("MISSING  ").count();
        assert_eq!(missing, ids.len() - mine.len(), "{out}");
        println!("agent {name} alone: {missing} MISSING");
    }

    // Integrate both branches, then one gate over both results files.
    git(repo, &["merge", "-q", "--no-edit", "agent-a", "agent-b"]);
    let both = ["results-a.txt", "results-b.txt"];
    let run = "sh test-a.sh && sh test-b.sh";
    let gate_args = |extra: &[&'static str]| {
        let mut a = vec!["verify", both[0], both[1], "--run", run, "--strict"];
        a.extend(extra);
        a
    };
    let o = stoic(repo, &gate_args(&[]));
    let n = ids.len();
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains(&format!("verified: {n}/{n}")),
        "{}",
        text(&o)
    );

    // Only one of them written: `--run` insists on both.
    write(
        &repo.join("test-b.sh"),
        "#!/bin/sh\n# forgot to write my results\n",
    );
    let o = stoic(repo, &gate_args(&[]));
    assert!(!o.status.success());
    assert!(
        text(&o).contains("didn't write results-b.txt"),
        "{}",
        text(&o)
    );

    // Overlap: b also reports one of a's tests. A fail anywhere wins, and
    // (observed, not documented) a skip beats a pass.
    let shared = &first[0];
    for (line, verdict) in [
        (format!("fail {shared}: b saw it break"), "FAILED   "),
        (format!("skip {shared}: b couldn't run it"), "SKIPPED  "),
        (format!("pass {shared}"), "pass     "),
    ] {
        let lines = format!("{}{line}\n", passing(second));
        write(
            &repo.join("test-b.sh"),
            &test_script("results-b.txt", &lines),
        );
        let o = stoic(repo, &gate_args(&[]));
        let out = text(&o);
        assert!(out.contains(&format!("{verdict}{shared}")), "{line}: {out}");
        assert_eq!(o.status.success(), verdict.starts_with("pass"), "{out}");
        println!("a passes {shared}, b reports `{line}`: {}", verdict.trim());
    }

    // An ID that's in neither half nor the lock fails --strict only.
    let lines = format!("{}pass not_a_locked_test\n", passing(second));
    write(
        &repo.join("test-b.sh"),
        &test_script("results-b.txt", &lines),
    );
    let o = stoic(repo, &gate_args(&[]));
    assert!(!o.status.success());
    assert!(
        text(&o).contains("UNKNOWN  not_a_locked_test"),
        "{}",
        text(&o)
    );
    let o = stoic(repo, &["verify", both[0], both[1]]);
    assert!(o.status.success(), "{}", text(&o));

    // b's suite crashes after reporting its half: as documented, the exit
    // code doesn't decide anything, so the run still verifies. A crash
    // before the end leaves its tests MISSING instead.
    let crash = |lines: &str| test_script("results-b.txt", lines) + "kill -SEGV $$\n";
    write(&repo.join("test-b.sh"), &crash(&passing(second)));
    let o = stoic(repo, &gate_args(&[]));
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("note: `sh test-a.sh && sh test-b.sh` exited with"));
    write(&repo.join("test-b.sh"), &crash(&passing(&second[1..])));
    let o = stoic(repo, &gate_args(&[]));
    assert!(!o.status.success());
    assert!(
        text(&o).contains(&format!("MISSING  {}", second[0])),
        "{}",
        text(&o)
    );
}

// ---------------------------------------------------------------- 5: two editors

/// A `stoic lsp` process. A thread reads its messages into a channel, so a
/// missing reply is a timeout, not a hang.
struct Client {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    rx: std::sync::mpsc::Receiver<serde_json::Value>,
}

const REPLY_TIMEOUT: Duration = Duration::from_secs(10);

impl Client {
    fn spawn(root: &Path) -> Client {
        use std::process::Stdio;
        let mut child = Command::new(STOIC)
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(Some(m)) = stoic::lsp::read_message(&mut stdout) {
                if tx.send(m).is_err() {
                    break;
                }
            }
        });
        let mut c = Client {
            stdin: child.stdin.take(),
            child,
            rx,
        };
        c.send(
            serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "rootUri": stoic::lsp::path_to_uri(root), "capabilities": {} } }),
        );
        assert_eq!(c.recv()["id"], 1);
        c.notify("initialized", serde_json::json!({}));
        c
    }

    fn send(&mut self, v: serde_json::Value) {
        stoic::lsp::write_message(self.stdin.as_mut().unwrap(), &v).unwrap();
    }

    fn notify(&mut self, method: &str, params: serde_json::Value) {
        self.send(serde_json::json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn recv(&self) -> serde_json::Value {
        self.rx.recv_timeout(REPLY_TIMEOUT).expect("a message")
    }

    fn open(&mut self, path: &Path, text: &str) {
        self.notify(
            "textDocument/didOpen",
            serde_json::json!({ "textDocument": { "uri": stoic::lsp::path_to_uri(path),
                "languageId": "stoic", "version": 1, "text": text } }),
        );
    }

    fn change(&mut self, path: &Path, version: u32, text: &str) {
        self.notify(
            "textDocument/didChange",
            serde_json::json!({ "textDocument": { "uri": stoic::lsp::path_to_uri(path), "version": version },
                "contentChanges": [{ "text": text }] }),
        );
    }

    fn uri_only(&mut self, method: &str, path: &Path) {
        self.notify(
            method,
            serde_json::json!({ "textDocument": { "uri": stoic::lsp::path_to_uri(path) } }),
        );
    }

    /// The diagnostics published next, by file name, until each of `files`
    /// has been published at least once, plus any that follow at once (one
    /// notification's publishes are written together). The latest one wins.
    fn diagnostics(&self, files: &[&Path]) -> BTreeMap<String, Vec<String>> {
        let mut got = BTreeMap::new();
        let want: Vec<String> = files.iter().map(|p| stoic::lsp::path_to_uri(p)).collect();
        loop {
            let done = want.iter().all(|u| got.contains_key(u));
            let m = if done {
                match self.rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(m) => m,
                    Err(_) => break,
                }
            } else {
                self.recv()
            };
            assert_eq!(m["method"], "textDocument/publishDiagnostics", "{m}");
            let msgs = m["params"]["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d["message"].as_str().unwrap().to_string())
                .collect();
            got.insert(m["params"]["uri"].as_str().unwrap().to_string(), msgs);
        }
        got.into_iter()
            .map(|(u, d)| (u.rsplit('/').next().unwrap().to_string(), d))
            .collect()
    }

    /// Nothing more arrives within `wait`.
    fn quiet(&self, wait: Duration) -> bool {
        self.rx.recv_timeout(wait).is_err()
    }

    fn shutdown(mut self) {
        self.send(serde_json::json!({ "jsonrpc": "2.0", "id": 99, "method": "shutdown" }));
        assert_eq!(self.recv()["id"], 99);
        self.notify("exit", serde_json::json!(null));
        drop(self.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }
}

const LIB: &str = "<form:f #u(>=3) #v @go />\n";
const LIB_WITHOUT_U: &str = "<form:f #v @go />\n";
const APP: &str = "<form:g->lib.f #-u />\n";
const APP2: &str = "<form:h->app.g />\n";

/// Two editors on one folder, each with its own `stoic lsp`. Edits in one
/// stay in its buffers: the other server keeps resolving against its own
/// (or the disk). Within one server, editing a file refreshes every open
/// file that reuses it, directly or through another file.
#[test]
fn two_language_servers_on_one_folder() {
    let root = scratch("lsp");
    let (lib, app, app2) = (
        root.join("lib.stoic"),
        root.join("app.stoic"),
        root.join("app2.stoic"),
    );
    for (p, t) in [(&lib, LIB), (&app, APP), (&app2, APP2)] {
        write(p, t);
    }
    let all = [lib.as_path(), app.as_path(), app2.as_path()];
    let clean = |d: &BTreeMap<String, Vec<String>>| d.values().all(Vec::is_empty);

    let mut a = Client::spawn(&root);
    let mut b = Client::spawn(&root);
    for c in [&mut a, &mut b] {
        for (p, t) in [(&lib, LIB), (&app, APP), (&app2, APP2)] {
            c.open(p, t);
        }
        let d = c.diagnostics(&all);
        assert!(clean(&d), "{d:?}");
    }

    // A drops `u` from lib without saving: A's app, which removes `u`, is
    // now wrong, and app2, which reuses app, says so too.
    a.change(&lib, 2, LIB_WITHOUT_U);
    let d = a.diagnostics(&all);
    assert!(d["lib.stoic"].is_empty(), "{d:?}");
    assert!(
        d["app.stoic"]
            .iter()
            .any(|m| m.contains("has no field `u` to remove")),
        "{d:?}"
    );
    assert!(!d["app2.stoic"].is_empty(), "app2 wasn't refreshed: {d:?}");
    println!("server A: a lib edit refreshed lib, app and app2: {d:?}");
    assert!(
        b.quiet(Duration::from_millis(200)),
        "B heard about A's buffer"
    );

    // B still resolves against its own buffers.
    b.change(&app, 2, APP);
    let d = b.diagnostics(&[app.as_path(), app2.as_path()]);
    assert!(clean(&d), "B saw A's unsaved edit: {d:?}");

    // A saves. B keeps its open lib buffer, so nothing changes for B…
    write(&lib, LIB_WITHOUT_U);
    a.uri_only("textDocument/didSave", &lib);
    let d = a.diagnostics(&all);
    assert!(!d["app.stoic"].is_empty(), "{d:?}");
    b.change(&app, 3, APP);
    let d = b.diagnostics(&[app.as_path()]);
    assert!(clean(&d), "{d:?}");
    // …until B closes lib: the saved file on disk stands in for it.
    b.uri_only("textDocument/didClose", &lib);
    let d = b.diagnostics(&all);
    assert!(
        d["lib.stoic"].is_empty(),
        "a closed file's diagnostics are cleared"
    );
    assert!(
        d["app.stoic"]
            .iter()
            .any(|m| m.contains("has no field `u` to remove")),
        "{d:?}"
    );
    println!("server B after closing lib: {d:?}");

    // A puts `u` back (unsaved): A's dependents are clean again, B's aren't.
    a.change(&lib, 3, LIB);
    let d = a.diagnostics(&all);
    assert!(clean(&d), "{d:?}");
    b.change(&app, 4, APP);
    let d = b.diagnostics(&[app.as_path()]);
    assert!(!clean(&d), "{d:?}");

    a.shutdown();
    b.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}
