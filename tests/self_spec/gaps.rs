//! The tests `spec/gaps.stoic` defines: `|VALUE` or-values, the one JSON
//! shape, contract rule 5 without a person, and grouped relock output.

use crate::brief::{json, list};
use crate::support::{IT, Project, Run, THEY, observe, same};

/// "a.stoic holding X": the file is exactly X and a newline.
fn holding(text: &str) -> Project {
    Project::with_a(&format!("{text}\n"))
}

// ---------------------------------------------------------------- relock

/// `<m:p #plan(<=LIMIT) @call />` and a test of `p` per ID, each with its
/// own input and expectation.
fn plan_spec(limit: &str, ids: &[&str]) -> String {
    let mut s = format!("<m:p #plan(<={limit}) @call />");
    for id in ids {
        s.push_str(&format!(
            "\n<test:{id}=p #plan=\"{id}\" @call =>\"plan is {id}\" />"
        ));
    }
    s
}

/// Report the run's exit code as `exit`, and its first `error:` line on
/// stderr as `error`.
fn observe_error(o: &Run) -> crate::support::R {
    observe("exit", &o.code_value())?;
    let error = o
        .stderr
        .lines()
        .find(|l| l.starts_with("error:"))
        .unwrap_or("");
    observe("error", error)
}

/// Report the lines a relock printed after its first (`locked N tests …`)
/// as `changes`, a Stoic array that keeps their indentation.
fn observe_changes(printed: &str) -> crate::support::R {
    observe("changes", &list(printed.lines().skip(1)))
}

/// a.stoic holding `before`, locked, then holding `after`: what `stoic lock
/// a.stoic` with `extra` arguments prints.
fn relock(before: &str, after: &str, extra: &[&str]) -> Result<String, String> {
    let p = holding(before);
    p.stoic(&["lock", "a.stoic"]).exit(0)?;
    p.write("a.stoic", &format!("{after}\n"));
    let mut args = vec!["lock", "a.stoic"];
    args.extend(extra);
    let o = p.stoic(&args);
    o.exit(0)?;
    Ok(o.stdout)
}

spec_tests! {
    // ------------------------------------------------------------ `|null`
    fn or_value_compiles() {
        let o = holding("<m:f #d(>=1, |null, +=null, +=3, -=0) @call />").stoic(&["a.stoic"]);
        o.exit(0)?;
        o.out_has("Field `d` must be at least 1, or null, accepts null and 3, and rejects 0.")?;
        observe("exit", &o.code_value())?;
        observe("prose", &o.stdout)
    }
    fn or_value_rejected_is_an_error() {
        let o = holding("<m:f #d(>=1, |null, -=null) @call />").stoic(&["a.stoic"]);
        o.exit(1)?;
        o.err_has("null is allowed by `|null`")?;
        o.out_empty()?;
        observe_error(&o)
    }
    fn or_value_without_it_null_still_breaks_limits() {
        let o = holding("<m:f #d(>=1, +=null) @call />").stoic(&["a.stoic"]);
        o.exit(1)?;
        o.err_has("example +=null breaks `d`'s rule `>= 1`")?;
        observe_error(&o)
    }
    fn or_value_needs_a_literal() {
        let o = holding("<m:f #d(>=1, |nil) @call />").stoic(&["a.stoic"]);
        o.exit(1)?;
        o.err_has("`|nil` isn't a value")?;
        observe_error(&o)
    }
    fn or_value_in_spec_and_json() {
        let p = holding("<m:f #d(>=1, |null) @call />");
        let o = p.stoic(&["a.stoic", "--format", "spec"]);
        o.exit(0)?;
        o.out_has("    - d\n      - limits: >= 1\n      - or: null\n")?;
        let field = o.lines().into_iter().skip_while(|l| *l != "    - d");
        observe("spec", &list(field))?;
        let o = p.stoic(&["a.stoic", "--format", "json"]);
        o.exit(0)?;
        observe("rules", &json(&o.json()?["elements"][0]["fields"][0]["resolved"]["rules"]))?;
        same(
            "`d`'s resolved rules",
            o.json()?["elements"][0]["fields"][0]["resolved"]["rules"].clone(),
            serde_json::json!([
                { "kind": "limit", "cmp": ">=", "value": 1 },
                { "kind": "or", "value": "null" },
            ]),
        )
    }
    fn or_value_round_trips_through_fmt() {
        let p = Project::new();
        let o = p.stoic_stdin(&["fmt", "-"], "<m:f #d( >=1 ,|null,  +=3 ) />\n");
        o.exit(0)?;
        o.out_is(&["<m:f #d(>=1, |null, +=3) />"])?;
        observe("formatted", &o.stdout)?;
        let again = p.stoic_stdin(&["fmt", "-"], &o.stdout);
        observe("again", &again.stdout)?;
        same("formatting it again", again.stdout, o.stdout)
    }
    fn or_value_in_brief() {
        let o = holding("<m:f #d(>=1, |null, +=null) @call />").stoic(&["brief", "a.stoic", "--no-against"]);
        o.exit(0)?;
        o.out_has("\n- Field `d` must be at least 1, or null, and accepts null.")?;
        observe("bullet", &o.line("- Field `d`")?)
    }

    // ------------------------------------------------------------ JSON
    fn json_is_an_object_without_file_notes() {
        let o = holding("<a #x(>=1) />").stoic(&["a.stoic", "--format", "json"]);
        o.exit(0)?;
        let v = o.json()?;
        let keys: Vec<&String> = v.as_object().ok_or("not an object")?.keys().collect();
        observe("keys", &list(&keys))?;
        let tags = v["elements"].as_array().into_iter().flatten();
        observe("tags", &list(tags.map(|e| e["tag"].as_str().unwrap_or(""))))?;
        same("the keys", keys, vec![&"elements".to_string()])?;
        same("the elements", v["elements"].as_array().map(Vec::len), Some(1))?;
        same("the element's tag", v["elements"][0]["tag"].as_str(), Some("a"))
    }
    fn json_is_an_object_with_file_notes() {
        let o = holding("<!--! left open: rounding -->\n\n<a />").stoic(&["a.stoic", "--format", "json"]);
        o.exit(0)?;
        let v = o.json()?;
        let mut keys: Vec<&String> = v.as_object().ok_or("not an object")?.keys().collect();
        keys.sort();
        observe("keys", &list(keys))?;
        observe("comments", &json(&v["comments"]))?;
        same("the element's tag", v["elements"][0]["tag"].as_str(), Some("a"))?;
        same("comments", v["comments"].clone(), serde_json::json!(["left open: rounding"]))?;
        same("the number of keys", v.as_object().map(|o| o.len()), Some(2))
    }
    fn json_shape_keeps_spec_hashes() {
        let p = Project::new();
        p.write("plain.stoic", "<a #x(>=1) />\n");
        p.write("notes.stoic", "<!--! Left open: rounding. -->\n\n<a #x(>=1) />\n");
        // Written by `stoic lock plain.stoic notes.stoic` before JSON output
        // became one object.
        p.write(
            "stoic.lock",
            r#"{
  "version": 1,
  "files": [
    {
      "path": "plain.stoic",
      "spec": "776dabd1610390c24fdb5476f152c0a3488b8b5a3dc0b1a09d41f30b7960eb77"
    },
    {
      "path": "notes.stoic",
      "spec": "2563aefff1242addf14108b3f5d341c3360310c34fca87557dca86f9aee8309f"
    }
  ],
  "tests": []
}
"#,
        );
        p.write("results.txt", "");
        let o = p.stoic(&["verify", "results.txt"]);
        o.exit(0)?;
        o.drift_is(&[])?;
        observe("drift", &o.lines_starting("DRIFT").len().to_string())?;
        observe("verdict", o.verdict())
    }

    // ------------------------------------------------------------ rule 5
    fn brief_rule_5_works_without_a_person() {
        let o = holding("<m:f #d(>=1, +=1) @call />").stoic(&["brief", "a.stoic", "--no-against"]);
        o.exit(0)?;
        observe("rule_5", &o.line("5. ")?)?;
        same(
            "rule 5",
            o.lines().into_iter().find(|l| l.starts_with("5. ")),
            Some(
                "5. **Never edit `.stoic` files or `stoic.lock`.** They are the contract. If a locked \
                 test or the spec looks wrong or impossible, don't edit them, and don't weaken or \
                 skip the test: have it record `dispute ID: why` as its result (verify lists \
                 disputes first, and fails until an owner settles them), name it in your final \
                 report, and implement everything else the spec requires.",
            ),
        )?;
        o.out_lacks("stop and ask a human")
    }

    // ------------------------------------------------------------ relock
    fn relock_groups_tests_changed_through_their_target() {
        let ids = ["t1", "t2", "t3"];
        let printed = relock(&plan_spec("20", &ids), &plan_spec("30", &ids), &[])?;
        observe("stdout", &list(printed.lines()))?;
        same(
            "stdout",
            printed,
            format!(
                "locked 3 tests from 1 file(s) into stoic.lock\n  ~ 3 tests of `p`: {THEY}\n  \
                 tests: 0 changed, 3 only through their target, 0 added, 0 removed\n"
            ),
        )
    }
    fn relock_lists_an_edited_test_on_its_own() {
        let before = plan_spec("20", &["t1", "t2", "t3"]);
        let after = plan_spec("30", &["t1", "t2", "t3", "t4"]).replace("plan is t2", "plan is T2");
        let printed = relock(&before, &after, &[])?;
        observe_changes(&printed)?;
        let they = format!("  ~ 2 tests of `p`: {THEY}");
        same(
            "the lines after the first",
            printed.lines().skip(1).collect::<Vec<_>>(),
            vec![
                "  ~ t2  test of `p`: given plan = \"t2\"; on call; expect \"plan is T2\" (not checked)",
                "  + t4  test of `p`: given plan = \"t4\"; on call; expect \"plan is t4\" (not checked)",
                &they,
                "  tests: 1 changed, 2 only through their target, 1 added, 0 removed",
            ],
        )
    }
    fn relock_one_test_changed_through_its_target() {
        let printed = relock(&plan_spec("20", &["t1"]), &plan_spec("30", &["t1"]), &[])?;
        observe_changes(&printed)?;
        ensure!(printed.contains(&format!("\n  ~ t1  {IT}\n")), "{printed}");
        Ok(())
    }
    fn relock_per_test() {
        let ids = ["t1", "t2", "t3"];
        let printed = relock(&plan_spec("20", &ids), &plan_spec("30", &ids), &["--per-test"])?;
        observe_changes(&printed)?;
        same(
            "the lines after the first",
            printed.lines().skip(1).take(3).map(String::from).collect::<Vec<_>>(),
            vec![format!("  ~ t1  {IT}"), format!("  ~ t2  {IT}"), format!("  ~ t3  {IT}")],
        )?;
        ensure!(!printed.contains("tests of `p`"), "{printed}");
        Ok(())
    }
    fn relock_old_lock_without_own() {
        let p = holding(&plan_spec("20", &["t1", "t2"]));
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        // A lock written before `own` hashes.
        p.strip_own()?;
        p.write("a.stoic", &format!("{}\n", plan_spec("30", &["t1", "t2"])));
        let o = p.stoic(&["lock", "a.stoic"]);
        o.exit(0)?;
        observe_changes(&o.stdout)?;
        same(
            "the lines after the first",
            o.lines().get(1..3),
            Some(&[
                "  ~ t1  test of `p`: given plan = \"t1\"; on call; expect \"plan is t1\" (not checked)",
                "  ~ t2  test of `p`: given plan = \"t2\"; on call; expect \"plan is t2\" (not checked)",
            ][..]),
        )?;
        o.out_lacks("tests of `p`")
    }
    fn relock_unchanged_prints_no_changes() {
        let spec = plan_spec("20", &["t1"]);
        let printed = relock(&spec, &spec, &[])?;
        observe("stdout", &list(printed.lines()))?;
        same("stdout", printed.as_str(), "locked 1 test from 1 file(s) into stoic.lock\n")
    }
}
