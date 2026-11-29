//! Agent tools' hooks, translated into `stoic gate`: `--hook TOOL` reads
//! the tool's pre-write event on stdin and answers in its protocol, and
//! `--install TOOL` writes the config that makes the tool ask. Only tools
//! whose hook protocol is documented, and can block a write, are here; see
//! docs/research/06-agent-hooks.md for each one's source and the rest.

use std::path::{Path, PathBuf};

use crate::gate::{self, Options, Verdict};

/// A tool `--hook` and `--install` serve: its pre-write hook, checked
/// against its own documentation (docs/research/06-agent-hooks.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tool {
    /// As `--hook` and `--install` name it.
    pub name: &'static str,
    /// The tools of its events that write files: an event of one is gated,
    /// any other allowed (the gate can't see what a shell command writes).
    writes: &'static [&'static str],
    /// The environment variable it sets to the project folder, if any.
    project_env: Option<&'static str>,
    /// The project config file `--install` adds the hook to.
    pub config: &'static str,
    /// Where in it: the keys to the array of hook groups.
    key_path: &'static [&'static str],
    /// The group's matcher.
    matcher: &'static str,
    /// The command handler's `timeout`, in the unit the tool reads.
    timeout: u64,
    /// What `--install` adds after its line, if anything.
    note: &'static str,
}

/// Every tool with an adapter.
pub const ADAPTERS: &[Tool] = &[
    Tool {
        name: "claude-code",
        writes: &["Write", "Edit", "MultiEdit", "NotebookEdit"],
        project_env: Some("CLAUDE_PROJECT_DIR"),
        config: ".claude/settings.json",
        key_path: &["hooks", "PreToolUse"],
        matcher: "Write|Edit|MultiEdit|NotebookEdit",
        timeout: 30,
        note: "",
    },
    Tool {
        name: "codex",
        writes: &["apply_patch", "Edit", "Write"],
        project_env: None,
        config: ".codex/hooks.json",
        key_path: &["hooks", "PreToolUse"],
        matcher: "^(apply_patch|Edit|Write)$",
        timeout: 30,
        note: " (Codex runs it once you trust it: /hooks in Codex)",
    },
    Tool {
        name: "gemini-cli",
        writes: &["write_file", "replace"],
        project_env: Some("GEMINI_PROJECT_DIR"),
        config: ".gemini/settings.json",
        key_path: &["hooks", "BeforeTool"],
        matcher: "write_file|replace",
        timeout: 30000,
        note: "",
    },
    Tool {
        name: "factory-droid",
        writes: &["Create", "Edit", "ApplyPatch"],
        project_env: Some("FACTORY_PROJECT_DIR"),
        config: ".factory/hooks.json",
        key_path: &["PreToolUse"],
        matcher: "Create|Edit|ApplyPatch",
        timeout: 30,
        note: "",
    },
];

/// What `--hook` takes.
pub const TOOLS: &[&str] = &["claude-code", "codex", "gemini-cli", "factory-droid"];

/// What `--install` takes, besides `all`.
pub const INSTALLS: &[&str] = &[
    "claude-code",
    "codex",
    "gemini-cli",
    "factory-droid",
    "git",
    "agents-md",
    "skill",
];

/// What `--install all` writes: every agent tool, AGENTS.md and the skill, not git's
/// hook, which is opt-in by name.
const ALL: &[&str] = &[
    "claude-code",
    "codex",
    "gemini-cli",
    "factory-droid",
    "agents-md",
    "skill",
];

/// A hook's answer: what to print, and the exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub stdout: String,
    pub stderr: String,
    pub exit: u8,
}

impl Answer {
    fn allow() -> Answer {
        Answer {
            stdout: String::new(),
            stderr: String::new(),
            exit: 0,
        }
    }

    fn deny(why: String) -> Answer {
        Answer {
            stdout: String::new(),
            stderr: format!("{why}\n"),
            exit: 2,
        }
    }
}

/// The tool named `name`, as `--hook` takes it.
pub fn tool(name: &str) -> Option<&'static Tool> {
    ADAPTERS.iter().find(|t| t.name == name)
}

/// What `--install NAME` writes: `all`, or one of [`INSTALLS`].
pub fn installs(name: &str) -> Option<Vec<&'static str>> {
    if name == "all" {
        return Some(ALL.to_vec());
    }
    INSTALLS
        .iter()
        .copied()
        .find(|t| *t == name)
        .map(|t| vec![t])
}

/// The files a patch in the apply_patch format writes: each `*** Add
/// File:`, `*** Update File:`, `*** Delete File:` and `*** Move to:` line.
pub fn patch_paths(patch: &str) -> Vec<String> {
    const HEADS: &[&str] = &[
        "*** Add File: ",
        "*** Update File: ",
        "*** Delete File: ",
        "*** Move to: ",
    ];
    patch
        .lines()
        .filter_map(|l| {
            let l = l.trim_start();
            HEADS.iter().find_map(|h| l.strip_prefix(h))
        })
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// The paths a tool call's input writes: its `file_path`, `notebook_path`
/// or `filepath`, and the files of any apply_patch patch among its texts.
fn input_paths(input: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["file_path", "notebook_path", "filepath"] {
        if let Some(p) = input
            .get(key)
            .and_then(serde_json::Value::as_str)
            .filter(|p| !p.is_empty())
        {
            out.push(p.to_string());
        }
    }
    let mut texts = Vec::new();
    match input {
        serde_json::Value::String(s) => texts.push(s.as_str()),
        serde_json::Value::Object(m) => {
            texts.extend(m.values().filter_map(serde_json::Value::as_str));
        }
        _ => {}
    }
    for t in texts {
        if t.contains("*** Begin Patch")
            || t.contains("*** Update File: ")
            || t.contains("*** Add File: ")
        {
            out.extend(patch_paths(t));
        }
    }
    out
}

/// `--hook TOOL`: the answer to the event `input`. A deny is exit 2 with
/// the reason on stderr, which each of these tools shows the model.
pub fn answer(tool: &Tool, input: &str, o: &Options) -> Answer {
    let event: serde_json::Value = match serde_json::from_str(input) {
        Ok(v) => v,
        Err(e) => {
            // Fail closed: an event the gate can't read could be a write.
            return Answer::deny(format!(
                "stoic gate: the {} hook event isn't JSON ({e}), so nothing is allowed",
                tool.name
            ));
        }
    };
    let name = event
        .get("tool_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if !tool.writes.contains(&name) {
        return Answer::allow();
    }
    let cwd = event
        .get("cwd")
        .and_then(serde_json::Value::as_str)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let raw = input_paths(event.get("tool_input").unwrap_or(&serde_json::Value::Null));
    if raw.is_empty() {
        return Answer::deny(format!(
            "stoic gate: deny {name}: it names no file the gate can check, so it isn't allowed\n\
             next: write the file with a tool call that names its path."
        ));
    }
    let abs: Vec<PathBuf> = raw
        .iter()
        .map(|p| {
            let p = Path::new(p);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                cwd.join(p)
            }
        })
        .collect();
    // The lock and the results are named from the project's folder: the
    // one the tool says, else the git work tree's top, else its cwd.
    let project = tool
        .project_env
        .and_then(std::env::var_os)
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .or_else(|| {
            crate::lock::git(&cwd, &["rev-parse", "--show-toplevel"])
                .ok()
                .map(|t| PathBuf::from(t.trim()))
        })
        .unwrap_or_else(|| cwd.clone());
    let _ = std::env::set_current_dir(&project);
    let paths: Vec<(String, PathBuf)> = raw
        .iter()
        .zip(abs)
        .map(|(given, abs)| (shown_from(&abs, given), abs))
        .collect();
    let verdict: Verdict = gate::gate(&paths, o);
    if verdict.allow() {
        return Answer::allow();
    }
    Answer::deny(verdict.reason())
}

/// `abs` as named from the current folder when it's under it, else as the
/// event gave it; `/`-separated.
fn shown_from(abs: &Path, given: &str) -> String {
    let here = std::env::current_dir()
        .ok()
        .and_then(|h| crate::lock::canonical(&h).ok());
    let rel = here.and_then(|h| crate::lock::relative(abs, &h).ok());
    match rel {
        Some(r) if !r.starts_with("..") => r,
        _ => given.replace('\\', "/"),
    }
}

/// The command a hook config runs: `stoic gate --hook TOOL`, with
/// `--lock LOCK` unless it's the default.
fn hook_command(tool: &str, o: &Options) -> String {
    format!("stoic gate --hook {tool}{}", paths_args(o))
}

/// ` --lock LOCK` unless it's `stoic.lock`, then ` --results RESULTS`
/// unless it's `results.txt`: what every installed command carries.
fn paths_args(o: &Options) -> String {
    let mut args = String::new();
    if o.lock != Path::new("stoic.lock") {
        args.push_str(&format!(" --lock {}", slashed(&o.lock)));
    }
    if o.results != Path::new("results.txt") {
        args.push_str(&format!(" --results {}", slashed(&o.results)));
    }
    args
}

/// `path` with `/` for every separator.
fn slashed(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

/// `--install TOOL`: one line per file, `Ok` when written or already there.
pub fn install(name: &str, o: &Options, force: bool) -> Vec<Result<String, String>> {
    match name {
        "git" => vec![install_git(o)],
        "skill" => crate::skill::install(force),
        "agents-md" => vec![install_agents_md(o)],
        _ => match tool(name) {
            Some(t) => {
                let mut handler = serde_json::json!({
                    "type": "command",
                    "command": hook_command(t.name, o),
                    "timeout": t.timeout,
                });
                if t.name == "gemini-cli" {
                    handler["name"] = serde_json::json!("stoic-gate");
                }
                let entry = serde_json::json!({"matcher": t.matcher, "hooks": [handler]});
                vec![
                    install_json(Path::new(t.config), t.key_path, entry).map(|l| {
                        if l.starts_with("unchanged") {
                            l
                        } else {
                            format!("{l}{}", t.note)
                        }
                    }),
                ]
            }
            None => Vec::new(),
        },
    }
}

/// `entry` appended to the array at `key_path` in the JSON file at `path`
/// (created when missing), unless an entry there runs `stoic gate --hook`.
fn install_json(
    path: &Path,
    key_path: &[&str],
    entry: serde_json::Value,
) -> Result<String, String> {
    let shown = path.display().to_string().replace('\\', "/");
    let text = match std::fs::read_to_string(path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("skipped    {shown} (reading it: {e})")),
    };
    let new = match &text {
        None => {
            let mut v = serde_json::Value::Array(vec![entry]);
            for k in key_path.iter().rev() {
                let mut m = serde_json::Map::new();
                m.insert(k.to_string(), v);
                v = serde_json::Value::Object(m);
            }
            format!("{}\n", serde_json::to_string_pretty(&v).expect("JSON"))
        }
        Some(t) => {
            let parsed: serde_json::Value = match serde_json::from_str(t) {
                Ok(v) => v,
                Err(e) => {
                    return Err(format!(
                        "skipped    {shown} (it isn't JSON stoic can edit: {e}; add the hook by hand)"
                    ));
                }
            };
            let there = crate::jsonedit::at(&parsed, key_path)
                .and_then(serde_json::Value::as_array)
                .is_some_and(|a| {
                    a.iter()
                        .any(|e| e.to_string().contains("stoic gate --hook"))
                });
            if there {
                return Ok(format!("unchanged  {shown} (it already runs stoic gate)"));
            }
            match crate::jsonedit::append(t, key_path, &entry) {
                Ok(new) if serde_json::from_str::<serde_json::Value>(&new).is_ok() => new,
                Ok(_) | Err(_) => {
                    return Err(format!(
                        "skipped    {shown} (its {} isn't where stoic can add a hook; add it by hand)",
                        key_path.join(".")
                    ));
                }
            }
        }
    };
    write(path, &new)?;
    Ok(match text {
        None => format!("created    {shown}"),
        Some(_) => format!("updated    {shown} (added the stoic gate hook; the rest is as it was)"),
    })
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    let shown = path.display();
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("skipped    {shown} (creating its folder: {e})"))?;
    }
    std::fs::write(path, text).map_err(|e| format!("skipped    {shown} (writing it: {e})"))
}

/// The line git's pre-commit hook runs.
fn pre_commit_line(o: &Options) -> String {
    format!("stoic gate --staged{}", paths_args(o))
}

/// Git's pre-commit hook, where git looks for it (`core.hooksPath`
/// included); an existing hook is never replaced.
fn install_git(o: &Options) -> Result<String, String> {
    let line = pre_commit_line(o);
    let dir = crate::lock::git(Path::new("."), &["rev-parse", "--git-path", "hooks"])
        .map_err(|_| "skipped    pre-commit (this folder isn't in a git repository)".to_string())?;
    let path = PathBuf::from(dir.trim()).join("pre-commit");
    let shown = path.display().to_string().replace('\\', "/");
    if let Ok(existing) = std::fs::read_to_string(&path) {
        if existing.contains("stoic gate --staged") {
            return Ok(format!("unchanged  {shown} (it already runs stoic gate)"));
        }
        return Err(format!(
            "skipped    {shown} (a hook is there already, and stoic never replaces one: add the line `{line} || exit 1` to it)"
        ));
    }
    let text = format!(
        "#!/bin/sh\n# Written by stoic gate --install git: spec first, checked on what each commit stages.\n# Git runs this with sh on every platform, Git for Windows included.\nexec {line}\n"
    );
    write(&path, &text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    Ok(format!("created    {shown}"))
}

/// Where AGENTS.md's section starts and ends.
const BEGIN: &str = "<!-- stoic gate: begin -->";
const END: &str = "<!-- stoic gate: end -->";

/// The section AGENTS.md gets.
pub fn agents_section(o: &Options) -> String {
    let lock = o.lock.display().to_string().replace('\\', "/");
    let lock_arg = if o.lock == Path::new("stoic.lock") {
        String::new()
    } else {
        format!(" --lock {lock}")
    };
    let dir = gate::lock_dir(&o.lock)
        .display()
        .to_string()
        .replace('\\', "/");
    let gate_args = paths_args(o);
    let results = slashed(&o.results);
    format!(
        "{BEGIN}
## Spec first

This project writes the spec before the code. Implementation code (what `{dir}/stoic.code`
lists, or without it every file in the project but specs, tests, docs, hidden and ignored ones) may be
written only once the ticket's spec change is in the `.stoic` files, compiles and is locked
in `{lock}`:

1. Change the spec for the ticket.
2. Review what the change did: `stoic check {dir}{lock_arg}`.
3. Relock: `stoic lock {dir}{lock_arg}`.
4. Write the code and the tests.

Before writing a file, ask the gate: `stoic gate PATH{gate_args}`.
Exit 0 allows it; exit 2 denies it, with the reason and the one thing to do next. Agent
tools with a pre-write hook ask it for you, and git's pre-commit hook asks it for each
commit where it is installed: `stoic gate --staged{gate_args}`.
Fixing code to meet the spec as it is needs a failing locked test in the results first
(run the tests so they write `{results}`). A ticket that changes no behaviour says so
with `stoic gate --refactor \"WHY\"{lock_arg}`. Never edit `{lock}` by hand to get past
the gate.
{END}
"
    )
}

/// AGENTS.md's section: added, or replaced between its markers.
fn install_agents_md(o: &Options) -> Result<String, String> {
    let path = Path::new("AGENTS.md");
    let section = agents_section(o);
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            write(path, &section)?;
            Ok("created    AGENTS.md".to_string())
        }
        Err(e) => Err(format!("skipped    AGENTS.md (reading it: {e})")),
        Ok(text) => {
            let new = match (text.find(BEGIN), text.find(END)) {
                (Some(b), Some(e)) if e > b => {
                    let after = &text[e + END.len()..];
                    let after = after.strip_prefix('\n').unwrap_or(after);
                    format!("{}{section}{after}", &text[..b])
                }
                _ => {
                    let sep = if text.ends_with("\n\n") || text.is_empty() {
                        ""
                    } else if text.ends_with('\n') {
                        "\n"
                    } else {
                        "\n\n"
                    };
                    format!("{text}{sep}{section}")
                }
            };
            if new == text {
                return Ok("unchanged  AGENTS.md (its stoic gate section is current)".to_string());
            }
            write(path, &new)?;
            Ok("updated    AGENTS.md (its stoic gate section; the rest is as it was)".to_string())
        }
    }
}
