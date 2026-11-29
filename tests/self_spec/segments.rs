//! The tests `spec/segments.stoic` defines: `stoic.segments`, the lock's
//! definitions, targets and reads, `stoic segments`, attribution in
//! `stoic verify`, the scoped relock `stoic lock --as`, and `brief --as`.

use crate::support::{self, Project, R, Run, observe, same};

const BILLING: &str = "<module:money #cents\"whole cents\" @add />\n<test:money_adds=money @add=\"1, 2\" =>sum=\"3\" />\n";
const CART: &str =
    "<module:cart->billing.money @checkout />\n<test:cart_total=cart @checkout =>total=\"3\" />\n";
const TAX: &str = "<module:tax @rate />\n<test:tax_rate=tax @rate =>rate=\"0.2\" />\n";
const SEGMENTS: &str = "# owners for now; claims come later\nbilling @agent-a: money\ncart @agent-b: cart\ntax @agent-c: tax\n";
/// "R".
const R_SHOP: &str =
    "pass money_adds sum = 3\npass cart_total total = 3\npass tax_rate rate = 0.2\n";

/// Write "the shop" into `p`, under `dir` ("" for its folder).
fn shop_in(p: &Project, dir: &str) {
    let at = |f: &str| {
        if dir.is_empty() {
            f.to_string()
        } else {
            format!("{dir}/{f}")
        }
    };
    p.write(&at("billing.stoic"), BILLING);
    p.write(&at("cart.stoic"), CART);
    p.write(&at("tax.stoic"), TAX);
    p.write(&at("stoic.segments"), SEGMENTS);
}

/// "the shop".
fn shop() -> Project {
    let p = Project::new();
    shop_in(&p, "");
    p
}

/// "the shop locked".
fn shop_locked() -> Result<Project, String> {
    let p = shop();
    p.stoic(&["lock", "."]).exit(0)?;
    Ok(p)
}

/// "the shop committed": the shop locked in a git repository, everything
/// committed.
fn shop_committed() -> Result<Project, String> {
    let p = shop();
    p.git_init()?;
    p.stoic(&["lock", "."]).exit(0)?;
    p.git_commit_all()?;
    Ok(p)
}

/// The product shop's rule, and the engineer's app.
const RULES: &str = "<module:refund #days\"refunds within 30 days\" @refund />\n<test:refund_window=refund @refund=\"day 31\" =>refunded=\"no\" />\n";
const APP: &str = "<module:checkout @pay />\n<test:checkout_pays=checkout @pay =>paid=\"yes\" />\n";
/// extra.stoic in segments_owned_open: in no segment.
const EXTRA: &str = "<module:extra @go />\n<test:extra_goes=extra @go =>done=\"yes\" />\n";

/// A lock's fences (as the tests compare them, or `no fences`), and the
/// lock without them.
fn without_fences(lock: &serde_json::Value) -> (String, serde_json::Value) {
    let mut lock = lock.clone();
    let fences = lock
        .as_object_mut()
        .and_then(|o| o.remove("fences"))
        .map_or("no fences".to_string(), |f| f.to_string());
    (fences, lock)
}

/// "the shop locked" and "R".
fn shop_with_r() -> Result<Project, String> {
    let p = shop_locked()?;
    p.write("results.txt", R_SHOP);
    Ok(p)
}

/// Take defs, target, reads and rest out of `p`'s stoic.lock, as a lock
/// written before them.
fn strip(p: &Project) -> R {
    let mut lock = p.lock_json("stoic.lock")?;
    let o = lock.as_object_mut().ok_or("not an object")?;
    o.remove("defs");
    for f in o["files"].as_array_mut().ok_or("no files")? {
        f.as_object_mut().ok_or("not an object")?.remove("rest");
    }
    for t in o["tests"].as_array_mut().ok_or("no tests")? {
        let t = t.as_object_mut().ok_or("not an object")?;
        t.remove("target");
        t.remove("reads");
    }
    p.write(
        "stoic.lock",
        &(serde_json::to_string_pretty(&lock).expect("json") + "\n"),
    );
    Ok(())
}

/// `stoic ARGS` in `p` with the environment variables `env` set.
fn stoic_env(p: &Project, args: &[&str], env: &[(&str, &str)]) -> Run {
    let mut c = support::command(support::bin());
    c.current_dir(&p.dir)
        .args(args)
        .stdin(std::process::Stdio::null());
    for (k, v) in env {
        c.env(k, v);
    }
    Run::from(c.output().expect("run stoic"))
}

/// stderr's lines.
fn err_lines(o: &Run) -> Vec<&str> {
    o.stderr.lines().collect()
}

/// The first stdout line starting with `prefix`.
fn line_starting<'a>(o: &'a Run, prefix: &str) -> Result<&'a str, String> {
    o.stdout
        .lines()
        .find(|l| l.starts_with(prefix))
        .ok_or_else(|| format!("no line starts with {prefix:?}\n{}", o.stdout))
}

/// The last line but one of stdout.
fn second_last(o: &Run) -> &str {
    let lines = o.lines();
    lines.len().checked_sub(2).map_or("", |i| lines[i])
}

/// Whether `s` is a sha256 in hex.
fn hex(s: &str) -> bool {
    s.len() == 64
        && s.chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// An entry of the lock as the tests compare it, a value: a definition
/// without its hash, a test without its file, hashes, summary and checks.
fn entry(v: &serde_json::Value) -> String {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        for k in ["hash", "own", "skeleton", "summary", "checks"] {
            o.remove(k);
        }
        if o.contains_key("id") {
            o.remove("file");
        }
    }
    v.to_string()
}

/// The lock's entry in `list` (`defs` or `tests`) whose `key` is `name`.
fn find<'a>(
    lock: &'a serde_json::Value,
    list: &str,
    key: &str,
    name: &str,
) -> Result<&'a serde_json::Value, String> {
    lock[list]
        .as_array()
        .and_then(|a| a.iter().find(|e| e[key] == name))
        .ok_or_else(|| format!("no {list} entry with {key} {name}"))
}

/// `segments_file.line` with `line`: the shop locked, its billing line
/// replaced by `line`, then stoic segments; what it exits with.
fn segments_line(line: &str) -> R {
    let p = shop_locked()?;
    p.edit("stoic.segments", "billing @agent-a: money", line)?;
    let o = p.stoic(&["segments"]);
    observe("", &o.code.unwrap_or(-1).to_string())
}

/// `attribution.as` with `name`: the shop locked, R, then verify --as
/// NAME; what it exits with.
fn verify_as(name: &str) -> R {
    let p = shop_with_r()?;
    let o = p.stoic(&["verify", "results.txt", "--as", name]);
    observe("", &o.code.unwrap_or(-1).to_string())
}

/// The shop locked, with money's note changed.
const MONEY_NOTE: (&str, &str) = ("whole cents\"", "whole cents, never negative\"");
/// cart_total's checked value changed from 3 to `to`.
fn cart_total_to(p: &Project, to: &str) -> R {
    p.edit("cart.stoic", "=>total=\"3\"", &format!("=>total=\"{to}\""))
}

spec_tests! {
    // ------------------------------------------------- stoic.segments
    fn segments_file_line_accepts_billing_agent_a_money() {
        segments_line("billing @agent-a: money")
    }
    fn segments_file_line_accepts_billing_money() {
        segments_line("billing: money")
    }
    fn segments_file_line_accepts_space_billing_agent_a_money_who_owns_it() {
        segments_line("  billing  @agent-a :money   # who owns it")
    }
    fn segments_file_line_accepts_billing_agent_a_money_b0153c() {
        segments_line("billing @agent-a: money,")
    }
    fn segments_file_line_rejects_billing_money() {
        segments_line("billing money")
    }
    fn segments_file_line_rejects_billing_money_831c6b() {
        segments_line("billing @: money")
    }
    fn segments_file_line_rejects_bill_ing_money() {
        segments_line("bill ing: money")
    }
    fn segments_file_line_rejects_billing_agent_a_money() {
        segments_line("billing @agent a: money")
    }
    fn segments_file_line_rejects_billing_agent_a_monee() {
        segments_line("billing @agent-a: monee")
    }
    fn segments_file_line_rejects_billing_agent_a_money_adds() {
        segments_line("billing @agent-a: money_adds")
    }
    fn segments_file_line_rejects_tax_money() {
        segments_line("tax: money")
    }
    fn attribution_as_accepts_agent_b() {
        verify_as("agent-b")
    }
    fn attribution_as_accepts_a_b_c_9() {
        verify_as("a.b_c-9")
    }
    fn attribution_as_rejects_agent_b() {
        verify_as("agent b")
    }
    fn attribution_as_rejects_agent_b_9c229c() {
        verify_as("@agent-b")
    }
    fn attribution_as_rejects_a_b() {
        verify_as("a/b")
    }

    // ------------------------------------------------- the lock
    fn segments_lock_records() {
        let p = shop_locked()?;
        let lock = p.lock_json("stoic.lock")?;
        for d in lock["defs"].as_array().ok_or("no defs")? {
            ensure!(hex(d["hash"].as_str().unwrap_or("")), "a def's hash isn't hex: {d}");
        }
        for f in lock["files"].as_array().ok_or("no files")? {
            ensure!(hex(f["rest"].as_str().unwrap_or("")), "a file's rest isn't hex: {f}");
        }
        observe("money", &entry(find(&lock, "defs", "name", "money")?))?;
        observe("cart", &entry(find(&lock, "defs", "name", "cart")?))?;
        observe("cart_total", &entry(find(&lock, "tests", "id", "cart_total")?))?;
        observe("money_adds", &entry(find(&lock, "tests", "id", "money_adds")?))?;
        let names: Vec<&str> = lock["defs"]
            .as_array()
            .ok_or("no defs")?
            .iter()
            .filter_map(|d| d["name"].as_str())
            .collect();
        observe("names", &names.join(" "))
    }
    fn segments_lock_nested() {
        let p = Project::with_a(
            "<module:m>\n  <part:p #x(+\"y\", +=>=\"ok\") @go />\n</module>\n<test:t=p @go =>shown=\"1\" />\n",
        );
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        p.write("stoic.segments", "all: p\n");
        let lock = p.lock_json("stoic.lock")?;
        observe("p", &entry(find(&lock, "defs", "name", "p")?))?;
        observe("t", &entry(find(&lock, "tests", "id", "t")?))?;
        observe("example", &entry(find(&lock, "tests", "id", "p_x_accepts_y")?))?;
        let o = p.stoic(&["segments"]);
        o.exit(1)?;
        o.out_empty()?;
        observe("error", err_lines(&o).first().copied().unwrap_or(""))
    }
    fn segments_old_lock_verifies() {
        let p = shop_with_r()?;
        strip(&p)?;
        let o = p.stoic(&["verify", "results.txt"]);
        o.exit(0)?;
        observe("verdict", o.verdict())
    }
    fn segments_against_an_older_lock() {
        let p = shop();
        p.git_init()?;
        p.stoic(&["lock", "."]).exit(0)?;
        strip(&p)?;
        p.git_commit_all()?;
        p.stoic(&["lock", "."]).exit(0)?;
        ensure!(p.read("stoic.lock").contains("\"defs\""), "the relock wrote no defs");
        p.write("results.txt", R_SHOP);
        let o = p.stoic(&["verify", "results.txt", "--against", "HEAD"]);
        o.exit(0)?;
        ensure!(o.lines_starting("DRIFT").is_empty(), "a DRIFT line:\n{}", o.stdout);
        observe("verdict", o.verdict())
    }

    // ------------------------------------------------- stoic segments
    fn segments_list() {
        let p = shop_locked()?;
        let o = p.stoic(&["segments"]);
        o.exit(0)?;
        o.err_empty()?;
        observe("stdout", &o.lines().join(" | "))
    }
    fn segments_unassigned() {
        let p = Project::new();
        shop_in(&p, "shop");
        p.stoic_in("shop", &["lock", "."]).exit(0)?;
        p.edit("shop/stoic.segments", "tax @agent-c: tax\n", "")?;
        let o = p.stoic(&["segments", "--lock", "shop/stoic.lock"]);
        o.exit(0)?;
        observe("stdout", &o.lines().join(" | "))
    }
    fn segments_file_errors() {
        let p = shop_locked()?;
        p.write(
            "stoic.segments",
            "billing @agent-a: money\ncart: cart money\nbill ing: tax\nbilling: tax\noops\ntax @agent-c: monee money_adds\n",
        );
        let o = p.stoic(&["segments"]);
        o.exit(1)?;
        o.out_empty()?;
        let lines = err_lines(&o);
        same("the number of stderr lines", lines.len(), 6)?;
        for (label, line) in ["both", "name", "twice", "line", "unknown", "test"].iter().zip(lines) {
            observe(label, line)?;
        }
        Ok(())
    }
    fn segments_needs() {
        let p = Project::with_a("<module:m @go />\n");
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        let o = p.stoic(&["segments"]);
        o.exit(1)?;
        o.out_empty()?;
        observe("none", o.stderr.trim_end())?;
        let shop = shop_locked()?;
        strip(&shop)?;
        let o = shop.stoic(&["segments"]);
        o.exit(1)?;
        o.out_empty()?;
        observe("old", o.stderr.trim_end())?;
        let o = p.stoic(&["segments", "x"]);
        o.exit(2)?;
        o.out_empty()?;
        observe("args", o.stderr.lines().next().unwrap_or(""))
    }

    // ------------------------------------------------- attribution
    fn segments_verify_attributes() {
        let p = shop_locked()?;
        p.write(
            "results.txt",
            "fail money_adds: boom\npass cart_total total = 4\ndispute tax_rate: the ticket says 0.25\n",
        );
        let o = p.stoic(&["verify", "results.txt"]);
        o.exit(1)?;
        observe("dispute", line_starting(&o, "DISPUTE")?)?;
        observe("failed", line_starting(&o, "FAILED")?)?;
        observe("wrong", line_starting(&o, "WRONG")?)?;
        observe("verdict", o.verdict())
    }
    fn segments_verify_missing_skipped() {
        let p = shop_locked()?;
        p.write("results.txt", "skip money_adds: later\npass tax_rate rate = 0.2\n");
        let o = p.stoic(&["verify", "results.txt"]);
        observe("skipped", line_starting(&o, "SKIPPED")?)?;
        observe("missing", line_starting(&o, "MISSING")?)?;
        observe("pass", line_starting(&o, "pass")?)
    }
    fn segments_verify_drift() {
        let p = shop_locked()?;
        p.edit("billing.stoic", MONEY_NOTE.0, MONEY_NOTE.1)?;
        cart_total_to(&p, "4")?;
        let o = p.stoic(&["verify", "/dev/null"]);
        let drift = o.lines_starting("DRIFT");
        same("the number of DRIFT lines", drift.len(), 4)?;
        let check = p.stoic(&["check", "billing.stoic", "cart.stoic", "tax.stoic"]);
        same("check's DRIFT lines", check.lines_starting("DRIFT"), drift.clone())?;
        for (label, line) in ["billing", "cart", "money_adds", "cart_total"].iter().zip(&drift) {
            observe(label, line)?;
        }
        observe("value", line_starting(&o, "VALUE")?)
    }
    fn segments_verify_file_mixed() {
        let p = shop_locked()?;
        p.edit("stoic.segments", "tax @agent-c: tax\n", "")?;
        p.edit("tax.stoic", "<module:tax @rate />", "<module:tax @rate=\"20%\" />")?;
        p.write("billing.stoic", &format!("<!--! Prices in cents. -->\n\n{BILLING}"));
        let o = p.stoic(&["verify", "/dev/null"]);
        let drift = o.lines_starting("DRIFT");
        same("the number of DRIFT lines", drift.len(), 3)?;
        for (label, line) in ["billing", "tax", "tax_rate"].iter().zip(&drift) {
            observe(label, line)?;
        }
        Ok(())
    }
    fn segments_verify_bad_file() {
        let p = shop_with_r()?;
        p.edit("stoic.segments", "tax @agent-c: tax", "tax @agent-c: tax money")?;
        let o = p.stoic(&["verify", "results.txt"]);
        o.exit(1)?;
        ensure!(!o.stdout.contains("(segment"), "a line names a segment:\n{}", o.stdout);
        observe("error", line_starting(&o, "ERROR")?)
    }
    fn segments_verify_as() {
        let p = shop_locked()?;
        p.write("results.txt", "fail money_adds: boom\npass cart_total total = 3\nfail tax_rate: no rate\n");
        let flag = p.stoic(&["verify", "results.txt", "--as", "agent-b"]);
        let env = stoic_env(&p, &["verify", "results.txt"], &[("STOIC_AGENT", "agent-b")]);
        flag.exit(1)?;
        same("stdout with STOIC_AGENT", env.stdout.as_str(), flag.stdout.as_str())?;
        same("the line before the next line", second_last(&flag), flag.verdict())?;
        observe("verdict", flag.verdict())?;
        observe("others", flag.last())?;
        let a = p.stoic(&["verify", "results.txt", "--as", "agent-a"]);
        observe("agent_a", a.last())
    }
    fn segments_verify_as_all_pass() {
        let p = shop_with_r()?;
        for (label, agent) in [("agent_c", "agent-c"), ("agent_x", "agent-x")] {
            let o = p.stoic(&["verify", "results.txt", "--as", agent]);
            o.exit(0)?;
            ensure!(o.verdict().starts_with("verified: "), "the verdict isn't last:\n{}", o.stdout);
            observe(label, o.verdict())?;
        }
        Ok(())
    }
    fn segments_verify_as_without_file() {
        let p = shop_with_r()?;
        std::fs::remove_file(p.path("stoic.segments")).map_err(|e| e.to_string())?;
        let with = p.stoic(&["verify", "results.txt", "--as", "agent-b"]);
        let without = p.stoic(&["verify", "results.txt"]);
        with.exit(0)?;
        same("stdout", with.stdout.as_str(), without.stdout.as_str())?;
        observe("note", with.stderr.trim_end())
    }
    fn segments_verify_as_bad_name() {
        let p = shop_with_r()?;
        let o = p.stoic(&["verify", "results.txt", "--as", "agent b"]);
        o.exit(2)?;
        observe("flag", o.stderr.lines().next().unwrap_or(""))?;
        let o = stoic_env(&p, &["verify", "results.txt"], &[("STOIC_AGENT", "agent b")]);
        o.exit(2)?;
        observe("env", o.stderr.lines().next().unwrap_or(""))?;
        stoic_env(&p, &["verify", "results.txt"], &[("STOIC_AGENT", "")]).exit(0)
    }

    // ------------------------------------------------- stoic lock --as
    fn segments_lock_as_own() {
        let p = shop_locked()?;
        cart_total_to(&p, "4")?;
        let o = p.stoic(&["lock", ".", "--as", "agent-b"]);
        o.exit(0)?;
        let scoped = p.read("stoic.lock");
        // A coordinator's relock of the same specs changes nothing more.
        p.stoic(&["lock", "."]).exit(0)?;
        same("stoic.lock", p.read("stoic.lock"), scoped)?;
        observe("first", o.lines().first().copied().unwrap_or(""))?;
        observe("value", o.lines().iter().find(|l| l.starts_with("  value ")).copied().unwrap_or(""))?;
        observe("last", o.last())
    }
    fn segments_lock_as_refuses_outside() {
        let p = shop_locked()?;
        let before = p.read("stoic.lock");
        p.edit("tax.stoic", "<module:tax @rate", "<module:tax\"VAT\" @rate")?;
        let o = p.stoic(&["lock", ".", "--as", "agent-b"]);
        o.exit(1)?;
        o.out_empty()?;
        same("stoic.lock", p.read("stoic.lock"), before)?;
        let lines = err_lines(&o);
        same("the number of stderr lines", lines.len(), 4)?;
        for (label, line) in ["head", "tax", "tax_rate", "ask"].iter().zip(lines) {
            observe(label, line)?;
        }
        Ok(())
    }
    fn segments_lock_as_refuses_reuse() {
        let p = shop_locked()?;
        let before = p.read("stoic.lock");
        p.edit("billing.stoic", MONEY_NOTE.0, MONEY_NOTE.1)?;
        let o = p.stoic(&["lock", ".", "--as", "agent-a"]);
        o.exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before)?;
        let lines = err_lines(&o);
        same("the number of stderr lines", lines.len(), 4)?;
        for (label, line) in ["head", "cart", "cart_total", "ask"].iter().zip(lines) {
            observe(label, line)?;
        }
        Ok(())
    }
    fn segments_lock_as_mid_edit() {
        let p = shop_locked()?;
        let before = p.read("stoic.lock");
        p.edit("billing.stoic", MONEY_NOTE.0, MONEY_NOTE.1)?;
        cart_total_to(&p, "4")?;
        let o = p.stoic(&["lock", ".", "--as", "agent-b"]);
        o.exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before)?;
        let lines = err_lines(&o);
        same("the number of stderr lines", lines.len(), 5)?;
        for (label, line) in ["head", "cart", "cart_total", "next", "end"].iter().zip(lines) {
            observe(label, line)?;
        }
        Ok(())
    }
    fn segments_lock_as_items() {
        let p = shop_locked()?;
        let before = p.read("stoic.lock");
        p.edit("stoic.segments", "tax @agent-c: tax", "tax @agent-c: tax levy")?;
        p.write("tax.stoic", "<module:levy @rate />\n<test:levy_rate=levy @rate =>rate=\"0.2\" />\n");
        p.write("extra.stoic", "<!--! Extra. -->\n<test:extra_levy=tax.levy @rate =>rate=\"0.1\" />\n");
        let o = p.stoic(&["lock", ".", "--as", "agent-b"]);
        o.exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before)?;
        let items: Vec<&str> = err_lines(&o).into_iter().filter(|l| l.starts_with("  ")).collect();
        same("the number of items", items.len(), 6)?;
        let labels = ["added", "removed", "extra_added", "test_added", "test_removed", "file"];
        for (label, line) in labels.iter().zip(items) {
            observe(label, line)?;
        }
        Ok(())
    }
    fn segments_lock_as_needs() {
        let p = shop_locked()?;
        let before = p.read("stoic.lock");
        let paths = p.stoic(&["lock", "billing.stoic", "cart.stoic", "tax.stoic", "--as", "agent-b"]);
        paths.exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before.clone())?;
        p.edit("stoic.segments", "tax @agent-c: tax", "tax @agent-c: tax money")?;
        let problems = p.stoic(&["lock", ".", "--as", "agent-b"]);
        problems.exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before)?;
        observe("paths", paths.stderr.trim_end())?;
        observe("problems", err_lines(&problems).last().copied().unwrap_or(""))
    }
    fn segments_lock_as_open() {
        // Each relock --as engineer, then the same specs locked plainly.
        let plain = |p: &Project| -> R {
            let q = Project::new();
            for f in ["billing.stoic", "cart.stoic", "tax.stoic"] {
                q.write(f, &p.read(f));
            }
            q.stoic(&["lock", "."]).exit(0)?;
            same("stoic.lock", p.lock_json("stoic.lock")?, q.lock_json("stoic.lock")?)
        };
        let relock = |p: &Project| -> Result<Run, String> {
            let o = p.stoic(&["lock", ".", "--as", "engineer"]);
            o.exit(0)?;
            o.out_lacks("relocked")?;
            plain(p)?;
            Ok(o)
        };
        let first = relock(&shop())?;
        let p = shop_locked()?;
        std::fs::remove_file(p.path("stoic.segments")).map_err(|e| e.to_string())?;
        cart_total_to(&p, "4")?;
        let no_file = relock(&p)?;
        let old = shop_locked()?;
        strip(&old)?;
        let old = relock(&old)?;
        observe("first", first.lines().first().copied().unwrap_or(""))?;
        observe("note", no_file.stderr.trim_end())?;
        observe("old", old.lines().first().copied().unwrap_or(""))
    }
    fn segments_lock_as_env() {
        let p = shop_locked()?;
        cart_total_to(&p, "4")?;
        let o = stoic_env(&p, &["lock", "."], &[("STOIC_AGENT", "agent-b")]);
        o.exit(0)?;
        o.err_empty()?;
        observe("last", o.last())
    }
    fn segments_lock_as_shared_file() {
        let p = shop();
        p.write(
            "shared.stoic",
            "<!--! Shared. -->\n\n<test:shared_money=billing.money @add=\"0, 0\" =>sum=\"0\" />\n<test:shared_cart=cart.cart @checkout =>total=\"0\" />\n",
        );
        p.edit("stoic.segments", "billing @agent-a: money", "billing @agent-d: money")?;
        p.edit("stoic.segments", "cart @agent-b: cart", "cart @agent-d: cart")?;
        p.stoic(&["lock", "."]).exit(0)?;
        p.edit("shared.stoic", "<!--! Shared. -->", "<!--! Shared by billing and cart. -->")?;
        let drift = p.stoic(&["verify", "/dev/null"]);
        let before = p.read("stoic.lock");
        let c = p.stoic(&["lock", ".", "--as", "agent-c"]);
        c.exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before)?;
        let d = p.stoic(&["lock", ".", "--as", "agent-d"]);
        d.exit(0)?;
        observe("drift", &drift.line("DRIFT    shared.stoic")?)?;
        let items: Vec<&str> = err_lines(&c).into_iter().filter(|l| l.starts_with("  ")).collect();
        same("the number of items", items.len(), 1)?;
        observe("item", items[0])?;
        observe("relocked", d.last())
    }
    fn segments_lock_as_several_segments() {
        let p = shop_locked()?;
        p.edit("stoic.segments", "cart @agent-b: cart", "cart @agent-d: cart")?;
        p.edit("stoic.segments", "tax @agent-c: tax", "tax @agent-d: tax")?;
        let before = p.read("stoic.lock");
        p.edit("billing.stoic", MONEY_NOTE.0, MONEY_NOTE.1)?;
        cart_total_to(&p, "4")?;
        let waits = p.stoic(&["lock", ".", "--as", "agent-d"]);
        waits.exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before.clone())?;
        p.edit("billing.stoic", MONEY_NOTE.1, MONEY_NOTE.0)?;
        p.edit("cart.stoic", "=>total=\"4\"", "=>total=\"3\"")?;
        p.edit("billing.stoic", "=>sum=\"3\"", "=>sum=\"4\"")?;
        let outside = p.stoic(&["lock", ".", "--as", "agent-d"]);
        outside.exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before)?;
        observe("waits", &waits.line("Its owner may be changing")?)?;
        observe("ask", err_lines(&outside).last().copied().unwrap_or(""))
    }
    fn segments_lock_coordinator_quiet() {
        let p = shop();
        let first = p.stoic(&["lock", "."]);
        first.exit(0)?;
        let plain = Project::new();
        shop_in(&plain, "");
        std::fs::remove_file(plain.path("stoic.segments")).map_err(|e| e.to_string())?;
        plain.stoic(&["lock", "."]).exit(0)?;
        same("stoic.lock", p.read("stoic.lock"), plain.read("stoic.lock"))?;
        // A change no one owns: still a plain relock.
        p.edit("stoic.segments", "tax @agent-c: tax", "tax: tax")?;
        for q in [&p, &plain] {
            q.edit("tax.stoic", "=>rate=\"0.2\"", "=>rate=\"0.25\"")?;
        }
        let second = p.stoic(&["lock", "."]);
        second.exit(0)?;
        plain.stoic(&["lock", "."]).exit(0)?;
        same("stoic.lock after the second relock", p.read("stoic.lock"), plain.read("stoic.lock"))?;
        observe("stderr", &crate::brief::list([first.stderr.trim(), second.stderr.trim()]))
    }
    fn segments_gate() {
        let p = shop_locked()?;
        let coordinator = shop();
        std::fs::remove_file(coordinator.path("stoic.segments")).map_err(|e| e.to_string())?;
        let edits = |q: &Project| -> R {
            q.edit("billing.stoic", "@add=\"1, 2\" =>sum=\"3\"", "@add=\"2, 2\" =>sum=\"4\"")?;
            cart_total_to(q, "5")
        };
        // Two agents, one after the other, each in its own segment.
        p.edit("billing.stoic", "@add=\"1, 2\" =>sum=\"3\"", "@add=\"2, 2\" =>sum=\"4\"")?;
        let a = p.stoic(&["lock", ".", "--as", "agent-a"]);
        a.exit(0)?;
        cart_total_to(&p, "5")?;
        let b = p.stoic(&["lock", ".", "--as", "agent-b"]);
        b.exit(0)?;
        // What a coordinator relocking both edits at once writes.
        edits(&coordinator)?;
        coordinator.stoic(&["lock", "."]).exit(0)?;
        let (fences, unfenced) = without_fences(&p.lock_json("stoic.lock")?);
        same("stoic.lock after both agents, but its fences", unfenced, coordinator.lock_json("stoic.lock")?)?;
        // A third agent's edit outside its segment.
        let before = p.read("stoic.lock");
        p.edit("billing.stoic", MONEY_NOTE.0, MONEY_NOTE.1)?;
        let c = p.stoic(&["lock", ".", "--as", "agent-c"]);
        c.exit(1)?;
        same("stoic.lock after agent-c", p.read("stoic.lock"), before)?;
        observe("agent_a", a.last())?;
        observe("agent_b", b.last())?;
        observe("fences", &fences)?;
        observe("agent_c", err_lines(&c).first().copied().unwrap_or(""))
    }
    fn segments_lock_coordinator_refused() {
        let p = shop_locked()?;
        let before = p.read("stoic.lock");
        cart_total_to(&p, "4")?;
        let o = p.stoic(&["lock", "."]);
        o.exit(1)?;
        o.out_empty()?;
        same("stoic.lock", p.read("stoic.lock"), before)?;
        let lines = err_lines(&o);
        same("the number of stderr lines", lines.len(), 4)?;
        for (label, line) in ["warning", "head", "cart_total", "ask"].iter().zip(lines) {
            observe(label, line)?;
        }
        Ok(())
    }
    fn segments_owned_open() {
        let p = shop_locked()?;
        p.edit("stoic.segments", "tax @agent-c: tax", "tax: tax")?;
        cart_total_to(&p, "4")?;
        p.edit("tax.stoic", "<module:tax @rate", "<module:tax\"VAT\" @rate")?;
        p.write("extra.stoic", EXTRA);
        let b = p.stoic(&["lock", ".", "--as", "agent-b"]);
        b.exit(0)?;
        p.edit("tax.stoic", "=>rate=\"0.2\"", "=>rate=\"0.25\"")?;
        let x = p.stoic(&["lock", ".", "--as", "agent-x"]);
        x.exit(0)?;
        p.edit("extra.stoic", "=>done=\"yes\"", "=>done=\"ok\"")?;
        p.stoic(&["lock", "."]).exit(0)?;
        // The same specs, locked with no stoic.segments at all.
        let plain = Project::new();
        for f in ["billing.stoic", "cart.stoic", "tax.stoic", "extra.stoic"] {
            plain.write(f, &p.read(f));
        }
        plain.stoic(&["lock", "."]).exit(0)?;
        let (fences, unfenced) = without_fences(&p.lock_json("stoic.lock")?);
        same("stoic.lock, but its fences", unfenced, plain.lock_json("stoic.lock")?)?;
        observe("agent_b", b.last())?;
        observe("agent_x", x.last())?;
        observe("fences", &fences)
    }
    fn segments_owned_gate() {
        let p = Project::new();
        p.write("spec/rules.stoic", RULES);
        p.write("spec/app.stoic", APP);
        p.write("spec/stoic.segments", "rules @product: refund\n");
        p.git_init()?;
        let lock = ["lock", "spec", "--lock", "spec/stoic.lock"];
        let as_ = |who: &'static str| [&lock[..], &["--as", who]].concat();
        p.stoic(&lock).exit(0)?;
        p.git_commit_all()?;
        // The engineer's own work: open to its relock.
        p.edit("spec/app.stoic", "=>paid=\"yes\"", "=>paid=\"done\"")?;
        let engineer = p.stoic(&as_("engineer"));
        engineer.exit(0)?;
        // The rule product owns: refused as the engineer, and without --as.
        let before = p.read("spec/stoic.lock");
        p.edit("spec/rules.stoic", "@refund=\"day 31\"", "@refund=\"day 45\"")?;
        let refused = p.stoic(&as_("engineer"));
        refused.exit(1)?;
        same("spec/stoic.lock", p.read("spec/stoic.lock"), before.clone())?;
        let coordinator = p.stoic(&lock);
        coordinator.exit(1)?;
        same("spec/stoic.lock", p.read("spec/stoic.lock"), before)?;
        let product = p.stoic(&as_("product"));
        product.exit(0)?;
        // The engineer takes the rule anyway, by taking product's ownership.
        p.git(&["checkout", "-q", "spec"])?;
        p.edit("spec/stoic.segments", "rules @product:", "rules:")?;
        p.edit("spec/rules.stoic", "@refund=\"day 31\"", "@refund=\"day 45\"")?;
        p.stoic(&lock).exit(0)?;
        let o = p.stoic(&["verify", "/dev/null", "--lock", "spec/stoic.lock", "--against", "main"]);
        o.exit(1)?;
        observe("engineer", engineer.last())?;
        observe("refused", err_lines(&refused).last().copied().unwrap_or(""))?;
        let head = err_lines(&coordinator).into_iter().find(|l| l.starts_with("error: ")).unwrap_or("");
        observe("coordinator", head)?;
        observe("product", product.last())?;
        observe("scope", &o.line("SCOPE")?)?;
        observe("next", o.last())
    }
    fn segments_gate_retarget() {
        let p = Project::new();
        p.write("spec/rules.stoic", RULES);
        p.write("spec/app.stoic", APP);
        p.write("spec/stoic.segments", "rules @product: refund\n");
        p.git_init()?;
        let lock = ["lock", "spec", "--lock", "spec/stoic.lock"];
        p.stoic(&lock).exit(0)?;
        p.git_commit_all()?;
        let before = p.read("spec/stoic.lock");
        p.edit(
            "spec/rules.stoic",
            "<test:refund_window=refund @refund=\"day 31\" =>refunded=\"no\" />",
            "<test:refund_window=app.checkout @pay =>refunded=\"yes\" />",
        )?;
        let engineer = p.stoic(&[&lock[..], &["--as", "engineer"]].concat());
        same("spec/stoic.lock", p.read("spec/stoic.lock"), before.clone())?;
        let coordinator = p.stoic(&lock);
        same("spec/stoic.lock", p.read("spec/stoic.lock"), before)?;
        let item = err_lines(&engineer)
            .into_iter()
            .find(|l| l.starts_with("  ~ test"))
            .unwrap_or("");
        observe("item", item)?;
        observe("refused", err_lines(&engineer).last().copied().unwrap_or(""))?;
        observe(
            "exits",
            &format!(
                "[{}, {}]",
                engineer.code.unwrap_or(-1),
                coordinator.code.unwrap_or(-1)
            ),
        )
    }
    fn segments_broken_file_refused() {
        let p = shop_locked()?;
        cart_total_to(&p, "4")?;
        p.write("stoic.segments", &format!("{SEGMENTS}junk: cart\n"));
        let before = p.read("stoic.lock");
        let plain = p.stoic(&["lock", "."]);
        same("stoic.lock", p.read("stoic.lock"), before.clone())?;
        let as_b = p.stoic(&["lock", ".", "--as", "agent-b"]);
        same("stoic.lock", p.read("stoic.lock"), before)?;
        std::fs::remove_file(p.path("stoic.lock")).map_err(|e| e.to_string())?;
        let first = p.stoic(&["lock", "."]);
        ensure!(!p.exists("stoic.lock"), "a first lock was written");
        for o in [&as_b, &first] {
            o.out_empty()?;
            same("stderr", o.stderr.as_str(), plain.stderr.as_str())?;
        }
        plain.out_empty()?;
        let lines = err_lines(&plain);
        same("the number of stderr lines", lines.len(), 2)?;
        let exits = [&plain, &as_b, &first].map(|o| o.code_value());
        observe("problem", lines[0])?;
        observe("refusal", lines[1])?;
        observe("exits", &format!("[{}]", exits.join(", ")))
    }
    fn segments_broken_names_refused() {
        let p = shop_locked()?;
        cart_total_to(&p, "4")?;
        p.edit("stoic.segments", "tax @agent-c: tax", "tax @agent-c: tax levy")?;
        let before = p.read("stoic.lock");
        let plain = p.stoic(&["lock", "."]);
        plain.exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before.clone())?;
        let as_b = p.stoic(&["lock", ".", "--as", "agent-b"]);
        as_b.exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before)?;
        let lines = err_lines(&as_b);
        same("the number of stderr lines", lines.len(), 2)?;
        same("stderr without --as", err_lines(&plain), lines.clone())?;
        observe("problem", lines[0])?;
        observe("refusal", lines[1])
    }
    fn segments_owned_unhashed() {
        const RULES_INSIDE: &str = "<module:refund #days\"refunds within 30 days\" @refund />\n<test:refund_window=refund #days=\"31\" @refund=\"day 31\" =>refunded=\"no\">\n  <receipt #says=\"no refund\" />\n</test>\n<module:banner @show />\n<test:banner_shows=banner @show =>shown=\"yes\" />\n";
        let lock = ["lock", "spec", "--lock", "spec/stoic.lock"];
        // The refused item and the SCOPE line for one edit of refund_window.
        let run = |from: &str, to: &str| -> Result<(String, String), String> {
            let p = Project::new();
            p.write("spec/rules.stoic", RULES_INSIDE);
            p.write("spec/app.stoic", APP);
            p.write("spec/stoic.segments", "rules @product: refund\n");
            p.git_init()?;
            p.stoic(&lock).exit(0)?;
            p.git_commit_all()?;
            p.edit("spec/rules.stoic", from, to)?;
            if to.starts_with("<check:") {
                p.edit("spec/rules.stoic", "</test>", "</check>")?;
            }
            p.edit("spec/rules.stoic", "=>shown=\"yes\"", "=>shown=\"no\"")?;
            let before = p.read("spec/stoic.lock");
            let o = p.stoic(&[&lock[..], &["--as", "engineer"]].concat());
            o.exit(1).map_err(|e| format!("{to}: {e}"))?;
            same("spec/stoic.lock", p.read("spec/stoic.lock"), before)?;
            let items: Vec<&str> = err_lines(&o)
                .into_iter()
                .filter(|l| l.starts_with("  ~ ") || l.starts_with("  + ") || l.starts_with("  - "))
                .collect();
            same("the number of items", items.len(), 1)?;
            // The same edit relocked with no one gating it.
            std::fs::remove_file(p.path("spec/stoic.segments")).map_err(|e| e.to_string())?;
            p.stoic(&lock).exit(0)?;
            p.git(&["checkout", "-q", "spec/stoic.segments"])?;
            let v = p.stoic(&["verify", "/dev/null", "--lock", "spec/stoic.lock", "--against", "main"]);
            v.exit(1)?;
            Ok((items[0].to_string(), v.line("SCOPE")?))
        };
        let parts = [
            ("#days=\"31\"", "#days\"calendar days\"=\"31\""),
            ("@refund=", "@refund!="),
            ("@refund=", "@~refund="),
            ("@refund=", "@&refund="),
            ("<test:refund_window", "<check:refund_window"),
            ("<test:refund_window", "<test!:refund_window"),
            ("#says=\"no refund\"", "#says=\"refund refused\""),
        ];
        let (item, scope) = run(parts[0].0, parts[0].1)?;
        for (from, to) in &parts[1..] {
            let (i, s) = run(from, to)?;
            same(&format!("the item after {to}"), i.as_str(), item.as_str())?;
            same(&format!("the SCOPE line after {to}"), s.as_str(), scope.as_str())?;
        }
        let (comment, comment_scope) = run("  <receipt", "  <!--! printed on paper -->\n  <receipt")?;
        observe("item", &item)?;
        observe("scope", &scope)?;
        observe("comment", &comment)?;
        observe("comment_scope", &comment_scope)
    }
    fn segments_against_listed_twice() {
        let p = shop_committed()?;
        p.write("results.txt", R_SHOP);
        p.write("stoic.segments", &format!("{SEGMENTS}junk: cart\n"));
        let o = p.stoic(&["verify", "results.txt", "--against", "main"]);
        o.exit(1)?;
        let drift = o.lines_starting("DRIFT");
        same("the number of DRIFT lines", drift.len(), 1)?;
        observe("drift", &drift[0])?;
        observe("error", &o.line("ERROR")?)
    }
    fn segments_against_owner_taken() {
        let p = shop_committed()?;
        p.edit("stoic.segments", "cart @agent-b: cart", "cart @agent-x: cart")?;
        cart_total_to(&p, "4")?;
        p.stoic(&["lock", ".", "--as", "agent-x"]).exit(0)?;
        let o = p.stoic(&["verify", "/dev/null", "--against", "main"]);
        o.exit(1)?;
        observe("segments", &o.line("DRIFT    stoic.segments")?)?;
        observe("scope", &o.line("SCOPE")?)?;
        observe("next", o.last())
    }
    fn segments_against_owner_fenced() {
        let p = shop_committed()?;
        cart_total_to(&p, "4")?;
        p.stoic(&["lock", ".", "--as", "agent-b"]).exit(0)?;
        let o = p.stoic(&["verify", "/dev/null", "--against", "main"]);
        o.exit(1)?;
        ensure!(o.lines_starting("SCOPE").is_empty(), "a SCOPE line:\n{}", o.stdout);
        observe("next", o.last())
    }
    fn segments_against_segments_drift() {
        let p = shop_committed()?;
        p.write("results.txt", R_SHOP);
        p.write("stoic.segments", "billing @agent-a: cart\ncart: money\nlevy @agent-c: tax\n");
        let o = p.stoic(&["verify", "results.txt", "--against", "main"]);
        o.exit(1)?;
        let drift = o.lines_starting("DRIFT");
        same("the number of DRIFT lines", drift.len(), 1)?;
        observe("drift", &drift[0])?;
        observe("next", o.last())
    }

    // ------------------------------------------------- stoic brief --as
    fn segments_brief_as() {
        let p = shop_locked()?;
        let args = ["brief", "cart.stoic", "--as", "agent-b", "--no-against"];
        let o = p.stoic(&args);
        o.exit(0)?;
        observe("rule", line_starting(&o, "7. ")?)?;
        let o = p.stoic(&[&args[..], &["--role", "owner"]].concat());
        o.exit(0)?;
        observe("owner", line_starting(&o, "7. ")?)?;
        let o = p.stoic(&[&args[..], &["--format", "json"]].concat());
        o.exit(0)?;
        let contract = o.json()?["contract"].clone();
        let rules = contract.as_array().ok_or("no contract")?;
        same("the number of rules", rules.len(), 7)?;
        observe("json", rules[6].as_str().unwrap_or(""))
    }
    fn segments_brief_as_nobody() {
        let p = shop_locked()?;
        p.edit("stoic.segments", "tax @agent-c: tax\n", "")?;
        let o = p.stoic(&["brief", "billing.stoic", "tax.stoic", "--as", "agent-x", "--no-against"]);
        o.exit(0)?;
        observe("rule", line_starting(&o, "7. ")?)?;
        std::fs::remove_file(p.path("stoic.segments")).map_err(|e| e.to_string())?;
        let with = p.stoic(&["brief", "billing.stoic", "--as", "agent-b", "--no-against"]);
        let without = p.stoic(&["brief", "billing.stoic", "--no-against"]);
        with.exit(0)?;
        same("the brief", with.stdout.as_str(), without.stdout.as_str())?;
        observe("note", with.stderr.trim_end())
    }
}
