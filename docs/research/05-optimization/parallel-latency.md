# 05: Parallelism, small-command latency and allocation (std only)

The algorithmic hot paths were fixed first (`benches/REPORT.md`). This note
targets the commands AI agents run dozens of times on small specs: `check`,
`lock`, `verify --run`, `segments` and `brief`, on 1 to 12 files with 200 to
1 000 tests. It keeps to std (Rust 1.97) and adds no crates.

All numbers are from an 18-core Apple Silicon Mac (6 performance cores, 12
efficiency cores) running macOS 27.2. Every before/after timing interleaves
the two binaries and is repeated; only differences larger than the spread
between repeats count.

## 0. The short version

- **Small commands were mostly waiting on git, not computing.** On a 2-file,
  213-test spec, `stoic check` took 16 ms. Compiling it in-process takes
  about 2 ms, and the process floor is 2.7 ms. Each `git` run costs about 5 ms
  on macOS, and `check` ran three of them one after another (the claims read).
  `verify --against` ran twelve.
- **The fix is to run git concurrently and earlier, not to cut git runs.** The
  same git runs, with the same arguments, now start before any of them is
  waited for. Read-only commands (check, verify, segments, brief) start them
  before compiling. Result: small check 16 → 6.7 ms, verify 15.5 → 6.8,
  `verify --against` 47 → 15, lock 25 → 12.
- **Finding git on PATH once saves about 0.35 ms per run.** Spawned by name,
  each git run searched PATH inside the spawn, with one failed exec per folder
  ahead of git's. Here that was 13 failures per run (git is 14th of 30
  folders): 0.47 ms to start git by name, 0.13 ms by path.
- **CPU parallelism helps only in coarse pieces.** Splitting `check` into
  compile, format and drift, three independent jobs, cut spec/ check
  34 → 15 ms (including the git overlap) and the 13.5k-test check
  179 → 103 ms. Compiling files in parallel didn't pay off, and was dropped
  (§3). This allocator gets slower per thread as threads are added, and the
  per-file work is small.
- **Allocations dropped 20–29% in lock and verify** because definitions are
  serialized through a borrowed view instead of trimmed deep copies, and
  through a few smaller fixes (§4).
- **Startup is already at the floor.** `stoic --version` starts within
  0.1 ms of a hello-world Rust binary (2.55 vs 2.44 ms, fork+exec+wait from
  Python; `/usr/bin/true` takes 1.87).

## 1. What std offers, and what applies

| Finding | Source | Applies to Stoic? |
|---|---|---|
| `std::thread::scope` (1.63) lets threads borrow non-`'static` data and joins any thread left unjoined before it returns. A panic in an unjoined thread makes `scope` panic. | [std::thread::scope](https://doc.rust-lang.org/std/thread/fn.scope.html) | Yes: `check` runs its three jobs in one scope (`par::later`), and `merge-lock --check` reads both sides in one. |
| Spawned threads get a 2 MiB stack by default. | [std::thread](https://doc.rust-lang.org/std/thread/index.html) | Measured here: spawning and joining one thread costs 18–23 µs, and 12 cost about 110 µs. That is cheap next to a 5 ms git run. |
| `available_parallelism` isn't cached ("should not be called from hot code"). It can overcount under quotas or affinity masks and can return `Err`. | [available_parallelism](https://doc.rust-lang.org/std/thread/fn.available_parallelism.html) | Asked once, in a `OnceLock`, with 1 on `Err` (`par::threads`). It answers in 1.8 µs here, but caching it costs nothing. |
| `OnceLock` (1.70) and `LazyLock` (1.80) give one-time initialization in a `static`. | [LazyLock](https://doc.rust-lang.org/std/sync/struct.LazyLock.html) | `OnceLock` holds the thread count and where PATH has git and sh (`program.rs`). |
| `Command` uses `posix_spawn` on Apple unless something forces fork/exec (`pre_exec`, uid/gid, a changed PATH with a bare name, or a relative program with `current_dir`). | [unix.rs in std](https://raw.githubusercontent.com/rust-lang/rust/master/library/std/src/sys/process/unix/unix.rs) | Stoic stays on that fast path (`-C dir`, never `current_dir`). Started by name, the spawn still probes each PATH folder in turn, which was the 0.35 ms per run above. |
| Spawn costs grow with environment size and PATH search. Spawning from several threads barely helped on a laptop. | [kobzol, 2024](https://kobzol.github.io/rust/2024/01/28/process-spawning-performance-in-rust.html) | Spawning first and waiting afterwards overlaps the *children's* run time (git's ~4 ms startup) without extra threads. Three git runs: 15.0 ms one after another, 9.1 ms started together (Python `Popen`, which spawns slowly; Rust does better). |
| macOS process launch floor: about 0.9 ms in dyld/libSystem for a C `true`, and "can't be optimized further". | [Apple DTS](https://developer.apple.com/forums/thread/813195) | Stoic's own startup adds about 0.1 ms over a hello-world binary. Nothing to win there. |
| Fat LTO and one codegen unit are worth 10–20%; `panic=abort` and `strip` mostly cut size. | [perf book: build config](https://nnethercote.github.io/perf-book/build-configuration.html) | Already done (`benches/REPORT.md`). `panic=abort` stays off (panics read as before). |
| `print!` locks stdout on each call, std's stdout is line-buffered even into a pipe, and block buffering for non-tty stdout hasn't landed. | [perf book: I/O](https://nnethercote.github.io/perf-book/io.html), [rust#60673](https://github.com/rust-lang/rust/issues/60673), [PR #148274](https://github.com/rust-lang/rust/pull/148274) | Already handled (`Lines` writes 32 KB at a time; `benches/REPORT.md`). |
| A counting `GlobalAlloc` wrapping `System` with relaxed atomics, as in the `System` docs. It must not re-enter the allocator, and counts aren't exact under optimization. | [std::alloc::System](https://doc.rust-lang.org/std/alloc/struct.System.html), [GlobalAlloc](https://doc.rust-lang.org/std/alloc/trait.GlobalAlloc.html) | Used to count allocations per command (§2). Its shared atomics serialize threads, so time parallel code without it (§3). |
| Heap advice: `with_capacity`, `Cow` / borrowing instead of cloning, reuse buffers, avoid `format!` in loops. | [perf book: heap allocations](https://nnethercote.github.io/perf-book/heap-allocations.html) | Applied where profiles pointed (§4). |
| SipHash 1-3 is slow for short keys. A std-only Fx-style hasher via `BuildHasherDefault` is possible. | [perf book: hashing](https://nnethercote.github.io/perf-book/hashing.html), [BuildHasherDefault](https://doc.rust-lang.org/std/hash/struct.BuildHasherDefault.html) | Not done. SipHash is 4.5% of spec/ verify, and keys come from spec text, so a non-keyed hasher invites crafted collisions in the language server. |

Newer std APIs (`Vec::extract_if`, `String::extend_from_within`, `io::pipe`,
1.87; [release notes](https://blog.rust-lang.org/2025/05/15/Rust-1.87.0/))
had no hot path to serve here.

## 2. How it was measured

- **Workloads:** `small` is 2 generated files with 213 result lines, segments
  and owners. `self` is a copy of `spec/` (12 files, 937 result lines). `large`
  is 20 files with 14 132 result lines, a 20-deep cross-file chain and
  20 segments. `unfmt` is 6 files left unformatted, plus one file with syntax
  errors and one with analysis errors. Each workload is locked, has a passing
  and a mixed results file, and is committed in its own git repository. The
  generator and bench scripts are those behind `benches/REPORT.md`, extended
  for this work and not committed.
- **Wall time:** the median of 10 runs after a warm-up, the before and after
  binaries alternating run by run. Peak RSS comes from `wait4`.
- **Allocations:** the CLI's own `main.rs`, `include!`d into a scratch crate
  with a counting `#[global_allocator]` that reports at exit to
  `$STOIC_ALLOC_OUT`. stdout and stderr stay the real ones.
- **Phases and profiles:** an in-process harness times each library phase
  (best of N) and samples one allocation in N with `Backtrace::force_capture`
  behind a re-entrancy guard, attributing it to the first `stoic::` frame.
  CPU profiles come from `sample(1)` on a loop.
- **Syscalls:** `dtruss` needs root. A small `DYLD_INSERT_LIBRARIES`
  interposer counts libc file-system calls and spawns, for counting only,
  never timing. A PATH shim counts git runs exactly.

## 3. What was tried and dropped

**Compiling the files of a multi-file `stoic FILES` in parallel.** A per-file
session gives each file its as-alone result whatever else it compiled. Groups
of files that reach each other (found by a parsing pre-pass) could therefore
compile on separate threads with identical output. It was slower:

- spec/ took 12.3 ms instead of 11.9.
- The 20-file chain is one group and took 67.4 ms instead of 65.9.

The reasons:

- spec/ is genuinely connected: `expectations.stoic` tests elements of
  `verify`, `lock` and `syntax`, so 8 of its 12 files form one group.
- The pre-pass costs a parse.
- Parallel parsing scales poorly here: 5.0 ms on 1 thread, 3.4 on 2, 2.5 on
  6 and 2.2 on 18, warm. The first in-process measurement even showed
  2 threads slower than 1, but that was the counting allocator's shared
  atomics.

**Fanning `fmt --check` out to every core.** On 20 files (540 KB) it took
16.5 ms on 1 thread, 9.5 ms on 4 and 11.1 ms on 18, at peak RSS of 4.8, 10.5
and 27 MB. The system allocator keeps memory per thread, so `par::map` stops
at 4 threads (`par::MAX_THREADS`).

**Reading the claims once per run instead of twice in `lock`.** The second
read gates the relock after compiling. Moving it earlier would widen the
window in which another agent's claim goes unseen. It stays sequential and
costs about 4.5 ms on a small spec.

**Starting `verify --run`'s git reads before the test command.** The command
might change what git says, so the reads start after it finishes.

## 4. What changed (each commit says more)

1. Claims reads and `--against` reads start their git runs together:
   is-work-tree, local tip and origin's tip, then seq and ls-tree, then every
   claim file; the ref check and the `show`. Each run gets the same arguments,
   none of them writes, and an option-like ref is still refused before
   anything runs.
2. Read-only commands start those reads on a thread before compiling
   (`par::Pending`, which joins on drop, so no thread or child outlives a
   run). `check` runs its compile, format and drift jobs on a scope for specs
   of 16 KiB or more. All printing stays on the main thread, in the original
   order.
3. segments, brief (its work-tree and `origin/main` questions and its `--as`
   claims) and merge-lock `--check` (its three questions and both sides) get
   the same treatment.
4. `fmt --check` formats on up to 4 threads, each thread keeping only its
   verdict.
5. `sema::Trimmed` serializes an element as a copy without its comments or
   tests would, without making the copy. It names every field, so a new field
   won't compile until it's handled, and a test compares it with the copy on
   every element of spec/, the fixtures and the examples.
6. Smaller fixes:
   - A test target's spec JSON is written once per file, not once per test
     (29 tests in spec/ share `verify.verify`).
   - `slug` builds one string instead of a Vec of parts.
   - Identical checked values skip parsing.
   - verify clones each locked test once, not twice.
   - `renamed` borrows its keys.
   - `own_part` looks at the last two line starts instead of searching the
     whole spec line.
   - `coverage::clashes` canonicalizes each path once.
   - Field props are no longer cloned twice.
7. git and sh are found on PATH once per run. If a spawn from the found path
   fails, the program is spawned by name exactly as before. Windows keeps the
   name.

Every command's stdout, stderr, exit code and written files match main's
binary byte for byte, across 20 runs of each case on every workload. That
includes runs with stderr merged into stdout, which checks the interleaving.
Lock hashes are unchanged.
