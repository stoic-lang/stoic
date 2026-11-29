//! The tests `spec/claims.stoic` defines: `stoic claim` and `stoic release`
//! on the stoic-claims branch, fences in the lock, holders in place of
//! owners, and STALE and SCOPE in `stoic verify --against`.

use crate::support::{self, Project, R, Run, observe, same};

const BILLING: &str = "<module:money #cents\"whole cents\" @add />\n<test:money_adds=money @add=\"1, 2\" =>sum=\"3\" />\n";
const CART: &str =
    "<module:cart->billing.money @checkout />\n<test:cart_total=cart @checkout =>total=\"3\" />\n";
const TAX: &str = "<module:tax @rate />\n<test:tax_rate=tax @rate =>rate=\"0.2\" />\n";
const SEGMENTS: &str = "billing: money\ncart @agent-b: cart\ntax: tax\n";
/// "R2".
const R2: &str = "pass money_adds sum = 4\npass cart_total total = 3\npass tax_rate rate = 0.2\n";

/// The shop's files, in `p`'s subfolder `dir` ("" for its folder).
fn shop_files(p: &Project, dir: &str) {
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

/// "the claims shop".
fn claims_shop() -> Result<Project, String> {
    let p = Project::new();
    shop_files(&p, "");
    p.git_init()?;
    p.stoic(&["lock", "."]).exit(0)?;
    p.git_commit_all()?;
    Ok(p)
}

/// git ARGS in `p`'s subfolder `sub`, isolated as [`Project::git`] is.
fn git_in(p: &Project, sub: &str, args: &[&str]) -> Result<String, String> {
    let o = support::command("git")
        .current_dir(p.path(sub))
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=stoic self-spec",
            "-c",
            "user.email=self-spec@stoic.invalid",
        ])
        .args(args)
        .output()
        .map_err(|e| format!("can't run git: {e}"))?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    } else {
        Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        ))
    }
}

/// `stoic ARGS`, which must exit 0.
fn ok(p: &Project, args: &[&str]) -> Result<Run, String> {
    let o = p.stoic(args);
    o.exit(0).map_err(|e| format!("stoic {args:?}: {e}"))?;
    Ok(o)
}

/// Whether `s` at `i` starts a time written `YYYY-MM-DDTHH:MM:SSZ`.
fn time_at(s: &[u8], i: usize) -> bool {
    let pattern = b"dddd-dd-ddTdd:dd:ddZ";
    s.len() >= i + pattern.len()
        && pattern.iter().zip(&s[i..]).all(|(p, c)| match p {
            b'd' => c.is_ascii_digit(),
            p => p == c,
        })
}

/// `s` with each time in it written TIME.
fn timeless(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (String::new(), 0);
    while i < b.len() {
        if time_at(b, i) {
            out.push_str("TIME");
            i += 20;
        } else {
            let c = s[i..].chars().next().expect("a char");
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

/// A time `YYYY-MM-DDTHH:MM:SSZ` in seconds since the epoch.
fn seconds(t: &str) -> Result<i64, String> {
    let n = |a: usize, b: usize| {
        t.get(a..b)
            .and_then(|x| x.parse::<i64>().ok())
            .ok_or(format!("not a time: {t}"))
    };
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Ok(days * 86_400 + n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?)
}

/// The claim on `segment` in the branch's tip, parsed.
fn claim_of(p: &Project, segment: &str) -> Result<serde_json::Value, String> {
    let text = p.git_out(&["show", &format!("stoic-claims:claims/{segment}.json")])?;
    serde_json::from_str(&text).map_err(|e| format!("claims/{segment}.json isn't JSON: {e}"))
}

/// A claim as the tests compare it: its times written TIME.
fn claim_value(c: &serde_json::Value) -> String {
    timeless(&c.to_string())
}

/// How long the claim on `segment` runs, in seconds.
fn ttl(p: &Project, segment: &str) -> Result<String, String> {
    let c = claim_of(p, segment)?;
    let at = |k: &str| seconds(c[k].as_str().unwrap_or(""));
    Ok((at("expires")? - at("claimed")?).to_string())
}

/// The branch's seq.
fn seq(p: &Project) -> Result<String, String> {
    p.git_out(&["show", "stoic-claims:seq"])
}

/// How many commits the branch has.
fn commits(p: &Project) -> Result<String, String> {
    p.git_out(&["rev-list", "--count", "stoic-claims"])
}

/// stderr's lines, with times written TIME.
fn err_lines(o: &Run) -> Vec<String> {
    o.stderr.lines().map(timeless).collect()
}

/// `claim.ttl` with `ttl`: the exit status of claiming with it.
fn claim_ttl(ttl: &str) -> R {
    let p = claims_shop()?;
    let o = p.stoic(&["claim", "billing", "--as", "agent-a", "--ttl", ttl]);
    observe("", &o.code_value())
}

/// money_adds's input and value changed to `add` and `sum`.
fn money_adds_to(p: &Project, dir: &str, add: &str, sum: &str) -> R {
    let file = if dir.is_empty() {
        "billing.stoic".to_string()
    } else {
        format!("{dir}/billing.stoic")
    };
    p.edit(
        &file,
        "@add=\"1, 2\" =>sum=\"3\"",
        &format!("@add=\"{add}\" =>sum=\"{sum}\""),
    )
}

/// The lock's fences, as the tests compare them, or `no fences`.
fn fences(p: &Project, lock: &str) -> Result<String, String> {
    let l = p.lock_json(lock)?;
    Ok(match l.get("fences") {
        Some(f) => f.to_string(),
        None => "no fences".to_string(),
    })
}

/// The STALE and SCOPE lines of a verify.
fn fence_lines(o: &Run) -> Vec<String> {
    o.lines()
        .into_iter()
        .filter(|l| l.starts_with("STALE") || l.starts_with("SCOPE"))
        .map(str::to_string)
        .collect()
}

spec_tests! {
    // ------------------------------------------------- the claims branch
    fn claim_ttl_accepts_2h() {
        claim_ttl("2h")
    }
    fn claim_ttl_accepts_30m() {
        claim_ttl("30m")
    }
    fn claim_ttl_accepts_90s() {
        claim_ttl("90s")
    }
    fn claim_ttl_accepts_1d() {
        claim_ttl("1d")
    }
    fn claim_ttl_accepts_0s() {
        claim_ttl("0s")
    }
    fn claim_ttl_accepts_36500d() {
        claim_ttl("36500d")
    }
    fn claim_ttl_rejects_36501d() {
        claim_ttl("36501d")
    }
    fn claim_ttl_rejects_3000000d() {
        claim_ttl("3000000d")
    }
    fn claim_ttl_rejects_213503982334601d() {
        claim_ttl("213503982334601d")
    }
    fn claim_ttl_rejects_2() {
        claim_ttl("2")
    }
    fn claim_ttl_rejects_h() {
        claim_ttl("h")
    }
    fn claim_ttl_rejects_minus_1h() {
        claim_ttl("-1h")
    }
    fn claim_ttl_rejects_2w() {
        claim_ttl("2w")
    }
    fn claim_ttl_rejects_1_5h() {
        claim_ttl("1.5h")
    }
    fn claims_claim() {
        let p = claims_shop()?;
        let o = ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        o.err_empty()?;
        same("commits", commits(&p)?.as_str(), "1")?;
        observe("stdout", &timeless(o.stdout.trim_end()))?;
        observe("claim", &claim_value(&claim_of(&p, "billing")?))?;
        observe("ttl_seconds", &ttl(&p, "billing")?)?;
        observe("seq", &seq(&p)?)
    }
    fn claims_claim_several() {
        let p = claims_shop()?;
        let o = ok(&p, &["claim", "billing", "tax", "--as", "agent-a", "--ttl", "30m"])?;
        same("tax's token", claim_of(&p, "tax")?["token"].as_u64(), Some(1))?;
        observe("stdout", &timeless(&o.lines().join(" | ")))?;
        observe("commits", &commits(&p)?)?;
        observe("ttl_seconds", &ttl(&p, "tax")?)
    }
    fn claims_renew() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a", "--ttl", "1h"])?;
        let o = ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        observe("stdout", &timeless(o.stdout.trim_end()))?;
        observe("ttl_seconds", &ttl(&p, "billing")?)?;
        observe("seq", &seq(&p)?)?;
        observe("commits", &commits(&p)?)
    }
    fn claims_refused() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        let tip = p.git_out(&["rev-parse", "stoic-claims"])?;
        let o = p.stoic(&["claim", "billing", "tax", "--as", "agent-b"]);
        o.exit(1)?;
        o.out_empty()?;
        same("the branch", p.git_out(&["rev-parse", "stoic-claims"])?, tip)?;
        let lines = err_lines(&o);
        same("the number of stderr lines", lines.len(), 3)?;
        for (label, line) in ["head", "next", "end"].iter().zip(&lines) {
            observe(label, line)?;
        }
        Ok(())
    }
    fn claims_take_over() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a", "--ttl", "0s"])?;
        let o = p.stoic(&["claim", "billing", "--as", "agent-b"]);
        o.exit(1)?;
        observe("refused", err_lines(&o).first().map_or("", String::as_str))?;
        let o = ok(&p, &["claim", "billing", "--as", "agent-b", "--take-over"])?;
        observe("took", &timeless(o.stdout.trim_end()))?;
        observe("seq", &seq(&p)?)
    }
    fn claims_take_over_too_soon() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        let tip = p.git_out(&["rev-parse", "stoic-claims"])?;
        let o = p.stoic(&["claim", "billing", "--as", "agent-b", "--take-over"]);
        o.exit(1)?;
        same("the branch", p.git_out(&["rev-parse", "stoic-claims"])?, tip)?;
        let lines = err_lines(&o);
        same("the number of stderr lines", lines.len(), 3)?;
        for (label, line) in ["head", "next", "end"].iter().zip(&lines) {
            observe(label, line)?;
        }
        Ok(())
    }
    fn claims_needs() {
        let p = claims_shop()?;
        let first = |o: &Run, code: i32| -> Result<String, String> {
            o.exit(code)?;
            Ok(o.stderr.lines().next().unwrap_or("").to_string())
        };
        observe("unknown", &first(&p.stoic(&["claim", "nope", "--as", "agent-a"]), 1)?)?;
        observe("owned", &first(&p.stoic(&["claim", "cart", "--as", "agent-a"]), 1)?)?;
        let outside = Project::new();
        shop_files(&outside, "");
        outside.stoic(&["lock", "."]).exit(0)?;
        observe("no_git", &first(&outside.stoic(&["claim", "billing", "--as", "agent-a"]), 1)?)?;
        observe("no_segment", &first(&p.stoic(&["claim", "--as", "agent-a"]), 2)?)?;
        observe("no_name", &first(&p.stoic(&["claim", "billing"]), 2)?)?;
        std::fs::remove_file(p.path("stoic.segments")).map_err(|e| e.to_string())?;
        observe("no_file", &first(&p.stoic(&["claim", "billing", "--as", "agent-a"]), 1)?)?;
        ensure!(
            p.git_out(&["rev-parse", "--verify", "--quiet", "stoic-claims"]).is_err(),
            "something was claimed"
        );
        Ok(())
    }
    fn claims_one_winner() {
        let p = claims_shop()?;
        let children: Vec<_> = (1..=6)
            .map(|i| {
                support::command(support::bin())
                    .current_dir(&p.dir)
                    .args(["claim", "billing", "--as", &format!("agent-{i}")])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .expect("run stoic")
            })
            .collect();
        let runs: Vec<Run> = children
            .into_iter()
            .map(|c| Run::from(c.wait_with_output().expect("wait for stoic")))
            .collect();
        let winners: Vec<usize> = runs
            .iter()
            .enumerate()
            .filter(|(_, r)| r.code == Some(0))
            .map(|(i, _)| i + 1)
            .collect();
        for r in &runs {
            ensure!(matches!(r.code, Some(0 | 1)), "a claim exited {:?}: {}", r.code, r.stderr);
        }
        if let [w] = winners.as_slice() {
            let c = claim_of(&p, "billing")?;
            same("the holder", c["holder"].as_str(), Some(format!("agent-{w}").as_str()))?;
            same("the token", c["token"].as_u64(), Some(1))?;
        }
        observe("winners", &winners.len().to_string())?;
        observe("seq", &seq(&p)?)
    }
    fn claims_from_origin() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        let tip = p.git_out(&["rev-parse", "stoic-claims"])?;
        p.git(&["update-ref", "refs/remotes/origin/stoic-claims", &tip])?;
        p.git(&["update-ref", "-d", "refs/heads/stoic-claims"])?;
        let o = ok(&p, &["segments"])?;
        observe("billing", &timeless(o.lines().first().copied().unwrap_or("")))?;
        let o = ok(&p, &["claim", "tax", "--as", "agent-c"])?;
        same("billing's claim", claim_of(&p, "billing")?["holder"].as_str(), Some("agent-a"))?;
        observe("tax", &timeless(o.stdout.trim_end()))?;
        observe("commits", &commits(&p)?)
    }
    fn claims_release() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        let o = p.stoic(&["release", "billing", "--as", "agent-b"]);
        o.exit(1)?;
        observe("not_yours", o.stderr.trim_end())?;
        let o = ok(&p, &["release", "billing", "--as", "agent-a"])?;
        observe("released", o.stdout.trim_end())?;
        ensure!(claim_of(&p, "billing").is_err(), "claims/billing.json is still there");
        same("seq", seq(&p)?.as_str(), "1")?;
        let o = p.stoic(&["release", "billing", "--as", "agent-a"]);
        o.exit(1)?;
        observe("again", o.stderr.trim_end())?;
        let o = ok(&p, &["claim", "billing", "--as", "agent-b"])?;
        observe("next_claim", &timeless(o.stdout.trim_end()))
    }
    fn claims_lock_in_subfolder() {
        let p = Project::new();
        shop_files(&p, "spec");
        p.git_init()?;
        let lock = ["--lock", "spec/stoic.lock"];
        ok(&p, &["lock", "spec", lock[0], lock[1]])?;
        p.git_commit_all()?;
        ok(&p, &["claim", "billing", "--as", "agent-a", lock[0], lock[1]])?;
        let refused = p.stoic(&["claim", "billing", "--as", "agent-b", lock[0], lock[1]]);
        let released = p.stoic(&["release", "billing", "--as", "agent-a", lock[0], lock[1]]);
        let code = |r: &Run| r.code.map_or("none".to_string(), |c| c.to_string());
        observe("exits", &format!("[{}, {}]", code(&refused), code(&released)))?;
        observe("released", released.stdout.trim_end())
    }
    fn claims_take_over_names_lock() {
        let p = Project::new();
        shop_files(&p, "spec");
        p.git_init()?;
        let lock = ["--lock", "spec/stoic.lock"];
        ok(&p, &["lock", "spec", lock[0], lock[1]])?;
        p.git_commit_all()?;
        ok(&p, &["claim", "billing", "--as", "agent-a", "--ttl", "0s", lock[0], lock[1]])?;
        let o = p.stoic(&["claim", "billing", "--as", "agent-b", lock[0], lock[1]]);
        o.exit(1)?;
        observe("refused", &timeless(err_lines(&o).first().map_or("", String::as_str)))
    }

    // ------------------------------------------------- fences
    fn claims_lock_fences() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "tax", "--as", "agent-a"])?;
        money_adds_to(&p, "", "2, 2", "4")?;
        let o = ok(&p, &["lock", ".", "--as", "agent-a"])?;
        observe("last", o.last())?;
        observe("fences", &fences(&p, "stoic.lock")?)
    }
    fn claims_lock_coordinator_fences() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        money_adds_to(&p, "", "2, 2", "4")?;
        ok(&p, &["lock", ".", "--as", "agent-a"])?;
        ok(&p, &["lock", "."])?;
        observe("unchanged", &fences(&p, "stoic.lock")?)?;
        p.edit("tax.stoic", "<module:tax @rate", "<module:tax\"VAT\" @rate")?;
        ok(&p, &["lock", "."])?;
        observe("tax_changed", &fences(&p, "stoic.lock")?)?;
        p.edit("billing.stoic", "@add=\"2, 2\"", "@add=\"1, 3\"")?;
        // agent-a holds billing: a relock without --as may not change it.
        let before = p.read("stoic.lock");
        p.stoic(&["lock", "."]).exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before)?;
        ok(&p, &["release", "billing", "--as", "agent-a"])?;
        ok(&p, &["lock", "."])?;
        observe("billing_changed", &fences(&p, "stoic.lock")?)
    }

    // ------------------------------------------------- holders
    fn claims_held_refusal() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        ok(&p, &["claim", "tax", "--as", "agent-c"])?;
        let before = p.read("stoic.lock");
        p.edit("billing.stoic", "whole cents\"", "whole cents, never negative\"")?;
        let o = p.stoic(&["lock", ".", "--as", "agent-c"]);
        o.exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before)?;
        let items: Vec<&str> = o.stderr.lines().filter(|l| l.starts_with("  ")).collect();
        same("the number of items", items.len(), 4)?;
        observe("money", items[0])?;
        observe("money_adds", items[2])
    }
    fn claims_held_by_nobody() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a", "--ttl", "0s"])?;
        ok(&p, &["claim", "billing", "--as", "agent-c", "--take-over"])?;
        let before = p.read("stoic.lock");
        p.edit("billing.stoic", "=>sum=\"3\"", "=>sum=\"4\"")?;
        let o = p.stoic(&["lock", ".", "--as", "agent-a"]);
        o.exit(1)?;
        same("stoic.lock", p.read("stoic.lock"), before)?;
        observe("ask", o.stderr.lines().last().unwrap_or(""))
    }
    fn claims_attribution() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        p.write(
            "results.txt",
            "fail money_adds: boom\npass cart_total total = 3\npass tax_rate rate = 0.2\n",
        );
        let o = p.stoic(&["verify", "results.txt", "--as", "agent-a"]);
        o.exit(1)?;
        observe("failed", &o.line("FAILED")?)?;
        observe("verdict", o.verdict())
    }
    fn claims_listing() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        ok(&p, &["claim", "tax", "--as", "agent-c", "--ttl", "0s"])?;
        let o = ok(&p, &["segments"])?;
        observe("stdout", &timeless(&o.lines().join(" | ")))
    }
    fn claims_brief() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        let rule = |o: &Run| o.line("7. ");
        let o = ok(&p, &["brief", "billing.stoic", "--as", "agent-a", "--no-against"])?;
        observe("holder", &rule(&o)?)?;
        let o = ok(&p, &["brief", "cart.stoic", "--as", "agent-b", "--no-against"])?;
        observe("other", &rule(&o)?)
    }

    // ------------------------------------------------- fencing
    fn claims_gate() {
        let p = claims_shop()?;
        p.git(&["worktree", "add", "-q", "-b", "a", "a"])?;
        p.git(&["worktree", "add", "-q", "-b", "b", "b"])?;
        // agent-a claims billing, relocks and commits.
        let a = |args: &[&str]| p.stoic_in("a", args);
        let b = |args: &[&str]| p.stoic_in("b", args);
        a(&["claim", "billing", "--as", "agent-a", "--ttl", "0s"]).exit(0)?;
        money_adds_to(&p, "a", "2, 2", "4")?;
        a(&["lock", ".", "--as", "agent-a"]).exit(0)?;
        git_in(&p, "a", &["commit", "-qam", "agent-a"])?;
        // agent-b takes billing over once agent-a's claim expired.
        b(&["claim", "billing", "--as", "agent-b", "--take-over"]).exit(0)?;
        money_adds_to(&p, "b", "1, 3", "4")?;
        b(&["lock", ".", "--as", "agent-b"]).exit(0)?;
        git_in(&p, "b", &["commit", "-qam", "agent-b"])?;
        // agent-a's later relock.
        let before = p.read("a/stoic.lock");
        p.edit("a/billing.stoic", "=>sum=\"4\"", "=>sum=\"5\"")?;
        let relock = a(&["lock", ".", "--as", "agent-a"]);
        relock.exit(1)?;
        same("a's stoic.lock", p.read("a/stoic.lock"), before)?;
        git_in(&p, "a", &["checkout", "-q", "billing.stoic"])?;
        p.write("a/results.txt", R2);
        p.write("b/results.txt", R2);
        let stale = a(&["verify", "results.txt", "--against", "main"]);
        stale.exit(1)?;
        let merged = a(&["verify", "results.txt", "--against", "b"]);
        merged.exit(1)?;
        let fenced = b(&["verify", "results.txt", "--against", "main"]);
        fenced.exit(1)?;
        // An edit outside every fence: a relock without --as.
        p.edit("b/tax.stoic", "<module:tax @rate", "<module:tax\"VAT\" @rate")?;
        b(&["lock", "."]).exit(0)?;
        git_in(&p, "b", &["commit", "-qam", "tax"])?;
        let scope = b(&["verify", "results.txt", "--against", "main"]);
        scope.exit(1)?;
        observe("relock_a", relock.stderr.lines().last().unwrap_or(""))?;
        let one = |o: &Run| -> Result<String, String> {
            let lines = fence_lines(o);
            ensure!(lines.len() == 1, "not one STALE or SCOPE line:\n{}", o.stdout);
            Ok(lines[0].clone())
        };
        observe("stale", &one(&stale)?)?;
        observe("next_stale", stale.lines().last().copied().unwrap_or(""))?;
        observe("stale_merge", &one(&merged)?)?;
        observe("fenced", &fence_lines(&fenced).len().to_string())?;
        observe("scope", &one(&scope)?)?;
        observe("verdict_a", stale.verdict())
    }
    fn claims_released_stale() {
        let p = claims_shop()?;
        p.git(&["update-ref", "refs/remotes/origin/main", "HEAD"])?;
        ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        money_adds_to(&p, "", "2, 2", "4")?;
        ok(&p, &["lock", ".", "--as", "agent-a"])?;
        ok(&p, &["release", "billing", "--as", "agent-a"])?;
        p.write("results.txt", R2);
        let o = p.stoic(&["verify", "results.txt", "--against", "origin/main"]);
        o.exit(1)?;
        observe("stale", &o.line("STALE")?)
    }
    fn claims_no_segment_scope() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        p.write(
            "extra.stoic",
            "<module:extra @go />\n<test:extra_goes=extra @go =>done=\"yes\" />\n",
        );
        ok(&p, &["lock", "."])?;
        let o = p.stoic(&["verify", "/dev/null", "--against", "main"]);
        o.exit(1)?;
        observe("scope", &o.line("SCOPE")?)
    }
    fn claims_branch_missing() {
        let p = claims_shop()?;
        ok(&p, &["claim", "billing", "--as", "agent-a"])?;
        money_adds_to(&p, "", "2, 2", "4")?;
        ok(&p, &["lock", ".", "--as", "agent-a"])?;
        p.git(&["update-ref", "-d", "refs/heads/stoic-claims"])?;
        p.write("results.txt", R2);
        let o = p.stoic(&["verify", "results.txt", "--against", "main"]);
        o.exit(1)?;
        ensure!(fence_lines(&o).is_empty(), "a STALE or SCOPE line:\n{}", o.stdout);
        observe("error", &o.line("ERROR")?)
    }
}
