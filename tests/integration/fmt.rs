//! `stoic fmt` never changes meaning: for every fixture, every adversarial
//! input below and a few thousand generated documents, the formatted text
//! parses to the same tree (spans aside), keeps every comment, compiles to
//! the same prose, spec and JSON, and formats to itself.

use std::path::{Path, PathBuf};

use stoic::lexer::lex_with_comments;
use stoic::resolve::FsLoader;
use stoic::{Format, compile_in, fmt, parser};

/// The tree as `Debug` text with every `Span { … }` blanked out.
fn shape(src: &str) -> String {
    let text = format!("{:?}", parser::parse(src).0);
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(i) = rest.find("Span { start: ") {
        out.push_str(&rest[..i]);
        let end = rest[i..].find('}').expect("closing brace") + i + 1;
        out.push_str("Span");
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn comments(src: &str) -> Vec<String> {
    let (_, spans, _) = lex_with_comments(src);
    spans
        .iter()
        .map(|s| src[s.start..s.end].to_string())
        .collect()
}

/// What compiling produces, spans aside: the text and each diagnostic's
/// level and message. Formatting closes an element left open at the end of
/// the file (the parser already assumed it closes there), so that warning
/// is the one difference allowed.
fn compiled(src: &str, origin: Option<&Path>) -> Vec<(Option<String>, Vec<String>)> {
    [Format::Prose, Format::Spec, Format::Json]
        .into_iter()
        .map(|f| {
            let out = compile_in(src, f, origin, &FsLoader);
            let diags = out
                .diagnostics
                .iter()
                .filter(|d| {
                    !d.message
                        .ends_with("assuming it ends at the end of the file")
                })
                .map(|d| format!("{:?} {}", d.level, d.message))
                .collect();
            (out.text, diags)
        })
        .collect()
}

/// Every property, for one input. Returns the formatted text.
fn check(name: &str, src: &str, origin: Option<&Path>) -> String {
    let once = fmt::format(src).unwrap_or_else(|d| panic!("{name} didn't format: {d:?}"));
    assert_eq!(shape(&once), shape(src), "{name}: the tree changed\n{once}");
    assert_eq!(comments(&once), comments(src), "{name}: comments changed");
    assert_eq!(
        compiled(&once, origin),
        compiled(src, origin),
        "{name}: the output changed\n{once}"
    );
    let twice = fmt::format(&once).unwrap_or_else(|d| panic!("{name}: output didn't parse: {d:?}"));
    assert_eq!(twice, once, "{name}: not idempotent");
    assert!(once.is_empty() || once.ends_with('\n') && !once.ends_with("\n\n"));
    assert!(!once.contains("\n\n\n"), "{name}: two blank lines");
    assert!(
        once.lines().all(|l| l == l.trim_end()),
        "{name}: trailing spaces"
    );
    once
}

fn stoic_files(dir: &Path) -> Vec<PathBuf> {
    if !dir.is_dir() {
        return Vec::new();
    }
    stoic::lock::collect_stoic_files(&[dir.to_path_buf()]).unwrap()
}

#[test]
fn fixtures_and_examples_keep_their_meaning() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = stoic_files(&root.join("tests/fixtures"));
    files.extend(stoic_files(&root.join("examples")));
    assert!(files.len() > 10, "{files:?}");
    for path in &files {
        let src = std::fs::read_to_string(path).unwrap();
        check(&path.display().to_string(), &src, Some(path));
    }
}

/// Hand-written inputs that try to trip the printer.
const ADVERSARIAL: &[&str] = &[
    // Comments everywhere: around and inside open tags, between children,
    // before closing tags and at the end of the file.
    r#"<!-- head -->   <form:signup <!-- c1 --> =account <!-- c2 -->
       #username(>=3, <!-- c3 --> <=20)   <!-- c4 -->
    <!-- c5 -->   @submit   <!-- c6 --> >
  <!-- c7 --> <field #x />   <!-- c8 -->

   <!-- c9 -->
</form   <!-- c10 --> > <!-- c11 -->
<!-- multi
     line -->"#,
    // Long attribute lists, with and without children.
    r#"<test:ada_signs_up=signup #username="ada" #email="ada@acme.com" #password="correct horse battery" @submit =>"account exists" =>"welcome email queued" />"#,
    r#"<table=orders #id(sort, copy) #customer(sort, filter, search) #total(sort, filter) #placed(sort, group) #more([view, update, export])><row* @~-hover @click="open order" /></table>"#,
    // Deep nesting.
    "<a><b><c><d><e #x(>1)><f/></e></d></c></b></a>",
    // Notes on every word that takes one.
    r#"<button"pill, \"brand\" color"*:big @~+click"debounce 300ms"='save draft' #email"work"("email") #c(sort"newest first", [refund"needs approval", view"read only"]) />"#,
    r#"<row*"zebra" /><b:x"named" /><c"plain" />"#,
    // Removals, reuse references with quoted and dashed parts.
    r#"<service:api #image="ghcr.io/acme/api" #database=db @crash="page" @* /><service:worker->api #-database @-crash @-* #replicas(>=1) @&message=work />"#,
    r#"<a->my-ui."buttons v2".2024-set.like /><b->"x y" /><c=forms."sign up" /><d="emp loyees" /><e='a.b' />"#,
    // Values before and after the arguments, references, numbers that
    // mustn't lose their zeros.
    r#"<deps #vitest="^3"(dev) #eslint(dev)="^9" #n=007 #m="007" #k=12 #db=db.users(index) #u=a-1 />"#,
    // Expectations and examples.
    r#"<form:f #u(+"ada", -"a b", !" ", =3) @go /><test:t=f #u="ada" @go =>"ok" =>!"error \"shown\"" />"#,
    // Given steps, in order among the other attributes, and action arguments.
    r#"<form:f #u(+"ada") @add /><test:t"after setup"=f ^"ada signed up" #u="ada" ^ 'then "bob"' @add="'c', 199" =>"ok" ^"late" />"#,
    // Literal examples and given steps on a field, mixed with text examples
    // and the `-` of removals and slow animations.
    r#"<cart:c #qty(^"on a fresh cart, add('penny', value)", >=1, <=99,+=1,-=-1, -=1.5 ,-=1e3, -=+2,-=NaN, -=null, |null,|0, +=true, +"1", -"1.5", ^ 'then "checkout"') /><cart:d->c #-qty @~-hover #max(+=-Infinity)->qty />"#,
    // Every modifier combination.
    "<x @&~+a @~-&b @&c @~d @~-e @~+f @& ~ g @*=h @&* />",
    // Transforms, handlers that need quotes, escapes.
    r#"<form #a->"lower" #b->a #c(>1)->"x\\y" @h="3" @i=ok @j="a b" @k="tab	in" @l="nl\nhere" />"#,
    // Element and closing-tag spacing; empty elements; unclosed at EOF.
    "<  a  ><  b  /></ a  ><c></c><d><!-- keep --></d>",
    "<form #email(\"email\")",
    "<a><b>",
    // Blank lines: several collapse to one, none stays none.
    "\n\n<a/>\n\n\n\n<b/>\n<c/>\n\n",
    // Strings that look like syntax.
    r##"<a #x="<!-- not a comment -->" @y="/>" #z(">", "#w") />"##,
    // Unicode names and strings, long lines from long strings.
    r#"<bouton:été #prénom="Zoë" @cliquer="ouvrir" /><p #a("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa") />"#,
];

#[test]
fn adversarial_inputs_keep_their_meaning() {
    let origin = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/adversarial.stoic");
    for (i, src) in ADVERSARIAL.iter().enumerate() {
        check(&format!("adversarial #{i}"), src, Some(&origin));
    }
}

#[test]
fn comments_survive_in_place() {
    let out = check("comments", ADVERSARIAL[0], None);
    assert_eq!(
        out,
        r#"<!-- head -->
<!-- c1 -->
<form:signup=account <!-- c2 -->
  <!-- c3 -->
  #username(>=3, <=20) <!-- c4 -->
  <!-- c5 -->
  @submit <!-- c6 -->
>
  <!-- c7 -->
  <field #x /> <!-- c8 -->

  <!-- c9 -->
  <!-- c10 -->
</form> <!-- c11 -->
<!-- multi
     line -->
"#
    );
}

// ---------------------------------------------------------------- generated

/// A tiny deterministic PRNG (xorshift), so failures reproduce.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len())]
    }
}

/// Builds source text piece by piece: `touch` glues to what came before,
/// `sep` puts random whitespace or comments in between.
struct Gen {
    rng: Rng,
    out: String,
}

const WORDS: &[&str] = &["a", "row", "email", "sort", "x_1", "été", "Btn"];
const STRINGS: &[&str] = &[
    r#""plain""#,
    "'single'",
    r#""with \"quotes\"""#,
    r#""back\\slash""#,
    r#""tab\tand\nnewline""#,
    r#""<!-- not a comment -->""#,
    r#""a b""#,
    r#""""#,
    r#""007""#,
    r#""ünï""#,
];
const LITERALS: &[&str] = &[
    "1",
    "-1",
    "+1",
    "007",
    "1.5",
    "-0.5",
    "1e3",
    "2.5E-3",
    "true",
    "false",
    "null",
    "NaN",
    "Infinity",
    "-Infinity",
    "abc",
    "",
];
const REFS: &[&str] = &[
    "users",
    "db.users",
    "my-ui.like",
    r#""v 2".x"#,
    "2024-set",
    "007",
];

impl Gen {
    fn touch(&mut self, s: &str) {
        self.out.push_str(s);
    }

    fn sep(&mut self) {
        let s = self.rng.pick(&[
            " ",
            " ",
            " ",
            "  ",
            "\n",
            "\n  ",
            "\n\n",
            "\n\n\n",
            " <!-- c --> ",
            "\n<!-- c -->\n",
            "<!--x-->",
            " <!-- a\n b --> ",
        ]);
        self.out.push_str(s);
    }

    fn piece(&mut self, s: &str) {
        self.sep();
        self.touch(s);
    }

    fn maybe_note(&mut self) {
        if self.rng.chance(25) {
            let s = self.rng.pick(STRINGS);
            self.touch(s);
        }
    }

    fn word(&mut self) -> &'static str {
        self.rng.pick(WORDS)
    }

    fn element(&mut self, depth: usize) {
        self.piece("<");
        let tag = self.word();
        self.touch(tag);
        self.maybe_note();
        if self.rng.chance(20) {
            self.touch("*");
        }
        if self.rng.chance(30) {
            self.touch(":");
            let w = self.word();
            self.touch(w);
        }
        if self.rng.chance(20) {
            self.piece("->");
            let r = self.rng.pick(REFS);
            self.touch(r);
        }
        if self.rng.chance(30) {
            self.piece("=");
            let r = self.rng.pick(REFS);
            self.piece(r);
        }
        for _ in 0..self.rng.below(9) {
            self.attribute();
        }
        if depth < 3 && self.rng.chance(35) {
            self.piece(">");
            for _ in 0..self.rng.below(4) {
                self.element(depth + 1);
            }
            self.piece("</");
            self.touch(tag);
            self.touch(">");
        } else {
            self.piece("/>");
        }
    }

    fn attribute(&mut self) {
        match self.rng.below(5) {
            0 => {
                self.piece("@");
                for _ in 0..self.rng.below(3) {
                    let m = self.rng.pick(&["&", "~", "~+", "~-"]);
                    self.touch(m);
                }
                let name = if self.rng.chance(15) {
                    "*"
                } else {
                    self.word()
                };
                self.touch(name);
                self.maybe_note();
                if self.rng.chance(50) {
                    self.touch("=");
                    let v = if self.rng.chance(50) {
                        self.word()
                    } else {
                        self.rng.pick(STRINGS)
                    };
                    self.touch(v);
                }
            }
            1 | 2 => {
                self.piece("#");
                let w = self.word();
                self.touch(w);
                self.maybe_note();
                let value_first = self.rng.chance(50);
                let value = self.rng.chance(40);
                if value && value_first {
                    self.touch("=");
                    let r = self.rng.pick(REFS);
                    self.touch(r);
                }
                if self.rng.chance(50) {
                    self.touch("(");
                    let n = 1 + self.rng.below(4);
                    for i in 0..n {
                        if i > 0 {
                            self.touch(",");
                        }
                        self.arg();
                    }
                    self.touch(")");
                }
                if value && !value_first {
                    self.touch("=");
                    let r = self.rng.pick(REFS);
                    self.touch(r);
                }
                if self.rng.chance(20) {
                    self.touch("->");
                    let t = if self.rng.chance(50) {
                        self.word()
                    } else {
                        self.rng.pick(STRINGS)
                    };
                    self.touch(t);
                }
            }
            3 => {
                let r = self.rng.pick(&["#-", "@-"]);
                self.piece(r);
                let name = if r == "@-" && self.rng.chance(30) {
                    "*"
                } else {
                    self.word()
                };
                self.touch(name);
            }
            4 if self.rng.chance(40) => {
                self.piece("^");
                if self.rng.chance(30) {
                    self.sep();
                }
                let s = self.rng.pick(STRINGS);
                self.touch(s);
            }
            _ => {
                self.piece("=>");
                if self.rng.chance(30) {
                    // A checked value: `=>="…"` or `=>label="…"`.
                    if self.rng.chance(50) {
                        let w = self.word();
                        self.touch(w);
                    }
                    self.touch("=");
                } else if self.rng.chance(40) {
                    self.touch("!");
                }
                let s = self.rng.pick(STRINGS);
                self.touch(s);
            }
        }
    }

    fn arg(&mut self) {
        // Inside parentheses, any whitespace (comments too) may separate.
        if self.rng.chance(30) {
            self.sep();
        }
        match self.rng.below(8) {
            0 => {
                let w = self.word();
                self.touch(w);
                self.maybe_note();
            }
            1 => {
                self.touch("[");
                for i in 0..1 + self.rng.below(3) {
                    if i > 0 {
                        self.touch(", ");
                    }
                    let w = self.word();
                    self.touch(w);
                    self.maybe_note();
                }
                self.touch("]");
            }
            2 => {
                let c = self.rng.pick(&[">", ">=", "<", "<=", "="]);
                self.touch(c);
                let n = self.rng.pick(&["0", "1", "32", "007"]);
                self.touch(n);
            }
            3 => {
                let sign = self.rng.pick(&["+", "-", "!"]);
                self.touch(sign);
                let s = self.rng.pick(STRINGS);
                self.touch(s);
            }
            // A literal example or an `|…` value; now and then one that doesn't parse.
            4 => {
                let sign = self.rng.pick(&["+=", "-=", "|"]);
                self.touch(sign);
                let v = self.rng.pick(LITERALS);
                self.touch(v);
            }
            // A given step: how each example is tried.
            5 => {
                self.touch("^");
                if self.rng.chance(20) {
                    self.sep();
                }
                let s = self.rng.pick(STRINGS);
                self.touch(s);
            }
            _ => {
                let s = self.rng.pick(STRINGS);
                self.touch(s);
            }
        }
    }
}

#[test]
fn generated_documents_keep_their_meaning() {
    let mut formatted = 0;
    for seed in 1..=3000u64 {
        let mut g = Gen {
            rng: Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            out: String::new(),
        };
        for _ in 0..1 + g.rng.below(4) {
            g.element(0);
        }
        if g.rng.chance(30) {
            g.sep();
        }
        let src = g.out;
        if fmt::format(&src).is_err() {
            continue;
        }
        check(&format!("seed {seed}:\n{src}\n"), &src, None);
        formatted += 1;
    }
    assert!(
        formatted > 1500,
        "only {formatted} generated documents parsed"
    );
}
