//! The tests `spec/lsp.stoic` defines: the language server's text sync,
//! position encodings and queue, driven over real pipes with a framing of
//! the tests' own (not the server's).

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::support::{Project, R, bin, command, observe};

/// How long any one expected message may take.
const PATIENCE: Duration = Duration::from_secs(30);

/// A running `stoic lsp`, killed when dropped.
struct Lsp {
    child: Child,
    stdin: Option<ChildStdin>,
    inbox: mpsc::Receiver<Value>,
    /// Everything received so far, in order.
    seen: Vec<Value>,
}

impl Drop for Lsp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn frame(v: &Value) -> Vec<u8> {
    let body = v.to_string();
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend(body.as_bytes());
    out
}

/// Read `Content-Length` frames until end of input.
fn read_frames(out: impl Read, tx: mpsc::Sender<Value>) {
    let mut r = BufReader::new(out);
    loop {
        let mut len = None;
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(n) = line.strip_prefix("Content-Length:") {
                len = n.trim().parse::<usize>().ok();
            }
        }
        let Some(n) = len else { return };
        let mut body = vec![0; n];
        if r.read_exact(&mut body).is_err() {
            return;
        }
        let Ok(v) = serde_json::from_slice(&body) else {
            return;
        };
        if tx.send(v).is_err() {
            return;
        }
    }
}

impl Lsp {
    /// Start the server in `p`, initialize it with `capabilities`; the
    /// server and its initialize reply.
    fn start(p: &Project, capabilities: Value) -> Result<(Lsp, Value), String> {
        let mut child = command(bin())
            .current_dir(&p.dir)
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawning stoic lsp: {e}"))?;
        let out = child.stdout.take().expect("stdout");
        let (tx, inbox) = mpsc::channel();
        std::thread::spawn(move || read_frames(out, tx));
        let mut lsp = Lsp {
            stdin: child.stdin.take(),
            child,
            inbox,
            seen: Vec::new(),
        };
        lsp.send(&[request(
            1,
            "initialize",
            json!({ "rootUri": uri(p), "capabilities": capabilities }),
        )])?;
        let init = lsp.wait("the initialize reply", |m| m["id"] == 1)?;
        lsp.send(&[json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} })])?;
        Ok((lsp, init))
    }

    /// Write `msgs` in one write.
    fn send(&mut self, msgs: &[Value]) -> R {
        let bytes: Vec<u8> = msgs.iter().flat_map(frame).collect();
        let stdin = self.stdin.as_mut().ok_or("stdin is closed")?;
        stdin
            .write_all(&bytes)
            .and_then(|()| stdin.flush())
            .map_err(|e| format!("writing to the server: {e}"))
    }

    /// The next message `want` accepts (the ones before it are kept).
    fn wait(&mut self, what: &str, want: impl Fn(&Value) -> bool) -> Result<Value, String> {
        loop {
            let m = self
                .inbox
                .recv_timeout(PATIENCE)
                .map_err(|_| format!("no {what} from the server"))?;
            self.seen.push(m.clone());
            if want(&m) {
                return Ok(m);
            }
        }
    }

    /// The diagnostics published for `version`.
    fn published(&mut self, version: u64) -> Result<Value, String> {
        self.wait(&format!("diagnostics for version {version}"), |m| {
            m["method"] == "textDocument/publishDiagnostics" && m["params"]["version"] == version
        })
    }

    /// `shutdown` and `exit`, then everything received, once the server has
    /// exited 0.
    fn finish(mut self) -> Result<Vec<Value>, String> {
        self.send(&[
            request(999, "shutdown", Value::Null),
            json!({ "jsonrpc": "2.0", "method": "exit" }),
        ])?;
        drop(self.stdin.take());
        while let Ok(m) = self.inbox.recv_timeout(PATIENCE) {
            self.seen.push(m);
        }
        let status = self
            .child
            .wait()
            .map_err(|e| format!("waiting for the server: {e}"))?;
        if !status.success() {
            return Err(format!("the server exited with {status}"));
        }
        Ok(std::mem::take(&mut self.seen))
    }
}

/// a.stoic's file: URI in `p`.
fn uri(p: &Project) -> String {
    let mut out = String::from("file://");
    for b in p.path("a.stoic").to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

/// "opening T".
fn opening(p: &Project, text: &str) -> Value {
    json!({ "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri(p), "languageId": "stoic", "version": 1, "text": text } } })
}

fn did_change(p: &Project, version: u64, changes: Vec<Value>) -> Value {
    json!({ "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": { "textDocument": { "uri": uri(p), "version": version }, "contentChanges": changes } })
}

/// "an edit (L1:C1-L2:C2) X".
fn edit(l1: u64, c1: u64, l2: u64, c2: u64, text: &str) -> Value {
    json!({ "range": { "start": { "line": l1, "character": c1 }, "end": { "line": l2, "character": c2 } },
        "text": text })
}

fn symbols_request(p: &Project, id: u64) -> Value {
    request(
        id,
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": uri(p) } }),
    )
}

/// "the symbols" of a documentSymbol reply, as a Stoic array.
fn symbols(reply: &Value) -> Result<String, String> {
    let list = reply["result"]
        .as_array()
        .ok_or_else(|| format!("documentSymbol didn't return symbols: {reply}"))?;
    Ok(strings(
        list.iter().map(|s| s["name"].as_str().unwrap_or("")),
    ))
}

/// `items` as a Stoic array of strings.
fn strings<'a>(items: impl Iterator<Item = &'a str>) -> String {
    let quoted: Vec<String> = items
        .map(|s| format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")))
        .collect();
    format!("[{}]", quoted.join(", "))
}

/// A diagnostics notification's messages, as a Stoic array.
fn messages(note: &Value) -> String {
    let list = note["params"]["diagnostics"].as_array();
    strings(
        list.into_iter()
            .flatten()
            .map(|d| d["message"].as_str().unwrap_or("")),
    )
}

/// An LSP range as a Stoic object.
fn range_value(r: &Value) -> String {
    format!(
        "{{ start: {{ line: {}, character: {} }}, end: {{ line: {}, character: {} }} }}",
        r["start"]["line"], r["start"]["character"], r["end"]["line"], r["end"]["character"]
    )
}

/// No message in `seen` is an error reply.
fn no_errors(seen: &[Value]) -> R {
    match seen.iter().find(|m| m.get("error").is_some()) {
        Some(e) => Err(format!("the server sent an error: {e}")),
        None => Ok(()),
    }
}

/// "U".
const U: &str = "<m:f #a\"😀 é\" #b->c />\n";

/// "the big spec".
fn big_spec() -> String {
    (0..1000)
        .map(|i| {
            format!(
                "<form:f{i} #name{i}(>=3, +\"ada\", -\"ad\", +=>=\"ok\", -=>=\"bad\") @submit=\"save {i}\" />\n"
            )
        })
        .collect()
}

/// U's unknown-field diagnostic's range, and the diagnostics after the edit
/// (L:C-L:C+1) `a`, in the encoding `offer` agrees to; and that encoding.
fn convert(offer: Option<&[&str]>, at: u64) -> Result<(String, String, String), String> {
    let p = Project::new();
    let caps = match offer {
        Some(list) => json!({ "general": { "positionEncodings": list } }),
        None => json!({}),
    };
    let (mut lsp, init) = Lsp::start(&p, caps)?;
    let encoding = init["result"]["capabilities"]["positionEncoding"]
        .as_str()
        .ok_or_else(|| format!("no positionEncoding in {init}"))?
        .to_string();
    lsp.send(&[opening(&p, U)])?;
    let first = lsp.published(1)?;
    let diags = first["params"]["diagnostics"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let unknown = diags
        .iter()
        .find(|d| {
            d["message"]
                .as_str()
                .is_some_and(|m| m.starts_with("unknown field `c`"))
        })
        .ok_or_else(|| format!("no unknown-field diagnostic: {first}"))?;
    let range = range_value(&unknown["range"]);
    lsp.send(&[did_change(&p, 2, vec![edit(0, at, 0, at + 1, "a")])])?;
    let after = messages(&lsp.published(2)?);
    no_errors(&lsp.finish()?)?;
    Ok((format!("'{encoding}'"), range, after))
}

spec_tests! {
    fn lsp_incremental_sync() {
        let p = Project::new();
        let (mut lsp, init) = Lsp::start(&p, json!({}))?;
        let change = init["result"]["capabilities"]["textDocumentSync"]["change"].to_string();
        lsp.send(&[
            opening(&p, "<a:one @go />\n"),
            did_change(&p, 2, vec![edit(0, 0, 0, 0, "<z:zero @go />\n"), edit(1, 3, 1, 6, "uno")]),
            symbols_request(&p, 2),
            did_change(&p, 3, vec![json!({ "text": "<d:four @go />\n" })]),
            symbols_request(&p, 3),
        ])?;
        let first = symbols(&lsp.wait("the first symbols", |m| m["id"] == 2)?)?;
        let second = symbols(&lsp.wait("the second symbols", |m| m["id"] == 3)?)?;
        let seen = lsp.finish()?;
        no_errors(&seen)?;
        let last = seen
            .iter()
            .rfind(|m| m["method"] == "textDocument/publishDiagnostics")
            .ok_or("no diagnostics were published")?;
        observe("change", &change)?;
        observe("symbols", &format!("[{first}, {second}]"))?;
        observe("version", &last["params"]["version"].to_string())
    }

    fn lsp_edit_past_the_end() {
        let p = Project::new();
        let (mut lsp, _) = Lsp::start(&p, json!({}))?;
        lsp.send(&[
            opening(&p, "<a:one @go />\n<b:two @go />"),
            did_change(&p, 2, vec![edit(0, 99, 0, 99, "<c:x @go />"), edit(9, 0, 9, 5, "<d:y @go />")]),
            symbols_request(&p, 2),
        ])?;
        let names = symbols(&lsp.wait("the symbols", |m| m["id"] == 2)?)?;
        no_errors(&lsp.finish()?)?;
        observe("symbols", &names)
    }

    fn lsp_utf16_positions() {
        let (encoding, range, after) = convert(None, 18)?;
        observe("encoding", &encoding)?;
        observe("range", &range)?;
        observe("after", &after)
    }

    fn lsp_utf8_positions() {
        let (encoding, range, after) = convert(Some(&["utf-8", "utf-16"]), 21)?;
        let (second, ..) = convert(Some(&["utf-32", "utf-16"]), 18)?;
        let (third, ..) = convert(Some(&["utf-16", "utf-8"]), 21)?;
        observe("encodings", &format!("[{encoding}, {second}, {third}]"))?;
        observe("range", &range)?;
        observe("after", &after)
    }

    fn lsp_queued_changes_check_once() {
        let p = Project::new();
        let text = big_spec();
        let line500 = text.lines().nth(500).ok_or("no line 500")?;
        let handler = (line500.find("@submit=\"").ok_or("no handler on line 500")? + 9) as u64;
        let (mut lsp, _) = Lsp::start(&p, json!({}))?;
        lsp.send(&[opening(&p, &text)])?;
        lsp.published(1)?;
        let mut burst: Vec<Value> = (2..=20)
            .map(|v| did_change(&p, v, vec![edit(500, handler, 500, handler, "x")]))
            .collect();
        let sub = (text.find("@submit").ok_or("no @submit on line 0")? + 4) as u64;
        burst.push(did_change(&p, 21, vec![edit(0, sub, 0, sub, " ")]));
        burst.push(symbols_request(&p, 2));
        lsp.send(&burst)?;
        lsp.wait("the symbols", |m| m["id"] == 2)?;
        let seen = lsp.finish()?;
        let published: Vec<&Value> = seen
            .iter()
            .filter(|m| m["method"] == "textDocument/publishDiagnostics")
            .collect();
        ensure!(
            published.len() < 21,
            "{} diagnostics were published for 21 versions",
            published.len()
        );
        let last = published.last().ok_or("nothing was published")?;
        let diags = last["params"]["diagnostics"].as_array().cloned().unwrap_or_default();
        let line = diags
            .first()
            .map_or("null".to_string(), |d| d["range"]["start"]["line"].to_string());
        observe(
            "last",
            &format!(
                "{{ version: {}, count: {}, line: {line} }}",
                last["params"]["version"],
                diags.len()
            ),
        )
    }

    fn lsp_cancelled_request() {
        let p = Project::new();
        let (mut lsp, _) = Lsp::start(&p, json!({}))?;
        lsp.send(&[opening(&p, &big_spec())])?;
        let hover = |id: u64| {
            request(id, "textDocument/hover", json!({ "textDocument": { "uri": uri(&p) },
                "position": { "line": 500, "character": 3 } }))
        };
        let cancel = |id: u64| json!({ "jsonrpc": "2.0", "method": "$/cancelRequest", "params": { "id": id } });
        lsp.send(&[hover(7), cancel(7), hover(8), cancel(99)])?;
        lsp.wait("the reply to 8", |m| m["id"] == 8)?;
        let seen = lsp.finish()?;
        let with = |id: u64| seen.iter().filter(|m| m["id"] == id).collect::<Vec<_>>();
        let (seven, eight) = (with(7), with(8));
        ensure!(seven.len() == 1, "{} replies to 7: {seven:?}", seven.len());
        ensure!(with(99).is_empty(), "the cancel for 99 got a reply: {:?}", with(99));
        ensure!(eight.len() == 1, "{} replies to 8", eight.len());
        let error = &seven[0]["error"]["code"];
        let hovered = eight[0]["result"]["contents"]["value"].is_string();
        observe(
            "replies",
            &format!("[{{ id: 7, error: {error} }}, {{ id: 8, hover: {hovered} }}]"),
        )
    }
}
