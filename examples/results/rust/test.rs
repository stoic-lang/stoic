//! The tests for ../spec.stoic, as a small std-only Rust program. They write
//! results.txt in the current folder: one `pass ID`, `fail ID: why` or
//! `skip ID: why` line per test, using the exact IDs from `stoic tests`.
//!
//!   stoic verify results.txt --run "rustc rust/test.rs -o test-bin && ./test-bin" --strict

use std::collections::HashSet;
use std::panic;

// The implementation (normally in its own crate or module).
fn valid_username(name: &str) -> bool {
    name.chars().count() >= 3 && !name.contains(' ')
}

fn submit(accounts: &mut HashSet<String>, username: &str) -> Result<(), String> {
    if !valid_username(username) {
        return Err(format!("invalid username {username:?}"));
    }
    accounts.insert(username.to_string());
    Ok(())
}

/// What a test returns besides passing: `Err(Fail(..))` or `Err(Skip(..))`.
/// A panic counts as a failure too.
enum Outcome {
    Fail(String),
    #[allow(dead_code)] // none of these tests skips
    Skip(String),
}

/// Run one test and record its line; never stop early.
fn test(lines: &mut Vec<String>, id: &str, body: impl FnOnce() -> Result<(), Outcome>) {
    let line = match panic::catch_unwind(panic::AssertUnwindSafe(body)) {
        Ok(Ok(())) => format!("pass {id}"),
        Ok(Err(Outcome::Fail(why))) => format!("fail {id}: {}", one_line(&why)),
        Ok(Err(Outcome::Skip(why))) => format!("skip {id}: {}", one_line(&why)),
        Err(payload) => {
            let why = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panicked".to_string());
            format!("fail {id}: {}", one_line(&why))
        }
    };
    lines.push(line);
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn check(ok: bool, why: &str) -> Result<(), Outcome> {
    if ok { Ok(()) } else { Err(Outcome::Fail(why.to_string())) }
}

fn main() {
    // Panics are recorded as failures; keep their default output off stderr.
    panic::set_hook(Box::new(|_| {}));
    let mut lines = Vec::new();

    test(&mut lines, "signup_username_accepts_ada", || {
        check(valid_username("ada"), "rejected ada")
    });
    test(&mut lines, "signup_username_rejects_a_b", || {
        check(!valid_username("a b"), "accepted a b")
    });
    test(&mut lines, "ada_signs_up", || {
        let mut accounts = HashSet::new();
        submit(&mut accounts, "ada").map_err(Outcome::Fail)?;
        check(accounts.contains("ada"), "no account for ada")
    });

    std::fs::write("results.txt", lines.join("\n") + "\n").expect("write results.txt");
}
