# 06: Which coding-agent tools can block a write, and how `stoic gate` plugs in

Vendor facts were checked against each vendor's own docs or source in November
2026; these products change often, so re-check a row before relying on it. A fact
marked **unverified** could not be confirmed from an official source, and no
adapter depends on it.

"Spec first" used to be prose in CONTRIBUTING and in `stoic brief`. An agent that
skips it is caught late, at `verify` or review. Some tools now run a hook before
the agent writes a file, and the hook can block the write. Stoic can use that to
enforce spec first at write time. `stoic gate` is the harness-neutral core:
`stoic gate PATH` says allow (exit 0) or deny (exit 2) with one reason and one
next step. `stoic gate --hook TOOL` reads a tool's event on stdin and answers in
the tool's own protocol. `stoic gate --install TOOL` writes the tool's config.
This note covers which tools have such a hook, what each one's protocol is, and
which of them Stoic targets.

## 1. The tools

| Tool | Hook before a write | Can it block? | Project config | Protocol | Source | Status |
|---|---|---|---|---|---|---|
| **Claude Code** | `PreToolUse`, matcher on `Write\|Edit\|NotebookEdit` | Yes | `.claude/settings.json` → `hooks.PreToolUse` | stdin JSON with `tool_name` and `tool_input.file_path`. Exit 2 blocks, and stderr goes to the model as the reason. Or exit 0 with `hookSpecificOutput.permissionDecision: "deny"`. Other exit codes don't block. | [code.claude.com/docs/en/hooks](https://code.claude.com/docs/en/hooks) | Verified; also tested live (§3) |
| **OpenAI Codex CLI** | `PreToolUse`. The matcher `^(apply_patch\|Edit\|Write)$` reports `tool_name: "apply_patch"` | Yes | `.codex/hooks.json` → `hooks.PreToolUse`, or `[[hooks.PreToolUse]]` in `.codex/config.toml` | The patch text is in `tool_input.command`, and the files are named in its `*** Add/Update/Delete File:` and `*** Move to:` headers. Exit 2 with stderr blocks. Project hooks run only after the user trusts them with `/hooks`. | [learn.chatgpt.com/docs/hooks.md](https://learn.chatgpt.com/docs/hooks.md) | Verified |
| **Gemini CLI** (replaced by Antigravity CLI for unpaid-tier and Google One users since June 2026) | `BeforeTool`, matcher `write_file\|replace` | Yes | `.gemini/settings.json` → `hooks.BeforeTool` | `tool_input.file_path`. Exit 2 blocks, and stderr goes to the agent. Or `{decision:"deny", reason}`. `timeout` is in ms. | [geminicli.com/docs/hooks/reference](https://geminicli.com/docs/hooks/reference/) | Verified |
| **Factory Droid** | `PreToolUse`, tools `Create`, `Edit`, `ApplyPatch` | Yes | `.factory/hooks.json` → top-level `PreToolUse` (no `hooks` wrapper), or `hooks` in `.factory/settings.json`; `hooks.json` wins per event | `tool_input.file_path`. The docs show a verbatim example for `Create`. `ApplyPatch` has no `file_path`. Exit 2 with stderr blocks. | [docs.factory.com/reference/hooks-reference](https://docs.factory.com/reference/hooks-reference) | Verified (`Edit`'s fields implied, not shown) |
| Cursor | `preToolUse`, matcher `Write`. There is no before-edit event; `afterFileEdit` runs after the edit | Yes | `.cursor/hooks.json` (`version: 1`). Cursor says it can load third-party hooks such as Claude Code's (exact paths unconfirmed) | `{permission:"deny", agent_message}`, or exit 2. Invalid JSON from the hook blocks. | [cursor.com/docs/agent/hooks](https://cursor.com/docs/agent/hooks) | `Write`'s `tool_input` fields **unverified** |
| GitHub Copilot (CLI, cloud agent, VS Code) | `preToolUse` (camelCase), plus a Claude-style `PreToolUse` alias | Yes. Exit 2 or any other non-zero exit denies. A timeout allows. | `.github/hooks/*.json` (`version: 1`; the cloud agent reads it only from the default branch). The CLI also reads `.claude/settings*.json` | Top-level `{permissionDecision:"deny", permissionDecisionReason}`. `toolArgs` can be a JSON string. | [docs.github.com/…/hooks-reference](https://docs.github.com/en/copilot/reference/hooks-reference) | Argument names of `create`/`edit` **unverified** |
| Windsurf / Cascade, now Devin | `PreToolUse`, tools `write\|edit\|apply_patch\|notebook_edit` | Yes (exit 2) | `.devin/hooks.v1.json`. Also loads `.claude/settings*.json` | `{decision:"block", reason}` | [docs.devin.ai/…/hooks](https://docs.devin.ai/cli/extensibility/hooks/overview.md) | Write fields **unverified**. The old `.windsurf/hooks.json` docs now redirect. |
| Antigravity (Gemini CLI's successor for some tiers) | `PreToolUse`, `write_to_file\|replace_file_content\|…` | Yes, by JSON | `.agents/hooks.json` | `toolCall.args.TargetFile`. stdout `{decision:"deny", reason}` | [antigravity.google/docs/hooks.md](https://antigravity.google/docs/hooks.md) | Exit codes **unverified** |
| Qwen Code | `PreToolUse`, `write_file\|edit` | Yes (exit 2) | `.qwen/settings.json` → `hooks.PreToolUse` | Claude-shaped | [QwenLM/qwen-code docs/users/features/hooks.md](https://github.com/QwenLM/qwen-code/blob/main/docs/users/features/hooks.md) | The `file_path` field isn't in the docs: **unverified** |
| Augment CLI | `PreToolUse`, `edit\|write` | Yes (exit 2). A timeout or crash lets the tool run | `.augment/settings.json` | `edit` uses `tool_input.path` | [docs.augmentcode.com/cli/hooks](https://docs.augmentcode.com/cli/hooks) | `write`'s fields **unverified** |
| Kiro | `PreToolUse`, matcher category `write` | Yes. Any non-zero exit blocks | `.kiro/hooks/*.json` (`version: "v1"`) | stderr goes to the agent | [kiro.dev/docs/hooks](https://kiro.dev/docs/hooks/) | Write `tool_input` fields **unverified** |
| Continue `cn` CLI | `PreToolUse` (Claude-compatible) | Yes (exit 2) | `.continue/settings.json`. Also loads `.claude/settings*.json` | `Write` names its path `filepath`; `Edit` names it `file_path` | [continuedev/continue extensions/cli/src/hooks](https://github.com/continuedev/continue/tree/main/extensions/cli/src/hooks) | From source only (no docs page) |
| JetBrains Junie CLI (EAP) | `PreToolUse`, `Write\|Edit\|apply_patch` | Yes (exit 2) | Project hooks are **ignored by default**. `~/.junie/config.json` or `--config-location` | `{decision:"deny", reason}` | [junie.jetbrains.com/docs/junie-cli-hooks.html](https://junie.jetbrains.com/docs/junie-cli-hooks.html) | Verified, but user-level only |
| OpenHands | `PreToolUse` / `pre_tool_use` | Yes (exit 2) | `.openhands/hooks.json` | The reason is shown in the UI | [docs.openhands.dev/…/hooks.md](https://docs.openhands.dev/openhands/usage/customization/hooks.md) | `file_editor` argument names **unverified** |
| Cline | `PreToolUse` script | Yes, by JSON `{cancel:true, errorMessage}` | `.clinerules/hooks/PreToolUse` (VS Code); `.cline/hooks/PreToolUse.*` (CLI) | Parameters are a string map. **Not supported on Windows** | [cline/cline .clinerules/hooks/README.md](https://github.com/cline/cline/blob/main/.clinerules/hooks/README.md) | From source |
| Amp | Plugin `tool.call` → `reject-and-continue`, or a permissions `delegate` helper (exit 2 rejects) | Yes | `.amp/plugins/*.ts`, `.amp/settings.json` | Tool input field names **unverified** | [ampcode.com/permissions](https://ampcode.com/permissions) | Partly verified |
| opencode | Plugin `tool.execute.before` (in-process JavaScript) | V1 blocks by `throw` | `.opencode/plugins/` | Not a command protocol | [opencode.ai/docs](https://opencode.ai/docs/build/plugins/server) | Mostly **unverified** |
| Aider | None. `--lint-cmd` / `--test-cmd` run **after** the edit | No: a failure makes Aider try to fix it | `--auto-lint`, `--auto-test` | — | [aider.chat/docs/usage/lint-test.html](https://aider.chat/docs/usage/lint-test.html) | Verified |
| Zed agent | No hooks. Static `agent.tool_permissions` regexes on the path | Static only | Zed settings | — | [zed.dev/docs/ai/tool-permissions](https://zed.dev/docs/ai/tool-permissions) | Verified |
| Roo Code | None shipped. The repository is archived and its hooks PR never merged | — | — | — | [RooCodeInc/Roo-Code](https://github.com/RooCodeInc/Roo-Code) | Verified |
| **git** | `pre-commit` | Blocks the commit, not the write. `--no-verify` skips it | `$GIT_DIR/hooks/pre-commit`, or under `core.hooksPath` | A non-zero exit aborts. Git for Windows runs hooks with its own `sh` | [git-scm.com/docs/githooks](https://git-scm.com/docs/githooks) | Verified |
| AGENTS.md | — (advisory) | No | `AGENTS.md`, the nearest one wins | Plain Markdown, read by Codex, Cursor, Copilot, Gemini CLI, Devin, Junie, Amp, Zed, Aider, …, and Claude Code when the project has no CLAUDE.md (2.1.277 and later; with a CLAUDE.md, add `@AGENTS.md` to it) | [agents.md](https://agents.md/) | Verified |

Three things recur:

- **The Claude Code shape is a de facto standard.** Codex, Gemini CLI, Factory, Qwen,
  Augment, Continue, Kiro and OpenHands all run a command, pass it JSON with
  `tool_name` and `tool_input`, and treat exit 2 plus stderr as "block, and tell the
  model why". Most other tools also support JSON output, but exit 2 plus stderr is
  the common subset. It is also all `stoic gate` needs, so every adapter uses it.
- **Several tools say they load Claude Code's hooks:** Cursor (its docs don't name the paths),
  Copilot CLI, Devin and Continue. The Claude Code adapter may therefore also gate
  those tools. That is unverified for each of them, and their tool names differ
  (Cursor maps Claude's `Edit` to `Write`; Devin uses lowercase names), so Stoic
  doesn't claim it. A tool that reads both its own file and `.claude/` may run the
  gate twice. That is harmless, because the gate writes nothing.
- **Fail-open is common.** Claude Code proceeds when a hook exits with anything but
  2, for example when `stoic` isn't on PATH. Cursor proceeds on a crash unless
  `failClosed` is set, Augment proceeds on a timeout, and Copilot proceeds on a
  timeout. A hook is guidance at the moment of writing, not a security boundary.
  Codex's docs say so too ("a useful guardrail, not a complete enforcement
  boundary"). The boundary stays where it was: `stoic verify --against` in CI on a
  protected branch.

## 2. What Stoic targets

**Adapters generated by `stoic gate --install`:** each of these has a documented
pre-write hook that can block, and a path field confirmed in the vendor's own docs.

| `--hook` / `--install` | Writes | Gated tools | Path from |
|---|---|---|---|
| `claude-code` | `.claude/settings.json` `hooks.PreToolUse`, matcher `Write\|Edit\|MultiEdit\|NotebookEdit`, timeout 30 s | Write, Edit, MultiEdit, NotebookEdit | `file_path`, `notebook_path`, `filepath` (Continue's Write, when it reads the file) |
| `codex` | `.codex/hooks.json` `hooks.PreToolUse`, matcher `^(apply_patch\|Edit\|Write)$`, timeout 30 s | apply_patch, Edit, Write | the patch headers in `tool_input.command` |
| `gemini-cli` | `.gemini/settings.json` `hooks.BeforeTool`, matcher `write_file\|replace`, timeout 30000 ms | write_file, replace | `file_path` |
| `factory-droid` | `.factory/hooks.json` `PreToolUse`, matcher `Create\|Edit\|ApplyPatch`, timeout 30 s | Create, Edit, ApplyPatch | `file_path`, or a patch's headers among the input's texts |
| `git` (opt-in, not in `all`) | the `pre-commit` hook where git looks (`git rev-parse --git-path hooks`) | each commit, in any work tree of the repository | `stoic gate --staged` (with the same `--lock`, `--results`) |
| `agents-md` | an `AGENTS.md` section between markers | advisory, for every tool that reads AGENTS.md | — |
| `skill` | `SKILL.md` and `references/WRITING.md` in `.claude/skills/stoic/`, `.agents/skills/stoic/` and `.kiro/skills/stoic/` | guidance, for every tool that loads Agent Skills ([07](07-agent-skills.md)) | — |

Every generated command is `stoic gate --hook TOOL [--lock LOCK] [--results RESULTS]`
(each only when it isn't the default), with no shell or
node shim. The event is translated in Rust, so the same config works wherever
`stoic` is on PATH: under Git Bash, PowerShell or cmd on Windows (Claude Code, Codex
and Factory all document how they run commands there), and under sh elsewhere. A
write event whose path the gate can't find (an `ApplyPatch` without a patch) is
denied, not waved through. Any other tool's event (a shell command, a read) is
allowed silently, because the gate can't see what a shell command writes; git's
pre-commit hook and CI catch those writes.

**Not generated, for now:** Cursor, Copilot, Devin/Windsurf, Kiro, Qwen Code and
Augment. Each has a blocking hook, but the field that names the written file isn't
documented for its write tools. Antigravity's exit codes aren't documented. Cline
has no Windows support and a string-map payload. Junie ignores project hooks by
default. OpenHands' editor argument names aren't documented. Each of these is a
small translator in `src/hooks.rs` once its payload is confirmed, ideally from a
captured real event. Aider, Zed and Roo Code can't block a write at all, so for
those tools the only gate is git's hook and CI.

## 3. How the adapters were tested

- **Claude Code, live** (`claude` 2.1.332, `--permission-mode acceptEdits`), in a
  scratch folder with `.claude/settings.json` from `stoic gate --install
  claude-code`:
  - Before `stoic lock`, asking it to write `src/hello.js` was blocked. The model
    quoted the reason verbatim: `PreToolUse:Write hook error: [stoic gate --hook
    claude-code]: stoic gate: deny src/hello.js: implementation code (no stoic.code:
    …), but there is no stoic.lock yet` / `next: spec first: write this ticket's
    spec in .stoic files, then lock it: stoic lock .`. The file wasn't written, and
    the model said it would not work around the gate.
  - After `stoic lock .`, the same request wrote the file. The live run was outside
    git, so it shows the outside-git rule: a locked spec is enough.
- **Every adapter, with the documented payloads**, in `tests/self_spec/gate.rs`
  (spec: `spec/gate.stoic`):
  - Claude Code's documented PreToolUse event for Write (denied, two stderr lines),
    Edit on a doc (allowed) and Bash (allowed).
  - The same Write, run from a subfolder with `CLAUDE_PROJECT_DIR`, allowed once the
    spec change is locked.
  - Codex's documented event carrying an apply_patch patch (denied on the code file
    it adds, allowed when it touches only docs).
  - Gemini CLI's `write_file` and `replace`.
  - Factory's verbatim `Create` example, and an `ApplyPatch` without a patch (denied).
  - Non-JSON input (denied).
  - Installing: `--install all` twice (created, then unchanged); an existing
    `.claude/settings.json` keeping its keys in order; an existing `AGENTS.md`
    keeping its text.
  - git's pre-commit hook stopping a real `git commit -am` of a code change, with
    the deny line on stderr and HEAD unchanged; an existing hook never replaced.

## 4. What the gate decides

See `stoic help gate` and `spec/gate.stoic`, the contract. In short: paths that
aren't implementation code (`spec/codepaths.stoic`: what `stoic.code` beside the
lock lists, else every file in the project but specs, tests, docs, hidden and
git-ignored files) are always allowed. Implementation code is allowed only in
these cases:

- once the spec compiles, matches the lock, and the lock differs from the lock
  committed in the base (`--against`, else the last commit whose subject starts
  `T<digit>`, else the merge base with `origin/main`, then with `main`, else `HEAD`);
- while a locked test is FAILED or WRONG in `results.txt` (or `--results`; code brought to an
  unchanged spec);
- under a `stoic gate --refactor "WHY"` declared against the base.

Skills, the guidance side of the same tools (which load `SKILL.md`, from where, and what `stoic gate --install skill` writes), are in [07-agent-skills.md](07-agent-skills.md).
