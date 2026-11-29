//! `stoic fmt`: prints a document back in one canonical layout.
//!
//! The printer works from the parsed AST, so spacing, quoting and line breaks
//! are its own, while everything that carries meaning comes from the tree:
//! the author's attribute order is kept (sorted back by span), and so is
//! every comment, re-attached by position from the lexer's side list.
//! A file with syntax errors is refused rather than guessed at.
//!
//! Each construct is printed by one function that pushes its pieces in
//! grammar order, so a new marker on a name is one more `push` there.

use crate::ast::*;
use crate::lexer::{Tok, Token, is_ident_char, is_ident_start, lex_with_comments};
use crate::parser::parse;
use crate::span::{Diagnostic, Level, Span};

/// An open tag that fits in this many columns (indentation included) stays
/// on one line; a longer one gets one attribute per line.
pub const WIDTH: usize = 100;

const INDENT: &str = "  ";

/// Format `src`. With any syntax error, nothing is formatted: the parser's
/// diagnostics come back instead.
///
/// A file whose first line ends in `\r\n` (a Windows checkout, where git
/// converts line endings) is formatted as if it used `\n` and given back
/// with `\r\n` throughout, so formatting never changes a file's line
/// endings and `stoic fmt --check` reads the same on every platform.
pub fn format(src: &str) -> Result<String, Vec<Diagnostic>> {
    if !src.contains('\r') {
        return format_lf(src);
    }
    let crlf = src.find('\n').is_some_and(|i| src[..i].ends_with('\r'));
    match format_lf(&src.replace("\r\n", "\n")) {
        Ok(out) if crlf => Ok(out.replace('\n', "\r\n")),
        Ok(out) => Ok(out),
        // Diagnostics point into `src` as given.
        Err(lf) => {
            let (_, diags) = parse(src);
            if diags.iter().any(|d| d.level == Level::Error) {
                Err(diags)
            } else {
                Err(lf)
            }
        }
    }
}

fn format_lf(src: &str) -> Result<String, Vec<Diagnostic>> {
    let (doc, diags) = parse(src);
    if diags.iter().any(|d| d.level == Level::Error) {
        return Err(diags);
    }
    let (tokens, comments, _) = lex_with_comments(src);
    let mut p = Printer {
        src,
        tokens,
        comments,
        out: String::new(),
    };
    p.items(&doc.nodes, 0, src.len(), 0);
    Ok(p.out)
}

// ---------------------------------------------------------------- pieces

/// A string as a double-quoted literal the lexer reads back unchanged:
/// only `\`, `"` and newlines are escaped.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A word the lexer reads as one identifier.
fn is_word(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next().is_some_and(is_ident_start) && cs.all(is_ident_char)
}

/// A number the lexer reads back as the same text (no leading zeros).
fn is_number(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| c.is_ascii_digit())
        && (s == "0" || !s.starts_with('0'))
        && s.parse::<u32>().is_ok()
}

/// A word, or an `a-b`/`2024-ui` dashed word: what a reference part may be
/// without quotes.
fn is_bare_part(s: &str) -> bool {
    s.split('-').all(|seg| is_word(seg) || is_number(seg))
}

/// Whether the author quoted the word at `span`. Quoting is kept as written
/// (`#username="ada"` stays quoted, `@blur=reset` stays bare) except where
/// a bare word wouldn't read back the same.
fn quoted(src: &str, span: Span) -> bool {
    src[span.start..].starts_with(['"', '\''])
}

/// A handler: bare when written bare and it's one word, else quoted.
fn value(src: &str, (s, span): &(String, Span)) -> String {
    if is_word(s) && !quoted(src, *span) {
        s.to_string()
    } else {
        quote(s)
    }
}

/// `ui.buttons.like`, `"buttons v2".like`.
fn reference(src: &str, r: &Ref) -> String {
    r.parts
        .iter()
        .map(|p| {
            if is_bare_part(&p.name) && !quoted(src, p.span) {
                p.name.clone()
            } else {
                quote(&p.name)
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}

/// `<tag!*:name"note"->base=binding`, without attributes or the closer.
fn head(src: &str, n: &Node) -> String {
    let mut s = String::from("<");
    s.push_str(&n.tag.name);
    // `!`/`?` touches the tag, before `*`, `:name` and the note.
    s.push_str(n.strictness.map_or("", |m| m.marker()));
    if n.repeated {
        s.push('*');
    }
    if let Some(name) = &n.name {
        s.push(':');
        s.push_str(&name.name);
    }
    if let Some(note) = &n.note {
        s.push_str(&quote(note));
    }
    if let Some(base) = &n.base {
        s.push_str("->");
        s.push_str(&reference(src, base));
    }
    if let Some(b) = &n.binding_ref {
        s.push('=');
        s.push_str(&reference(src, b));
    }
    s
}

fn event(src: &str, e: &Event) -> String {
    let mut s = String::from("@");
    if e.background {
        s.push('&');
    }
    match e.anim {
        None => {}
        Some(Speed::Normal) => s.push('~'),
        Some(Speed::Fast) => s.push_str("~+"),
        Some(Speed::Slow) => s.push_str("~-"),
    }
    match &e.name {
        EventName::Named(i) => s.push_str(&i.name),
        EventName::All(_) => s.push('*'),
    }
    s.push_str(e.strictness.map_or("", |m| m.marker()));
    if let Some(note) = &e.note {
        s.push_str(&quote(note));
    }
    if let Some(h) = &e.handler {
        s.push('=');
        s.push_str(&value(src, h));
    }
    s
}

fn field(src: &str, f: &Field) -> String {
    let (mut s, args, tail) = field_pieces(src, f);
    if !args.is_empty() {
        s.push('(');
        s.push_str(&args.join(", "));
        s.push(')');
    }
    s.push_str(&tail);
    s
}

/// A field as what comes before its parentheses, the parts in them, and
/// what comes after: `#u"note"`, `[">=3", "+\"ada\""]`, `->"lowercased"`.
fn field_pieces(src: &str, f: &Field) -> (String, Vec<String>, String) {
    let mut s = String::from("#");
    s.push_str(&f.name.name);
    s.push_str(f.strictness.map_or("", |m| m.marker()));
    if let Some(note) = &f.note {
        s.push_str(&quote(note));
    }
    // `=` goes where the author put it: before or after the parentheses.
    let value_last = match (&f.value, f.args.first()) {
        (Some(v), Some(a)) => v.span.start > a.span.start,
        _ => false,
    };
    let val = f.value.as_ref().map(|v| format!("={}", reference(src, v)));
    if !value_last && let Some(v) = &val {
        s.push_str(v);
    }
    let args: Vec<String> = f.args.iter().map(arg).collect();
    let mut tail = String::new();
    if value_last && let Some(v) = &val {
        tail.push_str(v);
    }
    match &f.transform {
        None => {}
        Some(Transform::Describe(d, _)) => {
            tail.push_str("->");
            tail.push_str(&quote(d));
        }
        Some(Transform::Inherit(i)) => {
            tail.push_str("->");
            tail.push_str(&i.name);
        }
    }
    (s, args, tail)
}

fn arg(a: &Arg) -> String {
    // Notes are stored in the order their words appear.
    let mut notes = a.notes.iter().peekable();
    let mut word = |w: &str| {
        let mut s = w.to_string();
        if let Some((_, n)) = notes.next_if(|(nw, _)| nw == w) {
            s.push_str(&quote(n));
        }
        s
    };
    match &a.kind {
        ArgKind::Capability(i) => word(&i.name),
        ArgKind::Actions(actions) => {
            let items: Vec<String> = actions.iter().map(|i| word(&i.name)).collect();
            format!("[{}]", items.join(", "))
        }
        ArgKind::Limit(cmp, n) => format!("{}{n}", cmp.symbol()),
        ArgKind::NotContains(s) => format!("!{}", quote(s)),
        ArgKind::Given(s) => format!("^{}", quote(s)),
        ArgKind::Matches(s) => quote(s),
        ArgKind::Or(value) => format!("|{value}"),
        ArgKind::Example {
            accepted,
            value,
            literal,
            reports,
        } => {
            let sign = if *accepted { '+' } else { '-' };
            let example = if *literal {
                format!("{sign}={value}")
            } else {
                format!("{sign}{}", quote(value))
            };
            match reports {
                Some(r) => format!("{example}=>={}", quote(r)),
                None => example,
            }
        }
        ArgKind::Verdict { accepted, value } => {
            format!("{}=>={}", if *accepted { '+' } else { '-' }, quote(value))
        }
    }
}

fn removal(r: &Removal) -> String {
    format!("{}-{}", r.kind.sigil(), r.name.name)
}

/// `=>"…"`, `=>!"…"`, or a checked value: `=>="…"`, `=>total="…"`.
fn expect(x: &Expect) -> String {
    if x.exact {
        let label = x.label.as_ref().map_or("", |l| l.name.as_str());
        return format!("=>{label}={}", quote(&x.text));
    }
    format!("=>{}{}", if x.negated { "!" } else { "" }, quote(&x.text))
}

fn given(g: &Given) -> String {
    format!("^{}", quote(&g.text))
}

/// The element's attributes as written, in the author's order.
fn attributes(src: &str, n: &Node) -> Vec<(Span, String)> {
    let mut out: Vec<(Span, String)> = Vec::new();
    out.extend(n.events.iter().map(|e| (e.span, event(src, e))));
    out.extend(n.fields.iter().map(|f| (f.span, field(src, f))));
    out.extend(n.removals.iter().map(|r| (r.span, removal(r))));
    out.extend(n.expects.iter().map(|x| (x.span, expect(x))));
    out.extend(n.givens.iter().map(|g| (g.span, given(g))));
    out.sort_by_key(|(s, _)| s.start);
    out
}

// ---------------------------------------------------------------- layout

struct Printer<'a> {
    src: &'a str,
    tokens: Vec<Token>,
    comments: Vec<Span>,
    out: String,
}

/// Something printed on its own line among siblings.
enum Item<'n> {
    Node(&'n Node),
    Comment(Span),
}

impl Printer<'_> {
    fn text(&self, s: Span) -> &str {
        &self.src[s.start..s.end]
    }

    /// No line break in the source between `a` and `b`.
    fn same_line(&self, a: usize, b: usize) -> bool {
        !self.src[a..b].contains('\n')
    }

    /// A comment that can ride at the end of a line: it's on one line.
    fn inline(&self, c: Span) -> bool {
        !self.text(c).contains('\n')
    }

    fn comments_in(&self, lo: usize, hi: usize) -> Vec<Span> {
        let first = self.comments.partition_point(|c| c.start < lo);
        self.comments[first..]
            .iter()
            .take_while(|c| c.start < hi)
            .copied()
            .collect()
    }

    fn line(&mut self, indent: usize, text: &str) {
        for _ in 0..indent {
            self.out.push_str(INDENT);
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    /// Append comments to the line just printed.
    fn trail(&mut self, comments: &[Span]) {
        for &c in comments {
            self.out.pop();
            self.out.push(' ');
            self.out.push_str(&self.src[c.start..c.end]);
            self.out.push('\n');
        }
    }

    fn comment_lines(&mut self, indent: usize, comments: &[Span]) {
        for &c in comments {
            self.line(indent, &self.src[c.start..c.end]);
        }
    }

    /// A sequence of sibling elements (the document or a parent's children)
    /// with the comments among them, lying in `lo..hi`. A comment on the same
    /// line as the item before it stays there; one blank line is kept where
    /// the author left at least one.
    fn items(&mut self, nodes: &[Node], lo: usize, hi: usize, indent: usize) {
        let mut items: Vec<(Span, Item)> = nodes.iter().map(|n| (n.span, Item::Node(n))).collect();
        for c in self.comments_in(lo, hi) {
            let inside = nodes
                .iter()
                .any(|n| n.span.start <= c.start && c.start < n.span.end);
            if !inside {
                items.push((c, Item::Comment(c)));
            }
        }
        items.sort_by_key(|(s, _)| s.start);

        let mut prev_end = None;
        for (span, item) in items {
            if let Some(p) = prev_end {
                if let Item::Comment(c) = item
                    && self.same_line(p, c.start)
                    && self.inline(c)
                {
                    self.trail(&[c]);
                    prev_end = Some(c.end);
                    continue;
                }
                if self.src[p..span.start].matches('\n').count() >= 2 {
                    self.out.push('\n');
                }
            }
            match item {
                Item::Node(n) => self.node(n, indent),
                Item::Comment(c) => self.comment_lines(indent, &[c]),
            }
            prev_end = Some(span.end);
        }
    }

    /// Where the head (`<tag*:name"note"->base=binding`) ends in the source:
    /// the end of its last token before the first attribute or the closer.
    fn head_end(&self, n: &Node, attrs: &[(Span, String)]) -> usize {
        let from = self
            .tokens
            .partition_point(|t| t.span.start < n.open_span.start);
        let upto = self
            .tokens
            .partition_point(|t| t.span.end <= n.open_span.end);
        let tag = &self.tokens[from..upto.max(from)];
        let boundary = match (attrs.first(), tag.last()) {
            (Some((a, _)), _) => a.start,
            (None, Some(t)) if matches!(t.tok, Tok::Gt | Tok::SlashGt) => t.span.start,
            _ => n.open_span.end,
        };
        tag.iter()
            .take_while(|t| t.span.start < boundary)
            .map(|t| t.span.end)
            .max()
            .unwrap_or(n.open_span.end)
    }

    /// One attribute of `n` (`text`, at `span`) on a line of its own; a
    /// field still wider than [`WIDTH`] there, with two or more parts in its
    /// parentheses, gets one part per line, one level deeper, and `)` back
    /// at its indent.
    fn attribute(&mut self, indent: usize, n: &Node, span: Span, text: &str) {
        let wide = INDENT.len() * indent + text.chars().count() > WIDTH;
        match n.fields.iter().find(|f| f.span == span) {
            Some(f) if wide && f.args.len() > 1 => {
                let (open, parts, close) = field_pieces(self.src, f);
                self.line(indent, &format!("{open}("));
                let last = parts.len() - 1;
                for (i, p) in parts.iter().enumerate() {
                    let comma = if i < last { "," } else { "" };
                    self.line(indent + 1, &format!("{p}{comma}"));
                }
                self.line(indent, &format!("){close}"));
            }
            _ => self.line(indent, text),
        }
    }

    fn node(&mut self, n: &Node, indent: usize) {
        let head = head(self.src, n);
        let attrs = attributes(self.src, n);

        // Comments inside the open tag. Slot 0 is the head, then one per
        // attribute; the last `leading` slot is before the closer.
        let ends: Vec<usize> = std::iter::once(self.head_end(n, &attrs))
            .chain(attrs.iter().map(|(s, _)| s.end))
            .collect();
        let mut leading = vec![Vec::new(); ends.len() + 1];
        let mut trailing = vec![Vec::new(); ends.len()];
        for c in self.comments_in(n.open_span.start, n.open_span.end) {
            if let Some(i) = ends.iter().rposition(|&e| e <= c.start)
                && self.same_line(ends[i], c.start)
                && self.inline(c)
            {
                trailing[i].push(c);
                continue;
            }
            let next = ends.iter().position(|&e| e > c.start).unwrap_or(ends.len());
            leading[next].push(c);
        }
        let inner = self.comments_in(n.open_span.end, n.span.end);
        let self_closing = n.children.is_empty() && inner.is_empty();

        let mut one = head.clone();
        for (_, a) in &attrs {
            one.push(' ');
            one.push_str(a);
        }
        one.push_str(if self_closing { " />" } else { ">" });
        let width = INDENT.len() * indent + one.chars().count();
        // Comments before the head go above the element; any other comment
        // in the tag needs a line of its own (or to end one).
        let commented = trailing.iter().chain(&leading[1..]).any(|c| !c.is_empty());

        self.comment_lines(indent, &leading[0]);
        if width <= WIDTH && !commented {
            self.line(indent, &one);
        } else {
            // One attribute per line, the closer back at the tag's indent.
            self.line(indent, &head);
            self.trail(&trailing[0]);
            for (i, (span, a)) in attrs.iter().enumerate() {
                self.comment_lines(indent + 1, &leading[i + 1]);
                self.attribute(indent + 1, n, *span, a);
                self.trail(&trailing[i + 1]);
            }
            self.comment_lines(indent + 1, &leading[ends.len()]);
            self.line(indent, if self_closing { "/>" } else { ">" });
        }
        if !self_closing {
            self.items(&n.children, n.open_span.end, n.span.end, indent + 1);
            self.line(indent, &format!("</{}>", n.tag.name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(src: &str) -> String {
        format(src).unwrap_or_else(|d| panic!("{src}: {d:?}"))
    }

    #[test]
    fn example_verdicts_are_written_touching() {
        assert_eq!(
            fmt("<f #u(>=1, +=1 , -=0  =>  = 'no', +\"x\" =>=\"y\", +=>= 'ok', -=>=\"bad\") />"),
            "<f #u(>=1, +=1, -=0=>=\"no\", +\"x\"=>=\"y\", +=>=\"ok\", -=>=\"bad\") />\n"
        );
    }

    #[test]
    fn canonical_spacing() {
        assert_eq!(
            fmt("<button   @click = 'x' @blur = reset/>"),
            "<button @click=\"x\" @blur=reset />\n"
        );
        assert_eq!(
            fmt("<form #a( >=3 ,<=20, !' ' ,+'ada', -\"a b\")->'lower'/>"),
            "<form #a(>=3, <=20, !\" \", +\"ada\", -\"a b\")->\"lower\" />\n"
        );
        assert_eq!(
            fmt("<row @&~+click='x y' @~-hover @~tap/>"),
            "<row @&~+click=\"x y\" @~-hover @~tap />\n"
        );
    }

    #[test]
    fn heads_notes_and_refs() {
        assert_eq!(
            fmt(r#"<row"zebra"*:line->my-ui."buttons v2".like='employees' />"#),
            "<row*:line\"zebra\"->my-ui.\"buttons v2\".like=\"employees\" />\n"
        );
        assert_eq!(
            fmt(r#"<t #c(sort"newest", [refund"approval", view]) @click"debounce"=save />"#),
            "<t #c(sort\"newest\", [refund\"approval\", view]) @click\"debounce\"=save />\n"
        );
        // Values that would lex differently bare stay quoted.
        assert_eq!(
            fmt(r#"<a #x="007" #y="1a" #z=a-1 #w="^19" #v=007 #u=a-01 @go="3" />"#),
            "<a #x=\"007\" #y=\"1a\" #z=a-1 #w=\"^19\" #v=7 #u=a-1 @go=\"3\" />\n"
        );
        assert_eq!(
            fmt(r#"<a #s="say \"hi\"\\" />"#),
            "<a #s=\"say \\\"hi\\\"\\\\\" />\n"
        );
    }

    #[test]
    fn attribute_order_is_kept() {
        let src = r#"<s:w->api =>"x" #-db @-crash #r(>=1) @&msg=work @* =>!"y" />"#;
        assert_eq!(fmt(src), format!("{src}\n"));
        // `=` before or after the parentheses stays where it was.
        let src = r#"<deps #a="^3"(dev) #b(dev)="^3" />"#;
        assert_eq!(fmt(src), format!("{src}\n"));
    }

    #[test]
    fn checked_values_are_written_compactly() {
        assert_eq!(
            fmt(r#"<test:t=a @go =>"x" => = '{ ok: true }' =>  total = "1 800" =>!"y" />"#),
            "<test:t=a @go =>\"x\" =>=\"{ ok: true }\" =>total=\"1 800\" =>!\"y\" />\n"
        );
        let src = "<test:t=a @go =>a=\"say \\\"hi\\\"\" =>b=\"\" />\n";
        assert_eq!(fmt(src), src);
    }

    #[test]
    fn children_are_indented() {
        assert_eq!(
            fmt("<a><b><c/></b><d></d></a>"),
            "<a>\n  <b>\n    <c />\n  </b>\n  <d />\n</a>\n"
        );
    }

    #[test]
    fn long_tags_get_one_attribute_per_line() {
        let attrs: Vec<String> = (0..12).map(|i| format!("#field{i}(sort)")).collect();
        let src = format!("<p><table=t {}><row /></table></p>", attrs.join(" "));
        let mut want = String::from("<p>\n  <table=t\n");
        for a in &attrs {
            want.push_str(&format!("    {a}\n"));
        }
        want.push_str("  >\n    <row />\n  </table>\n</p>\n");
        assert_eq!(fmt(&src), want);

        // Exactly 100 columns stays on one line; 101 doesn't.
        let fits = format!("<a #{} />", "x".repeat(WIDTH - 7));
        assert_eq!(fmt(&fits).len(), WIDTH + 1);
        let long = format!("<a #{} />", "x".repeat(WIDTH - 6));
        assert_eq!(
            fmt(&long),
            format!("<a\n  #{}\n/>\n", "x".repeat(WIDTH - 6))
        );
    }

    #[test]
    fn comments_between_elements() {
        let src = "<!-- top -->\n\n\n<a/>  <!-- after a -->\n<!-- before b -->\n<b>\n<!-- first -->\n<c/>\n\n<!-- last --></b>\n<!-- end -->";
        assert_eq!(
            fmt(src),
            "<!-- top -->\n\n<a /> <!-- after a -->\n<!-- before b -->\n<b>\n  <!-- first -->\n  <c />\n\n  <!-- last -->\n</b>\n<!-- end -->\n"
        );
        // An element holding only a comment keeps its closing tag.
        assert_eq!(fmt("<a><!-- todo --></a>"), "<a>\n  <!-- todo -->\n</a>\n");
        assert_eq!(fmt("<!-- only -->"), "<!-- only -->\n");
        assert_eq!(fmt("\n\n"), "");
    }

    #[test]
    fn comments_inside_an_open_tag() {
        let src = "<form:f <!-- the form --> #a(>1) <!-- why a -->\n  <!-- about b --> #b @go <!-- closer --> />";
        assert_eq!(
            fmt(src),
            "<form:f <!-- the form -->\n  #a(>1) <!-- why a -->\n  <!-- about b -->\n  #b\n  @go <!-- closer -->\n/>\n"
        );
        // Inside the head or an attribute: hoisted before it.
        assert_eq!(
            fmt("<a <!-- x --> :n #b(\n<!-- y --> >1) />"),
            "<!-- x -->\n<a:n\n  <!-- y -->\n  #b(>1)\n/>\n"
        );
        // Before the closer, on its own line.
        assert_eq!(
            fmt("<a #b\n<!-- z -->\n></a>"),
            "<a\n  #b\n  <!-- z -->\n/>\n"
        );
        // Multi-line comments are kept verbatim, on their own line.
        assert_eq!(
            fmt("<a #b <!-- one\n  two --> />"),
            "<a\n  #b\n  <!-- one\n  two -->\n/>\n"
        );
    }

    #[test]
    fn line_endings_are_kept() {
        let lf = "<!--! one\n  two -->\n<a   @go/>\n<b>\n<c/></b>\n";
        let want = format(lf).unwrap();
        // A file of `\r\n` lines comes back with `\r\n` lines, the same
        // otherwise, kept comment included.
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(format(&crlf).unwrap(), want.replace('\n', "\r\n"));
        assert_eq!(
            format(&format(&crlf).unwrap()).unwrap(),
            format(&crlf).unwrap()
        );
        // The first line break decides, for a file that mixes them.
        let mixed = "<a />\n<b />\r\n";
        assert_eq!(format(mixed).unwrap(), "<a />\n<b />\n");
        assert_eq!(format("<a />\r\n<b />\n").unwrap(), "<a />\r\n<b />\r\n");
        // An error points into the file as given.
        let bad = "<a />\r\n<b></c>\r\n";
        let d = format(bad).unwrap_err();
        assert_eq!(d[0].span.start, bad.find("c>").unwrap());
    }

    #[test]
    fn kept_comments_stay_byte_exact_and_with_their_element() {
        let src = "<!--!   left open:\n   trimming   -->\n\n\n<a <!--!x--> #b>\n<!--! c's --><c/>\n\n<!--!a's-->\n</a>\n<!--! end -->";
        let out = fmt(src);
        assert_eq!(
            out,
            "<!--!   left open:\n   trimming   -->\n\n<a <!--!x-->\n  #b\n>\n  <!--! c's -->\n  <c />\n\n  <!--!a's-->\n</a>\n<!--! end -->\n"
        );
        assert_eq!(fmt(&out), out);
        // Each comment still belongs where it did.
        let texts = |src: &str| {
            let doc = parse(src).0;
            let a = &doc.nodes[0];
            let t = |cs: &[Comment]| cs.iter().map(|c| c.text.clone()).collect::<Vec<_>>();
            (t(&doc.comments), t(&a.comments), t(&a.children[0].comments))
        };
        assert_eq!(texts(src), texts(&out));
        assert_eq!(
            texts(&out),
            (
                vec!["left open:\n   trimming".into(), "end".into()],
                vec!["x".into(), "a's".into()],
                vec!["c's".into()]
            )
        );
    }

    #[test]
    fn formatting_is_idempotent_with_comments() {
        for src in [
            "<a <!-- x --> :n #b />",
            "<a\n* <!-- x --> #b />",
            "<a\"n\" <!-- x -->>\n<b/> <!-- y --></a> <!-- z -->",
            "<a #b(<!-- c -->) #d />",
            "<a><b>\n<!-- unclosed -->",
            "<a #x <!-- c -->",
        ] {
            let once = fmt(src);
            assert_eq!(fmt(&once), once, "{src:?}");
        }
    }

    #[test]
    fn syntax_errors_are_refused() {
        assert!(format("<a #b(>x) />").is_err());
        assert!(format("<a \"x\" />").is_err());
        // A warning (unclosed at the end of the file) isn't an error.
        assert_eq!(fmt("<form #a"), "<form #a />\n");
    }
}
