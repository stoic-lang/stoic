//! Hand-written tokenizer.

use crate::span::{Diagnostic, Span};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tok {
    Lt,       // <
    LtSlash,  // </
    Gt,       // >
    SlashGt,  // />
    Le,       // <=
    Ge,       // >=
    Eq,       // =
    At,       // @
    Hash,     // #
    Amp,      // &
    Tilde,    // ~
    Plus,     // +
    Minus,    // -
    Star,     // *
    Bang,     // !
    Question, // ?
    Arrow,    // ->
    FatArrow, // =>
    Caret,    // ^
    LParen,
    RParen,
    LBrack,
    RBrack,
    Comma,
    Colon,
    Dot,
    Ident(String),
    Number(u32),
    /// Digits too many for a [`Tok::Number`], as written. Not an error
    /// here: a limit says it's too large, and a name (`->a-99999999999`)
    /// takes it as text.
    BigNumber(String),
    Str(String),
    /// `+=1.5` / `-=NaN`: an example given as a bare value, the `+=`/`-=`
    /// and what touches it as one token. `raw` is the run of `[A-Za-z0-9_.+-]`
    /// right after the `=`, as written (maybe empty, or not a valid value:
    /// the parser says so).
    Literal {
        accepted: bool,
        raw: String,
    },
    /// `+=>` / `-=>`: what a field's accepted (rejected) examples report,
    /// before its `="…"`: `-=>="{ ok: false }"`.
    Verdict {
        accepted: bool,
    },
    /// `|null` / `|0`: a value a field also takes, whatever its limits say.
    /// The `|` and what touches it are one token; `raw` is read as for
    /// [`Tok::Literal`] (maybe empty, or not a valid value: the parser says so).
    Or {
        raw: String,
    },
    Eof,
}

impl Tok {
    /// How the token is written, for error messages.
    pub fn describe(&self) -> String {
        match self {
            Tok::Lt => "`<`".into(),
            Tok::LtSlash => "`</`".into(),
            Tok::Gt => "`>`".into(),
            Tok::SlashGt => "`/>`".into(),
            Tok::Le => "`<=`".into(),
            Tok::Ge => "`>=`".into(),
            Tok::Eq => "`=`".into(),
            Tok::At => "`@`".into(),
            Tok::Hash => "`#`".into(),
            Tok::Amp => "`&`".into(),
            Tok::Tilde => "`~`".into(),
            Tok::Plus => "`+`".into(),
            Tok::Minus => "`-`".into(),
            Tok::Star => "`*`".into(),
            Tok::Bang => "`!`".into(),
            Tok::Question => "`?`".into(),
            Tok::Arrow => "`->`".into(),
            Tok::FatArrow => "`=>`".into(),
            Tok::Caret => "`^`".into(),
            Tok::LParen => "`(`".into(),
            Tok::RParen => "`)`".into(),
            Tok::LBrack => "`[`".into(),
            Tok::RBrack => "`]`".into(),
            Tok::Comma => "`,`".into(),
            Tok::Colon => "`:`".into(),
            Tok::Dot => "`.`".into(),
            Tok::Ident(s) => format!("`{s}`"),
            Tok::Number(n) => format!("`{n}`"),
            Tok::BigNumber(s) => format!("`{s}`"),
            Tok::Str(s) => format!("{s:?}"),
            Tok::Literal { accepted, raw } => {
                format!("`{}={raw}`", if *accepted { '+' } else { '-' })
            }
            Tok::Verdict { accepted } => format!("`{}=>`", if *accepted { '+' } else { '-' }),
            Tok::Or { raw } => format!("`|{raw}`"),
            Tok::Eof => "end of file".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
}

pub fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

pub fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Tokenize the whole input. Always ends with an `Eof` token; lexical errors
/// are reported and the offending character is skipped.
pub fn lex(src: &str) -> (Vec<Token>, Vec<Diagnostic>) {
    let (toks, _, diags) = lex_with_comments(src);
    (toks, diags)
}

/// Whether a line break, `\n` or `\r\n`, starts at byte `i` of `src`.
fn line_break(src: &str, i: usize) -> bool {
    let rest = &src.as_bytes()[i..];
    rest.starts_with(b"\n") || rest.starts_with(b"\r\n")
}

/// The text of a kept comment, `<!--! … -->` (a `!` right after `<!--`),
/// trimmed: `None` for an ordinary comment. `comment` is its whole source.
pub fn kept_comment(comment: &str) -> Option<&str> {
    let body = comment.strip_prefix("<!--!")?;
    Some(body.strip_suffix("-->").unwrap_or(body).trim())
}

/// [`lex`], also returning the span of every `<!-- … -->` comment, in order.
/// Comments never become tokens; the formatter re-attaches them by position.
pub fn lex_with_comments(src: &str) -> (Vec<Token>, Vec<Span>, Vec<Diagnostic>) {
    // Specs run 3–6 bytes per token. Reserving up front avoids growing a
    // multi-megabyte buffer by realloc, which on macOS leaves the server
    // holding hundreds of megabytes after a few dozen keystrokes.
    let mut toks = Vec::with_capacity(src.len() / 3 + 16);
    let mut comments = Vec::new();
    let mut diags = Vec::new();
    let mut it = src.char_indices().peekable();
    let mut conflicts = Conflicts::default();

    while let Some(&(start, c)) = it.peek() {
        // Git conflict markers, at the start of a line: skipped, and each
        // conflict reported once rather than as a `<` or `>` per character.
        // Both sides' lines are read as usual; a diff3 base section (from
        // `|||||||` to `=======`) is neither side's, and is skipped.
        let line_start = start == 0 || src.as_bytes()[start - 1] == b'\n';
        if line_start && let Some(marker) = conflict_marker(&src[start..]) {
            let end = src[start..].find('\n').map_or(src.len(), |i| start + i);
            let span = Span::new(start, start + src[start..end].trim_end().len());
            conflicts.marker(src, marker, span, &mut diags);
            while it.peek().is_some_and(|&(i, _)| i < end) {
                it.next();
            }
            continue;
        }
        if conflicts.in_base {
            let end = src[start..].find('\n').map_or(src.len(), |i| start + i + 1);
            while it.peek().is_some_and(|&(i, _)| i < end) {
                it.next();
            }
            continue;
        }
        if c.is_whitespace() {
            it.next();
            continue;
        }
        // <!-- comments -->. The closer is searched for after the opener,
        // so the opener's dashes never count: `<!--->` is unterminated.
        if src[start..].starts_with("<!--") {
            match src[start + 4..].find("-->") {
                Some(rel) => {
                    let end = start + 4 + rel + 3;
                    comments.push(Span::new(start, end));
                    while it.peek().is_some_and(|&(i, _)| i < end) {
                        it.next();
                    }
                }
                None => {
                    diags.push(Diagnostic::error(
                        Span::new(start, src.len()),
                        "unterminated comment",
                    ));
                    break;
                }
            }
            continue;
        }

        it.next();
        let next = it.peek().map(|&(_, c)| c);
        let two = |tok: Tok, it: &mut std::iter::Peekable<std::str::CharIndices>| {
            it.next();
            Token {
                tok,
                span: Span::new(start, start + 2),
            }
        };
        let one = |tok: Tok| Token {
            tok,
            span: Span::new(start, start + c.len_utf8()),
        };

        // `+=VALUE` / `-=VALUE`: a literal example. `+=` and `-=` mean
        // nothing else (`+` and `-` are never followed by `=` in any other
        // construct), so they're read here, with the value that touches them.
        // `|VALUE` (a value a field also takes) is read the same way.
        // `+=>` / `-=>`: a field's verdict for its accepted (rejected)
        // examples, never a literal: no value starts with `>`.
        if matches!(c, '+' | '-') && src[start + 1..].starts_with("=>") {
            it.next();
            it.next();
            toks.push(Token {
                tok: Tok::Verdict { accepted: c == '+' },
                span: Span::new(start, start + 3),
            });
            continue;
        }
        let or = c == '|';
        if or || (matches!(c, '+' | '-') && next == Some('=')) {
            let opener = if or { 1 } else { 2 };
            if !or {
                it.next();
            }
            let mut end = start + opener;
            while let Some(&(i, d)) = it.peek() {
                if !(d.is_ascii_alphanumeric() || matches!(d, '_' | '.' | '+' | '-')) {
                    break;
                }
                end = i + 1;
                it.next();
            }
            let raw = src[start + opener..end].to_string();
            toks.push(Token {
                tok: if or {
                    Tok::Or { raw }
                } else {
                    Tok::Literal {
                        accepted: c == '+',
                        raw,
                    }
                },
                span: Span::new(start, end),
            });
            continue;
        }

        let token = match c {
            '<' if next == Some('/') => two(Tok::LtSlash, &mut it),
            '<' if next == Some('=') => two(Tok::Le, &mut it),
            '<' => one(Tok::Lt),
            '>' if next == Some('=') => two(Tok::Ge, &mut it),
            '>' => one(Tok::Gt),
            '/' if next == Some('>') => two(Tok::SlashGt, &mut it),
            '-' if next == Some('>') => two(Tok::Arrow, &mut it),
            '-' => one(Tok::Minus),
            '=' if next == Some('>') => two(Tok::FatArrow, &mut it),
            '=' => one(Tok::Eq),
            '@' => one(Tok::At),
            '#' => one(Tok::Hash),
            '&' => one(Tok::Amp),
            '~' => one(Tok::Tilde),
            '^' => one(Tok::Caret),
            '+' => one(Tok::Plus),
            '*' => one(Tok::Star),
            '!' => one(Tok::Bang),
            '?' => one(Tok::Question),
            '(' => one(Tok::LParen),
            ')' => one(Tok::RParen),
            '[' => one(Tok::LBrack),
            ']' => one(Tok::RBrack),
            ',' => one(Tok::Comma),
            ':' => one(Tok::Colon),
            '.' => one(Tok::Dot),
            '"' | '\'' => {
                let quote = c;
                let mut value = String::new();
                let mut end = None;
                let mut stop = src.len();
                while let Some(&(i, ch)) = it.peek() {
                    // Strings don't span lines; stopping at the newline (`\n`
                    // or `\r\n`) keeps the rest of the file lexing sensibly.
                    if line_break(src, i) {
                        stop = i;
                        break;
                    }
                    it.next();
                    if ch == quote {
                        end = Some(i + 1);
                        break;
                    }
                    if ch == '\\' {
                        // A backslash doesn't escape a newline: the string
                        // still ends there, unterminated.
                        if let Some(&(i, _)) = it.peek()
                            && line_break(src, i)
                        {
                            stop = i;
                            break;
                        }
                        match it.next() {
                            Some((_, 'n')) => value.push('\n'),
                            Some((_, 't')) => value.push('\t'),
                            Some((_, e)) => value.push(e),
                            None => {}
                        }
                    } else {
                        value.push(ch);
                    }
                }
                let span = Span::new(start, end.unwrap_or(stop));
                if end.is_none() {
                    diags.push(Diagnostic::error(span, "unterminated string"));
                }
                Token {
                    tok: Tok::Str(value),
                    span,
                }
            }
            c if c.is_ascii_digit() => {
                let mut end = start + 1;
                while let Some(&(i, d)) = it.peek() {
                    if !d.is_ascii_digit() {
                        break;
                    }
                    end = i + 1;
                    it.next();
                }
                let span = Span::new(start, end);
                match src[start..end].parse() {
                    Ok(n) => Token {
                        tok: Tok::Number(n),
                        span,
                    },
                    Err(_) => Token {
                        tok: Tok::BigNumber(src[start..end].to_string()),
                        span,
                    },
                }
            }
            c if is_ident_start(c) => {
                let mut end = start + c.len_utf8();
                while let Some(&(i, d)) = it.peek() {
                    if !is_ident_char(d) {
                        break;
                    }
                    end = i + d.len_utf8();
                    it.next();
                }
                Token {
                    tok: Tok::Ident(src[start..end].to_string()),
                    span: Span::new(start, end),
                }
            }
            other => {
                diags.push(Diagnostic::error(
                    Span::new(start, start + other.len_utf8()),
                    format!("unexpected character `{other}`"),
                ));
                continue;
            }
        };
        toks.push(token);
    }

    conflicts.finish(src, &mut diags);
    diags.sort_by_key(|d| d.span.start);
    toks.push(Token {
        tok: Tok::Eof,
        span: Span::new(src.len(), src.len()),
    });
    (toks, comments, diags)
}

/// The marker character when `rest` (a line's start) is a git conflict
/// marker: exactly 7 of `<`, `|`, `=` or `>`, then the end of the line or a
/// space and a label (`<<<<<<< HEAD`, `>>>>>>> feature`, `||||||| base`).
fn conflict_marker(rest: &str) -> Option<char> {
    let c = rest.chars().next().filter(|c| "<|=>".contains(*c))?;
    let after = rest.get(7..)?;
    if !rest[..7].chars().all(|d| d == c) {
        return None;
    }
    match after.chars().next() {
        None | Some(' ' | '\t' | '\r' | '\n') => Some(c),
        Some(_) => None,
    }
}

/// The conflict blocks seen so far: one error per block, at its first line.
#[derive(Default)]
struct Conflicts {
    /// The span of the line that opened the block being read: its
    /// `<<<<<<<`, or a stray `|||||||`/`=======` whose opener was deleted.
    open: Option<Span>,
    /// Between a `|||||||` and the `=======` after it: the common
    /// ancestor's lines, skipped.
    in_base: bool,
}

impl Conflicts {
    fn marker(&mut self, src: &str, marker: char, span: Span, diags: &mut Vec<Diagnostic>) {
        self.in_base = marker == '|';
        match (marker, self.open) {
            // A new conflict before the last one closed.
            ('<', Some(_)) => {
                self.finish(src, diags);
                self.open = Some(span);
            }
            ('>', Some(open)) => {
                diags.push(conflict(
                    open,
                    format!(
                        "unresolved git conflict (lines {}–{}): resolve it, then relock",
                        line_of(src, open.start),
                        line_of(src, span.start)
                    ),
                ));
                self.open = None;
            }
            // A lone `>>>>>>>`, its block's other markers already deleted.
            ('>', None) => diags.push(conflict(
                span,
                format!(
                    "unresolved git conflict (line {}): resolve it, then relock",
                    line_of(src, span.start)
                ),
            )),
            (_, None) => self.open = Some(span),
            // `|||||||` and `=======` inside a block.
            (_, Some(_)) => {}
        }
    }

    /// A block still open at the end of the file (or at the next `<<<<<<<`).
    fn finish(&mut self, src: &str, diags: &mut Vec<Diagnostic>) {
        self.in_base = false;
        if let Some(open) = self.open.take() {
            diags.push(conflict(
                open,
                format!(
                    "unresolved git conflict (from line {}, with no closing `>>>>>>>`): \
                     resolve it, then relock",
                    line_of(src, open.start)
                ),
            ));
        }
    }
}

fn conflict(span: Span, message: String) -> Diagnostic {
    Diagnostic::error(span, message).with_code(crate::span::code::GIT_CONFLICT)
}

/// The 1-based line of byte `pos`.
fn line_of(src: &str, pos: usize) -> usize {
    src.as_bytes()[..pos]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<Tok> {
        let (t, d) = lex(src);
        assert!(d.is_empty(), "{d:?}");
        t.into_iter().map(|t| t.tok).collect()
    }

    #[test]
    fn operators() {
        use Tok::*;
        assert_eq!(
            kinds(r#"<row @&+click/></row> #a(>1, <=32, !" ")->b"#),
            vec![
                Lt,
                Ident("row".into()),
                At,
                Amp,
                Plus,
                Ident("click".into()),
                SlashGt,
                LtSlash,
                Ident("row".into()),
                Gt,
                Hash,
                Ident("a".into()),
                LParen,
                Gt,
                Number(1),
                Comma,
                Le,
                Number(32),
                Comma,
                Bang,
                Str(" ".into()),
                RParen,
                Arrow,
                Ident("b".into()),
                Eof,
            ]
        );
    }

    #[test]
    fn strictness_markers() {
        use Tok::*;
        assert_eq!(
            kinds("<form?> #bio?(<=5) @submit!"),
            vec![
                Lt,
                Ident("form".into()),
                Question,
                Gt,
                Hash,
                Ident("bio".into()),
                Question,
                LParen,
                Le,
                Number(5),
                RParen,
                At,
                Ident("submit".into()),
                Bang,
                Eof,
            ]
        );
    }

    #[test]
    fn given_steps() {
        use Tok::*;
        assert_eq!(
            kinds(r#"^"ada signed up" #react="^19""#),
            vec![
                Caret,
                Str("ada signed up".into()),
                Hash,
                Ident("react".into()),
                Eq,
                Str("^19".into()),
                Eof,
            ]
        );
    }

    #[test]
    fn literal_examples() {
        use Tok::*;
        let lit = |accepted: bool, raw: &str| Literal {
            accepted,
            raw: raw.into(),
        };
        assert_eq!(
            kinds(r#"(+=1, -=-1.5, +=1e+3, -=NaN,+=true) +"1" -"x" #-a ->b"#),
            vec![
                LParen,
                lit(true, "1"),
                Comma,
                lit(false, "-1.5"),
                Comma,
                lit(true, "1e+3"),
                Comma,
                lit(false, "NaN"),
                Comma,
                lit(true, "true"),
                RParen,
                Plus,
                Str("1".into()),
                Minus,
                Str("x".into()),
                Hash,
                Minus,
                Ident("a".into()),
                Arrow,
                Ident("b".into()),
                Eof,
            ]
        );
        // Nothing touching, or a quote: an empty value, for the parser to reject.
        assert_eq!(
            kinds(r#"+= 1 -="1""#),
            vec![
                lit(true, ""),
                Number(1),
                lit(false, ""),
                Str("1".into()),
                Eof
            ]
        );
        // `=` alone and `=>` are unchanged.
        assert_eq!(kinds("=3 =>"), vec![Eq, Number(3), FatArrow, Eof]);
        let (t, _) = lex("(-=1.5)");
        assert_eq!(t[1].span, Span::new(1, 6));
    }

    #[test]
    fn comments_and_escapes() {
        use Tok::*;
        assert_eq!(
            kinds(r#"<!-- hi --> "a\"b" 'c'"#),
            vec![Str("a\"b".into()), Str("c".into()), Eof]
        );
    }

    #[test]
    fn comment_spans_are_kept_on_the_side() {
        let src = "<!-- a --><b <!-- c --> #x />\n<!-- d -->";
        let (t, c, d) = lex_with_comments(src);
        assert!(d.is_empty(), "{d:?}");
        let texts: Vec<&str> = c.iter().map(|s| &src[s.start..s.end]).collect();
        assert_eq!(texts, vec!["<!-- a -->", "<!-- c -->", "<!-- d -->"]);
        assert_eq!(t, lex(src).0);
    }

    #[test]
    fn kept_comments_start_with_a_bang() {
        assert_eq!(kept_comment("<!--! left open -->"), Some("left open"));
        assert_eq!(
            kept_comment("<!--!\n  two\n  lines\n-->"),
            Some("two\n  lines")
        );
        assert_eq!(kept_comment("<!--!-->"), Some(""));
        assert_eq!(kept_comment("<!-- ! not kept -->"), None);
        assert_eq!(kept_comment("<!-- private -->"), None);
        // Kept or not, a comment is never a token.
        assert_eq!(kinds("<!--! a --><b/>"), kinds("<!-- a --><b/>"));
    }

    #[test]
    fn unterminated_string() {
        let (t, d) = lex("\"abc\n<x/>");
        assert_eq!(d.len(), 1);
        assert_eq!(t[1].tok, Tok::Lt);
        // At a `\r\n` line break, the string stops before the `\r` (also
        // after a backslash), as it stops before `\n`.
        for src in ["\"abc\r\n<x/>", "\"abc\\\r\n<x/>"] {
            let (t, d) = lex(src);
            assert_eq!(d.len(), 1, "{src:?}");
            assert_eq!(t[0].tok, Tok::Str("abc".into()), "{src:?}");
            assert_eq!(
                &src[t[0].span.start..t[0].span.end].trim_end_matches('\\'),
                &"\"abc"
            );
            assert_eq!(t[1].tok, Tok::Lt);
        }
    }

    #[test]
    fn comment_openers_dashes_do_not_close_it() {
        // `<!--->` and `<!-->` aren't comments: the `-->` must come after `<!--`.
        for src in ["<!--->", "<!-->", "<!--->\n<a/>"] {
            let (t, d) = lex(src);
            assert_eq!(d.len(), 1, "{src}: {d:?}");
            assert_eq!(d[0].message, "unterminated comment");
            assert_eq!(d[0].span, Span::new(0, src.len()));
            assert_eq!(t.len(), 1, "{src}");
        }
        assert_eq!(kinds("<!----><a/>")[1], Tok::Ident("a".into()));
        assert_eq!(kinds("<!--->--><a/>")[1], Tok::Ident("a".into()));
    }

    fn messages(src: &str) -> Vec<String> {
        lex(src).1.into_iter().map(|d| d.message).collect()
    }

    #[test]
    fn a_git_conflict_is_one_error_and_its_markers_are_skipped() {
        let src = "<a />\n<<<<<<< HEAD\n<b />\n=======\n<c />\n>>>>>>> topic\n<d />\n";
        let (t, d) = lex(src);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(
            d[0].message,
            "unresolved git conflict (lines 2–6): resolve it, then relock"
        );
        assert_eq!(d[0].code, Some(crate::span::code::GIT_CONFLICT));
        assert_eq!(&src[d[0].span.start..d[0].span.end], "<<<<<<< HEAD");
        // Both sides are read; the markers aren't tokens.
        let names: Vec<&Tok> = t
            .iter()
            .map(|t| &t.tok)
            .filter(|t| matches!(t, Tok::Ident(_)))
            .collect();
        assert_eq!(
            names,
            ["a", "b", "c", "d"]
                .map(|s| Tok::Ident(s.into()))
                .iter()
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_diff3_conflict_skips_the_base_section() {
        let src = "<<<<<<< ours\r\n<b />\r\n||||||| base\r\n<old />\r\n=======\r\n<c />\r\n>>>>>>> theirs\r\n";
        let (t, d) = lex(src);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains("(lines 1–7)"), "{}", d[0].message);
        assert_eq!(&src[d[0].span.start..d[0].span.end], "<<<<<<< ours");
        assert!(!t.iter().any(|t| t.tok == Tok::Ident("old".into())));
        assert!(t.iter().any(|t| t.tok == Tok::Ident("c".into())));
    }

    #[test]
    fn unclosed_and_stray_conflicts_are_one_error_each() {
        assert_eq!(
            messages("<a />\n<<<<<<< HEAD\n<b />\n=======\n<c />\n"),
            [
                "unresolved git conflict (from line 2, with no closing `>>>>>>>`): resolve it, then relock"
            ]
        );
        // Two blocks, the first never closed.
        assert_eq!(
            messages("<<<<<<< HEAD\n<b />\n<<<<<<< HEAD\n=======\n>>>>>>> x\n"),
            [
                "unresolved git conflict (from line 1, with no closing `>>>>>>>`): resolve it, then relock",
                "unresolved git conflict (lines 3–5): resolve it, then relock",
            ]
        );
        // Its `<<<<<<<` deleted: the block starts at the next marker.
        assert_eq!(
            messages("<b />\n=======\n<c />\n>>>>>>> x\n"),
            ["unresolved git conflict (lines 2–4): resolve it, then relock"]
        );
        assert_eq!(
            messages("<b />\n>>>>>>> x\n"),
            ["unresolved git conflict (line 2): resolve it, then relock"]
        );
    }

    #[test]
    fn only_whole_markers_at_a_line_start_are_conflicts() {
        // Six or eight characters, glued to a label, or indented: not
        // markers, and lexed (and rejected) as usual.
        for src in [
            "<<<<<< HEAD\n",
            "<<<<<<<< HEAD\n",
            "<<<<<<<HEAD\n",
            "  <<<<<<< HEAD\n",
            "<a #x=\"=======\" />\n=======x\n",
        ] {
            assert!(
                !messages(src).iter().any(|m| m.contains("git conflict")),
                "{src:?}"
            );
        }
        assert_eq!(conflict_marker("======="), Some('='));
        assert_eq!(conflict_marker("|||||||\tbase"), Some('|'));
        assert_eq!(conflict_marker(">>>>>>>"), Some('>'));
        assert_eq!(conflict_marker("<<<<<<é"), None);
    }

    #[test]
    fn backslash_does_not_continue_a_string_onto_the_next_line() {
        let (t, d) = lex("<a @x=\"a\\\nb\" />");
        assert_eq!(d.len(), 2, "{d:?}");
        assert_eq!(d[0].message, "unterminated string");
        assert_eq!(t[5].tok, Tok::Str("a".into()));
        assert_eq!(t[5].span, Span::new(6, 9));
        assert_eq!(t[6].tok, Tok::Ident("b".into()));
    }
}
