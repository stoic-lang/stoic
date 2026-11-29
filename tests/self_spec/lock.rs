//! The tests `spec/lock.stoic` defines: what the lock holds, what changes
//! a hash, the guard, concurrent runs and the temporary files.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::support::{self, F, Project, R, age, live_pid, observe, same, wait_for};

fn is_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

type Hashes = Vec<(String, String, String)>;

/// `relocking after E`: the lock's hashes before and after `from` becomes
/// `to` in `file` and `stoic lock ARGS` runs again.
fn relock(
    p: &Project,
    file: &str,
    from: &str,
    to: &str,
    args: &[&str],
) -> Result<(Hashes, Hashes), String> {
    let before = p.hashes()?;
    p.edit(file, from, to)?;
    p.stoic(args).exit(0)?;
    Ok((before, p.hashes()?))
}

/// The project of lock_rename_shows_values (a form and t1, each checking a
/// value), with the `extra` lines after it, locked.
fn renaming(extra: &[&str]) -> Result<Project, String> {
    let mut text = String::from(
        "<form:f #u(>=3, +\"ada\", -\"ad\", +=>=\"ok\", -=>=\"too short\") @go />\n\
         <test:t1=f #u=\"ada\" @go =>shown=\"done\" />\n",
    );
    for l in extra {
        text.push_str(l);
        text.push('\n');
    }
    let p = Project::with_a(&text);
    p.stoic(&["lock", "a.stoic"]).exit(0)?;
    Ok(p)
}

/// `(hash, own)` of `id`.
fn of<'a>(h: &'a Hashes, id: &str) -> Result<(&'a str, &'a str), String> {
    h.iter()
        .find(|(i, _, _)| i == id)
        .map(|(_, hash, own)| (hash.as_str(), own.as_str()))
        .ok_or_else(|| format!("{id} isn't locked"))
}

/// Both of `id`'s hashes changed (`own_too`), or only its whole hash.
fn changed(before: &Hashes, after: &Hashes, id: &str, own_too: bool) -> R {
    let (b, a) = (of(before, id)?, of(after, id)?);
    ensure!(b.0 != a.0, "{id}'s hash didn't change");
    if own_too {
        ensure!(b.1 != a.1, "{id}'s own didn't change");
    } else {
        ensure!(b.1 == a.1, "{id}'s own changed");
    }
    Ok(())
}

fn unchanged(before: &Hashes, after: &Hashes, id: &str) -> R {
    same(&format!("{id}'s hashes"), of(before, id)?, of(after, id)?)
}

/// `this host`: the name `uname -n` prints.
fn this_host() -> Result<String, String> {
    let o = support::command("uname")
        .arg("-n")
        .output()
        .map_err(|e| format!("can't run uname: {e}"))?;
    let host = String::from_utf8_lossy(&o.stdout).trim().to_string();
    ensure!(
        o.status.success() && !host.is_empty(),
        "uname -n printed nothing"
    );
    Ok(host)
}

/// Now, in seconds since 1970.
fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// `G(P, H)`, written now.
fn g(pid: u32, host: &str) -> String {
    format!("pid {pid}\nhost {host}\nstarted {:.3}\n", now_secs())
}

/// The guard holding `text`, `held` by this process: the open file, whose
/// exclusive lock lasts until it is dropped.
fn hold(p: &Project, text: &str) -> Result<std::fs::File, String> {
    p.write("stoic.lock.lock", text);
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(p.path("stoic.lock.lock"))
        .map_err(|e| format!("opening the guard: {e}"))?;
    f.try_lock()
        .map_err(|e| format!("locking the guard: {e}"))?;
    Ok(f)
}

/// `guard.held_seconds`: the guard held, released after `secs` (removed,
/// then unlocked, as a run releases it), and a lock meanwhile.
fn held_for(secs: f64) -> Result<(support::Run, Duration, Project), String> {
    let p = Project::with_a(F);
    let held = hold(&p, &g(4242, &this_host()?))?;
    let guard = p.path("stoic.lock.lock");
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs_f64(secs));
        let _ = std::fs::remove_file(guard);
        drop(held);
    });
    let start = Instant::now();
    let o = p.stoic(&["lock", "a.stoic"]).quiet();
    let took = start.elapsed();
    release
        .join()
        .map_err(|_| "the holder panicked".to_string())?;
    Ok((o, took, p))
}

/// An accepted `held_seconds`: the run waited, then locked.
fn held_accepted(secs: f64) -> R {
    let (o, _, p) = held_for(secs)?;
    o.exit(0)?;
    ensure!(p.exists("stoic.lock"), "no lock was written");
    observe(
        "",
        &format!("{{ exit: {}, files: {} }}", o.code_value(), folder(&p)),
    )
}

/// A rejected `held_seconds`: after waiting 2 seconds the run gave up.
fn held_rejected(secs: f64) -> R {
    let (o, took, p) = held_for(secs)?;
    o.exit(1)?;
    o.err_has("another stoic lock is running")?;
    ensure!(
        took >= Duration::from_millis(1800),
        "gave up after {took:?}, not about 2 seconds"
    );
    ensure!(!p.exists("stoic.lock"), "a lock was written");
    let host = this_host()?;
    let error = secs_as_n(&o.line("error:")?).replace(&format!(" on {host},"), " on H,");
    observe(
        "",
        &format!(
            "{{ exit: {}, error: {}, files: {} }}",
            o.code_value(),
            q(&error),
            folder(&p)
        ),
    )
}

/// `guard.other_host_minutes`: G(4242, elsewhere.invalid), not held,
/// `minutes` old, and a lock with `--force-unlock`.
fn other_host_aged(minutes: f64) -> (support::Run, Duration, Project, String) {
    let p = Project::with_a(F);
    let text = g(4242, "elsewhere.invalid");
    p.write("stoic.lock.lock", &text);
    age(
        &p.path("stoic.lock.lock"),
        Duration::from_secs_f64(minutes * 60.0),
    );
    let start = Instant::now();
    let o = p.stoic(&["lock", "a.stoic", "--force-unlock"]);
    (o, start.elapsed(), p, text)
}

fn other_host_accepted(minutes: f64) -> R {
    let (o, _, p, _) = other_host_aged(minutes);
    o.err_has("note: removed a guard left by pid 4242 on elsewhere.invalid")?;
    o.exit(0)?;
    ensure!(p.exists("stoic.lock"), "no lock was written");
    ensure!(!p.exists("stoic.lock.lock"), "the guard is still there");
    let note = secs_as_n(&o.line("note: removed a guard")?);
    observe(
        "",
        &format!(
            "{{ exit: {}, note: {}, files: {} }}",
            o.code_value(),
            q(&note),
            folder(&p)
        ),
    )
}

fn other_host_rejected(minutes: f64) -> R {
    let (o, took, p, text) = other_host_aged(minutes);
    o.exit(1)?;
    o.err_has("--force-unlock only removes it once it's over 10 minutes old")?;
    ensure!(
        took >= Duration::from_millis(1800),
        "gave up after {took:?}, not about 2 seconds"
    );
    same("the guard", p.read("stoic.lock.lock"), text)?;
    let error = secs_as_n(&o.line("error:")?);
    observe(
        "",
        &format!(
            "{{ exit: {}, error: {}, files: {} }}",
            o.code_value(),
            q(&error),
            folder(&p)
        ),
    )
}

/// `stderr` is exactly `head`, a whole number, then `tail`: the number.
fn number_between(stderr: &str, head: &str, tail: &str) -> Result<u64, String> {
    stderr
        .strip_prefix(head)
        .and_then(|r| r.strip_suffix(tail))
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| format!("stderr isn't {head:?}, a number, then {tail:?}: {stderr:?}"))
}

/// `sh -c 'cat > PATH'` with `text` on stdin: a writer of the named pipe
/// that can be killed if stoic never opens it.
fn pipe_writer(p: &Project, path: &str, text: &str) -> std::process::Child {
    use std::io::Write;
    let mut c = support::command("sh")
        .current_dir(&p.dir)
        .args(["-c", &format!("cat > {path}")])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("spawn sh");
    c.stdin
        .take()
        .expect("stdin")
        .write_all(text.as_bytes())
        .expect("write");
    c
}

fn finish(mut c: std::process::Child, limit: Duration) -> R {
    let ok = wait_for(limit, || c.try_wait().ok().flatten().is_some());
    if !ok {
        let _ = c.kill();
        let _ = c.wait();
        return Err("stoic never read the named pipe".into());
    }
    Ok(())
}

/// An empty lock, as a named pipe's reader is given it.
const EMPTY_LOCK: &str = "{\"version\": 1, \"files\": [], \"tests\": []}\n";

/// Make `rel` a named pipe.
fn mkfifo(p: &Project, rel: &str) -> R {
    let made = support::command("mkfifo")
        .arg(p.path(rel))
        .status()
        .map_err(|e| format!("can't run mkfifo: {e}"))?;
    ensure!(made.success(), "mkfifo failed");
    Ok(())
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

/// "files": the names in the project's folder, sorted, as a Stoic array.
fn folder(p: &Project) -> String {
    strings(&p.names())
}

/// "stdout" with several lines: each trimmed, joined by ` | `.
fn joined(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" | ")
}

/// `line` with each number of seconds in `Ns ago` or `started Ns before`
/// written as N.
fn secs_as_n(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find(|c: char| c.is_ascii_digit()) {
        out.push_str(&rest[..i]);
        let digits = rest[i..]
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len() - i);
        let after = &rest[i + digits..];
        if after.starts_with("s ago") || after.starts_with("s before") {
            out.push('N');
        } else {
            out.push_str(&rest[i..i + digits]);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// "changed": for each test of `after`, in lock order, `same`, `hash` or
/// `hash and own` against `before` (`own` alone, or `added`, should
/// neither happen nor be hidden).
fn changes(before: &Hashes, after: &Hashes) -> String {
    changes_of(before, after, |_| true)
}

/// [`changes`] for the tests whose ID `pick` takes.
fn changes_of(before: &Hashes, after: &Hashes, pick: impl Fn(&str) -> bool) -> String {
    let parts: Vec<String> = after
        .iter()
        .filter(|(id, _, _)| pick(id))
        .map(|(id, hash, own)| {
            let state = match of(before, id) {
                Err(_) => "added",
                Ok((h, o)) => match (h != hash, o != own) {
                    (false, false) => "same",
                    (true, false) => "hash",
                    (true, true) => "hash and own",
                    (false, true) => "own",
                },
            };
            format!("{id}: {}", q(state))
        })
        .collect();
    format!("{{ {} }}", parts.join(", "))
}

/// The locked test IDs, in lock order, as a Stoic array.
fn locked_ids(p: &Project) -> Result<String, String> {
    let ids: Vec<String> = p.hashes()?.into_iter().map(|(id, _, _)| id).collect();
    Ok(strings(&ids))
}

// ---------------------------------------------------------------- merges

const BILLING: &str = "<module:money #cents\"whole cents\" @add />\n<test:money_adds=money @add=\"1, 2\" =>sum=\"3\" />\n";
const CART: &str =
    "<module:cart->billing.money @checkout />\n<test:cart_total=cart @checkout =>total=\"3\" />\n";
const TAX: &str = "<module:tax @rate />\n<test:tax_rate=tax @rate =>rate=\"0.2\" />\n";
const SEGMENTS: &str = "billing @agent-a: money\ncart @agent-b: cart\ntax @agent-c: tax\n";
/// The spec files of "the shop".
const SHOP_FILES: [&str; 4] = ["billing.stoic", "cart.stoic", "tax.stoic", "stoic.segments"];
/// "agent-a's edit" and "agent-b's edit".
const MONEY_TWICE: &str = "<test:money_twice=money @add=\"2, 2\" =>sum=\"4\" />\n";
const CART_EMPTY: &str = "<test:cart_empty=cart @checkout =>total=\"0\" />\n";
/// Cart with its own #cents, for the write-skew case.
const CART_OWN_CENTS: &str = "<module:cart->billing.money #cents\"whole cents\" @checkout />\n<test:cart_total=cart @checkout =>total=\"3\" />\n";

/// "the shop locked", with `cart` for cart.stoic.
fn shop_with(cart: &str) -> Result<Project, String> {
    let p = Project::new();
    p.write("billing.stoic", BILLING);
    p.write("cart.stoic", cart);
    p.write("tax.stoic", TAX);
    p.write("stoic.segments", SEGMENTS);
    p.stoic(&["lock", "."]).exit(0)?;
    Ok(p)
}

fn shop_locked() -> Result<Project, String> {
    shop_with(CART)
}

/// `line` added at the end of `file`.
fn append(p: &Project, file: &str, line: &str) -> R {
    p.write(file, &(p.read(file) + line));
    Ok(())
}

/// "X's lock": what `stoic lock . --as agent` writes after `edit`; the specs
/// and the lock are then put back.
fn agents_lock(
    p: &Project,
    agent: &str,
    edit: impl FnOnce(&Project) -> R,
) -> Result<String, String> {
    let specs: Vec<String> = SHOP_FILES.iter().map(|f| p.read(f)).collect();
    let base = p.read("stoic.lock");
    edit(p)?;
    p.stoic(&["lock", ".", "--as", agent]).exit(0)?;
    let out = p.read("stoic.lock");
    for (f, text) in SHOP_FILES.iter().zip(&specs) {
        p.write(f, text);
    }
    p.write("stoic.lock", &base);
    Ok(out)
}

/// "the coordinator's lock" of the specs `p` holds now, made in a copy.
fn coordinators_lock(p: &Project) -> Result<String, String> {
    let c = Project::new();
    for f in SHOP_FILES {
        c.write(f, &p.read(f));
    }
    c.stoic(&["lock", "."]).exit(0)?;
    // With the owners' fences agent-a's and agent-b's relocks stamp.
    let fences = "  \"fences\": {\n    \"billing\": {\n      \"holder\": \"agent-a\"\n    },\n    \"cart\": {\n      \"holder\": \"agent-b\"\n    }\n  },\n";
    let lock = c.read("stoic.lock");
    let at = lock.find("  \"tests\": [").ok_or("the lock has no tests")?;
    Ok(format!("{}{fences}{}", &lock[..at], &lock[at..]))
}

/// "a git shop", with `cart` for cart.stoic.
fn git_shop(cart: &str) -> Result<Project, String> {
    let p = shop_with(cart)?;
    p.git_init()?;
    p.git_commit_all()?;
    Ok(p)
}

/// On a new branch `name` from main: `edit`, relock as `agent`, commit;
/// then back on main.
fn branch(p: &Project, name: &str, agent: &str, edit: impl FnOnce(&Project) -> R) -> R {
    p.git(&["checkout", "-q", "-b", name, "main"])?;
    edit(p)?;
    p.stoic(&["lock", ".", "--as", agent]).exit(0)?;
    p.git(&["commit", "-q", "-a", "-m", name])?;
    p.git(&["checkout", "-q", "main"])
}

/// `same` when `got` is `want` byte for byte.
fn bytes(got: &str, want: &str) -> &'static str {
    if got == want { "same" } else { "different" }
}

/// Each run's first stderr line.
fn first_err(o: &support::Run) -> String {
    o.stderr.lines().next().unwrap_or("").to_string()
}

spec_tests! {
    fn guard_held_seconds_accepts_0_3() {
        held_accepted(0.3)
    }
    fn guard_held_seconds_rejects_4() {
        held_rejected(4.0)
    }
    fn guard_held_seconds_rejects_2_9() {
        held_rejected(2.9)
    }
    fn guard_other_host_minutes_accepts_11() {
        other_host_accepted(11.0)
    }
    fn guard_other_host_minutes_accepts_120() {
        other_host_accepted(120.0)
    }
    fn guard_other_host_minutes_rejects_9() {
        other_host_rejected(9.0)
    }
    fn guard_other_host_minutes_rejects_9_5() {
        other_host_rejected(9.5)
    }

    fn lock_writes() {
        let p = Project::with_a(F);
        let o = p.stoic(&["lock", "a.stoic"]).quiet();
        o.out_is(&["locked 3 tests from 1 file(s) into stoic.lock"])?;
        o.exit(0)?;
        observe("stdout", &o.stdout)?;
        let lock = p.lock_json("stoic.lock")?;
        same("version", lock["version"].clone(), serde_json::json!(1))?;
        let files = lock["files"].as_array().ok_or("no files")?;
        same("the number of files", files.len(), 1)?;
        same("the file's path", files[0]["path"].as_str(), Some("a.stoic"))?;
        ensure!(is_hex(files[0]["spec"].as_str().unwrap_or("")), "the spec hash isn't hex");
        let listed = p.stoic(&["tests", "a.stoic", "--format", "json"]).json()?;
        let tests = lock["tests"].as_array().ok_or("no tests")?;
        let ids: Vec<&str> = tests.iter().map(|t| t["id"].as_str().unwrap_or("")).collect();
        same("the IDs", ids.clone(), vec!["f_u_accepts_ada", "f_u_rejects_x", "t1"])?;
        observe("ids", &strings(&ids))?;
        // Every key any test has: t1 alone, a test element, has a skeleton.
        let mut keys: Vec<&str> = Vec::new();
        for t in tests {
            keys.extend(t.as_object().ok_or("a test isn't an object")?.keys().map(String::as_str));
        }
        keys.sort();
        keys.dedup();
        observe("test_keys", &strings(&keys))?;
        let skeletons: Vec<Option<&str>> = tests.iter().map(|t| t["skeleton"].as_str()).collect();
        same("which tests have a skeleton", skeletons.iter().map(Option::is_some).collect(), vec![false, false, true])?;
        let skeleton = skeletons[2].unwrap_or("");
        ensure!(
            is_hex(skeleton) && Some(skeleton) != tests[2]["hash"].as_str() && Some(skeleton) != tests[2]["own"].as_str(),
            "t1's skeleton {skeleton:?} isn't hex, or is its hash or own"
        );
        for (t, l) in tests.iter().zip(listed.as_array().ok_or("tests --format json")?) {
            let (hash, own) = (t["hash"].as_str().unwrap_or(""), t["own"].as_str().unwrap_or(""));
            same("file", t["file"].as_str(), Some("a.stoic"))?;
            ensure!(is_hex(hash) && is_hex(own) && hash != own, "hash {hash:?}, own {own:?}");
            same("summary", t["summary"].clone(), l["summary"].clone())?;
        }
        ensure!(p.read("stoic.lock").ends_with("}\n"), "the lock doesn't end in a newline");
        p.names_are(&["a.stoic", "stoic.lock"])?;
        observe("files", &folder(&p))?;
        let before = p.read("stoic.lock");
        let o = p.stoic(&["lock", "a.stoic"]).quiet();
        o.out_is(&["locked 3 tests from 1 file(s) into stoic.lock"])?;
        same("the relocked lock", p.read("stoic.lock"), before)
    }
    fn lock_relock_lists_changes() {
        let p = Project::f_locked()?;
        p.edit("a.stoic", "-\"x\")", "-\"x\", +\"bob\")")?;
        p.edit("a.stoic", "=>\"done\"", "=>\"done!\"")?;
        let o = p.stoic(&["lock", "a.stoic"]);
        o.out_is(&[
            "locked 4 tests from 1 file(s) into stoic.lock",
            "  + f_u_accepts_bob  `f.u` accepts \"bob\"",
            "  ~ t1  test of `f`: given u = \"ada\"; on go; expect \"done!\" (not checked)",
            "  tests: 1 changed, 0 only through their target, 1 added, 0 removed",
        ])?;
        observe("first", &joined(&o.stdout))?;
        p.edit("a.stoic", ", -\"x\", +\"bob\")", ")")?;
        let o = p.stoic(&["lock", "a.stoic"]);
        o.out_is(&[
            "locked 2 tests from 1 file(s) into stoic.lock",
            "  ~ t1  what it tests changed (its own steps and expectations didn't)",
            "  - f_u_accepts_bob  `f.u` accepts \"bob\"",
            "  - f_u_rejects_x  `f.u` rejects \"x\"",
            "  tests: 0 changed, 1 only through their target, 0 added, 2 removed",
        ])?;
        observe("second", &joined(&o.stdout))
    }
    fn lock_rename_shows_values() {
        let p = renaming(&[])?;
        p.edit("a.stoic", "<test:t1", "<test:t2")?;
        p.edit("a.stoic", "=>shown=\"done\"", "=>shown=\"done!\"")?;
        let o = p.stoic(&["lock", "a.stoic"]);
        o.out_is(&[
            "locked 3 tests from 1 file(s) into stoic.lock",
            "  ~ t1 -> t2  test of `f`: given u = \"ada\"; on go; expect `shown` exactly \"done!\" (reported back and compared)",
            "  value t1 -> t2 shown: done -> done! (a.stoic:2)",
            "  tests: 0 changed, 0 only through their target, 0 added, 0 removed, 1 renamed",
        ])?;
        observe("stdout", &joined(&o.stdout))
    }
    fn lock_rename_is_conservative() {
        let t3 = "<test:t3=f #u=\"ada\" @go =>shown=\"other\" />";
        let edits: [&[(&str, &str)]; 3] = [
            &[("<test:t1", "<test:t2"), ("#u=\"ada\" @go =>shown=\"done\"", "#u=\"bob\" @go =>shown=\"done\"")],
            &[("<test:t1", "<test:t2"), ("<test:t3", "<test:t4")],
            &[("<test:t1", "<test:t2"), ("=>shown=\"done\"", "=>seen=\"done\"")],
        ];
        let mut counts = Vec::new();
        for edit in edits {
            let p = renaming(&[t3])?;
            for (from, to) in edit {
                p.edit("a.stoic", from, to)?;
            }
            let o = p.stoic(&["lock", "a.stoic"]);
            o.exit(0)?;
            ensure!(
                !o.stdout.contains(" -> ") && !o.stdout.contains("  value "),
                "a rename or a value line\n{}",
                o.stdout
            );
            let added = o.lines_starting("  + ").len();
            let removed = o.lines_starting("  - ").len();
            // Each old test removed and each new one added.
            let want = if edit.iter().any(|(from, _)| *from == "<test:t3") { 2 } else { 1 };
            same("added and removed", (added, removed), (want, want))?;
            counts.push(o.lines().last().copied().unwrap_or("").trim().to_string());
        }
        observe("counts", &strings(&counts))
    }
    fn lock_folder_walk() {
        let p = Project::new();
        for f in ["z", "b", "sub/s", ".hidden/h", "target/t", "node_modules/n", ".git/g"] {
            p.write(&format!("y/{f}.stoic"), "<a />\n");
        }
        let o = p.stoic(&["lock", "y", "--lock", "y.lock"]);
        o.out_is(&["locked 0 tests from 3 file(s) into y.lock"])?;
        observe("stdout", &o.stdout)?;
        let lock = p.lock_json("y.lock")?;
        let paths: Vec<&str> = lock["files"]
            .as_array()
            .ok_or("no files")?
            .iter()
            .map(|f| f["path"].as_str().unwrap_or(""))
            .collect();
        same("the paths", paths.clone(), vec!["y/b.stoic", "y/sub/s.stoic", "y/z.stoic"])?;
        observe("paths", &strings(&paths))
    }
    fn lock_empty_folder() {
        let p = Project::new();
        p.mkdir("e");
        let o = p.stoic(&["lock", "e"]);
        o.err_is("error: no .stoic files in e")?;
        o.exit(1)?;
        ensure!(!p.exists("stoic.lock"), "a lock was written");
        observe("error", &o.stderr)?;
        observe("files", &folder(&p))
    }
    fn lock_paths_under_its_folder() {
        let p = Project::new();
        p.write("specs/a.stoic", F);
        let abs = p.path("specs/a.stoic").display().to_string();
        let runs: [(&str, &[&str]); 3] = [
            ("", &["lock", "specs/a.stoic"]),
            ("", &["lock", abs.as_str()]),
            ("specs", &["lock", "a.stoic", "--lock", "../stoic.lock"]),
        ];
        let (mut exits, mut paths) = (Vec::new(), Vec::new());
        for (sub, args) in runs {
            let o = if sub.is_empty() { p.stoic(args) } else { p.stoic_in(sub, args) };
            o.exit(0)?;
            exits.push(o.code_value());
            let text = p.read("stoic.lock");
            let lock = p.lock_json("stoic.lock")?;
            same("the file", lock["files"][0]["path"].as_str(), Some("specs/a.stoic"))?;
            let mut named: Vec<&str> = lock["files"]
                .as_array()
                .ok_or("no files")?
                .iter()
                .map(|f| f["path"].as_str().unwrap_or(""))
                .collect();
            for t in lock["tests"].as_array().ok_or("no tests")? {
                same("a test's file", t["file"].as_str(), Some("specs/a.stoic"))?;
                named.push(t["file"].as_str().unwrap_or(""));
            }
            named.sort();
            named.dedup();
            paths.push(strings(&named));
            ensure!(!text.contains(p.dir.to_str().unwrap_or("?")), "an absolute path is in the lock");
        }
        observe("exits", &format!("[{}]", exits.join(", ")))?;
        observe("paths", &format!("[{}]", paths.join(", ")))
    }
    fn lock_line_endings_keep_hashes() {
        let p = Project::with_a(&format!("<!--! one\n  two -->\n{F}"));
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        let comment = |p: &Project| -> Result<serde_json::Value, String> {
            let json = p.stoic(&["a.stoic", "--format", "json"]).json()?;
            Ok(json["elements"][0]["comments"][0].clone())
        };
        same("the comment as locked", comment(&p)?, serde_json::json!("one\n  two"))?;
        let locked = p.read("stoic.lock");
        p.write("a.stoic", &p.read("a.stoic").replace('\n', "\r\n"));
        let o = p.stoic(&["check", "a.stoic"]);
        observe("check", o.last())?;
        o.out_is(&["checked 1 file(s): they compile, are formatted and match stoic.lock"])?;
        o.exit(0)?;
        let o = p.stoic(&["lock", "a.stoic"]).quiet();
        observe("relock", &o.stdout)?;
        o.out_is(&["locked 3 tests from 1 file(s) into stoic.lock"])?;
        let unchanged = p.read("stoic.lock") == locked;
        observe("lock_unchanged", &unchanged.to_string())?;
        ensure!(unchanged, "relocking the \\r\\n checkout changed stoic.lock");
        let c = comment(&p)?;
        observe("comment", &crate::brief::text(c.as_str().unwrap_or("")))?;
        same("the comment", c, serde_json::json!("one\n  two"))
    }
    fn lock_warns_of_unportable_names() {
        let p = Project::new();
        p.write("specs/Aux.stoic", F);
        let o = p.stoic(&["lock", "specs"]).quiet();
        let want = "warning: specs/Aux.stoic can't be checked out on Windows (Aux is a device name there); rename it, so the lock verifies on every platform";
        observe("warning", o.stderr.trim())?;
        o.err_is(want)?;
        observe("exit", &o.code_value())?;
        o.exit(0)?;
        let lock = p.lock_json("stoic.lock")?;
        let paths: Vec<&str> = lock["files"]
            .as_array()
            .ok_or("no files")?
            .iter()
            .map(|f| f["path"].as_str().unwrap_or(""))
            .collect();
        observe("paths", &crate::brief::list(&paths))?;
        same("the paths", paths, vec!["specs/Aux.stoic"])
    }
    fn lock_refuses_spec_outside_its_folder() {
        let p = Project::new();
        p.write("specs/a.stoic", F);
        p.mkdir("locks");
        let o = p.stoic(&["lock", "specs/a.stoic", "--lock", "locks/stoic.lock"]);
        o.exit(1)?;
        observe("error", &o.line("error:")?)?;
        ensure!(!p.exists("locks/stoic.lock"), "a lock was written");
        Ok(())
    }
    fn lock_refuses_spec_in_hidden_folder() {
        let p = Project::new();
        p.write(".shadow/a.stoic", F);
        let o = p.stoic(&["lock", ".shadow/a.stoic"]);
        o.exit(1)?;
        observe("error", &o.line("error:")?)?;
        ensure!(!p.exists("stoic.lock"), "a lock was written");
        Ok(())
    }
    fn lock_missing_folder() {
        let p = Project::with_a(F);
        let o = p.stoic(&["lock", "a.stoic", "--lock", "missing/x.lock"]);
        o.err_is("error: can't write missing/x.lock: its folder missing doesn't exist (create it first); nothing was locked")?;
        o.exit(1)?;
        ensure!(!p.exists("missing"), "the folder was created");
        p.names_are(&["a.stoic"])?;
        observe("error", &o.stderr)?;
        observe("files", &folder(&p))
    }
    fn lock_refuses_broken_spec() {
        let p = Project::f_locked()?;
        let before = p.read("stoic.lock");
        p.write("a.stoic", &format!("{F}<b></c>\n"));
        let o = p.stoic(&["lock", "a.stoic"]).quiet();
        ensure!(
            o.stderr.ends_with("error: a.stoic doesn't compile; nothing was locked\n"),
            "stderr: {}",
            o.stderr
        );
        o.exit(1)?;
        same("the lock", p.read("stoic.lock"), before)?;
        observe("last", o.stderr.lines().last().unwrap_or(""))?;
        observe("exit", &o.code_value())?;
        observe("locked_ids", &locked_ids(&p)?)
    }
    fn lock_refuses_duplicate_ids() {
        let p = Project::new();
        let spec = "<button:x @go />\n<test:ok=x @go =>\"y\" />\n";
        p.write("a.stoic", spec);
        p.write("b.stoic", spec);
        let o = p.stoic(&["lock", "a.stoic", "b.stoic"]);
        o.err_is(
            "error: test ID `ok` is defined in both a.stoic and b.stoic; IDs must be unique across locked files, since one reported test would satisfy both (rename one); nothing was locked",
        )?;
        o.exit(1)?;
        ensure!(!p.exists("stoic.lock"), "a lock was written");
        observe("error", &o.stderr)?;
        observe("files", &folder(&p))
    }

    fn lock_hash_expectation() {
        let p = Project::f_locked()?;
        let (b, a) = relock(&p, "a.stoic", "=>\"done\"", "=>\"anything\"", &["lock", "a.stoic"])?;
        changed(&b, &a, "t1", true)?;
        unchanged(&b, &a, "f_u_accepts_ada")?;
        unchanged(&b, &a, "f_u_rejects_x")?;
        observe("changed", &changes(&b, &a))
    }
    fn lock_hash_step_order() {
        let p = Project::with_a("<form:f @go />\n<test:t1=f ^\"a\" ^\"b\" @go =>\"done\" />\n");
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        let (b, a) = relock(&p, "a.stoic", "^\"a\" ^\"b\"", "^\"b\" ^\"a\"", &["lock", "a.stoic"])?;
        changed(&b, &a, "t1", true)?;
        observe("changed", &changes(&b, &a))
    }
    fn lock_hash_note() {
        let p = Project::f_locked()?;
        let (b, a) = relock(&p, "a.stoic", "<test:t1=f", "<test:t1\"n\"=f", &["lock", "a.stoic"])?;
        changed(&b, &a, "t1", true)?;
        observe("changed", &changes(&b, &a))
    }
    fn lock_hash_field_steps() {
        let p = Project::with_a("<form:f #u(^\"a\", ^\"b\", >=3, +\"abc\") @go />\n");
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        let (b, a) = relock(&p, "a.stoic", "^\"a\", ^\"b\"", "^\"b\", ^\"a\"", &["lock", "a.stoic"])?;
        changed(&b, &a, "f_u_accepts_abc", true)?;
        observe("changed", &changes(&b, &a))
    }
    fn lock_hash_target_rule() {
        let p = Project::f_locked()?;
        let (b, a) = relock(&p, "a.stoic", ">=3", ">=2", &["lock", "a.stoic"])?;
        for id in ["f_u_accepts_ada", "f_u_rejects_x", "t1"] {
            changed(&b, &a, id, false)?;
        }
        observe("changed", &changes(&b, &a))
    }
    fn lock_hash_strictness() {
        let p = Project::f_locked()?;
        let (b, a) = relock(&p, "a.stoic", "#u(", "#u!(", &["lock", "a.stoic"])?;
        for id in ["f_u_accepts_ada", "f_u_rejects_x", "t1"] {
            changed(&b, &a, id, false)?;
        }
        observe("changed", &changes(&b, &a))
    }
    fn lock_hash_element_strictness() {
        let p = Project::f_locked()?;
        let (b, a) = relock(&p, "a.stoic", "<form:f", "<form?:f", &["lock", "a.stoic"])?;
        for id in ["f_u_accepts_ada", "f_u_rejects_x", "t1"] {
            changed(&b, &a, id, false)?;
        }
        observe("changed", &changes(&b, &a))
    }
    fn lock_hash_action_note() {
        let p = Project::f_locked()?;
        let (b, a) = relock(&p, "a.stoic", "@go =>\"done\"", "@go\"twice\" =>\"done\"", &["lock", "a.stoic"])?;
        changed(&b, &a, "t1", true)?;
        unchanged(&b, &a, "f_u_accepts_ada")?;
        unchanged(&b, &a, "f_u_rejects_x")?;
        observe("changed", &changes(&b, &a))
    }
    fn lock_hash_field_note() {
        let p = Project::f_locked()?;
        let (b, a) = relock(&p, "a.stoic", "#u(", "#u\"no spaces\"(", &["lock", "a.stoic"])?;
        for id in ["f_u_accepts_ada", "f_u_rejects_x", "t1"] {
            changed(&b, &a, id, false)?;
        }
        observe("changed", &changes(&b, &a))
    }
    fn lock_hash_field_transform() {
        let p = Project::f_locked()?;
        let (b, a) = relock(&p, "a.stoic", "-\"x\")", "-\"x\")->\"trimmed\"", &["lock", "a.stoic"])?;
        for id in ["f_u_accepts_ada", "f_u_rejects_x", "t1"] {
            changed(&b, &a, id, false)?;
        }
        observe("changed", &changes(&b, &a))
    }
    fn lock_hash_test_parts() {
        let edits = [
            ("input_note", "#u=\"ada\"", "#u\"typed\"=\"ada\""),
            ("input_marker", "#u=\"ada\"", "#u!=\"ada\""),
            ("strict", "@go =>\"done\"", "@go! =>\"done\""),
            ("animated", "@go =>\"done\"", "@~go =>\"done\""),
            ("background", "@go =>\"done\"", "@&go =>\"done\""),
            ("tag", "<test:t1", "<check:t1"),
            ("tag_marker", "<test:t1", "<test!:t1"),
            ("repeated", "<test:t1", "<test*:t1"),
            ("inside", "=>\"done\" />", "=>\"done\"><shown #text=\"done\" /></test>"),
        ];
        let mut parts = Vec::new();
        for (part, from, to) in edits {
            let p = Project::f_locked()?;
            let (b, a) = relock(&p, "a.stoic", from, to, &["lock", "a.stoic"])
                .map_err(|e| format!("{part}: {e}"))?;
            unchanged(&b, &a, "f_u_accepts_ada")?;
            unchanged(&b, &a, "f_u_rejects_x")?;
            let t1 = changes_of(&b, &a, |id| id == "t1");
            // `{ t1: 'STATE' }`: the state alone.
            let state = t1
                .trim_start_matches("{ t1: ")
                .trim_end_matches(" }")
                .to_string();
            parts.push(format!("{part}: {state}"));
        }
        observe("t1", &format!("{{ {} }}", parts.join(", ")))
    }
    fn lock_hash_other_file() {
        let p = Project::new();
        p.write("forms.stoic", "<form:f #u(>=3) @go />\n");
        p.write("t.stoic", "<test:t1=forms.f #u=\"ada\" @go =>\"done\" />\n");
        p.stoic(&["lock", "t.stoic"]).exit(0)?;
        let t = p.read("t.stoic");
        let (b, a) = relock(&p, "forms.stoic", ">=3", ">=2", &["lock", "t.stoic"])?;
        same("t.stoic", p.read("t.stoic"), t)?;
        changed(&b, &a, "t1", false)?;
        observe("changed", &changes(&b, &a))
    }
    fn lock_hash_kept_comment() {
        let p = Project::f_locked()?;
        let spec_before = p.lock_json("stoic.lock")?["files"][0]["spec"].clone();
        let (b, a) = relock(&p, "a.stoic", "<form", "<!--! left open: trimming -->\n\n<form", &["lock", "a.stoic"])?;
        let spec_after = p.lock_json("stoic.lock")?["files"][0]["spec"].clone();
        ensure!(spec_before != spec_after, "the spec hash didn't change");
        same("every test's hashes", a.clone(), b.clone())?;
        observe("changed", &changes(&b, &a))?;
        observe("spec_hash", if spec_before == spec_after { "same" } else { "changed" })
    }
    fn lock_hash_formatting() {
        let p = Project::f_locked()?;
        let before = p.read("stoic.lock");
        let hashes = p.hashes()?;
        p.write(
            "a.stoic",
            "<form:f   #u( >=3,+\"ada\" , -\"x\" )   @go/>\n\n\n<test:t1=f #u=\"ada\"\n   @go =>\"done\" />",
        );
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        same("the lock", p.read("stoic.lock"), before.clone())?;
        observe("changed", &changes(&hashes, &p.hashes()?))?;
        observe("bytes", if p.read("stoic.lock") == before { "same" } else { "differ" })
    }

    fn lock_guard_held_refused() {
        let p = Project::with_a(F);
        let text = g(4242, "elsewhere.invalid");
        let held = hold(&p, &text)?;
        p.write(".stoic.lock.123-0.tmp", "x");
        let start = Instant::now();
        let o = p.stoic(&["lock", "a.stoic"]).quiet();
        let took = start.elapsed();
        let n = number_between(
            &o.stderr,
            "error: another stoic lock is running (pid 4242 on elsewhere.invalid, started ",
            "s before this run asked): it still held stoic.lock.lock after waiting 2s; retry once it's done\n",
        )?;
        ensure!(n <= 1, "started {n}s before this run asked: the wait was counted");
        ensure!(took >= Duration::from_millis(1800), "gave up after {took:?}");
        o.exit(1)?;
        same("the guard", p.read("stoic.lock.lock"), text)?;
        ensure!(p.exists(".stoic.lock.123-0.tmp"), "the temporary file was removed");
        ensure!(!p.exists("stoic.lock"), "a lock was written");
        observe("error", &secs_as_n(&o.stderr))?;
        observe("files", &folder(&p))?;
        drop(held);
        Ok(())
    }
    fn lock_guard_held_never_forced() {
        let p = Project::with_a(F);
        let host = this_host()?;
        let held = hold(&p, &g(4242, &host))?;
        age(&p.path("stoic.lock.lock"), Duration::from_secs(3600));
        let o = p.stoic(&["lock", "a.stoic", "--force-unlock"]);
        o.exit(1)?;
        o.err_has("another stoic lock is running (pid 4242 on ")?;
        ensure!(p.exists("stoic.lock.lock"), "the guard was removed");
        let error = secs_as_n(&o.line("error:")?).replace(&format!(" on {host},"), " on H,");
        observe("error", &error)?;
        observe("files", &folder(&p))?;
        drop(held);
        Ok(())
    }
    fn lock_guard_unheld_taken() {
        let p = Project::with_a(F);
        let (pid, host) = (live_pid(), this_host()?);
        p.write("stoic.lock.lock", &g(pid, &host));
        let o = p.stoic(&["lock", "a.stoic"]).quiet();
        o.err_is(&format!("note: removed a stale guard left by pid {pid} on {host}; no run held it"))?;
        o.exit(0)?;
        p.names_are(&["a.stoic", "stoic.lock"])?;
        let note = o
            .stderr
            .trim()
            .replace(&format!(" pid {pid} on {host};"), " pid P on H;");
        observe("note", &note)?;
        observe("files", &folder(&p))
    }
    fn lock_guard_empty_taken() {
        let p = Project::with_a(F);
        p.write("stoic.lock.lock", "");
        let o = p.stoic(&["lock", "a.stoic"]).quiet();
        o.err_empty()?;
        o.exit(0)?;
        p.names_are(&["a.stoic", "stoic.lock"])?;
        observe("stderr", &q(&o.stderr))?;
        observe("files", &folder(&p))
    }
    fn lock_guard_garbage_not_echoed() {
        let p = Project::with_a(F);
        p.write("stoic.lock.lock", "\u{1b}[31mhello");
        let o = p.stoic(&["lock", "a.stoic"]).quiet();
        o.err_is("note: removed a stale guard that doesn't say whose it is; no run held it")?;
        o.exit(0)?;
        o.err_lacks("hello")?;
        o.err_lacks("\u{1b}")?;
        observe("stderr", &o.stderr)?;
        observe("exit", &o.code_value())
    }
    fn lock_guard_other_host_refused() {
        let p = Project::with_a(F);
        let text = g(4242, "elsewhere.invalid");
        p.write("stoic.lock.lock", &text);
        let start = Instant::now();
        let o = p.stoic(&["lock", "a.stoic"]).quiet();
        let took = start.elapsed();
        number_between(
            &o.stderr,
            "error: another stoic lock may be running on elsewhere.invalid: stoic.lock.lock was written there by pid 4242 ",
            "s ago, and file locks may not reach across machines (a network filesystem), so this run can't tell. If none is running there, remove stoic.lock.lock, or pass --force-unlock to remove it once it's over 10 minutes old\n",
        )?;
        ensure!(took >= Duration::from_millis(1800), "gave up after {took:?}");
        o.exit(1)?;
        same("the guard", p.read("stoic.lock.lock"), text)?;
        ensure!(!p.exists("stoic.lock"), "a lock was written");
        observe("error", &secs_as_n(&o.stderr))?;
        observe("files", &folder(&p))
    }
    fn lock_guard_says_whose() {
        let p = Project::with_a("<a:x @go />\n");
        mkfifo(&p, "stoic.lock")?;
        let mut child = support::command(support::bin())
            .current_dir(&p.dir)
            .args(["lock", "a.stoic"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn stoic");
        let pid = child.id();
        let mut seen = String::new();
        let fed = (|| -> R {
            // Its first read, before compiling.
            finish(pipe_writer(&p, "stoic.lock", EMPTY_LOCK), Duration::from_secs(5))?;
            // Under the guard, waiting on its second read.
            ensure!(
                wait_for(Duration::from_secs(5), || {
                    seen = p.read("stoic.lock.lock");
                    seen.ends_with('\n') && seen.lines().count() == 3
                }),
                "the run never wrote the guard: {seen:?}"
            );
            finish(pipe_writer(&p, "stoic.lock", EMPTY_LOCK), Duration::from_secs(5))
        })();
        if let Err(e) = fed {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        let run = support::Run::from(child.wait_with_output().expect("wait for stoic"));
        let lines: Vec<&str> = seen.lines().collect();
        same("its pid", lines[0], format!("pid {pid}").as_str())?;
        let host = this_host()?;
        same("its host", lines[1].to_string(), format!("host {host}"))?;
        let started = lines[2]
            .strip_prefix("started ")
            .filter(|t| t.split_once('.').is_some_and(|(_, d)| d.len() == 3))
            .and_then(|t| t.parse::<f64>().ok())
            .ok_or_else(|| format!("not a start time: {:?}", lines[2]))?;
        let off = (now_secs() - started).abs();
        ensure!(off.total_cmp(&60.0).is_le(), "started at {started}, not within a minute");
        run.exit(0)?;
        p.names_are(&["a.stoic", "stoic.lock"])?;
        // The guard, with what varies written as letters (see the spec).
        let guard: Vec<String> = lines
            .iter()
            .map(|l| match *l {
                l if l == format!("pid {pid}") => "pid N".to_string(),
                l if l == format!("host {host}") => "host H".to_string(),
                l if l == lines[2] => "started T".to_string(),
                l => l.to_string(),
            })
            .collect();
        observe("guard", &strings(&guard))?;
        observe("exit", &run.code_value())?;
        observe("files", &folder(&p))
    }
    fn lock_concurrent_runs() {
        let p = Project::new();
        let spec = |n: usize| {
            let mut s = String::from("<button:x @go />\n");
            for i in 0..n {
                s.push_str(&format!("<test:t{i}=x @go =>\"done {i}\" />\n"));
            }
            s
        };
        p.write("small.stoic", &spec(1));
        p.write("big.stoic", &spec(200));
        p.stoic(&["lock", "small.stoic"]).exit(0)?;
        let path = p.path("stoic.lock");
        let stop = Arc::new(AtomicBool::new(false));
        let reads = Arc::new(AtomicUsize::new(0));
        let reader = {
            let (stop, reads) = (stop.clone(), reads.clone());
            std::thread::spawn(move || -> Result<(), String> {
                while !stop.load(Ordering::Relaxed) {
                    let text = std::fs::read_to_string(&path).map_err(|e| format!("the lock vanished: {e}"))?;
                    let v: serde_json::Value =
                        serde_json::from_str(&text).map_err(|e| format!("a torn lock ({e}): {text:?}"))?;
                    ensure!(v["tests"].is_array(), "not a lock: {text}");
                    reads.fetch_add(1, Ordering::Relaxed);
                }
                Ok(())
            })
        };
        let (mut ok, mut busy) = (0, 0);
        let mut problem = None;
        for round in 0..3 {
            let runs: Vec<_> = (0..4)
                .map(|i| {
                    let file = if (round + i) % 2 == 0 { "big.stoic" } else { "small.stoic" };
                    support::command(support::bin())
                        .current_dir(&p.dir)
                        .args(["lock", file])
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::piped())
                        .spawn()
                        .expect("spawn stoic")
                })
                .collect();
            for r in runs {
                let o = r.wait_with_output().expect("wait");
                let err = String::from_utf8_lossy(&o.stderr);
                if o.status.success() {
                    ok += 1;
                } else if err.contains("another stoic lock is running") && err.contains("stoic.lock.lock") {
                    busy += 1;
                } else {
                    problem = Some(format!("a run failed without saying why: {err}"));
                }
            }
        }
        stop.store(true, Ordering::Relaxed);
        reader.join().map_err(|_| "the reader panicked".to_string())??;
        if let Some(p) = problem {
            return Err(p);
        }
        ensure!(ok >= busy, "{ok} runs locked, {busy} were refused");
        ensure!(reads.load(Ordering::Relaxed) > 0, "the reader never read");
        p.names_are(&["big.stoic", "small.stoic", "stoic.lock"])?;
        // Each run either locked or was refused, saying who held the guard.
        observe("accounted", &(ok + busy).to_string())?;
        observe("files", &folder(&p))
    }
    fn lock_changed_meanwhile() {
        let p = Project::new();
        p.write("b.stoic", "<a:x @go />\n<test:t2=x @go =>\"ok\" />\n");
        p.stoic(&["lock", "b.stoic", "--lock", "l.lock"]).exit(0)?;
        let l = p.read("l.lock");
        std::fs::remove_file(p.path("l.lock")).map_err(|e| e.to_string())?;
        std::fs::remove_file(p.path("b.stoic")).map_err(|e| e.to_string())?;
        p.write("a.stoic", "<a:x @go />\n<test:t1=x @go =>\"ok\" />\n");
        mkfifo(&p, "stoic.lock")?;
        let mut child = support::command(support::bin())
            .current_dir(&p.dir)
            .args(["lock", "a.stoic"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn stoic");
        let fed = (|| -> R {
            // Its first read, before compiling: an empty lock.
            finish(
                pipe_writer(&p, "stoic.lock", EMPTY_LOCK),
                Duration::from_secs(5),
            )?;
            // The second, under the guard, once the run holds it: L.
            ensure!(
                wait_for(Duration::from_secs(5), || p.exists("stoic.lock.lock")),
                "the run never took the guard"
            );
            finish(pipe_writer(&p, "stoic.lock", &l), Duration::from_secs(5))
        })();
        if let Err(e) = fed {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        let o = child.wait_with_output().expect("wait for stoic");
        let run = support::Run::from(o);
        run.err_has("note: stoic.lock changed while this run was compiling; relocked on top of it (the changes below are against the lock it replaced)")?;
        run.out_is(&[
            "locked 1 test from 1 file(s) into stoic.lock",
            "  + t1  test of `x`: given nothing; on go; expect \"ok\" (not checked)",
            "  - t2  test of `x`: given nothing; on go; expect \"ok\" (not checked)",
            "  tests: 0 changed, 0 only through their target, 1 added, 1 removed",
        ])?;
        let meta = std::fs::symlink_metadata(p.path("stoic.lock")).map_err(|e| e.to_string())?;
        ensure!(meta.file_type().is_file(), "stoic.lock isn't a regular file");
        let ids: Vec<String> = p.hashes()?.into_iter().map(|(id, _, _)| id).collect();
        same("the locked IDs", ids, vec!["t1".to_string()])?;
        observe("note", &run.line("note: stoic.lock changed")?)?;
        observe("stdout", &joined(&run.stdout))?;
        observe("ids", &locked_ids(&p)?)
    }
    fn lock_leftover_temps_under_guard() {
        let p = Project::f_locked()?;
        let mut temps = vec![
            ".stoic.lock.123-0.tmp".to_string(),
            format!(".stoic.lock.{}-0.tmp", live_pid()),
            "stoic.lock.lock.stale-123".to_string(),
        ];
        for f in &temps {
            p.write(f, "x");
        }
        p.write(".stoic.lock.abc.tmp", "x");
        let o = p.stoic(&["lock", "a.stoic"]).quiet();
        temps.sort();
        o.err_is(&format!(
            "note: removed 3 temporary file(s) left by killed runs: {}",
            temps.join(", ")
        ))?;
        o.exit(0)?;
        p.names_are(&[".stoic.lock.abc.tmp", "a.stoic", "stoic.lock"])?;
        // The names removed, the live pid written as L; their order (name
        // order, which depends on the pid) is checked above.
        let listed = o
            .stderr
            .trim()
            .strip_prefix("note: removed 3 temporary file(s) left by killed runs: ")
            .ok_or("no note")?;
        let mut removed: Vec<String> = listed
            .split(", ")
            .map(|n| n.replace(&format!(".{}-", live_pid()), ".L-"))
            .collect();
        removed.sort();
        observe("removed", &strings(&removed))?;
        observe("files", &folder(&p))
    }
    fn lock_leftover_temps_broken_spec() {
        let p = Project::f_locked()?;
        p.write(".stoic.lock.123-0.tmp", "x");
        p.write("a.stoic", &format!("{F}<b></c>\n"));
        let o = p.stoic(&["lock", "a.stoic"]).quiet();
        o.err_starts("note: removed 1 temporary file(s) left by killed runs: .stoic.lock.123-0.tmp\n")?;
        o.exit(1)?;
        p.names_are(&["a.stoic", "stoic.lock"])?;
        observe("note", o.stderr.lines().next().unwrap_or(""))?;
        observe("exit", &o.code_value())?;
        observe("files", &folder(&p))
    }

    // ------------------------------------------------- enforcement warnings
    fn lock_warns_unchecked() {
        let p = Project::with_a("<f:f @go />\n<test:t=f @go =>\"done\" />\n");
        let o = p.stoic(&["lock", "a.stoic"]);
        ensure!(p.exists("stoic.lock"), "no stoic.lock\n{}", o.stderr);
        o.err_has("--> a.stoic:2:")?;
        observe("warning", &o.line("warning: test `t`")?)?;
        observe("locked", &o.line("locked ")?)?;
        observe("exit", &format!("{}", o.code.unwrap_or(-1)))
    }
    fn lock_warns_unchecked_examples() {
        let p = Project::with_a("<f:f #u(>=1, +=1, -=0, -=>=\"no\") />\n");
        let o = p.stoic(&["lock", "a.stoic"]);
        o.err_lacks("#u's rejected")?;
        observe("warning", &o.line("warning: #u's")?)?;
        observe("exit", &format!("{}", o.code.unwrap_or(-1)))
    }
    fn lock_checked_is_quiet() {
        let p = Project::with_a(
            "<f:f #u(>=1, +=1, -=0, +=>=\"ok\", -=>=\"no\") @go />\n<test:t=f @go =>shown=\"done\" />\n",
        );
        let o = p.stoic(&["lock", "a.stoic"]);
        o.err_empty()?;
        observe("exit", &format!("{}", o.code.unwrap_or(-1)))?;
        observe("stderr", &q(&o.stderr))
    }

    // ------------------------------------------------- merging locks
    fn lock_merge_by_key() {
        let p = shop_locked()?;
        p.write("base.lock", &p.read("stoic.lock"));
        let ours = agents_lock(&p, "agent-a", |q| append(q, "billing.stoic", MONEY_TWICE))?;
        let theirs = agents_lock(&p, "agent-b", |q| append(q, "cart.stoic", CART_EMPTY))?;
        p.write("ours.lock", &ours);
        p.write("ours0.lock", &ours);
        p.write("theirs.lock", &theirs);
        append(&p, "billing.stoic", MONEY_TWICE)?;
        append(&p, "cart.stoic", CART_EMPTY)?;
        let o = p.stoic(&["merge-lock", "base.lock", "ours.lock", "theirs.lock"]);
        o.exit(0)?;
        let want = coordinators_lock(&p)?;
        let c = p.stoic(&["merge-lock", "--check", "ours0.lock", "theirs.lock", "--lock", "ours.lock"]);
        c.exit(0)?;
        observe("merged", &joined(&o.stdout))?;
        observe("bytes", bytes(&p.read("ours.lock"), &want))?;
        observe("check", &joined(&c.stdout))
    }
    fn lock_merge_driver() {
        let p = git_shop(CART)?;
        p.stoic(&["merge-lock", "--install"]).exit(0)?;
        branch(&p, "a", "agent-a", |q| append(q, "billing.stoic", MONEY_TWICE))?;
        branch(&p, "b", "agent-b", |q| append(q, "cart.stoic", CART_EMPTY))?;
        p.git(&["merge", "-q", "a"])?;
        p.git(&["merge", "-q", "--no-edit", "b"])?;
        let want = coordinators_lock(&p)?;
        let c = p.stoic(&["merge-lock", "--check"]);
        c.exit(0)?;
        observe("bytes", bytes(&p.read("stoic.lock"), &want))?;
        observe("check", &joined(&c.stdout))
    }
    fn lock_merge_conflict() {
        let p = shop_locked()?;
        p.write("base.lock", &p.read("stoic.lock"));
        let sum = |add: &'static str, sum: &'static str| {
            move |q: &Project| {
                q.edit(
                    "billing.stoic",
                    "@add=\"1, 2\" =>sum=\"3\"",
                    &format!("@add=\"{add}\" =>sum=\"{sum}\""),
                )
            }
        };
        let ours = agents_lock(&p, "agent-a", sum("2, 2", "4"))?;
        let theirs = agents_lock(&p, "agent-a", sum("2, 3", "5"))?;
        p.write("ours.lock", &ours);
        p.write("theirs.lock", &theirs);
        let o = p.stoic(&["merge-lock", "base.lock", "ours.lock", "theirs.lock", "stoic.lock"]);
        o.exit(1)?;
        let lock = p.lock_json("ours.lock")?;
        let t = lock["tests"]
            .as_array()
            .and_then(|ts| ts.iter().find(|t| t["id"] == "money_adds"))
            .ok_or("ours.lock has no money_adds")?;
        let checks: Vec<String> = t["checks"]
            .as_array()
            .ok_or("money_adds checks nothing")?
            .iter()
            .map(|c| {
                let s = |k: &str| q(c[k].as_str().unwrap_or(""));
                format!("{{ label: {}, value: {} }}", s("label"), s("value"))
            })
            .collect();
        observe("error", &joined(&o.stderr))?;
        observe("kept", &format!("[{}]", checks.join(", ")))?;
        // The same conflict in a segment no one owns: any relock may settle it.
        p.write("ours.lock", &ours);
        p.edit("stoic.segments", "billing @agent-a: money", "billing: money")?;
        let unowned = p.stoic(&["merge-lock", "base.lock", "ours.lock", "theirs.lock", "stoic.lock"]);
        unowned.exit(1)?;
        observe("unowned", unowned.stderr.lines().last().unwrap_or(""))?;
        observe("exit", &o.code_value())
    }
    fn lock_merge_combination() {
        let p = git_shop(CART_OWN_CENTS)?;
        p.stoic(&["merge-lock", "--install"]).exit(0)?;
        let cents = " #cents\"whole cents\"";
        branch(&p, "a", "agent-a", |q| q.edit("billing.stoic", cents, ""))?;
        branch(&p, "b", "agent-b", |q| {
            q.edit("cart.stoic", cents, "")?;
            append(q, "cart.stoic", CART_EMPTY)
        })?;
        p.git(&["merge", "-q", "a"])?;
        p.git(&["merge", "-q", "--no-commit", "b"])?;
        let c = p.stoic(&["merge-lock", "--check"]);
        observe("stdout", &joined(&c.stdout))?;
        observe("exit", &c.code_value())
    }
    fn lock_merge_no_base() {
        let p = shop_locked()?;
        let base = p.read("stoic.lock");
        let theirs = agents_lock(&p, "agent-b", |q| append(q, "cart.stoic", CART_EMPTY))?;
        p.write("ours.lock", &base);
        p.write("same.lock", &base);
        p.write("theirs.lock", &theirs);
        p.write("empty.lock", "");
        let first = p.stoic(&["merge-lock", "empty.lock", "ours.lock", "same.lock"]);
        first.exit(0)?;
        same("ours.lock", p.read("ours.lock"), base)?;
        let second = p.stoic(&["merge-lock", "empty.lock", "ours.lock", "theirs.lock"]);
        let conflicts: Vec<&str> = second
            .stderr
            .lines()
            .filter(|l| l.starts_with("  "))
            .map(str::trim)
            .collect();
        observe("first", first.stdout.lines().next().unwrap_or(""))?;
        observe("conflicts", &strings(&conflicts))?;
        observe("exit", &second.code_value())
    }
    fn lock_merge_install() {
        let p = git_shop(CART)?;
        let one = p.stoic(&["merge-lock", "--install"]);
        let two = p.stoic(&["merge-lock", "--install"]);
        one.exit(0)?;
        two.exit(0)?;
        same("the second run's stdout", two.stdout.as_str(), one.stdout.as_str())?;
        let attributes: Vec<String> = p.read(".git/info/attributes").lines().map(String::from).collect();
        let driver = p.git_out(&["config", "merge.stoic.driver"])?;
        let outside = Project::new().stoic(&["merge-lock", "--install"]);
        outside.exit(1)?;
        let stoic = support::bin();
        observe("stdout", &joined(&one.stdout).replace(stoic, "STOIC"))?;
        observe("attributes", &strings(&attributes))?;
        observe("driver", &driver.replace(stoic, "STOIC"))?;
        observe("outside", &first_err(&outside))
    }
    fn lock_merge_usage() {
        let p = shop_locked()?;
        p.write("base.lock", &p.read("stoic.lock"));
        p.write("bad.lock", "nope\n");
        let help = p.stoic(&["merge-lock", "--help"]);
        help.exit(0)?;
        let runs: [&[&str]; 6] = [
            &["merge-lock", "base.lock", "base.lock"],
            &["merge-lock", "--check", "x"],
            &["merge-lock", "--install", "x"],
            &["merge-lock", "--check", "--install"],
            &["merge-lock", "a", "b", "c", "--lock", "l"],
            &["merge-lock", "--strict"],
        ];
        let mut errors = Vec::new();
        for args in runs {
            let o = p.stoic(args);
            o.exit(2)?;
            let err = first_err(&o);
            same(
                &format!("stderr of {args:?}"),
                o.stderr.as_str(),
                format!("{err}\n\n{}\n", help.stdout).as_str(),
            )?;
            errors.push(err);
        }
        let bad = p.stoic(&["merge-lock", "base.lock", "bad.lock", "base.lock"]);
        bad.exit(1)?;
        same("bad.lock", p.read("bad.lock").as_str(), "nope\n")?;
        let h = p.stoic(&["help", "merge-lock"]);
        h.exit(0)?;
        same("help merge-lock", h.stdout.as_str(), help.stdout.as_str())?;
        observe("errors", &strings(&errors))?;
        observe("bad", &first_err(&bad))?;
        observe("help", h.stdout.lines().next().unwrap_or(""))
    }
    fn lock_merge_check_errors() {
        let p = shop_locked()?;
        let outside = p.stoic(&["merge-lock", "--check"]);
        outside.exit(1)?;
        p.git_init()?;
        p.git_commit_all()?;
        let no_merge = p.stoic(&["merge-lock", "--check"]);
        no_merge.exit(1)?;
        p.write("ours.lock", &p.read("stoic.lock"));
        append(&p, "billing.stoic", "<b></c>\n")?;
        let broken = p.stoic(&["merge-lock", "--check", "ours.lock", "ours.lock"]);
        broken.exit(1)?;
        let last = broken.stderr.lines().last().unwrap_or("").to_string();
        observe(
            "errors",
            &strings(&[first_err(&outside), first_err(&no_merge), last]),
        )
    }
}
