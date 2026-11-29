//! The tests `spec/diffcov.stoic` defines: `stoic verify --coverage`, the
//! changed lines since `--against REF` that no locked test runs.

use crate::support::{Project, Run, observe, same};

/// `FC` and `RC`, as in verify.stoic.
const FC: &str = "<form:f #u(>=3, +\"ada\", -\"ad\", +=>=\"ok\", -=>=\"too short\") @go />\n\
     <test:t1=f #u=\"ada\" @go =>shown=\"done\" />\n";
const RC: &str =
    "pass f_u_accepts_ada = ok\npass f_u_rejects_ad = too short\npass t1 shown = done\n";
/// src/cart.js in `P`.
const CART: &str = "function total(items) {\n  return items.length;\n}\n";
/// The CMD of dcov_run_needs_fresh_coverage: it writes `RC`.
const WRITE_RC: &str = "printf 'pass f_u_accepts_ada = ok\\npass f_u_rejects_ad = too short\\npass t1 shown = done\\n' > results.txt";

/// `P`.
fn p() -> Result<Project, String> {
    let p = Project::with_a(FC);
    p.stoic(&["lock", "a.stoic"]).exit(0)?;
    p.write("results.txt", RC);
    p.write("src/cart.js", CART);
    p.git_init()?;
    p.git_commit_all()?;
    Ok(p)
}

/// `P changed`.
fn p_changed() -> Result<Project, String> {
    let p = p()?;
    p.edit(
        "src/cart.js",
        "  return items.length;",
        "  return items.reduce((a, b) => a + b, 0);",
    )?;
    Ok(p)
}

/// `CART2 HITS`.
fn cart2(hits: u32) -> String {
    format!("SF:src/cart.js\nDA:1,1\nDA:2,{hits}\nDA:3,1\nend_of_record\n")
}

/// `lcov L1; L2; …`.
fn lcov(p: &Project, lines: &[&str]) {
    p.write("lcov.info", &format!("{}\n", lines.join("\n")));
}

/// `stoic verify COV EXTRA…`.
fn cov(p: &Project, extra: &[&str]) -> Run {
    let mut args = vec![
        "verify",
        "results.txt",
        "--against",
        "HEAD",
        "--coverage",
        "lcov.info",
    ];
    args.extend(extra);
    p.stoic(&args)
}

/// `s` as a single-quoted Stoic string.
fn text(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn texts<S: AsRef<str>>(items: &[S]) -> String {
    let items: Vec<String> = items.iter().map(|s| text(s.as_ref())).collect();
    format!("[{}]", items.join(", "))
}

/// "the UNSPECIFIED lines".
fn unspecified(o: &Run) -> Vec<String> {
    o.lines_starting("UNSPECIFIED")
}

/// "the coverage line".
fn coverage(o: &Run) -> Result<String, String> {
    o.line("coverage: ")
}

/// The project and report of dcov_uncovered_lines_unspecified.
fn uncovered() -> Result<Project, String> {
    let p = p()?;
    p.write(
        "src/cart.js",
        &format!("{CART}x();\nx();\nx();\nx();\n\nx();\nx();\n"),
    );
    lcov(
        &p,
        &[
            "SF:src/cart.js",
            "DA:1,0",
            "DA:2,1",
            "DA:3,1",
            "DA:4,0",
            "DA:5,1",
            "DA:6,0",
            "DA:7,0",
            "DA:9,0",
            "DA:10,2",
            "end_of_record",
        ],
    );
    Ok(p)
}

spec_tests! {
    fn dcov_covered_change_passes() {
        let p = p_changed()?;
        p.write("src/cart.js", &format!("{}// sum\n", p.read("src/cart.js")));
        p.write("lcov.info", &format!("TN:\n{}", cart2(3)));
        let o = cov(&p, &["--strict"]);
        same("UNSPECIFIED lines", unspecified(&o), vec![])?;
        observe("coverage", &coverage(&o)?)?;
        observe("verdict", o.verdict())?;
        observe("exit", &o.code_value())
    }

    fn dcov_uncovered_lines_unspecified() {
        let p = uncovered()?;
        let strict = cov(&p, &["--strict"]);
        let plain = cov(&p, &[]);
        observe("unspecified", &texts(&unspecified(&strict)))?;
        observe("coverage", &coverage(&strict)?)?;
        observe("strict", strict.verdict())?;
        observe("next", strict.last())?;
        observe("plain", plain.verdict())?;
        observe("exits", &format!("[{}, {}]", strict.code_value(), plain.code_value()))
    }

    fn dcov_failing_tests_first() {
        let p = uncovered()?;
        p.write("results.txt", &RC.replace("pass t1 shown = done", "fail t1: boom"));
        let o = cov(&p, &["--strict"]);
        observe("next", o.last())
    }

    fn dcov_file_not_in_report() {
        let p = p_changed()?;
        p.write("src/new.js", "module.exports = 1;\n");
        p.write("package.json", "{}\n");
        p.write("lcov.info", &cart2(3));
        let o = cov(&p, &["--strict"]);
        observe("unspecified", &texts(&unspecified(&o)))?;
        observe("coverage", &coverage(&o)?)?;
        observe("verdict", o.verdict())?;
        observe("exit", &o.code_value())
    }

    fn dcov_not_implementation() {
        let p = p()?;
        for f in [
            "tests/cart.js",
            "test/a.js",
            "spec/b.js",
            "__tests__/c.js",
            "src/cart.test.js",
            "src/cart_test.go",
            "src/test_cart.py",
            "notes.md",
            "docs/guide.md",
            ".github/ci.js",
            "build/out.js",
        ] {
            p.write(f, "x = 1;\n");
        }
        p.write(".gitignore", "build/\n");
        lcov(&p, &["SF:src/cart.js", "DA:1,0", "end_of_record"]);
        let o = cov(&p, &["--strict"]);
        same("UNSPECIFIED lines", unspecified(&o), vec![])?;
        observe("coverage", &coverage(&o)?)?;
        observe("exit", &o.code_value())
    }

    fn dcov_stoic_code_excludes() {
        let p = p()?;
        p.write("src/gen/out.js", "x = 1;\n");
        p.write("src/app.js", "x = 1;\n");
        p.write("stoic.code", "src/**\n!src/gen/**\n");
        lcov(&p, &["SF:src/cart.js", "DA:1,1", "end_of_record"]);
        let o = cov(&p, &["--strict"]);
        observe("unspecified", &texts(&unspecified(&o)))?;
        observe("exit", &o.code_value())
    }

    fn dcov_paths_normalized() {
        let p = p_changed()?;
        let abs = p.path("src/cart.js").to_string_lossy().into_owned();
        let paths = [
            abs.clone(),
            abs.replace('/', "\\"),
            "src\\cart.js".to_string(),
            "./src/../src/cart.js".to_string(),
            "C:\\work\\shop\\src\\cart.js".to_string(),
            "example.com/shop/src/cart.js".to_string(),
        ];
        let mut lines = Vec::new();
        for sf in &paths {
            lcov(&p, &[&format!("SF:{sf}"), "DA:2,0", "end_of_record"]);
            let o = cov(&p, &["--strict"]);
            let u = unspecified(&o);
            if u.len() != 1 {
                return Err(format!("SF:{sf}: {:?}\n{}", u, o.stdout));
            }
            lines.extend(u);
        }
        observe("unspecified", &texts(&lines))
    }

    fn dcov_reports_add_up() {
        let p = p_changed()?;
        p.write("a.info", &cart2(0));
        p.write("b.info", &cart2(4));
        let two = p.stoic(&[
            "verify",
            "results.txt",
            "--against",
            "HEAD",
            "--strict",
            "--coverage",
            "a.info",
            "--coverage",
            "b.info",
        ]);
        // Reports not given are files like any other: gone before the next run.
        std::fs::remove_file(p.path("a.info")).map_err(|e| e.to_string())?;
        std::fs::remove_file(p.path("b.info")).map_err(|e| e.to_string())?;
        p.write("lcov.info", &format!("{}{}", cart2(0), cart2(1)));
        let one = cov(&p, &["--strict"]);
        same("UNSPECIFIED lines", unspecified(&two), vec![])?;
        same("UNSPECIFIED lines", unspecified(&one), vec![])?;
        observe("exits", &format!("[{}, {}]", two.code_value(), one.code_value()))
    }

    fn dcov_only_added_lines() {
        let report = ["SF:src/other.js", "DA:1,1", "end_of_record"];
        let moved = p()?;
        moved.git(&["mv", "src/cart.js", "src/sum.js"])?;
        lcov(&moved, &report);
        let deleted = p()?;
        deleted.edit("src/cart.js", "  return items.length;\n", "")?;
        lcov(&deleted, &report);
        let mut lines = Vec::new();
        let mut exits = Vec::new();
        for p in [&moved, &deleted] {
            let o = cov(p, &["--strict"]);
            same("UNSPECIFIED lines", unspecified(&o), vec![])?;
            lines.push(coverage(&o)?);
            exits.push(o.code_value());
        }
        observe("coverage", &texts(&lines))?;
        observe("exits", &format!("[{}]", exits.join(", ")))
    }

    fn dcov_needs_against() {
        let p = p_changed()?;
        p.write("lcov.info", &cart2(1));
        let o = p.stoic(&["verify", "results.txt", "--coverage", "lcov.info"]);
        observe("stderr", o.stderr.lines().next().unwrap_or_default())?;
        observe("exit", &o.code_value())
    }

    fn dcov_run_needs_fresh_coverage() {
        let p = p_changed()?;
        p.write("lcov.info", &cart2(1));
        let o = cov(&p, &["--strict", "--run", WRITE_RC]);
        if p.exists("lcov.info") {
            return Err("lcov.info is still there".into());
        }
        observe("stderr", &o.stderr.trim_end().replacen(WRITE_RC, "CMD", 1))?;
        observe("last", o.last())?;
        observe("exit", &o.code_value())
    }

    fn dcov_run_reads_fresh_coverage() {
        let p = p_changed()?;
        let cmd = format!("{WRITE_RC}; printf 'SF:src/cart.js\\nDA:2,1\\nend_of_record\\n' > lcov.info");
        let o = cov(&p, &["--strict", "--run", &cmd]);
        observe("coverage", &coverage(&o)?)?;
        observe("exit", &o.code_value())
    }

    fn dcov_lock_in_spec_folder() {
        let p = Project::new();
        p.write("spec/a.stoic", FC);
        p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"]).exit(0)?;
        p.write("results.txt", RC);
        p.write("src/cart.js", CART);
        p.git_init()?;
        p.git_commit_all()?;
        p.edit(
            "src/cart.js",
            "  return items.length;",
            "  return items.reduce((a, b) => a + b, 0);",
        )?;
        p.write("tools/x.js", "x = 1;\n");
        lcov(&p, &["SF:src/cart.js", "DA:2,0", "end_of_record"]);
        let args = [
            "verify",
            "results.txt",
            "--lock",
            "spec/stoic.lock",
            "--against",
            "HEAD",
            "--coverage",
            "lcov.info",
            "--strict",
        ];
        let default = p.stoic(&args);
        p.write("spec/stoic.code", "src/**\n");
        let coded = p.stoic(&args);
        observe("default", &texts(&unspecified(&default)))?;
        observe("coded", &texts(&unspecified(&coded)))?;
        observe("exits", &format!("[{}, {}]", default.code_value(), coded.code_value()))
    }

    fn dcov_invalid_report() {
        let p = p_changed()?;
        let mut errors = Vec::new();
        let mut lasts = Vec::new();
        let mut exits = Vec::new();
        for report in [&["SF:src/cart.js", "DA:two,1"][..], &["DA:1,1"], &["hello"]] {
            lcov(&p, report);
            let o = cov(&p, &[]);
            errors.push(o.stderr.trim_end().to_string());
            lasts.push(o.last().to_string());
            exits.push(o.code_value());
        }
        same("last lines", lasts.iter().all(|l| l == &lasts[0]), true)?;
        observe("bad_da", &errors[0])?;
        observe("outside", &errors[1])?;
        observe("garbled", &errors[2])?;
        observe("last", &lasts[0])?;
        observe("exits", &format!("[{}]", exits.join(", ")))
    }
}
