//! The tests `spec/review.stoic` defines: `stoic review --as OWNER`, the
//! owner's side of the owner gate: what waits for the owner in its own
//! segments, and approving, rejecting or taking the observed values.

use crate::brief::list;
use crate::support::{self, Project, R, Run, observe, same};

const REGISTRY: &str = "<module:versions #name @list />\n<test:versions_counted=versions @list=\"left-pad\" =>count=\"2\" />\n";
const RULES: &str = "<module:yanking\"yanked versions stay listed\" @list />\n<test:yanked_listed=yanking @list=\"left-pad\" =>=\"[{ version: '1.0.0', yanked: true }]\" />\n";
const SEGMENTS: &str = "registry @engineer: versions\nrules @product: yanking\n";
const SHAPE: &str = "[{ version: '1.0.0', yanked: true }]";
const SHAPE_PLUS: &str = "[{ version: '1.0.0', yanked: true, deprecated: null }]";
/// "L".
const L: [&str; 2] = ["--lock", "spec/stoic.lock"];

/// "the registry".
fn registry() -> Result<Project, String> {
    let p = Project::new();
    p.write("spec/registry.stoic", REGISTRY);
    p.write("spec/rules.stoic", RULES);
    p.write("spec/stoic.segments", SEGMENTS);
    p.git_init()?;
    p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"])
        .exit(0)?;
    p.git_commit_all()?;
    Ok(p)
}

/// "O".
fn write_o(p: &Project) {
    p.write(
        "results.txt",
        &format!("pass versions_counted count = 2\npass yanked_listed = {SHAPE_PLUS}\n"),
    );
}

/// "the engineer's edit".
fn engineers_edit(p: &Project) -> R {
    p.edit("spec/rules.stoic", SHAPE, SHAPE_PLUS)
}

/// `stoic ARGS L`.
fn with_l<'a>(args: &[&'a str]) -> Vec<&'a str> {
    [args, &L[..]].concat()
}

/// `stoic lock spec L [--as WHO]`.
fn relock(p: &Project, who: Option<&str>) -> Run {
    let mut args = with_l(&["lock", "spec"]);
    if let Some(w) = who {
        args.extend(["--as", w]);
    }
    p.stoic(&args)
}

/// `stoic ARGS` with `env` set.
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

/// Each run's exit code, as a Stoic array.
fn exits<'a>(runs: impl IntoIterator<Item = &'a Run>) -> String {
    let codes: Vec<String> = runs.into_iter().map(Run::code_value).collect();
    format!("[{}]", codes.join(", "))
}

/// stdout is exactly `n` lines.
fn lines_are(o: &Run, n: usize) -> R {
    same("stdout's line count", o.lines().len(), n)
        .map_err(|e| format!("{e}\nstdout:\n{}", o.stdout))
}

/// What `git status --porcelain spec` says changed: nothing, or why not.
fn spec_untouched(p: &Project) -> R {
    let status = p.git_out(&["status", "--porcelain", "spec"])?;
    ensure!(status.is_empty(), "spec changed: {status}");
    Ok(())
}

/// The lines of `now` that aren't the same line of `then`, by number
/// (both have the same number of lines).
fn changed_lines(then: &str, now: &str) -> Result<Vec<String>, String> {
    let (a, b): (Vec<&str>, Vec<&str>) = (then.lines().collect(), now.lines().collect());
    same("the line count", a.len(), b.len())?;
    Ok(a.iter()
        .zip(&b)
        .filter(|(x, y)| x != y)
        .map(|(_, y)| y.to_string())
        .collect())
}

spec_tests! {
    // ------------------------------------------------------------ listing

    fn review_lists_wrong() {
        let p = registry()?;
        write_o(&p);
        let o = p.stoic(&with_l(&["review", "results.txt", "--as", "product"]));
        o.err_empty()?;
        lines_are(&o, 2)?;
        observe("wrong", &o.line("WRONG")?)?;
        observe("next", o.last())?;
        observe("exit", &o.code_value())
    }
    fn review_lists_changes() {
        let p = registry()?;
        engineers_edit(&p)?;
        p.edit("spec/rules.stoic", "yanked versions stay listed", "yanked versions are hidden")?;
        p.edit("spec/registry.stoic", "=>count=\"2\"", "=>count=\"3\"")?;
        let o = p.stoic(&with_l(&["review", "--as", "product"]));
        o.exit(1)?;
        o.err_empty()?;
        lines_are(&o, 4)?;
        let changes = o.lines_starting("CHANGE");
        ensure!(changes.len() == 2, "CHANGE lines: {changes:?}");
        observe("yanking", &changes[0])?;
        observe("test", &changes[1])?;
        observe("value", &o.line("VALUE")?)?;
        observe("next", o.last())
    }
    fn review_lists_disputes() {
        let p = registry()?;
        p.write(
            "results.txt",
            "dispute yanked_listed: the ticket adds deprecated to every entry\npass versions_counted count = 3\n",
        );
        let product = p.stoic(&with_l(&["review", "results.txt", "--as", "product"]));
        let engineer = p.stoic(&with_l(&["review", "results.txt", "--as", "engineer"]));
        for o in [&product, &engineer] {
            o.exit(1)?;
            lines_are(o, 2)?;
        }
        observe("dispute", &product.line("DISPUTE")?)?;
        observe("next", product.last())?;
        observe("engineer", &engineer.line("WRONG")?)
    }
    fn review_nothing_waits() {
        let p = registry()?;
        write_o(&p);
        let engineer = p.stoic(&with_l(&["review", "results.txt", "--as", "engineer"]));
        let product = p.stoic(&with_l(&["review", "--as", "product"]));
        let env = stoic_env(&p, &with_l(&["review"]), &[("STOIC_AGENT", "product")]);
        for o in [&engineer, &product, &env] {
            o.err_empty()?;
            lines_are(o, 1)?;
        }
        same("stdout with STOIC_AGENT", env.stdout.as_str(), product.stdout.as_str())?;
        observe("engineer", engineer.last())?;
        observe("product", product.last())?;
        observe("exits", &exits([&engineer, &product, &env]))
    }
    fn review_refuses_without_an_owner() {
        let p = registry()?;
        write_o(&p);
        let lock = p.read("spec/stoic.lock");
        let usage: Vec<Run> = [
            &["review", "spec/rules.stoic", "--as", "product"][..],
            &["review", "results.txt"],
            &["review", "results.txt", "--as", "product", "--approve", "--reject"],
            &["review", "--as", "product", "--accept-observed", "yanked_listed"],
            &["review", "results.txt", "--as", "product", "--accept-observed"],
        ]
        .iter()
        .map(|args| p.stoic(&with_l(args)))
        .collect();
        let nobody = p.stoic(&with_l(&["review", "results.txt", "--as", "nobody"]));
        std::fs::remove_file(p.path("spec/stoic.segments")).map_err(|e| e.to_string())?;
        let none = p.stoic(&with_l(&["review", "results.txt", "--as", "product"]));
        let first = |o: &Run| o.stderr.lines().next().unwrap_or("").to_string();
        for o in usage.iter().chain([&nobody, &none]) {
            o.out_empty()?;
        }
        for o in &usage {
            ensure!(o.stderr.contains("\nstoic review "), "no help after the error: {}", o.stderr);
        }
        same("spec/stoic.lock", p.read("spec/stoic.lock"), lock)?;
        observe("usage", &list(usage.iter().map(first)))?;
        observe("nobody", &first(&nobody))?;
        observe("none", &first(&none))?;
        observe("exits", &exits(usage.iter().chain([&nobody, &none])))
    }

    // ------------------------------------------------------------ approve

    fn review_approves() {
        let p = registry()?;
        engineers_edit(&p)?;
        let engineer = relock(&p, Some("engineer"));
        engineer.exit(1)?;
        let o = p.stoic(&with_l(&["review", "--as", "product", "--approve"]));
        o.exit(0)?;
        // What a relock as product writes over it: the same lock.
        let approved = p.read("spec/stoic.lock");
        relock(&p, Some("product")).exit(0)?;
        same("spec/stoic.lock", p.read("spec/stoic.lock"), approved)?;
        write_o(&p);
        let v = p.stoic(&with_l(&["verify", "results.txt"]));
        v.exit(0)?;
        let lock = p.lock_json("spec/stoic.lock")?;
        let value = o.lines_starting("  value ");
        observe("value", value.first().ok_or("no value line")?)?;
        observe("relocked", &o.line("relocked ")?)?;
        observe("next", o.last())?;
        observe("fences", &crate::brief::json(&lock["fences"]))?;
        observe("verdict", v.verdict())
    }
    fn review_approve_stays_in_its_segments() {
        let p = registry()?;
        engineers_edit(&p)?;
        p.edit("spec/registry.stoic", "=>count=\"2\"", "=>count=\"3\"")?;
        let lock = p.read("spec/stoic.lock");
        let o = p.stoic(&with_l(&["review", "--as", "product", "--approve"]));
        o.exit(1)?;
        same("spec/stoic.lock", p.read("spec/stoic.lock"), lock.clone())?;
        o.err_starts("error: this relock, as product, changes what others own, so nothing was locked:\n")?;
        let item = o
            .stderr
            .lines()
            .find(|l| l.starts_with("  ~ "))
            .ok_or("no item on stderr")?
            .to_string();
        p.git(&["checkout", "-q", "spec"])?;
        write_o(&p);
        let approve = p.stoic(&with_l(&["review", "results.txt", "--as", "product", "--approve"]));
        let plain = p.stoic(&with_l(&["review", "results.txt", "--as", "product"]));
        approve.exit(1)?;
        same("stdout with --approve", approve.stdout.as_str(), plain.stdout.as_str())?;
        same("spec/stoic.lock", p.read("spec/stoic.lock"), lock)?;
        observe("item", &item)?;
        observe("next", o.last())?;
        observe("nothing", approve.last())
    }

    // ------------------------------------------------------------ reject

    fn review_rejects() {
        let p = registry()?;
        engineers_edit(&p)?;
        p.write("results.txt", "dispute yanked_listed: the ticket adds deprecated to every entry\n");
        let (rules, lock) = (p.read("spec/rules.stoic"), p.read("spec/stoic.lock"));
        let o = p.stoic(&with_l(&["review", "results.txt", "--as", "product", "--reject"]));
        o.exit(0)?;
        o.err_empty()?;
        lines_are(&o, 4)?;
        same("spec/rules.stoic", p.read("spec/rules.stoic"), rules)?;
        same("spec/stoic.lock", p.read("spec/stoic.lock"), lock)?;
        let reverts = o.lines_starting("REVERT");
        ensure!(reverts.len() == 2, "REVERT lines: {reverts:?}");
        observe("revert", &reverts[0])?;
        observe("value", &reverts[1])?;
        observe("keep", &o.line("KEEP")?)?;
        observe("next", o.last())
    }

    // ------------------------------------------------------------ accept

    fn review_accept_observed() {
        let p = registry()?;
        let main_rules = p.read("spec/rules.stoic");
        // The engineer's ticket: every entry gains `deprecated`.
        p.edit("spec/registry.stoic", "#name @list", "#name #deprecated\"null unless deprecated\" @list")?;
        engineers_edit(&p)?;
        let refused = relock(&p, Some("engineer"));
        p.git(&["checkout", "-q", "spec/rules.stoic"])?;
        let own = relock(&p, Some("engineer"));
        write_o(&p);
        let before = p.stoic(&with_l(&["verify", "results.txt"]));
        // Product takes the observed shape.
        let o = p.stoic(&with_l(&["review", "results.txt", "--as", "product", "--accept-observed", "yanked_listed"]));
        let after = p.stoic(&with_l(&["verify", "results.txt"]));
        let fmt = p.stoic(&["fmt", "--check", "spec"]);
        let against = p.stoic(&with_l(&["verify", "results.txt", "--against", "main"]));
        let runs = [&refused, &own, &before, &o, &after, &fmt];
        ensure!(against.lines_starting("SCOPE").is_empty(), "SCOPE against main:\n{}", against.stdout);
        // As stoic fmt writes main's, the value replaced.
        let want = p.stoic_stdin(&["fmt", "-"], &main_rules.replace(SHAPE, SHAPE_PLUS));
        want.exit(0)?;
        let rules = p.read("spec/rules.stoic");
        same("spec/rules.stoic", rules.as_str(), want.stdout.as_str())?;
        let refusal = refused.stderr.lines().last().unwrap_or("").to_string();
        observe("refused", &refusal)?;
        observe("accepted", &o.line("accepted ")?)?;
        observe("relocked", &o.line("relocked ")?)?;
        observe("next", o.last())?;
        observe("line", rules.lines().nth(3).unwrap_or(""))?;
        observe("verdict", after.verdict())?;
        observe("exits", &exits(runs))
    }
    fn review_accept_keeps_the_source() {
        let p = Project::new();
        let plan = "<module:plan @price />\n<test:plan_priced=plan ^\"a monthly plan with a long description that goes on and on\" @price=\"monthly, billed on the first of each month\" =>total=\"1800\" =>note=\"''\" />\n";
        p.write("spec/plan.stoic", plan);
        p.stoic(&["fmt", "spec"]).exit(0)?;
        p.write("spec/stoic.segments", "plans @product: plan\n");
        relock(&p, None).exit(0)?;
        let before = p.read("spec/plan.stoic");
        p.write(
            "results.txt",
            "pass plan_priced total = 1900.0\npass plan_priced note = 'say \"hi\" \\\\ bye'\n",
        );
        let o = p.stoic(&with_l(&["review", "results.txt", "--as", "product", "--accept-observed", "plan_priced"]));
        let v = p.stoic(&with_l(&["verify", "results.txt"]));
        let fmt = p.stoic(&["fmt", "--check", "spec"]);
        let changed = changed_lines(&before, &p.read("spec/plan.stoic"))?;
        ensure!(changed.len() == 2, "plan.stoic changed on {changed:?}\n{}{}", o.stdout, o.stderr);
        observe("total", &changed[0])?;
        observe("note", &changed[1])?;
        observe("exits", &exits([&o, &v, &fmt]))
    }
    fn review_accept_refuses() {
        let mut runs = Vec::new();
        let mut errors = Vec::new();
        let mut next = String::new();
        let mixed = format!("pass versions_counted count = 3\npass yanked_listed = {SHAPE_PLUS}\npass yanked_listed = []\n");
        let cases = [
            (mixed.clone(), "nope"),
            (mixed.clone(), "versions_counted"),
            (mixed, "yanked_listed"),
            ("dispute yanked_listed: why\n".to_string(), "yanked_listed"),
            (format!("pass yanked_listed = {SHAPE}\n"), "yanked_listed"),
        ];
        for (results, id) in cases {
            let p = registry()?;
            p.write("results.txt", &results);
            let lock = p.read("spec/stoic.lock");
            let o = p.stoic(&with_l(&["review", "results.txt", "--as", "product", "--accept-observed", id]));
            o.exit(1)?;
            spec_untouched(&p)?;
            same("spec/stoic.lock", p.read("spec/stoic.lock"), lock)?;
            ensure!(o.stderr.lines().count() == 1, "stderr for {id}: {}", o.stderr);
            lines_are(&o, 1)?;
            errors.push(o.stderr.trim_end().to_string());
            next = o.last().to_string();
            runs.push(o);
        }
        observe("errors", &list(&errors))?;
        observe("next", &next)?;
        observe("exits", &exits(&runs))
    }
    fn review_accept_not_its_own() {
        let p = Project::new();
        p.write("spec/a.stoic", "<module:m #x(+\"y\", +=>=\"ok\") @go />\n<test:t=m @go =>done=\"yes\" />\n");
        p.write("spec/stoic.segments", "all @product: m\n");
        relock(&p, None).exit(0)?;
        p.write("results.txt", "pass m_x_accepts_y = 'fine'\npass t done = yes\n");
        let (spec, lock) = (p.read("spec/a.stoic"), p.read("spec/stoic.lock"));
        let o = p.stoic(&with_l(&["review", "results.txt", "--as", "product", "--accept-observed", "m_x_accepts_y"]));
        o.exit(1)?;
        same("spec/a.stoic", p.read("spec/a.stoic"), spec)?;
        same("spec/stoic.lock", p.read("spec/stoic.lock"), lock)?;
        observe("error", o.stderr.lines().next().unwrap_or(""))
    }
    fn review_accept_needs_approve() {
        let p = registry()?;
        write_o(&p);
        p.edit("spec/rules.stoic", "yanked versions stay listed", "yanked versions are hidden")?;
        let lock = p.read("spec/stoic.lock");
        let args = with_l(&["review", "results.txt", "--as", "product", "--accept-observed", "yanked_listed"]);
        let first = p.stoic(&args);
        first.exit(1)?;
        same("spec/stoic.lock", p.read("spec/stoic.lock"), lock)?;
        ensure!(p.read("spec/rules.stoic").contains(SHAPE), "rules.stoic was rewritten");
        let err: Vec<&str> = first.stderr.lines().collect();
        ensure!(err.len() == 2, "stderr: {}", first.stderr);
        let second = p.stoic(&[&args[..], &["--approve"]].concat());
        second.exit(0)?;
        relock(&p, Some("product")).exit(0)?;
        let v = p.stoic(&with_l(&["verify", "results.txt"]));
        v.exit(0)?;
        observe("head", err[0])?;
        observe("item", err[1])?;
        observe("next", first.last())?;
        observe("relocked", &second.line("relocked ")?)?;
        observe("exits", &exits([&first, &second]))
    }
}
