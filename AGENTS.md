# Working on Stoic

Stoic specifies itself (README, "Stoic specifies itself"): `spec/*.stoic`, locked by
`spec/stoic.lock`, each locked test a function in `tests/self_spec/<file>.rs`. Implementation
code is what `spec/stoic.code` lists (`src/**`).

The `stoic` commands below need this checkout's binary on PATH: `cargo install --path .`
(again after a change to `src/`), or run them as `cargo run --release -- …`. Diff coverage
needs cargo-llvm-cov: `cargo install cargo-llvm-cov --locked` and `rustup component add
llvm-tools`.

Before you call a change done:

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings
cargo test                                   # the self-spec writes target/self-spec/results.txt
# Diff coverage: every changed line of src/ must be run by a locked test. CI runs this on
# pull requests, against the base commit.
cargo llvm-cov --test self_spec --lcov --output-path lcov.info
stoic verify target/self-spec/results.txt --lock spec/stoic.lock --strict \
  --against main --coverage lcov.info
```

An `UNSPECIFIED src/…` line is code no locked test runs: specify it (a test in
`spec/*.stoic`, relocked, implemented in `tests/self_spec/`) or remove it. Coverage counts
the self-spec only, because unit tests aren't locked. `--against main` also reads `main`'s
lock, so a branch that relocked shows the relock as DRIFT until it's reviewed and merged.
What this step checks is the UNSPECIFIED lines and the `coverage:` line.

The gate (below) measures a ticket from where its branch left `main` (before that: the
last commit whose subject starts `T<digit>`, then `origin/main`'s merge base). Work on a
branch, and commit the spec change first, then the code. On `main` itself the base is
`HEAD`, so the spec change must be locked, and not yet committed, while its code is written.

<!-- stoic gate: begin -->
## Spec first

This project writes the spec before the code. Implementation code (what `spec/stoic.code`
lists, or without it every file in the project but specs, tests, docs, hidden and ignored ones) may be
written only once the ticket's spec change is in the `.stoic` files, compiles and is locked
in `spec/stoic.lock`:

1. Change the spec for the ticket.
2. Review what the change did: `stoic check spec --lock spec/stoic.lock`.
3. Relock: `stoic lock spec --lock spec/stoic.lock`.
4. Write the code and the tests.

Before writing a file, ask the gate: `stoic gate PATH --lock spec/stoic.lock --results target/self-spec/results.txt`.
Exit 0 allows it; exit 2 denies it, with the reason and the one thing to do next. Agent
tools with a pre-write hook ask it for you, and git's pre-commit hook asks it for each
commit where it is installed: `stoic gate --staged --lock spec/stoic.lock --results target/self-spec/results.txt`.
Fixing code to meet the spec as it is needs a failing locked test in the results first
(run the tests so they write `target/self-spec/results.txt`). A ticket that changes no behaviour says so
with `stoic gate --refactor "WHY" --lock spec/stoic.lock`. Never edit `spec/stoic.lock` by hand to get past
the gate.
<!-- stoic gate: end -->

## Commit messages

Use Conventional Commits, `type(scope): lowercase imperative summary`, with type one of
feat, fix, docs, style, refactor, perf, test, build, ci, chore or revert. Add no
`Co-Authored-By:` trailer naming an AI agent and no "Generated with" line. The
`commit-msg` hook (`scripts/install-hooks.sh`) checks this, and so does CI, on every
commit of a pull request and on its title. release-plz builds the changelog from
these messages.
