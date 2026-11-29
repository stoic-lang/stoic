<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <img src="docs/assets/logo-light.svg" alt="Stoic" width="232">
  </picture>
</p>

<p align="center">
  <strong>Intent, enforced.</strong><br>
  A spec language for AI coding agents.
</p>

<p align="center">
  <a href="https://stoic-lang.org">Website</a> ·
  <a href="docs/WRITING.md">Writing a spec</a> ·
  <a href="docs/REFERENCE.md">Reference</a> ·
  <a href="https://stoic-lang.org/docs/start-with-an-agent/">Start with an agent</a>
</p>

<br>

When you hand work to an agent, you hand over two things: the code, and the
judgement of whether the code is right. The second is the one that slips. An
agent that can change the code can change the tests too, and each change looks
reasonable on its own: an assertion loosened here, an expected value updated
there. A week later the suite is green, and it no longer says what you agreed.

Stoic keeps what you agreed somewhere an agent can't quietly change it. You
write a spec: what a thing does, the rules it keeps, the cases that matter.
Stoic reads it back to you in plain English, so you can see whether it says
what you mean. Then you lock it. From then on, every test run is checked
against the lock, in any language, and the only way to change what a test
expects is to change the spec, in a diff a person reviews.

## What it looks like

Here is a fee, specified:

```html
<!--! Amounts are integer cents. A failed call changes nothing. -->
<method:fee
  @call="fee(amount): 8.75% of amount, rounded half to even"
  #amount(
    "an integer",
    ^"call fee(value)",
    >=1,
    +=500,
    -=0,
    -=1.5,
    +=>="{ ok: true }",
    -=>="{ ok: false, error: 'AMOUNT' }"
  )
/>
<test:fee600=fee @call="600" =>fee="52" =>"52.5 rounds to the even 52" />
```

None of these words are keywords. `method`, `fee` and `call` are yours; the
notation only marks what each one is. `#amount` has rules and examples, and
every example is a test. `fee600` says that `fee(600)` must come out as 52.
Run `stoic fees.stoic` and it reads the spec back to you; for the test, it
says:

> A test `fee600` of `fee`: on call with "600", expect `fee` exactly "52"
> (reported back and compared) and expect "52.5 rounds to the even 52".

Lock it, and give the work to an agent (`stoic brief` prints the whole job).
The tests it writes report what they saw, through the small reporter that
`stoic harness --lang node --out stoic-results.cjs` prints:

```js
const { observe } = require('./stoic-results.cjs');
observe('fee600', 'fee', fee(600).fee); // appends `pass fee600 fee = 52` to results.txt
```

Then check what comes back:

```text
$ stoic lock fees.stoic
locked 4 tests from 1 file(s) into stoic.lock
$ stoic verify results.txt --run "node --test" --strict
verified: 4/4 locked tests passed (4 checked, 0 asserted only, 0 examples)
```

Now someone tidies up the rounding and switches it to `Math.round`. Every test
still passes. Stoic doesn't need them to fail, because each test reported what
it saw, and the lock remembers what was agreed:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/verify-dark.svg">
  <img src="docs/assets/verify-light.svg" width="720" alt="A terminal. stoic verify prints four pass lines and 'verified: 4/4 locked tests passed'. After fees.js is changed to round with Math.round, node --test still reports 4 passed and 0 failed, but stoic verify prints 'WRONG fee600 fee: expected 52, observed 53', 'NOT verified: 3/4 locked tests passed', and a next line: fix the code; don't edit a spec or the lock to make this pass.">
</picture>

The last line is written for the agent. It says what to do next, and what not
to do.

Sometimes behaviour should change, and then you change the spec and relock.
What you can't do is change it quietly. In CI, `stoic verify --against main`
trusts the lock on the reviewed branch, so a relock arrives in a pull request
as the old value and the new one, waiting for a person to say yes.

## Working with agents

Paste this into your agent, in a project with Stoic installed:

```text
This project uses Stoic: specs in .stoic files, their tests locked in stoic.lock.
Run `stoic guide --skill` and follow it for every change: change the spec first,
review it with `stoic check`, relock, then write the code and tests from
`stoic brief`. Never edit stoic.lock by hand. Finish with the verify command the
brief ends with, and include its output in your report.
```

An instruction is something an agent can forget. `stoic gate --install all git`
makes the order hold instead. It adds a pre-write hook for Claude Code, Codex,
Gemini CLI and Factory Droid, an `AGENTS.md` section and an agent skill for the
rest, and a git pre-commit hook. Before each write, the tool asks Stoic. Until
this change is in the spec and locked, the answer for implementation code is
no, and the agent is told why and what to do instead. In short:

> `deny src/fees.js`: implementation code, but the spec hasn't changed since
> the last ticket commit. `next:` spec first: write this ticket's change in
> the spec, review it with `stoic check`, and relock with `stoic lock`.

Bug fixes and refactors have their own way through, so real work never
deadlocks. With a coverage report, `stoic verify --coverage` also fails on
changed code that no locked test runs, so nothing new slips in beside the
spec. When several agents share a project, `stoic.segments` gives each part of
the spec an owner: only the owner can relock it, and an agent that thinks a
locked test is wrong records a dispute instead of weakening the test. The
[reference](docs/REFERENCE.md#working-with-several-agents) has the details.

## What it can't do

Stoic checks what tests report, not how they work out the answer. A test that
writes the expected value without computing it will pass, so test code still
deserves a reading. The lock is only as safe as the branch it lives on; the
check that counts runs in CI, against the base branch, with the specs and the
lock behind review. And the gate catches forgetting, not evasion: a hook sees
an agent's file writes, not everything a shell can do. CI is the part that
can't be talked around.

## Getting started

Stoic is one binary, for macOS, Linux and Windows, and you don't need Rust to
install it. On macOS and Linux:

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/stoic-lang/stoic/releases/latest/download/stoic-lang-installer.sh | sh
```

On Windows, in PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/stoic-lang/stoic/releases/latest/download/stoic-lang-installer.ps1 | iex"
```

With Homebrew, it's `brew install stoic-lang/tap/stoic`. With Rust 1.89 or
newer, `cargo install stoic-lang` builds it from crates.io. (The crate is
`stoic-lang`; the command it installs is `stoic`.) The installers and the
crate work once the first release is out. Until then,
`cargo install --git https://github.com/stoic-lang/stoic stoic-lang` builds
it from this repository.

`stoic init` starts a project with an example spec and a CI workflow. From
there:

- [Writing a spec](docs/WRITING.md) is the short guide, also printed by
  `stoic guide`.
- The [reference](docs/REFERENCE.md) covers the whole language and every
  command.
- [stoic-lang.org](https://stoic-lang.org) is the guided tour.
- [`editors/`](editors/) has a language server, a VS Code extension, a
  Neovim setup and a tree-sitter grammar.

## Stoic specifies itself

Stoic's own behaviour is a Stoic spec, held to the same contract. It lives in
`spec/`, locked in `spec/stoic.lock`, and every locked test is a function in
`tests/self_spec/` that drives the real binary. A pull request that changes
what Stoic does changes the spec first, or it doesn't pass. See
[CONTRIBUTING.md](CONTRIBUTING.md), the [Code of Conduct](CODE_OF_CONDUCT.md)
and [SECURITY.md](SECURITY.md).

## License

Stoic is free and open source, under either the [Apache License,
Version 2.0](LICENSE-APACHE) or the [MIT license](LICENSE-MIT), at your
option.
