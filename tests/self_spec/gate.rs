//! The tests `spec/gate.stoic` defines: `stoic gate`, spec first at the
//! moment an agent writes: what may always be written, what waits for the
//! ticket's spec change, the base it is measured from, `--staged`,
//! `--refactor`, and the hooks and adapters `--hook` and `--install` serve.

use crate::support::{self, Project, R, Run, observe, same};

const APP: &str = "<module:greet @hello />\n<test:greets=greet @hello =>text=\"'hi'\" />\n";
const S: &str = "<m:f @go />\n<test:t1=f @go =>out=\"ok\" />\n";
/// What the gate says of implementation code without stoic.code.
const WHY_CODE: &str =
    "implementation code (no stoic.code: not a spec, test, doc, hidden or ignored file)";

/// "the app".
pub fn the_app() -> Result<Project, String> {
    let p = Project::new();
    p.write("spec/app.stoic", APP);
    p.write("src/app.js", "// app\n");
    p.git_init()?;
    p.stoic(&["lock", "spec"]).exit(0)?;
    commit(&p, "T1: greet")?;
    Ok(p)
}

/// Commit everything with `message`.
pub fn commit(p: &Project, message: &str) -> R {
    p.git(&["add", "-A"])?;
    p.git(&["commit", "-q", "-m", message])
}

/// "the ticket's spec change".
fn spec_change(p: &Project) -> R {
    p.edit("spec/app.stoic", "=>text=\"'hi'\"", "=>text=\"'hello'\"")
}

/// `text` with each commit hash (7 or 40 hex digits in parentheses or
/// after `against `) written SHA, and WHY_CODE written WHY-CODE.
pub fn shown(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(|c: char| c.is_ascii_hexdigit()) {
        let (head, tail) = rest.split_at(i);
        out.push_str(head);
        let n = tail.chars().take_while(char::is_ascii_hexdigit).count();
        let before = head.chars().last();
        let word = &tail[..n];
        let after = tail[n..].chars().next();
        let boundary = !before.is_some_and(|c| c.is_ascii_alphanumeric())
            && !after.is_some_and(|c| c.is_ascii_alphanumeric());
        let hashlike = word.chars().any(|c| c.is_ascii_digit())
            || before == Some('(')
            || head.ends_with("against ");
        if (n == 7 || n == 40) && boundary && hashlike {
            out.push_str("SHA");
        } else {
            out.push_str(word);
        }
        rest = &tail[n..];
    }
    out.push_str(rest);
    out.replace(WHY_CODE, "WHY-CODE")
}

/// stderr's lines, as `shown`.
fn err_lines(o: &Run) -> Vec<String> {
    o.stderr.lines().map(shown).collect()
}

/// stderr is exactly two lines: report the first as `denied`, the second
/// as `next`.
fn denied_and_next(o: &Run) -> R {
    o.exit(2)?;
    let lines = err_lines(o);
    same("stderr's line count", lines.len(), 2).map_err(|e| format!("{e}\n{}", o.stderr))?;
    observe("denied", &lines[0])?;
    observe("next", &lines[1])
}

/// Each run's exit code, as a Stoic array.
pub fn exits<'a>(runs: impl IntoIterator<Item = &'a Run>) -> String {
    let codes: Vec<String> = runs.into_iter().map(Run::code_value).collect();
    format!("[{}]", codes.join(", "))
}

/// A Stoic array of single-quoted strings.
pub fn quoted(items: &[String]) -> String {
    let q: Vec<String> = items
        .iter()
        .map(|s| format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")))
        .collect();
    format!("[{}]", q.join(", "))
}

/// `stoic ARGS` in `p`'s subfolder `sub`, with `input` on stdin and `env`
/// set.
fn stoic_with(p: &Project, sub: &str, args: &[&str], input: &str, env: &[(&str, &str)]) -> Run {
    use std::io::Write;
    let mut c = support::command(support::bin());
    c.current_dir(p.path(sub))
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for (k, v) in env {
        c.env(k, v);
    }
    let mut child = c.spawn().expect("run stoic");
    let mut stdin = child.stdin.take().expect("stdin");
    let input = input.to_string();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let o = child.wait_with_output().expect("wait for stoic");
    let _ = writer.join();
    Run::from(o)
}

/// `stoic gate --hook TOOL` in the project with `event` on stdin.
fn hook(p: &Project, tool: &str, event: &serde_json::Value) -> Run {
    stoic_with(p, ".", &["gate", "--hook", tool], &event.to_string(), &[])
}

/// Claude Code's documented PreToolUse event (code.claude.com/docs/en/hooks),
/// for `tool` with `input`, in `p`.
fn claude_event(p: &Project, tool: &str, input: serde_json::Value) -> serde_json::Value {
    let cwd = p.dir.display().to_string();
    serde_json::json!({
        "session_id": "abc123",
        "prompt_id": "550e8400-e29b-41d4-a716-446655440000",
        "transcript_path": "/home/user/.claude/projects/.../transcript.jsonl",
        "cwd": cwd,
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": input,
        "tool_use_id": "toolu_01ABC123",
    })
}

/// Its Write of src/app.js.
fn claude_write(p: &Project) -> serde_json::Value {
    let path = p.path("src/app.js").display().to_string();
    claude_event(
        p,
        "Write",
        serde_json::json!({"file_path": path, "content": "x"}),
    )
}

/// A run printed nothing.
fn silent(o: &Run) -> R {
    ensure!(
        o.stdout.is_empty() && o.stderr.is_empty(),
        "it printed:\n{}{}",
        o.stdout,
        o.stderr
    );
    Ok(())
}

/// The first stderr line, as `shown`.
fn first_err(o: &Run) -> String {
    shown(o.stderr.lines().next().unwrap_or(""))
}

/// The JSON file `rel` of `p`, parsed.
fn json_file(p: &Project, rel: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(&p.read(rel)).map_err(|e| format!("{rel}: {e}"))
}

/// A JSON value as a Stoic value: objects with their keys in order, bare.
fn stoic_value(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Object(m) => {
            let items: Vec<String> = m
                .iter()
                .map(|(k, v)| format!("{k}: {}", stoic_value(v)))
                .collect();
            format!("{{ {} }}", items.join(", "))
        }
        serde_json::Value::Array(a) => {
            let items: Vec<String> = a.iter().map(stoic_value).collect();
            format!("[{}]", items.join(", "))
        }
        serde_json::Value::String(s) => quoted(std::slice::from_ref(s))
            .trim_matches(['[', ']'])
            .to_string(),
        other => other.to_string(),
    }
}

/// The lines of stdout.
fn out_lines(o: &Run) -> Vec<String> {
    o.stdout.lines().map(str::to_string).collect()
}

spec_tests! {
    // ------------------------------------------- what may always be written
    fn gate_allows_what_is_not_code() {
        let p = the_app()?;
        let o = p.stoic(&["gate", "spec/app.stoic", "stoic.lock", "README.md", "tests/app.test.js"]);
        o.err_empty()?;
        observe("lines", &o.lines().join(" | "))?;
        observe("exit", &o.code_value())
    }

    // ------------------------------------------------------- spec first
    fn gate_denies_code_before_the_spec() {
        let p = the_app()?;
        let o = p.stoic(&["gate", "src/app.js"]);
        o.out_empty()?;
        denied_and_next(&o)?;
        observe("exit", &o.code_value())
    }
    fn gate_denies_an_unlocked_spec_change() {
        let p = the_app()?;
        spec_change(&p)?;
        denied_and_next(&p.stoic(&["gate", "src/app.js"]))
    }
    fn gate_allows_code_once_the_spec_is_locked() {
        let p = the_app()?;
        spec_change(&p)?;
        p.stoic(&["lock", "spec"]).exit(0)?;
        let first = p.stoic(&["gate", "src/app.js", "src/new.js"]);
        first.err_empty()?;
        commit(&p, "wip")?;
        let second = p.stoic(&["gate", "src/app.js", "src/new.js"]);
        second.err_empty()?;
        same("stdout after the commit", &second.stdout, &first.stdout)?;
        observe("allowed", &shown(first.lines()[0]))?;
        observe("exits", &exits([&first, &second]))
    }
    fn gate_denies_a_spec_that_does_not_compile() {
        let p = the_app()?;
        spec_change(&p)?;
        p.stoic(&["lock", "spec"]).exit(0)?;
        p.edit("spec/app.stoic", "<module:greet @hello />", "<module:greet @hello")?;
        let o = p.stoic(&["gate", "src/app.js"]);
        o.exit(2)?;
        let lines = err_lines(&o);
        same("stderr's line count", lines.len(), 2).map_err(|e| format!("{e}\n{}", o.stderr))?;
        let (upto, after) = lines[0]
            .split_once(" doesn't compile")
            .ok_or_else(|| format!("no `doesn't compile`: {}", lines[0]))?;
        ensure!(after.starts_with(": ") && after.len() > 2, "no error message: {}", lines[0]);
        observe("denied", &format!("{upto} doesn't compile"))?;
        observe("next", &lines[1])
    }
    fn gate_allows_a_fix_to_meet_the_spec() {
        let p = the_app()?;
        let mut runs = Vec::new();
        let mut first = Vec::new();
        for results in [
            "pass greets text = 'hey'",
            "fail greets: says nothing",
            "pass greets text = 'hi'",
            "skip greets: later",
            "dispute greets: the ticket says hello",
        ] {
            p.write("results.txt", &format!("{results}\n"));
            let o = p.stoic(&["gate", "src/app.js"]);
            first.push(shown(o.stdout.lines().chain(o.stderr.lines()).next().unwrap_or("")));
            runs.push(o);
        }
        same("the FAILED run's line", &first[1], &first[0])?;
        observe("allowed", &first[0])?;
        observe("denied", &first[2])?;
        observe("exits", &exits(&runs))
    }
    fn gate_refactor_declared() {
        let p = the_app()?;
        let head = p.git_out(&["rev-parse", "HEAD"])?;
        let declared = p.stoic(&["gate", "--refactor", "split app.js"]);
        let gate = p.stoic(&["gate", "src/app.js"]);
        let file: Vec<String> = p.read("stoic.refactor").lines().map(str::to_string).collect();
        ensure!(file.get(1) == Some(&format!("against {head}")), "stoic.refactor: {file:?}");
        let file: Vec<String> = file.iter().map(|l| l.replace(&head, "FULL-HASH")).collect();
        commit(&p, "T2: split app.js")?;
        let after = p.stoic(&["gate", "src/app.js"]);
        observe("declared", &shown(declared.stdout.trim_end()))?;
        observe("allowed", &shown(gate.stdout.trim_end()))?;
        observe("file", &quoted(&file))?;
        observe("exits", &exits([&declared, &gate, &after]))
    }
    fn gate_refactor_needs_a_base() {
        let p = Project::new();
        p.write("spec.stoic", S);
        p.stoic(&["lock", "."]).exit(0)?;
        let o = p.stoic(&["gate", "--refactor", "tidy"]);
        ensure!(!p.exists("stoic.refactor"), "stoic.refactor was written");
        o.out_empty()?;
        observe("error", o.stderr.trim_end())?;
        observe("exit", &o.code_value())
    }

    // ------------------------------------------------------------ the base
    fn gate_base() {
        let since = |o: &Run| -> Result<String, String> {
            o.exit(2)?;
            let line = shown(o.stderr.lines().next().unwrap_or(""));
            let (_, after) = line.split_once(" since ").ok_or_else(|| line.clone())?;
            Ok(after.split(" and").next().unwrap_or("").to_string())
        };
        let p = the_app()?;
        let against = since(&p.stoic(&["gate", "src/app.js", "--against", "main"]))?;
        p.git(&["commit", "-q", "--amend", "-m", "greet"])?;
        let head = since(&p.stoic(&["gate", "src/app.js"]))?;
        p.git(&["update-ref", "refs/remotes/origin/main", "HEAD"])?;
        p.git(&["checkout", "-q", "-b", "topic"])?;
        p.write("notes.txt", "more\n");
        commit(&p, "more")?;
        let merge_base = since(&p.stoic(&["gate", "src/app.js"]))?;
        let nope = p.stoic(&["gate", "src/app.js", "--against", "nope"]);
        nope.exit(2)?;
        observe("bases", &quoted(&[against, head, merge_base]))?;
        observe("nope", &shown(nope.stderr.lines().next().unwrap_or("")))
    }
    fn gate_base_subject_and_main() {
        let since = |o: &Run| -> Result<String, String> {
            o.exit(2)?;
            let line = shown(o.stderr.lines().next().unwrap_or(""));
            let (_, after) = line.split_once(" since ").ok_or_else(|| line.clone())?;
            Ok(after.split(" and").next().unwrap_or("").to_string())
        };
        let p = the_app()?;
        p.git(&["commit", "-q", "--amend", "-m", "greet\n\nT9 is named in this body, but this is no ticket commit"])?;
        let on_main = p.stoic(&["gate", "src/app.js"]);
        let head = since(&on_main)?;
        p.git(&["checkout", "-q", "-b", "topic"])?;
        p.write("notes.txt", "more\n");
        commit(&p, "more")?;
        let on_topic = p.stoic(&["gate", "src/app.js"]);
        let merge_base = since(&on_topic)?;
        observe("bases", &quoted(&[head, merge_base]))?;
        observe("exits", &exits([&on_main, &on_topic]))
    }
    fn gate_outside_git() {
        let p = Project::new();
        p.write("spec.stoic", S);
        let before = p.stoic(&["gate", "src/a.js"]);
        before.out_empty()?;
        let lines = err_lines(&before);
        same("stderr's line count", lines.len(), 2).map_err(|e| format!("{e}\n{}", before.stderr))?;
        p.stoic(&["lock", "."]).exit(0)?;
        let after = p.stoic(&["gate", "src/a.js"]);
        after.err_empty()?;
        observe("denied", &lines[0])?;
        observe("next", &lines[1])?;
        observe("allowed", &shown(after.stdout.trim_end()))?;
        observe("exits", &exits([&before, &after]))
    }
    fn gate_json() {
        let p = the_app()?;
        let o = p.stoic(&["gate", "src/app.js", "README.md", "--format", "json"]);
        o.exit(2)?;
        o.err_empty()?;
        let v = o.json()?;
        let paths: Vec<String> = v["paths"]
            .as_array()
            .ok_or("no paths")?
            .iter()
            .map(|p| {
                format!(
                    "{{ path: '{}', allow: {}, implementation: {} }}",
                    p["path"].as_str().unwrap_or(""),
                    p["allow"],
                    p["implementation"]
                )
            })
            .collect();
        ensure!(v["paths"][0]["says"].as_str().is_some_and(|s| s.starts_with(WHY_CODE)), "says: {v}");
        observe(
            "shape",
            &format!("{{ allow: {}, paths: [{}], next: {} }}", v["allow"], paths.join(", "), v["next"].is_string()),
        )
    }
    fn gate_staged_checks_the_commit() {
        let p = the_app()?;
        let nothing = p.stoic(&["gate", "--staged"]);
        ensure!(nothing.stdout.is_empty() && nothing.stderr.is_empty(), "nothing staged printed something");
        p.write("README.md", "# app\n");
        p.git(&["add", "README.md"])?;
        let doc = p.stoic(&["gate", "--staged"]);
        p.write("src/app.js", "// app, changed\n");
        p.git(&["add", "src/app.js"])?;
        let code = p.stoic(&["gate", "--staged"]);
        code.exit(2)?;
        let denied = err_lines(&code)
            .into_iter()
            .find(|l| l.starts_with("deny "))
            .unwrap_or_default();
        observe("lines", &quoted(&[String::new(), doc.stdout.trim_end().to_string(), denied]))?;
        observe("exits", &exits([&nothing, &doc, &code]))
    }
    fn gate_needs_one_thing() {
        let p = Project::new();
        let runs: Vec<Run> = [
            &["gate"][..],
            &["gate", "a.js", "--staged"],
            &["gate", "--hook", "claude-code", "a.js"],
            &["gate", "--install", "git", "--format", "json"],
        ]
        .iter()
        .map(|a| p.stoic(a))
        .collect();
        let mut errors = Vec::new();
        for o in &runs {
            o.out_empty()?;
            errors.push(o.stderr.lines().next().unwrap_or("").to_string());
        }
        observe("errors", &quoted(&errors))?;
        observe("exits", &exits(&runs))
    }

    // ------------------------------------------------------------ the hooks
    fn gate_hook_claude_code() {
        let p = the_app()?;
        let write = hook(&p, "claude-code", &claude_write(&p));
        write.out_empty()?;
        let lines = err_lines(&write);
        same("stderr's line count", lines.len(), 2).map_err(|e| format!("{e}\n{}", write.stderr))?;
        let readme = p.path("README.md").display().to_string();
        let edit = hook(&p, "claude-code", &claude_event(&p, "Edit", serde_json::json!({
            "file_path": readme, "old_string": "a", "new_string": "b", "replace_all": false,
        })));
        silent(&edit)?;
        let bash = hook(&p, "claude-code", &claude_event(&p, "Bash", serde_json::json!({
            "command": "npm test", "description": "Run test suite", "timeout": 120000, "run_in_background": false,
        })));
        silent(&bash)?;
        observe("denied", &lines[0])?;
        observe("next", &lines[1])?;
        observe("exits", &exits([&write, &edit, &bash]))
    }
    fn gate_hook_allows_once_locked() {
        let p = the_app()?;
        spec_change(&p)?;
        p.stoic(&["lock", "spec"]).exit(0)?;
        let project = p.dir.display().to_string();
        let o = stoic_with(
            &p,
            "spec",
            &["gate", "--hook", "claude-code"],
            &claude_write(&p).to_string(),
            &[("CLAUDE_PROJECT_DIR", project.as_str())],
        );
        silent(&o)?;
        observe("exit", &o.code_value())
    }
    fn gate_hook_codex_patch() {
        let p = the_app()?;
        let event = |patch: &str| {
            serde_json::json!({
                "session_id": "thr_123",
                "transcript_path": "/workspace/.codex/rollout.jsonl",
                "cwd": p.dir.display().to_string(),
                "hook_event_name": "PreToolUse",
                "model": "example-model",
                "permission_mode": "default",
                "turn_id": "turn_1",
                "tool_name": "apply_patch",
                "tool_use_id": "call_1",
                "tool_input": {"command": patch},
            })
        };
        let both = "*** Begin Patch\n*** Update File: README.md\n@@\n-a\n+b\n*** Add File: src/b.js\n+x\n*** End Patch\n";
        let docs = "*** Begin Patch\n*** Update File: README.md\n@@\n-a\n+b\n*** End Patch\n";
        let first = hook(&p, "codex", &event(both));
        let second = hook(&p, "codex", &event(docs));
        silent(&second)?;
        observe("denied", &first_err(&first))?;
        observe("exits", &exits([&first, &second]))
    }
    fn gate_hook_gemini_and_factory() {
        let p = the_app()?;
        let cwd = p.dir.display().to_string();
        let gemini = |tool: &str, input: serde_json::Value| {
            serde_json::json!({
                "session_id": "s1", "transcript_path": "/t", "cwd": cwd, "hook_event_name": "BeforeTool",
                "timestamp": "2026-11-29T00:00:00Z", "tool_name": tool, "tool_input": input,
            })
        };
        let factory = |tool: &str, input: serde_json::Value| {
            serde_json::json!({
                "session_id": "abc123", "transcript_path": "/Users/.../.factory/projects/.../session.jsonl",
                "cwd": cwd, "permission_mode": "off", "hook_event_name": "PreToolUse",
                "tool_name": tool, "tool_input": input,
            })
        };
        let new_js = p.path("src/new.js").display().to_string();
        let runs = [
            hook(&p, "gemini-cli", &gemini("write_file", serde_json::json!({"file_path": "src/app.js", "content": "x"}))),
            hook(&p, "gemini-cli", &gemini("replace", serde_json::json!({"file_path": "tests/app.test.js", "old_string": "a", "new_string": "b", "instruction": "fix"}))),
            hook(&p, "factory-droid", &factory("Create", serde_json::json!({"file_path": new_js, "content": "file content"}))),
            hook(&p, "factory-droid", &factory("ApplyPatch", serde_json::json!({"input": "no patch here"}))),
        ];
        let lines: Vec<String> = runs.iter().map(first_err).collect();
        observe("lines", &quoted(&lines))?;
        observe("exits", &exits(&runs))
    }
    fn gate_hook_fails_closed() {
        let p = the_app()?;
        let bad = stoic_with(&p, ".", &["gate", "--hook", "claude-code"], "{ not json", &[]);
        let lines = err_lines(&bad);
        same("stderr's line count", lines.len(), 1).map_err(|e| format!("{e}\n{}", bad.stderr))?;
        let start = "stoic gate: the claude-code hook event isn't JSON (";
        ensure!(lines[0].starts_with(start), "{}", lines[0]);
        let unknown = stoic_with(&p, ".", &["gate", "--hook", "cursor"], "{}", &[]);
        unknown.out_empty()?;
        observe("start", start)?;
        observe("unknown", unknown.stderr.lines().next().unwrap_or(""))?;
        observe("exits", &exits([&bad, &unknown]))
    }

    // ------------------------------------------- installing the adapters
    fn gate_install_all() {
        let p = Project::new();
        p.git_init()?;
        let first = p.stoic(&["gate", "--install", "all", "--lock", "spec/stoic.lock"]);
        let again = p.stoic(&["gate", "--install", "all", "--lock", "spec/stoic.lock"]);
        first.err_empty()?;
        again.err_empty()?;
        let codex = json_file(&p, ".codex/hooks.json")?;
        same(
            "the codex group",
            stoic_value(&codex),
            "{ hooks: { PreToolUse: [{ hooks: [{ command: 'stoic gate --hook codex --lock spec/stoic.lock', timeout: 30, type: 'command' }], matcher: '^(apply_patch|Edit|Write)$' }] } }".to_string(),
        )?;
        ensure!(p.read("AGENTS.md").contains("## Spec first"), "AGENTS.md: {}", p.read("AGENTS.md"));
        observe("first", &quoted(&out_lines(&first)))?;
        observe("again", &quoted(&out_lines(&again)))?;
        observe("claude", &stoic_value(&json_file(&p, ".claude/settings.json")?))?;
        observe("gemini", &stoic_value(&json_file(&p, ".gemini/settings.json")?))?;
        observe("factory", &stoic_value(&json_file(&p, ".factory/hooks.json")?))?;
        observe("exits", &exits([&first, &again]))
    }
    fn gate_install_keeps_settings() {
        let p = Project::new();
        let settings = "{ \"permissions\": { \"allow\": [\"Bash(ls)\"] }, \"hooks\": { \"Stop\": [] } }\n";
        p.write(".claude/settings.json", settings);
        p.write("AGENTS.md", "# Agents\n\nBe kind.\n");
        let o = p.stoic(&["gate", "--install", "claude-code", "agents-md"]);
        o.exit(0)?;
        let v = json_file(&p, ".claude/settings.json")?;
        let keys = |v: &serde_json::Value| -> Vec<String> {
            v.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default()
        };
        // serde_json sorts keys, so the order is read from the text.
        let text = p.read(".claude/settings.json");
        let at = |k: &str| text.find(&format!("\"{k}\"")).unwrap_or(usize::MAX);
        let mut top = keys(&v);
        top.sort_by_key(|k| at(k));
        let mut hooks = keys(&v["hooks"]);
        hooks.sort_by_key(|k| at(k));
        ensure!(v["permissions"]["allow"] == serde_json::json!(["Bash(ls)"]), "permissions: {v}");
        let section: Vec<String> = p.read("AGENTS.md").lines().take(6).map(str::to_string).collect();
        observe("lines", &quoted(&out_lines(&o)))?;
        observe("keys", &format!("{{ top: {}, hooks: {} }}", quoted(&top), quoted(&hooks)))?;
        observe("section", &quoted(&section))
    }
    fn gate_install_git() {
        let p = the_app()?;
        let install = p.stoic(&["gate", "--install", "git"]);
        let hook_lines: Vec<String> = p
            .read(".git/hooks/pre-commit")
            .lines()
            .filter(|l| !l.starts_with("# "))
            .map(str::to_string)
            .collect();
        let head = p.git_out(&["rev-parse", "HEAD"])?;
        p.write("src/app.js", "// app, changed\n");
        // A commit as an agent makes it: hooks on, stoic on PATH.
        let bin_dir = std::path::Path::new(support::bin()).parent().expect("bin dir").to_path_buf();
        let path = format!("{}:{}", bin_dir.display(), std::env::var("PATH").unwrap_or_default());
        let commit = support::command("git")
            .current_dir(&p.dir)
            .env("PATH", path)
            .args(["-c", "user.name=a", "-c", "user.email=a@b.invalid", "-c", "commit.gpgsign=false", "commit", "-q", "-am", "T2: change"])
            .output()
            .map_err(|e| format!("git: {e}"))?;
        let commit = Run::from(commit);
        ensure!(commit.code != Some(0), "the commit went through:\n{}", commit.stderr);
        same("HEAD", p.git_out(&["rev-parse", "HEAD"])?, head)?;
        let denied = err_lines(&commit).into_iter().find(|l| l.starts_with("deny ")).unwrap_or_default();
        let other = Project::new();
        other.git_init()?;
        other.write(".git/hooks/pre-commit", "#!/bin/sh\necho mine\n");
        let refused = other.stoic(&["gate", "--install", "git"]);
        same("the hook", other.read(".git/hooks/pre-commit"), "#!/bin/sh\necho mine\n".to_string())?;
        observe("installed", install.stdout.trim_end())?;
        observe("hook", &quoted(&hook_lines))?;
        observe("commit", &denied)?;
        observe("refused", refused.stdout.trim_end())?;
        observe("exits", &exits([&install, &refused]))
    }
    fn gate_install_git_worktree() {
        let p = Project::new();
        p.write("spec/app.stoic", APP);
        p.write("src/app.js", "// app\n");
        p.git_init()?;
        p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"]).exit(0)?;
        commit(&p, "T1: greet")?;
        p.stoic(&["gate", "--install", "git", "--lock", "spec/stoic.lock"]).exit(0)?;
        let wt = Project::new();
        p.git(&["worktree", "add", "-q", "-b", "ticket", &wt.dir.to_string_lossy()])?;
        wt.write("src/app.js", "// app, changed\n");
        // A commit as an agent makes it: hooks on, stoic on PATH.
        let bin_dir = std::path::Path::new(support::bin()).parent().expect("bin dir").to_path_buf();
        let sep = if cfg!(windows) { ";" } else { ":" };
        let path = format!("{}{sep}{}", bin_dir.display(), std::env::var("PATH").unwrap_or_default());
        let commit = support::command("git")
            .current_dir(&wt.dir)
            .env("PATH", path)
            .args(["-c", "user.name=a", "-c", "user.email=a@b.invalid", "-c", "commit.gpgsign=false", "commit", "-q", "-am", "T2: change"])
            .output()
            .map_err(|e| format!("git: {e}"))?;
        let commit = Run::from(commit);
        ensure!(commit.code != Some(0), "the commit went through:\n{}", commit.stderr);
        let denied = err_lines(&commit).into_iter().find(|l| l.starts_with("deny ")).unwrap_or_default();
        observe("commit", &denied)
    }
    fn gate_install_results() {
        let p = the_app()?;
        let o = p.stoic(&[
            "gate", "--install", "claude-code", "git", "agents-md", "--lock", "spec/stoic.lock", "--results", "target/results.txt",
        ]);
        o.err_empty()?;
        let settings: serde_json::Value =
            serde_json::from_str(&p.read(".claude/settings.json")).map_err(|e| format!("settings.json: {e}"))?;
        let claude = settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"].as_str().unwrap_or("").to_string();
        let hook = p.read(".git/hooks/pre-commit").lines().last().unwrap_or("").to_string();
        let agents_md = p.read("AGENTS.md");
        let agents = agents_md
            .split('`')
            .find(|s| s.starts_with("stoic gate PATH"))
            .ok_or_else(|| format!("AGENTS.md names no stoic gate PATH:\n{agents_md}"))?;
        ensure!(agents_md.contains("`target/results.txt`"), "AGENTS.md doesn't say where results are:\n{agents_md}");
        observe("claude", &claude)?;
        observe("hook", &hook)?;
        observe("agents", agents)?;
        observe("exit", &o.code.map_or("none".to_string(), |c| c.to_string()))
    }
    fn gate_install_unknown() {
        let p = Project::new();
        let o = p.stoic(&["gate", "--install", "cursor"]);
        o.out_empty()?;
        p.names_are(&[])?;
        observe("error", o.stderr.lines().next().unwrap_or(""))?;
        observe("exit", &o.code_value())
    }
}
