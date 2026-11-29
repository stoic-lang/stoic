//! End-to-end: spawn `stoic lsp` and talk to it over real pipes.

use std::io::{BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use stoic::lsp::{read_message, write_message};

#[test]
fn session_over_stdio() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_stoic"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn stoic lsp");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut send = |v: Value| write_message(&mut stdin, &v).unwrap();

    send(
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "capabilities": {} } }),
    );
    let init = read_message(&mut stdout).unwrap().unwrap();
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["serverInfo"]["name"], "stoic");

    send(json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    send(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": "file:///a.stoic", "languageId": "stoic", "version": 1,
                    "text": "<button @click=\"increment\" @* />" } },
    }));
    let diags = read_message(&mut stdout).unwrap().unwrap();
    assert_eq!(diags["method"], "textDocument/publishDiagnostics");
    assert_eq!(diags["params"]["diagnostics"], json!([]));

    send(json!({
        "jsonrpc": "2.0", "id": 2, "method": "textDocument/hover",
        "params": { "textDocument": { "uri": "file:///a.stoic" }, "position": { "line": 0, "character": 3 } },
    }));
    let hover = read_message(&mut stdout).unwrap().unwrap();
    let md = hover["result"]["contents"]["value"].as_str().unwrap();
    assert!(
        md.contains("A button that does \"increment\" on click"),
        "{md}"
    );

    send(json!({ "jsonrpc": "2.0", "id": 3, "method": "shutdown" }));
    assert_eq!(read_message(&mut stdout).unwrap().unwrap()["id"], 3);
    send(json!({ "jsonrpc": "2.0", "method": "exit" }));
    stdin.flush().unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

/// A running `stoic lsp` that we can feed raw bytes.
struct Lsp {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: BufReader<std::process::ChildStdout>,
}

impl Lsp {
    fn spawn() -> Lsp {
        let mut child = Command::new(env!("CARGO_BIN_EXE_stoic"))
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn stoic lsp");
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Lsp {
            child,
            stdin,
            stdout,
        }
    }

    fn raw(&mut self, bytes: &[u8]) {
        let stdin = self.stdin.as_mut().unwrap();
        stdin.write_all(bytes).unwrap();
        stdin.flush().unwrap();
    }

    fn body(&mut self, body: &str) {
        self.raw(format!("Content-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
    }

    fn send(&mut self, v: Value) {
        write_message(self.stdin.as_mut().unwrap(), &v).unwrap();
    }

    fn recv(&mut self) -> Value {
        read_message(&mut self.stdout).unwrap().expect("a reply")
    }

    fn initialize(&mut self) {
        self.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }));
        assert_eq!(self.recv()["id"], 1);
    }

    /// Shut down cleanly; returns the exit code and stderr.
    fn shutdown(mut self) -> (i32, String) {
        self.send(json!({ "jsonrpc": "2.0", "id": 99, "method": "shutdown" }));
        let reply = self.recv();
        assert_eq!(reply["id"], 99, "{reply}");
        self.send(json!({ "jsonrpc": "2.0", "method": "exit" }));
        self.finish()
    }

    /// Close stdin and wait; returns the exit code and stderr.
    fn finish(mut self) -> (i32, String) {
        drop(self.stdin.take());
        let out = self.child.wait_with_output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

#[test]
fn malformed_json_gets_a_parse_error_and_the_server_keeps_going() {
    let mut lsp = Lsp::spawn();
    lsp.initialize();
    lsp.body("{not json");
    let err = lsp.recv();
    assert_eq!(err["id"], Value::Null);
    assert_eq!(err["error"]["code"], -32700, "{err}");
    assert_eq!(lsp.shutdown().0, 0);
}

#[test]
fn huge_content_length_is_refused_without_aborting() {
    let mut lsp = Lsp::spawn();
    lsp.initialize();
    lsp.raw(b"Content-Length: 99999999999999999\r\n\r\n{}");
    let err = lsp.recv();
    assert_eq!(err["error"]["code"], -32700, "{err}");
    assert!(err["error"]["message"].as_str().unwrap().contains("64 MiB"));
    let (code, stderr) = lsp.shutdown();
    assert_eq!(code, 0, "{stderr}");
    assert!(stderr.contains("over the 64 MiB limit"), "{stderr}");
}

#[test]
fn unreadable_content_length_resyncs_on_the_next_message() {
    let mut lsp = Lsp::spawn();
    lsp.initialize();
    lsp.raw(b"Content-Length: abc\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"shutdown\"}");
    let err = lsp.recv();
    assert_eq!(err["error"]["code"], -32700, "{err}");
    // The next, valid request is answered.
    lsp.send(
        json!({ "jsonrpc": "2.0", "id": 6, "method": "textDocument/documentSymbol",
                     "params": { "textDocument": { "uri": "file:///none.stoic" } } }),
    );
    assert_eq!(lsp.recv()["id"], 6);
    assert_eq!(lsp.shutdown().0, 0);
}

#[test]
fn exit_without_shutdown_exits_with_1() {
    let mut lsp = Lsp::spawn();
    lsp.initialize();
    lsp.send(json!({ "jsonrpc": "2.0", "method": "exit" }));
    let (code, stderr) = lsp.finish();
    assert_eq!(code, 1);
    assert!(stderr.contains("before `shutdown`"), "{stderr}");
}

#[test]
fn percent_before_a_multibyte_char_in_a_uri() {
    let mut lsp = Lsp::spawn();
    lsp.initialize();
    lsp.send(json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": "file:///tmp/a%Aé.stoic", "languageId": "stoic",
                    "version": 1, "text": "<button/>" } },
    }));
    let diags = lsp.recv();
    assert_eq!(diags["params"]["uri"], "file:///tmp/a%Aé.stoic");
    assert_eq!(lsp.shutdown().0, 0);
}
