# 05: Editor latency and footprint (LSP, tree-sitter, VS Code, Neovim)

What current practice (LSP 3.17/3.18, rust-analyzer, ruff/ty, gopls, tsserver,
tree-sitter 0.25, VS Code, Neovim 0.11/0.12) says about making an editor
integration fast and small, what of it applies to Stoic, and what was
changed, measured. Sources were read in November 2026; re-check them before
relying on them. **[V]** means read on the page or in
the source file linked; **[R]** means recalled and not checked here. "main"
means a project's current branch, which may be newer than a pinned release.

## 0. The short version

- The server's cost per keystroke is the compiler: parse and check of the
  whole file, ~14 ms for a 426 KB spec. That is linear and not the editor
  layer's to fix (incremental parsing would be). What the editor layer wasted
  was everything around it: a 426 KB message per keystroke, one full check per
  queued change even when 20 were waiting, a line index rebuilt per request,
  and big replies built as trees of maps (100+ MB transient for one
  documentSymbol reply).
- Changed: incremental text sync, utf-8 position encoding when offered (else
  UTF-16, which was already correct), a reader thread and a queue that folds
  consecutive changes into one check and drops cancelled requests,
  diagnostics carrying their version, symbols and diagnostics written straight
  to JSON text, an esbuild-bundled VS Code extension, and a 50 ms Neovim
  debounce. A burst of 20 keystrokes on the 426 KB spec goes from 298 ms and
  20 publishes to 20 ms and 1; documentSymbol 40 → 13 ms; server RSS after
  symbols 209 → 83 MB; the .vsix 208 files / 306 KB → 6 files / 89 KB.
- Not changed, on purpose: pull diagnostics, semantic tokens, debounce timers
  in the server, the tree-sitter grammar. Reasons in section 6.

## 1. LSP protocol features that cut work

- **Incremental sync** [V]. `TextDocumentSyncKind.Incremental` (2): the full
  text on open, then only edits. Changes in one didChange apply in order, each
  to the state the previous one left ("c1 is computed on the state S and c2 is
  computed on the state S'"); a change without a range is the whole text;
  `version` is the version after all of them; `rangeLength` is deprecated.
  Out-of-range positions are clamped: a character past the line's end is the
  line's end. https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/
- **Client behaviour under each sync kind** [V, main branch]. With *full*
  sync, vscode-languageclient buffers whole-document changes per URI and
  flushes them through a 250 ms delayer (or before a request); with
  *incremental* sync it sends each change at once.
  https://raw.githubusercontent.com/microsoft/vscode-languageserver-node/main/client/src/common/textSynchronization.ts
  Neovim computes the incremental diff on each edit, appends it to pending
  changes, and sends one didChange with several contentChanges after a
  trailing `debounce_text_changes` (default 150 ms; `allow_incremental_sync`
  defaults to true); requests flush pending changes first.
  https://raw.githubusercontent.com/neovim/neovim/release-0.11/runtime/lua/vim/lsp/_changetracking.lua,
  https://neovim.io/doc/user/lsp/
- **Position encodings** [V]. The client lists `general.positionEncodings`
  in order of preference, the server answers `capabilities.positionEncoding`;
  utf-16 is the default and mandatory. Neovim 0.11 offers
  `{'utf-8','utf-16','utf-32'}`
  (https://raw.githubusercontent.com/neovim/neovim/release-0.11/runtime/lua/vim/lsp/protocol.lua);
  Helix offers utf-8, utf-32, utf-16
  (https://raw.githubusercontent.com/helix-editor/helix/master/helix-lsp/src/client.rs);
  vscode-languageclient offers only utf-16 and rejects anything else
  (https://raw.githubusercontent.com/microsoft/vscode-languageserver-node/main/client/src/common/client.ts);
  Zed offers utf-16 only
  (https://raw.githubusercontent.com/zed-industries/zed/main/crates/lsp/src/lsp.rs).
  So a server must do both; utf-8 saves the conversion for byte-offset
  servers like Stoic's.
- **Cancellation** [V]. A cancelled request still gets a response;
  -32800 RequestCancelled is for a client cancel the server noticed; -32801
  ContentModified is for content changed "outside normal conditions", and the
  spec says not to send it merely because a change is waiting in the server's
  own queue. (3.17 spec, above.)
- **Pull diagnostics** [V]. `textDocument/diagnostic` with
  `previousResultId` and `unchanged` reports, `relatedDocuments`,
  `interFileDependencies`, `workspace/diagnostic` and
  `workspace/diagnostic/refresh`; the client "should pull actively for the
  document the users types in". (3.17 spec.) vscode-languageclient's pull
  options (`onChange`, `onSave`, `onFocus`, `onTabs`) default to off; it
  re-pulls every open document on refresh and pulls inter-file dependents in
  the background 500 ms apart
  (https://raw.githubusercontent.com/microsoft/vscode-languageserver-node/main/client/src/common/diagnostic.ts).
  Neovim 0.11 pulls on every didChange/didOpen for visible buffers, without
  `previousResultId` or related documents; 0.12 adds both and workspace
  diagnostics (https://raw.githubusercontent.com/neovim/neovim/release-0.11/runtime/lua/vim/lsp/diagnostic.lua,
  https://neovim.io/doc/user/news-0.12/).
- **Semantic tokens delta** [V]: `full/delta` with `previousResultId`
  returns edits to the previous token array. (3.17 spec.)
- **3.18** [V] (current, changelog 2026-06-04): inline completions, dynamic
  text document content, folding range refresh, formatting several ranges,
  snippet edits, markup in `Diagnostic.message`, command tooltips, relative
  patterns in document filters. Nothing in it changes sync, encodings or the
  diagnostics model.
  https://microsoft.github.io/language-server-protocol/specifications/lsp/3.18/specification/

## 2. How fast servers structure the work

- **rust-analyzer** [V]: after the first event, the main loop drains the same
  channel with `try_recv` ("coalesce many VFS events into a single loop
  turn"); push diagnostics run after changes are processed, with no timer;
  syntax diagnostics go first; latency-sensitive requests run on their own
  pool; refreshes are sent when quiescent. Cancellation is salsa's: a stale
  query unwinds and the request is retried or answered ContentModified.
  https://raw.githubusercontent.com/rust-lang/rust-analyzer/master/crates/rust-analyzer/src/main_loop.rs,
  https://raw.githubusercontent.com/rust-lang/rust-analyzer/master/crates/rust-analyzer/src/handlers/dispatch.rs,
  https://rust-analyzer.github.io/blog/2023/07/24/durable-incrementality.html
- **ruff server** [V] was pull-only and added a push fallback for clients
  without pull support (Neovim and Helix then): re-lint on open/change and
  publish. https://github.com/astral-sh/ruff/pull/11092. **ty** [V]
  defaults `diagnosticMode` to openFilesOnly.
  https://docs.astral.sh/ty/reference/editor-settings/
- **gopls** [V]: `diagnosticsDelay` (1 s) applies to deep diagnostics only;
  "simple diagnostics (parsing and type-checking) are always run
  immediately". https://go.dev/gopls/settings
- **tsserver in VS Code** [V]: edits batched into one `updateOpen`; `geterr`
  delayed `min(max(ceil(lineCount/20),300),800)` ms and rescheduled on new
  edits.
  https://raw.githubusercontent.com/microsoft/vscode/main/extensions/typescript-language-features/src/tsServer/bufferSyncSupport.ts
- **Zed as a client** [V]: `lsp_pull_diagnostics.debounce_ms: 50`, semantic
  tokens off by default.
  https://raw.githubusercontent.com/zed-industries/zed/main/assets/settings/default.json

What applies to a single-threaded, synchronous server like Stoic's: read
input on its own thread so the queue is visible, fold queued edits before
analysing, answer what's cancelled without running it, analyse when the queue
is empty, and don't add a timer of its own when the check is fast (gopls and
rust-analyzer don't for their cheap diagnostics; the clients already debounce).

## 3. Tree-sitter

- **ABI** [V]: `tree-sitter generate` defaults to ABI 15 (14 still a target);
  the 0.25 library supports 13–15
  (https://tree-sitter.github.io/tree-sitter/cli/generate.html,
  https://docs.rs/crate/tree-sitter/0.25.4/source/include/tree_sitter/api.h).
  Neovim 0.11 pins tree-sitter 0.25.6 and shows ABI 15 metadata, so ABI 15 is
  fine there (https://raw.githubusercontent.com/neovim/neovim/release-0.11/cmake.deps/deps.txt,
  https://neovim.io/doc/user/news-0.11/).
- **External scanners** [V]: `serialize` runs every time the scanner
  recognises a token, so state must stay small; it must fit the 1024-byte
  buffer (`TREE_SITTER_SERIALIZATION_BUFFER_SIZE`); an error-sentinel
  external detects error recovery.
  https://tree-sitter.github.io/tree-sitter/creating-parsers/4-external-scanners.html,
  https://raw.githubusercontent.com/tree-sitter/tree-sitter/master/lib/src/parser.h
- **Size** [V]: the `word` token gives keyword extraction and "a smaller,
  simpler lexing function"; complex `extras` not tied to a rule get inlined
  everywhere; `--report-states-for-rule` finds the rules that blow up the
  state count (a wiki example went 2243 → 1825 states).
  https://tree-sitter.github.io/tree-sitter/creating-parsers/3-writing-the-grammar.html,
  https://github.com/tree-sitter/tree-sitter/wiki/Tips-and-Tricks-for-a-grammar-author.
  Large Unicode classes enlarge the character-set tables [R].
- **Incremental parsing** [V]: `ts_tree_edit`, then parse with the old tree;
  the new tree shares structure.
  https://tree-sitter.github.io/tree-sitter/using-parsers/3-advanced-parsing.html
- **Queries in Neovim** [V]: highlighting has been async since 0.11 (3 ms
  slices); injections run over the whole buffer and are the slow part;
  `iter_captures` takes `match_limit` and `max_start_depth`.
  https://neovim.io/doc/user/news-0.11/, https://neovim.io/doc/user/treesitter/

Stoic's grammar already follows this: ABI 15, `word: identifier`, no
conflicts, 469 states, a 5-token external scanner whose tag stack is cut to
fit 1024 bytes, an error sentinel, no injections, no predicates in its 88-line
highlight query. Measured in section 5; nothing to gain that would justify
touching a grammar whose corpus mirrors the compiler's parser.

## 4. VS Code and Neovim setup

- **Activation** [V]: since VS Code 1.74 a contributed language activates
  its extension without an explicit `onLanguage` event; avoid `*`.
  https://code.visualstudio.com/api/references/activation-events. The
  extension activates on `onLanguage:stoic` only (kept explicit; harmless).
- **Bundling** [V]: "loading 100 small files is much slower than loading one
  large file"; esbuild with `platform: node`, `format: cjs`,
  `external: ['vscode']`, minified, and `node_modules` left out of the
  package. https://code.visualstudio.com/api/working-with-extensions/bundling-extension.
  vscode-languageclient 9.0.1 alone is 653 kB in 121 files unpacked
  (https://www.npmjs.com/package/vscode-languageclient) [V].
- **Neovim 0.11/0.12** [V]: `vim.lsp.config()`/`vim.lsp.enable()` and
  `lsp/<name>.lua`; `root_markers` is unused when `root_dir` is set;
  `flags.debounce_text_changes` (150 ms) and incremental sync by default; 0.11
  de-duplicates diagnostic requests. https://neovim.io/doc/user/news-0.11/,
  https://neovim.io/doc/user/lsp/

## 5. Measurements

Apple Silicon Mac, macOS 27.2, release build. The machine wasn't idle (load
average 4–10), so single numbers move by ±20%; runs were repeated, and only
differences larger than that spread count. "Before" is the code without these changes, built
from a clean export.

### Language server (`cargo run --release --example lsp_bench`)

Median ms of 20 (keystrokes: median / p95); burst = 20 changes written at
once, until the diagnostics for the last version arrive. big.stoic is 1 300
generated warning-free elements (426 KB).

| file | | start | didOpen | key (full sync) | key (range edit) | burst of 20 | hover | completion | symbols | RSS MB |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| values.stoic (8 KB) | before | 1.3 | 0.27 | 0.12 / 0.18 | – | 2.1 (20 pub) | 0.02 | 0.02 | 0.15 | 5 |
| | after | 1.6 | 0.44 | 0.12 / 0.18 | 0.10 / 0.15 | 0.18 (1 pub) | 0.02 | 0.02 | 0.06 | 5 |
| lock.stoic (50 KB) | before | 1.3 | 0.66 | 0.41 / 0.52 | – | 6.4 (20 pub) | 0.05 | 0.05 | 0.41 | 7 |
| | after | 1.4 | 0.64 | 0.38 / 0.52 | 0.28 / 0.31 | 0.57 (1 pub) | 0.02 | 0.04 | 0.15 | 6 |
| big.stoic (426 KB) | before | 1.5 | 17.3 | 14.8 / 18.2 | – | 298 (20 pub) | 0.29 | 0.35 | 39.6 | 195 |
| | after | 1.4 | 16.7 | 14.5 / 16.7 | 13.2 / 15.9 | 19.6 (1 pub) | 0.03–0.07 | 0.31 | 13.2 | 126 |

- **A keystroke** costs what the compiler costs (parse + check, ~14 ms at
  426 KB, linear). A range edit saves ~1.3 ms of transfer and JSON parsing on
  the server and sends ~250 bytes instead of 426 KB; in VS Code it also skips
  the client's 250 ms full-sync delay (section 1), which is the larger win
  for what a user sees.
- **documentSymbol** at 426 KB is 2.8 MB of JSON, ~18 k symbols. Built as
  `serde_json::Value` (each object a BTreeMap) it took 30 ms in the server
  and peaked over 100 MB; written as text it takes 2.8 ms (the rest of the
  13 ms is the bench client parsing 2.8 MB).
- **Server RSS** on big.stoic (separate run): 200 keystrokes 81 → 66 MB
  (full sync) / 71 MB (range edits); after five symbol requests 209 → 83 MB.
- **Startup** (spawn → initialize reply) 1.3–1.6 ms either way.
- **Correctness**: UTF-16 positions were already right with non-ASCII text
  (an emoji and an `é` before a diagnostic); utf-8 is new. Every reply to every
  `spec/` and `tests/fixtures/` file, the 426 KB spec and a 9 000-diagnostic
  spec is the same JSON as before (initialize aside), checked with a script
  that drives both binaries.

### Real client: Neovim 0.12.6, headless (`make -C editors test-nvim`)

Negotiates utf-8 when offered (utf-16 when only that is), sync kind 2,
diagnostic on the right byte columns after an emoji, hover finds `#b` after
it, and a range edit clears the error. Edit → updated diagnostics: 151 ms
before (Neovim's 150 ms debounce), 51 ms with `debounce_text_changes = 50`.
The server before these changes fails the encoding and sync checks only.

### Tree-sitter (tree-sitter-cli 0.25.3, Neovim 0.12.6)

- Grammar: ABI 15, 469 states (2 large), 84 symbols, 46 tokens, 5 externals,
  0 conflicts. `parser.c` 355 KB, of which the parse table is 182 KB of
  source, the two Unicode identifier character sets 30 KB, the lexer 14 KB.
  `scanner.c` 8 KB. Compiled `stoic.so` (`-O2`) 101 KB. `tree-sitter
  generate` reproduces the committed `parser.c` byte for byte.
- Parse (CLI): lock.stoic 50 KB at ~90 MB/s (0.55 ms); big.stoic 426 KB in
  18 ms (23 MB/s, token-dense).
- In Neovim: initial parse of big.stoic 14.9 ms; reparse after a keystroke
  1.0 ms; highlight captures for 60 visible lines 0.75 ms (whole file:
  49 ms, 147 k captures, linear in size).
- The CLI's `tree-sitter query` is not a usable measure: even one trivial
  pattern grows quadratically there (0.7 ms at 15 KB, 186 ms at 426 KB; the
  full highlight query 4.9 s), while the same query through the library in
  Neovim is linear. Measure query cost in an editor.

### VS Code extension

| | before | after |
|---|---:|---:|
| .vsix | 208 files, 306 KB (1.18 MB unpacked) | 6 files, 89 KB (385 KB unpacked) |
| loaded at activation | 127 JS files | 1 (dist/extension.js, 361 KB minified) |
| require time (warm cache, Node 26, stub `vscode`) | 18 ms | 13 ms |

VS Code wasn't installed on the test machine: activation in a real extension
host, and the 250 ms full-sync delay, weren't measured.

## 6. What was changed, and what wasn't

Done (spec first: `spec/lsp.stoic`):

1. Incremental sync with per-document line starts updated per edit
   (`src/lsp/text.rs`), each notification parsed once.
2. utf-8 positions when offered, else utf-16; ASCII text and utf-8 skip the
   per-character walk; the line index is kept per document instead of
   rebuilt per request (hover 0.29 → 0.03–0.07 ms at 426 KB).
3. A reader thread; consecutive didChanges to a document folded into one;
   a request whose `$/cancelRequest` is queued answered -32800 without
   running; diagnostics computed when the queue is empty, once per changed
   document, with `version`; `shutdown` publishes what's pending first; a
   request's analysis reused by the next publish.
4. documentSymbol and publishDiagnostics written as JSON text.
5. esbuild bundle for VS Code (`scripts/build.js`, `--no-dependencies`), with
   tests that the bundle needs nothing but `vscode` and Node, and a CI job.
6. Neovim: 50 ms debounce; a headless end-to-end test.

Not done:

- **Pull diagnostics.** Push with a coalescing queue already gives one check
  per burst. Pull would let VS Code skip hidden documents, but Stoic's
  cross-file reuse needs `interFileDependencies`, and then vscode-languageclient
  re-pulls every open document on each change, and Neovim 0.11 pulls on every
  change anyway: more checks, not fewer, for no latency gain.
- **A server-side debounce timer.** The check is ~14 ms at 426 KB; the
  clients already debounce (Neovim) or send per edit (VS Code with
  incremental sync), and the queue folds whatever piles up. A timer would add
  its whole length to every keystroke.
- **ContentModified for stale requests.** The spec advises against it for
  changes merely queued; requests are answered in order against the text
  they were sent for.
- **Semantic tokens.** Highlighting comes from TextMate (VS Code) and
  tree-sitter (Neovim); tokens from the server would be extra work per edit.
- **Grammar changes.** Section 5: parse and highlight are already fast and
  linear; the parse table is the bulk of `parser.c` and shrinking it would
  mean restructuring rules the corpus pins to the compiler's parser.
- **The compiler's per-keystroke cost.** Incremental parsing/checking in the
  compiler is the next step for big files (benches/REPORT.md) and is other
  work.
