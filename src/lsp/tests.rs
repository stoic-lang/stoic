use serde_json::{Value, json};

use super::*;

const URI: &str = "file:///t.stoic";

fn open(server: &mut Server, text: &str) -> Value {
    let out = server.handle(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": URI, "languageId": "stoic", "version": 1, "text": text } },
    }));
    out.into_iter().next().unwrap()
}

fn request(server: &mut Server, method: &str, line: u32, character: u32) -> Value {
    let mut out = server.handle(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": { "textDocument": { "uri": URI }, "position": { "line": line, "character": character } },
    }));
    out.remove(0)["result"].take()
}

#[test]
fn framing_roundtrip() {
    let msg = json!({ "jsonrpc": "2.0", "id": 7, "method": "shutdown" });
    let mut buf = Vec::new();
    write_message(&mut buf, &msg).unwrap();
    let back = read_message(&mut std::io::Cursor::new(buf))
        .unwrap()
        .unwrap();
    assert_eq!(back, msg);
}

fn frames(input: &str) -> Vec<Result<Value, String>> {
    let mut f = Framer::new(std::io::Cursor::new(input.as_bytes().to_vec()));
    let mut out = Vec::new();
    while let Some(frame) = f.next_frame().unwrap() {
        out.push(match frame {
            Frame::Message(v) => Ok(v),
            Frame::Invalid(e) => Err(e["message"].as_str().unwrap().to_string()),
        });
    }
    out
}

const PING: &str = "Content-Length: 14\r\n\r\n{\"id\":1,\"x\":2}";

#[test]
fn framing_recovers_from_bad_frames() {
    let ping = |()| Ok(json!({ "id": 1, "x": 2 }));
    // Malformed JSON: skipped by its (good) length.
    let r = frames(&format!("Content-Length: 9\r\n\r\n{{not json{PING}"));
    assert!(r[0].as_ref().unwrap_err().starts_with("parse error"));
    assert_eq!(r[1], ping(()));
    // Unreadable length: resync on the next header.
    let r = frames(&format!("Content-Length: abc\r\n\r\n{{\"id\":0}}{PING}"));
    assert!(
        r[0].as_ref()
            .unwrap_err()
            .contains("unreadable Content-Length `abc`")
    );
    assert_eq!(r[1], ping(()));
    assert_eq!(r.len(), 2);
    // Huge length: refused without allocating, then resync.
    let r = frames(&format!(
        "Content-Length: 99999999999999999\r\n\r\n{{\"id\":0}}{PING}"
    ));
    assert!(r[0].as_ref().unwrap_err().contains("over the 64 MiB limit"));
    assert_eq!(r[1], ping(()));
    // No length at all, mixed-case header, stray blank lines.
    let r = frames("Content-Type: x\r\n\r\n{}\r\n\r\ncontent-LENGTH: 14\r\n\r\n{\"id\":1,\"x\":2}");
    assert!(
        r[0].as_ref()
            .unwrap_err()
            .contains("missing Content-Length")
    );
    assert_eq!(r[1], ping(()));
    // Truncated body: just the end of input.
    assert_eq!(frames("Content-Length: 50\r\n\r\n{}"), vec![]);
}

#[test]
fn initialize_and_shutdown() {
    let mut s = Server::default();
    let r = s.handle(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }));
    assert_eq!(r[0]["result"]["capabilities"]["hoverProvider"], true);
    let r = s.handle(json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown" }));
    assert_eq!(r[0]["result"], Value::Null);
    s.handle(json!({ "jsonrpc": "2.0", "method": "exit" }));
    assert!(s.exit);
    assert!(s.exit_status().is_ok());
}

#[test]
fn requests_after_shutdown_are_rejected() {
    let mut s = Server::default();
    s.handle(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }));
    let r = s.handle(json!({ "jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {} }));
    assert_eq!(r[0]["error"]["code"], -32600, "second initialize");
    s.handle(json!({ "jsonrpc": "2.0", "id": 3, "method": "shutdown" }));
    for method in ["initialize", "textDocument/hover", "shutdown"] {
        let r = s.handle(json!({ "jsonrpc": "2.0", "id": 4, "method": method,
            "params": { "textDocument": { "uri": URI }, "position": { "line": 0, "character": 0 } } }));
        assert_eq!(r[0]["error"]["code"], -32600, "{method}");
        assert_eq!(r[0]["id"], 4);
    }
    // Notifications other than `exit` are ignored.
    assert_eq!(open_uri(&mut s, URI, "<a/>"), Vec::<Value>::new());
}

#[test]
fn exit_without_shutdown_fails() {
    let mut s = Server::default();
    s.handle(json!({ "jsonrpc": "2.0", "method": "exit" }));
    assert!(s.exit);
    assert!(s.exit_status().is_err());
}

#[test]
fn a_panicking_request_becomes_an_internal_error() {
    let mut s = Server::default();
    let r = s.handle(json!({ "jsonrpc": "2.0", "id": 4, "method": "stoic/test/panic" }));
    assert_eq!(r[0]["id"], 4);
    assert_eq!(r[0]["error"]["code"], -32603);
    assert!(r[0]["error"]["message"].as_str().unwrap().contains("boom"));
    // The server still works.
    let r = s.handle(json!({ "jsonrpc": "2.0", "id": 5, "method": "shutdown" }));
    assert_eq!(r[0]["result"], Value::Null);
}

#[test]
fn non_object_messages_are_invalid_requests() {
    let mut s = Server::default();
    for msg in [json!([]), json!(5), json!("x")] {
        let r = s.handle(msg);
        assert_eq!(r[0]["error"]["code"], -32600);
        assert_eq!(r[0]["id"], Value::Null);
    }
}

#[test]
fn changes_to_unopened_or_unnamed_documents_are_ignored() {
    let mut s = Server::default();
    let out = s.handle(json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": { "textDocument": { "uri": URI, "version": 2 },
                    "contentChanges": [{ "text": "<a/>" }] },
    }));
    assert_eq!(out, Vec::<Value>::new());
    let out = s.handle(json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "languageId": "stoic", "version": 1, "text": "<a/>" } },
    }));
    assert_eq!(out, Vec::<Value>::new());
    assert!(s.docs.is_empty());
    let r = s.handle(
        json!({ "jsonrpc": "2.0", "id": 1, "method": "textDocument/documentSymbol",
        "params": { "textDocument": { "uri": URI } } }),
    );
    assert_eq!(r[0]["result"], Value::Null);
}

#[test]
fn huge_positions_saturate_instead_of_wrapping() {
    let mut s = Server::default();
    open(&mut s, "<a/>\n\n<b/>\n\n\n");
    assert!(!request(&mut s, "textDocument/hover", 2, 1).is_null());
    // 2^32 + 2 used to wrap around to line 2.
    let mut out = s.handle(json!({
        "jsonrpc": "2.0", "id": 1, "method": "textDocument/hover",
        "params": { "textDocument": { "uri": URI },
                    "position": { "line": (1u64 << 32) + 2, "character": 1 } },
    }));
    assert_eq!(out.remove(0)["result"], Value::Null);
}

#[test]
fn hover_on_an_inherit_target_spans_the_target() {
    let mut s = Server::default();
    open(&mut s, "<form #x(>1) #y->x />");
    // `x` in `#y->x` is at character 17.
    let h = request(&mut s, "textDocument/hover", 0, 17);
    assert!(
        h["contents"]["value"]
            .as_str()
            .unwrap()
            .starts_with("**`#x`**")
    );
    assert_eq!(
        h["range"],
        json!({ "start": { "line": 0, "character": 17 }, "end": { "line": 0, "character": 18 } })
    );
    // On `#y` itself: `#y`, spanning the whole field.
    let h = request(&mut s, "textDocument/hover", 0, 14);
    assert!(
        h["contents"]["value"]
            .as_str()
            .unwrap()
            .starts_with("**`#y`**")
    );
    assert_eq!(h["range"]["start"]["character"], 13);
}

#[test]
fn unknown_method_is_an_error() {
    let mut s = Server::default();
    let r = s.handle(json!({ "jsonrpc": "2.0", "id": 1, "method": "nope" }));
    assert_eq!(r[0]["error"]["code"], -32601);
}

#[test]
fn diagnostics_are_published() {
    let mut s = Server::default();
    let note = open(&mut s, "<form #lastname->firstname />");
    let diags = note["params"]["diagnostics"].as_array().unwrap();
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0]["severity"], 1);
    assert_eq!(diags[0]["range"]["start"]["character"], 17);
    assert!(
        diags[0]["message"]
            .as_str()
            .unwrap()
            .contains("unknown field `firstname`")
    );

    let fixed = s.handle(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": URI, "version": 2 },
            "contentChanges": [{ "text": "<form #firstname #lastname->firstname />" }],
        },
    }));
    assert_eq!(fixed[0]["params"]["diagnostics"], json!([]));
}

#[test]
fn hover_event_field_and_element() {
    let mut s = Server::default();
    open(
        &mut s,
        "<button @click=\"increment\" @* />\n<form #firstname(>1)->\"trimmed\" #lastname->firstname />",
    );

    let h = request(&mut s, "textDocument/hover", 0, 10);
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(md.contains("Does \"increment\" on click"), "{md}");

    let h = request(&mut s, "textDocument/hover", 0, 28);
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(md.contains("every event"), "{md}");

    let h = request(&mut s, "textDocument/hover", 1, 36);
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(md.contains("follows the same rules as `firstname`"), "{md}");
    assert!(
        md.contains("Effective rules: it must be more than 1"),
        "{md}"
    );

    let h = request(&mut s, "textDocument/hover", 0, 2);
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(md.starts_with("**`<button>`**"), "{md}");
}

#[test]
fn hover_on_a_kept_comment_says_the_implementer_sees_it() {
    let mut s = Server::default();
    open(
        &mut s,
        "<!--! left open:\n  trimming -->\n\n<form:f <!--! in the tag --> @go>\n  <!-- private -->\n  <input />\n</form>",
    );
    let h = request(&mut s, "textDocument/hover", 0, 3);
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(
        md.starts_with("**kept comment: shown to the implementer**"),
        "{md}"
    );
    assert!(md.contains("file-level note"), "{md}");
    assert!(md.contains("> left open: trimming"), "{md}");
    assert_eq!(h["range"]["start"], json!({ "line": 0, "character": 0 }));
    assert_eq!(h["range"]["end"], json!({ "line": 1, "character": 14 }));

    let h = request(&mut s, "textDocument/hover", 3, 12);
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(md.contains("A note on `<form:f>`"), "{md}");
    // An ordinary comment is no kept comment: the element's usual hover.
    let h = request(&mut s, "textDocument/hover", 4, 6);
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(!md.contains("kept comment"), "{md}");
}

#[test]
fn hover_and_completion_on_given_steps() {
    let mut s = Server::default();
    let notes = open(
        &mut s,
        "<form:f #u @go />\n<test:t=f ^\"ada signed up\" ^\"then bob\" #u=\"x\" @go =>shown=\"ok\" />",
    );
    let diags = notes["params"]["diagnostics"].as_array().unwrap();
    assert!(diags.is_empty(), "{diags:?}");
    let h = request(&mut s, "textDocument/hover", 1, 30);
    let md = h["contents"]["value"].as_str().unwrap();
    assert_eq!(
        md,
        "**`^` given step 2 of 2** of test `t` of `f`\n\nBefore the action: then bob."
    );
    assert_eq!(h["range"]["start"], json!({ "line": 1, "character": 27 }));
    assert_eq!(h["range"]["end"], json!({ "line": 1, "character": 38 }));
    // The element itself reads with its steps.
    let h = request(&mut s, "textDocument/hover", 1, 2);
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(
        md.contains("given ada signed up, then bob, and `u` = \"x\""),
        "{md}"
    );

    // Half-typed: no crash, and a snippet after `^`.
    open(&mut s, "<form:f @go />\n<test:t=f ^");
    let items = request(&mut s, "textDocument/completion", 1, 11);
    assert_eq!(items[0]["insertText"], "\"${1:ada signed up}\"");
    assert!(!request(&mut s, "textDocument/hover", 1, 10).is_null());
}

#[test]
fn hover_on_a_checked_value() {
    let mut s = Server::default();
    let src = "<m:add @call />\n<test:t=add @call =>\"saved\" =>total = '1 800' =>=\"x\" />";
    let notes = open(&mut s, src);
    let diags = notes["params"]["diagnostics"].as_array().unwrap();
    // Two values, one unlabelled.
    assert_eq!(diags.len(), 1, "{diags:?}");
    let line = src.lines().nth(1).unwrap();
    let col = line.find("total").unwrap() as u32;
    let h = request(&mut s, "textDocument/hover", 1, col);
    let md = h["contents"]["value"].as_str().unwrap();
    assert_eq!(
        md,
        "**`=>total=\"1 800\"`** checked value of test `t` of `add`\n\nThe test must report \
         what it observed on its `pass` line (`pass t total = …`), and `stoic verify` fails it \
         unless that equals \"1 800\", whitespace between symbols aside. Part of the locked test."
    );
    let start = line.find("=>total").unwrap();
    assert_eq!(
        h["range"]["start"],
        json!({ "line": 1, "character": start })
    );
    assert_eq!(
        h["range"]["end"],
        json!({ "line": 1, "character": line.find(" =>=").unwrap() })
    );
    let h = request(
        &mut s,
        "textDocument/hover",
        1,
        line.find("=>=").unwrap() as u32 + 1,
    );
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(
        md.starts_with("**`=>=\"x\"`** checked value of test `t`"),
        "{md}"
    );
    assert!(md.contains("(`pass t = …`)"), "{md}");
    // A plain expectation still describes the whole test.
    let h = request(
        &mut s,
        "textDocument/hover",
        1,
        line.find("saved").unwrap() as u32,
    );
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(md.starts_with("**`<test>`**"), "{md}");
}

#[test]
fn hover_and_completion_on_typed_examples_and_field_givens() {
    let mut s = Server::default();
    let src = "<cart:c #qty\"whole\"(^\"on a fresh cart\", ^\"add(value)\", >=1, +\"1\", -=-1, +=true) @add />";
    let notes = open(&mut s, src);
    let diags: Vec<&Value> = notes["params"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] != "unchecked-examples")
        .collect();
    assert_eq!(diags.len(), 1, "{diags:?}"); // `+=true` breaks `>= 1`
    let at = |needle: &str| src.find(needle).unwrap() as u32 + 1;
    let hover = |s: &mut Server, col: u32| {
        let h = request(s, "textDocument/hover", 0, col);
        (
            h["contents"]["value"].as_str().unwrap().to_string(),
            h["range"].clone(),
        )
    };

    let (md, range) = hover(&mut s, at("-=-1"));
    assert!(
        md.starts_with("**`-=-1`** example of `#qty`: the number -1 must be rejected (a test)\n\n"),
        "{md}"
    );
    assert!(
        md.contains("Each example is tried given on a fresh cart, add(value)."),
        "{md}"
    );
    assert!(md.contains("a bare one is that value"), "{md}");
    let start = src.find("-=-1").unwrap();
    assert_eq!(range["start"]["character"], start);
    assert_eq!(range["end"]["character"], start + 4);

    let (md, _) = hover(&mut s, at("+\"1\""));
    assert!(
        md.starts_with("**`+\"1\"`** example of `#qty`: the text \"1\" must be accepted"),
        "{md}"
    );
    let (md, _) = hover(&mut s, at("+=true"));
    assert!(
        md.starts_with("**`+=true`** example of `#qty`: the boolean true"),
        "{md}"
    );
    let (md, _) = hover(&mut s, at("^\"add"));
    assert!(
        md.starts_with("**`^` given step 2 of 2** for the examples of `#qty`"),
        "{md}"
    );
    // Elsewhere on the field: the field itself.
    let (md, _) = hover(&mut s, at(">=1"));
    assert!(md.starts_with("**`#qty`**"), "{md}");

    // Half-typed: a snippet after `^` in the arguments, and no crash.
    for half in [
        "<cart #qty(^",
        "<cart #qty(>=1, ^",
        "<cart #qty(+=",
        "<cart #qty(-=1.",
        "<cart #qty(^\"x\", +=",
    ] {
        open(&mut s, half);
        let col = half.len() as u32;
        let items = request(&mut s, "textDocument/completion", 0, col);
        if half.ends_with('^') {
            assert_eq!(items[0]["insertText"], "\"${1:on a fresh cart}\"", "{half}");
        }
        let _ = request(&mut s, "textDocument/hover", 0, col - 1);
    }
    open(&mut s, "<cart #qty(");
    let items = request(&mut s, "textDocument/completion", 0, 11);
    let labels: Vec<&str> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["label"].as_str().unwrap())
        .collect();
    for l in ["+=n", "-=n", "^\"…\"", "+\"…\""] {
        assert!(labels.contains(&l), "{labels:?}");
    }
}

#[test]
fn hover_and_completion_on_an_or_value() {
    let mut s = Server::default();
    let src = "<m:f #d(>=1, |null, +=null, +=1, -=0, +=>=\"saved\", -=>=\"no\") @call />";
    let notes = open(&mut s, src);
    assert_eq!(notes["params"]["diagnostics"], json!([]));
    let col = src.find("|null").unwrap() as u32 + 1;
    let h = request(&mut s, "textDocument/hover", 0, col);
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(
        md.starts_with(
            "**`|null`** on `#d`: it also takes null, whatever its limits say\n\n\
             Field `d` must be at least 1, or null, accepts null and 1, and rejects 0."
        ),
        "{md}"
    );
    open(&mut s, "<m #d(>=1, ");
    let items = request(&mut s, "textDocument/completion", 0, 11);
    let snippets: Vec<&str> = items
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["insertText"].as_str())
        .collect();
    assert!(snippets.contains(&"|${1:null}"), "{snippets:?}");
}

#[test]
fn hover_on_adjacent_elements_picks_the_one_starting_there() {
    let mut s = Server::default();
    open(&mut s, "<button/><card/>");
    let title = |h: Value| {
        let md = h["contents"]["value"].as_str().unwrap().to_string();
        md.lines().next().unwrap().to_string()
    };
    assert_eq!(
        title(request(&mut s, "textDocument/hover", 0, 8)),
        "**`<button>`**"
    );
    // The `<` of `<card` is where `<button/>` ends, too.
    assert_eq!(
        title(request(&mut s, "textDocument/hover", 0, 9)),
        "**`<card>`**"
    );
    // At end of file the cursor still touches the last element.
    assert_eq!(
        title(request(&mut s, "textDocument/hover", 0, 16)),
        "**`<card>`**"
    );
}

#[test]
fn definition_jumps_to_inherited_field() {
    let mut s = Server::default();
    open(&mut s, "<form\n  #firstname(>1)\n  #lastname->firstname />");
    let d = request(&mut s, "textDocument/definition", 2, 16);
    assert_eq!(d["range"]["start"], json!({ "line": 1, "character": 3 }));
}

#[test]
fn completion_offers_events_for_the_tag() {
    let mut s = Server::default();
    open(&mut s, "<button @");
    let items = request(&mut s, "textDocument/completion", 0, 9);
    let labels: Vec<&str> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["label"].as_str().unwrap())
        .collect();
    assert!(labels.contains(&"click") && labels.contains(&"*"));
}

#[test]
fn no_completion_in_strings_or_comments() {
    let mut s = Server::default();
    open(&mut s, "<b @click=\"go <\n<!-- @\n<form #a <!-- ( --> @");
    assert_eq!(request(&mut s, "textDocument/completion", 0, 15), json!([]));
    assert_eq!(request(&mut s, "textDocument/completion", 1, 6), json!([]));
    let items = request(&mut s, "textDocument/completion", 2, 21);
    assert!(labels(&items).contains(&"click"), "{items}");
}

#[test]
fn completion_offers_sibling_fields_after_arrow() {
    let mut s = Server::default();
    open(&mut s, "<form #firstname #email #lastname-> />");
    let items = request(&mut s, "textDocument/completion", 0, 35);
    let labels: Vec<&str> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["label"].as_str().unwrap())
        .collect();
    assert!(labels.contains(&"firstname") && labels.contains(&"email"));
    assert!(!labels.contains(&"lastname"));
}

#[test]
fn symbols_are_nested() {
    let mut s = Server::default();
    open(
        &mut s,
        "<table=\"employees\" #id(sort)>\n  <row* @~hover/>\n</table>",
    );
    let mut r = s.handle(json!({
        "jsonrpc": "2.0", "id": 1, "method": "textDocument/documentSymbol",
        "params": { "textDocument": { "uri": URI } },
    }));
    let syms = r.remove(0)["result"].take();
    assert_eq!(syms[0]["name"], "<table>");
    assert_eq!(syms[0]["detail"], "employees");
    let names: Vec<&str> = syms[0]["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["#id", "<row>"]);
}

// ---------------------------------------------------------------- reuse

const LIB: &str = "file:///virtual/ui/buttons.stoic";
const APP: &str = "file:///virtual/app.stoic";

fn open_uri(server: &mut Server, uri: &str, text: &str) -> Vec<Value> {
    server.handle(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": "stoic", "version": 1, "text": text } },
    }))
}

fn request_uri(server: &mut Server, method: &str, uri: &str, line: u32, character: u32) -> Value {
    let mut out = server.handle(json!({
        "jsonrpc": "2.0", "id": 9, "method": method,
        "params": { "textDocument": { "uri": uri }, "position": { "line": line, "character": character } },
    }));
    out.remove(0)["result"].take()
}

fn diags_for(notes: &[Value], uri: &str) -> Vec<String> {
    notes
        .iter()
        .find(|n| n["params"]["uri"] == uri)
        .map(|n| {
            n["params"]["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d["message"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn uri_path_roundtrip() {
    let p = std::path::Path::new("/Users/me/My Projects/a b.stoic");
    let uri = path_to_uri(p);
    assert_eq!(uri, "file:///Users/me/My%20Projects/a%20b.stoic");
    assert_eq!(uri_to_path(&uri).unwrap(), p);
}

#[test]
fn windows_paths_and_uris_convert_both_ways() {
    // VS Code writes the drive's colon as `%3A`, Neovim leaves it raw.
    for uri in [
        "file:///c%3A/My%20Projects/a.stoic",
        "file:///c:/My%20Projects/a.stoic",
        "file://localhost/c:/My%20Projects/a.stoic",
    ] {
        assert_eq!(
            uri_to_path_on(uri, true).unwrap(),
            r"c:\My Projects\a.stoic",
            "{uri}"
        );
    }
    assert_eq!(
        uri_to_path_on("file://server/share/a.stoic", true).unwrap(),
        r"\\server\share\a.stoic"
    );
    assert_eq!(
        path_to_uri_on(r"C:\My Projects\a.stoic", true),
        "file:///C:/My%20Projects/a.stoic"
    );
    // canonicalize's verbatim form names the same file.
    assert_eq!(
        path_to_uri_on(r"\\?\C:\x\a.stoic", true),
        "file:///C:/x/a.stoic"
    );
    assert_eq!(
        path_to_uri_on(r"\\server\share\a.stoic", true),
        "file://server/share/a.stoic"
    );
    assert_eq!(
        path_to_uri_on(r"\\?\UNC\server\share\a.stoic", true),
        "file://server/share/a.stoic"
    );
    for p in [r"C:\My Projects\(x)\a.stoic", r"\\server\share\a b.stoic"] {
        assert_eq!(uri_to_path_on(&path_to_uri_on(p, true), true).unwrap(), p);
    }
    // Elsewhere a backslash is part of a name, and a colon is escaped.
    assert_eq!(
        path_to_uri_on(r"/tmp/a\b:c", false),
        "file:///tmp/a%5Cb%3Ac"
    );
    assert_eq!(uri_to_path_on("file:///c:/x", false).unwrap(), "/c:/x");
}

#[test]
fn uri_decoding_never_panics() {
    // `%` followed by a multibyte char used to slice inside it.
    assert_eq!(
        uri_to_path("file:///tmp/a%Aé.stoic").unwrap(),
        std::path::Path::new("/tmp/a%Aé.stoic")
    );
    assert_eq!(
        uri_to_path("file:///tmp/%é%").unwrap(),
        std::path::Path::new("/tmp/%é%")
    );
    assert_eq!(
        uri_to_path("file:///tmp/%c3%a9.stoic").unwrap(),
        std::path::Path::new("/tmp/é.stoic")
    );
    // Not UTF-8 once decoded: no path, but no panic either.
    assert_eq!(uri_to_path("file:///tmp/%ff"), None);
}

#[test]
fn reuse_across_open_files() {
    let mut s = Server::default();
    open_uri(
        &mut s,
        APP,
        "<button:share->ui.buttons.like @click=\"share\" />",
    );
    // The library isn't open (or on disk) yet: error at the reference.
    let notes = s.handle(json!({ "jsonrpc": "2.0", "method": "textDocument/didSave",
        "params": { "textDocument": { "uri": APP } } }));
    assert!(diags_for(&notes, APP)[0].contains("can't find `ui/buttons.stoic`"));

    // Opening the library fixes the dependent file's diagnostics too.
    let notes = open_uri(&mut s, LIB, "<button:like @~hover @click=\"like\" />");
    assert_eq!(diags_for(&notes, APP), Vec::<String>::new());

    // Hover on the element shows merged content; on the ref, the base.
    let h = request_uri(&mut s, "textDocument/hover", APP, 0, 2);
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(
        md.contains("A button `share` (like `ui.buttons.like`)"),
        "{md}"
    );
    assert!(md.contains("does \"share\" on click"), "{md}");
    let h = request_uri(&mut s, "textDocument/hover", APP, 0, 20);
    let md = h["contents"]["value"].as_str().unwrap();
    assert!(
        md.contains("from `ui/buttons.stoic`") && md.contains("does \"like\" on click"),
        "{md}"
    );

    // Go to definition lands on the name in the other file.
    let def = request_uri(&mut s, "textDocument/definition", APP, 0, 30);
    assert_eq!(def["uri"], LIB);
    assert_eq!(def["range"]["start"], json!({ "line": 0, "character": 8 }));

    // Renaming it in the (unsaved) library breaks the reference immediately.
    let notes = s.handle(json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": { "textDocument": { "uri": LIB, "version": 2 },
                    "contentChanges": [{ "text": "<button:love />" }] },
    }));
    assert!(
        diags_for(&notes, APP)[0]
            .contains("no element named `like` in ui/buttons.stoic (named elements: love)")
    );
}

#[test]
fn unsaved_edits_are_found_however_the_uri_is_spelled() {
    // Neovim leaves `(` `)` raw; `path_to_uri` would write `%28` `%29`.
    let mut s = Server::default();
    let app = "file:///virtual/(x)/app.stoic";
    let lib = "file:///virtual/(x)/ui/buttons.stoic";
    open_uri(&mut s, app, "<button->ui.buttons.like />");
    let notes = open_uri(&mut s, lib, "<button:like @click=\"like\" />");
    assert_eq!(diags_for(&notes, app), Vec::<String>::new());
    // A change sent with another spelling of the same file updates it, and
    // diagnostics keep going out under the URI it was opened with.
    let notes = s.handle(json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": { "textDocument": { "uri": "file:///virtual/%28x%29/ui/buttons.stoic", "version": 2 },
                    "contentChanges": [{ "text": "<button:love />" }] },
    }));
    assert!(
        notes
            .iter()
            .all(|n| n["params"]["uri"] != "file:///virtual/%28x%29/ui/buttons.stoic")
    );
    assert!(
        diags_for(&notes, app)[0].contains("named elements: love"),
        "{notes:?}"
    );
    assert_eq!(s.docs.len(), 2);
    // Definition answers with the client's spelling.
    s.handle(json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": { "textDocument": { "uri": lib, "version": 3 },
                    "contentChanges": [{ "text": "<button:like />" }] },
    }));
    let def = request_uri(&mut s, "textDocument/definition", app, 0, 22);
    assert_eq!(def["uri"], lib);

    // Windows: `c%3A` vs `C:`, lowercase escapes.
    let mut s = Server::default();
    let app = "file:///c%3a/proj/app.stoic";
    open_uri(&mut s, app, "<button->ui.buttons.like />");
    let notes = open_uri(
        &mut s,
        "file:///C:/proj/ui/buttons.stoic",
        "<button:like />",
    );
    assert_eq!(diags_for(&notes, app), Vec::<String>::new());
}

fn change(server: &mut Server, uri: &str, text: &str) -> Vec<Value> {
    server.handle(json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": { "textDocument": { "uri": uri, "version": 2 },
                    "contentChanges": [{ "text": text }] },
    }))
}

fn published(notes: &[Value]) -> Vec<&str> {
    notes
        .iter()
        .map(|n| n["params"]["uri"].as_str().unwrap())
        .collect()
}

#[test]
fn a_change_republishes_only_its_dependents() {
    let a = "file:///virtual/a.stoic";
    let b = "file:///virtual/b.stoic";
    let c = "file:///virtual/c.stoic";
    let other = "file:///virtual/other.stoic";
    let mut s = Server::default();
    open_uri(&mut s, c, "<button:base @tap />");
    open_uri(&mut s, b, "<button:mid->c.base />");
    open_uri(&mut s, a, "<button->b.mid />");
    open_uri(&mut s, other, "<card/>");
    // Unrelated: just itself.
    assert_eq!(published(&change(&mut s, other, "<card />")), vec![other]);
    // A leaf: itself only (nothing reuses `a`).
    assert_eq!(published(&change(&mut s, a, "<button->b.mid/>")), vec![a]);
    // `c` is reused by `b`, and through it by `a`.
    let notes = change(&mut s, c, "<button:other />");
    assert_eq!(published(&notes), vec![c, a, b]);
    assert!(
        diags_for(&notes, a)[0].contains("no element named `base`"),
        "{notes:?}"
    );
    // Closing `c` clears it and refreshes the same dependents.
    let notes = s.handle(json!({ "jsonrpc": "2.0", "method": "textDocument/didClose",
        "params": { "textDocument": { "uri": c } } }));
    assert_eq!(published(&notes), vec![c, a, b]);
}

#[test]
fn dependents_are_found_through_files_that_are_not_open() {
    let dir = std::env::temp_dir().join(format!("stoic-lsp-deps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("mid.stoic"), "<button:mid->leaf.base />").unwrap();
    let uri = |name: &str| path_to_uri(&dir.join(name));
    let (a, leaf) = (uri("a.stoic"), uri("leaf.stoic"));
    let mut s = Server::default();
    open_uri(&mut s, &leaf, "<button:base />");
    let notes = open_uri(&mut s, &a, "<button->mid.mid />");
    assert_eq!(diags_for(&notes, &a), Vec::<String>::new());
    // `a` → mid.stoic (on disk only) → leaf.stoic (unsaved edit).
    let notes = change(&mut s, &leaf, "<button:gone />");
    assert_eq!(published(&notes), vec![leaf.as_str(), a.as_str()]);
    assert!(!diags_for(&notes, &a).is_empty(), "{notes:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn untitled_documents_resolve_from_the_workspace_root() {
    const UNTITLED: &str = "untitled:Untitled-1";
    for params in [
        json!({ "rootUri": "file:///virtual/ws" }),
        json!({ "workspaceFolders": [{ "uri": "file:///virtual/ws", "name": "ws" }] }),
    ] {
        let mut s = Server::default();
        s.handle(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params }));
        open_uri(
            &mut s,
            "file:///virtual/ws/ui/buttons.stoic",
            "<button:like @click=\"like\" />",
        );
        let notes = open_uri(&mut s, UNTITLED, "<button->ui.buttons.like />");
        assert_eq!(diags_for(&notes, UNTITLED), Vec::<String>::new());
        let h = request_uri(&mut s, "textDocument/hover", UNTITLED, 0, 12);
        let md = h["contents"]["value"].as_str().unwrap();
        assert!(md.contains("does \"like\" on click"), "{md}");
    }
}

#[test]
fn untitled_documents_without_a_root_skip_other_files() {
    const UNTITLED: &str = "untitled:Untitled-1";
    let mut s = Server::default();
    s.handle(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }));
    // `tests/fixtures/button.stoic` exists under the server's cwd, but
    // mustn't be used.
    let notes = open_uri(
        &mut s,
        UNTITLED,
        "<button:a/><button->a /><button->tests.fixtures.button.x />",
    );
    let diags = diags_for(&notes, UNTITLED);
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert!(
        diags[0].contains("save the file to resolve references to other files"),
        "{diags:?}"
    );
    let h = request_uri(&mut s, "textDocument/hover", UNTITLED, 0, 40);
    assert_eq!(h, Value::Null);
    // Completion after `->` offers this file's names, not the cwd's files.
    let items = request_uri(&mut s, "textDocument/completion", UNTITLED, 0, 20);
    assert_eq!(labels(&items), vec!["a"]);
}

#[test]
fn completion_after_element_arrow() {
    let mut s = Server::default();
    open_uri(&mut s, LIB, "<button:like/><button:close/>");
    open_uri(&mut s, APP, "<card:a/>\n<button->ui.buttons. />");
    let items = request_uri(&mut s, "textDocument/completion", APP, 1, 20);
    let labels: Vec<&str> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, vec!["like", "close"]);
    let items = request_uri(&mut s, "textDocument/completion", APP, 1, 9);
    let labels: Vec<&str> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["label"].as_str().unwrap())
        .collect();
    assert!(labels.contains(&"a"), "{labels:?}");
}

fn labels(items: &Value) -> Vec<&str> {
    items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["label"].as_str().unwrap())
        .collect()
}

#[test]
fn completion_after_removal_markers() {
    let mut s = Server::default();
    let src = "<service:api #image #database #cpu @deploy @crash @* />\n\
               <service:worker->api #-cpu #image #-  @-  />\n\
               <plain #-  />";
    open(&mut s, src);
    // Fields: not `cpu` (already removed) or `image` (written here).
    let items = request(&mut s, "textDocument/completion", 1, 36);
    assert_eq!(labels(&items), vec!["database"]);
    let items = request(&mut s, "textDocument/completion", 1, 40);
    assert_eq!(labels(&items), vec!["deploy", "crash", "*"]);
    // Without `->` there's nothing to remove.
    let items = request(&mut s, "textDocument/completion", 2, 9);
    assert_eq!(labels(&items), Vec::<&str>::new());
}

#[test]
fn completion_after_removal_in_other_file() {
    let mut s = Server::default();
    open_uri(
        &mut s,
        LIB,
        "<button:base @tap #size /><button:like->base #-size #count />",
    );
    open_uri(&mut s, APP, "<button->ui.buttons.like #- />");
    // The base as resolved: `like` already dropped `size`.
    let items = request_uri(&mut s, "textDocument/completion", APP, 0, 27);
    assert_eq!(labels(&items), vec!["count"]);
    assert_eq!(
        items[0]["detail"],
        "remove the field inherited from `ui.buttons.like`"
    );
}

#[test]
fn diagnostics_publish_their_code() {
    let mut s = Server::default();
    s.handle(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }));
    let notes = open_uri(
        &mut s,
        APP,
        "<button:share->ui.buttons.like />\n<x #a(>5, <2) />",
    );
    let diags = notes.iter().find(|n| n["params"]["uri"] == APP).unwrap()["params"]["diagnostics"]
        .as_array()
        .unwrap()
        .clone();
    let codes: Vec<&str> = diags
        .iter()
        .map(|d| d["code"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(
        codes,
        vec!["missing-file", "contradictory-limits"],
        "{diags:?}"
    );
    // The wording is unchanged.
    assert!(
        diags[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("can't find `ui/buttons.stoic`"),
        "{diags:?}"
    );
}

#[test]
fn untitled_documents_drop_missing_files_by_code_not_wording() {
    const UNTITLED: &str = "untitled:Untitled-2";
    let mut s = Server::default();
    s.handle(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }));
    // A test bound to another file is dropped too: its "can't find" comes
    // from the test checks, not from reuse.
    let notes = open_uri(
        &mut s,
        UNTITLED,
        "<button:a @go/><test:t=other.x @go =>\"y\" /><button->lib.b />",
    );
    let diags = diags_for(&notes, UNTITLED);
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert!(diags[0].contains("`lib.stoic` isn't resolved"), "{diags:?}");
}

fn queued(msgs: Vec<Value>) -> VecDeque<Frame> {
    msgs.into_iter().map(Frame::Message).collect()
}

fn edit_at(uri: &str, version: u64, text: &str) -> Value {
    json!({ "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": { "textDocument": { "uri": uri, "version": version },
            "contentChanges": [{ "range": { "start": { "line": 0, "character": 0 },
                "end": { "line": 0, "character": 0 } }, "text": text }] } })
}

#[test]
fn queued_changes_to_one_document_are_folded_into_one() {
    let other = "file:///other.stoic";
    let mut queue = queued(vec![
        edit_at(URI, 3, "b"),
        edit_at(URI, 4, "c"),
        edit_at(other, 9, "x"),
        edit_at(URI, 5, "d"),
    ]);
    let msg = coalesce_changes(edit_at(URI, 2, "a"), &mut queue);
    let texts: Vec<&str> = msg["params"]["contentChanges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["text"].as_str().unwrap())
        .collect();
    // Only the run before another document's change: order is kept.
    assert_eq!(texts, ["a", "b", "c"]);
    assert_eq!(msg["params"]["textDocument"]["version"], 4);
    assert_eq!(queue.len(), 2);

    // Applied together, they're the same as one at a time.
    let mut together = Server::default();
    open(&mut together, "<z @go />");
    together.handle(msg);
    let mut apart = Server::default();
    open(&mut apart, "<z @go />");
    for (v, t) in [(2, "a"), (3, "b"), (4, "c")] {
        apart.handle(edit_at(URI, v, t));
    }
    let key = DocKey::of_uri(URI);
    assert_eq!(together.docs[&key].text, "cba<z @go />");
    assert_eq!(together.docs[&key].text, apart.docs[&key].text);
    assert_eq!(together.docs[&key].lines, apart.docs[&key].lines);
}

#[test]
fn a_request_cancelled_in_the_queue_is_answered_without_running() {
    let cancel = |id: Value| json!({ "jsonrpc": "2.0", "method": "$/cancelRequest", "params": { "id": id } });
    let hover =
        json!({ "jsonrpc": "2.0", "id": "h1", "method": "textDocument/hover", "params": {} });
    let mut queue = queued(vec![cancel(json!(7)), cancel(json!("h1"))]);
    let reply = cancelled(&hover, &mut queue).expect("cancelled");
    assert_eq!(reply["id"], "h1");
    assert_eq!(reply["error"]["code"], -32800);
    // The cancel is used up; the other stays (and later does nothing).
    assert_eq!(queue.len(), 1);
    let other = json!({ "jsonrpc": "2.0", "id": 8, "method": "textDocument/hover", "params": {} });
    assert!(cancelled(&other, &mut queue).is_none());
    let mut server = Server::default();
    assert!(server.handle(cancel(json!(7))).is_empty());
}

#[test]
fn diagnostics_carry_the_version_they_were_computed_from() {
    let mut server = Server::default();
    let note = open(&mut server, "<a @go />");
    assert_eq!(note["params"]["version"], 1);
    let out = server.handle(edit_at(URI, 7, "<b @go />\n"));
    assert_eq!(out[0]["params"]["version"], 7);
}

#[test]
fn a_whole_frame_in_the_buffer_is_ready_and_a_partial_one_is_not() {
    let ready = |input: &[u8]| {
        let mut f = Framer::new(std::io::BufReader::new(input));
        f.next_frame().unwrap();
        f.buffered()
    };
    assert!(ready(format!("{PING}{PING}").as_bytes()));
    assert!(!ready(PING.as_bytes()));
    assert!(!ready(
        format!("{PING}Content-Length: 14\r\n\r\n{{\"id\"").as_bytes()
    ));
    assert!(!ready(format!("{PING}Content-Length: 14").as_bytes()));
}
