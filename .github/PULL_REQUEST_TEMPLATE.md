## What this changes

<!-- One or two sentences. Link the issue it fixes, if any. -->

## Checklist

- [ ] The spec change (`spec/*.stoic`) and `spec/stoic.lock` come first, or this
      changes no behaviour (`stoic gate --refactor`)
- [ ] New or changed locked tests are implemented in `tests/self_spec/`
- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` pass
- [ ] Diff coverage shows no `UNSPECIFIED` line (see `CONTRIBUTING.md`)
