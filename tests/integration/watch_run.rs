//! `stoic verify RESULTS --run CMD --watch` as a long-running child process:
//! it runs once, reruns when a locked spec changes, and doesn't rerun
//! because CMD rewrote RESULTS (which would loop forever). Unix only: the
//! test command is a shell one-liner, and Windows' console and process
//! handling isn't exercised here.
#![cfg(unix)]

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SPEC: &str = r#"<form:f #u(>=3, +"ada", -"x") @go />
<test:t1=f #u="ada" @go =>"done" />
"#;
const RESULTS: &str = "pass f_u_accepts_ada\npass f_u_rejects_x\npass t1\n";
/// Every run ends with this line, verified or not.
const SUMMARY: &str = "locked tests passed";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stoic-watch-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Kills the watcher however the test ends.
struct Watcher {
    child: Child,
    out: Arc<Mutex<String>>,
}

impl Watcher {
    fn spawn(dir: &Path, args: &[&str]) -> Watcher {
        let mut child = Command::new(env!("CARGO_BIN_EXE_stoic"))
            .current_dir(dir)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let out = Arc::new(Mutex::new(String::new()));
        for mut pipe in [
            Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>,
            Box::new(child.stderr.take().unwrap()),
        ] {
            let out = out.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = pipe.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    out.lock()
                        .unwrap()
                        .push_str(&String::from_utf8_lossy(&buf[..n]));
                }
            });
        }
        Watcher { child, out }
    }

    fn text(&self) -> String {
        self.out.lock().unwrap().clone()
    }

    fn runs(&self) -> usize {
        self.text().matches(SUMMARY).count()
    }

    /// Poll until `n` runs have finished, failing after a generous timeout.
    fn wait_for_runs(&mut self, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while self.runs() < n {
            if let Ok(Some(status)) = self.child.try_wait() {
                panic!("the watcher exited ({status}):\n{}", self.text());
            }
            assert!(
                Instant::now() < deadline,
                "waited for run {n}:\n{}",
                self.text()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn watch_with_run_reruns_on_spec_changes_only() {
    let root = scratch("run");
    std::fs::write(root.join("f.stoic"), SPEC).unwrap();
    std::fs::write(root.join("results.src"), RESULTS).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_stoic"))
        .current_dir(&root)
        .args(["lock", "f.stoic"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{o:?}");

    // The "test suite" rewrites results.txt on every run, as real ones do.
    let mut w = Watcher::spawn(
        &root,
        &[
            "verify",
            "results.txt",
            "--run",
            "cp results.src results.txt",
            "--watch",
        ],
    );
    w.wait_for_runs(1);
    assert!(
        w.text().contains("verified: 3/3 locked tests passed"),
        "{}",
        w.text()
    );

    // Rewriting results.txt isn't a reason to run again: watch a while.
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(w.runs(), 1, "{}", w.text());

    // A content change to a locked spec is (trailing whitespace keeps it
    // the same spec, so the run still verifies).
    std::fs::write(root.join("f.stoic"), format!("{SPEC}\n")).unwrap();
    w.wait_for_runs(2);
    std::thread::sleep(Duration::from_secs(3));
    let text = w.text();
    assert_eq!(w.runs(), 2, "the run's own results retriggered it:\n{text}");
    assert_eq!(
        text.matches("verified: 3/3 locked tests passed").count(),
        2,
        "{text}"
    );
    assert!(!text.contains("NOT verified"), "{text}");
    drop(w);
    std::fs::remove_dir_all(&root).unwrap();
}
