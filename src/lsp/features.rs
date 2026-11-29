//! Editor features. They work on the document as the server keeps it:
//! parsed once per change, and analyzed once per version (see [`Doc`]).

use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};

use super::text::{Index, push_str};
use crate::ast::{self, ArgKind, EventName, Ref, RemovalKind, Transform};
use crate::events;
use crate::lexer::{is_ident_char, is_ident_start};
use crate::parser::parse;
use crate::render::{prose, spec};
use crate::resolve::{Loader, find_named, names};
use crate::sema::{Element, analyze_in};
use crate::span::Span;

/// The document a request is about, and how to reach other files.
pub struct Doc<'a> {
    pub text: &'a str,
    /// Positions in `text`, in the encoding the client agreed to.
    pub index: &'a Index<'a>,
    /// `text`, parsed.
    pub ast: &'a ast::Document,
    /// Its elements, analyzed once per change and kept.
    pub analysis: &'a dyn Fn() -> Rc<Vec<Element>>,
    pub offset: usize,
    pub uri: &'a str,
    pub path: Option<PathBuf>,
    pub loader: &'a dyn Loader,
    /// The URI for another file (as the client spelled it, if it's open).
    pub uri_of: &'a dyn Fn(&Path) -> String,
}

impl Doc<'_> {
    fn elements(&self) -> Rc<Vec<Element>> {
        (self.analysis)()
    }

    /// Folder that `->file.name` references resolve against.
    fn dir(&self) -> PathBuf {
        self.path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// Where a reference points: (file path, or None for this file; its text).
    fn target(&self, r: &Ref) -> Option<(Option<PathBuf>, String)> {
        match r.file() {
            None => Some((None, self.text.to_string())),
            Some(rel) => {
                let path = self.dir().join(rel);
                let text = self.loader.load(&path)?;
                Some((Some(path), text))
            }
        }
    }
}

impl Doc<'_> {
    /// The resolved element a `->ref` points at (here or in another file).
    fn base_element(&self, r: &Ref) -> Option<Element> {
        let (path, text) = self.target(r)?;
        let (doc, _) = parse(&text);
        let origin = path.or_else(|| self.path.clone());
        let els = analyze_in(&doc, origin.as_deref(), self.loader).0;
        find_element(&els, r.name()).cloned()
    }
}

/// Find an element by name in the resolved tree.
fn find_element<'e>(els: &'e [Element], name: &str) -> Option<&'e Element> {
    for e in els {
        if e.name.as_deref() == Some(name) {
            return Some(e);
        }
        if let Some(hit) = find_element(&e.children, name) {
            return Some(hit);
        }
    }
    None
}

/// The innermost AST node whose span contains `offset`, paired with its
/// resolved element and its parent element.
fn locate<'a>(
    nodes: &'a [ast::Node],
    elements: &'a [Element],
    offset: usize,
    parent: Option<&'a Element>,
) -> Option<(&'a ast::Node, &'a Element, Option<&'a Element>)> {
    let i = pick(nodes, offset)?;
    let (n, e) = (&nodes[i], elements.get(i)?);
    locate(&n.children, &e.children, offset, Some(e)).or(Some((n, e, parent)))
}

/// Which sibling the cursor is on. Spans touch (`<a/><b/>`: offset 4 is both
/// the end of `<a>` and the start of `<b>`), so prefer the node the offset is
/// strictly inside, and only fall back to the end-inclusive match when the
/// cursor sits right after a node (at end of file or before whitespace).
fn pick(nodes: &[ast::Node], offset: usize) -> Option<usize> {
    nodes
        .iter()
        .position(|n| n.span.start <= offset && offset < n.span.end)
        .or_else(|| nodes.iter().position(|n| n.span.contains(offset)))
}

fn markdown(value: String, index: &Index, span: Span) -> Value {
    json!({ "contents": { "kind": "markdown", "value": value }, "range": index.range(span) })
}

/// The kept comment at `offset`, and the element it belongs to (`None`: the
/// file).
fn kept_comment_at(
    doc: &ast::Document,
    offset: usize,
) -> Option<(&ast::Comment, Option<&ast::Node>)> {
    fn walk(nodes: &[ast::Node], offset: usize) -> Option<(&ast::Comment, &ast::Node)> {
        nodes.iter().find_map(|n| {
            n.comments
                .iter()
                .find(|c| c.span.start <= offset && offset < c.span.end)
                .map(|c| (c, n))
                .or_else(|| walk(&n.children, offset))
        })
    }
    doc.comments
        .iter()
        .find(|c| c.span.start <= offset && offset < c.span.end)
        .map(|c| (c, None))
        .or_else(|| walk(&doc.nodes, offset).map(|(c, n)| (c, Some(n))))
}

pub fn hover(d: &Doc) -> Value {
    let offset = d.offset;
    let doc = d.ast;
    let index = d.index;

    // `<!--! … -->`: say who sees it, and where it lands.
    if let Some((c, owner)) = kept_comment_at(doc, offset) {
        let place = match owner {
            Some(n) => {
                let name = n.name.as_ref().map(|i| format!(":{}", i.name));
                format!(
                    "A note on `<{}{}>`, shown with it in the brief, the prose and the spec.",
                    n.tag.name,
                    name.unwrap_or_default()
                )
            }
            None => "A file-level note, listed under Notes in the brief.".to_string(),
        };
        let md = format!(
            "**kept comment: shown to the implementer**\n\n{place} Not part of any test.\n\n> {}",
            prose::collapse(&c.text)
        );
        return markdown(md, index, c.span);
    }

    let elements = d.elements();
    let Some((node, el, parent)) = locate(&doc.nodes, &elements, offset, None) else {
        return Value::Null;
    };

    // The `->ref` of a reused element: describe what it points at.
    if let Some(r) = &node.base
        && r.span.contains(offset)
    {
        let Some(base) = d.base_element(r) else {
            return Value::Null;
        };
        let mut sentences = Vec::new();
        prose::element(&base, None, &mut sentences);
        let from = r.file().map(|f| format!(" from `{f}`")).unwrap_or_default();
        let md = format!("**`{}`**{from}\n\n{}", r.text(), sentences.join(" "));
        return markdown(md, index, r.span);
    }

    // An event?
    for e in &node.events {
        if !e.span.contains(offset) {
            continue;
        }
        let name = match &e.name {
            EventName::Named(id) => id.name.as_str(),
            EventName::All(_) => "*",
        };
        let Some(ev) = el.events.iter().find(|x| x.name == name) else {
            return Value::Null;
        };
        let title = if name == "*" {
            format!("**`@*`** on `<{}>`: every event", node.tag.name)
        } else {
            format!("**`@{name}`** on `<{}>`", node.tag.name)
        };
        let md = format!("{title}\n\n{}.", capitalize(&prose::event(ev)));
        return markdown(md, index, e.span);
    }

    // A given step: where it falls among the test's steps.
    if let Some(i) = node.givens.iter().position(|g| g.span.contains(offset)) {
        let g = &node.givens[i];
        let of = match (&el.name, &el.binding) {
            (Some(n), Some(t)) => format!(" of test `{n}` of `{t}`"),
            (Some(n), None) => format!(" of test `{n}`"),
            _ => String::new(),
        };
        let md = format!(
            "**`^` given step {} of {}**{of}\n\nBefore the action: {}.",
            i + 1,
            node.givens.len(),
            g.text
        );
        return markdown(md, index, g.span);
    }

    // A checked value: what the test must report, and how it's compared.
    if let Some(x) = node
        .expects
        .iter()
        .find(|x| x.exact && x.span.contains(offset))
    {
        let id = el.name.as_deref().unwrap_or("ID");
        let of = el
            .binding
            .as_ref()
            .map(|t| format!(" of `{t}`"))
            .unwrap_or_default();
        let label = x.label.as_ref().map(|l| l.name.as_str());
        let written = format!("=>{}={}", label.unwrap_or(""), crate::fmt::quote(&x.text));
        let reported = match label {
            Some(l) => format!("{id} {l}"),
            None => id.to_string(),
        };
        let md = format!(
            "**`{written}`** checked value of test `{id}`{of}\n\n\
             The test must report what it observed on its `pass` line \
             (`pass {reported} = …`), and `stoic verify` fails it unless that \
             equals {:?}, whitespace between symbols aside. Part of the locked test.",
            x.text
        );
        return markdown(md, index, x.span);
    }

    // A field, or a `->target` inside one?
    for f in &node.fields {
        if !f.span.contains(offset) {
            continue;
        }
        // On `->x` in `#y->x`: describe `x`, and highlight `x`, not `#y`.
        let (name, span) = match &f.transform {
            Some(Transform::Inherit(t)) if t.span.contains(offset) => (&t.name, t.span),
            _ => (&f.name.name, f.span),
        };
        let Some(field) = el.fields.iter().find(|x| &x.name == name) else {
            return Value::Null;
        };
        // On one of its examples or given steps: say what that one is first.
        if let Some(a) = f.args.iter().find(|a| a.span.contains(offset))
            && let Some(title) = arg_title(f, a)
        {
            let md = format!("{title}\n\n{}", prose::field(field, el));
            return markdown(md, index, a.span);
        }
        let mut md = format!("**`#{}`**\n\n{}", field.name, prose::field(field, el));
        if field.inherits.is_some() {
            let effective = prose::props_clauses(&field.resolved, prose::actions_target(el));
            if !effective.is_empty() {
                md.push_str(&format!(
                    "\n\nEffective rules: it {}.",
                    prose::join_clauses(&effective)
                ));
            }
        }
        return markdown(md, index, span);
    }

    // Otherwise the element itself: describe its whole subtree.
    let mut sentences = Vec::new();
    prose::element(el, parent, &mut sentences);
    let md = format!(
        "**`<{}>`**\n\n{}\n\n---\n\n```\n{}```",
        node.tag.name,
        sentences.join(" "),
        spec::render(std::slice::from_ref(el), &[])
    );
    markdown(md, index, node.open_span)
}

/// The heading for hovering argument `a` of field `f`, when it's an example
/// (`+"1"`, `-=1.5`) or a given step (`^"on a fresh cart"`).
fn arg_title(f: &ast::Field, a: &ast::Arg) -> Option<String> {
    let name = &f.name.name;
    match &a.kind {
        ArgKind::Example {
            accepted,
            value,
            literal,
            reports,
        } => {
            let (sign, what) = if *literal {
                let kind = match value.as_str() {
                    "true" | "false" => "the boolean",
                    "null" => "the value",
                    _ => "the number",
                };
                ("=", format!("{kind} {value}"))
            } else {
                ("", format!("the text {value:?}"))
            };
            let written = if *literal {
                value.clone()
            } else {
                format!("{value:?}")
            };
            let (mark, verb) = if *accepted {
                ('+', "accepted")
            } else {
                ('-', "rejected")
            };
            let reported = match reports {
                Some(r) => format!(
                    "; it reports exactly {r:?}, which its test reports back and verify compares"
                ),
                None => String::new(),
            };
            Some(format!(
                "**`{mark}{sign}{written}`** example of `#{name}`: {what} must be {verb} (a test){reported}"
            ))
        }
        ArgKind::Verdict { accepted, value } => {
            let (mark, which) = if *accepted {
                ('+', "accepted")
            } else {
                ('-', "rejected")
            };
            Some(format!(
                "**`{mark}=>={}`** on `#{name}`: what each {which} example reports, unless it says its own. \
                 Each one's test reports what it observed (`pass ID = …`), and `stoic verify` fails it \
                 unless that equals {value:?}",
                crate::fmt::quote(value)
            ))
        }
        ArgKind::Or(value) => Some(format!(
            "**`|{value}`** on `#{name}`: it also takes {value}, whatever its limits say"
        )),
        ArgKind::Given(_) => {
            let steps: Vec<&ast::Arg> = f
                .args
                .iter()
                .filter(|x| matches!(x.kind, ArgKind::Given(_)))
                .collect();
            let i = steps.iter().position(|x| x.span == a.span)? + 1;
            Some(format!(
                "**`^` given step {i} of {}** for the examples of `#{name}`: each one is tried after it",
                steps.len()
            ))
        }
        _ => None,
    }
}

enum Hit<'a> {
    /// `#lastname->firstname`
    Field(&'a ast::Node, &'a ast::Ident),
    /// `<button->buttons.like>`
    Element(&'a Ref),
}

pub fn definition(d: &Doc) -> Value {
    let doc = d.ast;
    fn walk(nodes: &[ast::Node], offset: usize) -> Option<Hit<'_>> {
        if let Some(n) = pick(nodes, offset).map(|i| &nodes[i]) {
            if let Some(hit) = walk(&n.children, offset) {
                return Some(hit);
            }
            if let Some(r) = &n.base
                && r.span.contains(offset)
            {
                return Some(Hit::Element(r));
            }
            for f in &n.fields {
                if let Some(Transform::Inherit(t)) = &f.transform
                    && t.span.contains(offset)
                {
                    return Some(Hit::Field(n, t));
                }
            }
        }
        None
    }
    match walk(&doc.nodes, d.offset) {
        Some(Hit::Field(node, target)) => {
            match node.fields.iter().find(|f| f.name.name == target.name) {
                Some(f) => {
                    json!({ "uri": d.uri, "range": d.index.range(f.name.span) })
                }
                None => Value::Null,
            }
        }
        Some(Hit::Element(r)) => {
            let Some((path, ttext)) = d.target(r) else {
                return Value::Null;
            };
            let (tdoc, _) = parse(&ttext);
            let Some(name) = find_named(&tdoc.nodes, r.name()).and_then(|n| n.name.as_ref()) else {
                return Value::Null;
            };
            let uri = path
                .as_deref()
                .map(d.uri_of)
                .unwrap_or_else(|| d.uri.to_string());
            json!({ "uri": uri, "range": Index::new(&ttext, d.index.encoding()).range(name.span) })
        }
        None => Value::Null,
    }
}

/// The document's symbols, as JSON text: an element (with its fields,
/// events and child elements as children), each field and each event.
/// Written straight to text: a big file has tens of thousands of them.
pub fn symbols(d: &Doc) -> String {
    /// One symbol, up to (not including) its closing brace.
    fn open(out: &mut String, index: &Index, name: &str, kind: u8, range: Span, sel: Span) {
        out.push_str(r#"{"name":"#);
        push_str(out, name);
        out.push_str(&format!(r#","kind":{kind},"range":"#));
        index.push_range(out, range);
        out.push_str(r#","selectionRange":"#);
        index.push_range(out, sel);
    }
    fn detail(out: &mut String, text: &str) {
        out.push_str(r#","detail":"#);
        push_str(out, text);
    }
    fn node(out: &mut String, n: &ast::Node, index: &Index) {
        let name = match &n.name {
            Some(i) => format!("<{}:{}>", n.tag.name, i.name),
            None => format!("<{}>", n.tag.name),
        };
        open(out, index, &name, 5, n.span, n.tag.span); // Class
        if let Some((b, _)) = &n.binding {
            detail(out, b);
        }
        out.push_str(r#","children":["#);
        let mut first = true;
        let mut comma = |out: &mut String| {
            if !std::mem::take(&mut first) {
                out.push(',');
            }
        };
        for f in &n.fields {
            comma(out);
            open(
                out,
                index,
                &format!("#{}", f.name.name),
                8,
                f.span,
                f.name.span,
            ); // Field
            out.push('}');
        }
        for e in &n.events {
            let (name, sel) = match &e.name {
                EventName::Named(id) => (format!("@{}", id.name), id.span),
                EventName::All(s) => ("@*".to_string(), *s),
            };
            comma(out);
            open(out, index, &name, 24, e.span, sel); // Event
            if let Some((h, _)) = &e.handler {
                detail(out, h);
            }
            out.push('}');
        }
        for c in &n.children {
            comma(out);
            node(out, c, index);
        }
        out.push_str("]}");
    }
    let mut out = String::with_capacity(d.text.len() * 4);
    out.push('[');
    for (i, n) in d.ast.nodes.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        node(&mut out, n, d.index);
    }
    out.push(']');
    out
}

// ---------------------------------------------------------------- completion

#[derive(Debug, PartialEq)]
enum Ctx {
    Tag,
    CloseTag,
    Event,
    Arg,
    Action,
    Transform(String),
    /// `<button:share->ui.buttons.` — the dotted parts typed so far.
    ElementRef(Vec<String>),
    /// `#-` / `@-` in a tag with `->base`: what the base has to remove.
    Removal(RemovalKind),
    /// `^`: a given step, in quotes.
    Given,
    /// `^` inside a field's `( )`: how each of its examples is tried.
    FieldGiven,
    None,
}

/// `<tag(:name)?->a.b.` → `Some(["a", "b"])`; `None` if not in a tag's `->`.
fn element_ref_prefix(tail: &str) -> Option<Vec<String>> {
    let rest = tail.strip_prefix('<')?;
    let tag_end = rest.find(|c: char| !is_ident_char(c))?;
    let mut rest = &rest[tag_end..];
    if let Some(r) = rest.strip_prefix(':') {
        let end = r.find(|c: char| !is_ident_char(c))?;
        rest = &r[end..];
    }
    let typed = rest.strip_prefix("->")?;
    if !typed
        .chars()
        .all(|c| is_ident_char(c) || matches!(c, '.' | '-' | '"' | ' '))
    {
        return None;
    }
    let mut parts: Vec<String> = split_ref(typed);
    parts.pop(); // the word being typed
    Some(parts)
}

/// Split `a."b c".d` on dots outside quotes, unquoting the parts.
fn split_ref(typed: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut quoted = false;
    for c in typed.chars() {
        match c {
            '"' => quoted = !quoted,
            '.' if !quoted => parts.push(String::new()),
            c => parts.last_mut().expect("non-empty").push(c),
        }
    }
    parts
}

/// How a file or folder name is written in a reference.
fn ref_word(name: &str) -> String {
    let plain = !name.starts_with('-')
        && !name.ends_with('-')
        && name.chars().all(|c| is_ident_char(c) || c == '-');
    if plain {
        name.to_string()
    } else {
        format!("{name:?}")
    }
}

/// `before` with the contents of comments and strings blanked out (same byte
/// offsets, quotes kept), and whether the text ends inside one of them.
fn mask(before: &str) -> (String, bool) {
    #[derive(PartialEq)]
    enum In {
        Code,
        Comment,
        Str(u8),
    }
    let bytes = before.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut state = In::Code;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match state {
            In::Code if bytes[i..].starts_with(b"<!--") => {
                out.extend_from_slice(b"    ");
                state = In::Comment;
                i += 4;
                continue;
            }
            In::Code => {
                if b == b'"' || b == b'\'' {
                    state = In::Str(b);
                }
                out.push(b);
            }
            In::Comment if bytes[i..].starts_with(b"-->") => {
                out.extend_from_slice(b"   ");
                state = In::Code;
                i += 3;
                continue;
            }
            In::Comment => out.push(if b == b'\n' { b'\n' } else { b' ' }),
            // Strings don't span lines (as in the lexer).
            In::Str(_) if b == b'\n' => {
                out.push(b);
                state = In::Code;
            }
            In::Str(_) if b == b'\\' && i + 1 < bytes.len() && bytes[i + 1] != b'\n' => {
                // Blank the backslash and the whole escaped char.
                let n = before[i + 1..].chars().next().map_or(1, char::len_utf8);
                out.extend(std::iter::repeat_n(b' ', 1 + n));
                i += 1 + n;
                continue;
            }
            In::Str(q) => {
                if b == q {
                    state = In::Code;
                    out.push(b);
                } else {
                    out.push(b' ');
                }
            }
        }
        i += 1;
    }
    // Only ASCII was swapped in, always for whole chars.
    let masked = String::from_utf8(out).expect("masking keeps UTF-8 valid");
    (masked, state != In::Code)
}

/// Work out what's being typed from the text before the cursor.
fn context(before: &str) -> Ctx {
    // Nothing to offer inside a comment or a string, and their contents
    // (`<!-- ( -->`, `"go <"`) mustn't look like tags or parens.
    let (masked, inside) = mask(before);
    if inside {
        return Ctx::None;
    }
    let word_start = before
        .rfind(|c: char| !is_ident_char(c))
        .map_or(0, |i| i + before[i..].chars().next().unwrap().len_utf8());
    let head = &masked[..word_start];

    // Inside `#field( ... )` or `[ ... ]`? Only look within the current tag.
    let tag_start = last_tag_open(&masked).unwrap_or(0);
    let tail = &masked[tag_start..];
    let in_parens = tail.rfind('(') > tail.rfind(')');
    if in_parens {
        if head.trim_end().ends_with('^') {
            return Ctx::FieldGiven;
        }
        if !head.trim_end().ends_with(['(', ',', '[']) {
            return Ctx::None; // mid-rule, e.g. `<=3`
        }
        return if tail.rfind('[') > tail.rfind(']') {
            Ctx::Action
        } else {
            Ctx::Arg
        };
    }

    if head.ends_with("</") {
        return Ctx::CloseTag;
    }
    if head.ends_with('<') {
        return Ctx::Tag;
    }
    // Quoted parts (`->"my ui".`) are read from the real text.
    if let Some(prefix) = element_ref_prefix(&before[tag_start..]) {
        return Ctx::ElementRef(prefix);
    }
    if head.ends_with("->") {
        return Ctx::Transform(current_tag(&masked).unwrap_or_default());
    }
    // `@-crash` removes; `@~-hover` (slow animation) doesn't.
    if head.ends_with("#-") {
        return Ctx::Removal(RemovalKind::Field);
    }
    if head.ends_with("@-") {
        return Ctx::Removal(RemovalKind::Event);
    }
    if head.ends_with('^') {
        return Ctx::Given;
    }
    if head.trim_end_matches(['&', '~', '+', '-']).ends_with('@') {
        return Ctx::Event;
    }
    Ctx::None
}

/// Byte offset of the last `<tag` opening (not `</` or `<=`).
fn last_tag_open(before: &str) -> Option<usize> {
    before
        .char_indices()
        .filter(|&(i, c)| c == '<' && before[i + 1..].chars().next().is_some_and(is_ident_start))
        .map(|(i, _)| i)
        .next_back()
}

fn current_tag(before: &str) -> Option<String> {
    let i = last_tag_open(before)?;
    Some(
        before[i + 1..]
            .chars()
            .take_while(|c| is_ident_char(*c))
            .collect(),
    )
}

fn item(label: &str, kind: u32, detail: &str, insert: Option<&str>) -> Value {
    let mut v = json!({ "label": label, "kind": kind, "detail": detail });
    if let Some(snippet) = insert {
        v["insertText"] = json!(snippet);
        v["insertTextFormat"] = json!(2);
    }
    v
}

pub fn completion(d: &Doc) -> Value {
    let (text, offset) = (d.text, d.offset);
    let offset = (0..=offset.min(text.len()))
        .rev()
        .find(|i| text.is_char_boundary(*i))
        .unwrap_or(0);
    let before = &text[..offset];
    let items: Vec<Value> = match context(before) {
        Ctx::Tag => events::TAGS
            .iter()
            .map(|t| item(t, 7, "element", None))
            .collect(),
        Ctx::ElementRef(prefix) => element_ref_items(d, &prefix),
        Ctx::CloseTag => {
            let doc = d.ast;
            let elements = d.elements();
            match locate(&doc.nodes, &elements, offset, None) {
                Some((n, _, _)) => vec![item(
                    &n.tag.name,
                    7,
                    "close element",
                    Some(&format!("{}>", n.tag.name)),
                )],
                None => vec![],
            }
        }
        Ctx::Event => {
            // Suggestions only: any name is accepted and passed through.
            let mut out: Vec<Value> = events::COMMON_EVENTS
                .iter()
                .map(|e| item(e, 23, "event (any name works)", None))
                .collect();
            out.push(item("*", 14, "every event", None));
            out
        }
        Ctx::Arg => {
            let mut out: Vec<Value> = events::COMMON_CAPABILITIES
                .iter()
                .map(|c| item(c, 14, "capability (any word works)", None))
                .collect();
            out.push(item(
                "[actions]",
                15,
                "row actions",
                Some("[${1:add}, ${2:remove}, ${3:update}]"),
            ));
            for (label, detail, snip) in [
                (">n", "more than n", ">${1:1}"),
                (">=n", "at least n", ">=${1:1}"),
                ("<n", "less than n", "<${1:32}"),
                ("<=n", "at most n", "<=${1:32}"),
                ("=n", "exactly n", "=${1:8}"),
                ("!\"…\"", "must not contain", "!\"${1: }\""),
                (
                    "+\"…\"",
                    "example text that must be accepted (a test)",
                    "+\"${1}\"",
                ),
                (
                    "-\"…\"",
                    "example text that must be rejected (a test)",
                    "-\"${1}\"",
                ),
                (
                    "+=n",
                    "example value that must be accepted (a test)",
                    "+=${1:1}",
                ),
                (
                    "-=n",
                    "example value that must be rejected (a test)",
                    "-=${1:-1}",
                ),
                (
                    "+=>=\"…\"",
                    "what each accepted example reports (a checked value)",
                    "+=>=\"${1:{ ok: true \\}}\"",
                ),
                (
                    "-=>=\"…\"",
                    "what each rejected example reports (a checked value)",
                    "-=>=\"${1:{ ok: false \\}}\"",
                ),
                (
                    "|null",
                    "also takes this value, whatever the limits say",
                    "|${1:null}",
                ),
                (
                    "^\"…\"",
                    "how each example is tried, a step in words",
                    "^\"${1:on a fresh cart}\"",
                ),
            ] {
                out.push(item(label, 15, detail, Some(snip)));
            }
            for f in events::FORMATS {
                out.push(item(
                    &format!("\"{f}\""),
                    12,
                    &format!("must match \"{f}\""),
                    Some(&format!("\"{f}\"")),
                ));
            }
            out
        }
        Ctx::Action => events::ACTIONS
            .iter()
            .map(|a| item(a, 14, "row action", None))
            .collect(),
        Ctx::Transform(_) => {
            let doc = d.ast;
            let elements = d.elements();
            let mut out = Vec::new();
            if let Some((node, _, _)) = locate(&doc.nodes, &elements, offset, None) {
                // Don't offer the field being typed as its own target.
                let own = node
                    .fields
                    .iter()
                    .find(|f| f.span.contains(offset))
                    .map(|f| f.name.name.as_str());
                for f in &node.fields {
                    if Some(f.name.name.as_str()) != own {
                        out.push(item(&f.name.name, 5, "inherit this field's rules", None));
                    }
                }
            }
            out.push(item(
                "\"…\"",
                15,
                "describe a transform in words",
                Some("\"${1:lowercased + trimmed}\""),
            ));
            out
        }
        Ctx::Removal(kind) => removal_items(d, offset, kind),
        Ctx::Given => vec![item(
            "\"…\"",
            15,
            "a step before the test's action, in words",
            Some("\"${1:ada signed up}\""),
        )],
        Ctx::FieldGiven => vec![item(
            "\"…\"",
            15,
            "how each of the field's examples is tried, in words",
            Some("\"${1:on a fresh cart}\""),
        )],
        Ctx::None => vec![],
    };
    Value::Array(items)
}

/// After `#-` / `@-`: the base's (resolved) fields or events, minus those
/// already removed or written on this element.
fn removal_items(d: &Doc, offset: usize, kind: RemovalKind) -> Vec<Value> {
    let doc = d.ast;
    let elements = d.elements();
    let Some((node, _, _)) = locate(&doc.nodes, &elements, offset, None) else {
        return vec![];
    };
    let Some(r) = &node.base else {
        return vec![]; // nothing to remove without `->`
    };
    let Some(base) = d.base_element(r) else {
        return vec![];
    };
    let taken = |name: &str| {
        let removed = node
            .removals
            .iter()
            .any(|x| x.kind == kind && x.name.name == name && !x.span.contains(offset));
        let own = match kind {
            RemovalKind::Field => node.fields.iter().any(|f| f.name.name == name),
            RemovalKind::Event => node.events.iter().any(|e| match &e.name {
                EventName::Named(id) => id.name == name,
                EventName::All(_) => name == "*",
            }),
        };
        removed || own
    };
    let names: Vec<&str> = match kind {
        RemovalKind::Field => base.fields.iter().map(|f| f.name.as_str()).collect(),
        RemovalKind::Event => base.events.iter().map(|e| e.name.as_str()).collect(),
    };
    let symbol = if kind == RemovalKind::Field { 5 } else { 23 };
    let detail = format!("remove the {} inherited from `{}`", kind.noun(), r.text());
    names
        .into_iter()
        .filter(|n| !taken(n))
        .map(|n| item(n, symbol, &detail, None))
        .collect()
}

/// Names in the target file, plus files and folders to keep descending into.
fn element_ref_items(d: &Doc, prefix: &[String]) -> Vec<Value> {
    let mut out = Vec::new();
    let names_in = |text: &str, file: &str, out: &mut Vec<Value>| {
        for n in names(&parse(text).0) {
            out.push(item(&n, 7, &format!("element in {file}"), None));
        }
    };
    if prefix.is_empty() {
        names_in(d.text, "this file", &mut out);
    } else {
        let rel = format!("{}.stoic", prefix.join("/"));
        if let Some(text) = d.loader.load(&d.dir().join(&rel)) {
            names_in(&text, &rel, &mut out);
        }
    }
    // Files (`buttons` → `buttons.`) and folders (`ui` → `ui.`) at this level,
    // unless the document has no folder (and `.` would be the server's cwd).
    if d.path.is_none() {
        return out;
    }
    let folder = prefix.iter().fold(d.dir(), |p, part| p.join(part));
    if let Ok(entries) = std::fs::read_dir(&folder) {
        let mut found: Vec<(String, bool)> = entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let stem = path.file_stem()?.to_str()?.to_string();
                if stem.is_empty() || stem.starts_with('.') {
                    return None;
                }
                if path.is_dir() {
                    Some((stem, true))
                } else if path.extension().is_some_and(|x| x == "stoic")
                    && Some(&path) != d.path.as_ref()
                {
                    Some((stem, false))
                } else {
                    None
                }
            })
            .collect();
        found.sort();
        for (stem, is_dir) in found {
            let (kind, detail) = if is_dir {
                (19, format!("folder {stem}/"))
            } else {
                (17, format!("{stem}.stoic"))
            };
            let word = format!("{}.", ref_word(&stem));
            let mut it = item(&word, kind, &detail, Some(&word));
            it["command"] = json!({ "title": "next", "command": "editor.action.triggerSuggest" });
            out.push(it);
        }
    }
    out
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_contexts() {
        assert_eq!(context("<"), Ctx::Tag);
        assert_eq!(context("<bu"), Ctx::Tag);
        assert_eq!(context("<table></"), Ctx::CloseTag);
        assert_eq!(context("<button @"), Ctx::Event);
        assert_eq!(context("<row @&~+cl"), Ctx::Event);
        assert_eq!(context("<form #a("), Ctx::Arg);
        assert_eq!(context("<form #a(>1, "), Ctx::Arg);
        assert_eq!(context("<form #a(>1, <=3"), Ctx::None);
        assert_eq!(context("<table #m([add, "), Ctx::Action);
        assert_eq!(context("<form #a #b->"), Ctx::Transform("form".into()));
        assert_eq!(context("<form #a(sort) "), Ctx::None);
        assert_eq!(context("<form #a(>1, <"), Ctx::None);
        assert_eq!(context("<button->"), Ctx::ElementRef(vec![]));
        assert_eq!(context("<button:share->li"), Ctx::ElementRef(vec![]));
        assert_eq!(
            context("<button:share->ui.buttons."),
            Ctx::ElementRef(vec!["ui".into(), "buttons".into()])
        );
        assert_eq!(context("<button #a->"), Ctx::Transform("button".into()));
        assert_eq!(context("<a->b #-"), Ctx::Removal(RemovalKind::Field));
        assert_eq!(context("<a->b #-data"), Ctx::Removal(RemovalKind::Field));
        assert_eq!(context("<a->b @-"), Ctx::Removal(RemovalKind::Event));
        assert_eq!(context("<a->b @-cr"), Ctx::Removal(RemovalKind::Event));
        assert_eq!(context("<a->b @~-"), Ctx::Event);
        assert_eq!(context("<test:t=f ^"), Ctx::Given);
        assert_eq!(context("<test:t=f ^\"ada"), Ctx::None);
        assert_eq!(context("<test:t=f ^\"ada\" @"), Ctx::Event);
        assert_eq!(context("<a->b @&~-ho"), Ctx::Event);
        assert_eq!(context("<cart #qty(^"), Ctx::FieldGiven);
        assert_eq!(context("<cart #qty(>=1, ^"), Ctx::FieldGiven);
        assert_eq!(context("<cart #qty(>=1, ^\"on a"), Ctx::None);
        assert_eq!(context("<cart #qty(^\"x\", "), Ctx::Arg);
        assert_eq!(context("<cart #qty(+="), Ctx::None);
        assert_eq!(context("<cart #qty(-=1"), Ctx::None);
        assert_eq!(
            context("<b->my-ui.\"buttons v2\"."),
            Ctx::ElementRef(vec!["my-ui".into(), "buttons v2".into()])
        );
    }

    #[test]
    fn no_completion_inside_strings_or_comments() {
        assert_eq!(context("<b @click=\"go <"), Ctx::None);
        assert_eq!(context("<b @click=\"("), Ctx::None);
        assert_eq!(context(r#"<b"pill \" <"#), Ctx::None);
        assert_eq!(context("<!-- @"), Ctx::None);
        assert_eq!(context("<!-- <form #a("), Ctx::None);
        // Their contents don't count once they're closed.
        assert_eq!(context("<b @click=\"go <x\" @"), Ctx::Event);
        assert_eq!(context("<form #a <!-- ( --> @"), Ctx::Event);
        assert_eq!(context("<form #a\"a (note\" @"), Ctx::Event);
        assert_eq!(context("<!-- <b --> <"), Ctx::Tag);
        assert_eq!(context("<form #a(\")\", "), Ctx::Arg);
        assert_eq!(context(r#"<b"é\é" @"#), Ctx::Event);
        // An unterminated string ends at the line.
        assert_eq!(context("<b @click=\"x\n<"), Ctx::Tag);
    }
}
