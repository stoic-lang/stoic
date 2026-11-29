//! The tests `spec/cli.stoic` defines: fmt, init, guide, help, and the
//! exit codes 0, 1 and 2.

use std::path::Path;

use crate::support::{Project, R, Run, observe, repo, same};

/// `formatting S`: `stoic fmt -` with S on stdin.
fn formatting(src: &str) -> Run {
    Project::new().stoic_stdin(&["fmt", "-"], src)
}

/// `fmt.input` accepts S: formatting it, then its output, changes nothing
/// more. Reports both exit codes and how many lines the second run changed.
fn fixed_point(src: &str) -> R {
    let once = formatting(src);
    once.exit(0)?;
    let twice = formatting(&once.stdout);
    twice.exit(0)?;
    let (a, b): (Vec<&str>, Vec<&str>) = (
        once.stdout.lines().collect(),
        twice.stdout.lines().collect(),
    );
    let changed = a.len().max(b.len()) - a.iter().zip(&b).filter(|(x, y)| x == y).count();
    observe(
        "",
        &format!(
            "{{ exits: [{}, {}], lines_changed_by_second: {changed} }}",
            once.code_value(),
            twice.code_value()
        ),
    )?;
    same("the second formatting", twice.stdout, once.stdout)
}

/// `s` as a Stoic string: single-quoted, escaping the backslash, the
/// single quote, newline, tab and other control characters.
fn sv(s: &str) -> String {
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
fn list<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> String {
    let items: Vec<String> = items.into_iter().map(|s| sv(s.as_ref())).collect();
    format!("[{}]", items.join(", "))
}

/// Each run's exit code, as a Stoic array.
fn exits<'a>(runs: impl IntoIterator<Item = &'a Run>) -> String {
    let codes: Vec<String> = runs.into_iter().map(Run::code_value).collect();
    format!("[{}]", codes.join(", "))
}

/// The first line of a run's stderr.
fn first_err(o: &Run) -> &str {
    o.stderr.lines().next().unwrap_or("")
}

/// Report each run's exit code (`exits`) and the first line of its stderr
/// (`errors`).
fn observe_errors(runs: &[Run]) -> R {
    observe("errors", &list(runs.iter().map(first_err)))?;
    observe("exits", &exits(runs))
}

/// The usage `stoic --help` prints.
fn usage() -> String {
    Project::new().stoic(&["--help"]).stdout
}

/// The spec `cli_format_*` tests use.
const FORM: &str = "<form:f #u(>=3, +\"ada\") @go />\n";

/// Every option but `--help`, which every command takes.
const OPTIONS: &[&str] = &[
    "--format",
    "--lock",
    "--run",
    "--force-unlock",
    "--strict",
    "--against",
    "--no-against",
    "--coverage",
    "--watch",
    "--per-test",
    "--check",
    "--install",
    "--role",
    "--lang",
    "--out",
    "--force",
    "--stdio",
    "--as",
    "--ttl",
    "--take-over",
    "--approve",
    "--reject",
    "--accept-observed",
    "--results",
    "--staged",
    "--hook",
    "--refactor",
    "--skill",
];

/// Each command and the options it takes, as `cli_help_command` states
/// them; `--format` with the values it takes.
const TAKES: &[(&str, &[&str])] = &[
    ("tests", &["--format json"]),
    ("lock", &["--lock", "--force-unlock", "--per-test", "--as"]),
    (
        "gate",
        &[
            "--lock",
            "--against",
            "--results",
            "--staged",
            "--hook",
            "--refactor",
            "--install",
            "--force",
            "--format json",
        ],
    ),
    (
        "verify",
        &[
            "--run",
            "--lock",
            "--strict",
            "--against",
            "--no-against",
            "--coverage",
            "--watch",
            "--per-test",
            "--as",
        ],
    ),
    (
        "brief",
        &[
            "--format json",
            "--lock",
            "--against",
            "--no-against",
            "--role",
            "--as",
        ],
    ),
    ("check", &["--lock"]),
    ("segments", &["--lock"]),
    ("claim", &["--lock", "--as", "--ttl", "--take-over"]),
    ("release", &["--lock", "--as"]),
    (
        "review",
        &[
            "--lock",
            "--as",
            "--approve",
            "--reject",
            "--accept-observed",
        ],
    ),
    ("merge-lock", &["--check", "--install", "--lock"]),
    ("harness", &["--lang", "--out"]),
    ("fmt", &["--check"]),
    ("init", &["--force"]),
    ("guide", &["--skill"]),
    ("lsp", &["--stdio"]),
    ("help", &[]),
];

/// The distinct `--options` a text names, sorted.
fn options_named(text: &str) -> Vec<&str> {
    // verify's closing LCOV section quotes test runners' own options.
    let text = text
        .split("\nLCOV, as each test runner writes it")
        .next()
        .unwrap_or(text);
    let mut named: Vec<&str> = text
        .match_indices("--")
        .filter(|(i, _)| !text[..*i].ends_with(|c: char| c.is_alphanumeric() || c == '-'))
        .map(|(i, _)| {
            let rest = &text[i + 2..];
            let len = rest
                .find(|c: char| !(c.is_ascii_lowercase() || c == '-'))
                .unwrap_or(rest.len());
            &text[i..i + 2 + len]
        })
        .filter(|o| o.len() > 2)
        .collect();
    named.sort();
    named.dedup();
    named
}

/// Copy every `.stoic` file under `from` into `to`, keeping the layout.
fn copy_specs(from: &Path, to: &Path, out: &mut Vec<String>, rel: &str) {
    let mut entries: Vec<_> = std::fs::read_dir(from)
        .expect("read fixtures")
        .flatten()
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        let rel = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if e.file_type().expect("file type").is_dir() {
            std::fs::create_dir_all(to.join(&name)).expect("mkdir");
            copy_specs(&e.path(), &to.join(&name), out, &rel);
        } else if name.ends_with(".stoic") {
            std::fs::copy(e.path(), to.join(&name)).expect("copy a fixture");
            out.push(rel);
        }
    }
}

spec_tests! {
    fn fmt_input_accepts_a_go() {
        fixed_point("<a @go />")
    }
    fn fmt_input_accepts_b_c_b() {
        fixed_point("<b>\n  <c />\n</b>")
    }

    fn cli_fmt_spacing() {
        let o = formatting("<a @~+click = \"x\" #y( >= 3 ) =>! \"z\" />");
        observe("stdout", &list(o.lines()))?;
        o.out_is(&["<a @~+click=\"x\" #y(>=3) =>!\"z\" />"])?;
        o.exit(0)
    }
    fn cli_fmt_quotes() {
        let o = formatting("<a #n=\"007\" #m='x' #k=\"word\" #j=word #s=\"q\\\"uote\" #t=\"back\\\\slash\" />");
        observe("stdout", &list(o.lines()))?;
        o.out_is(&["<a #n=\"007\" #m=\"x\" #k=\"word\" #j=word #s=\"q\\\"uote\" #t=\"back\\\\slash\" />"])?;
        o.exit(0)
    }
    fn cli_fmt_long_tag() {
        let o = formatting(
            "<a @click=\"this is a long handler text that goes on and on\" #field(>=1, <=2000000) @other=\"and more text here\" />",
        );
        observe("stdout", &list(o.lines()))?;
        o.out_is(&[
            "<a",
            "  @click=\"this is a long handler text that goes on and on\"",
            "  #field(>=1, <=2000000)",
            "  @other=\"and more text here\"",
            "/>",
        ])
    }
    fn cli_fmt_long_examples() {
        let src = "<form:f=a #u(^\"submit with the other fields valid\", >=3, <=20, +\"ada\", +\"grace\", -\"ad\", -\"a b\", +=>=\"'account created'\", -=>=\"'invalid username'\")->\"lowercased\" @go />";
        let o = formatting(src);
        o.exit(0)?;
        observe("stdout", &list(o.lines()))?;
        o.out_is(&[
            "<form:f=a",
            "  #u(",
            "    ^\"submit with the other fields valid\",",
            "    >=3,",
            "    <=20,",
            "    +\"ada\",",
            "    +\"grace\",",
            "    -\"ad\",",
            "    -\"a b\",",
            "    +=>=\"'account created'\",",
            "    -=>=\"'invalid username'\"",
            "  )->\"lowercased\"",
            "  @go",
            "/>",
        ])?;
        let again = formatting(&o.stdout);
        again.exit(0)?;
        same("formatted again", again.stdout.as_str(), o.stdout.as_str())?;
        let p = Project::new();
        let spec = |text: &str| p.stoic_stdin(&["-", "--format", "spec"], text);
        let (before, after) = (spec(src), spec(&o.stdout));
        after.exit(0)?;
        same("the spec once formatted", after.stdout.as_str(), before.stdout.as_str())
    }
    fn cli_fmt_elements() {
        let o = formatting("<a></a><b>\n<c #x(>=1,<=2) />");
        observe("stdout", &list(o.lines()))?;
        o.out_is(&["<a />", "<b>", "  <c #x(>=1, <=2) />", "</b>"])
    }
    fn cli_fmt_tag_markers() {
        let o = formatting("<row\"zebra\"*:line />\n<form!:pay\"x\" />");
        observe("stdout", &list(o.lines()))?;
        o.out_is(&["<row*:line\"zebra\" />", "<form!:pay\"x\" />"])
    }
    fn cli_fmt_comments() {
        let o = formatting("<!-- own line -->\n<a /> <!-- trailing -->\n<b\n<!-- inside -->\n@go />\n<c\n<!-- in name -->:n />");
        observe("stdout", &list(o.lines()))?;
        o.out_is(&[
            "<!-- own line -->",
            "<a /> <!-- trailing -->",
            "<b",
            "  <!-- inside -->",
            "  @go",
            "/>",
            "<!-- in name -->",
            "<c:n />",
        ])
    }
    fn cli_fmt_mid_line_comment() {
        let src = "<a /> <!-- about a --> <b />\n<!-- y --> <c />\n<d /> <!--! for e --> <e:n />";
        let o = formatting(src);
        observe("stdout", &list(o.lines()))?;
        o.out_is(&["<a /> <!-- about a -->", "<b />", "<!-- y -->", "<c />", "<d /> <!--! for e -->", "<e:n />"])?;
        let p = Project::new();
        let spec = |text: &str| p.stoic_stdin(&["-", "--format", "spec"], text);
        let (before, after) = (spec(src), spec(&o.stdout));
        after.exit(0)?;
        same("the spec once formatted", after.stdout.as_str(), before.stdout.as_str())?;
        // e's line in the spec output and the line after it.
        let lines = after.lines();
        let e = lines.iter().position(|l| *l == "- e `n`").ok_or_else(|| format!("no e:\n{}", after.stdout))?;
        observe("e", &list(lines.iter().skip(e).take(2)))?;
        ensure!(after.stdout.contains("- e `n`\n  - note: for e\n"), "the note isn't e's:\n{}", after.stdout);
        Ok(())
    }
    fn cli_fmt_blank_lines() {
        let o = formatting("<a />\n\n\n\n<b />\n\n\n");
        observe("stdout", &sv(&o.stdout))?;
        same("stdout", o.stdout.as_str(), "<a />\n\n<b />\n")
    }
    fn cli_fmt_keeps_meaning() {
        let p = Project::new();
        let mut files = Vec::new();
        copy_specs(&repo().join("tests/fixtures"), &p.dir, &mut files, "");
        ensure!(files.len() > 10, "only {} fixtures", files.len());
        let outputs = |p: &Project| -> Vec<(String, String, String)> {
            files
                .iter()
                .map(|f| {
                    let run = |fmt: &str| p.stoic(&[f.as_str(), "--format", fmt]).stdout;
                    (run("prose"), run("spec"), run("json"))
                })
                .collect()
        };
        let before = outputs(&p);
        // The fixtures fmt fails on or would change again, and those that
        // compile differently once formatted.
        let mut unstable = Vec::new();
        for f in &files {
            let formatted = p.stoic(&["fmt", f]);
            let o = p.stoic(&["fmt", "--check", f]);
            if formatted.code != Some(0) || o.code != Some(0) || !o.stdout.is_empty() {
                unstable.push(f.as_str());
            }
        }
        let mut changed = Vec::new();
        for (f, (b, a)) in files.iter().zip(before.iter().zip(outputs(&p))) {
            ensure!(!b.0.is_empty(), "{f} didn't compile");
            if *b != a {
                changed.push(f.as_str());
            }
        }
        observe("unstable", &list(&unstable))?;
        observe("meaning_changed", &list(&changed))?;
        ensure!(unstable.is_empty(), "formatting {unstable:?} fails or would change them again");
        ensure!(changed.is_empty(), "{changed:?} compile differently once formatted");
        Ok(())
    }
    fn cli_fmt_files() {
        let p = Project::new();
        p.write("a.stoic", "<a   @go/>");
        p.write("b.stoic", "<a @go />\n");
        for f in [".hidden/c.stoic", "target/d.stoic", "node_modules/e.stoic"] {
            p.write(f, "<a   @go/>");
        }
        let all = ["a.stoic", "b.stoic", ".hidden/c.stoic", "target/d.stoic", "node_modules/e.stoic"];
        let before: Vec<String> = all.iter().map(|f| p.read(f)).collect();
        let o = p.stoic(&["fmt", "."]);
        observe("stdout", &list(o.lines()))?;
        let changed: Vec<&str> = all.iter().zip(&before).filter(|(f, b)| p.read(f) != **b).map(|(f, _)| *f).collect();
        observe("changed", &list(changed))?;
        observe("a", &sv(&p.read("a.stoic")))?;
        o.out_is(&["formatted ./a.stoic"])?;
        o.exit(0)?;
        same("a.stoic", p.read("a.stoic").as_str(), "<a @go />\n")?;
        same("b.stoic", p.read("b.stoic").as_str(), "<a @go />\n")?;
        for f in [".hidden/c.stoic", "target/d.stoic", "node_modules/e.stoic"] {
            same(f, p.read(f).as_str(), "<a   @go/>")?;
        }
        Ok(())
    }
    fn cli_fmt_check() {
        let p = Project::new();
        p.write("a.stoic", "<a   @go/>");
        p.write("b.stoic", "<a @go />\n");
        // A run as `{ exit, stdout, stderr }`, each output as its lines.
        let run = |o: &Run| format!("{{ exit: {}, stdout: {}, stderr: {} }}", o.code_value(), list(o.lines()), list(o.stderr.lines()));
        let o = p.stoic(&["fmt", "--check", "a.stoic", "b.stoic"]);
        observe("first", &run(&o))?;
        o.out_is(&["a.stoic"])?;
        o.err_is("1 file(s) would be reformatted; run `stoic fmt` on them")?;
        o.exit(1)?;
        let o = p.stoic(&["fmt", "--check", "b.stoic"]);
        observe("second", &run(&o))?;
        o.out_empty()?;
        o.err_empty()?;
        o.exit(0)?;
        observe("a", &sv(&p.read("a.stoic")))?;
        same("a.stoic", p.read("a.stoic").as_str(), "<a   @go/>")
    }
    fn cli_fmt_nested_paths() {
        let p = Project::new();
        p.write("ui/a.stoic", "<a   @go/>");
        let run = |o: &Run| format!("{{ exit: {}, stdout: {} }}", o.code_value(), list(o.lines()));
        let o = p.stoic(&["fmt", "--check", "."]);
        observe("check", &run(&o))?;
        o.out_is(&["./ui/a.stoic"])?;
        o.exit(1)?;
        let o = p.stoic(&["fmt", "."]);
        observe("formatted", &run(&o))?;
        o.out_is(&["formatted ./ui/a.stoic"])?;
        o.exit(0)
    }
    fn cli_fmt_line_endings() {
        let p = Project::new();
        p.write("a.stoic", "<b>\r\n  <c />\r\n</b>\r\n");
        p.write("m.stoic", "<a   @go/>\r\n<b />\r\n");
        let run = |o: &Run| format!("{{ exit: {}, stdout: {}, stderr: {} }}", o.code_value(), list(o.lines()), list(o.stderr.lines()));
        let o = p.stoic(&["fmt", "--check", "a.stoic"]);
        observe("check", &run(&o))?;
        o.out_empty()?;
        o.err_empty()?;
        o.exit(0)?;
        p.stoic(&["fmt", "m.stoic"]).exit(0)?;
        observe("m", &sv(&p.read("m.stoic")))?;
        same("m.stoic", p.read("m.stoic").as_str(), "<a @go />\r\n<b />\r\n")
    }
    fn cli_fmt_syntax_error() {
        let p = Project::with_a("<a></b>");
        let errors = |o: &Run| list(o.stderr.lines().filter(|l| l.starts_with("error:")));
        let o = p.stoic(&["fmt", "a.stoic"]);
        observe("file_errors", &errors(&o))?;
        o.err_has("error: mismatched closing tag: expected `</a>`, found `</b>`")?;
        o.err_has("error: a.stoic has syntax errors; left unchanged")?;
        o.exit(1)?;
        observe("a", &sv(&p.read("a.stoic")))?;
        same("a.stoic", p.read("a.stoic").as_str(), "<a></b>")?;
        let stdin = p.stoic_stdin(&["fmt", "-"], "<a></b>");
        observe("stdin_errors", &errors(&stdin))?;
        observe("exits", &exits([&o, &stdin]))?;
        stdin.err_has("error: mismatched closing tag: expected `</a>`, found `</b>`")?;
        stdin.exit(1)
    }
    fn cli_fmt_conflict_markers() {
        let text = "<a:x @go />\n<<<<<<< HEAD\n<b:y />\n=======\n<b:y @z />\n>>>>>>> other\n";
        let p = Project::with_a(text);
        let o = p.stoic(&["fmt", "a.stoic"]);
        observe("errors", &list(o.stderr.lines().filter(|l| l.starts_with("error:"))))?;
        observe("exit", &o.code_value())?;
        observe("unchanged", &(p.read("a.stoic") == text).to_string())?;
        o.err_has("error: unresolved git conflict (lines 2–6): resolve it, then relock")?;
        o.exit(1)?;
        same("a.stoic", p.read("a.stoic").as_str(), text)
    }

    fn cli_init() {
        let p = Project::new();
        let o = p.stoic(&["init", "proj"]);
        let lines = o.lines();
        observe("first_lines", &list(lines.iter().take(7)))?;
        observe("exit", &o.code_value())?;
        same(
            "the first lines",
            lines.get(..7).map(<[&str]>::to_vec),
            Some(vec![
                "created    proj/spec.stoic",
                "created    proj/.gitattributes",
                "created    proj/CODEOWNERS.stoic.example",
                "created    proj/.github/workflows/stoic-verify.yml",
                "",
                "Next steps:",
                "  cd proj",
            ]),
        )?;
        for step in [
            "stoic spec.stoic",
            "stoic lock .",
            "stoic verify results.txt --run \"<your test command>\" --strict",
            "stoic gate --install all",
            "the agent skill",
        ] {
            o.out_has(step)?;
        }
        o.exit(0)
    }
    fn cli_init_files() {
        let p = Project::new();
        let o = p.stoic(&["init"]);
        o.exit(0)?;
        ensure!(!o.stdout.contains("  cd "), "a cd step:\n{}", o.stdout);
        let rules: Vec<String> = p
            .read(".gitattributes")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .map(str::to_string)
            .collect();
        observe("gitattributes", &list(&rules))?;
        ensure!(rules.iter().any(|l| l == "stoic.lock merge=binary"), "no merge rule");
        let owners: Vec<String> = p
            .read("CODEOWNERS.stoic.example")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .filter_map(|l| l.split_whitespace().next().map(str::to_string))
            .collect();
        observe("owned", &list(&owners))?;
        same(
            "the owned paths",
            owners,
            ["*.stoic", "stoic.lock", "stoic.segments", "stoic.code", "stoic.refactor", ".github/workflows/stoic-verify.yml"]
                .map(String::from)
                .to_vec(),
        )?;
        let workflow = std::fs::read(repo().join("editors/ci/stoic-verify.yml")).map_err(|e| e.to_string())?;
        ensure!(
            std::fs::read(p.path(".github/workflows/stoic-verify.yml")).ok() == Some(workflow),
            "the workflow isn't editors/ci/stoic-verify.yml"
        );
        let o = p.stoic(&["spec.stoic"]);
        o.exit(0)?;
        o.err_empty()?;
        // Its first line, with the number of tests `stoic tests` lists
        // written N.
        let listed = p.stoic(&["tests", "spec.stoic", "--format", "json"]).json()?;
        let n = listed.as_array().map_or(0, Vec::len);
        let lock = p.stoic(&["lock", "."]);
        let first = lock.lines().first().copied().unwrap_or("");
        observe("lock", &first.replacen(&format!("locked {n} "), "locked N ", 1))?;
        lock.exit(0)?;
        ensure!(p.exists("stoic.lock"), "no lock");
        Ok(())
    }
    fn cli_init_installs_from_the_repository() {
        let p = Project::new();
        p.stoic(&["init"]).exit(0)?;
        let workflow = p.read(".github/workflows/stoic-verify.yml");
        let lines: Vec<&str> = workflow.lines().collect();
        let step = lines
            .iter()
            .position(|l| l.trim() == "- name: Install stoic")
            .ok_or("no 'Install stoic' step")?;
        let run = lines[step + 1..]
            .iter()
            .map(|l| l.trim())
            .find_map(|l| l.strip_prefix("run: "))
            .ok_or("the step has no run: line")?;
        observe("install", run)?;
        ensure!(!workflow.contains("<STOIC"), "a placeholder is left:\n{workflow}");
        Ok(())
    }
    fn cli_init_skips_existing() {
        let p = Project::new();
        p.stoic(&["init"]).exit(0)?;
        let example = p.read("spec.stoic");
        p.write("spec.stoic", "");
        let o = p.stoic(&["init"]);
        let firsts: Vec<&str> = o.lines().into_iter().take(4).collect();
        observe("without_force", &list(&firsts))?;
        for l in &firsts {
            ensure!(
                l.starts_with("skipped    ") && l.ends_with(" (it already exists; --force overwrites it)"),
                "{l:?}"
            );
        }
        same("spec.stoic", p.read("spec.stoic").as_str(), "")?;
        let o = p.stoic(&["init", "--force"]);
        observe("with_force", &list(o.lines().into_iter().take(4)))?;
        for l in o.lines().into_iter().take(4) {
            ensure!(l.starts_with("overwrote  "), "{l:?}");
        }
        same("spec.stoic", p.read("spec.stoic"), example)
    }
    fn cli_init_example_verifies() {
        let p = Project::new();
        p.stoic(&["init"]).exit(0)?;
        p.stoic(&["lock", "."]).exit(0)?;
        p.stoic(&["harness", "--lang", "sh", "--out", "stoic-results.sh"])
            .exit(0)?;
        let script = "\
. ./stoic-results.sh
for id in signup_username_accepts_ada signup_email_accepts_ada_example_com \\
  signup_password_accepts_correct_horse_battery; do observe_text $id 'account created'; done
for id in signup_username_rejects_ad signup_username_rejects_ada_lovelace_byron_xx \\
  signup_username_rejects_a_b; do observe_text $id 'invalid username'; done
observe_text signup_email_rejects_ada 'invalid email'
observe_text signup_password_rejects_elevenchars 'password too short'
observe_text ada_signs_up account ada
";
        let ran = crate::support::command("sh")
            .current_dir(&p.dir)
            .args(["-c", script])
            .output()
            .map_err(|e| format!("can't run sh: {e}"))?;
        ensure!(ran.status.success(), "the script failed: {ran:?}");
        let o = p.stoic(&["verify", "results.txt", "--strict"]);
        ensure!(
            !o.stdout.contains("isn't a Stoic value"),
            "a value compared as text:\n{}",
            o.stdout
        );
        observe("verdict", o.lines().last().copied().unwrap_or(""))
    }
    fn cli_guide() {
        let o = Project::new().stoic(&["guide"]);
        let guide = std::fs::read(repo().join("docs/WRITING.md")).map_err(|e| e.to_string())?;
        observe("first_line", o.lines().first().copied().unwrap_or(""))?;
        observe("exit", &o.code_value())?;
        ensure!(o.raw_stdout == guide, "stoic guide isn't docs/WRITING.md");
        o.exit(0)
    }
    fn cli_guide_reference() {
        let p = Project::new();
        let names = |text: &str| -> Result<&'static str, String> {
            ensure!(!text.contains("README has"), "it still says the README has the language:\n{text}");
            Ok(if text.contains("docs/REFERENCE.md") { "docs/REFERENCE.md" } else { "neither" })
        };
        observe("help", names(&p.stoic(&["help", "guide"]).stdout)?)?;
        observe("guide", names(&p.stoic(&["guide"]).stdout)?)
    }
    fn cli_help_usage() {
        let p = Project::new();
        let usage = usage();
        observe("first_line", usage.lines().next().unwrap_or(""))?;
        ensure!(
            usage.starts_with("stoic: compile specs to natural language, and lock and verify the tests they define\n"),
            "{usage}"
        );
        let runs: Vec<Run> = [&["--help"][..], &["-h"], &["help"]].iter().map(|args| p.stoic(args)).collect();
        observe("exits", &exits(&runs))?;
        for (args, o) in [&["--help"][..], &["-h"], &["help"]].iter().zip(&runs) {
            o.exit(0)?;
            same(&format!("stoic {args:?}"), o.stdout.as_str(), usage.as_str())?;
        }
        for (c, _) in TAKES {
            ensure!(usage.contains(&format!("    stoic {c} ")) || usage.contains(&format!("    stoic {c}\n")), "the usage doesn't name stoic {c}");
        }
        for opt in OPTIONS.iter().chain(&["--help", "--version"]) {
            ensure!(usage.contains(opt), "the usage doesn't name {opt}");
        }
        Ok(())
    }
    fn cli_help_command() {
        let p = Project::new();
        let usage = usage();
        // Each command's help: the options it names.
        let named: Vec<String> = TAKES
            .iter()
            .map(|(c, _)| {
                // A key that isn't a bare name is quoted, as Stoic values write it.
                let key = if c.contains('-') { format!("'{c}'") } else { c.to_string() };
                format!("{key}: {}", list(options_named(&p.stoic(&["help", c]).stdout)))
            })
            .collect();
        observe("named", &format!("{{ {} }}", named.join(", ")))?;
        for (c, takes) in TAKES {
            let help = p.stoic(&["help", c]);
            help.exit(0)?;
            for flag in ["--help", "-h"] {
                let o = p.stoic(&[c, flag]);
                o.exit(0)?;
                same(&format!("stoic {c} {flag}"), o.stdout.as_str(), help.stdout.as_str())?;
            }
            ensure!(help.stdout != usage, "stoic help {c} prints the whole usage");
            ensure!(help.stdout.starts_with(&format!("stoic {c}")), "stoic help {c} starts {:?}", help.lines().first());
            ensure!(help.lines().contains(&"OPTIONS:"), "stoic help {c} has no OPTIONS:\n{}", help.stdout);
            let mut want: Vec<&str> = takes.iter().map(|t| t.split(' ').next().unwrap_or(t)).collect();
            want.push("--help");
            want.sort();
            same(&format!("the options stoic help {c} names"), options_named(&help.stdout), want)?;
        }
        Ok(())
    }
    fn cli_help_option_texts() {
        let p = Project::new();
        let usage = usage();
        // What a help says of OPTION: the rest of its line and the lines
        // indented under it, joined by spaces.
        let said = |help: &str, option: &str| -> Result<String, String> {
            let mut lines = help.lines().skip_while(|l| !l.trim_start().starts_with(option));
            let first = lines.next().ok_or_else(|| format!("no {option} line in:\n{help}"))?;
            let indent = first.len() - first.trim_start().len();
            let mut words = vec![first.trim_start()[option.len()..].trim().to_string()];
            for l in lines {
                let lead = l.len() - l.trim_start().len();
                if l.trim().is_empty() || lead <= indent || l.trim_start().starts_with('-') {
                    break;
                }
                words.push(l.trim().to_string());
            }
            Ok(words.join(" "))
        };
        let lock = p.stoic(&["help", "lock"]);
        lock.exit(0)?;
        let verify = p.stoic(&["help", "verify"]);
        verify.exit(0)?;
        let force_unlock = said(&lock.stdout, "--force-unlock")?;
        let strict = said(&verify.stdout, "--strict")?;
        same("the usage's --force-unlock", said(&usage, "--force-unlock")?, format!("lock: {force_unlock}"))?;
        same("the usage's --strict", said(&usage, "--strict")?, format!("verify: {strict}"))?;
        observe("force_unlock", &force_unlock)?;
        observe("strict", &strict)
    }
    fn cli_help_unknown() {
        let p = Project::new();
        let mut runs = Vec::new();
        for (args, error) in [
            (&["help", "nope"][..], "error: unknown command `nope`; the commands are tests, lock, verify, check, gate, segments, claim, release, review, merge-lock, brief, harness, fmt, init, guide, lsp and help"),
            (&["help", "lock", "fmt"], "error: stoic help takes at most one command"),
        ] {
            runs.push(p.stoic(args));
            let o = runs.last().expect("a run");
            o.err_starts(&format!("{error}\n"))?;
            o.exit(2)?;
            o.out_empty()?;
        }
        observe_errors(&runs)
    }
    fn cli_unknown_option() {
        let p = Project::with_a("<a />\n");
        let tests_help = p.stoic(&["tests", "--help"]).stdout;
        let usage = usage();
        let unknown = "error: unknown command `nope`; the commands are tests, lock, verify, check, gate, segments, claim, release, review, merge-lock, brief, harness, fmt, init, guide, lsp and help";
        let mut runs = Vec::new();
        for (args, error, help) in [
            (&["tests", "a.stoic", "--nope"][..], "error: unknown option `--nope`", &tests_help),
            (&["--nope"], "error: unknown option `--nope`", &usage),
            (&["help", "nope"], unknown, &usage),
        ] {
            runs.push(p.stoic(args));
            let o = runs.last().expect("a run");
            same(&format!("stderr of stoic {args:?}"), o.stderr.clone(), format!("{error}\n\n{help}\n"))?;
            o.exit(2)?;
            o.out_empty()?;
        }
        // What follows each error and its blank line: the help's first line.
        let helps: Vec<&str> = runs.iter().map(|o| o.stderr.lines().nth(2).unwrap_or("")).collect();
        observe("help_first_lines", &list(helps))?;
        observe_errors(&runs)
    }
    fn cli_mistyped_command() {
        let p = Project::with_a(crate::support::F);
        let usage = usage();
        let mut runs = Vec::new();
        for args in [&["lokc", "a.stoic"][..], &["verfy", "results.txt"], &["nope", "a.stoic"]] {
            runs.push(p.stoic(args));
            let o = runs.last().expect("a run");
            o.out_empty()?;
            let after = o.stderr.split_once('\n').map_or("", |(_, rest)| rest);
            same(&format!("what follows the error of stoic {args:?}"), after.to_string(), format!("\n{usage}\n"))?;
        }
        observe_errors(&runs)
    }
    fn cli_missing_value() {
        let p = Project::new();
        let mut runs = Vec::new();
        for (args, error) in [
            (&["verify", "r.txt", "--run"][..], "error: --run needs a command, like --run \"npm test\""),
            (&["verify", "r.txt", "--against"], "error: --against needs a git ref"),
            (&["verify", "r.txt", "--lock"], "error: --lock needs a path"),
            (&["--format"], "error: --format needs a value"),
            (&["-", "--format", "yaml"], "error: unknown format `yaml` (expected prose, spec or json)"),
        ] {
            runs.push(p.stoic(args));
            let o = runs.last().expect("a run");
            o.err_starts(&format!("{error}\n"))?;
            o.exit(2)?;
        }
        observe_errors(&runs)
    }
    fn cli_missing_inputs() {
        let p = Project::new();
        let mut runs = Vec::new();
        for (args, error) in [
            (&["tests"][..], "error: stoic tests needs at least one .stoic file or folder"),
            (&["lock"], "error: stoic lock needs at least one .stoic file or folder"),
            (&["verify"], "error: stoic verify needs at least one results file"),
            (&["check"], "error: stoic check needs at least one .stoic file or folder"),
            (&["brief"], "error: stoic brief needs at least one .stoic file or folder"),
            (&["fmt"], "error: stoic fmt needs at least one .stoic file or folder, or `-` for stdin"),
            (&["init", "a", "b"], "error: stoic init takes at most one folder"),
            (&["-", "a.stoic"], "error: `stoic -` compiles stdin alone; give files separately"),
            (&["fmt", "-", "a.stoic"], "error: `stoic fmt -` formats stdin alone; give files separately"),
        ] {
            runs.push(p.stoic(args));
            let o = runs.last().expect("a run");
            o.err_starts(&format!("{error}\n"))?;
            o.exit(2)?;
        }
        observe_errors(&runs)
    }
    fn cli_option_not_taken() {
        let p = Project::with_a("<a   @go/>");
        let mut runs = Vec::new();
        for (args, error) in [
            (&["lock", "a.stoic", "--strict"][..], "error: stoic lock doesn't take --strict; it takes --lock, --force-unlock, --per-test, --as"),
            (&["fmt", "a.stoic", "--force"], "error: stoic fmt doesn't take --force; it takes --check"),
            (&["tests", "a.stoic", "--check"], "error: stoic tests doesn't take --check; it takes --format"),
            (&["a.stoic", "--lock", "x"], "error: stoic [PATH...] doesn't take --lock; it takes --format"),
            (&["init", "--check"], "error: stoic init doesn't take --check; it takes --force"),
            (&["guide", "--watch"], "error: stoic guide doesn't take --watch; it takes --skill"),
        ] {
            runs.push(p.stoic(args));
            let o = runs.last().expect("a run");
            let help = match args[0] {
                "a.stoic" => usage(),
                c => p.stoic(&["help", c]).stdout,
            };
            o.err_starts(&format!("{error}\n\n{help}"))?;
            o.exit(2)?;
            o.out_empty()?;
        }
        observe_errors(&runs)?;
        observe("files", &list(p.names()))?;
        observe("a", &sv(&p.read("a.stoic")))?;
        p.names_are(&["a.stoic"])?;
        same("a.stoic", p.read("a.stoic").as_str(), "<a   @go/>")
    }
    fn cli_format_per_command() {
        let p = Project::with_a(FORM);
        let unknown = "error: unknown format `yaml` (expected prose or json)";
        let mut runs = Vec::new();
        for (args, error) in [
            (&["tests", "a.stoic", "--format", "spec"][..], "error: stoic tests doesn't take --format spec; it takes --format prose or json"),
            (&["brief", "a.stoic", "-f", "spec"], "error: stoic brief doesn't take --format spec; it takes --format prose or json"),
            (&["tests", "a.stoic", "--format=yaml"], unknown),
            (&["brief", "a.stoic", "--format", "yaml"], unknown),
        ] {
            runs.push(p.stoic(args));
            let o = runs.last().expect("a run");
            o.err_starts(&format!("{error}\n"))?;
            o.exit(2)?;
            o.out_empty()?;
        }
        observe_errors(&runs)
    }
    fn cli_format_prose() {
        let p = Project::with_a(FORM);
        let mut runs = Vec::new();
        let mut kinds = Vec::new();
        let mut differ = Vec::new();
        for c in ["tests", "brief"] {
            let plain = p.stoic(&[c, "a.stoic"]);
            plain.exit(0)?;
            let prose = p.stoic(&[c, "a.stoic", "--format", "prose"]);
            prose.exit(0)?;
            if prose.stdout != plain.stdout {
                differ.push(c);
            }
            let json = p.stoic(&[c, "a.stoic", "-f", "json"]);
            json.exit(0)?;
            let v = json.json()?;
            kinds.push(match v {
                serde_json::Value::Array(_) => "array",
                serde_json::Value::Object(_) => "object",
                _ => "other",
            });
            ensure!(if c == "tests" { v.is_array() } else { v.is_object() }, "stoic {c} -f json printed {v}");
            runs.extend([plain, prose, json]);
        }
        observe("json_kinds", &list(kinds))?;
        observe("prose_differs_for", &list(&differ))?;
        observe("exits", &exits(&runs))?;
        ensure!(differ.is_empty(), "--format prose differs from no format for {differ:?}");
        Ok(())
    }
    fn cli_verify_no_against() {
        let p = Project::with_a(FORM);
        p.git_init()?;
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        p.write("results.txt", "pass f_u_accepts_ada\n");
        p.git_commit_all()?;
        let explicit = p.stoic(&["verify", "results.txt", "--no-against"]);
        let plain = p.stoic(&["verify", "results.txt"]);
        same("verify --no-against", explicit.stdout.as_str(), plain.stdout.as_str())?;
        observe("committed", explicit.verdict())?;
        explicit.verdict_is("verified: 1/1 locked tests passed (0 checked, 0 asserted only, 1 example; 1 rule untested)")?;
        explicit.exit(0)?;
        plain.exit(0)?;

        p.edit("a.stoic", "+\"ada\"", "+\"ada\", +\"bob\"")?;
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        p.write("results.txt", "pass f_u_accepts_ada\npass f_u_accepts_bob\n");
        let mut runs = Vec::new();
        for args in [&["verify", "results.txt", "--no-against"][..], &["verify", "results.txt"]] {
            runs.push(p.stoic(args));
            let o = runs.last().expect("a run");
            o.verdict_is("verified: 2/2 locked tests passed (0 checked, 0 asserted only, 2 examples; 1 rule untested)")?;
            o.exit(0)?;
        }
        observe("relocked", &list(runs.iter().map(Run::verdict)))?;
        let o = p.stoic(&["verify", "results.txt", "--against", "HEAD"]);
        observe("against_head", o.verdict())?;
        observe("against_head_exit", &o.code_value())?;
        ensure!(o.verdict().starts_with("NOT verified"), "against HEAD: {}", o.verdict());
        o.exit(1)
    }
    fn cli_against_and_no_against() {
        let p = Project::new();
        let mut runs = Vec::new();
        for args in [
            &["verify", "results.txt", "--against", "HEAD", "--no-against"][..],
            &["brief", "a.stoic", "--no-against", "--against", "HEAD"],
        ] {
            runs.push(p.stoic(args));
            let o = runs.last().expect("a run");
            o.err_starts("error: --against and --no-against contradict each other\n")?;
            o.exit(2)?;
            o.out_empty()?;
        }
        observe_errors(&runs)
    }
    fn cli_options_table() {
        let p = Project::new();
        // Each command, how errors name it, and arguments that fail with
        // another usage error once the options are accepted.
        let commands: &[(&str, &str, &[&str], &str)] = &[
            ("compile", "stoic [PATH...]", &["-", "a"], "error: `stoic -` compiles stdin alone; give files separately"),
            ("tests", "stoic tests", &[], "error: stoic tests needs at least one .stoic file or folder"),
            ("lock", "stoic lock", &[], "error: stoic lock needs at least one .stoic file or folder"),
            ("verify", "stoic verify", &[], "error: stoic verify needs at least one results file"),
            ("check", "stoic check", &[], "error: stoic check needs at least one .stoic file or folder"),
            ("gate", "stoic gate", &["--staged", "--refactor", "why"], "error: stoic gate takes one of PATH..., --staged, --hook, --refactor and --install"),
            ("segments", "stoic segments", &["x"], "error: stoic segments takes no arguments"),
            ("claim", "stoic claim", &[], "error: stoic claim needs at least one segment"),
            ("release", "stoic release", &[], "error: stoic release needs at least one segment"),
            ("review", "stoic review", &["a.stoic"], "error: stoic review takes results files, not specs (a.stoic): it reviews what the lock covers"),
            ("brief", "stoic brief", &[], "error: stoic brief needs at least one .stoic file or folder"),
            ("harness", "stoic harness", &["x"], "error: stoic harness takes no arguments"),
            ("fmt", "stoic fmt", &[], "error: stoic fmt needs at least one .stoic file or folder, or `-` for stdin"),
            ("init", "stoic init", &["a", "b"], "error: stoic init takes at most one folder"),
            ("guide", "stoic guide", &["x"], "error: stoic guide takes no arguments"),
            ("lsp", "stoic lsp", &["x"], "error: stoic lsp takes no arguments"),
            ("help", "stoic help", &["a", "b"], "error: stoic help takes at most one command"),
        ];
        for (label, name, rest, other) in commands {
            // Every option alone, as `--format V` once per format.
            let mut tries: Vec<(&str, Vec<&str>)> = Vec::new();
            for opt in OPTIONS {
                match *opt {
                    "--format" => {
                        for f in ["prose", "spec", "json"] {
                            tries.push((opt, vec![opt, f]));
                        }
                    }
                    "--lock" => tries.push((opt, vec![opt, "L"])),
                    "--run" => tries.push((opt, vec![opt, "CMD"])),
                    "--against" => tries.push((opt, vec![opt, "REF"])),
                    "--coverage" => tries.push((opt, vec![opt, "C"])),
                    "--role" => tries.push((opt, vec![opt, "owner"])),
                    "--lang" => tries.push((opt, vec![opt, "sh"])),
                    "--out" => tries.push((opt, vec![opt, "O"])),
                    "--as" => tries.push((opt, vec![opt, "agent-a"])),
                    "--ttl" => tries.push((opt, vec![opt, "2h"])),
                    "--accept-observed" => tries.push((opt, vec![opt, "ID"])),
                    "--results" => tries.push((opt, vec![opt, "R"])),
                    "--hook" => tries.push((opt, vec![opt, "claude-code"])),
                    "--refactor" => tries.push((opt, vec![opt, "why"])),
                    _ => tries.push((opt, vec![opt])),
                }
            }
            let mut taken: Vec<String> = Vec::new();
            let mut formats: Vec<&str> = Vec::new();
            let mut refused_with: Vec<String> = Vec::new();
            for (opt, given) in tries {
                let mut args: Vec<&str> = if *label == "compile" { vec![] } else { vec![label] };
                args.extend(rest.iter());
                args.extend(given.iter());
                let o = p.stoic(&args);
                o.exit(2).map_err(|e| format!("stoic {args:?}: {e}"))?;
                o.out_empty().map_err(|e| format!("stoic {args:?}: {e}"))?;
                let first = o.stderr.lines().next().unwrap_or("").to_string();
                let refusal = |shown: &str| format!("error: {name} doesn't take {shown}; it takes ");
                if first == *other {
                    if opt == "--format" {
                        formats.push(given[1]);
                    }
                    if !taken.iter().any(|t| t == opt) {
                        taken.push(opt.to_string());
                    }
                } else if let Some(takes) = first.strip_prefix(&refusal(opt)) {
                    refused_with.push(takes.to_string());
                } else if let Some(takes) = first.strip_prefix(&refusal(&given.join(" "))) {
                    // A format the command doesn't print, though it takes --format.
                    refused_with.push(takes.to_string());
                } else {
                    return Err(format!("stoic {args:?} neither reached {other:?} nor was refused: {first:?}"));
                }
            }
            // A refusal names exactly the options taken (and, for a
            // format, the formats taken).
            let mut taken_sorted: Vec<&str> = taken.iter().map(String::as_str).collect();
            taken_sorted.sort();
            for takes in &refused_with {
                if let Some(fs) = takes.strip_prefix("--format ") {
                    let want = match formats.split_last() {
                        Some((last, [])) => last.to_string(),
                        Some((last, others)) => format!("{} or {last}", others.join(", ")),
                        None => String::new(),
                    };
                    same(&format!("the formats {name} says it takes"), fs.to_string(), want)?;
                } else if takes == "no options" {
                    ensure!(taken.is_empty(), "{name} says it takes no options, but takes {taken:?}");
                } else {
                    let mut said: Vec<&str> = takes.split(", ").collect();
                    said.sort();
                    same(&format!("the options {name} says it takes"), said, taken_sorted.clone())?;
                }
            }
            if *label != "compile" {
                let mut want = taken_sorted.clone();
                want.push("--help");
                want.sort();
                let help = p.stoic(&["help", label]).stdout;
                same(&format!("the options stoic help {label} names"), options_named(&help), want)?;
            }
            let observed: Vec<String> = taken
                .iter()
                .map(|t| if t == "--format" { format!("--format {}", formats.join("|")) } else { t.clone() })
                .collect();
            observe(label, &if observed.is_empty() { "none".to_string() } else { observed.join(" ") })?;
        }
        Ok(())
    }
    fn cli_lsp_stdio() {
        let p = Project::new();
        let o = p.stoic_stdin(&["lsp", "--stdio"], "");
        observe("run", &format!("{{ exit: {}, stdout: {}, stderr: {} }}", o.code_value(), sv(&o.stdout), sv(&o.stderr)))?;
        o.exit(0)?;
        if o.stderr.contains("error:") {
            return Err(format!("a usage error on stderr: {}", o.stderr));
        }
        Ok(())
    }
    fn cli_no_arguments() {
        let p = Project::new();
        let mut runs = Vec::new();
        for (args, error) in [
            (&["guide", "x"][..], "error: stoic guide takes no arguments"),
            (&["lsp", "x"], "error: stoic lsp takes no arguments"),
        ] {
            runs.push(p.stoic(args));
            let o = runs.last().expect("a run");
            o.err_starts(&format!("{error}\n"))?;
            o.exit(2)?;
            o.out_empty()?;
        }
        observe_errors(&runs)
    }
    fn cli_errors_exit_one() {
        let p = Project::new();
        p.write("bad.stoic", "<a></b>\n");
        p.mkdir("empty-folder");
        let mut runs = Vec::new();
        for args in [
            &["bad.stoic"][..],
            &["tests", "bad.stoic"],
            &["lock", "bad.stoic"],
            &["brief", "bad.stoic"],
            &["fmt", "bad.stoic"],
            &["nothing.stoic"],
            &["tests", "empty-folder"],
        ] {
            runs.push(p.stoic(args));
            let o = runs.last().expect("a run");
            o.exit(1).map_err(|e| format!("stoic {args:?}: {e}"))?;
            o.err_has("error:")?;
        }
        // Each run's first `error:` line.
        let errors: Vec<&str> = runs
            .iter()
            .map(|o| o.stderr.lines().find(|l| l.starts_with("error:")).unwrap_or(""))
            .collect();
        observe("errors", &list(errors))?;
        observe("exits", &exits(&runs))
    }
    fn cli_compile_several() {
        let p = Project::new();
        p.write("a.stoic", "<a:x @go />\n");
        p.write("b.stoic", "<b:y @go />\n");
        let a = p.stoic(&["a.stoic"]);
        let b = p.stoic(&["b.stoic"]);
        let o = p.stoic(&["a.stoic", "b.stoic"]);
        observe("first", &list(o.lines()))?;
        o.exit(0)?;
        same(
            "stdout",
            o.stdout.as_str(),
            format!("==> a.stoic <==\n{}\n==> b.stoic <==\n{}", a.stdout, b.stdout).as_str(),
        )?;
        p.write("b.stoic", "<b></c>\n");
        let then = p.stoic(&["a.stoic", "b.stoic"]);
        observe("then", &list(then.lines()))?;
        observe("exits", &exits([&o, &then]))?;
        let o = then;
        o.exit(1)?;
        same("stdout", o.stdout.as_str(), format!("==> a.stoic <==\n{}", a.stdout).as_str())?;
        o.err_has("b.stoic")?;
        o.err_has("error:")
    }
    fn cli_compile_folder() {
        let p = Project::new();
        p.write("spec/b.stoic", "<b:y @go />\n");
        p.write("spec/a/c.stoic", "<c:z @go />\n");
        let o = p.stoic(&["spec"]);
        o.exit(0)?;
        observe("headers", &list(o.lines_starting("==> ")))?;
        same(
            "the headers",
            o.lines_starting("==> "),
            vec!["==> spec/a/c.stoic <==".to_string(), "==> spec/b.stoic <==".to_string()],
        )?;
        let o = p.stoic(&["spec", "--format", "json"]);
        o.exit(0)?;
        let json = o.json()?;
        let files: Vec<&str> = json.as_array().into_iter().flatten().map(|f| f["file"].as_str().unwrap_or("?")).collect();
        observe("json_files", &list(files))?;
        let mut want = Vec::new();
        for f in ["spec/a/c.stoic", "spec/b.stoic"] {
            let alone = p.stoic(&[f, "--format", "json"]).json()?;
            want.push(serde_json::json!({ "file": f, "spec": alone }));
        }
        same("the json", o.json()?, serde_json::Value::Array(want))
    }
    fn cli_version() {
        let cargo = std::fs::read_to_string(repo().join("Cargo.toml")).map_err(|e| e.to_string())?;
        let version = cargo
            .lines()
            .find_map(|l| l.strip_prefix("version = "))
            .ok_or("no version in Cargo.toml")?
            .trim_matches('"');
        let p = Project::new();
        let runs: Vec<Run> = ["--version", "-V"].iter().map(|flag| p.stoic(&[flag])).collect();
        // Each output, with Cargo.toml's version written VERSION, so the
        // spec needn't change with every release.
        observe("stdout", &list(runs.iter().map(|o| o.stdout.replace(version, "VERSION"))))?;
        observe("exits", &exits(&runs))?;
        for (flag, o) in ["--version", "-V"].iter().zip(&runs) {
            o.exit(0)?;
            same(&format!("stoic {flag}"), o.stdout.clone(), format!("stoic {version}\n"))?;
        }
        Ok(())
    }
    fn cli_check_clean() {
        let p = Project::with_a(crate::support::F);
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        let o = p.stoic(&["check", "a.stoic"]);
        o.exit(0)?;
        same("the lines", o.lines().len(), 1)?;
        observe("summary", o.last())
    }
    fn cli_check_drift() {
        let p = Project::with_a(crate::support::F);
        p.stoic(&["lock", "a.stoic"]).exit(0)?;
        p.edit("a.stoic", "=>\"done\"", "=>\"done!\"")?;
        let o = p.stoic(&["check", "a.stoic"]);
        o.exit(1)?;
        let lines = o.lines();
        same(
            "the lines before the summary",
            lines[..lines.len().saturating_sub(1)].to_vec(),
            vec![
                "DRIFT    a.stoic: the spec changed since it was locked",
                "DRIFT    test `t1` changed since it was locked",
            ],
        )?;
        observe("summary", o.last())
    }
    fn cli_check_compile_and_format() {
        let p = Project::new();
        p.write("a.stoic", "<a   @go/>");
        p.write("b.stoic", "<a></b>\n");
        let o = p.stoic(&["check", "."]);
        o.exit(1)?;
        o.err_has("error: mismatched closing tag: expected `</a>`, found `</b>`")?;
        observe("format", &o.line("FORMAT")?)?;
        observe("summary", o.last())
    }
}
