//! Language server over stdio (JSON-RPC 2.0 with `Content-Length` framing).
//!
//! Features: diagnostics, hover (the element/field/event in plain English),
//! completion (tags, events, capabilities, rules, `->` targets),
//! go-to-definition for `->field`, document symbols.
//!
//! Sync is incremental, positions are utf-8 or utf-16 as agreed at
//! `initialize` (`text.rs`), and [`run`] queues what arrives while the server
//! is busy, so a burst of edits is checked once (scripts/bench.sh measures it).

mod features;
mod text;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, BufRead, Write};
use std::panic::{self, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::mpsc;

use serde_json::{Value, json};

use std::path::{Path, PathBuf};

use crate::resolve::{FsLoader, Loader, Parsed};
use crate::sema::Element;
use crate::span::{Diagnostic, Level, code};
use text::{Encoding, Index, Lines};

/// Serve on stdin and stdout until `exit` or the end of input.
///
/// A thread reads and parses messages as they arrive, so the queue of what
/// came in while the server was busy is always known: consecutive changes
/// to one document are applied together, a request cancelled while it
/// waits isn't run, and diagnostics are computed only once the queue is
/// empty, for each changed document's latest text.
pub fn run() -> io::Result<()> {
    let inbox = spawn_reader();
    let mut queue: VecDeque<Frame> = VecDeque::new();
    let mut closed = false;
    let mut stdout = io::stdout().lock();
    let mut server = Server::default();
    // Only I/O errors end the loop; a bad message gets an error reply.
    loop {
        take_arrived(&inbox, &mut queue, &mut closed, false)?;
        let Some(frame) = queue.pop_front() else {
            // Idle: publish one changed document, then look again.
            if let Some(note) = server.publish_next_out() {
                note.write(&mut stdout)?;
            } else if closed {
                break;
            } else {
                take_arrived(&inbox, &mut queue, &mut closed, true)?;
            }
            continue;
        };
        let replies = match frame {
            Frame::Message(msg) => {
                let msg = coalesce_changes(msg, &mut queue);
                match cancelled(&msg, &mut queue) {
                    Some(reply) => vec![reply.into()],
                    None => server.receive_out(msg),
                }
            }
            Frame::Invalid(error) => {
                eprintln!("stoic lsp: {}", error["message"].as_str().unwrap_or(""));
                vec![json!({ "jsonrpc": "2.0", "id": null, "error": error }).into()]
            }
        };
        for out in replies {
            out.write(&mut stdout)?;
        }
        if server.exit {
            break;
        }
    }
    server.exit_status()
}

/// What the reader thread sends: the messages one read of stdin held, or
/// the I/O error that ended it.
type Arrived = io::Result<Vec<Frame>>;

/// Read stdin on a thread of its own. Each send holds every message that
/// was in the buffer together, so a request and its `$/cancelRequest`
/// written at once are seen at once.
fn spawn_reader() -> mpsc::Receiver<Arrived> {
    let (tx, rx) = mpsc::channel::<Arrived>();
    std::thread::spawn(move || {
        let stdin = io::stdin();
        let mut reader = Framer::new(io::BufReader::with_capacity(1 << 16, stdin.lock()));
        loop {
            let mut batch = Vec::new();
            let end = loop {
                match reader.next_frame() {
                    Ok(Some(frame)) => {
                        batch.push(frame);
                        if !reader.buffered() {
                            break None;
                        }
                    }
                    Ok(None) => break Some(Ok(())),
                    Err(e) => break Some(Err(e)),
                }
            };
            if !batch.is_empty() && tx.send(Ok(batch)).is_err() {
                return;
            }
            match end {
                None => {}
                Some(Ok(())) => return, // dropping `tx` closes the inbox
                Some(Err(e)) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            }
        }
    });
    rx
}

/// Move what has arrived into `queue`; with `wait`, block for at least one
/// message (or the end of input, which sets `closed`).
fn take_arrived(
    inbox: &mpsc::Receiver<Arrived>,
    queue: &mut VecDeque<Frame>,
    closed: &mut bool,
    wait: bool,
) -> io::Result<()> {
    if *closed {
        return Ok(());
    }
    if wait {
        match inbox.recv() {
            Ok(batch) => queue.extend(batch?),
            Err(_) => *closed = true,
        }
    }
    loop {
        match inbox.try_recv() {
            Ok(batch) => queue.extend(batch?),
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => {
                *closed = true;
                return Ok(());
            }
        }
    }
}

/// A didChange, with the didChanges to the same document queued right
/// after it folded in: their changes appended in order (the protocol
/// applies one notification's changes in turn), and the last version.
fn coalesce_changes(mut msg: Value, queue: &mut VecDeque<Frame>) -> Value {
    if msg["method"] != "textDocument/didChange" || msg.get("id").is_some() {
        return msg;
    }
    let uri = msg["params"]["textDocument"]["uri"].clone();
    if !uri.is_string() || !msg["params"]["contentChanges"].is_array() {
        return msg;
    }
    while let Some(Frame::Message(next)) = queue.front()
        && next["method"] == "textDocument/didChange"
        && next.get("id").is_none()
        && next["params"]["textDocument"]["uri"] == uri
        && next["params"]["contentChanges"].is_array()
    {
        let Some(Frame::Message(mut next)) = queue.pop_front() else {
            unreachable!("just matched");
        };
        let more = next["params"]["contentChanges"].take();
        let version = next["params"]["textDocument"]["version"].take();
        let params = &mut msg["params"];
        if let (Some(all), Value::Array(more)) = (params["contentChanges"].as_array_mut(), more) {
            all.extend(more);
        }
        params["textDocument"]["version"] = version;
    }
    msg
}

/// RequestCancelled (-32800): the client cancelled it before it ran.
const REQUEST_CANCELLED: i64 = -32800;

/// If `msg` is a request whose `$/cancelRequest` is already queued, the
/// reply that says so (the cancel is used up), instead of running it.
fn cancelled(msg: &Value, queue: &mut VecDeque<Frame>) -> Option<Value> {
    let id = msg.get("id")?;
    msg.get("method")?;
    let at = queue.iter().position(|f| {
        matches!(f, Frame::Message(m)
            if m["method"] == "$/cancelRequest" && m.get("id").is_none() && &m["params"]["id"] == id)
    })?;
    queue.remove(at);
    Some(json!({ "jsonrpc": "2.0", "id": id,
        "error": { "code": REQUEST_CANCELLED, "message": "the request was cancelled before it ran" } }))
}

/// One incoming message, or why it couldn't be read (as a JSON-RPC error
/// object to send back with `"id": null`).
#[derive(Debug)]
pub enum Frame {
    Message(Value),
    Invalid(Value),
}

/// Parse error (-32700): the body isn't JSON, or the frame is unreadable.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const INTERNAL_ERROR: i64 = -32603;

/// Bodies larger than this are refused (and skipped) rather than allocated.
pub const MAX_BODY: u64 = 64 * 1024 * 1024;

/// Header lines longer than this are cut (no real header comes close).
const MAX_HEADER_LINE: u64 = 8 * 1024;

/// Reads `Content-Length`-framed messages, recovering from bad frames.
pub struct Framer<R> {
    r: R,
    /// After a frame whose length we couldn't trust: skip ahead to the next
    /// `Content-Length:` header before reading again.
    resync: bool,
}

impl<R: BufRead> Framer<R> {
    pub fn new(r: R) -> Self {
        Framer { r, resync: false }
    }

    /// Read one message; `Ok(None)` at end of input. Errors are only I/O
    /// failures: a malformed frame comes back as [`Frame::Invalid`], and the
    /// next call carries on from the following frame.
    pub fn next_frame(&mut self) -> io::Result<Option<Frame>> {
        let mut first = None;
        if std::mem::take(&mut self.resync) {
            if !skip_to_header(&mut self.r)? {
                return Ok(None);
            }
            let mut rest = Vec::new();
            read_line(&mut self.r, &mut rest)?;
            first = Some(format!("Content-Length:{}", String::from_utf8_lossy(&rest)));
        }

        let mut seen_header = false;
        let mut len: Result<u64, String> = Err("missing Content-Length header".into());
        loop {
            let line = match first.take() {
                Some(l) => l,
                None => {
                    let mut buf = Vec::new();
                    if read_line(&mut self.r, &mut buf)? == 0 {
                        return Ok(None);
                    }
                    String::from_utf8_lossy(&buf).into_owned()
                }
            };
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                if seen_header {
                    break;
                }
                continue; // stray blank line between messages
            }
            seen_header = true;
            if let Some((k, v)) = line.split_once(':')
                && k.trim().eq_ignore_ascii_case("content-length")
            {
                let v = v.trim();
                len = match v.parse::<u64>() {
                    Ok(n) if n <= MAX_BODY => Ok(n),
                    Ok(n) => Err(format!(
                        "Content-Length {n} is over the {} MiB limit; skipping that message",
                        MAX_BODY >> 20
                    )),
                    Err(_) => Err(format!(
                        "unreadable Content-Length `{v}`; skipping that message"
                    )),
                };
            }
        }

        let len = match len {
            Ok(n) => n as usize,
            Err(message) => {
                // We can't know where the body ends: find the next header.
                self.resync = true;
                return Ok(Some(Frame::Invalid(
                    json!({ "code": PARSE_ERROR, "message": message }),
                )));
            }
        };
        let mut buf = vec![0; len];
        match self.r.read_exact(&mut buf) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e),
        }
        Ok(Some(match serde_json::from_slice(&buf) {
            Ok(v) => Frame::Message(v),
            Err(e) => Frame::Invalid(
                json!({ "code": PARSE_ERROR, "message": format!("parse error: {e}") }),
            ),
        }))
    }
}

impl<T: io::Read> Framer<io::BufReader<T>> {
    /// Whether a whole frame (headers and body) has already arrived, so
    /// reading it won't wait for the client.
    pub fn buffered(&self) -> bool {
        let buf = self.r.buffer();
        if self.resync || buf.is_empty() {
            return false;
        }
        let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
            return false;
        };
        let headers = String::from_utf8_lossy(&buf[..end]);
        let len = headers.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())?
        });
        len.is_some_and(|n| buf.len() >= end + 4 + n)
    }
}

/// One line, at most [`MAX_HEADER_LINE`] bytes (the rest comes next time).
fn read_line(r: &mut impl BufRead, out: &mut Vec<u8>) -> io::Result<usize> {
    io::Read::take(r, MAX_HEADER_LINE).read_until(b'\n', out)
}

/// Consume input up to and including the next `Content-Length:` (any case).
/// Returns false at end of input. Uses no memory beyond the reader's buffer.
fn skip_to_header(r: &mut impl BufRead) -> io::Result<bool> {
    const PAT: &[u8] = b"content-length:";
    let mut matched = 0;
    loop {
        let buf = r.fill_buf()?;
        if buf.is_empty() {
            return Ok(false);
        }
        let mut used = 0;
        let mut found = false;
        for &b in buf {
            used += 1;
            let b = b.to_ascii_lowercase();
            if b == PAT[matched] {
                matched += 1;
                if matched == PAT.len() {
                    found = true;
                    break;
                }
            } else {
                // `c` occurs only first in PAT, so restarting here is exact.
                matched = usize::from(b == PAT[0]);
            }
        }
        r.consume(used);
        if found {
            return Ok(true);
        }
    }
}

/// Read one framed message; `Ok(None)` at end of input. A malformed frame is
/// an `InvalidData` error (the server itself uses [`Framer`] to recover).
pub fn read_message(r: &mut impl BufRead) -> io::Result<Option<Value>> {
    match Framer::new(r).next_frame()? {
        None => Ok(None),
        Some(Frame::Message(v)) => Ok(Some(v)),
        Some(Frame::Invalid(e)) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            e["message"]
                .as_str()
                .unwrap_or("invalid message")
                .to_string(),
        )),
    }
}

pub fn write_message(w: &mut impl Write, msg: &Value) -> io::Result<()> {
    write_body(w, &serde_json::to_string(msg)?)
}

fn write_body(w: &mut impl Write, body: &str) -> io::Result<()> {
    write!(w, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    w.flush()
}

/// A message to send: a JSON value, or one written as JSON text already.
/// Big ones (symbols, diagnostics) are written straight to text: as a
/// [`Value`] every object is a map of its own, and a 2.8 MB symbol reply
/// took 30 ms and over 100 MB to build that way.
pub enum Outgoing {
    Value(Value),
    Text(String),
}

impl From<Value> for Outgoing {
    fn from(v: Value) -> Outgoing {
        Outgoing::Value(v)
    }
}

impl Outgoing {
    /// As a value (for tests and callers that look inside).
    pub fn into_value(self) -> Value {
        match self {
            Outgoing::Value(v) => v,
            Outgoing::Text(t) => serde_json::from_str(&t).expect("the server writes valid JSON"),
        }
    }

    pub fn write(&self, w: &mut impl Write) -> io::Result<()> {
        match self {
            Outgoing::Value(v) => write_message(w, v),
            Outgoing::Text(t) => write_body(w, t),
        }
    }
}

/// How an open document is identified: a file by its decoded path (clients
/// encode the same path differently: Neovim leaves `( ) + @ , :` raw, VS Code
/// writes `c%3A`, escapes may be lowercase), anything else by its URI.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum DocKey {
    Path(PathBuf),
    Uri(String),
}

impl DocKey {
    fn of_uri(uri: &str) -> DocKey {
        match uri_to_path(uri) {
            Some(p) => DocKey::of_path(&p),
            None => DocKey::Uri(uri.to_string()),
        }
    }

    fn of_path(path: &Path) -> DocKey {
        DocKey::Path(normalize_drive(path))
    }
}

/// `C:/x` and `/c:/x` name the same file as `c:/x` (for comparing only).
fn normalize_drive(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    let b = s.as_bytes();
    let at = usize::from(b.first() == Some(&b'/'));
    if b.len() >= at + 2 && b[at].is_ascii_alphabetic() && b[at + 1] == b':' {
        let mut out = String::with_capacity(s.len());
        out.push_str(&s[..at]);
        out.push(b[at].to_ascii_lowercase() as char);
        out.push_str(&s[at + 1..]);
        return PathBuf::from(out);
    }
    path.to_path_buf()
}

/// An open editor buffer.
struct OpenDoc {
    /// As the client sent it: diagnostics are published under this URI.
    uri: String,
    /// The client's version of `text` (published with its diagnostics).
    version: Value,
    text: String,
    /// Where `text`'s lines start, kept up to date by each edit.
    lines: Lines,
    /// Where other files are resolved from: the file itself, or for a
    /// document that isn't a file (`untitled:…`) a spot in the workspace root.
    /// `None` when there's no such place: cross-file references are skipped.
    path: Option<PathBuf>,
    /// `text`, parsed once per change.
    parsed: Parsed,
    /// The files this one references directly (see [`direct_deps`]).
    deps: Vec<DocKey>,
    /// Its analysis, for diagnostics, hover and completion: computed when
    /// first needed after a change to it or to a file it uses (either
    /// clears it), and kept until the next one.
    checked: RefCell<Option<Analysis>>,
}

/// A document's elements and its diagnostics (not the parser's).
#[derive(Clone)]
struct Analysis {
    elements: Rc<Vec<Element>>,
    diagnostics: Rc<Vec<Diagnostic>>,
}

impl OpenDoc {
    fn new(uri: String, version: Value, text: String, path: Option<PathBuf>) -> OpenDoc {
        let parsed = Parsed::new(&text);
        let deps = direct_deps(&parsed.doc, path.as_deref());
        OpenDoc {
            uri,
            version,
            lines: Lines::new(&text),
            text,
            path,
            parsed,
            deps,
            checked: RefCell::default(),
        }
    }

    /// Apply a didChange's `contentChanges` in order, each to the text the
    /// one before it left (see [`Index::offset`] for out-of-range
    /// positions), then parse the result once.
    fn change(&mut self, changes: &[Value], version: Value, encoding: Encoding) {
        let whole = |c: &Value| c["text"].is_string() && c.get("range").is_none_or(Value::is_null);
        // Everything before the last whole-text change is overwritten.
        let from = changes.iter().rposition(whole).unwrap_or(0);
        for c in &changes[from..] {
            let Some(new) = c["text"].as_str() else {
                continue; // not a change
            };
            if whole(c) {
                self.text = new.to_string();
                self.lines = Lines::new(new);
                continue;
            }
            let (start, end) = {
                let index = Index::with(&self.text, &self.lines, encoding);
                let start = index.offset_of(&c["range"]["start"]);
                (start, index.offset_of(&c["range"]["end"]).max(start))
            };
            self.text.replace_range(start..end, new);
            self.lines.edit(start, end, new);
        }
        self.parsed = Parsed::new(&self.text);
        self.deps = direct_deps(&self.parsed.doc, self.path.as_deref());
        self.version = version;
        self.checked = RefCell::default();
    }
}

/// The files a document at `path` references (`->ui.buttons.like` →
/// `ui/buttons.stoic` next to it). Over-approximates: a binding or field
/// value that only looks like a file reference counts too.
fn direct_deps(doc: &crate::ast::Document, path: Option<&Path>) -> Vec<DocKey> {
    let Some(dir) = path.and_then(Path::parent) else {
        return vec![];
    };
    let mut deps: Vec<DocKey> = file_refs(&doc.nodes, true)
        .iter()
        .filter_map(|r| r.file())
        .map(|rel| DocKey::of_path(&dir.join(rel)))
        .collect();
    deps.sort();
    deps.dedup();
    deps
}

#[derive(Default)]
pub struct Server {
    docs: HashMap<DocKey, OpenDoc>,
    /// Open documents whose diagnostics are out of date, in the order they
    /// will be published.
    dirty: Vec<DocKey>,
    /// What positions count, agreed at `initialize`.
    encoding: Encoding,
    /// The workspace folder from `initialize`, if the client gave one.
    root: Option<PathBuf>,
    initialized: bool,
    shutdown: bool,
    pub exit: bool,
}

impl Server {
    /// How the process should end: per the LSP spec, `exit` without a prior
    /// `shutdown` is a failure (exit code 1).
    pub fn exit_status(&self) -> io::Result<()> {
        if self.exit && !self.shutdown {
            return Err(io::Error::other("`exit` received before `shutdown`"));
        }
        Ok(())
    }

    /// Handle one incoming message; returns the messages to send back,
    /// diagnostics for whatever it changed included.
    pub fn handle(&mut self, msg: Value) -> Vec<Value> {
        let mut out = self.receive(msg);
        out.extend(std::iter::from_fn(|| self.publish_next()));
        out
    }

    /// [`Server::receive_out`], as values.
    pub fn receive(&mut self, msg: Value) -> Vec<Value> {
        self.receive_out(msg)
            .into_iter()
            .map(Outgoing::into_value)
            .collect()
    }

    /// [`Server::publish_next_out`], as a value.
    pub fn publish_next(&mut self) -> Option<Value> {
        self.publish_next_out().map(Outgoing::into_value)
    }

    /// Handle one incoming message, leaving the diagnostics it makes out of
    /// date to [`Server::publish_next`]; returns the replies.
    ///
    /// Never panics: a panic inside a feature becomes an InternalError
    /// (-32603) reply to that request, and the server keeps running.
    pub fn receive_out(&mut self, msg: Value) -> Vec<Outgoing> {
        if !msg.is_object() {
            return vec![json!({ "jsonrpc": "2.0", "id": null,
                "error": { "code": INVALID_REQUEST, "message": "expected a JSON-RPC message object" } }).into()];
        }
        let id = msg.get("id").cloned();
        let method = msg["method"].as_str().unwrap_or("").to_string();
        match panic::catch_unwind(AssertUnwindSafe(|| self.dispatch(msg))) {
            Ok(out) => out,
            Err(cause) => {
                let what = cause
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| cause.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown cause".into());
                let message = format!("internal error in {method}: {what}");
                eprintln!("stoic lsp: {message}");
                match id {
                    Some(id) if !method.is_empty() => vec![
                        json!({ "jsonrpc": "2.0", "id": id,
                        "error": { "code": INTERNAL_ERROR, "message": message } })
                        .into(),
                    ],
                    _ => vec![],
                }
            }
        }
    }

    fn dispatch(&mut self, mut msg: Value) -> Vec<Outgoing> {
        let method = msg["method"].as_str().unwrap_or("").to_string();
        // Taken, not copied: a didOpen's params hold the whole text.
        let params = msg.get_mut("params").map_or(Value::Null, Value::take);
        let Some(id) = msg.get("id").cloned() else {
            if self.shutdown && method != "exit" {
                return vec![]; // only `exit` is expected now
            }
            return self
                .notification(&method, &params)
                .into_iter()
                .map(Outgoing::from)
                .collect();
        };
        if method.is_empty() {
            return vec![]; // a response to something we never send
        }
        let invalid = |message: &str| Err(json!({ "code": INVALID_REQUEST, "message": message }));
        let result = match method.as_str() {
            _ if self.shutdown => invalid("the server is shutting down; only `exit` is accepted"),
            "initialize" if self.initialized => invalid("the server is already initialized"),
            "initialize" => {
                self.initialized = true;
                self.root = workspace_root(&params);
                self.encoding = Encoding::negotiate(&params);
                Ok(capabilities(self.encoding))
            }
            "shutdown" => {
                // What's still to publish goes out first.
                let mut out: Vec<Outgoing> =
                    std::iter::from_fn(|| self.publish_next_out()).collect();
                self.shutdown = true;
                out.push(json!({ "jsonrpc": "2.0", "id": id, "result": null }).into());
                return out;
            }
            "textDocument/hover" => Ok(self.with_doc(&params, features::hover).unwrap_or_default()),
            "textDocument/completion" => Ok(self
                .with_doc(&params, features::completion)
                .unwrap_or_default()),
            "textDocument/definition" => Ok(self
                .with_doc(&params, features::definition)
                .unwrap_or_default()),
            "textDocument/documentSymbol" => {
                let symbols = self.with_doc(&params, features::symbols);
                let result = symbols.as_deref().unwrap_or("null");
                return vec![Outgoing::Text(format!(
                    r#"{{"jsonrpc":"2.0","id":{id},"result":{result}}}"#
                ))];
            }
            #[cfg(test)]
            "stoic/test/panic" => panic!("boom"),
            _ => Err(json!({ "code": -32601, "message": format!("method not found: {method}") })),
        };
        vec![
            match result {
                Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
                Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
            }
            .into(),
        ]
    }

    fn notification(&mut self, method: &str, params: &Value) -> Vec<Value> {
        let uri = params["textDocument"]["uri"]
            .as_str()
            .unwrap_or("")
            .to_string();
        if uri.is_empty() && method.starts_with("textDocument/") {
            return vec![]; // nothing to attach it to
        }
        let key = DocKey::of_uri(&uri);
        match method {
            "textDocument/didOpen" => {
                let text = params["textDocument"]["text"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                let version = params["textDocument"]["version"].clone();
                let path = self.doc_path(&uri);
                self.docs
                    .insert(key.clone(), OpenDoc::new(uri, version, text, path));
                self.outdate_with_dependents(&key);
                vec![]
            }
            "textDocument/didChange" => {
                let encoding = self.encoding;
                let Some(doc) = self.docs.get_mut(&key) else {
                    return vec![]; // never opened: nothing to update
                };
                let changes = params["contentChanges"].as_array().map_or(&[][..], |c| c);
                let version = params["textDocument"]["version"].clone();
                doc.change(changes, version, encoding);
                self.outdate_with_dependents(&key);
                vec![]
            }
            "textDocument/didClose" => {
                let uri = self.docs.remove(&key).map_or(uri, |d| d.uri);
                self.dirty.retain(|k| k != &key);
                // Its saved version on disk now stands in for the buffer.
                for k in self.dependents(&key) {
                    self.outdate(k);
                }
                vec![json!({
                    "jsonrpc": "2.0",
                    "method": "textDocument/publishDiagnostics",
                    "params": { "uri": uri, "diagnostics": [] },
                })]
            }
            // Rare, and files on disk may have changed meanwhile: refresh all.
            "textDocument/didSave" => {
                let mut keys: Vec<DocKey> = self.docs.keys().cloned().collect();
                keys.sort();
                for k in keys {
                    self.outdate(k);
                }
                vec![]
            }
            "exit" => {
                self.exit = true;
                vec![]
            }
            _ => vec![],
        }
    }

    fn with_doc<T>(&self, params: &Value, f: impl Fn(&features::Doc) -> T) -> Option<T> {
        let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
        let doc = self.docs.get(&DocKey::of_uri(uri))?;
        let text = &doc.text;
        let index = Index::with(text, &doc.lines, self.encoding);
        let offset = index.offset_of(&params["position"]);
        let open = OpenDocs(&self.docs);
        let loader: &dyn Loader = if doc.path.is_some() { &open } else { &NoFiles };
        let uri_of = |path: &Path| self.uri_of(path);
        let analysis = || self.elements(doc);
        Some(f(&features::Doc {
            text,
            index: &index,
            ast: &doc.parsed.doc,
            analysis: &analysis,
            offset,
            uri: &doc.uri,
            path: doc.path.clone(),
            loader,
            uri_of: &uri_of,
        }))
    }

    /// See [`OpenDoc::path`].
    fn doc_path(&self, uri: &str) -> Option<PathBuf> {
        if let Some(p) = uri_to_path(uri) {
            return Some(p);
        }
        // `untitled:Untitled-1` → `<root>/Untitled-1`.
        let name = uri
            .rsplit(['/', ':', '\\'])
            .find(|s| !s.is_empty())
            .unwrap_or("untitled");
        Some(self.root.as_ref()?.join(name))
    }

    /// The URI to show for a file: the client's own spelling if it's open.
    fn uri_of(&self, path: &Path) -> String {
        match self.docs.get(&DocKey::of_path(path)) {
            Some(d) => d.uri.clone(),
            None => path_to_uri(path),
        }
    }

    /// Mark `key` and every open document that reuses it, directly or
    /// through other files, out of date; the rest can't have changed.
    fn outdate_with_dependents(&mut self, key: &DocKey) {
        self.outdate(key.clone());
        for k in self.dependents(key) {
            self.outdate(k);
        }
    }

    /// Drop `key`'s analysis and queue its diagnostics to be published.
    fn outdate(&mut self, key: DocKey) {
        if let Some(doc) = self.docs.get(&key) {
            *doc.checked.borrow_mut() = None;
            if !self.dirty.contains(&key) {
                self.dirty.push(key);
            }
        }
    }

    /// The diagnostics of the next out-of-date document (analyzing it if no
    /// request has since the change), or `None` when all are up to date.
    /// A panic while checking one is logged, and that one skipped.
    pub fn publish_next_out(&mut self) -> Option<Outgoing> {
        while !self.dirty.is_empty() {
            let key = self.dirty.remove(0);
            if !self.docs.contains_key(&key) {
                continue;
            }
            match panic::catch_unwind(AssertUnwindSafe(|| self.publish(&key))) {
                Ok(note) => return Some(note),
                Err(_) => eprintln!("stoic lsp: internal error checking {key:?}"),
            }
        }
        None
    }

    /// Open documents (other than `changed`) whose references reach it.
    /// Files that aren't open are followed through their saved text.
    fn dependents(&self, changed: &DocKey) -> Vec<DocKey> {
        let mut on_disk: HashMap<DocKey, Vec<DocKey>> = HashMap::new();
        let mut out: Vec<DocKey> = Vec::new();
        for (key, doc) in &self.docs {
            if key == changed {
                continue;
            }
            let mut seen: HashSet<DocKey> = HashSet::new();
            let mut stack = doc.deps.clone();
            while let Some(dep) = stack.pop() {
                if &dep == changed {
                    out.push(key.clone());
                    break;
                }
                if !seen.insert(dep.clone()) {
                    continue;
                }
                let next = match self.docs.get(&dep) {
                    Some(open) => open.deps.clone(),
                    None => on_disk
                        .entry(dep.clone())
                        .or_insert_with(|| match &dep {
                            DocKey::Path(p) => FsLoader
                                .load(p)
                                .map(|text| direct_deps(&crate::parser::parse(&text).0, Some(p)))
                                .unwrap_or_default(),
                            DocKey::Uri(_) => vec![],
                        })
                        .clone(),
                };
                stack.extend(next);
            }
        }
        out.sort();
        out
    }

    /// `doc`'s analysis: kept since its last change, or made now (checking
    /// without rendering) and kept.
    fn analysis(&self, doc: &OpenDoc) -> Analysis {
        if let Some(a) = &*doc.checked.borrow() {
            return a.clone();
        }
        let open = OpenDocs(&self.docs);
        let loader: &dyn Loader = if doc.path.is_some() { &open } else { &NoFiles };
        let checked = crate::check_in(&doc.parsed.doc, doc.path.as_deref(), loader);
        let a = Analysis {
            elements: Rc::new(checked.elements),
            diagnostics: Rc::new(checked.diagnostics),
        };
        *doc.checked.borrow_mut() = Some(a.clone());
        a
    }

    /// `doc`'s elements, for the features.
    fn elements(&self, doc: &OpenDoc) -> Rc<Vec<Element>> {
        self.analysis(doc).elements
    }

    fn publish(&self, key: &DocKey) -> Outgoing {
        let doc = &self.docs[key];
        let index = Index::with(&doc.text, &doc.lines, self.encoding);
        let ast = &doc.parsed.doc;
        let mut diags = doc.parsed.diags.to_vec();
        diags.extend(self.analysis(doc).diagnostics.iter().cloned());
        diags.sort_by_key(|d| d.span.start);
        if doc.path.is_none() {
            // Nowhere to look for other files: say so instead of "can't find".
            diags.retain(|d| d.code != Some(code::MISSING_FILE));
            for r in file_refs(&ast.nodes, false) {
                diags.push(crate::span::Diagnostic::warning(
                    r.span,
                    format!(
                        "`{}` isn't resolved in an unsaved document with no workspace folder: \
                         save the file to resolve references to other files",
                        r.file().unwrap_or_default()
                    ),
                ));
            }
            diags.sort_by_key(|d| d.span.start);
        }
        let mut out = String::with_capacity(128 + diags.len() * 160);
        out.push_str(
            r#"{"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{"uri":"#,
        );
        text::push_str(&mut out, &doc.uri);
        if doc.version.is_i64() || doc.version.is_u64() {
            out.push_str(&format!(r#","version":{}"#, doc.version));
        }
        out.push_str(r#","diagnostics":["#);
        for (i, d) in diags.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(r#"{"range":"#);
            index.push_range(&mut out, d.span);
            let severity = if d.level == Level::Error { 1 } else { 2 };
            out.push_str(&format!(
                r#","severity":{severity},"source":"stoic","message":"#
            ));
            text::push_str(&mut out, &d.message);
            if let Some(c) = d.code {
                out.push_str(r#","code":"#);
                text::push_str(&mut out, c);
            }
            out.push('}');
        }
        out.push_str("]}}");
        Outgoing::Text(out)
    }
}

/// Loads other files from open editor buffers first (so unsaved edits count),
/// then from disk. Buffers are found by path, however their URI was spelled.
struct OpenDocs<'a>(&'a HashMap<DocKey, OpenDoc>);

impl Loader for OpenDocs<'_> {
    fn load(&self, path: &Path) -> Option<String> {
        self.0
            .get(&DocKey::of_path(path))
            .map(|d| d.text.clone())
            .or_else(|| FsLoader.load(path))
    }

    /// An open buffer as already parsed: no copy of its text, no re-parse.
    fn parsed(&self, path: &Path) -> Option<Parsed> {
        self.0.get(&DocKey::of_path(path)).map(|d| d.parsed.clone())
    }
}

/// Never finds another file (for documents with nowhere to resolve them from).
struct NoFiles;

impl Loader for NoFiles {
    fn load(&self, _: &Path) -> Option<String> {
        None
    }
}

/// The workspace folder from `initialize` params: `workspaceFolders[0]`,
/// else `rootUri`, else the deprecated `rootPath`.
fn workspace_root(params: &Value) -> Option<PathBuf> {
    params["workspaceFolders"][0]["uri"]
        .as_str()
        .or(params["rootUri"].as_str())
        .and_then(uri_to_path)
        .or_else(|| params["rootPath"].as_str().map(PathBuf::from))
}

/// References that may point into another file: `->buttons.like` always,
/// and with `all`, also bindings (`=forms.signup`) and field values
/// (`#author=users.admin`), which only might.
fn file_refs(nodes: &[crate::ast::Node], all: bool) -> Vec<&crate::ast::Ref> {
    fn walk<'a>(nodes: &'a [crate::ast::Node], all: bool, out: &mut Vec<&'a crate::ast::Ref>) {
        for n in nodes {
            out.extend(&n.base);
            if all {
                out.extend(&n.binding_ref);
                out.extend(n.fields.iter().filter_map(|f| f.value.as_ref()));
            }
            walk(&n.children, all, out);
        }
    }
    let mut out = Vec::new();
    walk(nodes, all, &mut out);
    out.retain(|r| r.file().is_some());
    out
}

pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    uri_to_path_on(uri, cfg!(windows)).map(PathBuf::from)
}

/// [`uri_to_path`], spelled as on Windows (`windows`) or elsewhere: on
/// Windows `file:///c:/x` (or `c%3A`) is `c:\x` and `file://server/share/x`
/// is `\\server\share\x`.
fn uri_to_path_on(uri: &str, windows: bool) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // Decode on bytes: `%` may be followed by a multibyte char.
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(hi << 4 | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let path = String::from_utf8(out).ok()?;
    if !windows {
        return Some(path);
    }
    let path = match path.as_bytes() {
        // `file:///c:/x` is `c:/x`.
        [b'/', d, b':', ..] if d.is_ascii_alphabetic() => path[1..].to_string(),
        // `file://server/share/x` is `//server/share/x`, a UNC path.
        [b, ..] if *b != b'/' => format!("//{path}"),
        _ => path,
    };
    Some(path.replace('/', "\\"))
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

pub fn path_to_uri(path: &Path) -> String {
    path_to_uri_on(&path.to_string_lossy(), cfg!(windows))
}

/// [`path_to_uri`] for a path spelled as on Windows (`windows`) or
/// elsewhere: on Windows `C:\x` (or `\\?\C:\x`) is `file:///C:/x`, and
/// `\\server\share\x` is `file://server/share/x`.
fn path_to_uri_on(path: &str, windows: bool) -> String {
    let mut out = String::from("file://");
    let path = if windows {
        let p = path.replace('\\', "/");
        let p = match p.strip_prefix("//?/") {
            Some(rest) => match rest.strip_prefix("UNC/") {
                Some(unc) => format!("//{unc}"),
                None => rest.to_string(),
            },
            None => p,
        };
        match p.strip_prefix("//") {
            // A UNC path's server is the URI's host.
            Some(unc) => {
                let (host, rest) = unc.split_once('/').unwrap_or((unc, ""));
                out.push_str(host);
                format!("/{rest}")
            }
            None if p.starts_with('/') => p,
            None => format!("/{p}"),
        }
    } else {
        path.to_string()
    };
    for (i, b) in path.bytes().enumerate() {
        // A drive's colon stays as written: `/C:/x`.
        let drive_colon = windows && i == 2 && b == b':';
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) || drive_colon {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn capabilities(encoding: Encoding) -> Value {
    json!({
        "capabilities": {
            "positionEncoding": encoding.name(),
            // Incremental: each keystroke sends just the edit.
            "textDocumentSync": { "openClose": true, "change": 2 },
            "hoverProvider": true,
            "completionProvider": { "triggerCharacters": ["<", "@", "&", "~", "+", "#", "(", ",", "[", ">", "/", "."] },
            "definitionProvider": true,
            "documentSymbolProvider": true,
        },
        "serverInfo": { "name": "stoic", "version": env!("CARGO_PKG_VERSION") },
    })
}

#[cfg(test)]
mod tests;
