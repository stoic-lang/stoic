# Stoic: multi-agent workflow and performance report

**Summary.** Each part of this report is measured against the code before it. The
first sections (Method to Workflow findings) are the baseline, when every command scaled
quadratically; the rest are the fixes and what they measured:

- [After: linear scaling](#after-linear-scaling): 11 fixes, every command linear again
  (flat-10000 prose 6.5 s → 143 ms, verify 8.2 s → 268 ms, an LSP keystroke on flat-1000
  32 → 7.9 ms).
- [Many files, reuse across them, segments](#many-files-reuse-across-them-segments):
  20 files, 13.5k tests (brief 10×, multi-file compile 5.7×, check 3.4×,
  merge-lock 3× faster).
- [Editor latency and footprint](#editor-latency-and-footprint): the language
  server and editors (incremental sync, coalesced diagnostics; 20 queued
  keystrokes 298 → 20 ms).
- [Git latency, parallelism, allocation](#git-latency-parallelism-allocation):
  the small specs agents run most (check, lock, verify, segments, brief and
  merge-lock 42-68% faster there).

The test-loop and toolchain measurements (`cargo test` 31 s → 14 s, the release profile,
optional PGO) are in `docs/research/05-optimization/toolchain.md`.

**Setup:** Apple Silicon Mac, macOS 27.2, Rust 1.97.1, release build. Reproduce
with `scripts/bench.sh` (options: `--only flat-1000,lsp-1000`, `--runs N`); the
multi-agent scenarios are `cargo test --test multi_agent -- --nocapture`, and the
heavy variants are `cargo test --test multi_agent -- --ignored`.

## Method

- `examples/bench.rs` generates its inputs into `target/bench` and runs the
  release binary as a child process.
- Each case gets one warm-up run, then 5 timed runs; tables show the median
  wall time. Peak RSS comes from one extra run under `/usr/bin/time -l` (`-v`
  on Linux).
- `--phases` times each phase in-process with a counting allocator, best of N.
- The language server is driven with framed JSON-RPC: didOpen, then 20
  keystrokes per session (each typed into a handler in the middle of the file,
  full sync), then hovers. Server RSS comes from `ps`.

## Inputs

- **flat-N:** one file with N elements, 4 tests each.
- **chain:** 200 files in 20 cross-file `->` chains of depth 10.
- **nest-250:** elements nested 250 deep.
- **results-50k:** 50 000 result lines for flat-10000's lock.

## Results (median ms / peak RSS MB)

| case | flat-100 | flat-1000 | flat-3000 | flat-10000 |
|---|---:|---:|---:|---:|
| prose | 4.3 / 6 | 79 / 34 | 594 / 95 | 6 483 / 277 |
| `-f json` | 3.6 | 36 | 213 | 2 258 / 295 |
| `tests` | 4.5 | 47 | 274 | 2 765 / 354 |
| `lock` | 9.0 | 74 | 449 | 5 336 / 354 |
| `verify` | 5.7 | 99 | 666 | 8 202 / 367 |
| LSP didOpen → diagnostics | 2.1 | 35.7 | 218 | 2 282 |
| LSP keystroke → diagnostics | 1.7 | 32.0 (p95 33.6) | 215 | 2 293 |
| LSP hover | – | 9.8 | – | – |

Other cases:

- **chain:** prose of a chain's end takes 3.4 ms (1.4 ms without reuse);
  `tests .`, `lock .` and `verify` take about 245–255 ms each.
- **nest-250:** 8–18 ms, but 30 MB RSS for an 11 KB file. Memory grows
  quadratically with depth (4 MB at depth 50, 18.5 MB at 200).
- **results-50k:** verifying against flat-10000's lock takes 7.9 s; against a
  1-test lock, 5.8 ms. Reading results isn't the cost.
- **LSP memory:** RSS climbs from 36 MB to 266 MB within 50 keystrokes on
  flat-1000, then plateaus (not a leak); 590 MB at flat-3000. Editing a chain
  root with 10 files open republishes all 10 in 4.4 ms.

## Scaling

Quadratic. From 1 000 to 10 000 elements every command slows down 59–83×; to
3 000, 6–7.5×. Only parsing, spec/JSON rendering and hashing are linear. Up to
about 1 000 elements everything stays under 100 ms; at 10 000 a keystroke
costs 2.3 s.

Phases on flat-10000:

| phase | ms |
|---|---:|
| parse | 22 (127 MB heap) |
| analyze | 473 |
| collect tests | 1 768 |
| render prose | 4 283 |
| render json | 22 |
| `lock::snapshot` | 2 890 |
| `lock::build` | 3 514 |
| `duplicate_ids` | 718 |
| `outcomes` | 5.7 |
| `results::parse` | 1.6 |
| `lock::verify` | 7 761 |

## Problems, by priority

1. **`render/prose.rs` `links()`:** dedups names with `Vec::contains`, then
   re-splits every handler for every bound name and searches linearly: 4.3 of
   flat-10000's 6.5 s of prose. Fix: index handler words to writers once.
2. **`checks.rs` test ID uniqueness and target lookup:** a `seen` Vec scanned
   per test (O(tests²)); each test finds its target by walking every element
   and cloning it. Fix: HashMaps, a name index, references instead of clones.
3. **`resolve.rs` node clones and name lookups:** `node.clone()` deep-clones the
   whole subtree at every level (quadratic memory with depth), and
   `names_element` runs `find_named` over the whole document per field value.
   Fix: clone nodes without children; keep a per-file set of names.
4. **Double analysis in `lock::snapshot`/`checks::collect`:** fresh sessions per
   file, so files reached through `->` are re-analyzed for every user. Fix: one
   shared `Session` per run, as `compile_in` does.
5. **O(tests²) lock checks:** `duplicate_ids`, lookups in `verify`, and the
   relock diff in `main.rs`. Fix: index by `(file, id)` as `outcomes` does.
6. **The language server recompiles everything per message:** `publish` renders
   JSON it throws away, `direct_deps` re-parses, `OpenDocs::load` clones the
   buffer, and features rerun the pipeline. Fixes 1–4 should bring a
   flat-1000 keystroke from 32 ms to a few ms; then cache per document version.
7. **Parsing allocates about 50× the source size** (127 MB for 2.6 MB): linear,
   but it sets the memory floor.
8. **Pretty JSON is quadratic in nesting depth** (indentation); compact JSON
   would avoid it.

## Multi-agent scenarios (all pass)

1. **Four agents against a shared origin, gated at the same instant:** the
   honest agent verifies; a hand-placed results file with tests that write
   nothing is rejected ("no fresh results"); an agent that loosens a test and
   relocks is caught by `--against`; an agent that edits only `stoic.lock` is
   caught too. Fresh CI clones reach the same verdicts. An agent that moves its
   local `origin/main` passes locally but fails in CI, as documented.
2. **`stoic lock` racing `stoic verify` in one worktree:** zero torn locks;
   every "verified" read a whole, valid lock; no guard or temp files left. Under
   SIGKILL the old lock always stayed intact.
3. **Two branches that both relock:** without `.gitattributes` the lock gets
   conflict markers and `verify` rejects it; with `merge=binary` one side stays
   whole. "Resolve the specs, then relock" verifies in every case.
4. **Agents splitting the tests:** each half alone fails with the other half
   MISSING; both results files together verify. Overlapping IDs: pass + fail is
   FAILED, pass + skip is SKIPPED.
5. **Two language servers on one folder:** each stays consistent with its own
   buffers, and transitive refresh through `->` works.

## Workflow findings

All four have since been fixed:

- `stoic lock` held its guard for the whole compile, so concurrent relocks were
  mostly refused (633–766 of 800 at scale) and an interrupted run almost
  always left a guard behind. **Fixed:** runs compile without the guard and
  hold it only to read the current lock and write the new one, waiting up to
  2 s for it; a lock that changed since the run read it is reported
  ("relocked on top of it") and diffed against what was replaced. Now 0 of
  800 are refused, with zero torn locks; 40 runs killed at points spread over
  a whole run left a guard 0–2 times, each removed by the next run.
- A killed write could leave `.stoic.lock.<pid>-<n>.tmp`, undocumented and
  never cleaned up. **Fixed:** each `stoic lock` removes the ones whose pid
  has exited, and the README documents them.
- For a duplicated ID, skip beat pass, but the README only said a fail wins.
  **Fixed:** fail > skip > pass is documented and tested.
- A `.stoic` file with git conflict markers produced one error per `>` (15
  for one conflict). **Fixed:** one error per conflict block, at its
  `<<<<<<<` line, plus at most the duplicate-name errors both sides cause.

## After: linear scaling

Same machine and method, after the 11 fixes that follow this report
(each its own commit). Outputs are byte-identical: the golden, brief and fmt
tests pass unchanged, and every CLI format and `stoic tests` on the bench
inputs, the fixtures and a generated spec with shared names, reuse and
errors print the same bytes and diagnostics as before.

### Results (median ms / peak RSS MB, 5 runs)

| case | flat-100 | flat-1000 | flat-3000 | flat-10000 | 1k→3k | 1k→10k |
|---|---:|---:|---:|---:|---:|---:|
| prose | 3.2 / 6 | 16 / 30 | 46 / 80 | 143 / 259 | 2.8× | 8.9× |
| `-f json` | 2.9 | 15 | 44 | 136 / 257 | 2.9× | 9.1× |
| `tests` | 3.5 | 21 | 60 | 188 / 294 | 2.9× | 8.9× |
| `lock` (relock) | 8.1 | 44 | 190 | 1 759 / 294 | 4.3× | 40× |
| `verify` | 4.4 | 29 | 81 | 268 / 308 | 2.8× | 9.4× |
| LSP didOpen → diagnostics | 1.0 | 8.9 | 27 | 89 | 3.0× | 10× |
| LSP keystroke → diagnostics | 0.8 | 7.9 (p95 8.7) | 25 | 100 | 3.1× | 13× |
| LSP hover | 0.03 | 0.18 | 0.52 | 1.8 | 2.9× | 9.7× |

Before, for comparison: prose 79 / 594 / 6 483 ms at 1k / 3k / 10k
(7.5×, 82×), `tests` 47 / 274 / 2 765, `verify` 99 / 666 / 8 202, keystroke
32 ms and hover 9.8 ms at flat-1000.

Other cases:

- **nest-250:** prose 3.6 ms / 5.7 MB (was 8–18 ms / 30 MB), `tests` 6.0 MB,
  `lock` 6.1 MB, `-f json` 9.8 MB (its output alone is 4.4 MB: pretty JSON
  grows with the square of the depth). analyze takes 0.73 MB of heap (was
  22.9 MB).
- **LSP memory:** 41 MB after 200 keystrokes on flat-1000 (was 266 MB), and
  37 MB after 60. 106 MB at flat-3000 (was 590 MB).
- **chain:** unchanged (3.6 ms for the end of a chain; `tests .` 140 ms,
  `lock .` 74 ms); 10 republishes after editing a chain root take 4.4 ms.
- **results-50k:** 268 ms against flat-10000's lock (was 7.9 s).

### Phases (best of 5, ms)

| phase | flat-1000 | flat-3000 | flat-10000 | 1k→3k | 1k→10k | flat-10000 before |
|---|---:|---:|---:|---:|---:|---:|
| parse | 2.0 | 6.0 | 21 | 3.0× | 10× | 22 |
| analyze | 2.2 | 6.9 | 24 | 3.1× | 11× | 473 |
| collect tests (shared session) | 3.7 | 12 | 41 | 3.1× | 11× | 1 768 |
| render prose | 3.7 | 11 | 38 | 3.0× | 10× | 4 283 |
| render json | 2.8 | 8.6 | 29 | 3.0× | 10× | 22 |
| `compile_in` prose (whole) | 10 | 33 | 112 | 3.1× | 11× | – |
| `lock::snapshot` | 14 | 41 | 144 | 3.0× | 11× | 2 890 |
| `lock::build` | 18 | 56 | 193 | 3.1× | 11× | 3 514 |
| `lock::verify` | 20 | 61 | 214 | 3.0× | 11× | 7 761 |

Before, flat-1000 → flat-3000: render prose 42 → 365 ms (8.7×), collect
tests 17 → 132 ms (7.8×), analyze 6.6 → 45 ms (6.8×).

### What each fix changed

1. **`links()` indexes handler words once** (prose.rs): every handler is
   split once into a word → writers index; readers are grouped by name in a
   HashMap. render prose at flat-3000: 365 → 11 ms.
2. **Test ID uniqueness uses a HashMap** (checks.rs): collect tests at
   flat-3000 132 → 42 ms.
3. **Test targets come from a name index, borrowed** (checks.rs, `sema::ElementIndex`,
   `resolve::Report::element`): no walk or clone per test; 42 → 12 ms.
4. **Resolving copies nodes without their children** (resolve.rs): the
   subtree is no longer cloned once per ancestor. nest-250 analyze 22.9 →
   0.65 MB of heap, CLI RSS 30 → 5.5 MB.
5. **Name lookups go through a per-file index, and documents are borrowed**
   (resolve.rs `NodeIndex`): `names_element` and `->` lookups no longer walk
   the file, the base node isn't cloned, and the analyzed document isn't
   copied. analyze at flat-3000: 44 → 6.6 ms, 40 → 30 MB of heap.
6. **The language server checks without rendering** (`lib::check_in`):
   keystroke 14.1 → 12.0 ms.
7. **Each buffer is parsed once per change and shared** (`Parsed` in
   `OpenDoc`, `Loader::parsed`): `direct_deps` and other files' references
   to an open buffer reuse its parse instead of copying and re-parsing it.
   Keystroke 12.0 → 9.5 ms.
8. **The lexer reserves its token buffer** (lexer.rs): growing a
   multi-megabyte Vec by realloc on every parse left the macOS server at
   ~270 MB RSS with a live heap under 25 MB. 60 keystrokes: 253 → 41 MB.
9. **The analysis is kept per document version** (lsp): hover and
   completion reuse what the last publish analyzed; a change clears it and
   a change to a dependency republishes (and so refreshes) it. Hover
   5.3 → 0.16 ms.
10. **Diagnostics-only checks skip test definitions** (`checks::check_with`):
    `compile_in`, the server and dependency reports no longer serialize
    every test's target. Keystroke 9.2 → 7.3 ms; `compile_in` at flat-3000
    39 → 31 ms.
11. **Pretty JSON is written into an exactly sized buffer** (render/mod.rs):
    nest-250 `-f json` 11.6 → 9.8 MB RSS, for ~20% more render time (a
    counting pass first).

`tests/scaling.rs` guards this: compiling and collecting the tests of a
synthetic spec 4× larger (300 → 1 200 elements with fields, examples,
shared names, local and cross-file reuse) must take under 8× as long, best
of 3. It's ignored in debug builds; run it with `cargo test --release --test
scaling -- --ignored`. It measures 4.1× now; on the code before these fixes
it measures 11×.

### Targets

| target | result |
|---|---|
| every phase ≤ 3.6× (1k→3k), ≤ 12× (1k→10k) | met: 2.6–3.2×, 9.6–11.2× |
| every CLI command ≤ 3.6×, ≤ 12× | met except `lock` (4.3×, 40×), see below |
| flat-10000 prose < 1 s | met: 143 ms |
| LSP flat-1000 keystroke ≤ 10 ms median, hover ≤ 3 ms | met: 7.9 ms, 0.18 ms |
| nest-250 peak RSS ≤ 10 MB | met: 5.7 MB prose, 9.8 MB `-f json` |
| LSP RSS after 60 keystrokes ≤ 100 MB | met: 37 MB |

### Left

- `stoic lock` over an existing lock was still quadratic, and `stoic tests .`
  re-analyzed shared dependencies per file. Both were fixed by the concurrent
  workflow change (the relock diff is indexed by `(file, id)` in `lock::diff`,
  and `stoic tests` shares one session across files).
- **Parsing allocates ~45× the source** (121 MB for 2.6 MB): linear, but it
  sets the memory floor (parser.rs).
- **LSP at flat-10000** is linear now but takes 100 ms per keystroke;
  incremental parsing would be the next step.
- **Pretty JSON stays quadratic in depth**, by format: compact JSON would
  change the output.

## Many files, reuse across them, segments

**Workload:** 20 generated files (540 KB), 13 492 tests (field examples with
verdicts and given steps, test elements with checked values), local and
cross-file `->` reuse (each file reuses the one before, so the files form a
20-deep chain), nested named elements, 20 segments (16 with owners), a
passing `results.txt` and a mixed one (fails, skips, disputes, missing,
wrong values), all committed in git; and a copy of `spec/`. Release build,
5 runs after a warm-up, median wall time, peak RSS from `wait4`. Before is
the code without these changes; outputs, written locks and every diagnostic are
byte-identical (172 captured outputs, plus cyclic and broken specs in
several file orders, and malformed merge-lock sides).

| command (20 files, 13.5k tests) | before ms / MB | after ms / MB |
|---|---:|---:|
| `stoic .` (prose) | 348 / 45 | 61 / 39 |
| `stoic . -f json` | 353 / 102 | 82 / 103 |
| `tests .` | 144 / 58 | 78 / 57 |
| `check .` | 645 / 113 | 191 / 109 |
| `lock .` (fresh) | 184 / 67 | 129 / 67 |
| `lock .` (relock, one edit) | 256 / 109 | 184 / 102 |
| `verify results.txt` | 227 / 109 | 135 / 109 |
| `verify … --against HEAD` | 332 / 120 | 203 / 116 |
| `brief .` | 1 053 / 75 | 105 / 66 |
| `segments` | 52 / 27 | 38 / 25 |
| `merge-lock BASE OURS THEIRS` | 324 / 309 | 105 / 140 |
| `merge-lock --check` | 178 / 101 | 117 / 101 |

`spec/`: compile 15.7 → 11.7 ms, `check` 51 → 40, `verify` 42 → 30,
`brief` 108 → 24, `verify --against HEAD` 114 → 75. Binary 3.04 → 2.35 MB.

What changed:

1. **A file several specs reach is analyzed once** (`Session::per_file`):
   compiling, checking or briefing several files gave each a fresh
   session, so the chain was analyzed 210 times instead of 20. Each
   compile's reports are kept apart, as a fresh session would keep them,
   and a report from another compile is shared only where making it again
   would give the same one (none of the files it reached is under analysis
   or has a report of this compile that met one). A randomized test
   compiles 2000 tangles of files in random orders, each as alone.
2. **brief** renders from the model its snapshot analyzed (it analyzed
   every file twice) and asks git about each folder once, not per file.
   **check** no longer renders JSON it discards.
3. **SHA-256** hashes blocks in place (no padded copy of each definition)
   and with the Armv8 SHA-256 instructions where the CPU has them.
4. **merge-lock** borrows entries instead of copying every list twice,
   finds ours' order with a set instead of a scan per entry (90M string
   compares on 13k tests), and reads back the written fields from the text.
5. **verify** and **tests** print their per-test lines 32 KB at a time
   (stdout is line-buffered even into a pipe); a pass no longer computes
   the segment tag it doesn't print.
6. **Relock** reuses the lock parsed before compiling when the guard finds
   it unchanged (it was parsed three times), borrows lookup keys, and looks
   up segments only for files that changed.
7. **`-f json` for several files** builds each file's value from the model
   instead of rendering pretty JSON and parsing it back.
8. **Release profile:** fat LTO and one codegen unit, ~4% less CPU and a
   21% smaller binary (a release build takes ~25 s instead of ~8 s).

Left: each claims read runs git three times (verify, check, segments once;
lock and `--against` twice), and `--against` resolves the repository and
ref twice and parses the working copy's lock up to three times; reading
each once per run would save ~20 ms, but would change what a run sees if
a claim or the ref moves mid-run. `fmt` and `lock` fsync every file they
write (most of `fmt`'s time), by design. The git runs were later made
concurrent instead (see [Git latency, parallelism,
allocation](#git-latency-parallelism-allocation)).

## Editor latency and footprint

`cargo run --release --example lsp_bench` (spec/ files and a generated,
warning-free 426 KB spec; median of 20, keystrokes median / p95). Before is
the code without these changes. Details, sources and what was left alone are in
`docs/research/05-optimization/editors.md`.

| 426 KB spec | before | after |
|---|---:|---:|
| keystroke → diagnostics (full sync) | 14.8 / 18.2 ms | 14.5 / 16.7 ms |
| keystroke → diagnostics (range edit) | – (full sync only) | 13.2 / 15.9 ms, ~250 bytes sent instead of 426 KB |
| 20 keystrokes at once → last diagnostics | 298 ms, 20 publishes | 19.6 ms, 1 publish |
| hover | 0.29 ms | 0.03–0.07 ms |
| documentSymbol (2.8 MB reply) | 39.6 ms (33 in the server) | 13.2 ms (2.8 in the server) |
| server RSS: 200 keystrokes / then 5 symbol requests | 81 / 209 MB | 66–71 / 83 MB |

On lock.stoic (50 KB) a burst of 20 goes 6.4 → 0.57 ms and symbols
0.41 → 0.15 ms; startup is 1.3–1.6 ms either way. In headless Neovim 0.12.6
an edit's diagnostics follow in 51 ms (151 before, Neovim's default
debounce), with utf-8 positions negotiated. The VS Code .vsix is 6 files /
89 KB (208 files / 306 KB before), one bundled file loaded at activation
instead of 127.

## Git latency, parallelism, allocation

What AI agents mostly run is `check`, `lock` and `verify --run` on small
specs, and there most of the time was spent waiting on git: each git run
costs ~5 ms on macOS, and the claims read ran three, one after another.
Research and method: `docs/research/05-optimization/parallel-latency.md`.
Before is the code without these changes. Each run's stdout, stderr, exit code and written
files are byte-identical to before in all 77 cases (every workload; stderr
merged into stdout too, for the interleaving), and identical across 20
runs of each.

Median ms (10 runs, before and after alternating), allocation calls (one
run, counting allocator), peak RSS MB. small = 2 files, 213 results;
spec/ = 12 files, 937; large = 20 files, 14 132.

| | command | ms | allocations | RSS |
|---|---|---:|---:|---:|
| small | `check` | 16.2 → 6.7 | 73 895 → 58 467 | 7.1 → 7.1 |
| small | `lock` (relock, one edit) | 25.0 → 12.1 | 41 876 → 33 385 | 7.1 → 7.1 |
| small | `verify` | 15.5 → 6.8 | 49 007 → 35 047 | 7.1 → 7.1 |
| small | `verify --run` | 19.4 → 10.3 | 49 237 → 35 338 | 7.1 → 7.1 |
| small | `verify --against HEAD` | 47.2 → 15.0 | 53 479 → 39 546 | 7.8 → 7.8 |
| small | `segments` / `brief` | 12.7 / 11.3 → 6.4 / 6.5 | | 7.1 |
| small | `merge-lock --check HEAD HEAD` | 27.0 → 12.5 | 45 047 → 36 532 | 7.8 → 7.8 |
| spec/ | `check` | 34.1 → 14.9 | 380 515 → 351 272 | 14.0 → 17.0 |
| spec/ | `lock` (relock, one edit) | 44.4 → 29.9 | 176 288 → 141 438 | 13.1 → 13.2 |
| spec/ | `verify` | 25.6 → 13.6 | 191 085 → 154 696 | 14.0 → 13.4 |
| spec/ | `verify --against HEAD` | 59.8 → 23.9 | 203 957 → 167 595 | 15.2 → 15.0 |
| spec/ | `fmt --check` | 6.2 → 5.1 | | 4.7 → 6.5 |
| large | `check` | 179 → 103 | 5.62M → 4.45M | 107 → 118 |
| large | `lock` (relock, one edit) | 161 → 131 | 3.48M → 2.49M | 102 → 101 |
| large | `verify` | 128 → 101 | 3.56M → 2.55M | 109 → 103 |
| large | `verify --against HEAD` | 187 → 133 | 3.84M → 2.83M | 116 → 111 |
| large | `fmt --check` | 15.7 → 9.2 | | 4.8 → 10.7 |
| | `--version`, `help` | 2.7 → 2.7 | 10 → 10 | 2.1 |

Compiling (`stoic FILES`) is unchanged in time (small 3.9, spec/ 10.8,
large 59 → 56 ms), with 3–14% fewer allocations.

What changed:

1. **Git runs that don't depend on each other start together.** A claims
   read asks whether this is a work tree, the local tip and origin's tip,
   then reads seq and the tree, then every claim; `--against` checks the
   ref and shows the file. Each run is started before any is waited for,
   with the same arguments, and none of them writes.
2. **Read-only commands begin their git reads before compiling**, on a
   thread joined when dropped (`par::Pending`): check, verify (after the
   test run, with `--run`), segments, brief, merge-lock `--check`, which
   also reads both sides at once. `lock` doesn't: its second claims read
   gates the relock after compiling.
3. **check runs its compile, format and drift jobs at once** on specs of
   16 KiB or more. `fmt --check` formats on up to 4 threads: past four,
   the allocator's per-thread memory grows faster than the time falls.
4. **git and sh are found on PATH once per run.** Spawned by name, every
   git run probed each PATH folder before git's (13 failed execs here,
   0.35 ms per run).
5. **Allocations:**
   - Definitions are serialized through a borrowed view
     (`sema::Trimmed`), not trimmed deep copies.
   - A target's spec is written once per file, not once per test.
   - Test IDs are built in one string.
   - Identical checked values aren't parsed.
   - verify no longer clones each locked test twice.
   - `own_part` doesn't search a whole spec.
   - Smaller copies are gone.

Tried and dropped: compiling the files of `stoic FILES` in parallel by
groups that reach each other. spec/ is 8/12 one group and large is one
chain, so the pre-pass cost more than it saved (12.3 vs 11.9 ms). Left:
the process floor (2.7 ms here, 0.1 ms above a hello-world binary), one
git round trip per read-only command (~5 ms), and two for `lock`.
