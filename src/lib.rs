//! Stoic: compiles a compact UI template language into natural language.
//!
//! Pipeline: [`lexer`] → [`parser`] (AST with spans) → [`sema`] (resolved
//! model) → [`render`] (prose, spec or JSON). [`lsp`] serves the same
//! pipeline to editors.

pub mod ast;
pub mod brief;
pub mod checks;
pub mod claims;
pub mod codepaths;
pub mod coverage;
pub mod diffcov;
pub mod events;
pub mod fmt;
pub mod gate;
pub mod harness;
pub mod hooks;
pub mod init;
pub mod jsonedit;
pub mod lexer;
pub mod lock;
pub mod lsp;
pub mod merge;
pub mod par;
pub mod parser;
pub mod program;
pub mod render;
pub mod resolve;
pub mod results;
pub mod review;
pub mod segments;
pub mod sema;
pub mod skill;
pub mod span;
pub mod values;
pub mod width;

pub use render::Format;
use span::{Diagnostic, Level};

pub struct Output {
    pub text: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Parse, analyze and render. `text` is `None` when there are errors.
/// References to other files resolve against the working directory.
pub fn compile(src: &str, format: Format) -> Output {
    compile_in(src, format, None, &resolve::FsLoader)
}

/// Like [`compile`], for a document at `origin`: `->buttons.like` loads
/// `buttons.stoic` next to it through `loader`.
pub fn compile_in(
    src: &str,
    format: Format,
    origin: Option<&std::path::Path>,
    loader: &dyn resolve::Loader,
) -> Output {
    compile_on(src, format, origin, &resolve::Session::new(loader))
}

/// [`compile_in`] on a session several files share (a
/// [`resolve::Session::per_file`] one), each with the output it has alone.
pub fn compile_on(
    src: &str,
    format: Format,
    origin: Option<&std::path::Path>,
    session: &resolve::Session,
) -> Output {
    let (diagnostics, checked) = diagnose_on(src, origin, session);
    let failed = diagnostics.iter().any(|d| d.level == Level::Error);
    Output {
        text: (!failed).then(|| render::render(&checked.elements, &checked.notes, format)),
        diagnostics,
    }
}

/// Everything [`compile_on`] does but rendering: its diagnostics (the
/// parser's included, in source order), and what it renders from (whose
/// own `diagnostics` are moved into the first).
pub fn diagnose_on(
    src: &str,
    origin: Option<&std::path::Path>,
    session: &resolve::Session,
) -> (Vec<Diagnostic>, Checked) {
    let (doc, mut diagnostics) = parser::parse(src);
    let mut checked = session.each(|s| check_on(&doc, origin, s));
    diagnostics.append(&mut checked.diagnostics);
    diagnostics.sort_by_key(|d| d.span.start);
    (diagnostics, checked)
}

/// What analyzing and checking a parsed document found.
pub struct Checked {
    pub elements: Vec<sema::Element>,
    /// The file-level kept comments (`<!--! … -->`), verbatim (trimmed).
    pub notes: Vec<String>,
    /// The analysis's and the tests' diagnostics (not the parser's), in
    /// source order.
    pub diagnostics: Vec<Diagnostic>,
}

/// Everything [`compile_in`] does after parsing, except rendering: for
/// callers that only want the diagnostics (an editor) or the model.
pub fn check_in(
    doc: &ast::Document,
    origin: Option<&std::path::Path>,
    loader: &dyn resolve::Loader,
) -> Checked {
    check_on(doc, origin, &resolve::Session::new(loader))
}

/// [`check_in`] within `session`, leaving it as it found it (for the next
/// file a shared session compiles).
pub fn check_on(
    doc: &ast::Document,
    origin: Option<&std::path::Path>,
    session: &resolve::Session,
) -> Checked {
    session.enter(origin);
    let a = sema::analyze_with(doc, origin, session);
    let mut tests = checks::check_with(&a.nodes, &a.elements, origin, session);
    session.leave(origin);
    let mut diagnostics = a.diags;
    diagnostics.append(&mut tests.diags);
    diagnostics.sort_by_key(|d| d.span.start);
    Checked {
        elements: a.elements,
        notes: sema::notes(doc),
        diagnostics,
    }
}

/// How to write a spec: the short guide `stoic guide` prints
/// (`docs/WRITING.md`). Its examples are compiled by the test suite, so it
/// can't drift from the language.
pub const GUIDE: &str = include_str!("../docs/WRITING.md");
