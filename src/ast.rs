//! Syntax tree produced by the parser. Every piece keeps its span so the LSP
//! can map cursor positions back to constructs.

use crate::span::Span;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub nodes: Vec<Node>,
    /// File-level kept comments: `<!--! … -->` at the top level that isn't
    /// directly followed by an element (or ends the file).
    pub comments: Vec<Comment>,
}

/// `<!--! left open: whether emails are trimmed -->`: a kept comment, shown
/// to the implementer. Ordinary `<!-- … -->` comments stay private.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    /// Between `<!--!` and `-->`, trimmed; inner line breaks kept.
    pub text: String,
    /// The whole comment, `<!--!` to `-->`.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub tag: Ident,
    /// `<form!>` / `<form?>`: strictness, the default for everything inside.
    pub strictness: Option<Strictness>,
    /// `<button"pill shaped">`: a free-text note for the reader.
    pub note: Option<String>,
    /// `<row*>`: one per entry of the parent's data.
    pub repeated: bool,
    /// `<button:like>`: a name other elements can reuse with `->like`.
    pub name: Option<Ident>,
    /// `<button:share->like>` / `->buttons.like`: the element this one is like.
    pub base: Option<Ref>,
    /// `<table="employees">`: the data source the element is bound to.
    pub binding: Option<(String, Span)>,
    /// The binding as a reference (`=signup`, `=forms.signup`), for tests.
    pub binding_ref: Option<Ref>,
    /// `=>"…"` / `=>!"…"`: makes the element a test of what it's bound to.
    pub expects: Vec<Expect>,
    /// `^"ada signed up"`: what has happened before a test's action, in order.
    pub givens: Vec<Given>,
    pub events: Vec<Event>,
    pub fields: Vec<Field>,
    /// `#-database` / `@-crash`: inherited items to leave out (needs `->`).
    pub removals: Vec<Removal>,
    /// Kept comments (`<!--! … -->`) inside the open tag, right before the
    /// element, or among its children but not right before one of them.
    pub comments: Vec<Comment>,
    pub children: Vec<Node>,
    /// The span of the whole element, from `<` to its closing tag.
    pub span: Span,
    /// The span of the opening tag only, `<tag ... >`.
    pub open_span: Span,
    /// Copied in from a base by `->` (and re-spanned onto it): its problems
    /// belong to the file that defines it.
    pub inherited: bool,
}

/// What a removal marker drops from the base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalKind {
    /// `#-name`
    Field,
    /// `@-name`, `@-*`
    Event,
}

impl RemovalKind {
    /// The sigil it's written with: `#` or `@`.
    pub fn sigil(self) -> char {
        match self {
            RemovalKind::Field => '#',
            RemovalKind::Event => '@',
        }
    }

    /// For messages: `field` or `event`.
    pub fn noun(self) -> &'static str {
        match self {
            RemovalKind::Field => "field",
            RemovalKind::Event => "event",
        }
    }
}

/// `#-database` / `@-crash` / `@-*`: leave an inherited field or event out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub kind: RemovalKind,
    /// The name removed (`*` for `@-*`), with the span of the name alone.
    pub name: Ident,
    /// The whole marker, from `#`/`@` to the end of the name.
    pub span: Span,
}

impl Removal {
    /// As written: `#-database`, `@-*`.
    pub fn text(&self) -> String {
        format!("{}-{}", self.kind.sigil(), self.name.name)
    }
}

/// A reference to a named element: `like` (this file), `buttons.like`
/// (`buttons.stoic` next to this file), `ui.buttons.like` (`ui/buttons.stoic`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    pub parts: Vec<Ident>,
    pub span: Span,
}

impl Ref {
    /// The element name: the last part.
    pub fn name(&self) -> &str {
        &self.parts.last().expect("non-empty").name
    }

    /// The file path relative to the referencing file, if not local.
    pub fn file(&self) -> Option<String> {
        if self.parts.len() < 2 {
            return None;
        }
        let dirs: Vec<&str> = self.parts[..self.parts.len() - 1]
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        Some(format!("{}.stoic", dirs.join("/")))
    }

    /// For display: a single part as-is (`"ghcr.io/acme/api"` → ghcr.io/acme/api),
    /// several parts as written.
    pub fn display(&self) -> String {
        match self.parts.as_slice() {
            [one] => one.name.clone(),
            _ => self.text(),
        }
    }

    /// As written: parts that aren't plain words or dashed words are quoted.
    pub fn text(&self) -> String {
        self.parts
            .iter()
            .map(|p| {
                let plain = !p.name.is_empty()
                    && !p.name.starts_with('-')
                    && !p.name.ends_with('-')
                    && p.name
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '-');
                if plain {
                    p.name.clone()
                } else {
                    format!("{:?}", p.name)
                }
            })
            .collect::<Vec<_>>()
            .join(".")
    }
}

/// How firmly something holds: `!` (strict) or `?` (can bend), written
/// touching the name it qualifies (`#email!`, `<form?>`, `@submit!`).
/// Unmarked is [`Strictness::Must`], an ordinary requirement.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Strictness {
    #[default]
    Must,
    /// `!`: no exceptions.
    Strict,
    /// `?`: a preference the implementation may bend.
    Soft,
}

impl Strictness {
    /// The marker it's written with: `!`, `?` or nothing.
    pub fn marker(self) -> &'static str {
        match self {
            Strictness::Must => "",
            Strictness::Strict => "!",
            Strictness::Soft => "?",
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Strictness::Must
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Speed {
    Normal,
    Fast,
    Slow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventName {
    Named(Ident),
    /// `@*`: every event the element supports.
    All(Span),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub name: EventName,
    /// `~` = animated, `~+` = quick, `~-` = slow.
    pub anim: Option<Speed>,
    /// `&` = runs in the background (doesn't block).
    pub background: bool,
    /// `@submit!` / `@~hover?`: strictness, touching the name.
    pub strictness: Option<Strictness>,
    /// `@click"debounce 300ms"`
    pub note: Option<String>,
    pub handler: Option<(String, Span)>,
    pub span: Span,
    /// Copied in from a base by `->`.
    pub inherited: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Cmp {
    #[serde(rename = ">")]
    Gt,
    #[serde(rename = ">=")]
    Ge,
    #[serde(rename = "<")]
    Lt,
    #[serde(rename = "<=")]
    Le,
    #[serde(rename = "=")]
    Eq,
}

impl Cmp {
    pub fn symbol(self) -> &'static str {
        match self {
            Cmp::Gt => ">",
            Cmp::Ge => ">=",
            Cmp::Lt => "<",
            Cmp::Le => "<=",
            Cmp::Eq => "=",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgKind {
    /// `sort`, `filter`, ...
    Capability(Ident),
    /// `[add, remove, update]`
    Actions(Vec<Ident>),
    /// `>1`, `<=32`: limits (on a length, count or value; the reader decides).
    Limit(Cmp, u32),
    /// `!" "`
    NotContains(String),
    /// `"email"`, `"eu-west-1"`: passed through verbatim
    Matches(String),
    /// `+"ada"` (must be accepted) / `-"a b"` (must be rejected): each is a
    /// test. `+=1.5` / `-=NaN` are `literal`: a value (as written), not text.
    ///
    /// `-=1.5=>="VALIDATION_ERROR"`: what this example reports, a checked
    /// value its test compares (over the field's `-=>="…"`).
    Example {
        accepted: bool,
        value: String,
        literal: bool,
        reports: Option<String>,
    },
    /// `+=>="{ ok: true }"` / `-=>="{ ok: false }"`: what each of the
    /// field's accepted (rejected) examples reports, a checked value each
    /// example's test compares.
    Verdict { accepted: bool, value: String },
    /// `^"on a fresh cart, add('penny', value)"`: how each of the field's
    /// examples is tried, a step in plain words (any number, in order).
    Given(String),
    /// `|null`, `|0`: a literal (as written) the field also takes, whatever
    /// its limits say: "must be at least 1, or null".
    Or(String),
}

/// Whether `raw` is a literal example's value: a number, optionally signed,
/// with an optional fraction and exponent (`1`, `-1`, `+0.5`, `1.5e-3`), or
/// one of `true`, `false`, `null`, `NaN`, `Infinity` (`Infinity` may be signed).
pub fn is_literal(raw: &str) -> bool {
    if matches!(raw, "true" | "false" | "null" | "NaN") {
        return true;
    }
    let unsigned = raw.strip_prefix(['+', '-']).unwrap_or(raw);
    if unsigned == "Infinity" {
        return true;
    }
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e.strip_prefix(['+', '-']).unwrap_or(e))),
        None => (unsigned, None),
    };
    let mantissa_ok = match mantissa.split_once('.') {
        Some((int, frac)) => digits(int) && digits(frac),
        None => digits(mantissa),
    };
    mantissa_ok && exponent.is_none_or(digits)
}

/// `=>"account exists"` / `=>!"account exists"`: what a test expects.
/// `=>="{ ok: true }"` / `=>total="1800"`: an exact value the test reports
/// back as observed, which `stoic verify` compares with this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expect {
    /// The words, or for a checked value the value as written.
    pub text: String,
    pub negated: bool,
    /// `=>="…"` or `=>label="…"`: a checked value.
    pub exact: bool,
    /// `total` in `=>total="1800"`: which value, when a test checks several.
    pub label: Option<Ident>,
    pub span: Span,
}

/// `^"ada signed up"`: a step taken before a test's action, in plain words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Given {
    pub text: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arg {
    pub kind: ArgKind,
    pub span: Span,
    /// Notes on words inside: `sort"newest first"`, `[refund"needs approval"]`.
    pub notes: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transform {
    /// `->"lowercased + sanitized"`
    Describe(String, Span),
    /// `->firstname`
    Inherit(Ident),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: Ident,
    /// `#email!` / `#bio?`: strictness, touching the name.
    pub strictness: Option<Strictness>,
    /// `#email"company domain only"`
    pub note: Option<String>,
    /// `#react="^19"`, `#author=users`: the field's value. When it names an
    /// element, it reads as a reference ("refers to `users`").
    pub value: Option<Ref>,
    /// Whether `value` names an element, decided in the file that wrote it
    /// (`None` until then): `#db=users` refers to `users` only where there is one.
    pub refers: Option<bool>,
    pub args: Vec<Arg>,
    pub transform: Option<Transform>,
    pub span: Span,
    /// Copied in from a base by `->`.
    pub inherited: bool,
}
