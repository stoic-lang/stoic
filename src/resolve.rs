//! Element reuse: `<button:share->like>` and `->buttons.like` across files.
//!
//! Works on the AST, before lowering: each element with a base gets the base's
//! (already resolved) content merged in, then lowers like any other element.
//! Inherited pieces are re-spanned onto the `->ref` so nothing points into
//! another file, and problems inside another file are summarized at the ref.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::ast::{Document, EventName, Field, Node, Ref, Removal, RemovalKind, Transform};
use crate::parser::parse;
use crate::span::{Diagnostic, Level, Span, code};

/// Where other `.stoic` files come from.
pub trait Loader {
    fn load(&self, path: &Path) -> Option<String>;

    /// The file at `path` already parsed, for a loader that keeps files
    /// that way (an editor's open buffers); `None` to [`Self::load`] it.
    fn parsed(&self, _path: &Path) -> Option<Parsed> {
        None
    }
}

/// Reads from disk.
pub struct FsLoader;

impl Loader for FsLoader {
    fn load(&self, path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }
}

/// In-memory files, for tests and editors.
#[derive(Default)]
pub struct MapLoader(pub HashMap<PathBuf, String>);

impl Loader for MapLoader {
    fn load(&self, path: &Path) -> Option<String> {
        self.0.get(path).cloned()
    }
}

/// A file's identity: its canonical path when it exists on disk, else the
/// path with `.` and `..` folded away, so `./main.stoic`, `main.stoic` and
/// `ui/../main.stoic` are the same file.
pub fn file_key(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| normalize(path))
        .display()
        .to_string()
}

/// `a/./b/../c` → `a/c`, without touching the disk.
pub(crate) fn normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out: Vec<Component> = Vec::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => match out.last() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                // `/..` is `/`.
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => out.push(c),
            },
            _ => out.push(c),
        }
    }
    if out.is_empty() {
        return PathBuf::from(".");
    }
    out.iter().collect()
}

/// A document a [`FileCtx`] reads: the one being analyzed is borrowed
/// (copying it would double the memory), others are shared by the session.
#[derive(Clone)]
enum DocRef<'d> {
    Borrowed(&'d Document),
    Shared(Rc<Document>),
}

impl std::ops::Deref for DocRef<'_> {
    type Target = Document;
    fn deref(&self) -> &Document {
        match self {
            DocRef::Borrowed(d) => d,
            DocRef::Shared(d) => d,
        }
    }
}

#[derive(Clone)]
pub struct FileCtx<'d> {
    /// Identity for cycle detection: see [`file_key`].
    key: String,
    /// What to call it in messages: `buttons.stoic`.
    label: String,
    dir: PathBuf,
    /// Where it was loaded from (`None` for stdin).
    path: Option<PathBuf>,
    doc: DocRef<'d>,
    names: Rc<NodeIndex>,
}

impl FileCtx<'_> {
    /// The file's element named `name`, as [`find_named`] finds it.
    fn node(&self, name: &str) -> Option<&Node> {
        self.names.get(&self.doc.nodes, name)
    }
}

/// Where each named node sits in a document, as the child positions leading
/// to it: the first one in document order, as [`find_named`] finds it.
/// Built once per file, so lookups by name don't walk the document.
#[derive(Debug, Default)]
pub struct NodeIndex(HashMap<String, Vec<usize>>);

impl NodeIndex {
    pub fn new(nodes: &[Node]) -> Self {
        fn walk(nodes: &[Node], path: &mut Vec<usize>, out: &mut HashMap<String, Vec<usize>>) {
            for (i, n) in nodes.iter().enumerate() {
                path.push(i);
                if let Some(id) = &n.name
                    && !out.contains_key(&id.name)
                {
                    out.insert(id.name.clone(), path.clone());
                }
                walk(&n.children, path, out);
                path.pop();
            }
        }
        let mut out = HashMap::new();
        walk(nodes, &mut Vec::new(), &mut out);
        NodeIndex(out)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// The node named `name` in `nodes`, the tree this index was built from.
    pub fn get<'n>(&self, nodes: &'n [Node], name: &str) -> Option<&'n Node> {
        let (first, rest) = self.0.get(name)?.split_first()?;
        let mut n = nodes.get(*first)?;
        for &i in rest {
            n = n.children.get(i)?;
        }
        Some(n)
    }
}

/// A parsed file and its syntax diagnostics.
#[derive(Clone)]
pub struct Parsed {
    pub doc: Rc<Document>,
    pub diags: Rc<Vec<Diagnostic>>,
    /// Its named elements.
    pub names: Rc<NodeIndex>,
    /// Where each of its lines starts (a byte offset), for [`Self::line`].
    pub line_starts: Rc<Vec<usize>>,
}

impl Parsed {
    pub fn new(src: &str) -> Parsed {
        let (doc, diags) = parse(src);
        let line_starts = std::iter::once(0)
            .chain(src.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Parsed {
            names: Rc::new(NodeIndex::new(&doc.nodes)),
            doc: Rc::new(doc),
            diags: Rc::new(diags),
            line_starts: Rc::new(line_starts),
        }
    }

    /// The 1-based line byte `offset` is on.
    pub fn line(&self, offset: usize) -> usize {
        match self.line_starts.binary_search(&offset) {
            Ok(l) => l + 1,
            Err(l) => l,
        }
    }
}

/// What another file's full analysis (parse, sema and checks) found.
pub struct Report {
    pub elements: Vec<crate::sema::Element>,
    /// Its errors, and problems it inherits from files it uses, in order.
    pub problems: Vec<String>,
    /// Its named elements, for [`Self::element`].
    index: crate::sema::ElementIndex,
    /// On a [`Session::per_file`] session, the files making it reached
    /// (itself included).
    reached: HashSet<String>,
}

impl Report {
    /// Its element named `name` (the first, in document order).
    pub fn element(&self, name: &str) -> Option<&crate::sema::Element> {
        self.index.get(&self.elements, name)
    }

    /// One line for a warning at a reference to this file: the first
    /// problem, and how many more there are.
    pub fn summary(&self) -> Option<String> {
        let first = self.problems.first()?;
        Some(match self.problems.len() - 1 {
            0 => first.clone(),
            n => format!("{first} (and {n} more)"),
        })
    }
}

/// State shared by every file one compilation touches: each file is parsed
/// and analyzed once, and a file that's being analyzed isn't analyzed again
/// from inside itself (reuse can go around in circles across files).
pub struct Session<'a> {
    pub loader: &'a dyn Loader,
    /// Parsed files by [`file_key`] (`None` if missing).
    parsed: RefCell<HashMap<String, Option<Parsed>>>,
    /// Reports by [`file_key`]; on a [`Self::per_file`] session, those of
    /// the compile under way.
    reports: RefCell<HashMap<String, Rc<Report>>>,
    /// Files whose analysis is under way.
    active: RefCell<HashSet<String>>,
    /// [`file_key`] by path, so each path is looked up on disk once.
    keys: RefCell<HashMap<PathBuf, String>>,
    /// What a [`Self::per_file`] session keeps across compiles.
    per_file: Option<RefCell<PerFile>>,
}

/// What a [`Session::per_file`] session keeps so that each compile on it
/// finds what it would on a fresh session of its own (see [`Session::each`]).
#[derive(Default)]
struct PerFile {
    /// Reports whose making met no file under analysis, from any compile.
    shared: HashMap<String, Rc<Report>>,
    /// Of `shared`, those the compile under way has as a fresh session
    /// would by now (each made along with one it reached).
    seen: HashSet<String>,
    /// Of the compile under way's own reports, those whose making met a
    /// file under analysis.
    circular: HashSet<String>,
    /// For each report being made, innermost last: the files it reached,
    /// and whether it met one under analysis.
    making: Vec<(HashSet<String>, bool)>,
}

impl PerFile {
    /// The report being made reached `files`, maybe meeting a file under
    /// analysis.
    fn reached(&mut self, files: &HashSet<String>, circular: bool) {
        if let Some((reached, met)) = self.making.last_mut() {
            reached.extend(files.iter().cloned());
            *met |= circular;
        }
    }
}

impl<'a> Session<'a> {
    pub fn new(loader: &'a dyn Loader) -> Self {
        Session {
            loader,
            parsed: RefCell::default(),
            reports: RefCell::default(),
            active: RefCell::default(),
            keys: RefCell::default(),
            per_file: None,
        }
    }

    /// A session for compiling several files, each with the result a fresh
    /// [`Session::new`] of its own gives, while a file several of them
    /// reach is analyzed once: run each file's compile with [`Self::each`].
    pub fn per_file(loader: &'a dyn Loader) -> Self {
        Session {
            per_file: Some(RefCell::default()),
            ..Session::new(loader)
        }
    }

    /// Run `f`, one file's compile, with the result it has on a fresh
    /// session of its own.
    ///
    /// Within one session, what a report finds can depend on which files
    /// are under analysis when it's made, but only through reuse that
    /// comes back around to one of them, and a session reuses a report
    /// once made whatever is under analysis later. So a [`Self::per_file`]
    /// session keeps each compile's reports apart, as a fresh session
    /// would, and shares across compiles only a report whose making met no
    /// file under analysis, with every file it reached. A compile takes a
    /// shared report where a fresh session would make it while none of
    /// those files is under analysis or has a report of this compile that
    /// met one: then making it there would give the same report, and make
    /// those files' (shared) reports along the way.
    pub fn each<T>(&self, f: impl FnOnce(&Session) -> T) -> T {
        if let Some(pf) = &self.per_file {
            self.reports.borrow_mut().clear();
            let mut pf = pf.borrow_mut();
            pf.seen.clear();
            pf.circular.clear();
        }
        f(self)
    }

    /// [`file_key`], looked up once per path.
    fn key(&self, path: &Path) -> String {
        if let Some(k) = self.keys.borrow().get(path) {
            return k.clone();
        }
        let k = file_key(path);
        self.keys.borrow_mut().insert(path.to_path_buf(), k.clone());
        k
    }

    /// Mark the file being compiled (if it has a path) as under analysis.
    pub fn enter(&self, origin: Option<&Path>) {
        if let Some(p) = origin {
            let key = self.key(p);
            self.active.borrow_mut().insert(key);
        }
    }

    /// Undo [`Self::enter`] once the file is done, so a session shared by
    /// several files (one `stoic lock` run) can analyze it again as a
    /// dependency of the next.
    pub fn leave(&self, origin: Option<&Path>) {
        if let Some(p) = origin {
            let key = self.key(p);
            self.active.borrow_mut().remove(&key);
        }
    }

    /// The file at `path`, parsed once.
    pub fn parsed(&self, path: &Path) -> Option<Parsed> {
        let key = self.key(path);
        if let Some(p) = self.parsed.borrow().get(&key) {
            return p.clone();
        }
        let p = self
            .loader
            .parsed(path)
            .or_else(|| self.loader.load(path).map(|src| Parsed::new(&src)));
        self.parsed.borrow_mut().insert(key, p.clone());
        p
    }

    /// The full analysis of the file at `path`, done once. `None` when it's
    /// missing, or already being analyzed further up.
    pub fn report(&self, path: &Path) -> Option<Rc<Report>> {
        let key = self.key(path);
        let made = self.reports.borrow().get(&key).cloned();
        if let Some(r) = made {
            if let Some(pf) = &self.per_file {
                let mut pf = pf.borrow_mut();
                let circular = pf.circular.contains(&key);
                pf.reached(&r.reached, circular);
            }
            return Some(r);
        }
        if let Some(pf) = &self.per_file {
            let mut pf = pf.borrow_mut();
            if pf.seen.contains(&key) {
                let r = pf.shared[&key].clone();
                pf.reached(&r.reached, false);
                return Some(r);
            }
            let active = self.active.borrow();
            if active.contains(&key) {
                pf.reached(&HashSet::new(), true);
                return None;
            }
            if let Some(r) = pf.shared.get(&key).cloned()
                && r.reached
                    .iter()
                    .all(|f| !active.contains(f) && !pf.circular.contains(f))
            {
                pf.seen.extend(r.reached.iter().cloned());
                pf.reached(&r.reached, false);
                return Some(r);
            }
        } else if self.active.borrow().contains(&key) {
            return None;
        }
        let parsed = self.parsed(path)?;
        self.active.borrow_mut().insert(key.clone());
        if let Some(pf) = &self.per_file {
            let reached = HashSet::from([key.clone()]);
            pf.borrow_mut().making.push((reached, false));
        }
        let a = crate::sema::analyze_with(&parsed.doc, Some(path), self);
        let t = crate::checks::check_with(&a.nodes, &a.elements, Some(path), self);
        self.active.borrow_mut().remove(&key);
        let (reached, circular) = match &self.per_file {
            Some(pf) => {
                let mut pf = pf.borrow_mut();
                let (reached, circular) = pf.making.pop().unwrap_or_default();
                pf.reached(&reached, circular);
                (reached, circular)
            }
            None => Default::default(),
        };

        let mut problems: Vec<(usize, String)> = parsed
            .diags
            .iter()
            .chain(&a.diags)
            .chain(&t.diags)
            .filter(|d| d.level == Level::Error)
            .map(|d| (d.span.start, d.message.clone()))
            .chain(
                a.deps
                    .iter()
                    .chain(&t.deps)
                    .map(|(s, m)| (s.start, m.clone())),
            )
            .collect();
        problems.sort_by_key(|p| p.0);
        problems.dedup();
        let report = Rc::new(Report {
            index: crate::sema::ElementIndex::new(&a.elements),
            elements: a.elements,
            problems: problems.into_iter().map(|p| p.1).collect(),
            reached,
        });
        // On a per-file session, only a report that met no file under
        // analysis is the same whichever file's compile needs it.
        if let Some(pf) = &self.per_file {
            let mut pf = pf.borrow_mut();
            if circular {
                pf.circular.insert(key.clone());
            } else {
                pf.shared.insert(key.clone(), report.clone());
            }
        }
        self.reports.borrow_mut().insert(key, report.clone());
        Some(report)
    }
}

/// The warning at a reference into another file that has problems.
pub fn problems_at(r: &Ref, label: &str, report: &Report) -> Option<String> {
    report
        .summary()
        .map(|s| format!("`{}` has problems in {label}: {s}", r.text()))
}

pub struct Resolver<'s, 'a> {
    session: &'s Session<'a>,
    /// The file being analyzed; problems found in others are summarized.
    root_key: String,
    /// (file key, element name) currently being resolved.
    stack: Vec<(String, String)>,
    /// Cycles found inside other files, by the stack position they loop back
    /// to, for the `->` in the file being analyzed that leads into them.
    cycles: Vec<(usize, String)>,
    /// Warnings about problems in other files, at the `->` that uses them.
    pub deps: Vec<(Span, String)>,
    /// How many `->` are being applied, one inside another: a chain of
    /// reuses recurses once per link, so it's limited like nesting.
    reuses: usize,
    /// Set when a chain went deeper than [`MAX_REUSE`], for the outermost
    /// `->` of it to report.
    too_deep: bool,
}

/// How many `->` reuses may lead one through another (`<c->b>`, `<b->a>`,
/// …): a longer chain is an error rather than a stack overflow.
pub const MAX_REUSE: usize = 256;

impl<'s, 'a> Resolver<'s, 'a> {
    pub fn new(session: &'s Session<'a>, root: &FileCtx<'_>) -> Self {
        Resolver {
            session,
            root_key: root.key.clone(),
            stack: Vec::new(),
            cycles: Vec::new(),
            deps: Vec::new(),
            reuses: 0,
            too_deep: false,
        }
    }

    /// Folder that references in a file at `origin` resolve against.
    pub fn dir_of(origin: Option<&Path>) -> PathBuf {
        origin
            .and_then(Path::parent)
            .filter(|d| !d.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// Context for the document being compiled. `origin` is its path, if any;
    /// references resolve relative to its folder (or the working directory).
    pub fn root<'d>(origin: Option<&Path>, doc: &'d Document) -> FileCtx<'d> {
        let label = origin
            .and_then(Path::file_name)
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_else(|| "this file".into());
        FileCtx {
            key: origin.map(file_key).unwrap_or_default(),
            label,
            dir: Self::dir_of(origin),
            path: origin.map(Path::to_path_buf),
            names: Rc::new(NodeIndex::new(&doc.nodes)),
            doc: DocRef::Borrowed(doc),
        }
    }

    /// The node with every `->` (its own and its descendants') applied.
    pub fn resolve(
        &mut self,
        node: &Node,
        file: &FileCtx<'_>,
        diags: &mut Vec<Diagnostic>,
    ) -> Node {
        self.resolve_at(node, file, diags, 1)
    }

    /// [`Self::resolve`] for a node `depth` levels down (1 = top level).
    fn resolve_at(
        &mut self,
        node: &Node,
        file: &FileCtx<'_>,
        diags: &mut Vec<Diagnostic>,
        depth: usize,
    ) -> Node {
        let me = node.name.as_ref().map(|n| {
            self.stack.push((file.key.clone(), n.name.clone()));
            self.stack.len() - 1
        });

        let mut out = without_children(node);
        out.children = node
            .children
            .iter()
            .map(|c| self.resolve_at(c, file, diags, depth + 1))
            .collect();

        if node.base.is_some() {
            self.apply_base(node, &mut out, file, diags, depth, me);
        }
        check_removals(node, diags);

        if me.is_some() {
            self.stack.pop();
        }
        out
    }

    /// Merge `node`'s base into `out`. Kept out of [`Self::resolve_at`] so
    /// the frame that recurses once per level of nesting stays small.
    #[inline(never)]
    fn apply_base(
        &mut self,
        node: &Node,
        out: &mut Node,
        file: &FileCtx<'_>,
        diags: &mut Vec<Diagnostic>,
        depth: usize,
        me: Option<usize>,
    ) {
        if let Some(r) = &node.base
            && let Some(base_file) = self.lookup(r, file, diags)
            && let Some(base) = base_file.node(r.name())
        {
            let key = (base_file.key.clone(), r.name().to_string());
            let at_root = file.key == self.root_key;
            if let Some(pos) = self.stack.iter().position(|k| *k == key) {
                let mut chain: Vec<&str> =
                    self.stack[pos..].iter().map(|(_, n)| n.as_str()).collect();
                chain.push(r.name());
                let message = format!("circular reuse: {}", chain.join(" -> "));
                if at_root {
                    diags.push(Diagnostic::error(r.span, message).with_code(code::CIRCULAR_REUSE));
                } else {
                    self.cycles.push((pos, message));
                }
            } else if self.reuses >= MAX_REUSE {
                // Left out; the outermost `->` of the chain says so.
                self.too_deep = true;
            } else {
                let mut sub = Vec::new();
                let mark = self.cycles.len();
                self.reuses += 1;
                let resolved = self.resolve(base, &base_file, &mut sub);
                self.reuses -= 1;
                if self.reuses == 0 && std::mem::take(&mut self.too_deep) {
                    diags.push(
                        Diagnostic::error(
                            r.span,
                            format!(
                                "reusing `{}` here goes through more than {MAX_REUSE} `->` reuses, \
                                 one inside another; shorten the chain (what's past it is left out)",
                                r.text()
                            ),
                        ),
                    );
                }
                if base_file.key == file.key {
                    diags.extend(sub);
                } else if at_root {
                    // What went wrong over there is that file's to report,
                    // except a cycle that comes back through this element.
                    let cycle = self
                        .cycles
                        .drain(mark..)
                        .find(|(pos, _)| me.is_some_and(|m| *pos <= m));
                    if let Some((_, message)) = cycle {
                        diags.push(
                            Diagnostic::error(r.span, message).with_code(code::CIRCULAR_REUSE),
                        );
                    } else if let Some(message) = base_file
                        .path
                        .as_deref()
                        .and_then(|p| self.session.report(p))
                        .and_then(|rep| problems_at(r, &base_file.label, &rep))
                    {
                        diags.push(
                            Diagnostic::warning(r.span, message.clone())
                                .with_code(code::PROBLEMS_IN_DEPENDENCY),
                        );
                        self.deps.push((r.span, message));
                    }
                }
                let mut resolved = resolved;
                self.classify(std::slice::from_mut(&mut resolved), &base_file);
                let mut base = respan(resolved, r.span);
                // Inherited children mustn't nest deeper than the parser allows.
                if out.children.is_empty()
                    && depth + height(&base.children) > crate::parser::MAX_DEPTH
                {
                    diags.push(Diagnostic::error(
                        r.span,
                        format!(
                            "reusing `{}` here nests elements more than {} levels deep; its children are left out",
                            r.text(),
                            crate::parser::MAX_DEPTH
                        ),
                    ));
                    base.children.clear();
                }
                remove(&mut base, &node.removals, r, diags);
                merge(out, base);
            }
        }
    }

    /// Decide, for every field value not yet classified, whether it names
    /// an element as seen from `file` (the file that wrote it).
    pub fn classify(&self, nodes: &mut [Node], file: &FileCtx<'_>) {
        for n in nodes {
            for f in &mut n.fields {
                if let (Some(r), None) = (&f.value, f.refers) {
                    f.refers = Some(self.names_element(r, file));
                }
            }
            self.classify(&mut n.children, file);
        }
    }

    fn names_element(&self, r: &Ref, file: &FileCtx<'_>) -> bool {
        match r.file() {
            None => file.names.contains(r.name()),
            Some(rel) => self
                .session
                .parsed(&file.dir.join(rel))
                .is_some_and(|p| p.names.contains(r.name())),
        }
    }

    fn lookup<'d>(
        &self,
        r: &Ref,
        file: &FileCtx<'d>,
        diags: &mut Vec<Diagnostic>,
    ) -> Option<FileCtx<'d>> {
        let target = match r.file() {
            None => file.clone(),
            Some(rel) => {
                let path = file.dir.join(&rel);
                let Some(parsed) = self.session.parsed(&path) else {
                    diags.push(
                        Diagnostic::error(
                            r.span,
                            format!("can't find `{rel}` (expected at {})", path.display()),
                        )
                        .with_code(code::MISSING_FILE),
                    );
                    return None;
                };
                FileCtx {
                    key: self.session.key(&path),
                    label: rel.clone(),
                    dir: Self::dir_of(Some(&path)),
                    path: Some(path),
                    doc: DocRef::Shared(parsed.doc),
                    names: parsed.names,
                }
            }
        };
        if target.names.contains(r.name()) {
            return Some(target);
        }
        let names = names(&target.doc);
        let hint = if names.is_empty() {
            " (it has no named elements; name one like `<button:like>`)".to_string()
        } else {
            format!(" (named elements: {})", names.join(", "))
        };
        diags.push(
            Diagnostic::error(
                r.span,
                format!("no element named `{}` in {}{hint}", r.name(), target.label),
            )
            .with_code(code::UNKNOWN_ELEMENT),
        );
        None
    }
}

/// A copy of `n` with no children: they're resolved one by one, so a deep
/// clone at every level would copy each subtree once per ancestor.
fn without_children(n: &Node) -> Node {
    // No `..`: a new field must be decided on here.
    let Node {
        tag,
        strictness,
        note,
        repeated,
        name,
        base,
        binding,
        binding_ref,
        expects,
        givens,
        events,
        fields,
        removals,
        comments,
        children: _,
        span,
        open_span,
        inherited,
    } = n;
    Node {
        tag: tag.clone(),
        strictness: *strictness,
        note: note.clone(),
        repeated: *repeated,
        name: name.clone(),
        base: base.clone(),
        binding: binding.clone(),
        binding_ref: binding_ref.clone(),
        expects: expects.clone(),
        givens: givens.clone(),
        events: events.clone(),
        fields: fields.clone(),
        removals: removals.clone(),
        comments: comments.clone(),
        children: Vec::new(),
        span: *span,
        open_span: *open_span,
        inherited: *inherited,
    }
}

/// How many levels of elements `nodes` hold.
fn height(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|n| 1 + height(&n.children))
        .max()
        .unwrap_or(0)
}

pub fn find_named<'n>(nodes: &'n [Node], name: &str) -> Option<&'n Node> {
    for n in nodes {
        if n.name.as_ref().is_some_and(|i| i.name == name) {
            return Some(n);
        }
        if let Some(hit) = find_named(&n.children, name) {
            return Some(hit);
        }
    }
    None
}

/// Every element name in a document, in order.
pub fn names(doc: &Document) -> Vec<String> {
    fn walk<'n>(nodes: &'n [Node], seen: &mut HashSet<&'n str>, out: &mut Vec<String>) {
        for n in nodes {
            if let Some(i) = &n.name
                && seen.insert(&i.name)
            {
                out.push(i.name.clone());
            }
            walk(&n.children, seen, out);
        }
    }
    let mut out = Vec::new();
    walk(&doc.nodes, &mut HashSet::new(), &mut out);
    out
}

/// Names must be unique within a file so `->name` is unambiguous.
pub fn check_unique_names(doc: &Document, diags: &mut Vec<Diagnostic>) {
    fn walk<'n>(nodes: &'n [Node], seen: &mut HashMap<&'n str, Span>, diags: &mut Vec<Diagnostic>) {
        for n in nodes {
            if let Some(i) = &n.name {
                if seen.contains_key(i.name.as_str()) {
                    diags.push(
                        Diagnostic::error(
                            i.span,
                            format!("the name `{}` is already used in this file", i.name),
                        )
                        .with_code(code::DUPLICATE_NAME),
                    );
                } else {
                    seen.insert(&i.name, i.span);
                }
            }
            walk(&n.children, seen, diags);
        }
    }
    walk(&doc.nodes, &mut HashMap::new(), diags);
}

fn event_key(e: &crate::ast::Event) -> &str {
    match &e.name {
        EventName::Named(id) => &id.name,
        EventName::All(_) => "*",
    }
}

/// Drop what `#-name` / `@-name` / `@-*` leave out of the (resolved) base,
/// before the element's own fields and events are laid over it.
/// Removing something the base doesn't have is an error at the removal.
fn remove(base: &mut Node, removals: &[Removal], from: &Ref, diags: &mut Vec<Diagnostic>) {
    let mut fields: Vec<&str> = Vec::new();
    for f in &base.fields {
        if !fields.contains(&f.name.name.as_str()) {
            fields.push(&f.name.name);
        }
    }
    let mut events: Vec<&str> = Vec::new();
    for e in &base.events {
        if !events.contains(&event_key(e)) {
            events.push(event_key(e));
        }
    }
    for r in removals {
        let has = match r.kind {
            RemovalKind::Field => &fields,
            RemovalKind::Event => &events,
        };
        if has.contains(&r.name.name.as_str()) {
            continue;
        }
        let noun = r.kind.noun();
        let hint = if has.is_empty() {
            format!(" (it has no {noun}s)")
        } else {
            format!(" ({noun}s: {})", has.join(", "))
        };
        diags.push(Diagnostic::error(
            r.span,
            format!(
                "`{}` has no {noun} `{}` to remove{hint}",
                from.text(),
                r.name.name
            ),
        ));
    }
    for r in removals {
        match r.kind {
            RemovalKind::Field => base.fields.retain(|f| f.name.name != r.name.name),
            RemovalKind::Event => base.events.retain(|e| event_key(e) != r.name.name),
        }
    }
    // `#a->b` in the base: removing `b` would quietly leave `a` without rules.
    for r in removals.iter().filter(|r| r.kind == RemovalKind::Field) {
        let heirs: Vec<&str> = base
            .fields
            .iter()
            .filter(
                |f| matches!(&f.transform, Some(Transform::Inherit(t)) if t.name == r.name.name),
            )
            .map(|f| f.name.name.as_str())
            .collect();
        if !heirs.is_empty() {
            let heirs: Vec<String> = heirs.iter().map(|h| format!("`{h}`")).collect();
            diags.push(Diagnostic::error(
                r.span,
                format!(
                    "`{}` removes `{}`, which {} {} from; remove {} too, or keep `{}`",
                    r.text(),
                    r.name.name,
                    heirs.join(" and "),
                    if heirs.len() == 1 {
                        "inherits"
                    } else {
                        "inherit"
                    },
                    if heirs.len() == 1 { "it" } else { "them" },
                    r.name.name
                ),
            ));
        }
    }
}

/// Checks that don't need the base: a removal needs a `->`, can't sit next
/// to an own field or event of the same name, and is written once.
fn check_removals(node: &Node, diags: &mut Vec<Diagnostic>) {
    for (i, r) in node.removals.iter().enumerate() {
        let text = r.text();
        if node.base.is_none() {
            diags.push(Diagnostic::error(
                r.span,
                format!("`{text}` only makes sense on an element that reuses another with `->`"),
            ));
            continue;
        }
        let own = match r.kind {
            RemovalKind::Field => node.fields.iter().any(|f| f.name.name == r.name.name),
            RemovalKind::Event => node.events.iter().any(|e| event_key(e) == r.name.name),
        };
        if own {
            diags.push(Diagnostic::error(
                r.span,
                format!(
                    "`{text}` and `{}{}` on the same element; drop one",
                    r.kind.sigil(),
                    r.name.name
                ),
            ));
        }
        if node.removals[..i]
            .iter()
            .any(|p| p.kind == r.kind && p.name.name == r.name.name)
        {
            diags.push(Diagnostic::warning(
                r.span,
                format!("`{text}` is written more than once"),
            ));
        }
    }
}

/// Lay `own` over `base`: an own event overrides the handler and/or animation
/// of the same-named base event; an own field replaces the same-named base
/// field; new ones are appended; own children replace the base's entirely.
fn merge(own: &mut Node, base: Node) {
    let mut events = Vec::new();
    for b in base.events {
        match own
            .events
            .iter()
            .position(|e| event_key(e) == event_key(&b))
        {
            // Override only what's given: `@click="share"` over
            // `@~+click` keeps the quick animation.
            Some(i) => {
                let mut e = own.events.remove(i);
                if e.handler.is_none() {
                    e.handler = b.handler;
                }
                if e.anim.is_none() {
                    e.anim = b.anim;
                }
                e.background |= b.background;
                if e.strictness.is_none() {
                    e.strictness = b.strictness;
                }
                if e.note.is_none() {
                    e.note = b.note;
                }
                events.push(e);
            }
            None => events.push(b),
        }
    }
    events.append(&mut own.events);
    own.events = events;

    let mut fields = Vec::new();
    for b in base.fields {
        match own.fields.iter().position(|f| f.name.name == b.name.name) {
            Some(i) => fields.push(own.fields.remove(i)),
            None => fields.push(b),
        }
    }
    fields.append(&mut own.fields);
    own.fields = fields;

    if own.binding.is_none() {
        own.binding = base.binding;
        own.binding_ref = base.binding_ref;
    }
    if own.expects.is_empty() {
        own.expects = base.expects;
    }
    if own.givens.is_empty() {
        own.givens = base.givens;
    }
    if own.note.is_none() {
        own.note = base.note;
    }
    // The base's kept comments come along, before the element's own.
    let mut comments = base.comments;
    for c in own.comments.drain(..) {
        if !comments.iter().any(|b| b.text == c.text) {
            comments.push(c);
        }
    }
    own.comments = comments;
    if own.strictness.is_none() {
        own.strictness = base.strictness;
    }
    own.repeated |= base.repeated;
    if own.children.is_empty() {
        own.children = base.children;
    }
}

/// Move every span in an inherited subtree onto `s`, marking it inherited.
fn respan(mut n: Node, s: Span) -> Node {
    n.inherited = true;
    n.span = s;
    n.open_span = s;
    n.tag.span = s;
    if let Some(i) = &mut n.name {
        i.span = s;
    }
    if let Some(r) = &mut n.base {
        r.span = s;
        r.parts.iter_mut().for_each(|p| p.span = s);
    }
    if let Some((_, sp)) = &mut n.binding {
        *sp = s;
    }
    if let Some(r) = &mut n.binding_ref {
        r.span = s;
        r.parts.iter_mut().for_each(|p| p.span = s);
    }
    for e in &mut n.expects {
        e.span = s;
        if let Some(l) = &mut e.label {
            l.span = s;
        }
    }
    n.givens.iter_mut().for_each(|g| g.span = s);
    n.comments.iter_mut().for_each(|c| c.span = s);
    for e in &mut n.events {
        e.inherited = true;
        e.span = s;
        match &mut e.name {
            EventName::Named(id) => id.span = s,
            EventName::All(sp) => *sp = s,
        }
        if let Some((_, sp)) = &mut e.handler {
            *sp = s;
        }
    }
    for r in &mut n.removals {
        r.span = s;
        r.name.span = s;
    }
    n.fields = n.fields.into_iter().map(|f| respan_field(f, s)).collect();
    n.children = n.children.into_iter().map(|c| respan(c, s)).collect();
    n
}

fn respan_field(mut f: Field, s: Span) -> Field {
    use crate::ast::ArgKind;
    f.inherited = true;
    f.span = s;
    f.name.span = s;
    if let Some(r) = &mut f.value {
        r.span = s;
        r.parts.iter_mut().for_each(|p| p.span = s);
    }
    for a in &mut f.args {
        a.span = s;
        match &mut a.kind {
            ArgKind::Capability(i) => i.span = s,
            ArgKind::Actions(list) => list.iter_mut().for_each(|i| i.span = s),
            _ => {}
        }
    }
    match &mut f.transform {
        Some(Transform::Describe(_, sp)) => *sp = s,
        Some(Transform::Inherit(i)) => i.span = s,
        None => {}
    }
    f
}

#[cfg(test)]
mod tests_support {
    use super::*;
    use crate::sema::{Element, analyze_in};

    pub fn run(files: &[(&str, &str)], main: &str) -> (Vec<Element>, Vec<Diagnostic>) {
        let loader = MapLoader(
            files
                .iter()
                .map(|(p, s)| (PathBuf::from(p), s.to_string()))
                .collect(),
        );
        let src = loader.0[Path::new(main)].clone();
        let (doc, d) = parse(&src);
        assert!(d.is_empty(), "{d:?}");
        analyze_in(&doc, Some(Path::new(main)), &loader)
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::run;
    use super::*;
    use crate::sema::Element;

    fn event_names(el: &Element) -> Vec<String> {
        el.events
            .iter()
            .map(|e| format!("{}={}", e.name, e.handler.as_deref().unwrap_or("")))
            .collect()
    }

    #[test]
    fn local_reuse_overrides_in_place() {
        let (els, d) = run(
            &[(
                "/p/a.stoic",
                r#"<button:like @click="like" @hover #n(sort) /><button:share->like @click="share" #m />"#,
            )],
            "/p/a.stoic",
        );
        assert!(d.is_empty(), "{d:?}");
        let share = &els[1];
        assert_eq!(share.name.as_deref(), Some("share"));
        assert_eq!(share.like.as_deref(), Some("like"));
        assert_eq!(event_names(share), vec!["click=share", "hover="]);

        // Overriding a handler keeps the base's animation, and vice versa.
        let (els, _) = run(
            &[(
                "/p/b.stoic",
                r#"<b:a @~+click @hover="peek" /><b->a @click="go" @~-hover />"#,
            )],
            "/p/b.stoic",
        );
        let e = &els[1].events;
        assert_eq!(
            (e[0].handler.as_deref(), e[0].animation),
            (Some("go"), Some(crate::ast::Speed::Fast))
        );
        assert_eq!(
            (e[1].handler.as_deref(), e[1].animation),
            (Some("peek"), Some(crate::ast::Speed::Slow))
        );
        let fields: Vec<_> = share.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(fields, vec!["n", "m"]);
    }

    #[test]
    fn removals_drop_inherited_items() {
        let (els, d) = run(
            &[(
                "/p/a.stoic",
                r#"<service:api #image="x" #database=users #cpu(<=2) @deploy="roll" @crash="page" @* />
<service:worker->api #-database @-crash @-* #replicas(>=1) @message="work" />"#,
            )],
            "/p/a.stoic",
        );
        assert!(d.is_empty(), "{d:?}");
        let worker = &els[1];
        let fields: Vec<_> = worker.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(fields, vec!["image", "cpu", "replicas"]);
        assert_eq!(event_names(worker), vec!["deploy=roll", "message=work"]);
        // The base keeps everything.
        assert_eq!(els[0].fields.len(), 3);
        assert_eq!(els[0].events.len(), 3);
    }

    #[test]
    fn removals_follow_chains_and_files() {
        let (els, d) = run(
            &[
                (
                    "/p/lib.stoic",
                    r#"<service:api #image="x" #database=users @crash="page" @deploy />
<service:worker->api #-database />"#,
                ),
                (
                    "/p/a.stoic",
                    "<service->lib.worker @-crash #cpu />\n<service->lib.worker #-database />",
                ),
            ],
            "/p/a.stoic",
        );
        let el = &els[0];
        let fields: Vec<_> = el.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(fields, vec!["image", "cpu"]);
        assert_eq!(event_names(el), vec!["deploy="]);
        // Inherited content points at the `->`, never into lib.stoic.
        let src = "<service->lib.worker";
        let ref_span = Span::new(10, src.len());
        assert_eq!(el.fields[0].span, ref_span);

        // `worker` already dropped `database`, so there's nothing to remove.
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(
            d[0].message,
            "`lib.worker` has no field `database` to remove (fields: image)"
        );
        let second = "<service->lib.worker @-crash #cpu />\n<service->lib.worker ";
        assert_eq!(d[0].span.start, second.len());
    }

    #[test]
    fn removal_errors() {
        let (_, d) = run(
            &[(
                "/p/a.stoic",
                r#"<service:api #image="x" #replicas #database=y @crash />
<service:worker->api #-databse @-* #-image #image @-crash @crash="restart" @-crash />
<plain #-a @-b />
<service:empty />
<x->empty #-a @-b />"#,
            )],
            "/p/a.stoic",
        );
        let msgs: Vec<&str> = d.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            msgs,
            vec![
                "`api` has no field `databse` to remove (fields: image, replicas, database)",
                "`api` has no event `*` to remove (events: crash)",
                "`#-image` and `#image` on the same element; drop one",
                "`@-crash` and `@crash` on the same element; drop one",
                "`@-crash` and `@crash` on the same element; drop one",
                "`@-crash` is written more than once",
                "`#-a` only makes sense on an element that reuses another with `->`",
                "`@-b` only makes sense on an element that reuses another with `->`",
                "`empty` has no field `a` to remove (it has no fields)",
                "`empty` has no event `b` to remove (it has no events)",
            ]
        );
        assert_eq!(d[6].level, Level::Error);
        assert_eq!(d[5].level, Level::Warning);
    }

    #[test]
    fn removing_an_inherited_from_field_is_an_error() {
        let (_, d) = run(
            &[(
                "/p/a.stoic",
                "<f:base #b(>1) #a->b #c->b />\n<f:y->base #-b />\n<f:z->base #-b #-a #-c />",
            )],
            "/p/a.stoic",
        );
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(
            d[0].message,
            "`#-b` removes `b`, which `a` and `c` inherit from; remove them too, or keep `b`"
        );
        let second = "<f:base #b(>1) #a->b #c->b />\n<f:y->base ";
        assert_eq!(d[0].span, Span::new(second.len(), second.len() + 3));

        let (_, d) = run(
            &[("/p/a.stoic", "<f:base #b(>1) #a->b />\n<f:y->base #-b />")],
            "/p/a.stoic",
        );
        assert_eq!(
            d[0].message,
            "`#-b` removes `b`, which `a` inherits from; remove it too, or keep `b`"
        );
    }

    #[test]
    fn removal_errors_in_other_files_are_summarized() {
        let (els, d) = run(
            &[
                ("/p/lib.stoic", "<b:a #x /><b:c->a #-y />"),
                ("/p/a.stoic", "<x->lib.c />"),
            ],
            "/p/a.stoic",
        );
        assert_eq!(els[0].fields.len(), 1);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].level, Level::Warning);
        assert!(d[0].message.contains("has no field `y` to remove"), "{d:?}");
        assert_eq!(d[0].span.start, 4);
    }

    #[test]
    fn removals_stay_out_of_the_output() {
        let src = "<b:a #x #y @go @stop /><b:c->a #-x @-stop />";
        let out = crate::compile(src, crate::Format::Json).text.unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let v = &v["elements"];
        assert_eq!(v[1]["fields"].as_array().unwrap().len(), 1);
        assert_eq!(v[1]["fields"][0]["name"], "y");
        assert_eq!(v[1]["events"].as_array().unwrap().len(), 1);
        let prose = crate::compile(src, crate::Format::Prose).text.unwrap();
        let second = prose.lines().nth(1).unwrap();
        assert!(
            !second.contains("`x`") && !second.contains("stop"),
            "{prose}"
        );
    }

    #[test]
    fn cross_file_and_nested_folders() {
        let (els, d) = run(
            &[
                (
                    "/p/ui/buttons.stoic",
                    r#"<button:like @click="like" /><button:close->like @click="close" />"#,
                ),
                ("/p/app.stoic", r#"<button->ui.buttons.close @~hover />"#),
            ],
            "/p/app.stoic",
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(event_names(&els[0]), vec!["click=close", "hover="]);
    }

    #[test]
    fn reuse_carries_strictness_markers() {
        use crate::ast::Strictness::*;
        let (els, d) = run(
            &[(
                "a.stoic",
                r#"<form!:f @submit?=go @click #x?(>1) #y><input #z /></form>
<form:g->f @submit=save @click #y />
<form?:h->f @click! />"#,
            )],
            "a.stoic",
        );
        assert!(d.is_empty(), "{d:?}");
        let ev = |el: &Element| el.events.iter().map(|e| e.strictness).collect::<Vec<_>>();
        let fs = |el: &Element| el.fields.iter().map(|f| f.strictness).collect::<Vec<_>>();
        // `g` takes `f`'s `!`; its own `@submit` keeps the base's `?`.
        assert_eq!(els[1].strictness, Strict);
        assert_eq!(ev(&els[1]), vec![Soft, Strict]);
        // Its own `#y` replaces the base's, as written.
        assert_eq!(fs(&els[1]), vec![Soft, Strict]);
        assert_eq!(els[1].children[0].fields[0].strictness, Strict);
        // `h`'s own `?` wins and becomes the default inside it.
        assert_eq!(els[2].strictness, Soft);
        assert_eq!(ev(&els[2]), vec![Soft, Strict]);
        assert_eq!(fs(&els[2]), vec![Soft, Soft]);
        assert_eq!(els[2].children[0].fields[0].strictness, Soft);
    }

    #[test]
    fn children_and_binding_inherit_unless_given() {
        let (els, d) = run(
            &[(
                "/p/a.stoic",
                r#"<table:base=orders #id(sort)><row @click="open"/></table><table->base=refunds />"#,
            )],
            "/p/a.stoic",
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(els[1].binding.as_deref(), Some("refunds"));
        assert_eq!(els[1].children.len(), 1);
    }

    #[test]
    fn errors_are_reported_at_the_reference() {
        let (_, d) = run(
            &[
                ("/p/lib.stoic", "<button:a/>"),
                (
                    "/p/a.stoic",
                    "<x->lib.b/><y->nope.a/><z:p->q/><w:q->p/><v:p/>",
                ),
            ],
            "/p/a.stoic",
        );
        let msgs: Vec<&str> = d.iter().map(|d| d.message.as_str()).collect();
        assert!(
            msgs.iter()
                .any(|m| m.contains("no element named `b` in lib.stoic (named elements: a)")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter().any(|m| m.contains("can't find `nope.stoic`")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter().any(|m| m.contains("circular reuse")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter().any(|m| m.contains("name `p` is already used")),
            "{msgs:?}"
        );

        // Each kind carries its stable code, whatever the wording.
        let code_of = |needle: &str| {
            d.iter()
                .find(|d| d.message.contains(needle))
                .and_then(|d| d.code)
        };
        assert_eq!(code_of("no element named"), Some(code::UNKNOWN_ELEMENT));
        assert_eq!(code_of("can't find"), Some(code::MISSING_FILE));
        assert_eq!(code_of("circular reuse"), Some(code::CIRCULAR_REUSE));
        assert_eq!(code_of("already used"), Some(code::DUPLICATE_NAME));
    }

    #[test]
    fn reuse_cannot_nest_past_the_limit() {
        let max = crate::parser::MAX_DEPTH;
        let tree = |n: usize| "<a>".repeat(n) + &"</a>".repeat(n);
        // `deep` holds 200 levels; reused 100 levels down, that's too many.
        let src = format!(
            "<x:deep>{}</x>\n{}<y->deep/>{}",
            tree(199),
            "<b>".repeat(99),
            "</b>".repeat(99)
        );
        let (els, d) = run(&[("/p/a.stoic", &src)], "/p/a.stoic");
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains("more than 256 levels"), "{d:?}");
        let mut e = &els[1];
        while let [only] = e.children.as_slice() {
            e = only;
        }
        assert_eq!(e.tag, "y");
        // Within the limit, it's fine.
        let src = format!("<x:deep>{}</x>\n<y->deep/>", tree(max - 1));
        let (els, d) = run(&[("/p/a.stoic", &src)], "/p/a.stoic");
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(els[1].children.len(), 1);
    }

    #[test]
    fn deep_input_compiles_without_overflowing() {
        let out = crate::compile(&"<a>".repeat(2000), crate::Format::Prose);
        assert!(out.text.is_none());
        let max = crate::parser::MAX_DEPTH;
        let src = "<a>".repeat(max) + &"</a>".repeat(max);
        for format in [
            crate::Format::Prose,
            crate::Format::Spec,
            crate::Format::Json,
        ] {
            assert!(crate::compile(&src, format).text.is_some());
        }
    }

    #[test]
    fn own_errors_show_even_where_inherited_spans_match() {
        // `x->ab` in other.stoic spans bytes 15..17, the same as `>10` in
        // main.stoic: the contradiction there must still be reported.
        let (_, d) = run(
            &[
                ("/p/other.stoic", "<b:ab/><c:x->ab/>"),
                ("/p/main.stoic", "<ffff #a(>10,<5)/>\n<g->other.x/>"),
            ],
            "/p/main.stoic",
        );
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains("contradict"), "{d:?}");
        assert_eq!(d[0].span, Span::new(13, 15));
    }

    #[test]
    fn inherited_problems_stay_in_their_file() {
        // The split event and the duplicate field are lib.stoic's to fix.
        let (_, d) = run(
            &[
                ("/p/lib.stoic", "<b:a @go @~go #x #x(>3, <1) />"),
                ("/p/a.stoic", "<y->lib.a @stop @stop=x />"),
            ],
            "/p/a.stoic",
        );
        let msgs: Vec<&str> = d.iter().map(|d| d.message.as_str()).collect();
        assert!(
            msgs.iter()
                .all(|m| !m.contains("`@go`") && !m.contains("`#x`")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter().any(|m| m.contains("`@stop` is split")),
            "{msgs:?}"
        );
    }

    #[test]
    fn cycles_across_files() {
        // The cycle is an error at the `->` in the file being compiled.
        let (_, d) = run(
            &[
                ("/p/main.stoic", "<x:a->other.b/>"),
                ("/p/other.stoic", "<x:b->main.a/>"),
            ],
            "/p/main.stoic",
        );
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].level, Level::Error);
        assert_eq!(d[0].message, "circular reuse: a -> b -> a");
        assert_eq!(d[0].span, Span::new(6, 13));

        // Through three files, and from either end.
        let files = [
            ("/p/a.stoic", "<x:a->b.b/>"),
            ("/p/b.stoic", "<x:b->c.c/>"),
            ("/p/c.stoic", "<x:c->a.a/>"),
        ];
        let (_, d) = run(&files, "/p/a.stoic");
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].level, Level::Error);
        assert_eq!(d[0].message, "circular reuse: a -> b -> c -> a");
        let (_, d) = run(&files, "/p/c.stoic");
        assert_eq!(d[0].message, "circular reuse: c -> a -> b -> c");

        // A cycle among other files is their problem: a warning here.
        let (_, d) = run(
            &[
                ("/p/a.stoic", "<y->b.b/>"),
                ("/p/b.stoic", "<x:b->c.c/>"),
                ("/p/c.stoic", "<x:c->b.b/>"),
            ],
            "/p/a.stoic",
        );
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].level, Level::Warning);
        assert_eq!(
            d[0].message,
            "`b.b` has problems in b.stoic: circular reuse: b -> c -> b"
        );
    }

    #[test]
    fn rule_errors_in_reused_files_are_summarized() {
        let (els, d) = run(
            &[
                ("/p/f2.stoic", "<form:signup #u(>10,<5) @submit />"),
                ("/p/r2.stoic", "<form->f2.signup />"),
            ],
            "/p/r2.stoic",
        );
        assert_eq!(els[0].fields.len(), 1);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].level, Level::Warning);
        assert_eq!(d[0].span, Span::new(7, 16));
        assert!(
            d[0].message
                .starts_with("`f2.signup` has problems in f2.stoic: the limits on `u` contradict"),
            "{d:?}"
        );

        // Test errors count too.
        let (_, d) = run(
            &[
                ("/p/f.stoic", "<form:s @go /><test:t=s @nope =>\"x\" />"),
                ("/p/r.stoic", "<form->f.s />"),
            ],
            "/p/r.stoic",
        );
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains("has no event `nope`"), "{d:?}");
    }

    #[test]
    fn problems_two_files_away_are_summarized() {
        let (_, d) = run(
            &[
                ("/p/c.stoic", "<x:y #u(>10,<5) />"),
                ("/p/b.stoic", "<x:m->c.y />"),
                ("/p/a.stoic", "<z->b.m />"),
            ],
            "/p/a.stoic",
        );
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].level, Level::Warning);
        assert!(
            d[0].message.starts_with(
                "`b.m` has problems in b.stoic: `c.y` has problems in c.stoic: the limits on `u`"
            ),
            "{d:?}"
        );
    }

    #[test]
    fn each_file_is_loaded_once() {
        struct Counting(MapLoader, RefCell<HashMap<PathBuf, usize>>);
        impl Loader for Counting {
            fn load(&self, path: &Path) -> Option<String> {
                *self.1.borrow_mut().entry(path.to_path_buf()).or_default() += 1;
                self.0.load(path)
            }
        }
        let loader = Counting(
            MapLoader(
                [
                    ("/p/lib.stoic", "<x:x @go /><x:y->x />"),
                    ("/p/mid.stoic", "<x:m->lib.y />"),
                    (
                        "/p/a.stoic",
                        r#"<a->lib.x /><b->lib.y /><c->mid.m /><d->"./lib".x />"#,
                    ),
                ]
                .into_iter()
                .map(|(p, s)| (PathBuf::from(p), s.to_string()))
                .collect(),
            ),
            RefCell::default(),
        );
        let src = loader.0.0[Path::new("/p/a.stoic")].clone();
        let path = Path::new("/p/a.stoic");
        let out = crate::compile_in(&src, crate::Format::Json, Some(path), &loader);
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        let counts = loader.1.borrow();
        assert_eq!(counts[Path::new("/p/lib.stoic")], 1, "{counts:?}");
        assert_eq!(counts[Path::new("/p/mid.stoic")], 1, "{counts:?}");
    }

    /// Files whose reuse goes around in circles (a and b reuse each other's
    /// elements, c and d each other's in a cycle of elements), problems in
    /// a file others reuse (e), a missing one, and files that reach into
    /// the circles from outside (h, i). r reaches x and y, which reuse each
    /// other, first through y: alone, x's report is made while y's is under
    /// way (so it misses y's problem), and reused as it is when r reaches x.
    const TANGLED: [(&str, &str); 12] = [
        ("/t/r.stoic", "<m:r1->y.y1 /><m:r2->x.x1 />"),
        ("/t/x.stoic", "<m:x1->y.y2 /><m:x2 @go />"),
        ("/t/y.stoic", "<m:y1->x.x2 /><m:y2 #q(>5, <2) @go />"),
        (
            "/t/a.stoic",
            r#"<m:a1 #x(+"1", +=>="ok") @go /><m:a2->b.b1 /><test:ta=b.b1 @go =>v="1" />"#,
        ),
        (
            "/t/b.stoic",
            r#"<m:b1 @go /><m:b2->a.a1 /><m:b3->a.a2 /><test:tb=a.a1 @go =>v="1" />"#,
        ),
        ("/t/c.stoic", "<m:c1->d.d1 />"),
        ("/t/d.stoic", "<m:d1->c.c1 @go /><m:d2 @go />"),
        ("/t/e.stoic", "<m:e1 #x(>5, <2) @go />"),
        (
            "/t/f.stoic",
            r#"<m:f1->e.e1 /><test:tf=e.e1 @go =>v="2" />"#,
        ),
        ("/t/g.stoic", "<m:g1->nope.x /><m:g2->d.d2 />"),
        (
            "/t/h.stoic",
            r#"<m:h1->a.a2 /><m:h2->b.b3 /><test:th=b.b2 @go =>v="3" />"#,
        ),
        (
            "/t/i.stoic",
            r#"<m:i1->h.h1 #k=a.a1 /><m:i2->f.f1 /><test:ti=a.a1 @go =>v="1" />"#,
        ),
    ];

    #[test]
    fn a_per_file_session_compiles_each_file_as_alone() {
        let loader = MapLoader(
            TANGLED
                .iter()
                .map(|(p, s)| (PathBuf::from(p), s.to_string()))
                .collect(),
        );
        let alone = |p: &str| {
            let out = crate::compile_in(
                &loader.0[Path::new(p)],
                crate::Format::Json,
                Some(Path::new(p)),
                &loader,
            );
            (out.text, format!("{:?}", out.diagnostics))
        };
        let names: Vec<&str> = TANGLED.iter().map(|(p, _)| *p).collect();
        // In order, backwards, and starting inside or outside the circles.
        let mut orders = vec![names.clone(), names.iter().rev().copied().collect()];
        orders.push(vec!["/t/h.stoic", "/t/a.stoic", "/t/i.stoic", "/t/b.stoic"]);
        orders.push(vec!["/t/i.stoic", "/t/h.stoic", "/t/b.stoic", "/t/a.stoic"]);
        orders.push(vec!["/t/g.stoic", "/t/c.stoic", "/t/d.stoic", "/t/f.stoic"]);
        for order in orders {
            let session = Session::per_file(&loader);
            for p in &order {
                let out = crate::compile_on(
                    &loader.0[Path::new(*p)],
                    crate::Format::Json,
                    Some(Path::new(*p)),
                    &session,
                );
                assert_eq!(
                    (out.text, format!("{:?}", out.diagnostics)),
                    alone(p),
                    "{p} in {order:?}"
                );
            }
        }
    }

    /// Random tangles of files reusing and testing each other's elements,
    /// some with problems, compiled in random orders. The cases are drawn
    /// in sequence from one seed, then checked on every core (5.4 s on one
    /// in a debug build).
    #[test]
    fn a_per_file_session_compiles_random_tangles_as_alone() {
        let mut seed: u64 = 0x5eed;
        let mut rand = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        // Each case: its files, and which of them to compile, in order.
        let cases: Vec<_> = (0..2000)
            .map(|_| {
                let n = 2 + rand(5);
                let mut files = Vec::new();
                for k in 0..n {
                    let mut src = String::new();
                    for j in 0..3 {
                        let mut el = format!("<m:f{k}e{j}");
                        if rand(2) == 0 {
                            let (m, e) = (rand(n), rand(3));
                            el.push_str(&format!("->f{m}.f{m}e{e}"));
                        }
                        if rand(3) == 0 {
                            el.push_str(" #q(>5, <2)");
                        }
                        if rand(4) == 0 {
                            let (m, e) = (rand(n), rand(3));
                            el.push_str(&format!(" #k=f{m}.f{m}e{e}"));
                        }
                        el.push_str(" @go />");
                        if rand(3) == 0 {
                            let (m, e) = (rand(n), rand(3));
                            el.push_str(&format!("<test:t{k}{j}=f{m}.f{m}e{e} @go =>v=\"1\" />"));
                        }
                        src.push_str(&el);
                    }
                    files.push((PathBuf::from(format!("/r/f{k}.stoic")), src));
                }
                let picks: Vec<usize> = (0..n + 2).map(|_| rand(n) as usize).collect();
                (files, picks)
            })
            .collect();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        std::thread::scope(|s| {
            for chunk in cases.chunks(cases.len().div_ceil(threads)) {
                s.spawn(move || {
                    for (files, picks) in chunk {
                        let loader = MapLoader(files.iter().cloned().collect());
                        let session = Session::per_file(&loader);
                        for &i in picks {
                            let (p, src) = &files[i];
                            let shared =
                                crate::compile_on(src, crate::Format::Json, Some(p), &session);
                            let alone =
                                crate::compile_in(src, crate::Format::Json, Some(p), &loader);
                            assert_eq!(
                                (shared.text, format!("{:?}", shared.diagnostics)),
                                (alone.text, format!("{:?}", alone.diagnostics)),
                                "{p:?} of {files:?}"
                            );
                        }
                    }
                });
            }
        });
    }

    #[test]
    fn a_per_file_session_analyzes_a_file_others_reach_once() {
        // f00 <- f01 <- f02 <- f03: each reuses the one before.
        let files: Vec<(PathBuf, String)> = (0..4)
            .map(|k| {
                let src = if k == 0 {
                    "<m:m0 @go />".to_string()
                } else {
                    format!("<m:m{k}->f{}.m{} />", k - 1, k - 1)
                };
                (PathBuf::from(format!("/c/f{k}.stoic")), src)
            })
            .collect();
        let loader = MapLoader(files.iter().cloned().collect());
        let session = Session::per_file(&loader);
        for (p, src) in &files {
            let out = crate::compile_on(src, crate::Format::Prose, Some(p), &session);
            assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        }
        // Each of f0..f2 was analyzed once, as another's dependency, and
        // the last compile made only f2's report.
        let shared = session.per_file.as_ref().unwrap().borrow().shared.len();
        assert_eq!(shared, 3);
        assert_eq!(session.reports.borrow().len(), 1);
    }

    #[test]
    fn file_keys_fold_dots() {
        // Keys use the platform's separator.
        let key = if cfg!(windows) {
            r"\p\a.stoic"
        } else {
            "/p/a.stoic"
        };
        assert_eq!(file_key(Path::new("/p/./a.stoic")), key);
        assert_eq!(file_key(Path::new("/p/ui/../a.stoic")), key);
        assert_eq!(file_key(Path::new("/../p/a.stoic")), key);
        assert_eq!(
            file_key(Path::new("./a.stoic")),
            file_key(Path::new("a.stoic"))
        );
        assert_eq!(
            normalize(Path::new("../x/../../y")),
            PathBuf::from("../../y")
        );
        // An existing file is canonical, wherever it's reached from.
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(
            file_key(&here.join("tests/./fixtures/../fixtures/button.stoic")),
            file_key(&here.join("tests/fixtures/button.stoic"))
        );
    }

    #[test]
    fn a_file_reached_by_another_spelling_is_the_same_file() {
        // `"./a".x` from a.stoic is a.stoic itself: same-file reuse, and the
        // cycle is caught where it starts.
        let (els, d) = run(
            &[(
                "/p/a.stoic",
                r#"<b:base @go /><b:x->"./a".base /><b:y->"./a".y />"#,
            )],
            "/p/a.stoic",
        );
        assert_eq!(els[1].events.len(), 1);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].level, Level::Error);
        assert_eq!(d[0].message, "circular reuse: y -> y");
    }

    #[test]
    fn problems_in_other_files_are_summarized() {
        let (els, d) = run(
            &[
                ("/p/lib.stoic", "<button:a->missing @click=\n"),
                ("/p/a.stoic", "<x->lib.a/>"),
            ],
            "/p/a.stoic",
        );
        assert_eq!(els.len(), 1);
        // One warning for the whole file: the first problem, and a count.
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].level, Level::Warning);
        assert_eq!(d[0].span.start, 4);
        assert!(
            d[0].message
                .starts_with("`lib.a` has problems in lib.stoic: ")
                && d[0].message.ends_with(" (and 1 more)"),
            "{d:?}"
        );
    }
}

#[cfg(test)]
mod value_tests {
    use super::tests_support::run;

    #[test]
    fn inherited_values_are_classified_where_they_are_written() {
        // `users` is an element in lib.stoic, so api's `#db` refers to it,
        // also when reused from a file without one…
        let (els, d) = run(
            &[
                ("/p/ui/lib.stoic", "<table:users/><service:api #db=users />"),
                ("/p/main.stoic", "<service:w->ui.lib.api />"),
            ],
            "/p/main.stoic",
        );
        assert!(d.is_empty(), "{d:?}");
        let db = &els[0].fields[0].resolved;
        assert_eq!(db.refers_to.as_deref(), Some("users"));
        assert_eq!(db.value, None);

        // …and a name in the reusing file doesn't make a plain value a reference.
        let (els, d) = run(
            &[
                ("/p/ui/lib.stoic", "<service:api #db=users />"),
                (
                    "/p/main.stoic",
                    "<table:users/><service:w->ui.lib.api #own=users />",
                ),
            ],
            "/p/main.stoic",
        );
        assert!(d.is_empty(), "{d:?}");
        let fields = &els[1].fields;
        assert_eq!(fields[0].resolved.value.as_deref(), Some("users"));
        assert_eq!(fields[0].resolved.refers_to, None);
        assert_eq!(fields[1].resolved.refers_to.as_deref(), Some("users"));

        // A file-qualified value resolves next to the file that wrote it.
        let (els, d) = run(
            &[
                ("/p/ui/db.stoic", "<table:users/>"),
                ("/p/ui/lib.stoic", "<service:api #db=db.users />"),
                ("/p/main.stoic", "<service:w->ui.lib.api />"),
            ],
            "/p/main.stoic",
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(
            els[0].fields[0].resolved.refers_to.as_deref(),
            Some("db.users")
        );
    }

    use super::*;
    use crate::sema::analyze_in;

    #[test]
    fn values_name_elements_or_not() {
        let loader = MapLoader(
            [
                (PathBuf::from("/p/db.stoic"), "<table:users/>".to_string()),
                (
                    PathBuf::from("/p/a.stoic"),
                    r#"<x:orders #user=users #owner=db.users #ghost=db.nobody #react="^19" #lib=missing.x /><y:users/>"#
                        .to_string(),
                ),
            ]
            .into(),
        );
        let src = loader.0[Path::new("/p/a.stoic")].clone();
        let (els, d) = analyze_in(&parse(&src).0, Some(Path::new("/p/a.stoic")), &loader);
        assert!(d.is_empty(), "{d:?}");
        let get = |n: &str| {
            els[0]
                .fields
                .iter()
                .find(|f| f.name == n)
                .unwrap()
                .resolved
                .clone()
        };
        assert_eq!(get("user").refers_to.as_deref(), Some("users"));
        assert_eq!(get("owner").refers_to.as_deref(), Some("db.users"));
        assert_eq!(get("ghost").value.as_deref(), Some("db.nobody"));
        assert_eq!(get("react").value.as_deref(), Some("^19"));
        assert_eq!(get("lib").value.as_deref(), Some("missing.x"));
    }
}
