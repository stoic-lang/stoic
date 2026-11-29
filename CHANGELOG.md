# Changelog

Every release of Stoic, newest first. From 0.1.0 on, release-plz writes each
entry from the Conventional Commits merged since the release before
(release-plz.toml).

## [0.1.0]

The first release: the Stoic spec language and its toolchain, in one binary.
The compiler reads a spec back in plain English. `stoic lock` freezes the
tests a spec defines, and `stoic verify` checks test results in any language
against the lock: `--against` the base branch's lock, and with `--coverage`,
against the lines a change adds. `stoic gate` holds implementation code back
until its spec change is locked, from an agent tool's pre-write hook or git's
pre-commit hook. `stoic init`, `stoic brief`, `stoic harness`, `stoic fmt`,
segments and claims for several agents, a language server, and editor support
for VS Code, Neovim and tree-sitter come with it.
