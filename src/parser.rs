//! Recursive-descent parser. One method per grammar rule (see README).
//! Errors are collected, not thrown: the parser resyncs at the next
//! attribute or tag boundary so editors get every diagnostic at once.

use crate::ast::*;
use crate::lexer::{Tok, Token, kept_comment, lex_with_comments};
use crate::span::{Diagnostic, Span};

pub fn parse(src: &str) -> (Document, Vec<Diagnostic>) {
    let (tokens, comments, mut diags) = lex_with_comments(src);
    let mut p = Parser {
        src,
        toks: tokens,
        pos: 0,
        diags: Vec::new(),
        open: Vec::new(),
    };
    let mut doc = p.document();
    let kept: Vec<Comment> = comments
        .iter()
        .filter_map(|&span| {
            let text = kept_comment(&src[span.start..span.end])?;
            // Line breaks read as `\n` whatever the checkout's line endings
            // (git converts to CRLF on Windows), so the text, and the hashes
            // of the spec it's part of, are the same on every platform.
            Some(Comment {
                text: text.replace("\r\n", "\n"),
                span,
            })
        })
        .filter(|c| !c.text.is_empty())
        .collect();
    if !kept.is_empty() {
        doc.comments = attach(src, &comments, &mut doc.nodes, kept);
    }
    diags.append(&mut p.diags);
    diags.sort_by_key(|d| d.span.start);
    (doc, diags)
}

/// Give each kept comment (in source order) to the element it describes,
/// among `nodes` (siblings) and their descendants: the element whose open
/// tag holds it, or the next sibling when nothing but whitespace (and other
/// comments) comes between, without a blank line. The rest belong to the
/// enclosing element, or to the file: they're returned.
fn attach(src: &str, all: &[Span], nodes: &mut [Node], kept: Vec<Comment>) -> Vec<Comment> {
    let mut file = Vec::new();
    for c in kept {
        match owner(src, all, nodes, c.span) {
            None => file.push(c),
            Some(path) => {
                let mut n = &mut nodes[path[0]];
                for &i in &path[1..] {
                    n = &mut n.children[i];
                }
                n.comments.push(c);
            }
        }
    }
    file
}

/// The child positions leading to the element the comment at `at` belongs
/// to (see [`attach`]); `None` for the file. A loop, not recursion, so deep
/// nesting can't overflow.
fn owner(src: &str, all: &[Span], nodes: &[Node], at: Span) -> Option<Vec<usize>> {
    let mut path = Vec::new();
    let mut siblings = nodes;
    loop {
        let pos = siblings.partition_point(|n| n.span.end <= at.start);
        match siblings.get(pos) {
            // In this element: its open tag, or among its children.
            Some(n) if n.span.start <= at.start => {
                path.push(pos);
                if at.start < n.open_span.end {
                    return Some(path);
                }
                siblings = &n.children;
            }
            Some(next) if !blank_line(src, all, at.end, next.span.start) => {
                path.push(pos);
                return Some(path);
            }
            // The enclosing element's, or the file's.
            _ => return (!path.is_empty()).then_some(path),
        }
    }
}

/// Whether a blank line separates `a` from `b`, not counting what's inside
/// the comments (`all`) between them.
fn blank_line(src: &str, all: &[Span], a: usize, b: usize) -> bool {
    let mut at = a;
    let first = all.partition_point(|c| c.start < a);
    for c in all[first..].iter().take_while(|c| c.end <= b) {
        if src[at..c.start].matches('\n').count() >= 2 {
            return true;
        }
        at = c.end;
    }
    src[at..b].matches('\n').count() >= 2
}

struct Parser<'a> {
    src: &'a str,
    toks: Vec<Token>,
    pos: usize,
    diags: Vec<Diagnostic>,
    /// Tag names of the elements currently open (for closing-tag recovery).
    open: Vec<String>,
}

/// How deeply elements may nest. Every later stage walks the tree
/// recursively, so deeper input is cut off here (and in reuse) instead.
pub const MAX_DEPTH: usize = 256;

impl Parser<'_> {
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }

    fn peek_at(&self, n: usize) -> &Tok {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)].tok
    }

    fn span(&self) -> Span {
        self.toks[self.pos].span
    }

    /// End of the previous token (for spans of constructs just parsed).
    fn prev_end(&self) -> usize {
        if self.pos == 0 {
            0
        } else {
            self.toks[self.pos - 1].span.end
        }
    }

    fn bump(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }

    fn eat(&mut self, tok: &Tok) -> bool {
        if self.peek() == tok {
            self.bump();
            true
        } else {
            false
        }
    }

    fn error_here(&mut self, expected: &str) {
        let found = self.peek().describe();
        self.diags.push(Diagnostic::error(
            self.span(),
            format!("expected {expected}, found {found}"),
        ));
    }

    fn ident(&mut self, expected: &str) -> Option<Ident> {
        if let Tok::Ident(name) = self.peek() {
            let name = name.clone();
            let span = self.bump().span;
            Some(Ident { name, span })
        } else {
            self.error_here(expected);
            None
        }
    }

    fn string(&mut self) -> Option<(String, Span)> {
        if let Tok::Str(s) = self.peek() {
            let s = s.clone();
            Some((s, self.bump().span))
        } else {
            None
        }
    }

    /// A note: a string touching the previous token (`button"pill shaped"`).
    fn note(&mut self) -> Option<String> {
        if let Tok::Str(s) = self.peek()
            && self.span().start == self.prev_end()
        {
            let s = s.clone();
            self.bump();
            return Some(s);
        }
        None
    }

    /// A strictness marker touching the name before it: `#email!`, `<form?>`.
    /// One with a space before it is reported and skipped, since it would
    /// otherwise read as the start of something else.
    fn marker(&mut self) -> Option<Strictness> {
        let s = match self.peek() {
            Tok::Bang => Strictness::Strict,
            Tok::Question => Strictness::Soft,
            _ => return None,
        };
        let touching = self.span().start == self.prev_end();
        let span = self.bump().span;
        if !touching {
            self.diags.push(Diagnostic::error(
                span,
                format!(
                    "`{m}` must touch the name it marks, with no space: `#email{m}`",
                    m = s.marker()
                ),
            ));
        }
        Some(s)
    }

    /// After a note: a marker there belongs before it (`#email!"work only"`).
    fn marker_after_note(&mut self, name: &str) -> Option<Strictness> {
        if !matches!(self.peek(), Tok::Bang | Tok::Question) || self.span().start != self.prev_end()
        {
            return None;
        }
        let span = self.span();
        let s = self.marker()?;
        self.diags.push(Diagnostic::error(
            span,
            format!(
                "write `{m}` right after the name, before the note: `{name}{m}\"…\"`",
                m = s.marker()
            ),
        ));
        Some(s)
    }

    /// A quoted string or a bare word: `"increment x"` or `increment`.
    fn value(&mut self) -> Option<(String, Span)> {
        if let Tok::Ident(w) = self.peek() {
            let w = w.clone();
            return Some((w, self.bump().span));
        }
        self.string()
    }

    /// Skip to a token where an attribute or tag could start.
    fn recover(&mut self) {
        loop {
            match self.peek() {
                Tok::At
                | Tok::Hash
                | Tok::FatArrow
                | Tok::Caret
                | Tok::Gt
                | Tok::SlashGt
                | Tok::Lt
                | Tok::LtSlash
                | Tok::Eof => return,
                _ => {
                    self.bump();
                }
            }
        }
    }

    // document = node*
    fn document(&mut self) -> Document {
        let mut nodes = Vec::new();
        loop {
            match self.peek() {
                Tok::Eof => break,
                Tok::Lt => {
                    if let Some(n) = self.node() {
                        nodes.push(n);
                    }
                }
                Tok::LtSlash => {
                    let start = self.bump().span;
                    let name = self.ident("a tag name").map(|i| i.name).unwrap_or_default();
                    self.eat(&Tok::Gt);
                    let span = start.to(Span::new(start.start, self.prev_end()));
                    self.diags.push(Diagnostic::error(
                        span,
                        format!("closing tag `</{name}>` has no matching opening tag"),
                    ));
                }
                _ => {
                    self.error_here("`<`");
                    self.bump();
                    self.recover();
                }
            }
        }
        Document {
            nodes,
            comments: Vec::new(),
        }
    }

    // node = "<" TAG binding? attr* close
    //
    // This recurses once per level of nesting (through `children`), so the
    // work of each step lives in helpers that keep this frame small.
    fn node(&mut self) -> Option<Node> {
        if self.open.len() >= MAX_DEPTH {
            self.skip_too_deep();
            return None;
        }
        let mut node = self.opening()?;
        if self.close(&mut node) {
            self.children(&mut node);
        }
        Some(node)
    }

    // "<" TAG binding? attr*
    #[inline(never)]
    fn opening(&mut self) -> Option<Node> {
        let lt = self.bump().span;
        let tag = match self.ident("a tag name") {
            Some(t) => t,
            None => {
                self.recover();
                // Swallow the rest of this broken tag so it doesn't cascade.
                if matches!(self.peek(), Tok::Gt | Tok::SlashGt) {
                    self.bump();
                }
                return None;
            }
        };

        let mut node = Node {
            tag,
            strictness: None,
            note: None,
            repeated: false,
            name: None,
            base: None,
            binding: None,
            binding_ref: None,
            expects: Vec::new(),
            givens: Vec::new(),
            events: Vec::new(),
            fields: Vec::new(),
            removals: Vec::new(),
            comments: Vec::new(),
            children: Vec::new(),
            span: lt,
            open_span: lt,
            inherited: false,
        };

        // strictness = "!" | "?", touching the tag: `<form!>`, `<form?*:x>`
        node.strictness = self.marker();

        // note = STRING, touching: `<button"pill shaped">`, `<row*"zebra">`, `<b:x"…">`
        node.note = self.note();
        if node.note.is_some()
            && let Some(m) = self.marker_after_note(&format!("<{}", node.tag.name))
        {
            node.strictness = node.strictness.or(Some(m));
        }

        // repeated = "*"
        node.repeated = self.eat(&Tok::Star);
        if node.repeated && node.note.is_none() {
            node.note = self.note();
        }

        // name = ":" IDENT
        if self.eat(&Tok::Colon) {
            node.name = self.ident("a name after `:`, like `<button:like>`");
            if node.note.is_none() {
                node.note = self.note();
            }
        }

        // base = "->" IDENT ("." IDENT)*
        if self.eat(&Tok::Arrow) {
            node.base = self.reference();
        }

        // binding = "=" ref   (`=employees`, `="employees"`, `=forms.signup`)
        if self.eat(&Tok::Eq) {
            if matches!(
                self.peek(),
                Tok::Ident(_) | Tok::Str(_) | Tok::Number(_) | Tok::BigNumber(_)
            ) {
                if let Some(r) = self.reference() {
                    node.binding = Some((r.display(), r.span));
                    node.binding_ref = Some(r);
                }
            } else {
                self.error_here("a data source, like `employees` or `\"employees\"`");
                self.recover();
            }
        }

        // attr*
        loop {
            match self.peek() {
                // removal = "@-" ( IDENT | "*" ), touching. `@~-hover` is a
                // slow animation: there the `-` follows `~`, not `@`.
                Tok::At if self.touching_minus() => {
                    if let Some(r) = self.removal(RemovalKind::Event) {
                        node.removals.push(r);
                    }
                }
                Tok::At => {
                    if let Some(e) = self.event() {
                        node.events.push(e);
                    }
                }
                // removal = "#-" IDENT, touching
                Tok::Hash if self.touching_minus() => {
                    if let Some(r) = self.removal(RemovalKind::Field) {
                        node.removals.push(r);
                    }
                }
                Tok::Hash => {
                    if let Some(f) = self.field() {
                        node.fields.push(f);
                    }
                }
                // expect = "=>" "!"? STRING | "=>" IDENT? "=" STRING
                Tok::FatArrow => {
                    if let Some(x) = self.expect() {
                        node.expects.push(x);
                    }
                }
                // given = "^" STRING
                Tok::Caret => {
                    let start = self.bump().span;
                    match self.string() {
                        Some((text, span)) => node.givens.push(Given {
                            text,
                            span: start.to(span),
                        }),
                        None => {
                            self.error_here("a quoted step, like `^\"ada signed up\"`");
                            self.recover();
                        }
                    }
                }
                _ => break,
            }
        }

        Some(node)
    }

    // close = "/>" | ">" (children follow: returns true) | EOF
    #[inline(never)]
    fn close(&mut self, node: &mut Node) -> bool {
        match self.peek().clone() {
            Tok::SlashGt => {
                let end = self.bump().span.end;
                node.open_span.end = end;
                node.span.end = end;
            }
            Tok::Gt => {
                node.open_span.end = self.bump().span.end;
                return true;
            }
            Tok::Eof => {
                node.open_span.end = self.prev_end();
                node.span.end = self.prev_end();
                self.diags.push(Diagnostic::warning(
                    node.tag.span,
                    format!(
                        "`<{}` is never closed; assuming it ends at the end of the file",
                        node.tag.name
                    ),
                ));
            }
            Tok::Lt | Tok::LtSlash => {
                // `<a @x <b/>`: treat `<a` as self-closing so `<b/>` survives.
                node.open_span.end = self.prev_end();
                node.span.end = self.prev_end();
                self.diags.push(Diagnostic::error(
                    self.span(),
                    format!("expected `>` or `/>` to close `<{}`", node.tag.name),
                ));
            }
            _ => {
                self.error_here("`@event`, `#field`, `>` or `/>`");
                self.bump();
                self.recover();
                // Retry closing after recovery.
                match self.peek() {
                    Tok::SlashGt => {
                        node.span.end = self.bump().span.end;
                        node.open_span.end = node.span.end;
                    }
                    Tok::Gt => {
                        node.open_span.end = self.bump().span.end;
                        return true;
                    }
                    _ => {
                        node.open_span.end = self.prev_end();
                        node.span.end = self.prev_end();
                    }
                }
            }
        }
        false
    }

    /// At a `<` nested deeper than [`MAX_DEPTH`]: report it and skip the
    /// element with everything inside it, without recursing.
    fn skip_too_deep(&mut self) {
        let lt = self.bump().span;
        let span = match self.peek() {
            Tok::Ident(_) => lt.to(self.span()),
            _ => lt,
        };
        self.diags.push(Diagnostic::error(
            span,
            format!(
                "elements are nested more than {MAX_DEPTH} levels deep; this one and everything inside it is ignored"
            ),
        ));
        // Elements still open inside the skipped one (the first `<` was eaten).
        let mut depth = 0usize;
        let mut in_tag = true;
        loop {
            match self.peek() {
                Tok::Eof => return,
                Tok::Lt if !in_tag => {
                    self.bump();
                    in_tag = true;
                }
                Tok::Lt | Tok::LtSlash if in_tag => {
                    // An opening tag left without `>`: it ends here, empty.
                    in_tag = false;
                    if depth == 0 {
                        return;
                    }
                }
                Tok::SlashGt if in_tag => {
                    self.bump();
                    in_tag = false;
                    if depth == 0 {
                        return;
                    }
                }
                Tok::Gt if in_tag => {
                    self.bump();
                    in_tag = false;
                    depth += 1;
                }
                // `#a(>1)`: a `>` inside parentheses doesn't end the tag.
                Tok::LParen if in_tag => {
                    self.bump();
                    while !matches!(
                        self.peek(),
                        Tok::RParen | Tok::Eof | Tok::Lt | Tok::LtSlash | Tok::SlashGt
                    ) {
                        self.bump();
                    }
                    self.eat(&Tok::RParen);
                }
                Tok::LtSlash => {
                    self.bump();
                    if matches!(self.peek(), Tok::Ident(_)) {
                        self.bump();
                    }
                    self.eat(&Tok::Gt);
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return;
                    }
                }
                _ => {
                    self.bump();
                }
            }
        }
    }

    // node* "</" TAG ">"
    fn children(&mut self, node: &mut Node) {
        self.open.push(node.tag.name.clone());
        self.children_inner(node);
        self.open.pop();
    }

    fn children_inner(&mut self, node: &mut Node) {
        loop {
            if *self.peek() == Tok::Lt {
                if let Some(c) = self.node() {
                    node.children.push(c);
                }
            } else if self.child_end(node) {
                return;
            }
        }
    }

    /// Anything but a child among the children: the closing tag (or the end
    /// of the file) finishes `node` and returns true; junk is skipped.
    #[inline(never)]
    fn child_end(&mut self, node: &mut Node) -> bool {
        {
            match self.peek().clone() {
                Tok::LtSlash => {
                    let close_start = self.span();
                    if let Tok::Ident(name) = self.peek_at(1)
                        && name != &node.tag.name
                    {
                        let name = name.clone();
                        // Closes an ancestor: this element was left open.
                        if self.open.iter().rev().skip(1).any(|o| o == &name) {
                            node.span.end = self.prev_end();
                            self.diags.push(Diagnostic::error(
                                node.tag.span,
                                format!("missing `</{}>` before `</{name}>`", node.tag.name),
                            ));
                            return true;
                        }
                        self.bump();
                        let name_span = self.bump().span;
                        self.eat(&Tok::Gt);
                        self.diags.push(Diagnostic::error(
                            name_span,
                            format!(
                                "mismatched closing tag: expected `</{}>`, found `</{name}>`",
                                node.tag.name
                            ),
                        ));
                        node.span.end = self.prev_end();
                        return true;
                    }
                    self.bump();
                    self.ident("a tag name");
                    if !self.eat(&Tok::Gt) {
                        self.error_here("`>`");
                    }
                    node.span.end = self.prev_end().max(close_start.end);
                    true
                }
                Tok::Eof => {
                    node.span.end = self.prev_end();
                    self.diags.push(Diagnostic::warning(
                        node.tag.span,
                        format!(
                            "missing `</{}>`; assuming it ends at the end of the file",
                            node.tag.name
                        ),
                    ));
                    true
                }
                _ => {
                    self.error_here("a child element or a closing tag");
                    self.bump();
                    self.recover();
                    false
                }
            }
        }
    }

    fn reference(&mut self) -> Option<Ref> {
        let first = self.ref_part("an element name, like `like` or `buttons.like`")?;
        let mut parts = vec![first];
        while self.eat(&Tok::Dot) {
            parts.push(self.ref_part("a name after `.`")?);
        }
        let span = parts[0].span.to(parts[parts.len() - 1].span);
        Some(Ref { parts, span })
    }

    /// One part of a reference: a word that may contain dashes when written
    /// without spaces (`my-buttons`, `2024-ui`), or a quoted name for anything
    /// else (`"buttons v2"`).
    fn ref_part(&mut self, expected: &str) -> Option<Ident> {
        if let Some((name, span)) = self.string() {
            return Some(Ident { name, span });
        }
        let start = self.span();
        let mut name = match self.peek() {
            Tok::Ident(w) => w.clone(),
            Tok::Number(n) => n.to_string(),
            Tok::BigNumber(s) => s.clone(),
            _ => {
                self.error_here(expected);
                return None;
            }
        };
        let mut end = self.bump().span.end;
        // Glue `-word` / `-123` only when touching: `a-b`, not `a - b`.
        while *self.peek() == Tok::Minus && self.span().start == end {
            let next = self.toks[(self.pos + 1).min(self.toks.len() - 1)].clone();
            if next.span.start != self.span().end {
                break;
            }
            let piece = match next.tok {
                Tok::Ident(w) => w,
                Tok::Number(n) => n.to_string(),
                Tok::BigNumber(s) => s,
                _ => break,
            };
            self.bump();
            end = self.bump().span.end;
            name.push('-');
            name.push_str(&piece);
        }
        Some(Ident {
            name,
            span: Span::new(start.start, end),
        })
    }

    /// `#-` / `@-`: the current token is followed by a `-` touching it.
    fn touching_minus(&self) -> bool {
        let next = &self.toks[(self.pos + 1).min(self.toks.len() - 1)];
        next.tok == Tok::Minus && next.span.start == self.span().end
    }

    // expect = "=>" "!"? STRING            (must, or must not, happen)
    //        | "=>" IDENT? "=" STRING      (an exact value, reported back)
    fn expect(&mut self) -> Option<Expect> {
        let start = self.bump().span;
        let negated = self.eat(&Tok::Bang);
        let next_is_eq = self
            .toks
            .get(self.pos + 1)
            .is_some_and(|t| t.tok == Tok::Eq);
        let checked = match self.peek() {
            Tok::Eq => true,
            Tok::Ident(_) => next_is_eq,
            _ => false,
        };
        if !checked {
            let Some((text, span)) = self.string() else {
                self.error_here("a quoted expectation, like `=>\"account exists\"`");
                self.recover();
                return None;
            };
            return Some(Expect {
                text,
                negated,
                exact: false,
                label: None,
                span: start.to(span),
            });
        }
        let label = match self.peek() {
            Tok::Ident(_) => self.ident(""),
            _ => None,
        };
        self.bump(); // `=`
        let Some((text, span)) = self.string() else {
            self.error_here("the exact value, quoted, like `=>=\"{ ok: true }\"`");
            self.recover();
            return None;
        };
        if negated {
            self.diags.push(Diagnostic::error(
                start.to(span),
                "`=>!` can't take a value to compare: write `=>!\"…\"` for what must not \
                 happen, or `=>=\"…\"` for an exact value",
            ));
            return None;
        }
        Some(Expect {
            text,
            negated: false,
            exact: true,
            label,
            span: start.to(span),
        })
    }

    /// After an example written `written` (`-=1.5`, `+"x"`): what it
    /// reports, if a `=>="…"` follows. `None` (the outer) on an error, which
    /// is reported.
    fn reports(&mut self, written: &str) -> Option<Option<String>> {
        if *self.peek() != Tok::FatArrow {
            return Some(None);
        }
        let start = self.bump().span;
        self.verdict_value(start, written).map(Some)
    }

    /// `="…"` after a `+=>`/`-=>` (just bumped, at `start`): the value.
    /// `written` is how the verdict's owner is written (`-`).
    fn reported(&mut self, start: Span, written: &str) -> Option<String> {
        self.bump();
        self.verdict_value(start, written)
    }

    /// The `="…"` of a verdict whose `=>` is already eaten (it began at
    /// `start`): a checked value, never words, a label or `!`.
    fn verdict_value(&mut self, start: Span, written: &str) -> Option<String> {
        match self.peek().clone() {
            Tok::Eq if matches!(self.peek_at(1), Tok::Str(_)) => {
                self.bump();
                self.string().map(|(s, _)| s)
            }
            Tok::Str(s) => {
                let span = self.bump().span;
                self.diags.push(Diagnostic::error(
                    start.to(span),
                    format!(
                        "what an example reports is compared, so write it as a checked value: `{written}=>={s:?}`"
                    ),
                ));
                None
            }
            Tok::Bang | Tok::Ident(_) => {
                self.diags.push(Diagnostic::error(
                    start.to(self.span()),
                    format!(
                        "an example reports one value, unlabelled, which must happen: `{written}=>=\"…\"`"
                    ),
                ));
                None
            }
            _ => {
                self.error_here(&format!(
                    "the value it reports, quoted, like `{written}=>=\"{{ ok: true }}\"`"
                ));
                None
            }
        }
    }

    // removal = ( "#" | "@" ) "-" ( IDENT | "*" )   — `*` only after `@-`
    fn removal(&mut self, kind: RemovalKind) -> Option<Removal> {
        let start = self.bump().span.start;
        self.bump(); // `-`
        let name = match self.peek() {
            Tok::Star if kind == RemovalKind::Event => Ident {
                name: "*".into(),
                span: self.bump().span,
            },
            Tok::Ident(_) => self.ident("")?,
            _ => {
                self.error_here(match kind {
                    RemovalKind::Field => "a field name after `#-`, like `#-database`",
                    RemovalKind::Event => "an event name or `*` after `@-`, like `@-crash`",
                });
                self.recover();
                return None;
            }
        };
        let removal = Removal {
            kind,
            span: Span::new(start, name.span.end),
            name,
        };
        // A removal takes nothing else: no note, value, rules or handler.
        if matches!(
            self.peek(),
            Tok::Str(_) | Tok::Eq | Tok::LParen | Tok::Arrow | Tok::Bang | Tok::Question
        ) {
            self.diags.push(Diagnostic::error(
                self.span(),
                format!(
                    "`{}` removes the inherited {}; it can't take anything else",
                    removal.text(),
                    kind.noun()
                ),
            ));
            self.bump();
            self.recover();
        }
        Some(removal)
    }

    // event = "@" ( "&" | "~" ( "+" | "-" )? )* ( IDENT | "*" ) ( "=" value )?
    fn event(&mut self) -> Option<Event> {
        let at = self.bump().span;
        let mut anim = None;
        let mut background = false;
        loop {
            match self.peek() {
                Tok::Amp => {
                    self.bump();
                    background = true;
                    if matches!(self.peek(), Tok::Plus | Tok::Minus) {
                        // `&+` / `&-` were the old animation syntax.
                        let span = self.bump().span;
                        self.diags.push(Diagnostic::error(
                            span,
                            "`&` now means \"in the background\"; animations use `~`, `~+` (quick) or `~-` (slow)",
                        ));
                    }
                }
                Tok::Tilde => {
                    self.bump();
                    anim = Some(if self.eat(&Tok::Plus) {
                        Speed::Fast
                    } else if self.eat(&Tok::Minus) {
                        Speed::Slow
                    } else {
                        Speed::Normal
                    });
                }
                _ => break,
            }
        }

        let name = match self.peek() {
            Tok::Star => EventName::All(self.bump().span),
            Tok::Ident(_) => EventName::Named(self.ident("")?),
            _ => {
                self.error_here("an event name or `*`");
                self.recover();
                return None;
            }
        };
        // name, marker, note: `@submit!"once"="create account"`
        let mut strictness = self.marker();
        let note = self.note();
        if note.is_some() {
            let written = match &name {
                EventName::Named(id) => format!("@{}", id.name),
                EventName::All(_) => "@*".into(),
            };
            if let Some(m) = self.marker_after_note(&written) {
                strictness = strictness.or(Some(m));
            }
        }

        let mut handler = None;
        if self.eat(&Tok::Eq) {
            match self.value() {
                Some(h) => handler = Some(h),
                None => {
                    self.error_here("a handler, like `increment` or `\"increment x\"`");
                    self.recover();
                }
            }
        }
        Some(Event {
            name,
            anim,
            background,
            strictness,
            note,
            handler,
            span: Span::new(at.start, self.prev_end()),
            inherited: false,
        })
    }

    // field = "#" IDENT args? transform?
    fn field(&mut self) -> Option<Field> {
        let hash = self.bump().span;
        let Some(name) = self.ident("a field name") else {
            self.recover();
            return None;
        };
        // name, marker, note: `#email!"work only"`
        let mut strictness = self.marker();
        let note = self.note();
        if note.is_some()
            && let Some(m) = self.marker_after_note(&format!("#{}", name.name))
        {
            strictness = strictness.or(Some(m));
        }
        // `#react="^19"`, `#author=users`, `#owner=db.users`; before or after
        // the parentheses: `#vitest="^3"(dev)` = `#vitest(dev)="^3"`.
        let mut value = if self.eat(&Tok::Eq) {
            self.reference()
        } else {
            None
        };
        let mut args = Vec::new();
        if self.eat(&Tok::LParen) {
            self.args(&mut args);
        }
        if *self.peek() == Tok::Eq {
            let eq = self.bump().span;
            let second = self.reference();
            if value.is_some() {
                self.diags.push(Diagnostic::error(
                    eq,
                    format!("`#{}` already has a value", name.name),
                ));
            } else {
                value = second;
            }
        }
        let mut transform = None;
        if self.eat(&Tok::Arrow) {
            if let Some((s, span)) = self.string() {
                transform = Some(Transform::Describe(s, span));
            } else if let Tok::Ident(_) = self.peek() {
                transform = self.ident("").map(Transform::Inherit);
            } else {
                self.error_here("a quoted transform or a field name after `->`");
                self.recover();
            }
        }
        Some(Field {
            name,
            strictness,
            note,
            value,
            refers: None,
            args,
            transform,
            span: Span::new(hash.start, self.prev_end()),
            inherited: false,
        })
    }

    // args = "(" arg ("," arg)* ")"   — the "(" was already eaten
    fn args(&mut self, out: &mut Vec<Arg>) {
        if self.eat(&Tok::RParen) {
            return;
        }
        loop {
            if let Some(a) = self.arg() {
                out.push(a);
            } else {
                // Skip to the next `,` or `)` inside the list, but never
                // past the end of the tag or into the next one.
                while !matches!(
                    self.peek(),
                    Tok::Comma
                        | Tok::RParen
                        | Tok::Eof
                        | Tok::At
                        | Tok::Hash
                        | Tok::FatArrow
                        | Tok::SlashGt
                        | Tok::Gt
                        | Tok::Lt
                        | Tok::LtSlash
                ) {
                    self.bump();
                }
            }
            match self.peek() {
                Tok::Comma => {
                    self.bump();
                }
                Tok::RParen => {
                    self.bump();
                    return;
                }
                _ => {
                    self.error_here("`,` or `)`");
                    return;
                }
            }
        }
    }

    fn arg(&mut self) -> Option<Arg> {
        let start = self.span();
        let mut notes = Vec::new();
        let kind = match self.peek().clone() {
            Tok::Ident(name) => {
                self.bump();
                if let Some(n) = self.note() {
                    notes.push((name.clone(), n));
                }
                ArgKind::Capability(Ident { name, span: start })
            }
            Tok::LBrack => {
                self.bump();
                let mut actions = Vec::new();
                loop {
                    if let Tok::RBrack = self.peek() {
                        self.bump();
                        break;
                    }
                    let action = self.ident("an action name")?;
                    if let Some(n) = self.note() {
                        notes.push((action.name.clone(), n));
                    }
                    actions.push(action);
                    if !self.eat(&Tok::Comma) {
                        if !self.eat(&Tok::RBrack) {
                            self.error_here("`,` or `]`");
                            return None;
                        }
                        break;
                    }
                }
                ArgKind::Actions(actions)
            }
            tok @ (Tok::Gt | Tok::Ge | Tok::Lt | Tok::Le | Tok::Eq) => {
                self.bump();
                let cmp = match tok {
                    Tok::Gt => Cmp::Gt,
                    Tok::Ge => Cmp::Ge,
                    Tok::Lt => Cmp::Lt,
                    Tok::Le => Cmp::Le,
                    _ => Cmp::Eq,
                };
                if let Tok::BigNumber(raw) = self.peek().clone() {
                    let end = self.bump().span.end;
                    self.diags.push(Diagnostic::error(
                        Span::new(start.start, end),
                        format!(
                            "`{}{raw}` is too large: limits go up to {}",
                            cmp.symbol(),
                            u32::MAX
                        ),
                    ));
                    return None;
                }
                let Tok::Number(n) = *self.peek() else {
                    self.error_here(&format!("a number after `{}`", cmp.symbol()));
                    return None;
                };
                let whole = self.bump().span;
                // `>5.5`: one error for the decimal, not one per token.
                if *self.peek() == Tok::Dot
                    && self.span().start == whole.end
                    && matches!(self.peek_at(1), Tok::Number(_))
                    && self.toks[self.pos + 1].span.start == whole.end + 1
                {
                    self.bump();
                    let end = self.bump().span.end;
                    let raw = &self.src[whole.start..end];
                    let words = match cmp {
                        Cmp::Gt => "more than",
                        Cmp::Ge => "at least",
                        Cmp::Lt => "less than",
                        Cmp::Le => "at most",
                        Cmp::Eq => "exactly",
                    };
                    self.diags.push(Diagnostic::error(
                        Span::new(start.start, end),
                        format!(
                            "limits are whole numbers, so `{}{raw}` isn't one; say it in words instead, like \"{words} {raw}\"",
                            cmp.symbol()
                        ),
                    ));
                    return None;
                }
                ArgKind::Limit(cmp, n)
            }
            // `+"ada"` must be accepted, `-"a b"` must be rejected.
            sign @ (Tok::Plus | Tok::Minus) => {
                self.bump();
                let Some((value, _)) = self.string() else {
                    self.error_here("a quoted example after `+`/`-`, like `+\"ada\"`");
                    return None;
                };
                let accepted = sign == Tok::Plus;
                let written = format!("{}{value:?}", if accepted { '+' } else { '-' });
                let reports = self.reports(&written)?;
                ArgKind::Example {
                    accepted,
                    value,
                    literal: false,
                    reports,
                }
            }
            // `-=>="{ ok: false }"`: what each rejected example reports.
            Tok::Verdict { accepted } => {
                let sign = if accepted { '+' } else { '-' };
                let value = self.reported(start, &sign.to_string())?;
                ArgKind::Verdict { accepted, value }
            }
            // `+=1.5` / `-=NaN`: an example that is a value, not text.
            Tok::Literal { accepted, raw } => {
                let span = self.bump().span;
                let sign = if accepted { '+' } else { '-' };
                if !is_literal(&raw) {
                    let message = match self.peek() {
                        Tok::Str(s) if raw.is_empty() => format!(
                            "`{sign}=` takes a bare value; for the text {s:?}, write `{sign}{s:?}`"
                        ),
                        _ if raw.is_empty() => format!(
                            "expected a value right after `{sign}=`, like `{sign}=1.5`, `{sign}=-1` or `{sign}=null`"
                        ),
                        _ => format!(
                            "`{sign}={raw}` isn't a value: write a number (`1`, `-1.5`, `1e3`) or `true`, `false`, `null`, `NaN` or `Infinity`, or quote text: `{sign}{raw:?}`"
                        ),
                    };
                    self.diags.push(Diagnostic::error(span, message));
                    return None;
                }
                let reports = self.reports(&format!("{sign}={raw}"))?;
                ArgKind::Example {
                    accepted,
                    value: raw,
                    literal: true,
                    reports,
                }
            }
            // `|null`: a value the field also takes, whatever its limits say.
            Tok::Or { raw } => {
                let span = self.bump().span;
                if !is_literal(&raw) {
                    let message = match self.peek() {
                        Tok::Str(s) if raw.is_empty() => format!(
                            "`|` takes a bare value, like `|null` or `|0`, not text like {s:?}"
                        ),
                        _ if raw.is_empty() => {
                            "expected a value right after `|`, like `|null` or `|0`".to_string()
                        }
                        _ => format!(
                            "`|{raw}` isn't a value: write `null`, `true`, `false`, `NaN`, `Infinity` or a number, like `|null` or `|0`"
                        ),
                    };
                    self.diags.push(Diagnostic::error(span, message));
                    return None;
                }
                ArgKind::Or(raw)
            }
            // `^"on a fresh cart"`: a step each example is tried after.
            Tok::Caret => {
                self.bump();
                let Some((s, _)) = self.string() else {
                    self.error_here("a quoted step after `^`, like `^\"on a fresh cart\"`");
                    return None;
                };
                ArgKind::Given(s)
            }
            Tok::Bang => {
                self.bump();
                let Some((s, _)) = self.string() else {
                    self.error_here("a quoted string after `!`, like `!\" \"`");
                    return None;
                };
                ArgKind::NotContains(s)
            }
            Tok::Str(s) => {
                self.bump();
                ArgKind::Matches(s)
            }
            _ => {
                self.error_here(
                    "a capability, `[actions]`, a limit like `>1`, `!\"...\"`, `|null` or a quoted rule",
                );
                return None;
            }
        };
        Some(Arg {
            kind,
            span: Span::new(start.start, self.prev_end()),
            notes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(src: &str) -> Document {
        let (doc, d) = parse(src);
        assert!(d.is_empty(), "unexpected diagnostics: {d:?}");
        doc
    }

    #[test]
    fn button() {
        let doc = ok(r#"<button @click="increment" @* />"#);
        let b = &doc.nodes[0];
        assert_eq!(b.tag.name, "button");
        assert_eq!(b.events.len(), 2);
        assert_eq!(b.events[0].handler.as_ref().unwrap().0, "increment");
        assert!(matches!(b.events[1].name, EventName::All(_)));
    }

    #[test]
    fn table_with_rows() {
        let doc = ok(
            r#"<table="employees" #id(sort, filter) #more([add, remove, update])>
            <row* @~hover @~+click @&~-tap/></table>"#,
        );
        let t = &doc.nodes[0];
        assert_eq!(t.binding.as_ref().unwrap().0, "employees");
        assert_eq!(t.fields.len(), 2);
        assert!(matches!(&t.fields[1].args[0].kind, ArgKind::Actions(a) if a.len() == 3));
        let row = &t.children[0];
        assert_eq!(row.events[0].anim, Some(Speed::Normal));
        assert_eq!(row.events[1].anim, Some(Speed::Fast));
        assert!(row.events[2].background && row.events[2].anim == Some(Speed::Slow));
        assert!(!row.events[0].background);
    }

    #[test]
    fn form_rules() {
        let doc = ok(
            r#"<form #firstname(>1, <=32, !" ")->"lowercased + sanitized" #lastname->firstname #email("email") />"#,
        );
        let f = &doc.nodes[0].fields;
        assert_eq!(f[0].args[0].kind, ArgKind::Limit(Cmp::Gt, 1));
        assert_eq!(f[0].args[1].kind, ArgKind::Limit(Cmp::Le, 32));
        assert_eq!(f[0].args[2].kind, ArgKind::NotContains(" ".into()));
        assert!(matches!(&f[1].transform, Some(Transform::Inherit(i)) if i.name == "firstname"));
        assert_eq!(f[2].args[0].kind, ArgKind::Matches("email".into()));
    }

    #[test]
    fn names_and_refs() {
        let doc = ok(r#"<button:share->ui.buttons.like=photos @tap />"#);
        let n = &doc.nodes[0];
        assert_eq!(n.name.as_ref().unwrap().name, "share");
        let r = n.base.as_ref().unwrap();
        assert_eq!(r.text(), "ui.buttons.like");
        assert_eq!(r.file().as_deref(), Some("ui/buttons.stoic"));
        assert_eq!(r.name(), "like");
        assert_eq!(n.binding.as_ref().unwrap().0, "photos");
        assert_eq!(ok("<a->b/>").nodes[0].base.as_ref().unwrap().file(), None);

        let r = ok(r#"<a->my-ui."buttons v2".2024-set.like />"#).nodes[0]
            .base
            .clone()
            .unwrap();
        assert_eq!(r.file().as_deref(), Some("my-ui/buttons v2/2024-set.stoic"));
        assert_eq!(r.text(), r#"my-ui."buttons v2".2024-set.like"#);
    }

    #[test]
    fn field_refs_and_repetition() {
        let doc =
            ok(r#"<table=orders #user=db.users(index) #home="https://x"><row*:line /></table>"#);
        let f = &doc.nodes[0].fields;
        assert_eq!(f[0].value.as_ref().unwrap().display(), "db.users");
        assert!(matches!(&f[0].args[0].kind, ArgKind::Capability(c) if c.name == "index"));
        assert_eq!(f[1].value.as_ref().unwrap().display(), "https://x");

        // `=` before or after the parentheses.
        let deps = ok(r#"<deps #a="^3"(dev) #b(dev)="^3" />"#);
        for f in &deps.nodes[0].fields {
            assert_eq!(f.value.as_ref().unwrap().display(), "^3");
            assert_eq!(f.args.len(), 1);
        }
        let (_, d) = parse(r#"<deps #a="1"(dev)="2" />"#);
        assert!(d[0].message.contains("already has a value"), "{d:?}");
        let row = &doc.nodes[0].children[0];
        assert!(row.repeated && !doc.nodes[0].repeated);
        assert_eq!(row.name.as_ref().unwrap().name, "line");
    }

    #[test]
    fn old_amp_speed_syntax_points_to_tilde() {
        let (doc, d) = parse("<b @&+click />");
        assert_eq!(doc.nodes[0].events.len(), 1);
        assert_eq!(d.len(), 1);
        assert!(d[0].message.contains("`~+`"), "{d:?}");
    }

    #[test]
    fn notes_touch_what_they_describe() {
        let doc = ok(
            r#"<button"pill shaped" @click"debounce 300ms"="save" #email"work only"("email") #c(sort"newest first", [refund"needs approval", view])>
            <row*"zebra stripes" /><b:x"named" /></button>"#,
        );
        let n = &doc.nodes[0];
        assert_eq!(n.note.as_deref(), Some("pill shaped"));
        assert_eq!(n.events[0].note.as_deref(), Some("debounce 300ms"));
        assert_eq!(n.events[0].handler.as_ref().unwrap().0, "save");
        assert_eq!(n.fields[0].note.as_deref(), Some("work only"));
        assert_eq!(n.fields[0].args[0].kind, ArgKind::Matches("email".into()));
        assert_eq!(
            n.fields[1].args[0].notes,
            vec![("sort".into(), "newest first".into())]
        );
        assert_eq!(
            n.fields[1].args[1].notes,
            vec![("refund".into(), "needs approval".into())]
        );
        assert_eq!(n.children[0].note.as_deref(), Some("zebra stripes"));
        assert_eq!(n.children[1].note.as_deref(), Some("named"));

        // With a space it's not a note: `<b "x">` is an error.
        let (_, d) = parse(r#"<b "x" />"#);
        assert_eq!(d.len(), 1, "{d:?}");
    }

    #[test]
    fn examples_and_expectations() {
        let doc = ok(r#"<form:signup #username(>=3, +"ada", -"a b") @submit />
<test:ok=signup #username="ada" @submit =>"account exists" =>!"error shown" />
<test:x=forms.signup @submit =>"y" />"#);
        let f = &doc.nodes[0].fields[0];
        assert_eq!(
            f.args[1].kind,
            ArgKind::Example {
                accepted: true,
                value: "ada".into(),
                literal: false,
                reports: None,
            }
        );
        assert_eq!(
            f.args[2].kind,
            ArgKind::Example {
                accepted: false,
                value: "a b".into(),
                literal: false,
                reports: None,
            }
        );
        let t = &doc.nodes[1];
        assert_eq!(t.binding_ref.as_ref().unwrap().text(), "signup");
        assert_eq!(t.expects.len(), 2);
        assert!(!t.expects[0].negated && t.expects[1].negated);
        assert_eq!(t.expects[1].text, "error shown");
        assert_eq!(
            doc.nodes[2].binding_ref.as_ref().unwrap().file().as_deref(),
            Some("forms.stoic")
        );
    }

    #[test]
    fn checked_expectations() {
        let src =
            r#"<test:t=a @go =>"saved" =>="{ ok: true }" =>total = '1800' => = "x" =>!"no" />"#;
        let doc = ok(src);
        let x = &doc.nodes[0].expects;
        let got: Vec<(bool, bool, Option<&str>, &str)> = x
            .iter()
            .map(|e| {
                let label = e.label.as_ref().map(|l| l.name.as_str());
                (e.exact, e.negated, label, e.text.as_str())
            })
            .collect();
        assert_eq!(
            got,
            [
                (false, false, None, "saved"),
                (true, false, None, "{ ok: true }"),
                (true, false, Some("total"), "1800"),
                (true, false, None, "x"),
                (false, true, None, "no"),
            ]
        );
        assert_eq!(&src[x[2].span.start..x[2].span.end], "=>total = '1800'");
        let l = x[2].label.as_ref().unwrap().span;
        assert_eq!(&src[l.start..l.end], "total");
    }

    #[test]
    fn checked_expectations_need_a_value_and_cant_be_negated() {
        let (doc, d) = parse(r#"<test:t=a @go =>!="1" =>!n="2" =>"ok" />"#);
        assert_eq!(doc.nodes[0].expects.len(), 1, "the others are dropped");
        assert_eq!(d.len(), 2, "{d:?}");
        assert!(
            d[0].message
                .starts_with("`=>!` can't take a value to compare")
        );
        let (_, d) = parse(r#"<test:t=a @go =>total= />"#);
        assert_eq!(
            d[0].message,
            "expected the exact value, quoted, like `=>=\"{ ok: true }\"`, found `/>`"
        );
        // A word without `=` is still not an expectation.
        let (_, d) = parse(r#"<test:t=a @go =>saved />"#);
        assert!(d[0].message.contains("a quoted expectation"), "{d:?}");
    }

    #[test]
    fn example_verdicts() {
        let doc = ok(r#"<f #u(-=1.5=>="V", +"x"=>="Y", +=>="ok", -=>="no", -=0) />"#);
        let kinds: Vec<&ArgKind> = doc.nodes[0].fields[0]
            .args
            .iter()
            .map(|a| &a.kind)
            .collect();
        assert_eq!(
            kinds,
            [
                &ArgKind::Example {
                    accepted: false,
                    value: "1.5".into(),
                    literal: true,
                    reports: Some("V".into()),
                },
                &ArgKind::Example {
                    accepted: true,
                    value: "x".into(),
                    literal: false,
                    reports: Some("Y".into()),
                },
                &ArgKind::Verdict {
                    accepted: true,
                    value: "ok".into(),
                },
                &ArgKind::Verdict {
                    accepted: false,
                    value: "no".into(),
                },
                &ArgKind::Example {
                    accepted: false,
                    value: "0".into(),
                    literal: true,
                    reports: None,
                },
            ]
        );
        // Words, a label or `!` are refused: a verdict is a checked value.
        for (src, msg) in [
            (
                r#"<f #u(-=>"QTY") />"#,
                "what an example reports is compared, so write it as a checked value: `-=>=\"QTY\"`",
            ),
            (
                r#"<f #u(+"x"=>"Y") />"#,
                "what an example reports is compared, so write it as a checked value: `+\"x\"=>=\"Y\"`",
            ),
            (
                r#"<f #u(-=0=>code="Y") />"#,
                "an example reports one value, unlabelled, which must happen: `-=0=>=\"…\"`",
            ),
        ] {
            let (_, d) = parse(src);
            assert_eq!(d.len(), 1, "{src}: {d:?}");
            assert_eq!(d[0].message, msg, "{src}");
        }
    }

    #[test]
    fn literal_examples() {
        let doc =
            ok(r#"<f #n(>=1, +=1, -=-1, -=1.5, +=1e3, -=+2, -=NaN, -=-Infinity, +=null, +"1") />"#);
        let got: Vec<(bool, &str, bool)> = doc.nodes[0].fields[0].args[1..]
            .iter()
            .map(|a| match &a.kind {
                ArgKind::Example {
                    accepted,
                    value,
                    literal,
                    ..
                } => (*accepted, value.as_str(), *literal),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            got,
            [
                (true, "1", true),
                (false, "-1", true),
                (false, "1.5", true),
                (true, "1e3", true),
                (false, "+2", true),
                (false, "NaN", true),
                (false, "-Infinity", true),
                (true, "null", true),
                (true, "1", false),
            ]
        );
        assert_eq!(doc.nodes[0].fields[0].args[2].span, Span::new(16, 20));

        let messages =
            |src: &str| -> Vec<String> { parse(src).1.into_iter().map(|d| d.message).collect() };
        assert_eq!(
            messages(r#"<f #n(+="1", -=1) />"#),
            ["`+=` takes a bare value; for the text \"1\", write `+\"1\"`"]
        );
        assert_eq!(
            messages("<f #n(-= 1) />"),
            ["expected a value right after `-=`, like `-=1.5`, `-=-1` or `-=null`"]
        );
        assert_eq!(messages("<f #n(-=1.5.2, +=abc, +=1.) />").len(), 3);
        assert!(messages("<f #n(+=abc) />")[0].contains("quote text: `+\"abc\"`"));
        // Everything else lexes as before.
        ok(r#"<a:b->c #-x #y(+"1", -"2", =3) @~-z /><t:t=b @z =>"ok" />"#);
    }

    #[test]
    fn or_values() {
        let doc = ok(r#"<f #n(>=1, |null, |0,|-1.5) />"#);
        let args = &doc.nodes[0].fields[0].args;
        let kinds: Vec<&ArgKind> = args.iter().map(|a| &a.kind).collect();
        assert_eq!(
            kinds[1..],
            [
                &ArgKind::Or("null".into()),
                &ArgKind::Or("0".into()),
                &ArgKind::Or("-1.5".into())
            ]
        );
        assert_eq!(args[1].span, Span::new(11, 16));

        let messages =
            |src: &str| -> Vec<String> { parse(src).1.into_iter().map(|d| d.message).collect() };
        assert_eq!(
            messages("<f #n(| null) />"),
            ["expected a value right after `|`, like `|null` or `|0`"]
        );
        assert_eq!(
            messages(r#"<f #n(|"none") />"#),
            ["`|` takes a bare value, like `|null` or `|0`, not text like \"none\""]
        );
        assert!(messages("<f #n(|nil) />")[0].starts_with("`|nil` isn't a value"));
        // Only inside a field's arguments.
        assert!(!messages("<f |null />").is_empty());
    }

    #[test]
    fn given_steps_on_fields() {
        let doc =
            ok(r#"<cart #qty(^"on a fresh cart", >=1, ^'then add(value)', +"1") #b(^"x")->qty />"#);
        let kinds: Vec<&ArgKind> = doc.nodes[0].fields[0]
            .args
            .iter()
            .map(|a| &a.kind)
            .collect();
        assert_eq!(kinds[0], &ArgKind::Given("on a fresh cart".into()));
        assert_eq!(kinds[2], &ArgKind::Given("then add(value)".into()));
        assert_eq!(doc.nodes[0].fields[0].args[0].span, Span::new(11, 29));
        assert!(doc.nodes[0].givens.is_empty());

        let (doc, d) = parse(r#"<cart #qty(^, +"1") #n />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(
            d[0].message,
            "expected a quoted step after `^`, like `^\"on a fresh cart\"`, found `,`"
        );
        assert_eq!(doc.nodes[0].fields[0].args.len(), 1);
        assert_eq!(doc.nodes[0].fields.len(), 2);
    }

    #[test]
    fn literals_are_recognized() {
        for yes in [
            "0",
            "12",
            "-1",
            "+1",
            "1.5",
            "-0.5",
            "1e3",
            "1E-3",
            "2.5e+10",
            "true",
            "false",
            "null",
            "NaN",
            "Infinity",
            "-Infinity",
            "+Infinity",
        ] {
            assert!(is_literal(yes), "{yes}");
        }
        for no in [
            "", "-", "1.", ".5", "1e", "1e+", "abc", "True", "nan", "inf", "-NaN", "1_000", "0x10",
            "1-2", "--1",
        ] {
            assert!(!is_literal(no), "{no}");
        }
    }

    #[test]
    fn given_steps() {
        let doc = ok(r#"<test:t=a ^"ada signed up" #u="x" ^'then bob' @go =>"ok" />"#);
        let t = &doc.nodes[0];
        let steps: Vec<&str> = t.givens.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(steps, ["ada signed up", "then bob"]);
        assert_eq!(t.givens[0].span, Span::new(10, 26));
        assert_eq!(t.fields.len(), 1);

        let (doc, d) = parse(r#"<test:t=a ^ #u="x" @go =>"ok" />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(
            d[0].message,
            "expected a quoted step, like `^\"ada signed up\"`, found `#`"
        );
        assert_eq!(doc.nodes[0].fields.len(), 1);
    }

    #[test]
    fn removal_markers() {
        let src = r#"<service:worker->api #-database @-crash @-* #replicas(>=1) @&message=work />"#;
        let doc = ok(src);
        let n = &doc.nodes[0];
        let removals: Vec<_> = n
            .removals
            .iter()
            .map(|r| (r.kind, r.name.name.as_str(), &src[r.span.start..r.span.end]))
            .collect();
        assert_eq!(
            removals,
            vec![
                (RemovalKind::Field, "database", "#-database"),
                (RemovalKind::Event, "crash", "@-crash"),
                (RemovalKind::Event, "*", "@-*"),
            ]
        );
        assert_eq!(
            &src[n.removals[0].name.span.start..n.removals[0].name.span.end],
            "database"
        );
        // Removals aren't fields or events.
        assert_eq!(n.fields.len(), 1);
        assert_eq!(n.events.len(), 1);
        assert!(n.events[0].background);
    }

    #[test]
    fn slow_animation_is_not_a_removal() {
        let doc = ok("<row @~-hover @&~-tap @~+click />");
        let n = &doc.nodes[0];
        assert!(n.removals.is_empty());
        assert_eq!(n.events.len(), 3);
        assert_eq!(n.events[0].anim, Some(Speed::Slow));
        assert!(matches!(&n.events[0].name, EventName::Named(i) if i.name == "hover"));
        assert!(n.events[1].background && n.events[1].anim == Some(Speed::Slow));
        assert_eq!(n.events[2].anim, Some(Speed::Fast));

        // `&-` is still the old-syntax error, not a removal.
        let (doc, d) = parse("<b @&-click />");
        assert!(doc.nodes[0].removals.is_empty());
        assert!(d[0].message.contains("`~-`"), "{d:?}");
    }

    #[test]
    fn bad_removals() {
        // `-` must touch the sigil.
        let (doc, d) = parse("<a->b # -x />");
        assert!(doc.nodes[0].removals.is_empty());
        assert_eq!(d.len(), 1, "{d:?}");

        let (doc, d) = parse("<a->b #- />");
        assert!(doc.nodes[0].removals.is_empty());
        assert!(d[0].message.contains("field name after `#-`"), "{d:?}");

        // `#-*` isn't a thing; `@-*` is.
        let (_, d) = parse("<a->b #-* />");
        assert_eq!(d.len(), 1, "{d:?}");

        // A removal takes no value, rules or handler, but is kept.
        for src in [
            r#"<a->b #-x="1" #y />"#,
            "<a->b #-x(sort) #y />",
            "<a->b @-x=go #y />",
        ] {
            let (doc, d) = parse(src);
            assert_eq!(d.len(), 1, "{src}: {d:?}");
            assert!(d[0].message.contains("can't take anything else"), "{d:?}");
            assert_eq!(doc.nodes[0].removals.len(), 1, "{src}");
            assert_eq!(doc.nodes[0].fields.len(), 1, "{src}");
        }
    }

    #[test]
    fn field_strictness_markers() {
        let doc = ok(
            r#"<form #email!("email", !"+") #bio?(<=500) #name #work!"work only"("email") #a?->name />"#,
        );
        let f = &doc.nodes[0].fields;
        assert_eq!(f[0].strictness, Some(Strictness::Strict));
        // `!" "` inside the parentheses still means "must not contain".
        assert_eq!(f[0].args[1].kind, ArgKind::NotContains("+".into()));
        assert_eq!(f[1].strictness, Some(Strictness::Soft));
        assert_eq!(f[2].strictness, None);
        // name, marker, note
        assert_eq!(f[3].strictness, Some(Strictness::Strict));
        assert_eq!(f[3].note.as_deref(), Some("work only"));
        assert_eq!(f[4].strictness, Some(Strictness::Soft));
        assert!(matches!(&f[4].transform, Some(Transform::Inherit(i)) if i.name == "name"));

        // The marker must touch the name, and goes before the note.
        let (doc, d) = parse(r#"<form #email !("email") />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains("must touch the name"), "{d:?}");
        assert_eq!(doc.nodes[0].fields[0].args.len(), 1);
        let (doc, d) = parse(r#"<form #email"work only"!("email") />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains(r#"`#email!"…"`"#), "{d:?}");
        assert_eq!(doc.nodes[0].fields[0].strictness, Some(Strictness::Strict));

        // A removal takes no marker.
        let (_, d) = parse("<a->b #-x! />");
        assert!(d[0].message.contains("can't take anything else"), "{d:?}");
    }

    #[test]
    fn event_and_element_strictness_markers() {
        let doc = ok(
            r#"<form!:signup"one page" @submit!="create account" @~hover? @click @*!><row?* /><b? /></form>"#,
        );
        let n = &doc.nodes[0];
        assert_eq!(n.strictness, Some(Strictness::Strict));
        assert_eq!(n.name.as_ref().unwrap().name, "signup");
        assert_eq!(n.note.as_deref(), Some("one page"));
        let ev: Vec<_> = n.events.iter().map(|e| e.strictness).collect();
        assert_eq!(
            ev,
            vec![
                Some(Strictness::Strict),
                Some(Strictness::Soft),
                None,
                Some(Strictness::Strict)
            ]
        );
        assert_eq!(n.events[0].handler.as_ref().unwrap().0, "create account");
        assert_eq!(n.events[1].anim, Some(Speed::Normal));
        assert!(n.children[0].repeated);
        assert_eq!(n.children[0].strictness, Some(Strictness::Soft));
        assert_eq!(n.children[1].strictness, Some(Strictness::Soft));

        // name, marker, note on events and tags too.
        let doc = ok(r#"<form?"short" @click!"debounce"=save />"#);
        assert_eq!(doc.nodes[0].note.as_deref(), Some("short"));
        assert_eq!(doc.nodes[0].events[0].note.as_deref(), Some("debounce"));
        assert_eq!(doc.nodes[0].events[0].strictness, Some(Strictness::Strict));
        let (_, d) = parse(r#"<form @click"debounce"!=save />"#);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains(r#"`@click!"…"`"#), "{d:?}");
        let (_, d) = parse(r#"<form ? />"#);
        assert_eq!(d.len(), 1, "{d:?}");
    }

    #[test]
    fn bare_values() {
        let doc = ok(r#"<button @click="increment x" @blur=reset /> <text=x />"#);
        assert_eq!(
            doc.nodes[0].events[0].handler.as_ref().unwrap().0,
            "increment x"
        );
        assert_eq!(doc.nodes[0].events[1].handler.as_ref().unwrap().0, "reset");
        assert_eq!(doc.nodes[1].binding.as_ref().unwrap().0, "x");
    }

    #[test]
    fn unclosed_at_eof_is_a_warning() {
        let (doc, d) = parse("<form #email(\"email\")");
        assert_eq!(doc.nodes[0].fields.len(), 1);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].level, crate::span::Level::Warning);
    }

    #[test]
    fn recovers_and_reports_multiple() {
        let (doc, d) = parse("<form #a(>x) #b(sort) @=\"x\" />\n<button/>");
        assert_eq!(doc.nodes.len(), 2);
        assert_eq!(doc.nodes[0].fields.len(), 2);
        assert_eq!(d.len(), 2, "{d:?}");
    }

    #[test]
    fn arg_recovery_stops_at_tags() {
        let (doc, d) = parse("<p><a #b(1 </p>\n<q #z/>");
        assert_eq!(doc.nodes.len(), 2, "{doc:?}");
        assert_eq!(doc.nodes[0].tag.name, "p");
        assert_eq!(doc.nodes[0].children[0].tag.name, "a");
        assert_eq!(doc.nodes[1].tag.name, "q");
        assert_eq!(doc.nodes[1].fields[0].name.name, "z");
        assert!(d.iter().all(|d| !d.message.contains("</p>")), "{d:?}");

        let (doc, _) = parse("<a #b(1 <c/>");
        assert_eq!(doc.nodes.len(), 2, "{doc:?}");
        let (doc, _) = parse("<a #b(1 > <c/></a>");
        assert_eq!(doc.nodes[0].children.len(), 1, "{doc:?}");
    }

    #[test]
    fn nesting_is_limited() {
        fn depth(nodes: &[Node]) -> usize {
            nodes
                .iter()
                .map(|n| 1 + depth(&n.children))
                .max()
                .unwrap_or(0)
        }
        let deep = |n: usize| "<a>".repeat(n) + &"</a>".repeat(n);
        let (doc, d) = parse(&deep(MAX_DEPTH));
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(depth(&doc.nodes), MAX_DEPTH);

        let src = deep(MAX_DEPTH + 1) + "<b/>";
        let (doc, d) = parse(&src);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(
            d[0].message.contains("nested more than 256 levels"),
            "{d:?}"
        );
        assert_eq!(d[0].span.start, 3 * MAX_DEPTH);
        assert_eq!(depth(&doc.nodes), MAX_DEPTH);
        // Everything after the skipped element still parses.
        assert_eq!(doc.nodes.len(), 2);
        assert_eq!(doc.nodes[1].tag.name, "b");

        // `python3 -c "print('<a>'*2000)" | stoic` used to overflow the stack.
        let (doc, d) = parse(&"<a>".repeat(2000));
        assert_eq!(depth(&doc.nodes), MAX_DEPTH);
        assert_eq!(
            d.iter()
                .filter(|d| d.level == crate::span::Level::Error)
                .count(),
            1
        );

        // A `>` in a rule or a self-closing child doesn't confuse the skip.
        let src = "<a>".repeat(MAX_DEPTH - 1)
            + "<g><c #x(>1)><d/><e #y(<2) /></c></g><f/>"
            + &"</a>".repeat(MAX_DEPTH - 1);
        let (doc, d) = parse(&src);
        assert_eq!(d.len(), 1, "{d:?}");
        let mut n = &doc.nodes[0];
        while let [only] = n.children.as_slice() {
            n = only;
        }
        let tags: Vec<&str> = n.children.iter().map(|c| c.tag.name.as_str()).collect();
        assert_eq!(tags, vec!["g", "f"]);
        assert!(n.children[0].children.is_empty());
    }

    #[test]
    fn mismatched_close() {
        let (_, d) = parse("<table><row/></tabel>");
        assert_eq!(d.len(), 1);
        assert!(d[0].message.contains("mismatched"));
    }

    fn texts(cs: &[Comment]) -> Vec<&str> {
        cs.iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn kept_comments_attach_to_what_follows() {
        let doc = ok("<!--! about the file -->

<!--! about a --> <!-- private -->
<!--! also a -->
<a <!--! in a's tag --> #x <!--! before a's closer --> >
  <!--! about b -->
  <b />
  <!--! a's, a blank line after it -->

  <!--! c's, before it -->
  <c>
    <!--! c's, before its closer -->
  </c>
  <!--! a's, at its end -->
</a>
<!--! at the end of the file -->");
        let a = &doc.nodes[0];
        assert_eq!(
            texts(&a.comments),
            [
                "about a",
                "also a",
                "in a's tag",
                "before a's closer",
                "a's, a blank line after it",
                "a's, at its end"
            ]
        );
        assert_eq!(texts(&a.children[0].comments), ["about b"]);
        assert_eq!(
            texts(&a.children[1].comments),
            ["c's, before it", "c's, before its closer"]
        );
        assert_eq!(
            texts(&doc.comments),
            ["about the file", "at the end of the file"]
        );
        assert_eq!(&doc.comments[0].span, &Span::new(0, 24));
    }

    #[test]
    fn ordinary_and_empty_comments_are_not_kept() {
        let doc = ok("<!-- private -->\n<!--!-->\n<!-- ! spaced -->\n<a />");
        assert!(doc.comments.is_empty());
        assert!(doc.nodes[0].comments.is_empty());
    }

    #[test]
    fn a_blank_line_hidden_among_comments_still_counts() {
        // Between the kept comment and `<a>`: a private comment, then a
        // blank line. The comments' insides don't count as lines.
        let doc = ok("<!--! file -->\n<!-- x\n\ny -->\n\n<a />");
        assert_eq!(texts(&doc.comments), ["file"]);
        let doc = ok("<!--! a's -->\n<!-- x\n\ny -->\n<a />");
        assert_eq!(texts(&doc.nodes[0].comments), ["a's"]);
        // Multi-line text is kept, trimmed.
        let doc = ok("<!--!\n  one\n  two\n-->\n<a />");
        assert_eq!(texts(&doc.nodes[0].comments), ["one\n  two"]);
    }
}
