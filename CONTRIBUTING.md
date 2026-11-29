# Contributing to Stoic

Thanks for helping. Bug reports, spec fixes and code are all welcome. For anything
larger than a small fix, open an issue first so the change can be agreed before you
spend time on it.

## Build and test

You need a stable Rust toolchain (see `rust-version` in `Cargo.toml`).

```sh
cargo build
cargo test          # unit, integration and the self-spec
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

The editor integrations have their own tests: `npm ci && npm test` in `editors/vscode`,
`npx tree-sitter test` in `editors/tree-sitter-stoic`, and `make -C editors test-nvim`.

## Stoic specifies itself

Stoic's behaviour is written in `spec/*.stoic`, and the tests those specs define are
locked in `spec/stoic.lock`. Each locked test is a function in `tests/self_spec/`.
`cargo test` runs them, writes `target/self-spec/results.txt`, and fails unless `stoic
verify` accepts it.

So a change to what Stoic does goes **spec first**:

1. Change the spec in `spec/*.stoic`.
2. Review what the change did: `stoic check spec --lock spec/stoic.lock`.
3. Relock: `stoic lock spec --lock spec/stoic.lock`.
4. Implement the new or changed tests in `tests/self_spec/`, see them fail, then change
   the code in `src/` until they pass.

Commit the spec change first, then the code. A change that alters no behaviour (a
refactor, a comment) says so with `stoic gate --refactor "WHY" --lock spec/stoic.lock`.
Never edit `spec/stoic.lock` by hand.

`stoic gate` enforces this order: `stoic gate --install claude-code git` (or another
tool; see `stoic gate --help`) makes your agent tool and git's pre-commit hook ask it
before code is written or committed.

## Diff coverage

Every line of `src/` a pull request changes must be run by a locked test. CI checks it;
to check locally:

```sh
cargo llvm-cov --test self_spec --lcov --output-path lcov.info
stoic verify target/self-spec/results.txt --lock spec/stoic.lock --strict \
  --against main --coverage lcov.info
```

An `UNSPECIFIED src/…` line is code no locked test runs: specify it or remove it.

[`AGENTS.md`](AGENTS.md) has the full checklist, written for AI coding agents and humans
alike.

## Pull requests

- Keep each pull request to one change, with the spec, tests and code together.
- Make sure CI is green: formatting, clippy, tests on Linux, macOS and Windows, the
  self-spec and diff coverage.
- By contributing, you agree that your contribution is licensed under the project's
  terms (MIT OR Apache-2.0), without additional conditions.
