//! Speed and memory of the `stoic` binary on synthetic specs, without any
//! benchmark crate. Run it with `scripts/bench.sh`, or by hand:
//!
//! ```sh
//! cargo build --release
//! cargo run --release --example bench -- [--runs N] [--stoic PATH] [--out DIR] [--only NAME]
//! ```
//!
//! It generates the specs into `--out` (default `target/bench`), runs every
//! case `--runs` times (default 5) and prints a Markdown table: min and
//! median wall time, and peak RSS from one extra run under `/usr/bin/time`
//! (`-l` on macOS, `-v` on Linux) when that's available. `--phases` also
//! times the compiler's phases in-process, with a counting allocator for
//! the peak heap of each. `--only` keeps the cases whose name contains it.
//!
//! The inputs:
//! - `flat-N`: one file with N elements, each with fields, rules, examples,
//!   actions, a repeated child and a test (4 tests per element);
//! - `chain`: 200 files in 20 reuse chains of depth 10 across files
//!   (`->c009.e9` → `->c008.e8` …), each file with a test;
//! - `nest-250`: elements nested 250 deep, each with a field;
//! - `results-50k`: a 50 000-line results file for `flat-10000`'s lock.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

// ---------------------------------------------------------------- allocator

/// Counts live heap bytes and their peak, for `--phases`.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let now = LIVE.fetch_add(l.size(), Ordering::Relaxed) + l.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, new) };
        if !q.is_null() {
            if new > l.size() {
                let now = LIVE.fetch_add(new - l.size(), Ordering::Relaxed) + new - l.size();
                PEAK.fetch_max(now, Ordering::Relaxed);
            } else {
                LIVE.fetch_sub(l.size() - new, Ordering::Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Run `f`; its time and the heap it needed beyond what was live before.
fn measured<T>(f: impl FnOnce() -> T) -> (T, Duration, usize) {
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let start = Instant::now();
    let out = f();
    let took = start.elapsed();
    (out, took, PEAK.load(Ordering::Relaxed) - base)
}

// ---------------------------------------------------------------- generators

/// One element of `flat-N`, with its test: 4 test IDs.
fn flat_element(i: usize) -> String {
    format!(
        "<form:f{i}=table{i} #name{i}(>=3, <=20, !\" \", +\"ada\", -\"a b\") \
         #email\"work only\"(\"email\", sort, +\"a@b.co\") #more([edit, remove\"needs approval\"]) \
         @submit=\"save {i}\" @~hover>\n  <row* @click=\"open {i}\" />\n</form>\n\
         <test:t{i}=f{i} #name{i}=\"ada\" @submit =>\"saved {i}\" />\n"
    )
}

fn flat(n: usize) -> String {
    (0..n).map(flat_element).collect()
}

/// `c000.stoic`…`c199.stoic`: each file's element reuses the previous
/// file's, restarting every 10 files.
fn chain_files() -> Vec<(String, String)> {
    (0..200)
        .map(|k| {
            let el = if k % 10 == 0 {
                format!("<form:e{k}=data #a{k}(>=1, +\"1\") @go=\"start\" />\n")
            } else {
                format!(
                    "<form:e{k}->c{:03}.e{} #a{k}(sort) @go\"step {k}\" />\n",
                    k - 1,
                    k - 1
                )
            };
            let test = format!("<test:ct{k}=e{k} @go =>\"ok {k}\" />\n");
            (format!("c{k:03}.stoic"), el + &test)
        })
        .collect()
}

fn nest(depth: usize) -> String {
    let mut s = String::new();
    for i in 0..depth {
        s.push_str(&format!("{}<box:b{i} #d{i}(sort, >=1)>\n", " ".repeat(i)));
    }
    for i in (0..depth).rev() {
        s.push_str(&format!("{}</box>\n", " ".repeat(i)));
    }
    s
}

// ---------------------------------------------------------------- running

struct Opts {
    stoic: PathBuf,
    out: PathBuf,
    runs: usize,
    only: Option<Vec<String>>,
    phases: bool,
}

impl Opts {
    /// Whether to run a group (see [`GROUPS`]).
    fn want(&self, group: &str) -> bool {
        match &self.only {
            Some(only) => only.iter().any(|g| g == group),
            None => group != "lsp-10000",
        }
    }
}

fn parse_args() -> Opts {
    let mut o = Opts {
        stoic: PathBuf::from("target/release/stoic"),
        out: PathBuf::from("target/bench"),
        runs: 5,
        only: None,
        phases: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--stoic" => o.stoic = it.next().expect("--stoic PATH").into(),
            "--out" => o.out = it.next().expect("--out DIR").into(),
            "--runs" => o.runs = it.next().expect("--runs N").parse().expect("a number"),
            "--only" => {
                let list = it.next().expect("--only GROUP,GROUP");
                let groups: Vec<String> = list.split(',').map(str::to_string).collect();
                for g in &groups {
                    assert!(
                        GROUPS.contains(&g.as_str()),
                        "unknown group {g}: {GROUPS:?}"
                    );
                }
                o.only = Some(groups);
            }
            "--phases" => o.phases = true,
            _ => panic!("unknown argument {a}; see the top of examples/bench.rs"),
        }
    }
    o.stoic = std::fs::canonicalize(&o.stoic).unwrap_or_else(|e| {
        panic!(
            "{}: {e} (run `cargo build --release` first)",
            o.stoic.display()
        )
    });
    o
}

/// One row of the table.
struct Row {
    case: String,
    min: Duration,
    median: Duration,
    rss: Option<u64>,
    note: String,
}

fn fmt_ms(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1e3;
    if ms >= 100.0 {
        format!("{ms:.0}")
    } else if ms >= 10.0 {
        format!("{ms:.1}")
    } else {
        format!("{ms:.2}")
    }
}

fn stats(mut v: Vec<Duration>) -> (Duration, Duration) {
    v.sort();
    (v[0], v[v.len() / 2])
}

/// Peak RSS in bytes of one run of `args` in `dir`, from `/usr/bin/time`.
fn peak_rss(stoic: &Path, dir: &Path, args: &[&str]) -> Option<u64> {
    let mac = cfg!(target_os = "macos");
    let out = Command::new("/usr/bin/time")
        .arg(if mac { "-l" } else { "-v" })
        .arg(stoic)
        .args(args)
        .current_dir(dir)
        .stdout(Stdio::null())
        .output()
        .ok()?;
    let err = String::from_utf8_lossy(&out.stderr);
    for line in err.lines() {
        let line = line.trim();
        if mac && line.ends_with("maximum resident set size") {
            return line.split_whitespace().next()?.parse().ok();
        }
        if let Some(kb) = line.strip_prefix("Maximum resident set size (kbytes): ") {
            return kb.trim().parse::<u64>().ok().map(|k| k * 1024);
        }
    }
    None
}

/// Time `stoic ARGS` in `dir`, `runs` times, after one warm-up run (which
/// counts as a run when it took over a second: caches don't matter then).
fn time_cli(o: &Opts, case: &str, dir: &Path, args: &[&str]) -> Row {
    let run = || {
        let start = Instant::now();
        let out = Command::new(&o.stoic)
            .args(args)
            .current_dir(dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        (start.elapsed(), out)
    };
    let (warm, first) = run();
    let note = format!(
        "exit {}, {} KB out",
        first.status.code().unwrap_or(-1),
        (first.stdout.len() + first.stderr.len()) / 1024
    );
    let mut times = Vec::new();
    if warm > Duration::from_secs(1) {
        times.push(warm);
    }
    while times.len() < o.runs {
        times.push(run().0);
    }
    let (min, median) = stats(times);
    let row = Row {
        case: case.to_string(),
        min,
        median,
        rss: peak_rss(&o.stoic, dir, args),
        note,
    };
    eprintln!("{} {} ms", row.case, fmt_ms(row.median));
    row
}

fn print_table(rows: &[Row]) {
    println!("| case | min ms | median ms | peak RSS MB | notes |");
    println!("| --- | ---: | ---: | ---: | --- |");
    for r in rows {
        println!(
            "| {} | {} | {} | {} | {} |",
            r.case,
            fmt_ms(r.min),
            fmt_ms(r.median),
            r.rss
                .map_or("–".into(), |b| format!("{:.1}", b as f64 / 1048576.0)),
            r.note
        );
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Lock `files` in `dir` (the lock is `stoic.lock` there) and write a
/// results file passing every locked test. Returns the number of tests.
fn lock_and_pass(o: &Opts, dir: &Path, files: &[&str]) -> usize {
    let out = Command::new(&o.stoic)
        .arg("lock")
        .args(files)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let lock: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("stoic.lock")).unwrap()).unwrap();
    let ids: Vec<&str> = lock["tests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    let results: String = ids.iter().map(|id| format!("pass {id}\n")).collect();
    write(&dir.join("results.txt"), &results);
    ids.len()
}

// ---------------------------------------------------------------- phases

/// Time each compiler phase in-process on `path`, the way `stoic lock`
/// and `stoic verify` see a file.
fn phases(path: &Path) -> Vec<(String, Duration, usize)> {
    use stoic::resolve::{FsLoader, Session};
    let src = std::fs::read_to_string(path).unwrap();
    let mut out = Vec::new();
    let (doc, t, m) = measured(|| stoic::parser::parse(&src).0);
    out.push(("parse".into(), t, m));
    let session = Session::new(&FsLoader);
    session.enter(Some(path));
    let (a, t, m) = measured(|| stoic::sema::analyze_with(&doc, Some(path), &session));
    out.push(("analyze".into(), t, m));
    let (_, t, m) =
        measured(|| stoic::checks::collect_with(&a.nodes, &a.elements, Some(path), &session));
    out.push(("collect tests (shared session)".into(), t, m));
    let (_, t, m) = measured(|| stoic::checks::collect(&doc, &a.elements, Some(path), &FsLoader));
    out.push(("collect tests (`collect`, as lock does)".into(), t, m));
    for f in [
        stoic::Format::Prose,
        stoic::Format::Spec,
        stoic::Format::Json,
    ] {
        let (_, t, m) = measured(|| stoic::render::render(&a.elements, &[], f));
        out.push((format!("render {f:?}"), t, m));
    }
    let (_, t, m) = measured(|| {
        let s = serde_json::to_string(&a.elements).unwrap();
        stoic::lock::sha256_hex(s.as_bytes())
    });
    out.push(("spec hash (serialize + sha256)".into(), t, m));
    let (_, t, m) = measured(|| stoic::lock::snapshot(path, &FsLoader).is_ok());
    out.push(("lock::snapshot (whole)".into(), t, m));
    let (_, t, m) = measured(|| {
        stoic::compile_in(&src, stoic::Format::Prose, Some(path), &FsLoader)
            .text
            .is_some()
    });
    out.push(("compile_in prose (whole)".into(), t, m));

    // What `stoic lock` and `stoic verify` add on top of compiling.
    let dir = path.parent().unwrap();
    let (lock, t, m) = measured(|| stoic::lock::build(&[path.to_path_buf()], dir, &FsLoader));
    out.push(("lock::build".into(), t, m));
    let Ok(lock) = lock else {
        return out;
    };
    let (_, t, m) = measured(|| stoic::lock::duplicate_ids(&lock.tests).len());
    out.push(("lock::duplicate_ids".into(), t, m));
    let results: String = lock
        .tests
        .iter()
        .map(|t| format!("pass {}\n", t.id))
        .collect();
    let (cases, t, m) = measured(|| stoic::lock::parse_results(&results).unwrap());
    out.push(("results::parse (every test once)".into(), t, m));
    let (_, t, m) = measured(|| stoic::lock::outcomes(&lock.tests, &cases).0.len());
    out.push(("lock::outcomes".into(), t, m));
    let (_, t, m) = measured(|| stoic::lock::verify(&lock, dir, &cases, &FsLoader).ok(false));
    out.push(("lock::verify (whole)".into(), t, m));
    out
}

fn print_phases(o: &Opts, name: &str, path: &Path) {
    // Best of `runs`, per phase.
    let mut best: Vec<(String, Duration, usize)> = phases(path);
    for _ in 1..o.runs {
        for (b, p) in best.iter_mut().zip(phases(path)) {
            b.1 = b.1.min(p.1);
        }
    }
    println!("\n#### Phases: {name}\n");
    println!("| phase | min ms | peak heap MB |");
    println!("| --- | ---: | ---: |");
    for (p, t, m) in best {
        println!("| {p} | {} | {:.2} |", fmt_ms(t), m as f64 / 1048576.0);
    }
}

// ---------------------------------------------------------------- LSP

struct Lsp {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
}

impl Lsp {
    fn spawn(stoic: &Path, root: &Path) -> Lsp {
        let mut child = Command::new(stoic)
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut l = Lsp {
            stdin: child.stdin.take().unwrap(),
            stdout: BufReader::new(child.stdout.take().unwrap()),
            child,
        };
        l.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "rootUri": stoic::lsp::path_to_uri(root), "capabilities": {} } }));
        assert_eq!(l.recv()["id"], 1);
        l
    }

    fn send(&mut self, v: Value) {
        stoic::lsp::write_message(&mut self.stdin, &v).unwrap();
    }

    fn recv(&mut self) -> Value {
        stoic::lsp::read_message(&mut self.stdout)
            .unwrap()
            .expect("a message")
    }

    /// Read until `n` publishDiagnostics arrived; the last one's count of
    /// errors (the generated specs have warnings: values verify can't
    /// compare, rules without a witness).
    fn publishes(&mut self, n: usize) -> usize {
        let mut last = 0;
        for _ in 0..n {
            let m = self.recv();
            assert_eq!(m["method"], "textDocument/publishDiagnostics");
            let diagnostics = m["params"]["diagnostics"].as_array().unwrap();
            last = diagnostics.iter().filter(|d| d["severity"] == 1).count();
        }
        last
    }

    fn open(&mut self, path: &Path, text: &str) {
        self.send(json!({ "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": stoic::lsp::path_to_uri(path),
                "languageId": "stoic", "version": 1, "text": text } } }));
    }

    fn change(&mut self, path: &Path, version: usize, text: &str) {
        self.send(json!({ "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": { "textDocument": { "uri": stoic::lsp::path_to_uri(path), "version": version },
                "contentChanges": [{ "text": text }] } }));
    }

    /// The server's resident set size now, in bytes, from `ps`.
    fn rss(&self) -> Option<u64> {
        let out = Command::new("ps")
            .args(["-o", "rss=", "-p", &self.child.id().to_string()])
            .output()
            .ok()?;
        let kb: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
        Some(kb * 1024)
    }

    fn close(mut self) {
        self.send(json!({ "jsonrpc": "2.0", "id": 9, "method": "shutdown" }));
        let _ = self.recv();
        self.send(json!({ "jsonrpc": "2.0", "method": "exit" }));
        let _ = self.child.wait();
    }
}

/// `typing` keystrokes: each appends one letter to a handler in the middle
/// of the file (full-document sync, as the server asks for).
fn keystrokes(text: &str, typing: usize) -> Vec<String> {
    let mid = text.len() / 2;
    let at = mid + text[mid..].find("@submit=\"save ").unwrap() + "@submit=\"save ".len();
    (1..=typing)
        .map(|k| format!("{}{}{}", &text[..at], "x".repeat(k), &text[at..]))
        .collect()
}

fn lsp_cases(o: &Opts, root: &Path, rows: &mut Vec<Row>) {
    for n in FLAT {
        if !o.want(&format!("lsp-{n}")) {
            continue;
        }
        let case = format!("lsp flat-{n}: didOpen → diagnostics");
        let path = root.join(format!("flat-{n}/flat.stoic"));
        let text = std::fs::read_to_string(&path).unwrap();
        // The largest file takes tens of seconds per message: sample less.
        let (runs, keys) = if n >= 10000 { (1, 2) } else { (o.runs, 20) };
        let mut open = Vec::new();
        let mut typed = Vec::new();
        let mut hovers = Vec::new();
        let mut rss = None;
        for _ in 0..runs {
            let mut lsp = Lsp::spawn(&o.stoic, root);
            let start = Instant::now();
            lsp.open(&path, &text);
            let n_diags = lsp.publishes(1);
            open.push(start.elapsed());
            assert_eq!(n_diags, 0, "the generated spec has errors");
            for (v, t) in keystrokes(&text, keys).iter().enumerate() {
                let start = Instant::now();
                lsp.change(&path, v + 2, t);
                lsp.publishes(1);
                typed.push(start.elapsed());
            }
            // Hover on the element in the middle of the file.
            let line = text[..text.len() / 2].lines().count() as u64;
            for id in 0..keys as u64 {
                let start = Instant::now();
                lsp.send(
                    json!({ "jsonrpc": "2.0", "id": 100 + id, "method": "textDocument/hover",
                    "params": { "textDocument": { "uri": stoic::lsp::path_to_uri(&path) },
                                "position": { "line": line, "character": 3 } } }),
                );
                let reply = lsp.recv();
                assert_eq!(reply["id"], 100 + id, "{reply}");
                hovers.push(start.elapsed());
            }
            rss = rss.max(lsp.rss());
            lsp.close();
        }
        let (min, median) = stats(open);
        rows.push(Row {
            case,
            min,
            median,
            rss,
            note: format!(
                "{} KB file; RSS is the server's after typing ({runs} sessions, {keys} keystrokes each)",
                text.len() / 1024
            ),
        });
        let (min, median) = stats(typed.clone());
        let p95 = {
            let mut t = typed;
            t.sort();
            t[t.len() * 95 / 100]
        };
        rows.push(Row {
            case: format!("lsp flat-{n}: didChange (keystroke) → diagnostics"),
            min,
            median,
            rss: None,
            note: format!("p95 {} ms", fmt_ms(p95)),
        });
        let (min, median) = stats(hovers);
        rows.push(Row {
            case: format!("lsp flat-{n}: hover → reply"),
            min,
            median,
            rss: None,
            note: String::new(),
        });
        eprintln!("lsp flat-{n} done");
    }

    // Does the server's memory grow with every keystroke?
    if o.want("lsp-memory") {
        let path = root.join("flat-1000/flat.stoic");
        let text = std::fs::read_to_string(&path).unwrap();
        let mut lsp = Lsp::spawn(&o.stoic, root);
        lsp.open(&path, &text);
        lsp.publishes(1);
        let mut samples = vec![format!(
            "open {:.0}",
            lsp.rss().unwrap_or(0) as f64 / 1048576.0
        )];
        let start = Instant::now();
        for (v, t) in keystrokes(&text, 200).iter().enumerate() {
            lsp.change(&path, v + 2, t);
            lsp.publishes(1);
            if [9, 49, 99, 199].contains(&v) {
                let mb = lsp.rss().unwrap_or(0) as f64 / 1048576.0;
                samples.push(format!("{} keys {mb:.0}", v + 1));
            }
        }
        let took = start.elapsed() / 200;
        rows.push(Row {
            case: "lsp flat-1000: server RSS while typing 200 keystrokes".into(),
            min: took,
            median: took,
            rss: lsp.rss(),
            note: format!("RSS MB after: {}", samples.join(", ")),
        });
        lsp.close();
    }

    // Edit the root of a reuse chain with the whole chain open: every file
    // down the chain is republished.
    let case = "lsp chain: edit c000 with c000…c009 open → 10 publishes".to_string();
    if o.want("lsp-chain") {
        let dir = root.join("chain");
        let mut lsp = Lsp::spawn(&o.stoic, &dir);
        let files: Vec<PathBuf> = (0..10)
            .map(|k| dir.join(format!("c{k:03}.stoic")))
            .collect();
        for f in &files {
            lsp.open(f, &std::fs::read_to_string(f).unwrap());
            lsp.publishes(1);
        }
        let base = std::fs::read_to_string(&files[0]).unwrap();
        let mut times = Vec::new();
        for v in 0..o.runs.max(1) * 4 {
            let text = base.replace("start", &format!("start{v}"));
            let start = Instant::now();
            lsp.change(&files[0], v + 2, &text);
            lsp.publishes(10);
            times.push(start.elapsed());
        }
        lsp.close();
        let (min, median) = stats(times);
        rows.push(Row {
            case,
            min,
            median,
            rss: None,
            note: String::new(),
        });
    }
}

// ---------------------------------------------------------------- main

/// The `flat-N` sizes.
const FLAT: [usize; 4] = [100, 1000, 3000, 10000];

/// Case groups; `--only` takes a comma-separated list of them. Without it,
/// all run except `lsp-10000` (one didOpen takes tens of seconds).
const GROUPS: &[&str] = &[
    "flat-100",
    "flat-1000",
    "flat-3000",
    "flat-10000",
    "chain",
    "nest",
    "results",
    "lsp-100",
    "lsp-1000",
    "lsp-3000",
    "lsp-10000",
    "lsp-chain",
    "lsp-memory",
];

fn main() {
    let o = parse_args();
    std::fs::create_dir_all(&o.out).unwrap();
    let root = std::fs::canonicalize(&o.out).unwrap();
    eprintln!("generating into {}", root.display());
    for n in FLAT {
        write(&root.join(format!("flat-{n}/flat.stoic")), &flat(n));
    }
    let chain = root.join("chain");
    let _ = std::fs::remove_dir_all(&chain);
    for (name, text) in chain_files() {
        write(&chain.join(name), &text);
    }
    write(&root.join("nest-250/nest.stoic"), &nest(250));

    let mut rows = Vec::new();
    let mut add = |r: Row| rows.push(r);

    for n in FLAT {
        if !o.want(&format!("flat-{n}")) {
            continue;
        }
        let dir = root.join(format!("flat-{n}"));
        let tests = lock_and_pass(&o, &dir, &["flat.stoic"]);
        let c = |what: &str| format!("flat-{n} ({tests} tests): {what}");
        add(time_cli(&o, &c("prose"), &dir, &["flat.stoic"]));
        add(time_cli(
            &o,
            &c("-f json"),
            &dir,
            &["flat.stoic", "-f", "json"],
        ));
        add(time_cli(&o, &c("tests"), &dir, &["tests", "flat.stoic"]));
        add(time_cli(
            &o,
            &c("lock"),
            &dir,
            &["lock", "flat.stoic", "--lock", "bench.lock"],
        ));
        add(time_cli(&o, &c("verify"), &dir, &["verify", "results.txt"]));
    }

    if o.want("chain") {
        let tests = lock_and_pass(&o, &chain, &["."]);
        let c = |what: &str| format!("chain (200 files, depth 10, {tests} tests): {what}");
        add(time_cli(
            &o,
            &c("prose of c009 (end of a chain)"),
            &chain,
            &["c009.stoic"],
        ));
        add(time_cli(
            &o,
            &c("prose of c000 (no reuse)"),
            &chain,
            &["c000.stoic"],
        ));
        add(time_cli(&o, &c("tests ."), &chain, &["tests", "."]));
        add(time_cli(
            &o,
            &c("lock ."),
            &chain,
            &["lock", ".", "--lock", "bench.lock"],
        ));
        add(time_cli(
            &o,
            &c("verify"),
            &chain,
            &["verify", "results.txt"],
        ));
    }

    if o.want("nest") {
        let dir = root.join("nest-250");
        let tests = lock_and_pass(&o, &dir, &["nest.stoic"]);
        let c = |what: &str| format!("nest-250 ({tests} tests): {what}");
        add(time_cli(&o, &c("prose"), &dir, &["nest.stoic"]));
        add(time_cli(
            &o,
            &c("-f json"),
            &dir,
            &["nest.stoic", "-f", "json"],
        ));
        add(time_cli(&o, &c("tests"), &dir, &["tests", "nest.stoic"]));
        add(time_cli(
            &o,
            &c("lock"),
            &dir,
            &["lock", "nest.stoic", "--lock", "bench.lock"],
        ));
    }

    if o.want("results") {
        // 50 000 result lines: every test of flat-10000 once, then the first
        // ones again (a test that ran twice).
        let big = root.join("flat-10000");
        let n = lock_and_pass(&o, &big, &["flat.stoic"]);
        let once = std::fs::read_to_string(big.join("results.txt")).unwrap();
        let mut lines: Vec<&str> = once.lines().collect();
        let extra: Vec<&str> = lines.iter().take(50_000 - n).copied().collect();
        lines.extend(extra);
        let text = lines.join("\n") + "\n";
        write(&big.join("results-50k.txt"), &text);
        add(time_cli(
            &o,
            &format!("results-50k: verify against flat-10000's lock ({n} tests)"),
            &big,
            &["verify", "results-50k.txt"],
        ));
        // The same lines against a one-test lock: reading the results alone.
        let small = root.join("results-only");
        write(
            &small.join("one.stoic"),
            "<a:x @go />\n<test:t=x @go =>\"ok\" />\n",
        );
        lock_and_pass(&o, &small, &["one.stoic"]);
        write(&small.join("results-50k.txt"), &(text + "pass t\n"));
        add(time_cli(
            &o,
            "results-50k: verify against a 1-test lock (reading the results)",
            &small,
            &["verify", "results-50k.txt"],
        ));
    }

    lsp_cases(&o, &root, &mut rows);
    print_table(&rows);

    if o.phases {
        for n in FLAT.into_iter().filter(|&n| o.want(&format!("flat-{n}"))) {
            print_phases(
                &o,
                &format!("flat-{n}"),
                &root.join(format!("flat-{n}/flat.stoic")),
            );
        }
        if o.want("chain") {
            print_phases(&o, "chain c009", &chain.join("c009.stoic"));
        }
        if o.want("nest") {
            print_phases(&o, "nest-250", &root.join("nest-250/nest.stoic"));
        }
    }
    std::io::stdout().flush().unwrap();
}
