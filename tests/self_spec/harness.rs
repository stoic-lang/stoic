//! The tests `spec/harness.stoic` defines: `stoic harness` and the sh
//! reporter it prints. tests/harness.rs runs the node and python ones.

use crate::support::{self, Project, R, Run, observe, same};

/// A project with "the sh reporter".
fn with_sh_reporter() -> Result<Project, String> {
    let p = Project::new();
    p.stoic(&["harness", "--lang", "sh", "--out", "stoic-results.sh"])
        .exit(0)?;
    Ok(p)
}

/// "running S" in `p`, with `env` set.
fn running(p: &Project, script: &str, env: &[(&str, &str)]) -> Run {
    let mut c = support::command("sh");
    c.current_dir(&p.dir)
        .arg("-c")
        .arg(format!(". ./stoic-results.sh\n{script}"));
    for (k, v) in env {
        c.env(k, v);
    }
    Run::from(c.output().expect("run sh"))
}

/// The names in `p`'s folder, sorted, as a Stoic array of strings.
fn names(p: &Project) -> String {
    let names: Vec<String> = p.names().iter().map(|n| format!("'{n}'")).collect();
    format!("[{}]", names.join(", "))
}

/// "the results".
fn results(p: &Project) -> Vec<String> {
    p.read("results.txt").lines().map(String::from).collect()
}

/// A `harness.node_out` example: `stoic harness --lang node --out PATH` in
/// a project with the folders test, src/test, spec and tests, reported as
/// its exit, whether PATH was written and whether stderr warned.
fn node_out(path: &str) -> R {
    let p = Project::new();
    for d in ["test", "src/test", "spec", "tests"] {
        p.mkdir(d);
    }
    let o = p.stoic(&["harness", "--lang", "node", "--out", path]);
    let warned = !o.stderr.is_empty();
    if warned {
        o.err_starts(&format!("warning: node --test runs {path} as a test file"))?;
    }
    let written = p.read(path) == p.stoic(&["harness", "--lang", "node"]).stdout;
    observe(
        "",
        &format!(
            "{{ exit: {}, written: {written}, warned: {warned} }}",
            o.code_value()
        ),
    )
}

spec_tests! {
    // ------------------------------------------------- the command
    fn harness_node_out_accepts_stoic_results_cjs() {
        node_out("stoic-results.cjs")
    }
    fn harness_node_out_accepts_spec_stoic_results_cjs() {
        node_out("spec/stoic-results.cjs")
    }
    fn harness_node_out_accepts_tests_stoic_results_cjs() {
        node_out("tests/stoic-results.cjs")
    }
    fn harness_node_out_accepts_latest_cjs() {
        node_out("latest.cjs")
    }
    fn harness_node_out_accepts_test_notes_txt() {
        node_out("test/notes.txt")
    }
    fn harness_node_out_rejects_test_stoic_results_cjs() {
        node_out("test/stoic-results.cjs")
    }
    fn harness_node_out_rejects_src_test_r_cjs() {
        node_out("src/test/r.cjs")
    }
    fn harness_node_out_rejects_r_test_cjs() {
        node_out("r.test.cjs")
    }
    fn harness_node_out_rejects_a_test_js() {
        node_out("a-test.js")
    }
    fn harness_node_out_rejects_b_test_mjs() {
        node_out("b_test.mjs")
    }
    fn harness_node_out_rejects_test_c_cjs() {
        node_out("test-c.cjs")
    }
    fn harness_node_out_rejects_test_cjs() {
        node_out("test.cjs")
    }
    fn harness_node_out_rejects_d_test_ts() {
        node_out("d.test.ts")
    }
    fn harness_node_out_in_test_folder() {
        let p = Project::new();
        p.mkdir("test");
        let node = p.stoic(&["harness", "--lang", "node", "--out", "test/stoic-results.cjs"]);
        let sh = p.stoic(&["harness", "--lang", "sh", "--out", "test/stoic-results.sh"]);
        node.exit(0)?;
        sh.exit(0)?;
        same("stdout", node.stdout.trim_end(), "wrote test/stoic-results.cjs")?;
        ensure!(p.exists("test/stoic-results.cjs") && p.exists("test/stoic-results.sh"), "a reporter wasn't written");
        observe("warning", node.stderr.trim_end())?;
        observe("sh_stderr", &crate::brief::text(sh.stderr.trim_end()))
    }
    fn harness_header_says_how() {
        let p = Project::new();
        let node = p.stoic(&["harness", "--lang", "node"]).stdout;
        let place: Vec<&str> = node
            .lines()
            .skip_while(|l| !l.starts_with("// Save it as"))
            .take(3)
            .collect();
        observe("node_place", &crate::brief::list(place))?;
        let mut appends = Vec::new();
        for lang in ["node", "python", "sh"] {
            let text = p.stoic(&["harness", "--lang", lang]).stdout;
            let line = text
                .lines()
                .take_while(|l| l.starts_with('#') || l.starts_with("//"))
                .find(|l| l.contains("never empties"))
                .ok_or_else(|| format!("{lang}: no line about emptying the file"))?
                .to_string();
            appends.push(line);
        }
        observe("appends", &crate::brief::list(appends))
    }
    fn harness_prints_each() {
        let p = Project::new();
        for lang in ["node", "python", "sh"] {
            let o = p.stoic(&["harness", "--lang", lang]);
            o.exit(0)?;
            o.err_empty()?;
            observe(lang, o.lines().first().copied().unwrap_or(""))?;
        }
        Ok(())
    }
    fn harness_out_writes_the_file() {
        let p = Project::new();
        p.mkdir("t");
        let printed = p.stoic(&["harness", "--lang", "python"]).stdout;
        let args = ["harness", "--lang", "python", "--out", "t/stoic_results.py"];
        p.stoic(&args).exit(0)?;
        let o = p.stoic(&args);
        o.exit(0)?;
        same("t/stoic_results.py", p.read("t/stoic_results.py"), printed)?;
        observe("stdout", o.stdout.trim_end())
    }
    fn harness_out_makes_folders() {
        let p = Project::new();
        let printed = p.stoic(&["harness", "--lang", "node"]).stdout;
        let path = "support/js/stoic-results.cjs";
        let o = p.stoic(&["harness", "--lang", "node", "--out", path]);
        o.exit(0)?;
        o.err_empty()?;
        same(path, p.read(path), printed)?;
        observe("stdout", o.stdout.trim_end())?;
        observe("exit", &o.code_value())
    }
    fn harness_out_unwritable() {
        let p = Project::new();
        p.write("taken", "a file\n");
        let o = p.stoic(&["harness", "--lang", "sh", "--out", "taken/r.sh"]);
        o.exit(1)?;
        o.out_empty()?;
        o.err_starts("error: writing taken/r.sh: ")?;
        same("taken", p.read("taken").as_str(), "a file\n")?;
        observe("exit", &o.code_value())?;
        observe("files", &names(&p))
    }
    fn harness_needs_a_language() {
        let p = Project::new();
        let help = p.stoic(&["help", "harness"]).stdout;
        for (label, args) in [
            ("none", &["harness"][..]),
            ("unknown", &["harness", "--lang", "ruby"]),
            ("argument", &["harness", "--lang", "sh", "extra"]),
        ] {
            let o = p.stoic(args);
            o.exit(2)?;
            let (first, rest) = o.stderr.split_once('\n').unwrap_or((&o.stderr, ""));
            same("what follows the error", rest.trim_end(), format!("\n{help}").trim_end())?;
            observe(label, first)?;
        }
        Ok(())
    }

    // ------------------------------------------------- the sh reporter
    fn harness_sh_writes_results() {
        let p = with_sh_reporter()?;
        let o = running(
            &p,
            "observe t 1800\n\
             observe t total \"{ ok: false }\"\n\
             observe_text t name \"it's\n\ttwo\\\\\"\n\
             passed a\n\
             failed b \"  boom\n\nbang\"\n\
             skipped c\n\
             dispute d \"the ticket says 45\"\n",
            &[],
        );
        o.exit(0)?;
        o.err_empty()?;
        let lines = results(&p);
        let labels = ["value", "labelled", "text", "pass", "fail", "skip", "dispute"];
        ensure!(lines.len() == labels.len(), "results.txt: {lines:#?}");
        for (label, line) in labels.iter().zip(&lines) {
            observe(label, line)?;
        }
        Ok(())
    }
    fn harness_sh_refuses() {
        let p = with_sh_reporter()?;
        let mut said = Vec::new();
        for call in [
            "observe \"a b\" 1",
            "observe t \"\"",
            "observe t \"1\n2\"",
            "observe t bad-label 1",
            "observe t",
            "dispute d \"\"",
            "passed \"a:b\"",
        ] {
            let o = running(&p, call, &[]);
            o.exit(2).map_err(|e| format!("{call}: {e}"))?;
            let lines: Vec<&str> = o.stderr.lines().collect();
            ensure!(
                lines.len() == 1 && lines[0].starts_with("stoic: "),
                "{call}: {}",
                o.stderr
            );
            said.push(lines[0].to_string());
        }
        ensure!(!p.exists("results.txt"), "results.txt was written");
        observe("id", &said[0])?;
        observe("empty", &said[1])?;
        observe("dispute", &said[5])
    }
    fn harness_sh_control_characters() {
        let p = with_sh_reporter()?;
        running(&p, "observe_text t \"$(printf 'a\\033b\\001')\"", &[]).exit(0)?;
        let lines = results(&p);
        ensure!(lines.len() == 1, "results.txt: {lines:#?}");
        let value = lines[0].strip_prefix("pass t = ").unwrap_or("");
        same(
            "the string it reads back as",
            stoic::values::parse(value),
            Some(stoic::values::Value::String("a\u{1b}b\u{1}".into())),
        )?;
        observe("line", &lines[0])
    }
    fn harness_sh_results_path() {
        let p = with_sh_reporter()?;
        p.mkdir("out");
        running(&p, "passed a", &[("STOIC_RESULTS", "out/r.txt")]).exit(0)?;
        same("out/r.txt", p.read("out/r.txt"), "pass a\n".to_string())?;
        ensure!(!p.exists("results.txt"), "results.txt was written");
        observe("out", &p.read("out/r.txt"))?;
        observe("files", &names(&p))
    }
    fn harness_sh_parallel() {
        let p = with_sh_reporter()?;
        let text = "x".repeat(200);
        let script = format!(
            "for n in $(seq 1 20); do\n\
               ( for i in $(seq 1 50); do observe_text p${{n}}_$i \"{text}\"; done ) &\n\
             done\n\
             wait\n"
        );
        running(&p, &script, &[]).exit(0)?;
        let mut lines = results(&p);
        observe("lines", &lines.len().to_string())?;
        lines.sort();
        let mut want: Vec<String> = (1..=20)
            .flat_map(|n| (1..=50).map(move |i| (n, i)))
            .map(|(n, i)| format!("pass p{n}_{i} = '{text}'"))
            .collect();
        want.sort();
        let written: std::collections::BTreeSet<&String> = want.iter().collect();
        let whole: std::collections::BTreeSet<&String> =
            lines.iter().filter(|l| written.contains(l)).collect();
        observe("whole", &whole.len().to_string())?;
        same("the lines", lines, want)?;
        stoic::results::parse(&p.read("results.txt")).map_err(|e| e.to_string())?;
        Ok(())
    }
    fn harness_sh_verifies() {
        let p = with_sh_reporter()?;
        p.write(
            "s.stoic",
            "<m:f @call />\n<test:t=f @call =>=\"{ ok: false, error: 'QTY' }\" />\n\
             <test:u=f @call =>=\"'it\\\\'s'\" />\n",
        );
        p.stoic(&["lock", "s.stoic"]).exit(0)?;
        p.write(
            "test.sh",
            ". ./stoic-results.sh\nobserve t '{\"error\":\"QTY\",\"ok\":false}'\nobserve_text u \"it's\"\n",
        );
        let o = p.stoic(&["verify", "results.txt", "--run", "sh test.sh"]);
        o.exit(0)?;
        observe("summary", o.verdict())
    }
}
