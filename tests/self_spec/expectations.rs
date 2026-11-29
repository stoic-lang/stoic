//! The tests `spec/expectations.stoic` defines: checked expectations,
//! reported back and compared. Each checked value is reported with
//! [`observe`], and `stoic verify` compares it with the locked one.

use crate::support::{Project, R, Run, observe, same};

/// "spec one".
const SPEC_ONE: &str = "<m:add @call />\n\
     <test:t=add @call =>\"saved\" =>=\"{ ok: false, error: 'QTY' }\" />\n";
/// "spec two".
const SPEC_TWO: &str = "<m:add @call />\n<test:t=add @call =>total=\"1800\" =>cycles=\"2\" />\n";
/// "spec plain".
const SPEC_PLAIN: &str = "<m:add @call />\n<test:t=add @call =>\"saved\" />\n";
/// "spec fee": one checked value, the one 04's audit edited in a lock.
const SPEC_FEE: &str =
    "<method:fee @call=\"fee(amount)\" />\n<test:fee500=fee @call=\"500\" =>=\"44\" />\n";
/// "spec verdict": a field whose examples report what accepting and
/// rejecting show.
const SPEC_VERDICT: &str = "<m:add #qty(^\"add('apple', value)\", >=1, +=1, -=0, \
     +=>=\"{ ok: true }\", -=>=\"{ ok: false, error: 'QTY' }\") @call />\n";
/// "spec or": a checked value on a field that also takes null.
const SPEC_OR: &str = "<m:f #d(>=1, |null) @call />\n<test:t=f #d=null @call =>d=\"null\" />\n";

/// The element and two tests of `verify_label_of_a_sibling_isnt_unknown`:
/// one checks what a match returns, the other what no match does.
const SPEC_RESOLVE: &str = "<m:resolve @call />\n\
     <test:found=resolve @call =>ok=\"true\" =>version=\"'1.2.0'\" />\n\
     <test:none=resolve @call =>ok=\"false\" =>code=\"'NO_MATCH'\" />\n";

/// A project whose s.stoic holds `spec`.
fn holding(spec: &str) -> Project {
    let p = Project::new();
    p.write("s.stoic", spec);
    p
}

/// `spec`, "locked".
fn locked(spec: &str) -> Result<Project, String> {
    let p = holding(spec);
    p.stoic(&["lock", "s.stoic"]).exit(0)?;
    Ok(p)
}

/// "results A | B", then `stoic verify r.txt`.
fn verify(p: &Project, results: &[&str]) -> Run {
    let text: String = results.iter().map(|l| format!("{l}\n")).collect();
    p.write("r.txt", &text);
    p.stoic(&["verify", "r.txt"])
}

/// `stoic s.stoic` with s.stoic holding `spec`.
fn compile(spec: &str) -> Run {
    holding(spec).stoic(&["s.stoic"])
}

fn not_verified(o: &Run) -> R {
    ensure!(
        !o.verdict().starts_with("verified"),
        "verified:\n{}",
        o.stdout
    );
    Ok(())
}

/// The numbered contract rules of `stoic brief s.stoic --no-against`.
fn rules(spec: &str) -> Result<Vec<String>, String> {
    let o = holding(spec).stoic(&["brief", "s.stoic", "--no-against"]);
    o.exit(0)?;
    Ok(o.stdout
        .lines()
        .filter(|l| {
            l.split_once(". **")
                .is_some_and(|(n, _)| n.parse::<u32>().is_ok())
        })
        .map(String::from)
        .collect())
}

/// The bold heading of each of `rules`, as a Stoic array of strings.
fn heads(rules: &[String]) -> String {
    let heads: Vec<String> = rules
        .iter()
        .map(|r| {
            r.split("**")
                .nth(1)
                .unwrap_or("")
                .replace('\\', "\\\\")
                .replace('\'', "\\'")
        })
        .map(|h| format!("'{h}'"))
        .collect();
    format!("[{}]", heads.join(", "))
}

spec_tests! {
    // ------------------------------------------------- verify: values
    fn verify_accepts_matching_value() {
        let o = verify(&locked(SPEC_ONE)?, &["pass t = { ok: false, error: 'QTY' }"]);
        o.exit(0)?;
        observe("summary", o.verdict())
    }
    fn verify_ignores_whitespace_between_symbols() {
        let o = verify(&locked(SPEC_ONE)?, &["pass t =   {ok:false,error:  'QTY'}   "]);
        o.exit(0)?;
        observe("summary", o.verdict())
    }
    fn verify_keeps_space_between_words() {
        let o = verify(&locked(SPEC_ONE)?, &["pass t = { ok: false, error: 'Q TY' }"]);
        o.exit(1)?;
        observe("wrong", &o.line("WRONG")?)?;
        not_verified(&o)
    }
    fn verify_rejects_wrong_value() {
        let o = verify(&locked(SPEC_ONE)?, &["pass t = { ok: false, error: 'STOCK' }"]);
        o.exit(1)?;
        observe("wrong", &o.line("WRONG")?)?;
        observe("summary", o.verdict())
    }
    fn verify_rejects_missing_value() {
        let o = verify(&locked(SPEC_ONE)?, &["pass t"]);
        o.exit(1)?;
        observe("wrong", &o.line("WRONG")?)?;
        not_verified(&o)
    }
    fn verify_rejects_one_wrong_report_among_several() {
        let o = verify(
            &locked(SPEC_ONE)?,
            &["pass t = { ok: false, error: 'QTY' }", "pass t = { ok: true }"],
        );
        o.exit(1)?;
        observe("wrong", &o.line("WRONG")?)?;
        not_verified(&o)
    }
    fn verify_fail_line_still_fails() {
        let o = verify(&locked(SPEC_ONE)?, &["fail t: boom"]);
        o.exit(1)?;
        let failed = o.line("FAILED")?;
        ensure!(failed.contains(" t ") && failed.contains("boom"), "{failed}");
        o.out_lacks("WRONG")?;
        observe("failed", &failed)
    }

    // ------------------------------------------------- verify: labels
    fn verify_accepts_labelled_values() {
        let o = verify(&locked(SPEC_TWO)?, &["pass t total = 1800", "pass t cycles = 2"]);
        o.exit(0)?;
        observe("summary", o.verdict())
    }
    fn coupon_cycles_caught() {
        let o = verify(&locked(SPEC_TWO)?, &["pass t total = 1800", "pass t cycles = 1"]);
        o.exit(1)?;
        observe("wrong", &o.line("WRONG")?)?;
        not_verified(&o)
    }
    fn verify_rejects_missing_label() {
        let o = verify(&locked(SPEC_TWO)?, &["pass t total = 1800"]);
        o.exit(1)?;
        observe("wrong", &o.line("WRONG")?)
    }
    fn verify_rejects_unknown_label() {
        let o = verify(
            &locked(SPEC_TWO)?,
            &["pass t total = 1800", "pass t cycles = 2", "pass t tax = 5"],
        );
        o.exit(1)?;
        observe("wrong", &o.line("WRONG")?)
    }

    fn verify_label_of_a_sibling_isnt_unknown() {
        let p = locked(SPEC_RESOLVE)?;
        let o = verify(
            &p,
            &["pass found ok = false", "pass found code = 'NO_MATCH'", "pass none ok = false", "pass none code = 'NO_MATCH'"],
        );
        o.exit(1)?;
        let wrong: Vec<String> = o
            .lines_starting("WRONG")
            .iter()
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        observe("wrong", &crate::brief::list(wrong))
    }
    fn verify_label_of_a_sibling_passes() {
        let p = locked(SPEC_RESOLVE)?;
        let o = verify(
            &p,
            &[
                "pass found ok = true",
                "pass found version = '1.2.0'",
                "pass found code = null",
                "pass none ok = false",
                "pass none code = 'NO_MATCH'",
                "pass none version = null",
            ],
        );
        o.exit(0)?;
        observe("summary", o.verdict())
    }

    // ------------------------------------------------- verify: unchanged
    fn plain_results_still_verify() {
        let o = verify(&locked(SPEC_PLAIN)?, &["pass t"]);
        o.exit(0)?;
        observe("summary", o.verdict())
    }
    fn value_for_unchecked_test_fails() {
        let o = verify(&locked(SPEC_PLAIN)?, &["pass t = 1"]);
        o.exit(1)?;
        observe("wrong", &o.line("WRONG")?)
    }
    fn results_value_without_label_equals_is_an_error() {
        let o = verify(&locked(SPEC_TWO)?, &["pass t total"]);
        o.exit(1)?;
        observe("error", &o.line("error:")?)
    }

    // ------------------------------------------------- lock
    fn changing_expected_value_is_drift() {
        let p = locked(SPEC_ONE)?;
        p.edit("s.stoic", "QTY", "STOCK")?;
        let o = verify(&p, &["pass t = { ok: false, error: 'STOCK' }"]);
        o.exit(1)?;
        observe("drift", &o.line("DRIFT    test")?)
    }
    fn lock_value_edited_by_hand_drifts() {
        let p = locked(SPEC_FEE)?;
        p.edit("stoic.lock", "\"value\": \"44\"", "\"value\": \"45\"")?;
        let o = verify(&p, &["pass fee500 = 45"]);
        o.exit(1)?;
        observe("drift", &o.line("DRIFT")?)?;
        observe("wrong", &o.line("WRONG")?)
    }
    fn lock_value_deleted_by_hand_drifts() {
        let p = locked(SPEC_FEE)?;
        let mut lock = p.lock_json("stoic.lock")?;
        let removed = lock["tests"][0]
            .as_object_mut()
            .and_then(|t| t.remove("checks"));
        ensure!(removed.is_some(), "fee500 had no checks in the lock");
        p.write("stoic.lock", &serde_json::to_string_pretty(&lock).unwrap());
        let o = verify(&p, &["pass fee500 = 45"]);
        o.exit(1)?;
        observe("drift", &o.line("DRIFT")?)?;
        observe("wrong", &o.line("WRONG")?)
    }
    fn lock_value_edited_in_ref_drifts() {
        let p = holding(SPEC_FEE);
        p.git_init()?;
        p.stoic(&["lock", "s.stoic"]).exit(0)?;
        p.git_commit_all()?;
        p.edit("stoic.lock", "\"value\": \"44\"", "\"value\": \"45\"")?;
        p.git_commit_all()?;
        p.write("r.txt", "pass fee500 = 45\n");
        let o = p.stoic(&["verify", "r.txt", "--against", "HEAD"]);
        o.exit(1)?;
        observe("drift", &o.line("DRIFT")?)?;
        observe("wrong", &o.line("WRONG")?)
    }
    fn lock_lists_changed_value() {
        let p = locked(SPEC_FEE)?;
        p.edit("s.stoic", "\"44\"", "\"45\"")?;
        let o = p.stoic(&["lock", "s.stoic"]);
        o.exit(0)?;
        let lines = o.lines();
        same("the number of lines", lines.len(), 4)?;
        same("line 1", lines[0], "locked 1 test from 1 file(s) into stoic.lock")?;
        ensure!(lines[1].starts_with("  ~ fee500  test of `fee`"), "{lines:#?}");
        same("line 4", lines[3], "  tests: 1 changed, 0 only through their target, 0 added, 0 removed")?;
        observe("value", lines[2])
    }
    fn lock_lists_changed_labelled_values() {
        let p = locked(SPEC_TWO)?;
        p.edit("s.stoic", "\"1800\"", "\"1900\"")?;
        p.edit("s.stoic", "=>cycles=\"2\"", "=>tax=\"5\"")?;
        let o = p.stoic(&["lock", "s.stoic"]);
        o.exit(0)?;
        let lines = o.lines();
        let at = |i: usize| lines.get(i).copied().unwrap_or("");
        ensure!(at(1).starts_with("  ~ t  "), "{lines:#?}");
        ensure!(at(5).starts_with("  tests: "), "{lines:#?}");
        observe("total", at(2))?;
        observe("cycles", at(3))?;
        observe("tax", at(4))
    }
    fn lock_lists_value_put_back() {
        let p = locked(SPEC_FEE)?;
        p.edit("stoic.lock", "\"value\": \"44\"", "\"value\": \"45\"")?;
        let o = p.stoic(&["lock", "s.stoic"]);
        o.exit(0)?;
        let lines = o.lines();
        same("the number of lines", lines.len(), 2)?;
        same("line 1", lines[0], "locked 1 test from 1 file(s) into stoic.lock")?;
        observe("value", lines[1])
    }
    fn lock_lists_no_value_unchanged() {
        let p = locked(SPEC_ONE)?;
        p.edit("s.stoic", "{ ok: false, error: 'QTY' }", "{ok:false,error:'QTY'}")?;
        p.edit("s.stoic", "@call =>", "@call =>\"logged\" =>")?;
        let o = p.stoic(&["lock", "s.stoic"]);
        o.exit(0)?;
        ensure!(o.lines().iter().any(|l| l.starts_with("  ~ t  ")), "{}", o.stdout);
        o.out_lacks("value ")?;
        observe("tests", &o.line("tests:")?)?;
        observe("value_lines", &o.lines_starting("  value ").len().to_string())
    }
    fn verify_lists_changed_value() {
        let p = locked(SPEC_FEE)?;
        p.edit("s.stoic", "\"44\"", "\"45\"")?;
        let o = verify(&p, &["pass fee500 = 45"]);
        o.exit(1)?;
        observe("drift", &o.line("DRIFT    test")?)?;
        observe("value", &o.line("VALUE")?)
    }
    fn verify_against_lists_relocked_value() {
        let p = holding(SPEC_FEE);
        p.git_init()?;
        p.stoic(&["lock", "s.stoic"]).exit(0)?;
        p.git_commit_all()?;
        p.edit("s.stoic", "\"44\"", "\"45\"")?;
        p.stoic(&["lock", "s.stoic"]).exit(0)?;
        p.git_commit_all()?;
        p.write("r.txt", "pass fee500 = 45\n");
        let o = p.stoic(&["verify", "r.txt", "--against", "HEAD~1"]);
        o.exit(1)?;
        observe("value", &o.line("VALUE")?)?;
        o.drift_is(&[
            "DRIFT    s.stoic: the spec changed since it was locked",
            "DRIFT    test `fee500` changed since it was locked",
            "DRIFT    stoic.lock differs from HEAD~1: relocking needs review",
        ])
    }
    fn plain_hash_unchanged() {
        let hashes = locked(SPEC_PLAIN)?.hashes()?;
        let (_, hash, _) = hashes.first().ok_or("nothing is locked")?;
        observe("hash", hash)
    }
    fn lock_stores_expected_values() {
        let lock = locked(SPEC_TWO)?.lock_json("stoic.lock")?;
        same(
            "t's checks",
            lock["tests"][0]["checks"].clone(),
            serde_json::json!([
                { "label": "total", "value": "1800" },
                { "label": "cycles", "value": "2" },
            ]),
        )?;
        observe("checks", &lock["tests"][0]["checks"].to_string())
    }

    // ------------------------------------------------- compiler errors
    fn several_unlabelled_values_error() {
        let o = compile("<m:add @call />\n<test:t=add @call =>=\"1\" =>=\"2\" />\n");
        o.exit(1)?;
        observe("error", &o.line("error:")?)?;
        o.out_empty()
    }
    fn duplicate_label_error() {
        let o = compile("<m:add @call />\n<test:t=add @call =>a=\"1\" =>a=\"2\" />\n");
        o.exit(1)?;
        observe("error", &o.line("error:")?)
    }
    fn negated_value_error() {
        let o = compile("<m:add @call />\n<test:t=add @call =>!=\"1\" />\n");
        o.exit(1)?;
        observe("error", &o.line("error:")?)
    }

    // ------------------------------------------------- how values read
    fn tests_summary_shows_exact_value() {
        let o = holding(SPEC_ONE).stoic(&["tests", "s.stoic"]);
        o.exit(0)?;
        observe("line", &o.line("t ")?)
    }
    fn tests_summary_shows_labels() {
        let o = holding(SPEC_TWO).stoic(&["tests", "s.stoic"]);
        o.exit(0)?;
        observe("line", &o.line("t ")?)
    }
    fn prose_shows_exact_value() {
        let o = compile(SPEC_ONE);
        o.exit(0)?;
        observe("line", &o.line("A test `t`")?)
    }
    fn brief_adds_contract_rule() {
        let rules = rules(SPEC_ONE)?;
        same("the number of rules", rules.len(), 6)?;
        ensure!(rules[3].starts_with("4. **Report checked values.**"), "{rules:#?}");
        ensure!(rules[3].contains("pass ID = observed"), "{}", rules[3]);
        ensure!(rules[3].contains("verify compares it"), "{}", rules[3]);
        ensure!(rules[4].starts_with("5. **`stoic verify` must pass**"), "{rules:#?}");
        ensure!(rules[5].starts_with("6. **Never edit"), "{rules:#?}");
        observe("heads", &heads(&rules))
    }
    fn brief_without_values_keeps_five_rules() {
        let rules = rules(SPEC_PLAIN)?;
        same("the number of rules", rules.len(), 5)?;
        ensure!(!rules.iter().any(|r| r.contains("Report checked values")), "{rules:#?}");
        observe("heads", &heads(&rules))
    }
    fn fmt_writes_values_compactly() {
        let o = Project::new().stoic_stdin(
            &["fmt", "-"],
            "<test:t=add @call =>  total = \"1800\" =>cycles= '2' />\n",
        );
        o.exit(0)?;
        observe("line", &o.stdout)
    }

    // ------------------------------------------------- with other features
    fn or_value_checked_compiles() {
        let o = compile(SPEC_OR);
        o.exit(0)?;
        observe("field", &o.line("A m `f`")?)?;
        observe("line", &o.line("A test `t`")?)
    }
    fn or_value_checked_verifies() {
        let o = verify(&locked(SPEC_OR)?, &["pass t d = null"]);
        o.exit(0)?;
        observe("summary", o.verdict())
    }
    fn or_value_checked_wrong() {
        let o = verify(&locked(SPEC_OR)?, &["pass t d = 0"]);
        o.exit(1)?;
        observe("wrong", &o.line("WRONG")?)?;
        not_verified(&o)
    }
    fn or_value_checked_drifts_without_it() {
        let p = locked(SPEC_OR)?;
        p.edit("s.stoic", ", |null", "")?;
        let o = verify(&p, &["pass t d = null"]);
        o.exit(1)?;
        observe("drift", &o.line("DRIFT    test")?)?;
        o.out_lacks("WRONG")
    }
    fn brief_checked_contract_in_full() {
        let rules = rules(SPEC_ONE)?;
        observe("rule_4", rules.get(3).ok_or("no rule 4")?)?;
        observe("rule_6", rules.get(5).ok_or("no rule 6")?)?;
        ensure!(!rules.iter().any(|r| r.contains("stop and ask a human")), "{rules:#?}");
        Ok(())
    }

    // ------------------------------------------------- example verdicts
    fn verify_example_verdicts_match() {
        let o = verify(
            &locked(SPEC_VERDICT)?,
            &["pass add_qty_accepts_1 = { ok: true }", "pass add_qty_rejects_0 = { ok: false, error: 'QTY' }"],
        );
        o.exit(0)?;
        observe("summary", o.verdict())
    }
    fn verify_example_flip_is_wrong() {
        let o = verify(
            &locked(SPEC_VERDICT)?,
            &["pass add_qty_accepts_1 = { ok: true }", "pass add_qty_rejects_0 = { ok: true }"],
        );
        o.exit(1)?;
        observe("wrong", &o.line("WRONG")?)?;
        not_verified(&o)
    }
    fn verify_example_value_missing() {
        let o = verify(
            &locked(SPEC_VERDICT)?,
            &["pass add_qty_accepts_1 = { ok: true }", "pass add_qty_rejects_0"],
        );
        o.exit(1)?;
        observe("wrong", &o.line("WRONG")?)
    }
    fn verify_examples_without_verdict_counted_apart() {
        let spec = "<m:add #qty(>=1, +=1, -=0, -=>=\"QTY\") @call />\n";
        let o = verify(&locked(spec)?, &["pass add_qty_accepts_1", "pass add_qty_rejects_0 = QTY"]);
        o.exit(0)?;
        observe("summary", o.verdict())
    }
    fn lock_stores_example_checks() {
        let lock = locked(SPEC_VERDICT)?.lock_json("stoic.lock")?;
        let tests = lock["tests"].as_array().ok_or("no tests")?;
        let t = tests
            .iter()
            .find(|t| t["id"] == "add_qty_rejects_0")
            .ok_or("no add_qty_rejects_0 in the lock")?;
        observe("checks", &serde_json::to_string(&t["checks"]).map_err(|e| e.to_string())?)
    }
    fn lock_example_verdict_is_own_change() {
        let p = locked(SPEC_VERDICT)?;
        p.write("s.stoic", &SPEC_VERDICT.replace("'QTY'", "'QUANTITY'"));
        let o = p.stoic(&["lock", "s.stoic"]);
        o.exit(0)?;
        o.out_lacks("add_qty_accepts_1")?;
        observe("changed", &o.line("~ add_qty_rejects_0")?)?;
        observe("value", &o.line("value add_qty_rejects_0")?)
    }
    fn brief_lists_example_verdicts() {
        let o = holding(SPEC_VERDICT).stoic(&["brief", "s.stoic", "--no-against"]);
        o.exit(0)?;
        observe("head", &o.line("- `add.qty`")?)?;
        observe("rejected", &o.line("- `add_qty_rejects_0`")?)?;
        let rule = o.line("4. ")?;
        let bold = rule.find(".**").map_or(rule.as_str(), |i| &rule[..i + 3]);
        observe("rule", bold)
    }
}
