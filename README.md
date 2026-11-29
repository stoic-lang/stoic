<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <img src="docs/assets/logo-light.svg" alt="Stoic" width="217">
  </picture>
</h1>

A spec language for AI coding agents, with tests no agent can quietly change.

Stoic compiles a small, HTML-like spec language into plain English for
whoever implements it, a person or an agent. The tests a spec defines are
frozen in `stoic.lock`, and `stoic verify` checks every test run against that
lock, whatever language the code is written in.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/loop-dark.svg">
  <img src="docs/assets/loop-light.svg" width="880" alt="The Stoic loop: write the spec, stoic check, stoic lock, stoic brief, then an agent writes the code and tests, then stoic verify. stoic gate stands before the code: implementation code waits for a locked spec. A change in behaviour starts again at the spec.">
</picture>

## Why

When an agent writes code, what the code should do is usually agreed in a
prompt or a ticket. Prose is read once; after that, nothing holds the code to
it. Tests help, but the agent that writes the code can also rewrite the tests:
loosen an assertion, skip a case, change an expected value until the run is
green. Each step looks reasonable on its own, and together they drift from
what was agreed.

Stoic moves the agreement into a file the toolchain can check. The spec states
the rules and the tests that pin them down. Locking it records each test, and
each value a test must observe, in `stoic.lock`, which is committed and
reviewed like any other change. After that, a test changes only when the spec
changes and is relocked, and that shows up as a diff a person reviews.
`stoic verify` fails on any locked test that is missing, failing, skipped, or
reports a value other than the locked one.

## Install

```sh
cargo install --git https://github.com/stoic-lang/stoic stoic
```

This needs Rust 1.89 or newer. Stoic is one binary, for macOS, Linux and
Windows.

## Quick start

Specify a fee, lock it, build it and verify it. The tests here are in Node;
any language works.

**1. Write the spec**, `fees.stoic`:

```html
<!--! Amounts are integer cents. A failed call changes nothing. -->
<method:fee
  @call="fee(amount): 8.75% of amount, rounded half to even"
  #amount("an integer", ^"call fee(value)", >=1, +=500, -=0, -=1.5, +=>="{ ok: true }", -=>="{ ok: false, error: 'AMOUNT' }")
/>
<test:fee600=fee @call="600" =>fee="52" =>"52.5 rounds to the even 52" />
```

None of these words are keywords: `method`, `fee` and `call` are yours.
`#amount` has rules (`>=1`, `"an integer"`) and examples: `+=500` must be
accepted, `-=0` and `-=1.5` rejected, and each one is a test. `fee600` is a
test with a checked value: it reports what `fee(600)` returned, and verify
compares that with 52.

**2. Read it back.** The compiler answers in English:

```text
$ stoic fees.stoic
A method `fee` that does "fee(amount): 8.75% of amount, rounded half to even" on call. Note: Amounts are integer cents. A failed call changes nothing. Field `amount` must be at least 1, must match "an integer", accepts 500, and rejects 0 and 1.5. Each example is tried given call fee(value). Each accepted example reports exactly "{ ok: true }"; each rejected one, exactly "{ ok: false, error: 'AMOUNT' }". A quoted example is text; a bare one is that value.
A test `fee600` of `fee`: on call with "600", expect `fee` exactly "52" (reported back and compared) and expect "52.5 rounds to the even 52".
```

It also refuses a spec that contradicts itself:

```text
$ echo '<form:signup #username(>=3, +"ab") />' | stoic
error: example +"ab" breaks `username`'s rule `>= 3`
 --> <stdin>:1:14
  |
1 | <form:signup #username(>=3, +"ab") />
  |              ^^^^^^^^^^^^^^^^^^^^^
```

**3. Lock it**, and commit `stoic.lock`:

```text
$ stoic lock fees.stoic
locked 4 tests from 1 file(s) into stoic.lock
```

**4. Hand it over.** `stoic brief fees.stoic` prints the whole job as
Markdown: the rules of the contract, the spec in English, every test ID to
implement, and the exact verify command. Paste it into an agent's prompt, or
have the agent run it.

**5. Report results.** `stoic harness` prints a small reporter for the tests'
language. Each test reports what it observed:

```js
// test/fees.test.js, after: stoic harness --lang node --out stoic-results.cjs
const { test } = require('node:test');
const { observe } = require('../stoic-results.cjs');
const { fee } = require('../fees.js');

test('fee_amount_accepts_500', () => observe('fee_amount_accepts_500', { ok: fee(500).ok }));
test('fee_amount_rejects_0', () => observe('fee_amount_rejects_0', fee(0)));
test('fee_amount_rejects_1_5', () => observe('fee_amount_rejects_1_5', fee(1.5)));
test('fee600', () => observe('fee600', 'fee', fee(600).fee));
```

**6. Verify.** `--run` deletes the old results and runs the tests itself, so
a stale or hand-written results file can't count:

```text
$ stoic verify results.txt --run "node --test" --strict
✔ fee_amount_accepts_500 (0.957ms)
…
pass     fee_amount_accepts_500
pass     fee_amount_rejects_0
pass     fee_amount_rejects_1_5
pass     fee600

verified: 4/4 locked tests passed (4 checked, 0 asserted only, 0 examples)
```

Now change the rounding to `Math.round`. Every test still passes, because
none of them asserts anything. But each reported what it saw, and the lock
remembers what was agreed:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/verify-dark.svg">
  <img src="docs/assets/verify-light.svg" width="720" alt="A terminal. stoic verify prints four pass lines and 'verified: 4/4 locked tests passed'. After fees.js is changed to round with Math.round, node --test still reports 4 passed and 0 failed, but stoic verify prints 'WRONG fee600 fee: expected 52, observed 53', 'NOT verified: 3/4 locked tests passed', and a next line: fix the code; don't edit a spec or the lock to make this pass.">
</picture>

And if the spec is edited to agree with the code? Relocking is allowed,
because behaviour sometimes should change. It just can't happen quietly. In
CI, verify trusts the lock on the reviewed branch, not the one in the working
copy:

```text
$ stoic lock fees.stoic
locked 4 tests from 1 file(s) into stoic.lock
  ~ fee600  test of `fee`: given nothing; on call with "600"; expect `fee` exactly "53" (reported back and compared)
  value fee600 fee: 52 -> 53 (fees.stoic:6)
  tests: 1 changed, 0 only through their target, 0 added, 0 removed
$ stoic verify results.txt --run "node --test" --strict --against main
DRIFT    fees.stoic: the spec changed since it was locked
DRIFT    test `fee600` changed since it was locked
DRIFT    stoic.lock differs from main: relocking needs review
VALUE    fee600 fee: 52 -> 53 (fees.stoic:6)
…
NOT verified: 4/4 locked tests passed (4 checked, 0 asserted only, 0 examples), 3 change(s) since the lock (tests: 1 changed, 0 only through their target, 0 added, 0 removed)
next: 3 DRIFT, 1 VALUE above. Stop: stoic.lock changed since main (1 value change(s)); this needs review before going on. Report the DRIFT and VALUE lines and wait; don't relock, or edit a spec or a test, to make this pass.
```

## Using it with agents

The easiest start: give your agent this, in a project that has Stoic
installed.

```text
This project uses Stoic: specs in .stoic files, their tests locked in stoic.lock.
Run `stoic guide --skill` and follow it for every change: change the spec first,
review it with `stoic check`, relock, then write the code and tests from
`stoic brief`. Never edit stoic.lock by hand. Finish with the verify command the
brief ends with, and include its output in your report.
```

To make the order hold rather than rely on the agent remembering it, install
the gate:

```text
$ stoic gate --install all git
created    .claude/settings.json
created    .codex/hooks.json (Codex runs it once you trust it: /hooks in Codex)
created    .gemini/settings.json
created    .factory/hooks.json
created    AGENTS.md
created    .claude/skills/stoic/
created    .agents/skills/stoic/
created    .kiro/skills/stoic/
created    .git/hooks/pre-commit
```

That is a pre-write hook for Claude Code, Codex, Gemini CLI and Factory
Droid; an `AGENTS.md` section stating the rule, for any tool that reads one;
an [agent skill](https://agentskills.io/specification) that teaches the loop,
in the folders common agent tools read (`stoic gate --install skill` writes
just that); and git's pre-commit hook. Before each write, the tool asks
`stoic gate`, which lets specs, tests and docs through, and holds
implementation code back until this ticket's spec change is locked:

```text
$ stoic gate src/fees.js
deny   src/fees.js: implementation code (stoic.code lists it), but the spec hasn't changed since the last ticket commit (5d75579) and there is no results.txt
next: spec first: write this ticket's change in the spec, review it with stoic check fees.stoic and relock with stoic lock fees.stoic; if the code must change to meet the spec as it is, run the tests so results.txt shows the failing locked test; if nothing it does changes, stoic gate --refactor "WHY".
```

The refusal is shown to the model, with one next step. After the spec gains
the new rule and is relocked:

```text
$ stoic gate src/fees.js
allow  src/fees.js: implementation code (stoic.code lists it), and the spec changed since the last ticket commit (5d75579) and is locked
```

A bug fix against an unchanged spec gets through once a locked test fails in
the results, and a change with no behaviour in it is declared with
`stoic gate --refactor "WHY"`, so real work doesn't deadlock.

**Code no test runs.** A spec can only hold what its tests execute. With a
coverage report, verify also fails on lines changed since the base that no
locked test runs:

```text
$ stoic verify results.txt --strict --against main --coverage lcov.info --run "node --test --experimental-test-coverage --test-reporter=lcov --test-reporter-destination=lcov.info"
…
UNSPECIFIED  src/fees.js:13-15  (changed since main; no locked test runs it)
coverage: 3/6 changed line(s) in 1 implementation file(s) since main run by locked tests
```

**Several agents.** `stoic.segments` gives each part of a spec an owner: only
the owner's relock may change it, failing lines name their segment, and
`stoic brief --as NAME` tells an agent what it must leave alone. An agent that
thinks a locked test is wrong records `dispute ID: why` instead of weakening
it, and the owner settles it with `stoic review`. Claims hand a segment to an
agent for a while, and `stoic merge-lock` merges two branches' locks by key.
See [Working with several agents](docs/REFERENCE.md#working-with-several-agents).

## How it works

- **Compile.** A spec is elements (`<method:fee>`), fields with rules and
  examples (`#amount(>=1, +=500)`), events with plain-words handlers
  (`@call="…"`), and tests. The compiler resolves reuse across files, checks
  that examples and tests agree with the rules, and prints prose, a bullet
  tree or JSON.
- **Lock.** `stoic lock` stores a hash of each test's definition, including
  the rules of what it tests, and of each spec file. A test therefore changes
  when anything it depends on changes, even in another file.
- **Report.** Tests write one line each, `pass ID` or `pass ID label = value`,
  in Stoic's own value notation. Any language can write it.
- **Verify.** `stoic verify` compares the results and the specs with the lock:
  DRIFT for a change since the lock, MISSING, SKIPPED or FAILED for a test that
  didn't pass, WRONG for a value other than the locked one, DISPUTE for an
  objection waiting for an owner. Every run that fails ends with one `next:`
  line saying what to do. `--against REF` trusts the lock committed in REF,
  so a branch can't loosen a test by relocking it.
- **Gate.** `stoic gate` decides, as a file is written, whether
  implementation code may change yet. `stoic.code` beside the lock says what
  counts as implementation code.

## What it can't do

- **Verify checks names, runs and reported values, not test bodies.** A test
  that writes the expected value without computing it passes. Review test
  bodies against the summaries `stoic tests` prints.
- **The lock is as safe as the branch it's committed to.** On their own
  machine an agent controls the refs. The check that counts runs in CI,
  `--against` the base branch, with branch protection and CODEOWNERS on the
  specs and the lock. `stoic init` writes an example workflow and CODEOWNERS
  lines.
- **The gate catches forgetting, not evasion.** A hook sees a tool's file
  writes, not what a shell command writes, most tools let a write through if
  the hook itself fails, and `git commit --no-verify` skips git's hook. CI is
  the check that can't be talked around.
- **`--as` is a name, not a login.** Ownership is enforced by the toolchain
  and by review, not by authentication.

## Documentation

- [stoic-lang.org](https://stoic-lang.org): the guided tour.
- [Writing a spec](docs/WRITING.md) (`stoic guide`): the short guide to
  writing a good spec quickly.
- [Reference](docs/REFERENCE.md): the whole language and every command, in
  detail: syntax, grammar, tests, locking, results, verifying, several agents,
  the gate, CI, editors.
- `stoic help [COMMAND]`: every command's usage and options.
- [`examples/results/`](examples/results/): the results format written by
  hand in JavaScript, Python, Rust, Go and POSIX sh.

`stoic lsp` is a language server (diagnostics, hover in English, completion,
go-to-definition), with a VS Code extension, a Neovim setup and a tree-sitter
grammar in [`editors/`](editors/); see [Editor
support](docs/REFERENCE.md#editor-support). `stoic init` starts a project
with an example spec, a CI workflow and a merge rule for the lock.

## Stoic specifies itself

Stoic's behaviour is a Stoic spec, held to the same contract: `spec/*.stoic`,
locked in `spec/stoic.lock`. Each locked test is a function in
`tests/self_spec/` that drives the real binary, and `cargo test` fails unless
`stoic verify --strict` accepts the results. On pull requests, CI verifies
against the base branch's lock and fails on any changed line of `src/` that no
locked test runs.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Changes go spec first: change the spec
in `spec/`, review it with `stoic check spec --lock spec/stoic.lock`, relock,
and then write the code. Everyone taking part is expected to follow the
[Code of Conduct](CODE_OF_CONDUCT.md). To report a security issue, see
[SECURITY.md](SECURITY.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option.
