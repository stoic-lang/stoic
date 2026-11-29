//! Diff coverage end to end, with node's own coverage: a project whose
//! locked test runs under `node --test`, verified with `stoic verify --run
//! … --coverage lcov.info --against HEAD --strict`. A change the locked test
//! runs verifies; a new function no locked test runs is UNSPECIFIED. Skipped,
//! with a note, without node 22 or later (`--test-reporter=lcov`).
//! (`spec/diffcov.stoic` specifies the rules, on handwritten reports.)

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SPEC: &str = "<m:cart @total />\n<test:sums=cart @total =>total=\"3\" />\n";
const CART: &str = "function total(items) {\n  let t = 0;\n  for (const i of items) t += i;\n  return t;\n}\nmodule.exports = { total };\n";
const TEST: &str = "const test = require('node:test');\n\
const { observe, failed } = require('../stoic-results.cjs');\n\
const { total } = require('../src/cart.js');\n\
test('sums', () => {\n  try { observe('sums', 'total', total([1, 2])); } catch (e) { failed('sums', e); throw e; }\n});\n";
const RUN: &str = "node --test --experimental-test-coverage --test-reporter=lcov --test-reporter-destination=lcov.info";

fn node_major() -> Option<u32> {
    let out = Command::new("node").arg("--version").output().ok()?;
    let v = String::from_utf8_lossy(&out.stdout);
    v.trim()
        .trim_start_matches('v')
        .split('.')
        .next()?
        .parse()
        .ok()
}

/// A command isolated from the user's git configuration and the agent.
fn command(program: &str, dir: &Path) -> Command {
    let mut c = Command::new(program);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            c.env_remove(k);
        }
    }
    c.current_dir(dir)
        .env_remove("STOIC_AGENT")
        .env_remove("NODE_OPTIONS")
        .env("GIT_CEILING_DIRECTORIES", dir.parent().expect("a parent"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    c
}

fn run(program: &str, dir: &Path, args: &[&str]) -> Output {
    command(program, dir)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("running {program}: {e}"))
}

fn ok(o: Output, what: &str) -> String {
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        o.status.success(),
        "{what} failed:\n{out}{}",
        String::from_utf8_lossy(&o.stderr)
    );
    out
}

fn git(dir: &Path, args: &[&str]) {
    let mut all = vec![
        "-c",
        "user.name=stoic test",
        "-c",
        "user.email=test@stoic.invalid",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "core.hooksPath=/dev/null",
    ];
    all.extend(args);
    ok(run("git", dir, &all), &format!("git {args:?}"));
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn verify(dir: &Path) -> (Option<i32>, String) {
    let o = run(
        env!("CARGO_BIN_EXE_stoic"),
        dir,
        &[
            "verify",
            "results.txt",
            "--strict",
            "--against",
            "HEAD",
            "--coverage",
            "lcov.info",
            "--run",
            RUN,
        ],
    );
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o.status.code(), text)
}

#[test]
fn node_coverage_catches_a_new_function_no_locked_test_runs() {
    match node_major() {
        Some(n) if n >= 22 => {}
        found => {
            eprintln!(
                "note: skipped: needs node 22 or later for --test-reporter=lcov (found {found:?})"
            );
            return;
        }
    }
    let base = std::env::temp_dir().join(format!("stoic-diffcov-node-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("p")).unwrap();
    let base = Dir(std::fs::canonicalize(&base).unwrap());
    let dir = base.0.join("p");
    let write = |rel: &str, text: &str| {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    write("a.stoic", SPEC);
    write("src/cart.js", CART);
    write("test/cart.test.js", TEST);
    write(".gitignore", "results.txt\nlcov.info\n");
    let stoic = env!("CARGO_BIN_EXE_stoic");
    ok(run(stoic, &dir, &["lock", "a.stoic"]), "stoic lock");
    ok(
        run(
            stoic,
            &dir,
            &["harness", "--lang", "node", "--out", "stoic-results.cjs"],
        ),
        "stoic harness",
    );
    git(&dir, &["init", "-q"]);
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "start"]);

    // A change the locked test runs: specified.
    write(
        "src/cart.js",
        &CART.replace(
            "  let t = 0;\n  for (const i of items) t += i;\n  return t;\n",
            "  return items.reduce((a, b) => a + b, 0);\n",
        ),
    );
    let (code, out) = verify(&dir);
    assert_eq!(code, Some(0), "{out}");
    assert!(!out.contains("UNSPECIFIED"), "{out}");
    assert!(
        out.contains("coverage: 1/1 changed line(s) in 1 implementation file(s) since HEAD run by locked tests"),
        "{out}"
    );

    // Then, once that is committed, a new function no locked test runs:
    // unspecified, in one range.
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "reduce"]);
    write(
        "src/cart.js",
        "function total(items) {\n  return items.reduce((a, b) => a + b, 0);\n}\n\
         function discount(t) {\n  if (t > 100) return t * 0.9;\n  return t;\n}\n\
         module.exports = { total, discount };\n",
    );
    let (code, out) = verify(&dir);
    assert_eq!(code, Some(1), "{out}");
    let unspecified: Vec<&str> = out
        .lines()
        .filter(|l| l.starts_with("UNSPECIFIED"))
        .collect();
    assert_eq!(
        unspecified,
        ["UNSPECIFIED  src/cart.js:4-7  (changed since HEAD; no locked test runs it)"],
        "{out}"
    );
    let last = out
        .lines()
        .rfind(|l| l.starts_with("next: "))
        .unwrap_or_default();
    assert!(
        last.starts_with("next: 1 UNSPECIFIED above. Specify the behaviour first"),
        "{out}"
    );
}
