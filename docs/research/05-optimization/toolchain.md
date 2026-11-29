# Toolchain, binary and test loop

Research note and measurements. The machine is an Apple M5 Max (18 cores)
on macOS 27.2, with rustc 1.97.1 (LLVM 22.1.6). Toolchain facts were checked
in November 2026, when the current stable was 1.100.1
([releases.rs](https://releases.rs/)); re-check them before relying on them.
Items from 1.98 to 1.100 are marked as such and apply only after a toolchain
update. Every comparison is interleaved or repeated, and only differences
larger than the spread between repeats count.

## 0. Summary

- **`cargo test` takes 14 s instead of 31 s** once the binaries are built.
  From a clean target dir, it takes 22 s instead of 43–45 s. The tests and
  their results are the same. Three changes did it, because cargo runs test binaries one after
  another:
  1. Sixteen integration test files became one binary. Their sleep-bound
     tests now overlap, so that binary takes 6.8 s; the sixteen binaries
     took 16.4 s together.
  2. The lib's one long test, which checks 2000 random tangles, runs on
     every core: 5.4 s → 0.5 s.
  3. The self-spec runs one thread per core and starts its slowest tests
     first: 6.8 s → 5.1 s.
- **Dev profile:** `debug = "line-tables-only"` makes clean test builds
  about 7% faster and `target/` 13% smaller. Incremental rebuilds don't
  change. `opt-level = 1` was dropped: it saved about 4 s per test run but
  added 4 s to every lib rebuild and 13 s to a clean build.
- **Release:** fat LTO with one codegen unit stays. Its binary is the
  smallest (2.41 MB, against 3.06 MB) and uses 4% less CPU than cargo's
  defaults, at 19 s more per release build. Thin LTO is within 1% of fat on
  speed, builds in 8 s and gives no size gain. To iterate on performance,
  use `CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- **PGO** (`scripts/pgo.sh`, optional) speeds up the language server by 14%
  per keystroke and compiling by 5–9%. Other commands get 3–5% slower, so
  the whole CLI suite comes out even. PGO without LTO matches fat LTO and
  builds in 41 s. Release builds don't use it; see section 4.
- **No effect, or nightly only:** `-C target-cpu=native` made no measurable
  difference, BOLT doesn't support Mach-O, and Cranelift and the parallel
  front-end are nightly-only. `panic = "abort"` would break the language
  server, which catches a panic per message.

## 1. Research: the state of each knob

### PGO
`-Cprofile-generate=DIR` and `-Cprofile-use=FILE` are stable
([rustc book](https://doc.rust-lang.org/rustc/profile-guided-optimization.html)).
`llvm-profdata` comes with the `llvm-tools` rustup component, which was once
named `llvm-tools-preview`. It is installed in
`$(rustc --print sysroot)/lib/rustlib/<host>/bin/` and is not put on `PATH`.
Use that one, so the profile format matches rustc's LLVM; Xcode's
Apple-LLVM version may not match.

The book's recipe has three rules:
- Use absolute paths.
- Pass an explicit `--target`. Otherwise `RUSTFLAGS` also instruments build
  scripts and proc macros; serde has both.
- Keep every other flag identical between the two builds.

`LLVM_PROFILE_FILE` with `%p` (the pid) and `%m` (the binary signature)
keeps runs that happen in parallel apart
([clang docs](https://clang.llvm.org/docs/SourceBasedCodeCoverage.html)).
[cargo-pgo](https://github.com/Kobzol/cargo-pgo) wraps the same steps.
Stoic doesn't need it, since the script below is about 20 lines.

LLVM has warned about hash mismatches (a stale profile) by default since
LLVM 14. `-pgo-warn-missing-function` is off by default.

Sampling PGO (`-Cprofile-sample-use`) is stable since 1.100. It needs Linux
`perf`, so it doesn't help on macOS.

Published gains:
- rustc: 10–16% wall time
  ([Inside Rust 2020](https://blog.rust-lang.org/inside-rust/2020/11/11/exploring-pgo-for-the-rust-compiler/)).
- "10% or more" in general
  ([perf book](https://nnethercote.github.io/perf-book/build-configuration.html)).
- No published numbers for small CLIs were found.

**Applies:** yes. Measured in section 3.

### BOLT
The [BOLT README](https://raw.githubusercontent.com/llvm/llvm-project/main/bolt/README.md)
says it "operates on X86-64 and AArch64 ELF binaries", so Mach-O is not
supported. On Linux it needs `-Wl,-q` (relocations kept) and `llvm-bolt`
from an LLVM release; rustup doesn't ship it. Published gains are 2–5% on
top of PGO.

**Applies:** no, since development happens on macOS. It is an option for
Linux release binaries only.

### `-C target-cpu`
`aarch64-apple-darwin` already targets `apple-m1`
([target spec](https://raw.githubusercontent.com/rust-lang/rust/master/compiler/rustc_target/src/spec/targets/aarch64_apple_darwin.rs)).
`native` adds whatever newer cores have, which makes a binary unportable to
M1. x86-64 defaults to the baseline ISA.

**Measured:** `native` on the M5 was 2% slower over the suite, which is
within noise (first comparison in section 3). **Dropped.**

### `opt-level`, `panic`, `strip`, `split-debuginfo`
- **`opt-level`:** release defaults to 3. `s` and `z` trade speed for size
  ([cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)).
- **`panic = "abort"`:** smaller and slightly faster, but it removes
  `catch_unwind`. `src/lsp/mod.rs` uses that so one bad message doesn't
  kill the server. Tests always unwind, whatever the profile says.
  **Not applicable.**
- **`strip`:** since 1.77, a profile without debuginfo implicitly gets
  `strip = "debuginfo"`
  ([1.77 notes](https://blog.rust-lang.org/2024/03/21/Rust-1.77.0/)), so
  std's debuginfo doesn't reach the release binary. Stoic keeps its symbols
  so that panics read as before (decided with the scaling work in
  `benches/REPORT.md`).
- **`split-debuginfo`:** cargo's default on macOS is `unpacked`, so no
  `dsymutil` runs in dev builds. The `debug` level therefore changes
  codegen and object size, not a dSYM step.

### Linkers
- **macOS:** rustc links through `cc`, which runs Apple's `ld`. That has
  been the new linker ("ld-prime") since Xcode 15
  ([Apple forums](https://developer.apple.com/forums/thread/749285)).
  rustc doesn't use lld on Apple targets. Chromium found ld-prime faster
  than lld for local builds
  ([Chromium](https://chromium.googlesource.com/chromium/src.git/+/main/docs/apple_platform_linkers.md)).
  mold's macOS port was only ever alpha, and
  [wild](https://github.com/davidlattimore/wild) has no Mach-O support.
- **Linux x86-64:** rust-lld is the default since 1.90
  ([blog](https://blog.rust-lang.org/2025/09/01/rust-lld-on-1.90.0-stable/)).
  On ripgrep debug builds, incremental links got 7× faster (40% end to end)
  and clean builds 20% faster. Opt out with `-C linker-features=-lld`.

**Applies:** nothing to do. CI's Linux job already gets lld. Merging the
test binaries (section 2) removed 15 links per test build, which helps on
every OS.

### Parallel front-end
Not stable. It has been on by default on nightly only since
nightly-2026-11-14, with 2 threads, set with
`-Zunstable-options --jobs-frontend=N`
([blog](https://blog.rust-lang.org/2026/11/16/enabling-parallel-frontend-on-nightly/)).
It cuts `check` by 44% and opt builds by 28% on average with 8 threads.

**Applies:** not on stable. Stoic is one crate, so it would gain most here
once the front-end is stable.

### Incremental and Cranelift
Incremental compilation is on for dev builds and off for release. Since
1.99, cargo also turns it off when `CI` is set.

The Cranelift backend (`rustc-codegen-cranelift-preview`,
`codegen-backend = "cranelift"`) is nightly-only. It supports aarch64
macOS but can't unwind there, which forces `panic=abort`. That breaks
`catch_unwind` (used by the language server and by the self-spec runner,
which turns a panic into `fail ID`)
([cg_clif](https://github.com/rust-lang/rustc_codegen_cranelift)).

**Applies:** no.

### Dev-profile tweaks for the test loop
The cargo book's build-performance chapter suggests
`debug = "line-tables-only"` and, for dependencies, `debug = false`
([cargo guide](https://doc.rust-lang.org/cargo/guide/build-performance.html)).
The perf book reports 20–40% build-time savings from turning dev debuginfo
off.

`[profile.dev.package."*"] opt-level` only matters when dependency code is
hot in tests. Stoic's only dependencies are serde and serde_json, and its
tests' time goes to child processes, sleeps and its own code (section 2).

**Measured:** line-tables-only saves about 7%, which is far less than the
book's figure, because linking and running dominate here. **Kept.**
`opt-level = 1` (and `opt-level = 1` for the test profile alone) was
measured and **dropped**; see section 3.

### `cargo test`
Cargo runs test binaries **one after another**: no stable or unstable flag
runs them in parallel, and only cargo-nextest does. Each `tests/*.rs` file
is its own crate and link. matklad's
["Delete Cargo Integration Tests"](https://matklad.github.io/2021/02/27/delete-cargo-integration-tests.html)
recommends one `tests/it/main.rs` with the others as modules; for Cargo's
own suite that meant 3× faster compiles.

On edition 2024 (1.85+), doctests are merged into one binary
([edition guide](https://doc.rust-lang.org/edition-guide/rust-2024/rustdoc-doctests.html)).
Stoic has none.

`build.build-dir` has been stable since 1.91, and 1.100 switched to a new
intermediate-artifact layout. Scripts shouldn't parse
`target/debug/deps` names; the ones used here were scratch tools.

**Applies:** yes. This was the biggest win (section 2).

### New in 1.85 to 1.100
- 1.86: `-O` is opt-level 3.
- 1.90: lld on x86-64 Linux.
- 1.91: `build.build-dir`.
- 1.92: the cargo build-performance chapter.
- 1.95: LLVM 22.
- 1.97: linker warnings are shown.
- 1.99: LLVM 23, incremental off in CI, and a built-in `debug` profile.
- 1.100: `-Cprofile-sample-use` and the new build-dir layout.

Still nightly-only: `-Zprofile-hint-mostly-unused` (only useful for crates
with large dependency graphs), Cranelift, and the parallel front-end
([cargo changelog](https://doc.rust-lang.org/nightly/cargo/CHANGELOG.html)).
Whether `-Zshare-generics` has changed wasn't checked.

## 2. The test loop

### Where the time went

Before these changes, `cargo test` took 43–45 s from an empty target dir and 31 s
with the binaries already built. The building was the cheap part: a clean
test build takes 7 s and a lib edit relinks everything in 1.2 s. The run
was slow because cargo runs the binaries in turn, and a few tests spend
seconds waiting by design:

| binary (before) | s | what takes the time |
|---|---:|---|
| lib unit tests | 5.5 | one test: 2000 random session tangles, checked one after another (5.4 s) |
| `watch_run` | 6.6 | two 3 s sleeps proving `--watch` doesn't rerun |
| `lock_concurrency` | 6.1 | three refused `stoic lock` runs, each waiting out the 2 s guard |
| `self_spec` | 6.8 | 513 tests on 8 threads; 4 s, 2.9 s and five 2 s guard waits |
| `fmt` | 2.5 | a few thousand generated documents |
| `multi_agent` | 1.2 | |
| 13 others | 1.8 | |

The sleeps are the behaviour under test (a 2 s guard wait, a watcher that
must stay quiet), so they stay. What can change is that they wait one after
another.

### What changed

1. **One binary for sixteen integration files**
   (`tests/integration/main.rs`; the files are its modules). The harness
   runs every test on its threads, so `watch_run`'s sleeps overlap
   `lock_concurrency`'s: 6.8 s for the 75 tests, which took 16.4 s as
   sixteen binaries. A 76th test fails when a file in `tests/integration/`
   has no `mod` line, so a new file can't silently go unrun.
   `self_spec`, `multi_agent`, `scaling` and `harness` stay their own
   binaries, because CI, the README and `spec/harness.stoic` name them.
2. **The random-tangles test checks its 2000 cases on every core.** The
   cases are still drawn in one sequence from the same seed, then checked
   in chunks across threads: 5.4 s → 0.5 s.
3. **The self-spec runs one thread per core (at least 8, was 2 to 8) and
   starts the slowest tests first**, using the times the last run saved in
   `target/self-spec/durations.txt`. Most of its time is process creation:
   one run makes about 2200 `git` calls plus the `stoic` runs, and takes
   10 s user and 13 s system CPU with 8 threads. Threads past one per core
   make it slower, because spawning children contends in the kernel:

   | threads | 8 | 12 | 18 | 24 | 36 |
   |---|---:|---:|---:|---:|---:|
   | self-spec s, longest first | 7.0 | 5.7 | 5.1 | 5.3 | 5.4 |
   | self-spec s, lock order | 6.9 | 5.6 | 5.4 | 5.5 | 5.6 |

   The order of the results and the results file don't change.

### Profiles, measured

These are on the merged layout. Each configuration had its own target dir,
built clean, then rebuilt after a one-line edit to a function body in the
middle of `src/checks.rs`:

| `[profile.dev]` | clean test build s | lib edit → tests built s | `cargo test` s | `target/` MB |
|---|---:|---:|---:|---:|
| default (`debug = full`) | 6.0–7.1 | 1.04–1.08 | 19.1–20.6 | 678 |
| `debug = "line-tables-only"` | 5.6–6.3 | 1.02–1.05 | 18.4–19.2 | 588 |
| `opt-level = 1` | 19.2 | 5.3 | 15.1 | 994 |
| `[profile.test] opt-level = 1` | 13.2 | 4.0 | 14.7 | 1161 (and `cargo build` rebuilds 3.7 s) |

Four interleaved clean builds per setting, full against line tables:
6.34, 6.29, 6.09 and 6.13 s against 5.70, 5.67, 5.90 and 5.78 s, so about
−0.45 s (−7%). `opt-level = 1` only helped the random-tangles test, which is
now parallel anyway, while every edit cost 4 s more.

## 3. Release binary: LTO, PGO, target-cpu

Each variant was built clean into its own target dir, then rebuilt after
the same one-line body edit. Release builds aren't incremental, so with fat
LTO a rebuild costs nearly as much as a clean build:

| variant | clean build s | rebuild after an edit s | binary bytes |
|---|---:|---:|---:|
| fat LTO, 1 CGU (current) | 26.5 | 25.2 | 2 408 384 |
| cargo default (no LTO, 16 CGUs) | 7.0 | 4.7 | 3 059 088 |
| thin LTO, 16 CGUs | 8.0 | 4.9 | 3 057 744 |
| fat + `-C target-cpu=native` | 26.0 | 23.4 | 2 402 800 |
| `scripts/pgo.sh`, fat | 72.8 whole pipeline | same | 2 641 904 |
| `scripts/pgo.sh`, default profile | 41.0 whole pipeline | same | 3 300 896 |

The runtime workload is the many-files one from `benches/REPORT.md`: 20
generated files (540 KB, 13.5k tests, reuse chains, 20 segments) committed
in git, plus a git copy of `spec/`. Each case ran 9 passes after a warm-up,
every binary once per pass in turn, and the table shows median wall ms /
median CPU ms (user +
system, from `wait4`). The language server opens a 400-module file, then
receives 10 keystrokes:

| case | fat | PGO + fat | default | PGO + default | thin |
|---|---:|---:|---:|---:|---:|
| `stoic .` (20 files) | 64.0 / 62.6 | 60.9 / 58.9 | 68.3 / 66.3 | 62.8 / 61.3 | 66.6 / 64.7 |
| `stoic . -f json` | 83.6 / 81.1 | 76.4 / 75.1 | 88.4 / 86.1 | 82.4 / 80.5 | 83.9 / 81.7 |
| `tests .` | 79.2 / 77.1 | 82.9 / 80.8 | 83.5 / 81.6 | 78.8 / 76.9 | 79.9 / 78.0 |
| `check .` | 188.9 / 185.5 | 184.7 / 181.1 | 197.7 / 194.0 | 186.9 / 183.4 | 191.7 / 187.4 |
| `lock .` (fresh) | 129.8 / 116.9 | 134.8 / 121.5 | 136.3 / 122.7 | 130.2 / 116.2 | 131.7 / 118.0 |
| `lock .` (one edit) | 166.5 / 153.4 | 169.8 / 156.6 | 173.0 / 159.7 | 167.3 / 153.1 | 167.4 / 153.8 |
| `verify` | 130.8 / 127.9 | 133.5 / 130.4 | 137.6 / 134.5 | 129.4 / 126.4 | 133.7 / 130.3 |
| `verify --against HEAD` | 189.9 / 186.2 | 190.2 / 187.0 | 197.8 / 194.3 | 188.3 / 184.4 | 191.9 / 188.4 |
| `fmt --check` | 15.9 / 14.5 | 15.3 / 13.9 | 16.8 / 15.6 | 15.2 / 13.8 | 15.9 / 14.6 |
| `brief .` | 102.9 / 100.3 | 106.6 / 103.9 | 107.9 / 105.2 | 105.7 / 102.4 | 104.5 / 101.7 |
| `merge-lock` driver | 108.0 / 96.4 | 104.8 / 92.6 | 111.3 / 99.1 | 108.0 / 96.6 | 107.4 / 95.4 |
| spec/: compile | 12.7 / 11.0 | 12.5 / 10.8 | 12.9 / 11.2 | 12.6 / 11.1 | 12.8 / 11.3 |
| spec/: `check` | 37.8 / 35.2 | 36.2 / 33.7 | 36.6 / 34.4 | 37.0 / 34.3 | 36.2 / 33.6 |
| spec/: `lock` (fresh) | 45.4 / 34.6 | 46.5 / 35.2 | 46.6 / 34.8 | 44.5 / 33.6 | 46.2 / 35.7 |
| spec/: `verify` | 27.9 / 25.2 | 28.1 / 25.8 | 28.0 / 25.6 | 28.2 / 25.8 | 27.7 / 25.3 |
| spec/: `brief` | 24.2 / 21.9 | 24.2 / 21.9 | 24.5 / 22.2 | 24.5 / 22.1 | 24.4 / 22.1 |
| **sum** | **1408 / 1330** | 1407 / 1329 | 1467 / 1387 | 1402 / 1322 | 1422 / 1342 |
| LSP didOpen ms | 15.5 | 14.0 | 16.3 | 14.7 | 15.0 |
| LSP keystroke ms | 13.9 | 11.9 | 14.4 | 13.0 | 13.0 |

An earlier 7-pass run with `native` in place of the PGO-without-LTO binary
agreed with this one. Its sums were 1414 for fat, 1404 for PGO + fat, 1457
for the default profile and 1443 for `native`, with keystrokes of 14.1,
13.2, 15.0 and 15.0 ms.

What the numbers say:
- **Wall time is CPU time.** Every command is single-threaded and
  compute-bound, so PGO and LTO are the right levers. They just have little
  left to give.
- **Fat LTO against cargo's defaults:** 4% less CPU and a 21% smaller
  binary, for 19.5 s more per release build.
- **PGO** speeds up the language server (keystrokes −14%) and the compile
  paths (prose −6%, JSON −9%). It slows `tests`, `lock` and `brief` by
  3–5%, so the CLI suite comes out even. The training set is
  examples/bench.rs's flat specs plus every command on `spec/`. It weighs
  compiling more heavily than locking, and the regressions follow that
  imbalance. A better-matched training set might do better; this one
  doesn't justify making releases depend on it.
- **PGO without LTO** matches fat LTO (1322 against 1330) and builds in
  41 s for the whole pipeline. Its binary is the largest (3.3 MB).
- **Thin LTO** is within 1% of fat and builds in 8 s, but gains no size.

### Recommendation

- Keep `lto = "fat"`, `codegen-units = 1` for `[profile.release]`. Release
  builds are rare: the test loop uses the dev profile, and fat LTO gives the
  smallest and fastest binary. Its cost is 26 s per build instead of 7 s.
- When iterating on performance (`scripts/bench.sh` rebuilds release every
  run), use
  `CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`:
  8 s, within 1%. Compare final numbers with the real profile.
- Don't make release builds depend on PGO. `scripts/pgo.sh` reproduces the
  measurement; revisit it if language-server latency becomes the priority,
  or once the training set covers locking as well as compiling.
- Leave `target-cpu`, `panic` and `strip` as they are.

## 4. Before and after

Before is the code without these changes and after is with them; every figure is
wall seconds. The test-loop rows were measured the same way on both: two
runs each, every configuration in its own target dir, and a one-line body
edit in `src/checks.rs` for the rebuilds. The `cargo build` rows come from
a run that appended a comment instead:

| | before | after |
|---|---:|---:|
| `cargo build`, clean | 5.0–5.1 | 4.7 |
| `cargo build` after a lib edit | 0.6 | 0.6 |
| `cargo test --no-run`, clean | 6.6–7.8 | 5.8–6.2 |
| `cargo test --no-run` after a lib edit | 1.2 | 1.05–1.08 |
| `cargo test`, binaries built (first run, second run) | 36.7–37.0, 30.6–31.1 | 16.5–16.9, 14.1–14.2 |
| `cargo test` from an empty target dir (interleaved) | 45.0, 42.5 | 21.7, 21.9 |
| `cargo test --test self_spec` (513 tests) | 6.8 | 5.1 |
| `target/` after `cargo test` | 771 MB | 589 MB |
| `cargo build --release`, clean | 28.3–29.6 | 27.1 (profile unchanged) |
| release binary | 2 408 384 B | 2 408 384 B (unchanged) |
| runtime (section 3) | fat LTO | fat LTO (unchanged) |

Per test binary after the change: lib 0.5 s, `harness` 0.5 s,
`integration` 6.8 s, `multi_agent` 1.2 s, `scaling` 0.0 s and `self_spec`
5.1 s. There are 378 passing tests, the 377 from before plus the
`integration` binary's module guard, and 4 ignored. The self-spec verdict
is unchanged: `verified: 513/513 locked tests passed`.

Left as they are:
- `watch_run` (6.6 s) and `lock_concurrency`'s force-unlock test (6.1 s)
  set the integration binary's time, and they wait by design.
- The self-spec is bound by process creation. Fewer `git` calls per test
  project would shorten it, but that means rewriting test setup.

## 5. Reproduce

```sh
rustup component add llvm-tools   # once, for PGO
scripts/pgo.sh                    # instrument, train, merge, rebuild -> target/pgo/stoic
PGO_VERBOSE=1 scripts/pgo.sh      # also list functions training never ran
CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 scripts/pgo.sh
cargo test --test integration lock_concurrency::   # one file of the merged binary
```

The comparison scripts (an interleaved runner over the many-files workload,
and the build-time and profile sweeps) were scratch tools and are not
committed. The workload generator is the one behind `benches/REPORT.md`.
