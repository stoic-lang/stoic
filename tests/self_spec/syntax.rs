//! The tests `spec/syntax.stoic` defines: what compiles, what errors, test
//! IDs and summaries, examples and their given steps, kept comments.

use crate::support::{self, Project, R, Run, observe, same};

/// `compiling S`: `stoic -` with S and a newline on stdin, plus `extra` args.
fn compile_with(src: &str, extra: &[&str]) -> Run {
    let mut args = vec!["-"];
    args.extend(extra);
    Project::new().stoic_stdin(&args, &format!("{src}\n"))
}

fn compile(src: &str) -> Run {
    compile_with(src, &[])
}

/// `stoic` with no arguments in `p`, its stdin a pseudo-terminal that
/// script(1) gives it, whose own input ends at once: stdout with the
/// terminal's `\r` and echoed control characters dropped, or `None` when it
/// hasn't exited within 10 seconds (it is then killed).
fn bare_on_a_terminal(p: &Project) -> Option<String> {
    let mut c = support::command("script");
    if cfg!(target_os = "linux") {
        c.args(["-qec", &format!("'{}'", support::bin()), "/dev/null"]);
    } else {
        c.args(["-q", "/dev/null", support::bin()]);
    }
    let mut child = c
        .current_dir(&p.dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("run script");
    let exited = support::wait_for(std::time::Duration::from_secs(10), || {
        child.try_wait().ok().flatten().is_some()
    });
    if !exited {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    let mut out = String::new();
    std::io::Read::read_to_string(child.stdout.as_mut()?, &mut out).ok()?;
    Some(
        out.chars()
            .filter(|c| *c == '\n' || !c.is_control())
            .collect(),
    )
}

/// `listing S`: `stoic tests a.stoic` with a.stoic holding S.
fn listing(spec: &str) -> Run {
    Project::with_a(&format!("{spec}\n")).stoic(&["tests", "a.stoic"])
}

/// `lists ID — SUMMARY`: a line of two spaces, ID, two or more spaces, SUMMARY.
fn lists(run: &Run, id: &str, summary: &str) -> R {
    let found = run.stdout.lines().any(|l| {
        l.strip_prefix("  ")
            .and_then(|l| l.strip_prefix(id))
            .is_some_and(|rest| rest.starts_with("  ") && rest.trim_start() == summary)
    });
    ensure!(found, "no line lists {id} — {summary}\n{}", run.stdout);
    Ok(())
}

/// The IDs a listing lists, in order.
fn ids(run: &Run) -> Vec<String> {
    run.stdout
        .lines()
        .filter_map(|l| l.strip_prefix("  "))
        .filter_map(|l| l.split("  ").next())
        .map(str::to_string)
        .collect()
}

/// `s` as a Stoic string: single-quoted, escaping the backslash, the
/// single quote, newline, tab and other control characters.
fn string(s: &str) -> String {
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

/// `items` as a Stoic array of strings.
fn array<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> String {
    let items: Vec<String> = items.into_iter().map(|s| string(s.as_ref())).collect();
    format!("[{}]", items.join(", "))
}

/// A run's stdout, as a Stoic array of its lines.
fn stdout_lines(o: &Run) -> String {
    array(o.stdout.lines())
}

/// The `error:` lines of a run's stderr, sorted (their order is left
/// open), joined by ` | `.
fn errors(o: &Run) -> String {
    let mut lines: Vec<&str> = o
        .stderr
        .lines()
        .filter(|l| l.starts_with("error:"))
        .collect();
    lines.sort();
    lines.join(" | ")
}

/// A value as compact JSON, which is a Stoic value too.
fn json(v: &serde_json::Value) -> Result<String, String> {
    serde_json::to_string(v).map_err(|e| e.to_string())
}

/// The summaries a listing lists (each test line after its ID), in order.
fn summaries(run: &Run) -> String {
    array(
        run.stdout
            .lines()
            .filter_map(|l| l.strip_prefix("  "))
            .filter_map(|l| l.split_once("  "))
            .map(|(_, s)| s.trim_start()),
    )
}

/// What compiling S did, as every `compile.source` example reports it:
/// `{ exit: N, errors: N, stdout_empty: B }` for an accepted one.
fn accepted(o: &Run) -> String {
    let errors = o.stderr.lines().filter(|l| l.starts_with("error:")).count();
    format!(
        "{{ exit: {}, errors: {errors}, stdout_empty: {} }}",
        o.code_value(),
        o.stdout.trim().is_empty()
    )
}

/// `compile.source` accepts S: exit 0, prose on stdout, no error.
fn accepts(src: &str) -> R {
    let o = compile(src);
    o.exit(0)?;
    o.err_lacks("error:")?;
    ensure!(!o.stdout.trim().is_empty(), "no prose for {src}");
    observe("", &accepted(&o))
}

/// `compile.source` rejects S: exit 1, an error, nothing on stdout. It
/// reports `{ exit: N, errors: N, stdout: '…' }`.
fn rejects(src: &str) -> R {
    let o = compile(src);
    o.exit(1)?;
    o.err_has("error:")?;
    o.out_empty()?;
    let errors = o.stderr.lines().filter(|l| l.starts_with("error:")).count();
    observe(
        "",
        &format!(
            "{{ exit: {}, errors: {errors}, stdout: {} }}",
            o.code_value(),
            string(&o.stdout)
        ),
    )
}

/// S compiles to nothing but `error` (exit 1, nothing on stdout); the
/// test reports its `error:` lines as `errors`.
fn errors_with(src: &str, error: &str) -> R {
    let o = compile(src);
    o.err_has(error)?;
    o.exit(1)?;
    o.out_empty()?;
    observe("errors", &errors(&o))
}

spec_tests! {
    fn compile_source_accepts_a_clk_swipe_left() {
        accepts("<a @clk @swipe_left @* />")
    }
    fn compile_source_accepts_a_c_x_c_go() {
        accepts("<a <!-- c -->:x @<!-- c -->go />")
    }
    fn compile_source_accepts_f_f_u_3_12() {
        accepts("<f:f #u(>=3, +\"12\") />")
    }
    fn compile_source_accepts_f_f_u_1_1_1() {
        accepts("<f:f #u(>=1, -=-1, +\"-1\") />")
    }
    fn compile_source_accepts_f_f_u_1_1e3_infinity_infinity_null_nan() {
        accepts("<f:f #u(>=1, +=1e3, +=Infinity, -=-Infinity, -=null, -=NaN) />")
    }
    fn compile_source_accepts_f_f_u_1_1() {
        accepts("<f:f #u(!\"1\", +=1) />")
    }
    fn compile_source_accepts_f_f_name_3_a_trimmed() {
        accepts("<f:f #name(>=3, -\"  a  \")->\"trimmed\" />")
    }
    fn compile_source_rejects_button_x() {
        rejects("<button \"x\" />")
    }
    fn compile_source_rejects_a_b() {
        rejects("<a></b>")
    }
    fn compile_source_rejects_a_n_10_5() {
        rejects("<a #n(>10, <5) />")
    }
    fn compile_source_accepts_f_f_n_5_5_5() {
        accepts("<f:f #n(>=5, <=5, +=5) />")
    }
    fn compile_source_accepts_f_f_n_5_6_5_5_abcdef() {
        accepts("<f:f #n(>5, <6, +\"5.5\", -\"abcdef\") />")
    }
    fn compile_source_accepts_f_f_n_0_0_5_1() {
        accepts("<f:f #n(<0, +=-0.5, +\"-1\") />")
    }
    fn compile_source_accepts_f_f_n_4294967295_5e9() {
        accepts("<f:f #n(>4294967295, +=5e9) />")
    }
    fn compile_source_rejects_f_f_n_5_5() {
        rejects("<f:f #n(>5, <5) />")
    }
    fn compile_source_rejects_f_f_n_5_5_482e76() {
        rejects("<f:f #n(>=5, <5) />")
    }
    fn compile_source_rejects_f_f_n_5_5_7d27c2() {
        rejects("<f:f #n(>5, <=5) />")
    }
    fn compile_source_rejects_f_f_n_5_5_26c3e1() {
        rejects("<f:f #n(=5, >5) />")
    }
    fn compile_source_rejects_a_x_b_y() {
        rejects("<a:x /><b->y />")
    }
    fn compile_source_rejects_a_x_x() {
        rejects("<a:x->x />")
    }
    fn compile_source_rejects_a_x_a_x() {
        rejects("<a:x /><a:x />")
    }
    fn compile_source_rejects_form_email_w_email() {
        rejects("<form #email\"w\"!(\"email\") />")
    }
    fn compile_source_rejects_f_f_u_3_1e1() {
        rejects("<f:f #u(>=3, -\"1e1\") />")
    }
    fn compile_source_rejects_f_f_u_true() {
        rejects("<f:f #u(!\" \", -=true) />")
    }

    fn syn_prose_default() {
        let o = compile("<button @click=\"increment\" @* />");
        o.out_is(&["A button that does \"increment\" on click, and also handles every other event."])?;
        o.exit(0)?;
        o.err_empty()?;
        observe("stdout", &stdout_lines(&o))
    }
    fn syn_format_spec() {
        let o = compile_with("<form:f #u(>=3, +\"ada\", -\"x\") @go />", &["--format", "spec"]);
        o.out_is(&[
            "- form `f`",
            "  - events",
            "    - go: handled",
            "  - fields",
            "    - u",
            "      - limits: >= 3",
            "      - accepts: \"ada\"",
            "      - rejects: \"x\"",
        ])?;
        o.exit(0)?;
        observe("stdout", &stdout_lines(&o))
    }
    fn syn_format_json() {
        let o = compile_with("<a:x @go=\"do it\" />", &["--format", "json"]);
        same(
            "the json",
            o.json()?,
            serde_json::json!({"elements": [{"tag": "a", "name": "x", "events": [{"name": "go", "handler": "do it"}]}]}),
        )?;
        o.exit(0)?;
        observe("json", &json(&o.json()?)?)
    }
    fn syn_file_or_stdin() {
        let src = "<a:x @go />\n<b";
        let p = Project::with_a(src);
        let file = p.stoic(&["a.stoic"]);
        let stdin = p.stoic_stdin(&["-"], src);
        for o in [&file, &stdin] {
            o.out_is(&["An a `x` that handles go.", "A b."])?;
            o.exit(0)?;
        }
        file.err_has("a.stoic:2:2")?;
        stdin.err_has("<stdin>:2:2")?;
        observe("stdout", &stdout_lines(&file))?;
        observe("stdin_stdout", &stdout_lines(&stdin))?;
        // Each run's first diagnostic location: ` --> PATH:LINE:COL`.
        let at = |o: &Run| o.line("-->").map(|l| l["-->".len()..].trim().to_string());
        observe("locations", &array([at(&file)?, at(&stdin)?]))
    }
    fn syn_bare_on_a_terminal() {
        let p = Project::new();
        let usage = p.stoic(&["--help"]).stdout;
        let first = usage.lines().next().unwrap_or_default();
        let terminal = bare_on_a_terminal(&p).ok_or("bare stoic still waits on a terminal")?;
        // After what the terminal echoed of its input ending (`^D`, on macOS).
        let line = terminal
            .lines()
            .find_map(|l| l.find("stoic: ").map(|i| &l[i..]))
            .unwrap_or_default();
        observe("terminal", line)?;
        same("the usage's first line", line, first)?;
        ensure!(
            terminal.contains(usage.lines().last().unwrap_or_default()),
            "not the whole usage:\n{terminal}"
        );
        let piped = p.stoic_stdin(&[], "<a />\n");
        piped.exit(0)?;
        observe("piped", &stdout_lines(&piped))?;
        piped.out_is(&["An a."])
    }
    fn syn_unclosed_warns() {
        let o = compile("<a>");
        o.err_has("warning: missing `</a>`; assuming it ends at the end of the file")?;
        o.out_is(&["An a."])?;
        o.exit(0)?;
        observe("warning", &o.line("warning:")?)?;
        observe("stdout", &stdout_lines(&o))
    }
    fn syn_twice_warns() {
        let o = compile("<a @go @go #x #x />");
        o.err_has("warning: `@go` is split in two; write it once as `@go`")?;
        o.err_has("warning: `#x` is declared more than once")?;
        o.exit(0)?;
        let mut warnings: Vec<&str> = o.stderr.lines().filter(|l| l.starts_with("warning:")).collect();
        warnings.sort();
        observe("warnings", &warnings.join(" | "))
    }
    fn syn_missing_file() {
        let p = Project::with_a("<button->nofile.like />\n");
        let o = p.stoic(&["a.stoic"]);
        o.err_has("error: can't find `nofile.stoic` (expected at ./nofile.stoic)")?;
        o.exit(1)?;
        o.out_empty()?;
        observe("errors", &errors(&o))
    }
    fn syn_reuse_chain_limit() {
        let mut text = String::from("<m:a0 @go />\n");
        for n in 1..=257 {
            text.push_str(&format!("<m:a{n}->a{} />\n", n - 1));
        }
        let p = Project::with_a(&text);
        let long = p.stoic(&["a.stoic"]);
        let line = long
            .stderr
            .lines()
            .find_map(|l| l.trim().strip_prefix("--> a.stoic:"))
            .and_then(|l| l.split(':').next())
            .unwrap_or_default()
            .to_string();
        let without_last = text.lines().take(257).collect::<Vec<_>>().join("\n") + "\n";
        p.write("a.stoic", &without_last);
        let short = p.stoic(&["a.stoic"]);
        observe("errors", &errors(&long))?;
        observe("line", &line)?;
        observe("exits", &format!("[{}, {}]", long.code.unwrap_or(-1), short.code.unwrap_or(-1)))
    }
    fn syn_reuse_across_files() {
        let p = Project::new();
        p.write(
            "ui/buttons.stoic",
            "<button:primary @~+click @~hover />\n<button:like->primary @click=\"like post\" #count(sort) />\n",
        );
        p.write(
            "a.stoic",
            "<button->ui.buttons.like />\n<button:share->ui.buttons.primary @click=\"share post\" />\n",
        );
        let o = p.stoic(&["a.stoic"]);
        o.out_is(&[
            "A button (like `ui.buttons.like`) that does \"like post\" on click, with a quick animation, and has an animation on hover. Field `count` supports `sort`.",
            "A button `share` (like `ui.buttons.primary`) that does \"share post\" on click, with a quick animation, and has an animation on hover.",
        ])?;
        o.exit(0)?;
        observe("stdout", &stdout_lines(&o))
    }
    fn syn_other_file_problem_warns() {
        let p = Project::new();
        p.write("other.stoic", "<button:primary @~+click />\n<x></y>\n");
        p.write("a.stoic", "<button->other.primary />\n");
        let o = p.stoic(&["a.stoic"]);
        o.err_has("warning: `other.primary` has problems in other.stoic: mismatched closing tag: expected `</x>`, found `</y>`")?;
        o.out_is(&["A button (like `other.primary`) that has a quick animation on click."])?;
        o.exit(0)?;
        observe("warning", &o.line("warning:")?)?;
        observe("stdout", &stdout_lines(&o))
    }
    fn syn_removal() {
        let o = compile(
            "<service:api=container #image=\"ghcr.io/acme/api\" #database=db.users @deploy=\"roll out one zone at a time\" @crash=\"restart and page oncall\" />\n<service:worker->api #-database @-crash #replicas(>=1) />",
        );
        same(
            "the second line",
            o.lines().get(1).copied(),
            Some("A service `worker` (like `api`) bound to `container` that does \"roll out one zone at a time\" on deploy. Field `image` is `ghcr.io/acme/api`. Field `replicas` must be at least 1."),
        )?;
        o.exit(0)?;
        observe("second_line", o.lines().get(1).copied().unwrap_or(""))
    }
    fn syn_removal_unknown() {
        errors_with(
            "<service:api #image=\"x\" #database=db />\n<service:worker->api #-databse />",
            "error: `api` has no field `databse` to remove (fields: image, database)",
        )
    }
    fn syn_removal_and_redefined() {
        errors_with(
            "<service:api #image=\"x\" #database=db />\n<service:worker->api #-database #database=\"y\" />",
            "error: `#-database` and `#database` on the same element; drop one",
        )
    }
    fn syn_removal_needs_reuse() {
        errors_with(
            "<service:api #image=\"x\" />\n<service:worker #-image />",
            "error: `#-image` only makes sense on an element that reuses another with `->`",
        )
    }
    fn syn_removal_of_inherited() {
        errors_with(
            "<s:api #a #b->a />\n<s:w->api #-a />",
            "error: `#-a` removes `a`, which `b` inherits from; remove it too, or keep `a`",
        )
    }
    fn syn_strictness() {
        let o = compile(
            "<form:profile #email!\"work only\"(\"email\") #bio?(<=500) #name(>=1)\n  @submit!=\"save profile\" @~hover? />\n<form!:payment #amount(>0) #note?(<=140) @submit=\"charge card\" />",
        );
        o.out_is(&[
            "A form `profile` that does \"save profile\" on submit (strict) and has an animation on hover (can bend). Field `email` (\"work only\") must strictly match \"email\". Field `bio` should be at most 500 (can bend). Field `name` must be at least 1.",
            "A form `payment` (strict) that does \"charge card\" on submit. Field `amount` must strictly be more than 0. Field `note` should be at most 140 (can bend).",
        ])?;
        o.exit(0)?;
        observe("stdout", &stdout_lines(&o))
    }
    fn syn_bent_examples_still_checked() {
        errors_with(
            "<f:f #bio?(<=5, +\"toolongvalue\") />",
            "error: example +\"toolongvalue\" breaks `bio`'s rule `<= 5`",
        )
    }
    fn syn_decimal_between_limits() {
        let o = compile("<f:f #n(>5, <6, +=5.5) />");
        o.err_lacks("contradict")?;
        o.exit(0)?;
        observe("exit", &o.code_value())?;
        observe("stdout", &stdout_lines(&o))
    }
    fn syn_contradiction_quotes_limits() {
        let mut seen = Vec::new();
        for (src, error) in [
            (
                "<f:f #n(>10, <5) />",
                "error: the limits on `n` contradict each other: nothing is both more than 10 and less than 5",
            ),
            (
                "<f:f #n(>=5, <5) />",
                "error: the limits on `n` contradict each other: nothing is both at least 5 and less than 5",
            ),
            (
                "<f:f #a(>5) #b(<=5)->a />",
                "error: the limits on `b` contradict the ones it inherits from `a`: nothing is both more than 5 and at most 5",
            ),
        ] {
            let o = compile(src);
            o.err_has(error)?;
            o.exit(1)?;
            seen.push(errors(&o));
        }
        observe("errors", &seen.join(" | "))
    }
    fn syn_contradiction_text_only() {
        let o = compile("<f:f #n(>5, <6, +\"abcdef\") />");
        o.err_has("error: example +\"abcdef\" breaks `n`'s rule `< 6`")?;
        o.exit(1)?;
        o.err_lacks("contradict")?;
        observe("errors", &errors(&o))
    }
    fn syn_decimal_limit() {
        let o = compile("<f:f #n(>5.5, <5.6) />");
        o.err_has("error: limits are whole numbers, so `>5.5` isn't one; say it in words instead, like \"more than 5.5\"")?;
        o.err_has("error: limits are whole numbers, so `<5.6` isn't one; say it in words instead, like \"less than 5.6\"")?;
        let errors = o.stderr.lines().filter(|l| l.starts_with("error:")).count();
        same("the number of errors", errors, 2)?;
        o.exit(1)?;
        observe("errors", &self::errors(&o))
    }
    fn syn_limit_too_large() {
        let o = compile("<f:f #n(>99999999999) />");
        o.err_has("error: `>99999999999` is too large: limits go up to 4294967295")?;
        let errors = o.stderr.lines().filter(|l| l.starts_with("error:")).count();
        same("the number of errors", errors, 1)?;
        o.exit(1)?;
        observe("errors", &self::errors(&o))
    }
    fn syn_given_outside_test() {
        errors_with("<a ^\"step\" />", "error: `^` (a given step) only makes sense on a test element")
    }
    fn syn_literal_spaced() {
        errors_with(
            "<f:f #u(+= 1) />",
            "error: expected a value right after `+=`, like `+=1.5`, `+=-1` or `+=null`",
        )
    }
    fn syn_literal_not_a_value() {
        errors_with(
            "<f:f #u(+=abc) />",
            "error: `+=abc` isn't a value: write a number (`1`, `-1.5`, `1e3`) or `true`, `false`, `null`, `NaN` or `Infinity`, or quote text: `+\"abc\"`",
        )
    }
    fn syn_literal_quoted() {
        errors_with(
            "<f:f #u(+=\"1\") />",
            "error: `+=` takes a bare value; for the text \"1\", write `+\"1\"`",
        )
    }
    fn syn_example_breaks_rule() {
        errors_with("<f:f #u(!\" \", +\"a b\") />", "error: example +\"a b\" breaks `u`'s rule `!\" \"`")
    }
    fn syn_nothing_rejects() {
        errors_with(
            "<f:f #u(-\"fine\") />",
            "error: nothing in `u`'s rules rejects \"fine\"; add a rule it breaks, or a quoted rule or note that explains why",
        )
    }
    fn syn_transform_warns() {
        let o = compile("<f:f #u(!\" \", +\"  ada  \")->\"trimmed\" />");
        o.err_has("warning: +\"  ada  \" breaks `!\" \"` as written; fine if `trimmed` makes it valid")?;
        o.exit(0)?;
        observe("warning", &o.line("warning: +")?)
    }
    fn syn_test_needs_must_not() {
        errors_with(
            "<f:f #u(>=3) @go />\n<test:t=f #u=\"x\" @go =>\"ok\" />",
            "error: `u` = \"x\" breaks `>= 3`, so test `t` must say what must not happen: add `=>!\"…\"`",
        )
    }
    fn syn_test_unnamed() {
        errors_with(
            "<f:f @go />\n<test=f @go =>\"ok\" />",
            "error: a test needs a name, which becomes its ID: `<test:my_test=…>`",
        )
    }
    fn syn_test_unbound() {
        errors_with(
            "<test:t @go =>\"x\" />",
            "error: a test is bound to what it tests: `<test:t=signup …>`",
        )
    }
    fn syn_test_one_action() {
        errors_with("<f:f @go @stop />\n<test:t=f @go @stop =>\"ok\" />", "error: a test has exactly one action")
    }
    fn syn_test_needs_action() {
        errors_with("<f:f @go />\n<test:t=f =>\"x\" />", "error: test `t` needs one action, like `@submit`")
    }
    fn syn_test_unknown_target() {
        errors_with("<f:f @go />\n<test:t=g @go =>\"ok\" />", "error: no element named `g` to test")
    }
    fn syn_test_unknown_field() {
        errors_with(
            "<f:f #u @go />\n<test:t=f #zz=\"1\" @go =>\"ok\" />",
            "error: `f` has no field `zz` (fields: u)",
        )
    }
    fn syn_test_unknown_event() {
        errors_with("<f:f @go />\n<test:t=f @fly =>\"ok\" />", "error: `f` has no event `fly` (events: go)")
    }
    fn syn_test_duplicate_id() {
        errors_with(
            "<f:f #u(+\"ada\") @go />\n<test:f_u_accepts_ada=f @go =>\"x\" />",
            "error: two tests have the ID `f_u_accepts_ada`; give the elements different names",
        )
    }
    fn syn_kept_comments_prose() {
        let o = compile(
            "<!--! Left open: whether emails are trimmed. Your choice. -->\n\n<!--! Each test starts from an empty list. -->\n<service:todos #title(<=80) @add=\"add a todo\">\n  <!--! Shown newest first. -->\n  <list=todos />\n</service>\n<!-- private: nobody else sees this -->",
        );
        o.out_is(&[
            "A service `todos` that does \"add a todo\" on add. Note: Each test starts from an empty list. Field `title` must be at most 80. It contains a list bound to `todos`. Note: Shown newest first.",
            "Left open: whether emails are trimmed. Your choice.",
        ])?;
        o.out_lacks("private")?;
        observe("stdout", &stdout_lines(&o))
    }
    fn syn_kept_comment_placement() {
        let o = Project::new().stoic_stdin(
            &["-"],
            "<a:x <!--! in tag --> @go />\n<!--! before -->\n<!-- private -->\n<b:y />\n<!--! at the end -->",
        );
        o.out_is(&["An a `x` that handles go. Note: in tag.", "A b `y`. Note: before.", "At the end."])?;
        o.exit(0)?;
        observe("stdout", &stdout_lines(&o))
    }
    fn syn_kept_comment_spacing() {
        let src = "<!--! one\n   two   three -->\n\n<a:x @go />";
        let o = compile(src);
        same("the last line", o.lines().last().copied(), Some("One two three."))?;
        let j = compile_with(src, &["--format", "json"]).json()?;
        same("comments", j["comments"].clone(), serde_json::json!(["one\n   two   three"]))?;
        same("elements", j["elements"][0]["name"].clone(), serde_json::json!("x"))?;
        observe("last_line", o.lines().last().copied().unwrap_or(""))?;
        observe("comments", &json(&j["comments"])?)
    }
    fn syn_private_comments_hidden() {
        let src = "<!-- secret -->\n<a:x @go />\n<!-- also secret -->";
        let mut exits = Vec::new();
        let mut secrets = 0;
        for format in ["prose", "spec", "json"] {
            let o = compile_with(src, &["--format", format]);
            o.exit(0)?;
            o.out_lacks("secret")?;
            o.err_lacks("secret")?;
            exits.push(o.code_value());
            secrets += o.stdout.matches("secret").count() + o.stderr.matches("secret").count();
        }
        observe("exits", &format!("[{}]", exits.join(", ")))?;
        observe("secret_mentions", &secrets.to_string())?;
        observe("prose", &stdout_lines(&compile(src)))
    }

    fn syn_tests_listing() {
        let o = listing("<form:f #u(>=3, +\"ada\", -\"x\") @go />\n<test:t1=f #u=\"ada\" @go =>\"done\" />");
        o.out_is(&[
            "3 tests. Implement each one, and report each result as `pass ID`, `fail ID: why` or `skip ID: why`, one per line.",
            "",
            "a.stoic",
            "  f_u_accepts_ada  `f.u` accepts \"ada\"",
            "  f_u_rejects_x    `f.u` rejects \"x\"",
            "  t1               test of `f`: given u = \"ada\"; on go; expect \"done\" (not checked)",
        ])?;
        o.exit(0)?;
        observe("stdout", &stdout_lines(&o))
    }
    fn syn_tests_one() {
        let o = listing("<form:f #u(>=3, +\"ada\") />");
        let first = o.lines().first().copied().unwrap_or("");
        ensure!(first.starts_with("1 test. Implement each one"), "the first line is {first:?}");
        o.out_lacks("1 tests")?;
        observe("first_line", first)
    }
    fn syn_tests_json() {
        let o = Project::with_a("<form:f #u(>=3, +\"ada\") @go />\n").stoic(&["tests", "a.stoic", "--format", "json"]);
        same(
            "the json",
            o.json()?,
            serde_json::json!([{"file": "a.stoic", "id": "f_u_accepts_ada", "summary": "`f.u` accepts \"ada\""}]),
        )?;
        observe("json", &json(&o.json()?)?)
    }
    fn syn_tests_nested_paths() {
        let p = Project::new();
        p.write("sub/a.stoic", "<form:f #u(>=3, +\"ada\") @go />\n");
        let o = p.stoic(&["tests", ".", "--format", "json"]);
        let listed = o.json()?;
        let files: Vec<&str> = listed
            .as_array()
            .ok_or("stdout isn't a JSON array")?
            .iter()
            .filter_map(|t| t["file"].as_str())
            .collect();
        observe("files", &json(&serde_json::json!(files))?)?;
        same("the files", files, vec!["./sub/a.stoic"])
    }
    fn syn_tests_columns_by_width() {
        let o = listing("<f:f #u(>=1, +\"日本\", +\"ab\", +\"Über\") />");
        let lines: Vec<&str> = o.stdout.lines().filter(|l| l.starts_with("  ")).collect();
        same(
            "the test lines",
            lines.clone(),
            vec![
                "  f_u_accepts_日本  `f.u` accepts \"日本\"",
                "  f_u_accepts_ab    `f.u` accepts \"ab\"",
                "  f_u_accepts_über  `f.u` accepts \"Über\"",
            ],
        )?;
        observe("lines", &array(lines))
    }
    fn syn_id_slug() {
        let o = listing("<form:signup #email(\"email\", +\"ada@acme.com\") />");
        lists(&o, "signup_email_accepts_ada_acme_com", "`signup.email` accepts \"ada@acme.com\"")?;
        observe("ids", &array(ids(&o)))?;
        observe("summaries", &summaries(&o))
    }
    fn syn_id_signs_and_points() {
        let o = listing("<f:f #q\"a number\"(+=-1, +=+2, +=-0.5, +=1.5, -=1e3) />");
        same(
            "the IDs",
            ids(&o),
            ["f_q_accepts_minus_1", "f_q_accepts_plus_2", "f_q_accepts_minus_0_5", "f_q_accepts_1_5", "f_q_rejects_1e3"]
                .map(String::from)
                .to_vec(),
        )?;
        for (id, s) in [
            ("f_q_accepts_minus_1", "`f.q` accepts -1"),
            ("f_q_accepts_plus_2", "`f.q` accepts +2"),
            ("f_q_accepts_minus_0_5", "`f.q` accepts -0.5"),
            ("f_q_accepts_1_5", "`f.q` accepts 1.5"),
            ("f_q_rejects_1e3", "`f.q` rejects 1e3"),
        ] {
            lists(&o, id, s)?;
        }
        observe("ids", &array(ids(&o)))?;
        observe("summaries", &summaries(&o))
    }
    fn syn_id_edge_spaces() {
        let o = listing("<f:f #c\"a code\"(+\" SAVE10\", +\"SAVE10 \") />");
        lists(&o, "f_c_accepts_space_save10", "`f.c` accepts \" SAVE10\"")?;
        lists(&o, "f_c_accepts_save10_space", "`f.c` accepts \"SAVE10 \"")?;
        observe("ids", &array(ids(&o)))?;
        observe("summaries", &summaries(&o))
    }
    fn syn_id_collisions() {
        let o = listing("<f:f #u(+\"Ada\", +\"ADA\") #q\"n\"(+=1, +\"1\") />");
        lists(&o, "f_u_accepts_ada", "`f.u` accepts \"Ada\"")?;
        lists(&o, "f_u_accepts_ada_8a15fe", "`f.u` accepts \"ADA\"")?;
        lists(&o, "f_q_accepts_1", "`f.q` accepts 1")?;
        lists(&o, "f_q_accepts_1_6b86b2", "`f.q` accepts \"1\"")?;
        observe("ids", &array(ids(&o)))?;
        observe("summaries", &summaries(&o))
    }
    fn syn_id_any_script() {
        let o = listing("<f:f #u(\"a name\", +\"Über\", +\"日本\") />\n<日本:名前 #v(+\"x\") />");
        o.exit(0)?;
        same(
            "the IDs",
            ids(&o),
            ["f_u_accepts_über", "f_u_accepts_日本", "名前_v_accepts_x"].map(String::from).to_vec(),
        )?;
        observe("ids", &array(ids(&o)))
    }
    fn syn_typed_summaries() {
        let o = listing("<f:f #u(>=5, -\"1.5\", -=1.5, -=NaN, -=null) />");
        let lines: Vec<&str> = o.stdout.lines().filter(|l| l.starts_with("  ")).collect();
        same("the number of tests", lines.len(), 4)?;
        for (line, end) in lines.iter().zip(["rejects \"1.5\"", "rejects 1.5", "rejects NaN", "rejects null"]) {
            ensure!(line.ends_with(end), "{line:?} doesn't end with {end:?}");
        }
        let ids = ids(&o);
        ensure!(ids[0] == "f_u_rejects_1_5", "{ids:?}");
        ensure!(ids[1].starts_with("f_u_rejects_1_5_") && ids[1] != ids[0], "{ids:?}");
        observe("ids", &array(&ids))?;
        observe("summaries", &summaries(&o))
    }
    fn syn_inherited_children() {
        let o = listing("<form:f><input #u(+\"b\") /></form>\n<form:g->f />");
        lists(&o, "input_u_accepts_b", "`input.u` accepts \"b\"")?;
        lists(&o, "g_input_u_accepts_b", "`g.input.u` accepts \"b\"")?;
        observe("ids", &array(ids(&o)))?;
        observe("summaries", &summaries(&o))
    }
    fn syn_field_givens() {
        let o = listing("<cart:cart #qty(^\"on a fresh cart\", ^\"add('penny', value)\", >=1, +=1, -=-1) />");
        lists(&o, "cart_qty_accepts_1", "`cart.qty`: given on a fresh cart, add('penny', value); accepts 1")?;
        lists(&o, "cart_qty_rejects_minus_1", "`cart.qty`: given on a fresh cart, add('penny', value); rejects -1")?;
        observe("ids", &array(ids(&o)))?;
        observe("summaries", &summaries(&o))
    }
    fn syn_field_givens_inherited() {
        let o = listing("<f:f #a(^\"a1\", >=1, +=1) #b(^\"b1\", +=2)->a />");
        lists(&o, "f_a_accepts_1", "`f.a`: given a1; accepts 1")?;
        lists(&o, "f_b_accepts_1", "`f.b`: given a1, b1; accepts 1")?;
        lists(&o, "f_b_accepts_2", "`f.b`: given a1, b1; accepts 2")?;
        observe("ids", &array(ids(&o)))?;
        observe("summaries", &summaries(&o))
    }
    fn syn_field_givens_outputs() {
        let src = "<cart:cart #qty(^\"on a fresh cart\", >=1, +=1, -=-1) />";
        let prose = compile(src);
        prose.out_has("Each example is tried given on a fresh cart.")?;
        let spec = compile_with(src, &["--format", "spec"]);
        spec.out_has("\n      - examples given: \"on a fresh cart\"\n")?;
        let j = compile_with(src, &["--format", "json"]).json()?;
        same("the elements", j["elements"].as_array().map(Vec::len), Some(1))?;
        let field = &j["elements"][0]["fields"][0];
        same("own givens", field["own"]["givens"].clone(), serde_json::json!(["on a fresh cart"]))?;
        same("resolved givens", field["resolved"]["givens"].clone(), serde_json::json!(["on a fresh cart"]))?;
        // The prose's sentence about the steps, and the spec output's line.
        let sentence = prose
            .stdout
            .split_inclusive(". ")
            .map(str::trim)
            .find(|s| s.starts_with("Each example is tried"))
            .unwrap_or("");
        observe("sentence", sentence)?;
        observe("spec_line", &spec.line("- examples given:")?)?;
        observe(
            "givens",
            &json(&serde_json::json!({"own": field["own"]["givens"], "resolved": field["resolved"]["givens"]}))?,
        )
    }
    fn syn_test_listing() {
        let o = listing(
            "<accounts:accounts #username @signup />\n<kanban:kanban @move />\n<test:taken\"usernames ignore case\"=accounts ^\"ada signed up\" ^\"then bob signed up\" #username=\"ADA\" @signup =>\"error taken\" =>!\"account created\" />\n<test:wip_limit=kanban ^\"c1, c2 and c3 in doing\" @move=\"'c4', 'doing'\" =>\"error over limit\" />",
        );
        lists(
            &o,
            "taken",
            "test of `accounts` (\"usernames ignore case\"): given ada signed up, then bob signed up, username = \"ADA\"; on signup; expect \"error taken\" (not checked); must not \"account created\" (not checked)",
        )?;
        lists(
            &o,
            "wip_limit",
            "test of `kanban`: given c1, c2 and c3 in doing; on move with \"'c4', 'doing'\"; expect \"error over limit\" (not checked)",
        )?;
        observe("ids", &array(ids(&o)))?;
        observe("summaries", &summaries(&o))
    }
    fn syn_any_tag_is_a_test() {
        let o = listing("<f:f @go />\n<check:c=f @go =>\"x\" />\n<test:not_a_test=f @go />");
        lists(&o, "c", "test of `f`: given nothing; on go; expect \"x\" (not checked)")?;
        ensure!(!ids(&o).contains(&"not_a_test".to_string()), "not_a_test is listed\n{}", o.stdout);
        observe("ids", &array(ids(&o)))?;
        observe("summaries", &summaries(&o))
    }

    // ------------------------------------------------- unchecked tests
    fn syn_unchecked_test_warns() {
        let o = compile("<f:f @go /> <test:t=f @go =>\"done\" />");
        o.exit(0)?;
        ensure!(!o.stdout.trim().is_empty(), "no prose\n{}", o.stdout);
        observe("warning", &o.line("warning: test `t`")?)
    }
    fn syn_checked_test_quiet() {
        let o = compile("<f:f @go /> <test:t=f @go =>\"done\" =>shown=\"1\" />");
        o.err_lacks("nothing verify can compare")?;
        observe("exit", &format!("{}", o.code.unwrap_or(-1)))?;
        observe("stderr", &string(&o.stderr))
    }
    fn syn_tests_mark_unchecked() {
        let o = listing("<f:f @go /> <test:t=f @go =>\"done\" =>!\"error\" =>shown=\"1\" />");
        o.exit(0)?;
        observe("line", &o.line("t  ")?)
    }

    // ------------------------------------------------- example verdicts
    fn syn_example_verdicts() {
        let o = listing(
            "<cart:cart #qty(\"an integer\", ^\"add('apple', value)\", >=1, +=1, -=0, -=1.5=>=\"VALIDATION_ERROR\", \
             +=>=\"{ ok: true }\", -=>=\"{ ok: false, error: 'QTY' }\") />",
        );
        o.exit(0)?;
        observe("accepted", &o.line("cart_qty_accepts_1 ")?)?;
        observe("rejected", &o.line("cart_qty_rejects_0 ")?)?;
        observe("own", &o.line("cart_qty_rejects_1_5 ")?)
    }
    fn syn_example_verdict_outputs() {
        let src = "<cart:cart #qty(\"an integer\", >=1, +=1, -=0, -=1.5=>=\"V\", +=>=\"ok\", -=>=\"QTY\") />";
        let prose = compile(src);
        prose.exit(0)?;
        observe("prose", &prose.stdout)?;
        let spec = compile_with(src, &["--format", "spec"]);
        let lines: Vec<&str> = ["- rejects: 1.5", "- accepted examples report", "- rejected examples report"]
            .iter()
            .filter_map(|p| spec.stdout.lines().map(str::trim).find(|l| l.starts_with(p)))
            .collect();
        observe("spec", &lines.join(" | "))?;
        let json = compile_with(src, &["--format", "json"]).json()?;
        let field = json["elements"][0]["fields"][0]["resolved"].clone();
        observe("json", &serde_json::to_string(&field).map_err(|e| e.to_string())?)
    }
    fn syn_example_verdict_inherited() {
        let o = listing("<f:f #a(>=1, +=1, -=0, +=>=\"ok\", -=>=\"no\") #b(+=2, -=>=\"NO\")->a />");
        o.exit(0)?;
        observe("accepted", &o.line("f_b_accepts_2 ")?)?;
        observe("rejected", &o.line("f_b_rejects_0 ")?)
    }
    fn syn_example_verdict_needs_equals() {
        let o = compile("<f:f #u(>=1, -=0, -=>\"QTY\") />");
        o.exit(1)?;
        observe("field", &o.line("error: what an example reports")?)?;
        let o = compile("<f:f #u(>=1, -=0=>\"QTY\") />");
        o.exit(1)?;
        observe("example", &o.line("error: what an example reports")?)
    }
    fn syn_example_verdict_once() {
        let o = compile("<f:f #u(>=1, -=0, -=>=\"a\", -=>=\"b\") />");
        o.exit(1)?;
        observe("error", &o.line("error: `#u` already says")?)
    }
    fn syn_unchecked_examples_warn() {
        let o = compile("<f:f #u(>=1, +=1, -=0) />");
        observe("accepted", &o.line("warning: #u's accepted")?)?;
        observe("rejected", &o.line("warning: #u's rejected")?)?;
        observe("exit", &format!("{}", o.code.unwrap_or(-1)))
    }
    fn syn_fmt_example_verdicts() {
        let o = Project::new().stoic_stdin(
            &["fmt", "-"],
            "<f:f #u(>=1, +=1 , -=0  =>  = \"no\", +=>= 'ok') />\n",
        );
        o.exit(0)?;
        observe("line", &o.stdout)
    }

    // ------------------------------------------------- untested rules
    fn syn_untested_rule_limit() {
        let o = compile("<f:f #q(>=1, <=99, +=1, -=0, +=>=\"ok\", -=>=\"no\") />");
        o.err_lacks("`>= 1`")?;
        observe("warning", &o.line("warning: untested-rule:")?)?;
        observe("exit", &format!("{}", o.code.unwrap_or(-1)))
    }
    fn syn_untested_rule_accepted() {
        let o = compile("<f:f #u(>=3, -\"ab\", -=>=\"no\") />");
        observe("warning", &o.line("warning: untested-rule:")?)
    }
    fn syn_untested_rule_text_length() {
        let o = compile(
            "<f:f #u(>=3, <=8, +\"ada\", -\"a\", -\"adaadaada\", +=>=\"ok\", -=>=\"no\") />",
        );
        observe("warning", &o.line("warning: untested-rule:")?)
    }
    fn syn_untested_rule_decimal() {
        let o = compile(
            "<f:f #p(>=1, +=1, -=0.99, +=>=\"ok\", -=>=\"no\") #q(>=1, +=1, -=-5, +=>=\"ok\", -=>=\"no\") />",
        );
        o.err_lacks("#p's")?;
        observe("warning", &o.line("warning: untested-rule:")?)
    }
    fn syn_untested_rule_not_contains() {
        let o = compile("<f:f #u(!\" \", +\"ada\", +=>=\"ok\") />");
        observe("warning", &o.line("warning: untested-rule:")?)
    }
    fn syn_untested_rule_or_value() {
        let o = compile("<f:f #d(>=1, |null, +=1, -=0, +=>=\"ok\", -=>=\"no\") />");
        observe("warning", &o.line("warning: untested-rule:")?)
    }
    fn syn_untested_rule_long_text() {
        let o = compile("<f:f #b(<=500, +\"x\", +=>=\"ok\") />");
        observe("warning", &o.line("warning: untested-rule:")?)
    }
    fn syn_rules_without_examples_quiet() {
        let o = compile("<f:f #n(>=1, <=9, !\" \") />");
        o.err_lacks("untested-rule")?;
        observe("exit", &format!("{}", o.code.unwrap_or(-1)))?;
        observe("stderr", &string(&o.stderr))
    }
}
