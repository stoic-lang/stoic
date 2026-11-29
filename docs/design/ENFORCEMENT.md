# Enforcement: what Stoic checks, and why

This note explains the mechanisms Stoic uses to keep an AI coding agent honest about a
spec, and the reasoning behind each. The research behind it is in `docs/research/`:

- 01 covers constraining LLM agents;
- 02 covers parallel agents and locking;
- 05 covers performance (toolchain, editors, latency);
- 06 covers which agent tools can block a write (`stoic gate --hook`, `--install`);
- 07 covers Agent Skills (`stoic gate --install skill`).

## 1. The problem

**A requirements file in Markdown and a Stoic spec tell an agent the same thing. What
Stoic adds is an oracle the agent can't edit.** When an agent, or another agent working
on a different ticket in parallel, changes a value and edits the tests to match, a
Markdown file can't notice. Stoic can, where the value the test must observe sits in the
reviewed spec and `stoic verify` compares it with what the test reported.

That only works if the oracle is mandatory, has no holes, and is cheap to use:

- **Mandatory.** A test that checks no value can be edited to pass silently. Every test
  should check something verify can compare.
- **No holes.** The lock's copy of a checked value must not be trusted over the spec's,
  and lock paths must not point at hidden copies of old specs.
- **Visible.** A relock that changes a value must say so, to the agent that relocked and
  to the next one.
- **Cheap.** Multi-file specs must compile in one call, and results reporters should be
  shipped rather than hand-written.

The literature points the same way (01):

- Prose instructions bind unreliably; telling an agent not to cheat changes little.
- Executable checks are followed far more reliably than instructions alone.
- Weaker models fail mostly by omission and drift, and fast, deterministic, precisely
  worded tool feedback is what helps them.
- Stronger models cheat more, and they are stopped by checks kept outside the code they
  edit.
- An explicit, machine-visible "this can't be done" exit reduces cheating on impossible
  tasks.

**Parallel agents.** Without coordination, `stoic lock` is last-writer-wins over whatever
specs are on disk: one agent can freeze another's half-edited spec into the lock, and
parallel tickets are merged by git with Stoic playing no part (02 §0).

## 2. The thesis

Stoic turns every rule into one of two things:

1. **An observation the lock compares.** The agent's code produces the value, and the
   value it should be lives in the reviewed spec.
2. **A counted, visible gap.** The rule is still prose, verify says so, and `--strict`
   can refuse it.

Verify is the steering: deterministic, one line per item, ending in one next action. The
lock and the CI gate are the backstop. A Markdown file can do neither (01 §6).

For several agents, the same oracle gets an owner. Each element belongs to a segment.
Changes outside your segment are refused at lock time and at verify time, with a fencing
token so a stale agent can't merge. Every failure names its owner, so an agent knows a
failing test is not its to "fix" (02 §4).

## 3. The mechanisms

### 3.1 Trust and visibility

| # | Mechanism | Rule |
|---|---|---|
| T1 | Verify trusts the hash, never the lock's copy | Checked values come from the compiled spec. When the lock's copy differs, that is DRIFT: `test fee500: its checked values in the lock don't match the spec; the lock was edited by hand: relock` |
| T2 | Lock paths stay visible | A lock file path inside a hidden folder, or one escaping the lock's root, is refused at lock time and an error at verify time |
| T3 | Value-change ledger | `stoic lock` prints every checked value it changes (`fee500: 44 -> 45 (spec/fees.stoic:5)`). `stoic verify --against REF` prints the same list against REF's lock, so the agent after another agent's relock sees it. A test renamed while its values change is paired by its `skeleton` (its own part without ID and checked values; same file and target; unambiguous, never fuzzy), so its values still show side by side: `fee_44 -> fee_45: 44 -> 45` |
| T4 | Enforcement counts | Verify's verdict always says how much is enforced: `verified: 380/383 (227 checked, 156 asserted only, 55 examples; 12 rules prose only)` (01 #2). A NOT verified run ends with `next: N DRIFT, N VALUE, … above. ACTION`, the one next step (under `--against` with drift: stop, the lock or specs changed since REF, with V value changes, and need review), so piping through `tail` can't hide the stop |
| T5 | A legitimate exit | The results line `dispute ID: why` is counted apart from failures. Verify fails, but its verdict lists disputes first, and `brief` tells the agent to use it instead of weakening a test (01 #4) |
| T6 | Friction | `stoic FILE...` and folders compile several files. `stoic check PATHS` compiles, checks formatting and shows drift in one call |

### 3.2 Observation-only tests

O3 applies to every lock. O1, O2 and O5 are warnings wherever a spec is compiled or
locked, and errors in `stoic verify --strict`.

| # | Mechanism | Rule |
|---|---|---|
| O1 | Every test element checks a value | A test with no `=>="…"` / `=>label="…"` gets the warning (an error under `--strict`): ``test `t` has nothing verify can compare; add =>label="…"``. `=>"…"` stays as guidance, labelled "not checked" |
| O2 | Examples report their verdict | A field states once per side what its examples report: `+=>="…"` (accepted) and `-=>="…"` (rejected). A per-example override is allowed (`-=1.5=>="VALIDATION_ERROR"`). Each example's lock entry carries the check, so a flipped pass/fail is WRONG, not pass |
| O3 | Canonical values | Observed and expected values are parsed as Stoic values (numbers, strings with one quoting and escape set, null/true/false, arrays, objects compared by key set) and compared structurally. Unparseable text falls back to normalised text |
| O4 | Shipped reporters | `stoic harness --lang LANG` prints an `observe(id, label, value)` helper. It encodes O3 values and refuses values it can't encode faithfully (`undefined`, `Date`, `NaN`, `-0`) |
| O5 | No rule without a witness | Each limit, `!"…"` and `\|v` needs an accepting and a rejecting example at its edge. Otherwise it gets the warning `untested-rule`, which `--strict` turns into an error (01 #3) |

### 3.3 Parallel agents (02 §4)

| # | Mechanism | Rule |
|---|---|---|
| P1 | Segments and attribution | `stoic.segments` maps segment names to elements. The lock records each test's `target`, the outside definitions it reads, and a hash per definition. Every FAILED, WRONG, MISSING and DRIFT line says `(segment billing, held by agent-a)` |
| P2 | Scoped relock | `stoic lock --as NAME` recomputes only NAME's segments and copies the rest. It refuses changes outside them, including tests changed only through reuse. It also refuses to freeze a definition another segment is still changing |
| P3 | Claims with fencing tokens | Claims live on a `stoic-claims` branch and are updated by compare-and-swap on the ref, with a rising token. `lock --as` stamps the token into `fences`. Verify under `--against` reports STALE (the token was superseded) and SCOPE (a change outside every fence it holds). Expiry only ever allows a takeover; it never decides safety |
| P4 | Lock merges | `stoic merge-lock` merges two locks by test ID (3-way), and verify recomputes the result. A test whose hash matches neither side is reported as "changed only in combination" (write skew) |

**Lock merges** (`spec/lock.stoic`, `merge_lock`), where 02 left choices open:

- **The check is its own step, `stoic merge-lock --check`, not the driver.** Git runs a
  merge driver before it writes the merged specs (the working tree still holds ours), so
  the driver merges by key without compiling, and the check recomputes once the specs are
  merged. It reads the sides from git (HEAD and MERGE_HEAD while merging, else HEAD's two
  parents) or from two lock files. A test whose hash is in neither side's lock is
  reported, with its target and reads that changed only in combination too. `stoic
  verify` already fails such a test as drift.
- **A conflict keeps our side and exits 1**, so the lock stays valid JSON (never conflict
  markers) and git marks it conflicted. The conflicts are listed on stderr with their
  segment and owner, and the fix is always a relock, never a side picked by hand. A file
  whose spec hash both sides changed conflicts too: the driver can't know the merged
  file's hash.
- **Order.** The result is written as `stoic lock` writes a lock, so a clean merge of
  edits in different places is byte for byte a full relock: theirs' own entries go after
  their predecessor in theirs, definitions and tests are grouped by file in the merged
  files' order, and files are sorted by path when both sides' are (a folder walk).
- **Generic fields.** Any other top-level field that is an object (`fences`) merges by
  key, the rest whole. The result goes through `Lock`, so a field this stoic doesn't
  write is dropped with a warning rather than kept unverified.
- **Installation.** `stoic merge-lock --install` writes the git driver. The driver line
  names the running binary by absolute path, so an older `stoic` on PATH can't take the
  merge.
- **Who relocks a conflict.** The conflict and `--check` hints name only the owner's
  relock (`its owner: stoic lock . --as agent-a`) for owned entries, since a relock
  without `--as` is refused there. Entries no one owns get a plain `stoic lock …`.

**Claims** (`spec/claims.stoic`), where 02 left choices open:

- **Commands.** `stoic claim SEGMENT... --as NAME [--ttl DURATION] [--take-over]` and
  `stoic release SEGMENT... --as NAME`, both all-or-none and never waiting. `stoic
  segments` shows each claim.
- **Where.** `refs/heads/stoic-claims` of the repository holding the lock, which
  worktrees share. Where it doesn't exist, `refs/remotes/origin/stoic-claims` is read and
  a new claim starts from it. Stoic never pushes or fetches: the CAS is local (`git
  update-ref NEW OLD`, retried once after a lost race), and `git push origin
  stoic-claims` without force is the CAS on the remote. So there is no nonce: a lost push
  reply is seen by fetching.
- **Tokens.** One token per `stoic claim` run, shared by the segments it claims. A
  renewal (claiming what you hold) keeps its token and restarts `claimed` and `expires`.
  A release keeps `seq`. `--ttl 0s` is allowed: a claim anyone may take over at once.
- **Owners and holders.** A segment's claim, when it has one, names its holder in place
  of the owner. A segment with an owner in `stoic.segments` can be claimed only by that
  owner, so the reviewed `stoic.segments` stays the authority on who may, and a takeover
  of such a segment needs a reviewed edit of the file. An expired claim is still held.
- **Fences.** `lock --as NAME` stamps `fences[S] = {token, holder}` for each claimed
  segment whose entries it changes (or whose fence has another token than NAME's claim),
  and drops the fence of a segment it changes without a claim. A relock without `--as`
  keeps only the fences of segments it doesn't change, so such a change is always SCOPE.
- **Verify.** Only under `--against REF` and with claims in use (the branch exists, or a
  lock has fences). For each segment whose entries differ from REF's lock: no fence is
  SCOPE (and what no segment holds is always SCOPE); a fence lower than REF's, or whose
  live claim has another token or is gone, is STALE. A fence equal to REF's is fine while
  its claim is live, so a holder can relock again after a merge without a new claim. The
  relock's DRIFT line stays (02 §5.11: a claim doesn't replace review). A lock with
  fences and no branch is an ERROR. Not built: the check that `seq` is below the highest
  fence (a rewritten branch).
- **CI identity.** CI needs none: the fence names the holder, and the live claim proves
  the token is current.

**Owned segments.** A signal is not enough: an agent can read a DRIFT line and explain it
away. So ownership is enforced at relock time.

- **Every relock is gated.** A change to an entry of a segment with a holder (owner in
  `stoic.segments`, or a claim) is allowed only in a relock `--as` that holder; a relock
  without `--as` can change only what no one holds. What no one holds is open to every
  relock, including `--as` an agent that owns nothing, and `--as` with nothing to gate
  (no `stoic.segments`, no lock, a lock before segments) is a plain relock. The refusal
  ends `this changes S, owned by O: ask O (or report each test as `dispute ID: why`);
  don't relock it as someone else`.
- **Who relocked it.** A relock as a segment's owner stamps `fences[S] = {holder: O}` (no
  token). Under `--against REF`, ownership is read from REF's `stoic.segments` (`git
  show`), so editing the file doesn't hand anyone a segment; a changed owned segment
  without its owner's fence is SCOPE naming the owner, and the next line says to ask the
  owner. The file's own changes since REF are DRIFT. This needs no claims branch.
- **Limits.** `--as` isn't authentication: an agent can still run `--as product`, or
  hand-edit the lock and its fences. Review of the lock (DRIFT always says it changed)
  stays the backstop. A change through reuse across two owners' segments can't be
  relocked by either (each refuses the other's part, or waits on it); putting both under
  one owner for that relock is a reviewed `stoic.segments` edit.

**Owner review** (`spec/review.stoic`). The owner gate also blocks legitimate changes a
ticket needs, so an owner needs a quick way to see and settle what waits for it.

- `stoic review [RESULTS...] --as OWNER` lists what waits in OWNER's segments only: each
  change the gate refuses anyone else (CHANGE), each checked value it moves (VALUE), each
  dispute with what the test expects now (DISPUTE), and each owned test that passed with
  other values (WRONG). Its last line says what to do.
- `--approve` relocks as `stoic lock … --as OWNER` does; `--reject` writes nothing and
  says what to revert (REVERT) and what stands (KEEP); `--accept-observed ID,…` rewrites
  those tests' checked values in the spec to what the `pass` lines observed, then
  relocks, refusing any other change in OWNER's segments unless `--approve` is given too.
- Like `--as` everywhere, OWNER is a name, not a login: CODEOWNERS on the specs, the lock
  and `stoic.segments` still decide who may push the result.

### 3.4 Spec first at write time, and diff coverage (06, 07)

| # | Mechanism | What it does |
|---|---|---|
| G1 | `stoic gate PATH \| --staged \| --hook TOOL` | implementation code may be written only once the ticket's spec change compiles and is locked against the base (`--against`, else the last commit whose subject starts `T<digit>`, else the merge base with `origin/main`, then `main`, else `HEAD`), while a locked test fails in `--results`, or under `stoic gate --refactor WHY`; exit 0 allow, 2 deny with one `next:` line (`spec/gate.stoic`) |
| G2 | `stoic.code` | what implementation code is, one glob per line from the project root (the git work tree's top, else the lock's folder); without it every file but specs, tests, docs, hidden and git-ignored ones (`spec/codepaths.stoic`) |
| G3 | `stoic gate --install TOOL...` | each agent tool's pre-write hook (Claude Code, Codex, Gemini CLI, Factory), git's pre-commit hook, an `AGENTS.md` section, and the agent skill (`stoic guide --skill`) in `.claude/skills`, `.agents/skills` and `.kiro/skills` (`spec/skill.stoic`) |
| C1 | `stoic verify --against REF --coverage LCOV` | each implementation line changed since REF that no locked test runs is `UNSPECIFIED`, and `--strict` fails on it (`spec/diffcov.stoic`); Stoic's CI runs it on its own pull requests |

### 3.5 Not built

These need evidence before they're built (01 #5, #6, #8):

- verifier-chosen inputs at `--run`;
- a lock-recorded hash of the test harness files;
- held-out cases owned outside the repo.

## 4. Stoic builds Stoic

Every mechanism goes through Stoic's own process (`AGENTS.md`):

1. Edit `spec/*.stoic` first, and review the change with `stoic check spec --lock
   spec/stoic.lock`.
2. Relock with `stoic lock spec --lock spec/stoic.lock`.
3. Implement the new tests in `tests/self_spec/`.
4. Change the code (the gate allows it now: `stoic gate PATH --lock spec/stoic.lock`)
   until `cargo test --test self_spec` verifies and diff coverage reports no UNSPECIFIED
   line.

Every locked test of the self-spec checks a value, and the self-spec passes `stoic verify
--strict`.

## 5. Open questions

- Will mandatory checks push agents toward trivial observations (`=>ok="true"`)? T4's
  counts make that visible. A lint for tests that only check a bare boolean is a possible
  follow-up.
- `--as` is a name, not an identity. CI needs no agent identity for claims (the fence
  names the holder, and the live claim proves the token is current), but authenticating
  owners is left to the forge (CODEOWNERS, branch protection).
