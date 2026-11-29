# 07: Agent Skills, and where `stoic gate --install skill` writes Stoic's

Vendor facts were checked against each vendor's own docs in November 2026; these
products change often, so re-check a row before relying on it. A fact marked
**unverified** could not be confirmed from an official source, and no install
path depends on it.

Learning Stoic costs an agent tokens: reading the README and the guide, making
syntax mistakes, and decoding refusals. An *Agent Skill* is loaded on
demand. The tool lists only each skill's name and description, and reads the
rest only when a task calls for it. A Stoic skill can therefore teach the loop
cheaply, and cost nothing on a task that doesn't need it. Enforcement stays in
`stoic gate`, `stoic verify` and CI. The skill is guidance only.

## 1. The format

From the [Agent Skills specification](https://agentskills.io/specification) (verified):

- **Layout.** A skill is a folder holding `SKILL.md`, plus optional `scripts/`,
  `references/` and `assets/`. References should be one level deep.
- **`name`** (required): 1-64 characters from `a-z`, `0-9` and `-`. It can't
  start or end with `-` or contain `--`. It **must match the folder's name**.
- **`description`** (required): 1-1024 characters. It says what the skill does
  and when to use it, and it's what the tool decides by.
- **Optional fields:** `license`; `compatibility` (up to 500 characters);
  `metadata`, a map of string to string; and `allowed-tools`, experimental.
- **Progressive disclosure.** The tool loads each skill's name and description
  (about 100 tokens) at startup. It reads the body, recommended under 5000 tokens
  and 500 lines, when the skill activates, and other files only when the body
  points to them.

Claude Code ([code.claude.com/docs/en/skills](https://code.claude.com/docs/en/skills), verified):

- Every field is optional, and `name` defaults to the folder's.
- It accepts many extra keys (`when_to_use`, `allowed-tools`, `paths`, …) and
  ignores unknown ones.
- It cuts `description` plus `when_to_use` at 1,536 characters in its listing.
- claude.ai and the Skills API accept only the specification's fields, so Stoic
  uses only those: `name`, `description` and `metadata`.

## 2. Who loads skills, from where

| Tool | Project folder | User folder | Also reads | Source | Status |
|---|---|---|---|---|---|
| **Claude Code** | `.claude/skills/<name>/` | `~/.claude/skills/` | plugins, `--add-dir`. Not `.agents/skills` | [code.claude.com/docs/en/skills](https://code.claude.com/docs/en/skills) | Verified, and tested live (§4) |
| **OpenAI Codex** | `.agents/skills/` (from the cwd up to the repo root) | `~/.agents/skills/` | `/etc/codex/skills` | [learn.chatgpt.com/docs/build-skills](https://learn.chatgpt.com/docs/build-skills) | Verified. Legacy `~/.codex/skills` **unverified** |
| **Gemini CLI** | `.gemini/skills/` or `.agents/skills/` (`.agents` wins) | `~/.gemini/skills/`, `~/.agents/skills/` | extensions | [geminicli.com/docs/cli/skills](https://geminicli.com/docs/cli/skills/) | Verified |
| **Cursor** | `.agents/skills/`, `.cursor/skills/` | `~/.agents/skills/`, `~/.cursor/skills/` | `.claude/skills`, `.codex/skills`, and the `~` versions | [cursor.com/docs/context/skills](https://cursor.com/docs/context/skills) | Verified |
| **GitHub Copilot** (coding agent, CLI) | `.github/skills/`, `.claude/skills/`, `.agents/skills/` | `~/.copilot/skills/`, `~/.agents/skills/` | | [docs.github.com/…/about-agent-skills](https://docs.github.com/en/copilot/concepts/agents/about-agent-skills) | Verified |
| **VS Code** (Copilot) | `.github/skills/`; local sessions also `.claude/skills/`, `.agents/skills/` | `~/.copilot/skills/` | | [code.visualstudio.com/…/agent-skills](https://code.visualstudio.com/docs/copilot/customization/agent-skills) | Verified |
| **OpenCode** | `.opencode/skills/`, `.claude/skills/`, `.agents/skills/` | `~/.config/opencode/skills/`, `~/.claude/skills/`, `~/.agents/skills/` | | [opencode.ai/docs/skills](https://opencode.ai/docs/skills/) | Verified |
| **Factory Droid** | `.factory/skills/` | `~/.factory/skills/` | `.agents/skills`, `.agent/skills` | [docs.factory.com/cli/configuration/skills](https://docs.factory.com/cli/configuration/skills) | Verified |
| **Amp** | `.agents/skills/`, `.claude/skills/` | `~/.config/agents/skills/`, `~/.agents/skills/`, `~/.claude/skills/` | | [ampcode.com/docs/customize/skills](https://ampcode.com/docs/customize/skills) | Verified |
| **Windsurf / Devin** | `.devin/skills/`, `.agents/skills/`, legacy `.windsurf/skills/` | `~/.config/devin/skills/`, `~/.agents/skills/` | | [docs.devin.ai/desktop/cascade/skills](https://docs.devin.ai/desktop/cascade/skills) | Verified |
| **Roo Code** | `.roo/skills/`, `.agents/skills/` | `~/.roo/skills/`, `~/.agents/skills/` | | [roocodeinc.github.io/Roo-Code/features/skills](https://roocodeinc.github.io/Roo-Code/features/skills) | Verified |
| **goose** | `.agents/skills/` | `~/.agents/skills/` | legacy `.goose/skills/`, `.claude/skills/` | [goose-docs.ai/…/using-skills](https://goose-docs.ai/docs/guides/context-engineering/using-skills) | Partly verified: whether the legacy paths are project-level is **unverified** |
| **Kiro** | `.kiro/skills/` | `~/.kiro/skills/` | | [kiro.dev/docs/skills](https://kiro.dev/docs/skills/) | Verified |

What this means for Stoic:

- **`.agents/skills/` is the shared folder.** Codex, Gemini CLI, Cursor, Copilot,
  OpenCode, Factory, Amp, Windsurf/Devin, Roo Code and goose all read it.
- **Claude Code reads only `.claude/skills/`.** Copilot, Cursor, OpenCode and Amp
  read it too.
- **Kiro reads only `.kiro/skills/`.**

So three folders cover every tool above, and `stoic gate --install skill` writes
exactly those: `.claude/skills/stoic/`, `.agents/skills/stoic/` and
`.kiro/skills/stoic/`. A tool that reads two of them sees the same skill twice.
The copies are identical, so the duplicate is harmless. How each tool shows a
duplicate name is **unverified**. Symlinks would avoid the copy, but Windows
checkouts don't keep them.

## 3. What Stoic ships

**`stoic guide --skill`** prints `SKILL.md`, for a tool with no folder above or
one that takes a skill some other way. **`stoic gate --install skill`** writes
the folders, and `--install all` includes it.

**The text.** The skill is built from what `stoic` itself prints, so the two
can't disagree:

- `references/WRITING.md` is `stoic guide`, the same text byte for byte.
- The rules for an implementer and for an owner are `stoic brief`'s last contract
  rules, embedded verbatim.
- The rest of the body is the loop, one example test that checks a value (the
  self-spec compiles it), how to read verify's `next:` line and stop on `Stop:`,
  the gate's three ways forward, and disputes and owners.

The self-spec (`spec/skill.stoic`) holds `SKILL.md` to 600 words. It also checks
that every command and option the skill names exists in `stoic help`.

**Not overwriting edits.** `SKILL.md`'s `metadata` holds `generated-by` and a
`sha256` of the folder's files with that line left out. On install:

- If the folder's files hash to the recorded value, stoic wrote them, so a newer
  stoic replaces them (`updated … (it was an older stoic's)`).
- If they hash to anything else, someone edited them, and the folder is skipped
  unless you pass `--force`.
- If there is no hash line, stoic didn't write the folder, and it's skipped too.

## 4. Live test (Claude Code)

- **Setup.** A scratch git project holding `spec/app.stoic` (one module and one
  test, value `'hi'`), locked and committed as `T1: greet`, then
  `stoic gate --install skill`.
- **Run.** `claude -p "Ticket T2: greet() should return 'hello' instead of 'hi'. …"`
  with `--output-format stream-json --max-turns 20`, on a small, fast model.
- **Loading.** The init event listed `stoic` among the skills. After one look at
  the repository the model said "This repo is Stoic-managed … I'll load the stoic
  workflow before changing anything" and called `Skill {"skill": "stoic"}`.
- **The loop.** It then followed the loop in order:
  1. edited the spec;
  2. ran `stoic check spec` (`greets: 'hi' -> 'hello'`);
  3. ran `stoic lock spec` and `stoic brief spec`;
  4. ran `stoic harness --lang node --out stoic-results.cjs`;
  5. wrote the code and a test through the reporter;
  6. ran `stoic verify results.txt --strict --run "node --test test/"`.
- **Result.** `verified: 1/1`. It named the VALUE change in its report.
- **Cost.** 12 turns. It never opened the guide (`references/WRITING.md`): the
  skill was enough for this ticket.

The write-time gate the same tools run is in [06-agent-hooks.md](06-agent-hooks.md).
