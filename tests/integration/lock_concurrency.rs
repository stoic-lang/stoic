//! Concurrent `stoic lock` runs and a reader of `stoic.lock`. Runs compile
//! side by side and take `stoic.lock.lock` (an OS file lock on it) only to
//! replace the lock, waiting briefly for one another there; only a guard held
//! longer than that wait fails with "another stoic lock is running". A reader
//! never sees an empty or half-written lock, because each lock is written to a
//! temporary file and renamed over the old one. A guard file no process holds
//! (its run was killed) is taken over with a note, whatever pid it names.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stoic-conc-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn lock(dir: &Path, file: &str) -> Output {
    lock_with(dir, &[file])
}

fn lock_with(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_stoic"))
        .current_dir(dir)
        .arg("lock")
        .args(args)
        .output()
        .unwrap()
}

/// The pid of a process that has exited (and been reaped), so nothing runs
/// under it until the system reuses it, which takes far longer than a test.
fn dead_pid() -> u32 {
    let mut child = if cfg!(windows) {
        Command::new("cmd").args(["/C", "exit 0"]).spawn()
    } else {
        Command::new("sh").args(["-c", "exit 0"]).spawn()
    }
    .unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

/// `dir` holds exactly `want`; otherwise fail naming each stray file and
/// what it holds (a guard says whose it is), so a one-off failure under load
/// can be told apart from a guard or temporary file a run really left.
fn assert_only(dir: &Path, want: &[&str]) {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let strays: Vec<String> = names
        .iter()
        .filter(|n| !want.contains(&n.as_str()))
        // On Windows a released guard is emptied and stays.
        .filter(|n| {
            !(cfg!(windows)
                && n.as_str() == "stoic.lock.lock"
                && std::fs::read(dir.join(n)).is_ok_and(|t| t.is_empty()))
        })
        .map(|n| {
            let text = std::fs::read(dir.join(n)).unwrap_or_default();
            let text = String::from_utf8_lossy(&text[..text.len().min(200)]).into_owned();
            format!("{n} ({text:?})")
        })
        .collect();
    let missing: Vec<&&str> = want
        .iter()
        .filter(|w| !names.iter().any(|n| n == **w))
        .collect();
    assert!(
        strays.is_empty() && missing.is_empty(),
        "left behind: {strays:?}; missing: {missing:?}"
    );
}

/// Specs of different sizes, so consecutive locks differ in length too.
fn spec(n: usize) -> String {
    let mut s = String::from("<button:x @go />\n");
    for i in 0..n {
        s.push_str(&format!("<test:t{i}=x @go =>=\"done {i}\" />\n"));
    }
    s
}

#[test]
fn concurrent_locks_never_expose_a_torn_lock() {
    let root = scratch("race");
    std::fs::write(root.join("small.stoic"), spec(1)).unwrap();
    std::fs::write(root.join("big.stoic"), spec(200)).unwrap();
    let o = lock(&root, "small.stoic");
    assert!(o.status.success(), "{o:?}");
    let lock_path = root.join("stoic.lock");

    let stop = Arc::new(AtomicBool::new(false));
    let reads = Arc::new(AtomicUsize::new(0));
    let reader = {
        let (stop, reads, path) = (stop.clone(), reads.clone(), lock_path.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let text = std::fs::read_to_string(&path)
                    .unwrap_or_else(|e| panic!("the lock vanished mid-write: {e}"));
                let v: serde_json::Value = serde_json::from_str(&text)
                    .unwrap_or_else(|e| panic!("torn lock ({e}): {:?}", text));
                assert!(v["tests"].is_array(), "{text}");
                reads.fetch_add(1, Ordering::Relaxed);
            }
        })
    };

    let mut ok = 0;
    let mut busy = 0;
    for round in 0..10 {
        let writers: Vec<_> = (0..4)
            .map(|i| {
                let root = root.clone();
                let file = if (round + i) % 2 == 0 {
                    "big.stoic"
                } else {
                    "small.stoic"
                };
                std::thread::spawn(move || lock(&root, file))
            })
            .collect();
        for w in writers {
            let o = w.join().unwrap();
            let err = String::from_utf8_lossy(&o.stderr);
            if o.status.success() {
                ok += 1;
            } else {
                assert!(err.contains("another stoic lock is running"), "{err}");
                assert!(err.contains("stoic.lock.lock"), "{err}");
                busy += 1;
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    reader.join().expect("the reader saw a torn lock");

    // Each run holds the guard for milliseconds and waits up to 2 s for it,
    // so normally none is refused. Under heavy load (a busy CI machine) a run
    // may still time out; that refusal is correct and was checked above to
    // name the guard. What must never happen is a torn lock (the reader) or a
    // run that neither wrote nor said why.
    assert_eq!(ok + busy, 40, "{ok} ok, {busy} busy");
    assert!(
        ok >= busy,
        "most runs should get the guard: {ok} ok, {busy} busy"
    );
    assert!(reads.load(Ordering::Relaxed) > 0);
    // No guard and no temporary file left behind.
    assert_only(&root, &["big.stoic", "small.stoic", "stoic.lock"]);
    std::fs::remove_dir_all(&root).unwrap();
}

/// The guard at `dir`, holding `text`, held by this process until the
/// returned file is dropped.
fn hold(dir: &Path, text: &str) -> std::fs::File {
    let path = dir.join("stoic.lock.lock");
    std::fs::write(&path, text).unwrap();
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    f.try_lock().unwrap();
    f
}

#[test]
fn a_guard_held_by_a_live_process_is_refused() {
    let root = scratch("live");
    std::fs::write(root.join("a.stoic"), spec(1)).unwrap();
    // This test process holds it: as far as stoic can tell, it's a run
    // that's still going, so it waits for it, then gives up.
    let held = hold(&root, "pid 4242\n");
    let o = lock(&root, "a.stoic");
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("another stoic lock is running ("), "{err}");
    if cfg!(unix) {
        // Windows' lock covers reads too, so there the holder is unknown.
        assert!(err.contains("(pid 4242"), "{err}");
    }
    assert!(err.contains("it still held stoic.lock.lock"), "{err}");
    assert!(root.join("stoic.lock.lock").exists());
    assert!(!root.join("stoic.lock").exists());

    // Once it's released, even by exiting without removing the file,
    // locking works again.
    drop(held);
    let o = lock(&root, "a.stoic");
    assert!(o.status.success(), "{o:?}");
    assert_only(&root, &["a.stoic", "stoic.lock"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_guard_no_process_holds_is_taken_over() {
    let root = scratch("stale");
    std::fs::write(root.join("a.stoic"), spec(1)).unwrap();
    // Left by a killed run: whether its pid runs (here it's this test's own,
    // as it would be once the system reuses it) or not doesn't matter.
    for pid in [std::process::id(), dead_pid()] {
        std::fs::write(root.join("stoic.lock.lock"), format!("pid {pid}\n")).unwrap();
        let o = lock(&root, "a.stoic");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{err}");
        assert!(
            err.contains(&format!(
                "note: removed a stale guard left by pid {pid}; no run held it"
            )),
            "{err}"
        );
        assert_only(&root, &["a.stoic", "stoic.lock"]);
    }
    // One killed before it wrote anything: taken without a word.
    std::fs::write(root.join("stoic.lock.lock"), "").unwrap();
    let o = lock(&root, "a.stoic");
    assert!(o.status.success(), "{o:?}");
    assert!(o.stderr.is_empty(), "{o:?}");
    assert_only(&root, &["a.stoic", "stoic.lock"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn temporary_files_left_by_killed_runs_are_removed() {
    let root = scratch("temps");
    std::fs::write(root.join("a.stoic"), spec(1)).unwrap();
    // Only a run holding the guard writes one, so once this run holds it,
    // each is a leftover, even one naming a running pid (this test's own).
    let mut temps = [
        format!(".stoic.lock.{}-0.tmp", dead_pid()),
        format!(".stoic.lock.{}-0.tmp", std::process::id()),
    ];
    std::fs::write(root.join(&temps[0]), "{ half a lo").unwrap();
    std::fs::write(root.join(&temps[1]), "{ also half").unwrap();
    // A spec that doesn't compile: the run cleans up all the same.
    std::fs::write(root.join("b.stoic"), "<b></c>\n").unwrap();
    let o = lock(&root, "b.stoic");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "{err}");
    temps.sort();
    assert!(
        err.starts_with(&format!(
            "note: removed 2 temporary file(s) left by killed runs: {}\n",
            temps.join(", ")
        )),
        "{err}"
    );
    assert_only(&root, &["a.stoic", "b.stoic"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn force_unlock_removes_only_an_old_guard_of_another_host() {
    let root = scratch("force");
    std::fs::write(root.join("a.stoic"), spec(1)).unwrap();
    let guard = root.join("stoic.lock.lock");
    std::fs::write(&guard, "pid 4242\nhost elsewhere.invalid\nstarted 1.000\n").unwrap();
    // No process here holds it, but a run on that host might: refused.
    let o = lock(&root, "a.stoic");
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("another stoic lock may be running on elsewhere.invalid"),
        "{err}"
    );
    // Fresh: even --force-unlock leaves it, since that run may be going.
    let o = lock_with(&root, &["a.stoic", "--force-unlock"]);
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("over 10 minutes old"), "{err}");
    assert!(guard.exists());

    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(11 * 60);
    std::fs::File::options()
        .write(true)
        .open(&guard)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert!(!lock(&root, "a.stoic").status.success());
    let o = lock_with(&root, &["a.stoic", "--force-unlock"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(
        err.contains("note: removed a guard left by pid 4242 on elsewhere.invalid"),
        "{err}"
    );
    assert_only(&root, &["a.stoic", "stoic.lock"]);
    std::fs::remove_dir_all(&root).unwrap();
}
