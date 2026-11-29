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

The `stoic` commands on this page run the binary you built, so put it on your PATH with
`cargo install --path .` (and again after you change `src/`), or run them as
`cargo run --release -- …` instead.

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
cargo install cargo-llvm-cov --locked   # once
rustup component add llvm-tools         # once
cargo llvm-cov --test self_spec --lcov --output-path lcov.info
stoic verify target/self-spec/results.txt --lock spec/stoic.lock --strict \
  --against main --coverage lcov.info
```

An `UNSPECIFIED src/…` line is code no locked test runs: specify it or remove it.

[`AGENTS.md`](AGENTS.md) has the full checklist, written for AI coding agents and humans
alike.

## Commit messages

Commit messages are [Conventional Commits](https://www.conventionalcommits.org/):
`type(scope): summary`, the summary lowercase and imperative (`fix(lock): name the
relock command's paths with /`). The type is one of `feat`, `fix`, `perf`, `refactor`,
`docs`, `test`, `style`, `build`, `ci`, `chore` or `revert`. The scope is optional, and
`!` before the colon marks a breaking change. Git's own `Merge …`, `Revert "…"`,
`fixup!` and `squash!` subjects pass too. Don't credit an AI agent: no `Co-Authored-By:`
trailer naming one, and no "Generated with …" line.

Releases come from these messages. release-plz turns `feat`, `fix`, `perf`,
`refactor`, `docs` and `revert` commits into the changelog and the next version. To have the
check run on every commit:

```sh
scripts/install-hooks.sh   # installs the commit-msg hook (scripts/hooks/commit-msg)
```

It writes only `commit-msg` and leaves the pre-commit gate (`stoic gate --install git`)
alone. CI runs the same script on every commit of a pull request and on its title,
because a squash merge commits the title.

## Releases

A release is a pull request you merge. On every push to `main`, release-plz
(`release-plz.toml`) keeps a pull request named `chore: release vX.Y.Z` open: the
next version in `Cargo.toml` and `Cargo.lock`, and its `CHANGELOG.md` entry, from
the commits merged since the version on crates.io. Edit the entry in that pull
request if it needs it. When it merges, release-plz publishes the crate
`stoic-lang` to crates.io and pushes the tag `vX.Y.Z`. The tag starts cargo-dist
(`dist-workspace.toml`, `.github/workflows/release.yml`), which builds `stoic` for
macOS, Linux and Windows and publishes the GitHub release, with the archives,
their checksums, the shell and PowerShell installers, and the Homebrew formula
(pushed to `stoic-lang/homebrew-tap`). Don't tag by hand, except for the first
release below. After changing `dist-workspace.toml`, regenerate the workflow
with `dist generate` (the comment above `allow-dirty` there says how, and how
to keep its actions pinned); `dist plan` lists what a release will contain.

The repository needs these, once:

- Secret `RELEASE_PLZ_TOKEN`: a fine-grained personal access token, for this
  repository only, with Contents and Pull requests read and write. GitHub starts
  no workflow for a tag or pull request made with the default `GITHUB_TOKEN`, so
  without it the tag wouldn't build a release and the release pull request
  wouldn't run CI.
- Secret `HOMEBREW_TAP_TOKEN`: a fine-grained token for `stoic-lang/homebrew-tap`
  (the repository must exist, with a default branch) with Contents read and
  write.
- On crates.io, Trusted Publishing for `stoic-lang`: in the crate's Settings,
  add a GitHub publisher with owner `stoic-lang`, repository `stoic` and
  workflow `release-plz.yml`. The release job then publishes with a short-lived
  token from GitHub's OpenID Connect, and no crates.io token is stored.

crates.io won't publish a crate's first version through Trusted Publishing, so
0.1.0 is released by hand, from an up-to-date `main`:

1. `cargo login` with a crates.io token that has the `publish-new` scope, then
   `cargo publish`. Revoke the token afterwards.
2. `git tag v0.1.0 && git push origin v0.1.0`. cargo-dist builds the release,
   with the `0.1.0` entry in `CHANGELOG.md` as its notes.
3. Set up Trusted Publishing as above. From then on, releases are the pull
   request.

## Pull requests

- Keep each pull request to one change, with the spec, tests and code together.
- Make sure CI is green: formatting, clippy, tests on Linux, macOS and Windows, the
  self-spec and diff coverage.
- By contributing, you agree that your contribution is licensed under the project's
  terms (MIT OR Apache-2.0), without additional conditions.
