//! Editor latency of `stoic lsp`: what a keystroke and each request cost,
//! on Stoic's own spec files and on a generated ~430 KB one.
//!
//! ```sh
//! cargo build --release
//! cargo run --release --example lsp_bench -- [--runs N] [--stoic PATH]
//! ```
//!
//! For each file it starts the server (spawn → `initialize` reply), opens
//! the file (didOpen → diagnostics), types `--runs` keystrokes one at a time
//! (full-document sync, then range edits when the server offers
//! incremental sync), types a burst of 20 keystrokes without waiting (the
//! time until the last one's diagnostics arrive, and how many diagnostics
//! were published on the way), then times hover, completion
//! and documentSymbol. RSS is the server's after all of that, from `ps`.
//! Prints a Markdown table of medians (p95 for keystrokes).

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

struct Lsp {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
    caps: Value,
    next_id: u64,
}

impl Lsp {
    fn spawn(stoic: &Path, root: &Path) -> (Lsp, Duration) {
        let start = Instant::now();
        let mut child = Command::new(stoic)
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn stoic lsp");
        let mut l = Lsp {
            stdin: child.stdin.take().unwrap(),
            stdout: BufReader::new(child.stdout.take().unwrap()),
            child,
            caps: Value::Null,
            next_id: 1,
        };
        let r = l.request(
            "initialize",
            json!({ "rootUri": stoic::lsp::path_to_uri(root), "capabilities": {
                "general": { "positionEncodings": ["utf-16"] } } }),
        );
        let took = start.elapsed();
        l.caps = r["result"]["capabilities"].clone();
        l.send(json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
        (l, took)
    }

    fn incremental(&self) -> bool {
        self.caps["textDocumentSync"]["change"] == 2
    }

    fn send(&mut self, v: Value) {
        stoic::lsp::write_message(&mut self.stdin, &v).unwrap();
    }

    fn recv(&mut self) -> Value {
        stoic::lsp::read_message(&mut self.stdout)
            .unwrap()
            .expect("a message")
    }

    /// Send a request and wait for its reply, skipping notifications.
    fn request(&mut self, method: &str, params: Value) -> Value {
        let (reply, _) = self.request_counting(method, params);
        reply
    }

    /// The reply, and how many diagnostics were published before it.
    fn request_counting(&mut self, method: &str, params: Value) -> (Value, usize) {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let mut published = 0;
        loop {
            let m = self.recv();
            if m["id"] == id {
                return (m, published);
            }
            if m["method"] == "textDocument/publishDiagnostics" {
                published += 1;
            }
        }
    }

    /// Wait for the next publishDiagnostics; its count.
    fn published(&mut self) -> usize {
        loop {
            let m = self.recv();
            if m["method"] == "textDocument/publishDiagnostics" {
                return m["params"]["diagnostics"].as_array().map_or(0, Vec::len);
            }
        }
    }

    fn rss_mb(&self) -> f64 {
        let out = Command::new("ps")
            .args(["-o", "rss=", "-p", &self.child.id().to_string()])
            .output()
            .unwrap();
        let kb: f64 = String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .unwrap_or(0.0);
        kb / 1024.0
    }

    fn close(mut self) {
        self.request("shutdown", Value::Null);
        self.send(json!({ "jsonrpc": "2.0", "method": "exit" }));
        let _ = self.child.wait();
    }
}

/// One element and its test, with no warnings (each rule and example has
/// what verify needs), as in a finished spec.
fn flat_element(i: usize) -> String {
    format!(
        "<form:f{i}=table{i} #name{i}(>=3, <=20, !\" \", +\"ada\", -\"a b\", -\"ad\", \
         -\"adaadaadaadaadaadaada\", +=>=\"ok\", -=>=\"bad\") \
         #email\"work only\"(\"email\", sort, +\"a@b.co\", +=>=\"ok\") #more([edit, remove\"needs approval\"]) \
         @submit=\"save {i}\" @~hover>\n  <row* @click=\"open {i}\" />\n</form>\n\
         <test:t{i}=f{i} #name{i}=\"ada\" @submit =>saved=\"saved {i}\" />\n"
    )
}

/// Line and UTF-16 column of byte `offset`.
fn position(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (line, text[start..offset].encode_utf16().count())
}

/// Where to type: just inside the first handler string past the middle.
fn typing_point(text: &str) -> usize {
    let mid = text.len() / 2;
    let mid = (mid..text.len())
        .find(|&i| text.is_char_boundary(i))
        .unwrap();
    let rest = &text[mid..];
    let at = rest.find("=\"").expect("a quoted value past the middle");
    mid + at + 2
}

/// Where to hover and complete: the start of a line holding an element
/// past the middle (`<` + 2), and right after an `@` on it.
fn element_line(text: &str) -> (usize, usize) {
    let mid = text.len() / 2;
    let mid = (mid..text.len())
        .find(|&i| text.is_char_boundary(i))
        .unwrap();
    let line_start = mid + text[mid..].find("\n<").unwrap() + 1;
    let at = line_start + text[line_start..].find(" @").map_or(1, |i| i + 2);
    (line_start + 2, at)
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn p95(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[(v.len() * 95 / 100).min(v.len() - 1)]
}

fn ms(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    if ms < 1.0 {
        format!("{ms:.2}")
    } else {
        format!("{ms:.1}")
    }
}

struct Row {
    file: String,
    cells: Vec<(String, String)>,
}

fn bench(stoic: &Path, root: &Path, path: &Path, runs: usize) -> Row {
    let text = std::fs::read_to_string(path).unwrap();
    let uri = stoic::lsp::path_to_uri(path);
    let doc = json!({ "uri": uri });
    let mut cells = Vec::new();

    let mut starts = Vec::new();
    for _ in 0..runs.min(5) {
        let (lsp, took) = Lsp::spawn(stoic, root);
        starts.push(took);
        lsp.close();
    }
    cells.push(("start".into(), ms(median(starts))));

    let (mut lsp, _) = Lsp::spawn(stoic, root);
    let start = Instant::now();
    lsp.send(json!({ "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": "stoic", "version": 1, "text": text } } }));
    lsp.published();
    cells.push(("didOpen".into(), ms(start.elapsed())));

    // One keystroke at a time, full sync.
    let at = typing_point(&text);
    let mut current = text.clone();
    let mut version = 1;
    let mut typed = Vec::new();
    for k in 0..runs {
        current.insert(at + k, 'x');
        version += 1;
        let start = Instant::now();
        lsp.send(
            json!({ "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": { "textDocument": { "uri": uri, "version": version },
                "contentChanges": [{ "text": current }] } }),
        );
        lsp.published();
        typed.push(start.elapsed());
    }
    cells.push((
        "key (full)".into(),
        format!("{} / {}", ms(median(typed.clone())), ms(p95(typed))),
    ));

    // The same, as range edits.
    let inc = lsp.incremental();
    if inc {
        let mut typed = Vec::new();
        for k in 0..runs {
            let off = at + runs + k;
            current.insert(off, 'y');
            let (line, character) = position(&current, off);
            version += 1;
            let start = Instant::now();
            lsp.send(
                json!({ "jsonrpc": "2.0", "method": "textDocument/didChange",
                "params": { "textDocument": { "uri": uri, "version": version },
                    "contentChanges": [{ "range": {
                        "start": { "line": line, "character": character },
                        "end": { "line": line, "character": character } }, "text": "y" }] } }),
            );
            lsp.published();
            typed.push(start.elapsed());
        }
        cells.push((
            "key (incr)".into(),
            format!("{} / {}", ms(median(typed.clone())), ms(p95(typed))),
        ));
    } else {
        cells.push(("key (incr)".into(), "–".into()));
    }

    // A burst: 20 keystrokes sent without waiting.
    let start = Instant::now();
    for _ in 0..20 {
        let off = at;
        current.insert(off, 'z');
        version += 1;
        let change = if inc {
            let (line, character) = position(&current, off);
            json!({ "range": { "start": { "line": line, "character": character },
                "end": { "line": line, "character": character } }, "text": "z" })
        } else {
            json!({ "text": current })
        };
        lsp.send(
            json!({ "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": { "textDocument": { "uri": uri, "version": version },
                "contentChanges": [change] } }),
        );
    }
    // Until the diagnostics of the last version arrive (a server that
    // doesn't say which version it checked publishes once per change).
    let mut published = 0;
    loop {
        let m = lsp.recv();
        if m["method"] != "textDocument/publishDiagnostics" {
            continue;
        }
        published += 1;
        let v = &m["params"]["version"];
        if v == version || (v.is_null() && published == 20) {
            break;
        }
    }
    cells.push((
        "burst of 20".into(),
        format!("{} ({published} pub)", ms(start.elapsed())),
    ));

    let (hl, hc) = position(&current, element_line(&current).0);
    let (cl, cc) = position(&current, element_line(&current).1);
    for (name, method, line, character) in [
        ("hover", "textDocument/hover", hl, hc),
        ("completion", "textDocument/completion", cl, cc),
        ("symbols", "textDocument/documentSymbol", 0, 0),
    ] {
        let mut took = Vec::new();
        for _ in 0..runs {
            let start = Instant::now();
            let r = lsp.request(
                method,
                json!({ "textDocument": doc, "position": { "line": line, "character": character } }),
            );
            took.push(start.elapsed());
            assert!(r.get("result").is_some(), "{method}: {r}");
            assert!(!r["result"].is_null(), "{method} found nothing: {r}");
        }
        cells.push((name.into(), ms(median(took))));
    }
    cells.push(("RSS MB".into(), format!("{:.0}", lsp.rss_mb())));
    lsp.close();
    Row {
        file: format!(
            "{} ({} KB)",
            path.file_name().unwrap().to_string_lossy(),
            text.len() / 1024
        ),
        cells,
    }
}

fn main() {
    let mut runs = 20;
    let mut stoic = PathBuf::from("target/release/stoic");
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--runs" => runs = it.next().and_then(|n| n.parse().ok()).expect("--runs N"),
            "--stoic" => stoic = it.next().expect("--stoic PATH").into(),
            _ => panic!("unknown argument {a}"),
        }
    }
    let stoic = std::fs::canonicalize(&stoic).expect("build stoic first: cargo build --release");
    let root = std::fs::canonicalize(".").unwrap();
    let out = root.join("target/lsp-bench");
    std::fs::create_dir_all(&out).unwrap();
    let big = out.join("big.stoic");
    std::fs::write(&big, (0..1300).map(flat_element).collect::<String>()).unwrap();

    let files = [
        root.join("spec/values.stoic"),
        root.join("spec/lock.stoic"),
        big,
    ];
    let rows: Vec<Row> = files
        .iter()
        .map(|f| bench(&stoic, &root, f, runs))
        .collect();
    let heads: Vec<&str> = rows[0].cells.iter().map(|(h, _)| h.as_str()).collect();
    println!("| file | {} |", heads.join(" | "));
    println!("|---|{}", "---:|".repeat(heads.len()));
    for r in &rows {
        let cells: Vec<&str> = r.cells.iter().map(|(_, c)| c.as_str()).collect();
        println!("| {} | {} |", r.file, cells.join(" | "));
    }
    println!(
        "\nms, median of {runs} (start: of 5; key: median / p95). burst: 20 changes sent at once, \
         until the last version's diagnostics arrive, with the number of publishes."
    );
}
