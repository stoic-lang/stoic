//! The tests `spec/brief.stoic` defines: the contract, the per-file
//! sections, the verify command and which lock it trusts, and JSON.

use crate::support::{F, Project, R, Run, observe, same};

/// `C` in the spec: a field with steps, kept comments on the file, an
/// element, a child and a test, and two tests.
const C: &str = "<!--! Left open: trimming. -->

<cart:cart #qty(^\"on a fresh cart\", >=1, +=1, -=0) #code(+\"A\") @add=\"add it\">
  <!--! Shown newest first. -->
  <list=items />
</cart>
<!--! test note here -->
<test:t1=cart ^\"s\" @add=\"1\" =>\"ok\" =>!\"bad\" />
<test:t2=cart @add =>\"ok\" />
";

const CONTRACT: [&str; 5] = [
    "1. **Implement the spec.** Each file's description below says what to build.",
    "2. **Implement every listed test**, in whatever language the project uses. How you name or organize them in code is up to you.",
    "3. **Have the tests record their results** in a file of your own, e.g. `results.txt` in your worktree: one line per test, `pass ID`, `fail ID: why` or `skip ID: why`, using the exact IDs below. The tests write it, never you by hand: `stoic harness --lang node|python|sh` prints a reporter for them that does (`observe`, `passed`, `failed`, `dispute`). It appends, so delete the file before each run of the tests (`stoic verify --run` does).",
    "4. **`stoic verify` must pass** with the command at the end. It fails on any test that is missing, skipped, failing or not in the list.",
    "5. **Never edit `.stoic` files or `stoic.lock`.** They are the contract. If a locked test or the spec looks wrong or impossible, don't edit them, and don't weaken or skip the test: have it record `dispute ID: why` as its result (verify lists disputes first, and fails until an owner settles them), name it in your final report, and implement everything else the spec requires.",
];

const NO_REF: &str = "Note: this repository has no `origin/main`, so verify uses the working copy's lock; `stoic brief --against REF` names a committed lock to trust instead.";
const NO_GIT: &str =
    "Note: this folder isn't a git repository, so verify uses the working copy's lock.";

/// `s` as a Stoic string, in canonical form: single-quoted, escaping the
/// backslash, the single quote, newline and tab, and other control
/// characters as `\u00XX`. So a value with leading spaces or quotes
/// reports exactly.
pub fn text(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// `items` as a Stoic array of strings: `['a', 'b']`.
pub fn list<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> String {
    let items: Vec<String> = items.into_iter().map(|s| text(s.as_ref())).collect();
    format!("[{}]", items.join(", "))
}

/// A JSON value as a Stoic value: compact JSON is one (its strings are
/// double-quoted strings, its keys strings).
pub fn json(v: &serde_json::Value) -> String {
    serde_json::to_string(v).expect("JSON serializes")
}

/// A project with a.stoic holding `spec`, a git repository when `git`.
fn project(spec: &str, git: bool) -> Result<Project, String> {
    let p = Project::with_a(spec);
    if git {
        p.git_init()?;
    }
    Ok(p)
}

/// The lines under the `header` line, up to the next heading or rule,
/// without the blank lines around them.
fn section<'a>(o: &'a Run, header: &str) -> Result<Vec<&'a str>, String> {
    let lines: Vec<&str> = o.stdout.lines().collect();
    let start = lines
        .iter()
        .position(|l| *l == header)
        .ok_or_else(|| format!("no {header:?} section\n{}", o.stdout))?;
    let mut body: Vec<&str> = lines[start + 1..]
        .iter()
        .take_while(|l| !l.starts_with('#') && **l != "---")
        .copied()
        .collect();
    while body.first() == Some(&"") {
        body.remove(0);
    }
    while body.last() == Some(&"") {
        body.pop();
    }
    Ok(body)
}

/// Report the brief's verify command and the line saying which lock it
/// trusts, as `command` and `trust`.
fn observe_command(o: &Run) -> R {
    let (command, trust) = command(o)?;
    observe("command", &command)?;
    observe("trust", &trust)
}

/// The verify command in the brief, and the line saying which lock it trusts.
fn command(o: &Run) -> Result<(String, String), String> {
    let lines: Vec<&str> = o.stdout.lines().collect();
    let at = lines
        .iter()
        .position(|l| *l == "```sh")
        .ok_or_else(|| format!("no command\n{}", o.stdout))?;
    let get = |i: usize| lines.get(i).map(|s| s.to_string()).unwrap_or_default();
    Ok((get(at + 1), get(at + 4)))
}

spec_tests! {
    fn brief_contract() {
        let o = project(F, false)?.stoic(&["brief", "a.stoic"]);
        let mut want = vec![
            "# Implementation brief",
            "",
            "Generated by `stoic brief` from 1 spec file(s) defining 3 test(s). These rules are the contract for this task:",
            "",
        ];
        want.extend(CONTRACT);
        same("the first lines", o.lines()[..want.len().min(o.lines().len())].to_vec(), want)?;
        o.exit(0)?;
        observe("header", o.lines().get(2).copied().unwrap_or(""))?;
        let rule_3 = o.lines().into_iter().find(|l| l.starts_with("3. ")).ok_or("no rule 3")?;
        observe("rule_3", rule_3)?;
        let rule_5 = o.lines().into_iter().find(|l| l.starts_with("5. ")).ok_or("no rule 5")?;
        observe("rule_5", rule_5)
    }
    fn brief_spec_outline() {
        let o = project(C, false)?.stoic(&["brief", "a.stoic"]);
        observe("spec", &list(section(&o, "### Spec")?))?;
        same(
            "the spec section",
            section(&o, "### Spec")?,
            vec![
                "A cart `cart`.",
                "- Does \"add it\" on add.",
                "- Field `qty` must be at least 1, accepts 1, and rejects 0. Each example is tried given on a fresh cart. A quoted example is text; a bare one is that value.",
                "- Field `code` accepts \"A\".",
                "- It contains a list bound to `items`.",
                "  - Note: Shown newest first.",
            ],
        )?;
        ensure!(o.stdout.contains("## `a.stoic`\n\n### Spec\n"), "{}", o.stdout);
        Ok(())
    }
    fn brief_notes() {
        let o = project(C, false)?.stoic(&["brief", "a.stoic"]);
        same("the notes", section(&o, "### Notes")?, vec!["- Left open: trimming."])?;
        observe("notes", &list(section(&o, "### Notes")?))?;
        observe("sections", &list(o.lines().into_iter().filter(|l| l.starts_with("### "))))?;
        let at = |h: &str| o.stdout.find(h).unwrap_or(usize::MAX);
        ensure!(
            at("### Spec") < at("### Notes") && at("### Notes") < at("### Tests (5)"),
            "the notes aren't between the spec and the tests\n{}",
            o.stdout
        );
        Ok(())
    }
    fn brief_test_list() {
        let o = project(C, false)?.stoic(&["brief", "a.stoic"]);
        let tests = section(&o, "### Tests (5)")?;
        observe("intro", tests.first().copied().unwrap_or(""))?;
        observe("tests", &list(tests.iter().skip(1).filter(|l| !l.is_empty())))?;
        same(
            "the tests section",
            section(&o, "### Tests (5)")?,
            vec![
                "Implement each one. Use each ID exactly as written below — copy it; don't derive it. Each test is one line: its ID in backticks, then `—` and what it checks. A field's examples are grouped under one line that says how each is tried.",
                "",
                "- `cart.qty`, given on a fresh cart:",
                "  - `cart_qty_accepts_1` — accepts 1",
                "  - `cart_qty_rejects_0` — rejects 0",
                "- `cart_code_accepts_a` — `cart.code` accepts \"A\"",
                "- `t1` — test of `cart`: given s; on add with \"1\"; expect \"ok\" (not checked); must not \"bad\" (not checked)",
                "  - Note: test note here.",
                "- `t2` — test of `cart`: given nothing; on add; expect \"ok\" (not checked)",
            ],
        )
    }
    fn brief_file_without_tests() {
        let p = project(F, false)?;
        p.write("b.stoic", "<a:x @go />\n");
        let o = p.stoic(&["brief", "a.stoic", "b.stoic"]);
        o.out_has("from 2 spec file(s) defining 3 test(s)")?;
        let b = &o.stdout[o.stdout.find("## `b.stoic`").ok_or("no b.stoic section")?..];
        ensure!(b.contains("### Tests (0)\n\nThis file defines no tests.\n"), "{b}");
        observe("header", o.lines().get(2).copied().unwrap_or(""))?;
        observe("b_tests", &list(section(&o, "### Tests (0)")?))
    }
    fn brief_folder() {
        let p = Project::new();
        p.write("spec/a.stoic", F);
        p.write("spec/b.stoic", "<a:x @go />\n");
        p.mkdir("none");
        let folder = p.stoic(&["brief", "spec"]);
        let files = p.stoic(&["brief", "spec/a.stoic", "spec/b.stoic"]);
        let none = p.stoic(&["brief", "none"]);
        folder.exit(0)?;
        files.exit(0)?;
        none.exit(1)?;
        none.out_empty()?;
        observe("header", folder.lines().get(2).copied().unwrap_or(""))?;
        let sections: Vec<&str> = folder.lines().into_iter().filter(|l| l.starts_with("## ")).collect();
        observe("sections", &list(sections))?;
        let (a, b) = (folder.lines(), files.lines());
        let differ = a.iter().zip(&b).filter(|(x, y)| x != y).count() + a.len().abs_diff(b.len());
        observe("lines_differing", &differ.to_string())?;
        observe("error", &none.line("error:")?)?;
        observe(
            "exits",
            &format!("[{}, {}, {}]", folder.code_value(), files.code_value(), none.code_value()),
        )?;
        same("stdout", folder.stdout, files.stdout)
    }
    fn brief_verify_default() {
        let p = project(F, true)?;
        p.git_origin_main()?;
        let o = p.stoic(&["brief", "a.stoic"]);
        let tail = [
            "## Verify",
            "",
            "Run the tests (they write `results.txt`), then run this and fix the code until it passes (use your results file's path in place of `results.txt`):",
            "",
            "```sh",
            "stoic verify results.txt --strict --against origin/main",
            "```",
            "",
            "It checks against the lock committed in `origin/main`, so the tests can only change through a reviewed commit.",
            "",
            "CI runs the same check with `--run \"<your test command>\"`, which deletes the results file first and only accepts a fresh one, so the tests must really write it.",
        ];
        let lines = o.lines();
        ensure!(lines.len() >= tail.len(), "{}", o.stdout);
        same("the end", lines[lines.len() - tail.len()..].to_vec(), tail.to_vec())?;
        observe_command(&o)?;
        observe("last_line", o.lines().last().copied().unwrap_or(""))
    }
    fn brief_against_ref() {
        let o = project(F, true)?.stoic(&["brief", "a.stoic", "--against", "upstream/release"]);
        observe_command(&o)?;
        same(
            "the command",
            command(&o)?,
            (
                "stoic verify results.txt --strict --against upstream/release".into(),
                "It checks against the lock committed in `upstream/release`, so the tests can only change through a reviewed commit.".into(),
            ),
        )
    }
    fn brief_no_against() {
        let o = project(F, true)?.stoic(&["brief", "a.stoic", "--no-against"]);
        observe_command(&o)?;
        same(
            "the command",
            command(&o)?,
            ("stoic verify results.txt --strict".into(), "It checks against the working copy's lock.".into()),
        )
    }
    fn brief_lock_path() {
        let p = project(F, true)?;
        p.git_origin_main()?;
        let o = p.stoic(&["brief", "a.stoic", "--lock", "x/y.lock"]);
        observe("first", &command(&o)?.0)?;
        same(
            "the command",
            command(&o)?.0,
            "stoic verify results.txt --strict --lock x/y.lock --against origin/main".to_string(),
        )?;
        let o = p.stoic(&["brief", "a.stoic", "--lock", "stoic.lock"]);
        observe("second", &command(&o)?.0)?;
        same(
            "the command",
            command(&o)?.0,
            "stoic verify results.txt --strict --against origin/main".to_string(),
        )
    }
    fn brief_lock_found() {
        let p = Project::new();
        p.write("spec/a.stoic", F);
        p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"]).exit(0)?;
        let mut found = Vec::new();
        for given in ["spec", "spec/a.stoic"] {
            let o = p.stoic(&["brief", given]);
            o.exit(0)?;
            found.push(command(&o)?.0);
        }
        p.stoic(&["lock", "spec"]).exit(0)?;
        let o = p.stoic(&["brief", "spec"]);
        o.exit(0)?;
        observe("found", &list(&found))?;
        observe("here", &command(&o)?.0)
    }
    fn brief_no_origin_main() {
        let p = project(F, true)?;
        let o = p.stoic(&["brief", "a.stoic"]);
        observe_command(&o)?;
        same("the command", command(&o)?, ("stoic verify results.txt --strict".into(), NO_REF.into()))?;
        let j = p.stoic(&["brief", "a.stoic", "--format", "json"]).json()?;
        observe("json", &json(&serde_json::json!({"verify": j["verify"], "note": j["note"]})))?;
        same("verify", j["verify"].as_str(), Some("stoic verify results.txt --strict"))?;
        same("note", j["note"].as_str(), Some(NO_REF))
    }
    fn brief_outside_git() {
        let p = project(F, false)?;
        let o = p.stoic(&["brief", "a.stoic"]);
        observe_command(&o)?;
        same("the command", command(&o)?, ("stoic verify results.txt --strict".into(), NO_GIT.into()))?;
        let j = p.stoic(&["brief", "a.stoic", "--format", "json"]).json()?;
        observe("json", &json(&serde_json::json!({"verify": j["verify"], "note": j["note"]})))?;
        same("verify", j["verify"].as_str(), Some("stoic verify results.txt --strict"))?;
        same("note", j["note"].as_str(), Some(NO_GIT))
    }
    fn brief_outside_git_explicit_ref() {
        let o = project(F, false)?.stoic(&["brief", "a.stoic", "--against", "origin/main"]);
        observe("command", &command(&o)?.0)?;
        same(
            "the command",
            command(&o)?.0,
            "stoic verify results.txt --strict --against origin/main".to_string(),
        )?;
        o.out_lacks("isn't a git repository")
    }
    fn brief_against_contradiction() {
        let o = project(F, false)?.stoic(&["brief", "a.stoic", "--against", "x", "--no-against"]);
        o.err_starts("error: --against and --no-against contradict each other\n")?;
        o.exit(2)?;
        o.out_empty()?;
        observe("error", o.stderr.lines().next().unwrap_or(""))?;
        observe("exit", &o.code_value())
    }
    fn brief_broken_file() {
        let p = project(F, false)?;
        p.write("c.stoic", "<a:x @go\n<b");
        let o = p.stoic(&["brief", "a.stoic", "c.stoic"]);
        o.err_has("error: c.stoic doesn't compile; fix it before briefing an agent")?;
        o.exit(1)?;
        o.out_empty()?;
        observe("error", &o.line("error: c.stoic")?)?;
        observe("exit", &o.code_value())
    }
    fn brief_json() {
        let p = project(C, true)?;
        p.git_origin_main()?;
        let j = p.stoic(&["brief", "a.stoic", "--format", "json"]).json()?;
        let mut keys: Vec<&String> = j.as_object().ok_or("not an object")?.keys().collect();
        keys.sort();
        observe("keys", &list(keys))?;
        observe("verify", &json(&j["verify"]))?;
        observe("notes", &json(&j["files"][0]["notes"]))?;
        let ids = j["files"][0]["tests"].as_array().into_iter().flatten();
        observe("test_ids", &list(ids.map(|t| t["id"].as_str().unwrap_or(""))))?;
        let plain: Vec<String> = CONTRACT.iter().map(|r| r[3..].replace("**", "")).collect();
        same("contract", j["contract"].clone(), serde_json::json!(plain))?;
        same("verify", j["verify"].as_str(), Some("stoic verify results.txt --strict --against origin/main"))?;
        ensure!(j.get("note").is_none(), "a note: {j}");
        let files = j["files"].as_array().ok_or("no files")?;
        same("the number of files", files.len(), 1)?;
        let f = &files[0];
        same("path", f["path"].as_str(), Some("a.stoic"))?;
        let prose = p.stoic(&["a.stoic"]).stdout;
        same("description", f["description"].as_str(), Some(prose.trim_end()))?;
        same("notes", f["notes"].clone(), serde_json::json!(["Left open: trimming."]))?;
        let listed = p.stoic(&["tests", "a.stoic", "--format", "json"]).json()?;
        let want: Vec<serde_json::Value> = listed
            .as_array()
            .ok_or("tests --format json")?
            .iter()
            .map(|t| serde_json::json!({"id": t["id"], "summary": t["summary"]}))
            .collect();
        same("tests", f["tests"].clone(), serde_json::json!(want))
    }
    fn brief_role_owner() {
        let p = project(F, false)?;
        let o = p.stoic(&["brief", "a.stoic", "--role", "owner"]);
        o.exit(0)?;
        let rules: Vec<&str> = o
            .lines()
            .into_iter()
            .filter(|l| l.split_once(". **").is_some_and(|(n, _)| n.parse::<u32>().is_ok()))
            .collect();
        same("rules 1 to 4", rules[..4.min(rules.len())].to_vec(), CONTRACT[..4].to_vec())?;
        same("the number of rules", rules.len(), 5)?;
        observe("rule_5", rules[4])?;
        let json = p.stoic(&["brief", "a.stoic", "--role", "owner", "--format", "json"]).json()?;
        let last = json["contract"].as_array().and_then(|c| c.last()).cloned();
        let want = rules[4].trim_start_matches("5. ").replace("**", "");
        same("the json contract's last rule", last, Some(serde_json::Value::String(want)))
    }
    fn brief_role_implementer_is_the_default() {
        let p = project(F, false)?;
        let explicit = p.stoic(&["brief", "a.stoic", "--role", "implementer"]);
        let plain = p.stoic(&["brief", "a.stoic"]);
        explicit.exit(0)?;
        plain.exit(0)?;
        observe("exits", &format!("[{}, {}]", explicit.code_value(), plain.code_value()))?;
        let (a, b) = (explicit.lines(), plain.lines());
        let differ = a.iter().zip(&b).filter(|(x, y)| x != y).count() + a.len().abs_diff(b.len());
        observe("lines_differing", &differ.to_string())?;
        let rule_5 = b.iter().find(|l| l.starts_with("5. ")).ok_or("no rule 5")?;
        observe("rule_5", rule_5)?;
        same("stdout", explicit.stdout, plain.stdout)
    }
    fn brief_role_unknown() {
        let o = project(F, false)?.stoic(&["brief", "a.stoic", "--role", "boss"]);
        o.exit(2)?;
        o.out_empty()?;
        observe("error", &o.line("error:")?)
    }
}
