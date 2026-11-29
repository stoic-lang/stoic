//! What every self-spec test uses: temporary projects, the real binary,
//! git repositories, and assertions that return a reason instead of
//! panicking, so a failing test becomes one `fail ID: why` line.

// Shared by every area's tests; not each helper is used by each area.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// A test's outcome: `Err` says why it failed.
pub type R = Result<(), String>;
pub type TestFn = fn() -> R;

/// `F` in the specs: a form with one rule and two examples, and one test.
pub const F: &str =
    "<form:f #u(>=3, +\"ada\", -\"x\") @go />\n<test:t1=f #u=\"ada\" @go =>\"done\" />\n";
/// `R` in the specs: every test of `F`, passing.
pub const R_PASS: &str = "pass f_u_accepts_ada\npass f_u_rejects_x\npass t1\n";
/// What a test that changed only through its target reads as, in `stoic
/// lock` and `stoic verify` output.
pub const IT: &str = "what it tests changed (its own steps and expectations didn't)";
/// The same for two or more tests of one target, on one line.
pub const THEY: &str = "what they test changed (their own steps and expectations didn't)";
/// t1's summary in `F`.
pub const T1_SUMMARY: &str = "test of `f`: given u = \"ada\"; on go; expect \"done\" (not checked)";

/// The binary under test.
pub fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_stoic")
}

/// The stoic source tree the binary was built from.
pub fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The folder every temporary project of this run lives in. It is the git
/// ceiling for every child process, so a project is never inside a git
/// repository unless the test makes it one.
pub fn root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("stoic-self-spec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the temp root");
        std::fs::canonicalize(&dir).expect("canonical temp root")
    })
}

/// A command with the environment every child gets: no inherited `GIT_*`
/// variables (a git hook's `GIT_DIR` must never point a test at the real
/// repository), no user or system git config, and the temp root as git's
/// ceiling.
pub fn command(program: &str) -> Command {
    let mut c = Command::new(program);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            c.env_remove(k);
        }
    }
    // The agent a test runs as is the one it names.
    c.env_remove("STOIC_AGENT");
    c.env("GIT_CEILING_DIRECTORIES", root())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("LC_ALL", "C");
    c
}

/// What a command did.
pub struct Run {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub raw_stdout: Vec<u8>,
}

impl Run {
    pub fn from(o: Output) -> Run {
        Run {
            code: o.status.code(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
            raw_stdout: o.stdout,
        }
    }

    /// The run with the warnings about what verify can't enforce left out
    /// of stderr (a `warning:` line saying something has nothing verify
    /// can compare, or `warning: untested-rule:`, and its location lines):
    /// what "stderr" means in specs that say so.
    pub fn quiet(&self) -> Run {
        let mut out = String::new();
        let mut skipping = false;
        for line in self.stderr.split_inclusive('\n') {
            let enforcement = line.starts_with("warning: ")
                && (line.contains(" nothing verify can compare; add ")
                    || line.starts_with("warning: untested-rule: "));
            if enforcement {
                skipping = true;
                continue;
            }
            // A diagnostic's location and excerpt: ` --> `, `  |`, `2 | …`.
            let detail = line.starts_with(' ')
                || line.trim_start().starts_with("-->")
                || line
                    .split_once(" |")
                    .is_some_and(|(n, _)| n.trim().parse::<u32>().is_ok());
            if skipping && detail {
                continue;
            }
            skipping = false;
            out.push_str(line);
        }
        Run {
            code: self.code,
            stdout: self.stdout.clone(),
            stderr: out,
            raw_stdout: self.raw_stdout.clone(),
        }
    }

    /// The exit code as a Stoic value, to report with [`observe`]: the
    /// number, or `null` when a signal ended the run.
    pub fn code_value(&self) -> String {
        self.code.map_or("null".to_string(), |c| c.to_string())
    }

    fn show(&self) -> String {
        format!(
            "[exit {:?}]\n--- stdout\n{}--- stderr\n{}",
            self.code, self.stdout, self.stderr
        )
    }

    pub fn exit(&self, n: i32) -> R {
        if self.code == Some(n) {
            Ok(())
        } else {
            Err(format!("expected exit {n}\n{}", self.show()))
        }
    }

    pub fn out_has(&self, needle: &str) -> R {
        if self.stdout.contains(needle) {
            Ok(())
        } else {
            Err(format!("stdout lacks {needle:?}\n{}", self.show()))
        }
    }

    pub fn out_lacks(&self, needle: &str) -> R {
        if self.stdout.contains(needle) {
            Err(format!("stdout has {needle:?}\n{}", self.show()))
        } else {
            Ok(())
        }
    }

    pub fn err_has(&self, needle: &str) -> R {
        if self.stderr.contains(needle) {
            Ok(())
        } else {
            Err(format!("stderr lacks {needle:?}\n{}", self.show()))
        }
    }

    pub fn err_lacks(&self, needle: &str) -> R {
        if self.stderr.contains(needle) {
            Err(format!("stderr has {needle:?}\n{}", self.show()))
        } else {
            Ok(())
        }
    }

    pub fn err_starts(&self, prefix: &str) -> R {
        if self.stderr.starts_with(prefix) {
            Ok(())
        } else {
            Err(format!(
                "stderr doesn't start with {prefix:?}\n{}",
                self.show()
            ))
        }
    }

    /// stderr is exactly `line` and a newline.
    pub fn err_is(&self, line: &str) -> R {
        if self.stderr == format!("{line}\n") {
            Ok(())
        } else {
            Err(format!("stderr isn't exactly {line:?}\n{}", self.show()))
        }
    }

    pub fn err_empty(&self) -> R {
        if self.stderr.is_empty() {
            Ok(())
        } else {
            Err(format!("expected nothing on stderr\n{}", self.show()))
        }
    }

    pub fn out_empty(&self) -> R {
        if self.stdout.is_empty() {
            Ok(())
        } else {
            Err(format!("expected nothing on stdout\n{}", self.show()))
        }
    }

    /// stdout is exactly `lines`, each ending in a newline.
    pub fn out_is(&self, lines: &[&str]) -> R {
        let want: String = lines.iter().map(|l| format!("{l}\n")).collect();
        if self.stdout == want {
            Ok(())
        } else {
            Err(format!(
                "stdout isn't exactly\n{want}--- but\n{}",
                self.show()
            ))
        }
    }

    pub fn lines(&self) -> Vec<&str> {
        self.stdout.lines().collect()
    }

    /// stdout's lines starting with `prefix`.
    pub fn lines_starting(&self, prefix: &str) -> Vec<String> {
        self.stdout
            .lines()
            .filter(|l| l.starts_with(prefix))
            .map(str::to_string)
            .collect()
    }

    /// The first line, of stdout and then of stderr, that starts with
    /// `prefix` once trimmed; trimmed.
    pub fn line(&self, prefix: &str) -> Result<String, String> {
        self.stdout
            .lines()
            .chain(self.stderr.lines())
            .map(str::trim)
            .find(|l| l.starts_with(prefix))
            .map(str::to_string)
            .ok_or_else(|| format!("no line starts with {prefix:?}\n{}", self.show()))
    }

    /// The `DRIFT` lines of a verify run are exactly `want`.
    pub fn drift_is(&self, want: &[&str]) -> R {
        let got = self.lines_starting("DRIFT");
        if got == want {
            Ok(())
        } else {
            Err(format!("DRIFT lines aren't {want:#?}\n{}", self.show()))
        }
    }

    /// The verdict: the last line of stdout starting `verified: ` or `NOT
    /// verified: ` (a NOT verified one is followed by verify's next line).
    pub fn verdict(&self) -> &str {
        self.stdout
            .lines()
            .rfind(|l| l.starts_with("verified: ") || l.starts_with("NOT verified: "))
            .unwrap_or("")
    }

    /// The last line of stdout.
    pub fn last(&self) -> &str {
        self.stdout.lines().last().unwrap_or("")
    }

    pub fn verdict_is(&self, want: &str) -> R {
        if self.verdict() == want {
            Ok(())
        } else {
            Err(format!("the verdict isn't {want:?}\n{}", self.show()))
        }
    }

    pub fn verdict_ends(&self, want: &str) -> R {
        if self.verdict().ends_with(want) {
            Ok(())
        } else {
            Err(format!("the verdict doesn't end {want:?}\n{}", self.show()))
        }
    }

    /// stdout parsed as JSON.
    pub fn json(&self) -> Result<serde_json::Value, String> {
        serde_json::from_str(&self.stdout)
            .map_err(|e| format!("stdout isn't JSON ({e})\n{}", self.show()))
    }
}

/// `Err(why)` unless `cond`.
macro_rules! ensure {
    ($cond:expr, $($fmt:tt)+) => {
        if !$cond {
            return Err(format!($($fmt)+));
        }
    };
}

/// `a == b`, or why not.
pub fn same<T: PartialEq + std::fmt::Debug>(what: &str, got: T, want: T) -> R {
    if got == want {
        Ok(())
    } else {
        Err(format!("{what}: got {got:#?}, want {want:#?}"))
    }
}

/// A fresh empty folder under [`root`], removed when dropped.
pub struct Project {
    pub dir: PathBuf,
}

impl Project {
    pub fn new() -> Project {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = root().join(format!("p{}", N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).expect("create a temp project");
        Project { dir }
    }

    /// A project holding `a.stoic` = `text`.
    pub fn with_a(text: &str) -> Project {
        let p = Project::new();
        p.write("a.stoic", text);
        p
    }

    /// `F locked` in the specs.
    pub fn f_locked() -> Result<Project, String> {
        let p = Project::with_a(F);
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        Ok(p)
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    pub fn write(&self, rel: &str, text: &str) {
        self.write_bytes(rel, text.as_bytes());
    }

    pub fn write_bytes(&self, rel: &str, bytes: &[u8]) {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create folders");
        }
        std::fs::write(path, bytes).expect("write a file");
    }

    pub fn mkdir(&self, rel: &str) {
        std::fs::create_dir_all(self.path(rel)).expect("create a folder");
    }

    pub fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).unwrap_or_default()
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.path(rel).exists()
    }

    /// Replace `from` with `to` in `rel`, which must contain it.
    pub fn edit(&self, rel: &str, from: &str, to: &str) -> R {
        let text = self.read(rel);
        ensure!(text.contains(from), "{rel} doesn't contain {from:?}");
        self.write(rel, &text.replacen(from, to, 1));
        Ok(())
    }

    /// The names in the project's folder, sorted.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    pub fn names_are(&self, want: &[&str]) -> R {
        same(
            "the project's files",
            self.names(),
            want.iter().map(|s| s.to_string()).collect(),
        )
    }

    /// `stoic ARGS` in the project.
    pub fn stoic(&self, args: &[&str]) -> Run {
        self.stoic_in(".", args)
    }

    /// `stoic ARGS` in the project's subfolder `sub`.
    pub fn stoic_in(&self, sub: &str, args: &[&str]) -> Run {
        let o = command(bin())
            .current_dir(self.path(sub))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("run stoic");
        Run::from(o)
    }

    /// `stoic ARGS` with `input` on stdin.
    pub fn stoic_stdin(&self, args: &[&str], input: &str) -> Run {
        let mut child = command(bin())
            .current_dir(&self.dir)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run stoic");
        let mut stdin = child.stdin.take().expect("stdin");
        let input = input.to_string();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
        let o = child.wait_with_output().expect("wait for stoic");
        let _ = writer.join();
        Run::from(o)
    }

    /// The lock at `rel`, parsed.
    pub fn lock_json(&self, rel: &str) -> Result<serde_json::Value, String> {
        serde_json::from_str(&self.read(rel)).map_err(|e| format!("{rel} isn't JSON: {e}"))
    }

    /// Each locked test's `(id, hash, own)`, in lock order.
    pub fn hashes(&self) -> Result<Vec<(String, String, String)>, String> {
        let lock = self.lock_json("stoic.lock")?;
        Ok(lock["tests"]
            .as_array()
            .ok_or("the lock has no tests array")?
            .iter()
            .map(|t| {
                let s = |k: &str| t[k].as_str().unwrap_or("").to_string();
                (s("id"), s("hash"), s("own"))
            })
            .collect())
    }

    /// Remove every `own` from `stoic.lock`, as a lock written before them.
    pub fn strip_own(&self) -> R {
        let mut lock = self.lock_json("stoic.lock")?;
        for t in lock["tests"].as_array_mut().ok_or("no tests")? {
            t.as_object_mut().ok_or("not an object")?.remove("own");
        }
        self.write(
            "stoic.lock",
            &(serde_json::to_string_pretty(&lock).expect("json") + "\n"),
        );
        Ok(())
    }

    /// git ARGS in the project, isolated from the user's configuration.
    pub fn git(&self, args: &[&str]) -> R {
        let o = command("git")
            .current_dir(&self.dir)
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "user.name=stoic self-spec",
                "-c",
                "user.email=self-spec@stoic.invalid",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .output()
            .map_err(|e| format!("can't run git: {e}"))?;
        if o.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&o.stderr)
            ))
        }
    }

    pub fn git_out(&self, args: &[&str]) -> Result<String, String> {
        let o = command("git")
            .current_dir(&self.dir)
            .args(args)
            .output()
            .map_err(|e| format!("can't run git: {e}"))?;
        ensure!(o.status.success(), "git {args:?} failed");
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    }

    /// Make the project a git repository (`a git project`).
    pub fn git_init(&self) -> R {
        self.git(&["init", "-q"])
    }

    /// Commit everything and point `origin/main` at it (`a git project with
    /// origin/main`), as a clone of a remote has.
    pub fn git_origin_main(&self) -> R {
        self.git_commit_all()?;
        self.git(&["update-ref", "refs/remotes/origin/main", "HEAD"])
    }

    /// Commit everything in the project.
    pub fn git_commit_all(&self) -> R {
        self.git(&["add", "-A"])?;
        self.git(&["commit", "-q", "-m", "commit"])
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The pid of a process that has exited and been reaped.
pub fn dead_pid() -> u32 {
    let mut child = Command::new("sh")
        .args(["-c", "exit 0"])
        .spawn()
        .expect("spawn sh");
    let pid = child.id();
    child.wait().expect("wait for sh");
    pid
}

/// A pid that is running: this test process.
pub fn live_pid() -> u32 {
    std::process::id()
}

/// Set `path`'s modification time to `ago` in the past.
pub fn age(path: &Path, ago: Duration) {
    let when = std::time::SystemTime::now() - ago;
    std::fs::File::options()
        .write(true)
        .open(path)
        .expect("open to age")
        .set_modified(when)
        .expect("set mtime");
}

/// Run `stoic ARGS` in `dir`, close its stdout after reading 64 bytes, and
/// return its exit code and stderr.
pub fn closed_stdout(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let mut child = command(bin())
        .current_dir(dir)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run stoic");
    let mut out = child.stdout.take().expect("stdout");
    let mut buf = [0u8; 64];
    let _ = out.read_exact(&mut buf);
    drop(out);
    let mut err = String::new();
    let _ = child
        .stderr
        .take()
        .expect("stderr")
        .read_to_string(&mut err);
    let status = child.wait().expect("wait");
    (status.code(), err)
}

/// A spec defining `n` example tests: `<f:eN #x(+"aN") />` lines.
pub fn many_examples(n: usize) -> String {
    (0..n)
        .map(|i| format!("<f:e{i} #x(+\"a{i}\") />\n"))
        .collect()
}

/// Poll `cond` every 20 ms for up to `limit`.
pub fn wait_for(limit: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    cond()
}

thread_local! {
    /// What the test running on this thread has observed, by label.
    static OBSERVED: std::cell::RefCell<Vec<(String, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Report `value` as what the running test observed for its checked
/// expectation `label` (`""` when its one value has no label). The test
/// doesn't compare it: the runner writes it on the test's `pass` line,
/// `pass ID label = value`, and `stoic verify` compares it with the value
/// in `spec/stoic.lock`, so the expected value is written once, in the spec.
pub fn observe(label: &str, value: &str) -> R {
    let value = value.trim();
    ensure!(!value.is_empty(), "observed nothing for `{label}`");
    ensure!(
        !value.contains('\n'),
        "`{label}` observed several lines: {value:?}"
    );
    OBSERVED.with(|o| o.borrow_mut().push((label.to_string(), value.to_string())));
    Ok(())
}

/// How one test went.
pub struct Outcome {
    pub id: &'static str,
    /// `Err` says why it failed.
    pub result: R,
    pub took: Duration,
    /// What it reported with [`observe`], in order.
    pub observed: Vec<(String, String)>,
}

impl Outcome {
    /// Its lines in a results file: `pass ID`, `pass ID label = value` per
    /// observed value, or `fail ID: why` with why's lines joined.
    pub fn results_lines(&self) -> String {
        match &self.result {
            Ok(()) if self.observed.is_empty() => format!("pass {}\n", self.id),
            Ok(()) => self
                .observed
                .iter()
                .map(|(label, value)| match label.as_str() {
                    "" => format!("pass {} = {value}\n", self.id),
                    label => format!("pass {} {label} = {value}\n", self.id),
                })
                .collect(),
            Err(why) => {
                let why: Vec<&str> = why
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect();
                format!("fail {}: {}\n", self.id, why.join(" | "))
            }
        }
    }
}

/// Every test, run on threads, each caught if it panics. Outcomes come back
/// in the order given; the tests start longest first, by the durations the
/// last run saved with [`save_durations`] (tests it didn't time first of
/// all), so a slow test doesn't start last and leave the others' threads
/// idle. Most tests wait on child processes and a few sleep for seconds,
/// so there are at least 8 threads, even on fewer cores; past one per core,
/// spawning children contends in the kernel (measured on 18 cores: 8
/// threads 7.0 s, 18 threads 5.1 s, 36 threads 5.4 s).
pub fn run_all(tests: &[(&'static str, TestFn)]) -> Vec<Outcome> {
    let last = last_durations();
    let mut order: Vec<usize> = (0..tests.len()).collect();
    // Stable: ties, and every test on a first run, keep the given order.
    order.sort_by_key(|&i| std::cmp::Reverse(last.get(tests[i].0).copied().unwrap_or(u64::MAX)));
    let next = AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<Outcome>>> =
        tests.iter().map(|_| std::sync::Mutex::new(None)).collect();
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(8, 24);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                while let Some(&i) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let (id, f) = tests[i];
                    OBSERVED.with(|o| o.borrow_mut().clear());
                    let start = Instant::now();
                    let result = std::panic::catch_unwind(f).unwrap_or_else(|p| {
                        let msg = p
                            .downcast_ref::<String>()
                            .cloned()
                            .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                            .unwrap_or_default();
                        Err(format!("panicked: {msg}"))
                    });
                    *slots[i].lock().unwrap() = Some(Outcome {
                        id,
                        result,
                        took: start.elapsed(),
                        observed: OBSERVED.with(|o| o.take()),
                    });
                }
            });
        }
    });
    slots
        .into_iter()
        .map(|slot| slot.into_inner().unwrap().expect("every test ran"))
        .collect()
}

/// Where [`save_durations`] keeps each test's last run time, for
/// [`run_all`]'s order.
fn durations_path() -> PathBuf {
    repo().join("target/self-spec/durations.txt")
}

/// The last saved run time of each test, in ms; empty when there is none.
fn last_durations() -> std::collections::HashMap<String, u64> {
    std::fs::read_to_string(durations_path())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (ms, id) = l.split_once(' ')?;
            Some((id.to_string(), ms.parse().ok()?))
        })
        .collect()
}

/// Save each outcome's run time (`MS ID` lines) for the next run's order.
pub fn save_durations(outcomes: &[Outcome]) {
    let text: String = outcomes
        .iter()
        .map(|o| format!("{} {}\n", o.took.as_millis(), o.id))
        .collect();
    let _ = std::fs::write(durations_path(), text);
}
