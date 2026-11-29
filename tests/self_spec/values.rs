//! The tests `spec/values.stoic` defines: checked values compared as Stoic
//! values, and as text when either side isn't one.

use crate::support::{Project, Run, observe};

/// "a lock of E".
fn lock_of(expected: &str) -> Result<Project, String> {
    let p = Project::new();
    p.write("s.stoic", &spec(expected));
    p.stoic(&["lock", "s.stoic"]).exit(0)?;
    Ok(p)
}

/// s.stoic checking `expected`, escaped as a Stoic attribute needs.
fn spec(expected: &str) -> String {
    let escaped = expected.replace('\\', "\\\\").replace('"', "\\\"");
    format!("<m:f @call />\n<test:t=f @call =>=\"{escaped}\" />\n")
}

/// "observing O".
fn observing(p: &Project, observed: &str) -> Run {
    p.write("r.txt", &format!("pass t = {observed}\n"));
    p.stoic(&["verify", "r.txt"])
}

/// "the WRONG line".
fn wrong(o: &Run) -> Result<String, String> {
    let line = o.line("WRONG")?;
    Ok(format!("WRONG {}", line["WRONG".len()..].trim_start()))
}

/// Each of `observed` verifies (`ok`) or doesn't, in turn; the exit codes
/// they gave, as a Stoic array (`[0, 0]`).
fn each(p: &Project, observed: &[&str], ok: bool) -> Result<String, String> {
    let mut codes = Vec::new();
    for v in observed {
        let o = observing(p, v);
        o.exit(if ok { 0 } else { 1 })
            .map_err(|e| format!("observing {v}: {e}"))?;
        codes.push(o.code_value());
    }
    Ok(format!("[{}]", codes.join(", ")))
}

spec_tests! {
    // ------------------------------------------------- numbers
    fn value_number_by_value() {
        let p = lock_of("1.50")?;
        each(&p, &["1.5", "1.500"], true)?;
        let o = observing(&p, "1.50");
        o.exit(0)?;
        observe("summary", o.verdict())
    }
    fn value_negative_zero_is_zero() {
        observe("exits", &each(&lock_of("0")?, &["-0", "-0.0", "0.000"], true)?)
    }
    fn value_number_isnt_text() {
        let o = observing(&lock_of("1800")?, "'1800'");
        o.exit(1)?;
        observe("wrong", &wrong(&o)?)
    }
    fn value_number_wrong_canonical() {
        let o = observing(&lock_of("44.0")?, "45.00");
        o.exit(1)?;
        observe("wrong", &wrong(&o)?)
    }

    // ------------------------------------------------- strings
    fn value_either_quote() {
        let p = lock_of(r"'it\'s'")?;
        observe("exits", &each(&p, &[r#""it's""#, r"'it\u0027s'", r#""it\'s""#], true)?)
    }
    fn value_string_escapes() {
        let p = lock_of(r#""a\tb\nc \\ \u00e9""#)?;
        observe("exits", &each(&p, &[r"'a\tb\nc \\ é'", r"'a\u0009b\u000ac \\ \u00E9'"], true)?)
    }
    fn value_string_canonical() {
        let o = observing(&lock_of(r#""say \"hi\"\u0007""#)?, "'say hi'");
        o.exit(1)?;
        observe("wrong", &wrong(&o)?)
    }
    fn value_string_case_and_spaces() {
        let p = lock_of("'QTY'")?;
        each(&p, &["'qty'"], false)?;
        let o = observing(&p, "'Q TY'");
        o.exit(1)?;
        observe("wrong", &wrong(&o)?)
    }

    // ------------------------------------------------- arrays and objects
    fn value_object_key_order() {
        let p = lock_of("{ ok: false, error: 'QTY' }")?;
        observe("exits", &each(&p, &[r#"{"error":"QTY","ok":false}"#, r#"{  ok : false , 'error' : "QTY" }"#], true)?)
    }
    fn value_object_wrong_value() {
        let o = observing(
            &lock_of("{ ok: false, error: 'QTY' }")?,
            r#"{"error":"STOCK","ok":false}"#,
        );
        o.exit(1)?;
        observe("wrong", &wrong(&o)?)?;
        observe("summary", o.verdict())
    }
    fn value_nested_path() {
        let o = observing(
            &lock_of("{ items: [{ sku: 'a', qty: 1 }, { sku: 'b', qty: 2 }] }")?,
            "{items:[{sku:'a',qty:1},{sku:'b',qty:3}]}",
        );
        o.exit(1)?;
        observe("wrong", &wrong(&o)?)
    }
    fn value_key_missing_or_extra() {
        let p = lock_of("{ ok: true, id: 7 }")?;
        let o = observing(&p, "{ ok: true }");
        o.exit(1)?;
        observe("missing", &wrong(&o)?)?;
        let o = observing(&p, "{ debug: null, ok: true, id: 7 }");
        o.exit(1)?;
        observe("extra", &wrong(&o)?)
    }
    fn value_array_length_and_order() {
        let p = lock_of("[1, 2, 3]")?;
        let o = observing(&p, "[1, 2]");
        o.exit(1)?;
        observe("shorter", &wrong(&o)?)?;
        let o = observing(&p, "[1, 3, 2]");
        o.exit(1)?;
        observe("reordered", &wrong(&o)?)
    }
    fn value_quoted_key_path() {
        let p = lock_of(r#"{ 'two words': 1, "名前": 'ada' }"#)?;
        let o = observing(&p, "{ 'two words': 2, 名前: 'ada' }");
        o.exit(1)?;
        observe("space", &wrong(&o)?)?;
        let o = observing(&p, r#"{ "two words": 1, 名前: 'bob' }"#);
        o.exit(1)?;
        observe("unicode", &wrong(&o)?)
    }
    fn value_differ_as_a_whole() {
        let o = observing(&lock_of("[1]")?, "{ '0': 1 }");
        o.exit(1)?;
        let line = wrong(&o)?;
        ensure!(!line.contains("(at "), "{line}");
        observe("wrong", &line)
    }

    // ------------------------------------------------- text that isn't a value
    fn value_not_a_value_is_text() {
        let p = lock_of("saved 3  items")?;
        each(&p, &["saved 3 items"], true)?;
        let o = observing(&p, "saved 4 items");
        o.exit(1)?;
        observe("wrong", &wrong(&o)?)
    }
    fn value_one_side_text_says_so() {
        let o = observing(&lock_of("QTY")?, "'QTY'");
        o.exit(1)?;
        observe("wrong", &wrong(&o)?)
    }
    fn value_what_isnt_a_value() {
        let p = lock_of("1")?;
        let note = "(the observed value isn't a Stoic value, so they were compared as text)";
        for v in [
            "+1", "1e0", ".5", "1.", "01", "NaN", "[1,]", "{a:1,a:1}", r"'a\x41'", r"'\ud800'",
            "\"open", "1 2",
        ] {
            let o = observing(&p, v);
            o.exit(1).map_err(|e| format!("observing {v}: {e}"))?;
            let line = wrong(&o)?;
            ensure!(line.ends_with(note), "observing {v}: {line}");
        }
        observe("wrong", &wrong(&observing(&p, "1e0"))?)
    }
    fn value_nothing_observed() {
        let p = lock_of(r#"{ok:false,error:"QTY"}"#)?;
        p.write("r.txt", "pass t\n");
        let o = p.stoic(&["verify", "r.txt"]);
        o.exit(1)?;
        observe("wrong", &wrong(&o)?)
    }


    // ------------------------------------------------- relocking
    fn value_relock_same_value_unlisted() {
        let p = lock_of("{ ok: false, error: 'QTY' }")?;
        p.write("s.stoic", &spec(r#"{"error": "QTY", "ok": false}"#));
        let o = p.stoic(&["lock", "s.stoic"]);
        o.exit(0)?;
        o.out_has("\n  ~ t  ")?;
        o.out_lacks("value ")?;
        p.write("s.stoic", &spec("{ ok: false, error: 'STOCK' }"));
        let o = p.stoic(&["lock", "s.stoic"]);
        o.exit(0)?;
        observe("value", &o.line("value ")?)
    }
}
