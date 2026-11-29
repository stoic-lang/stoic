/**
 * Tree-sitter grammar for Stoic specs. Mirrors the EBNF in the repo
 * README; the Rust parser in src/parser.rs is the reference.
 */

const commaSep1 = (rule) => seq(rule, repeat(seq(",", rule)));

// Identifiers, as in src/lexer.rs: char::is_alphabetic is the Unicode
// Alphabetic property (letters, letter numbers like Ⅻ, and the combining
// vowel signs of कि), and is_alphanumeric adds the Numeric categories (N).
const IDENT = String.raw`[\p{Alphabetic}_][\p{Alphabetic}\p{N}_]*`;
// One dash-separated piece of a reference: a word or a run of digits, like
// the Rust lexer's Ident and Number tokens. `2024-ui` is fine; `1x` is two
// tokens there (Number, Ident), so it is not a reference here either.
const REF_PIECE = `(${IDENT}|[0-9]+)`;
// A literal example's value, as src/ast.rs `is_literal` accepts it: a number
// (optionally signed, with a fraction and an exponent) or a keyword.
// Anything glued on after it (`+=1x`, `+=1.`) can't follow an argument, so
// it is an error, as in the Rust parser.
const LITERAL = /([+-]?([0-9]+(\.[0-9]+)?([eE][+-]?[0-9]+)?|Infinity)|true|false|null|NaN)/;

module.exports = grammar({
  name: "stoic",

  // Whitespace is char::is_whitespace in the Rust lexer: Unicode White_Space.
  extras: ($) => [/\p{White_Space}/, $.comment, $.kept_comment],

  // Zero-width tokens from src/scanner.c:
  // - _eof_close: only produced at end of file (see element).
  // - _tag_start: before a tag name in `<tag`; the scanner remembers the name.
  // - _children_start: before the `>` that opens an element's children; the
  //   scanner pushes the remembered name onto its stack of open elements.
  // - _close_tag_start: before the name in `</tag>`; only produced (and the
  //   stack popped) when the name matches the innermost open element, so a
  //   mismatched closing tag is a syntax error, as in the Rust parser.
  // - _error_sentinel: never produced; marks error recovery.
  externals: ($) => [
    $._eof_close,
    $._tag_start,
    $._children_start,
    $._close_tag_start,
    $._error_sentinel,
  ],

  word: ($) => $.identifier,

  rules: {
    source_file: ($) => repeat($.element),

    // <tag ... />  or  <tag ...> children </tag>
    // An open tag left unclosed, or a missing </tag>, at end of file is
    // accepted, like the compiler does (with a warning there).
    element: ($) =>
      seq(
        $.open_tag,
        choice(
          "/>",
          $._eof_close,
          seq($._children_start, ">", repeat($.element), choice($.close_tag, $._eof_close)),
        ),
      ),

    open_tag: ($) =>
      seq(
        "<",
        $._tag_start,
        field("tag", alias($.identifier, $.tag_name)),
        optional(field("strictness", $.strictness)),
        // At most one note, in the first of its three places that has one:
        // <b"x"*:n>, <b*"x":n>, <b*:n"x"> (as in the Rust parser).
        choice(
          seq(field("note", $.note), optional($._repeat), optional($._name)),
          seq(
            $._repeat,
            choice(
              seq(field("note", $.note), optional($._name)),
              seq($._name, optional(field("note", $.note))),
              blank(),
            ),
          ),
          seq($._name, optional(field("note", $.note))),
          blank(),
        ),
        optional(seq("->", field("like", $.element_ref))),
        optional($.binding),
        repeat(choice($.event, $.field, $.expect, $.checked_expect, $.given, $.event_removal, $.field_removal)),
      ),

    _repeat: ($) => field("repeated", alias("*", $.repeat)),
    _name: ($) => seq(":", field("name", alias($.identifier, $.element_name))),

    close_tag: ($) => seq("</", $._close_tag_start, field("tag", alias($.identifier, $.tag_name)), ">"),

    // ->like, ->buttons.like, ->ui.buttons.like
    // Parts may contain dashes (my-ui) or be quoted ("buttons v2").
    element_ref: ($) =>
      seq(
        repeat(seq(alias(choice($._ref_word, $.string), $.file_part), ".")),
        alias(choice($._ref_word, $.string), $.element_name),
      ),

    _ref_word: (_) => new RegExp(`${REF_PIECE}(-${REF_PIECE})*`),

    // =>"account exists", =>!"account exists": makes the element a test.
    expect: ($) => seq("=>", optional(field("negated", "!")), $.string),

    // =>="{ ok: true }", =>total="1800": an exact value the test reports
    // back as observed, compared by `stoic verify`. `=>` and `=` are separate
    // tokens, as in src/lexer.rs, so `=> total = "1800"` is the same.
    checked_expect: ($) =>
      seq(
        "=>",
        optional(field("label", alias($.identifier, $.expect_label))),
        "=",
        field("value", $.string),
      ),

    // ^"ada signed up": a step before a test's action, in plain words.
    given: ($) => seq("^", $.string),

    // <text=x>, <table="employees">, <test:t=forms.signup>
    binding: ($) => seq("=", field("value", $.element_ref)),

    // @click="increment x", @&+hover, @*
    event: ($) =>
      seq(
        "@",
        repeat(
          choice(
            field("background", $.background),
            field("animation", $.animation),
          ),
        ),
        field("name", choice(alias($.identifier, $.event_name), $.wildcard)),
        optional(field("strictness", $.strictness)),
        optional(field("note", $.note)),
        optional(seq("=", field("handler", $._value))),
      ),

    // @-crash, @-*: drop an event inherited through ->. (@~-hover is the
    // slow animation modifier: there the `-` follows `~`, not `@`.)
    event_removal: ($) =>
      seq("@", token.immediate("-"), field("name", choice(alias($.identifier, $.event_name), $.wildcard))),

    // & = in the background; ~ = animated, ~+ quick, ~- slow. `~` and the
    // speed are separate tokens in the Rust lexer, so `@~ -hover` is slow too.
    background: (_) => "&",
    animation: (_) => seq("~", optional(choice("+", "-"))),
    wildcard: (_) => "*",

    // #firstname(>1, <=32, !" ")->"lowercased"   #lastname->firstname
    field: ($) =>
      seq(
        "#",
        field("name", alias($.identifier, $.field_name)),
        optional(field("strictness", $.strictness)),
        optional(field("note", $.note)),
        // A value: before or after the arguments (#vitest="^3"(dev) / #vitest(dev)="^3"),
        // never both.
        optional(
          choice(
            seq($._field_value, optional($.arguments)),
            seq($.arguments, optional($._field_value)),
          ),
        ),
        optional(seq("->", field("transform", choice($.string, alias($.identifier, $.field_ref))))),
      ),

    _field_value: ($) => seq("=", field("value", $.element_ref)),

    // #-database: drop a field inherited through ->.
    // The dash must touch, as in the Rust parser: `#-x`, never `# -x`.
    field_removal: ($) => seq("#", token.immediate("-"), field("name", alias($.identifier, $.field_name))),

    arguments: ($) =>
      seq("(", optional(commaSep1($._argument)), ")"),

    _argument: ($) =>
      choice(
        $._capability,
        $.actions,
        $.length_rule,
        $.not_contains,
        $.format,
        $.example,
        $.literal_example,
        $.verdict,
        $.or_value,
        $.field_given,
      ),

    // +"ada" must be accepted, -"a b" must be rejected; each one is a test.
    // -"x"=>="NOPE": what this example reports (see verdict).
    example: ($) => seq(field("sign", choice("+", "-")), $.string, optional($.reports)),

    // +=1, -=-1.5, -=1e3, -=NaN: an example that is a value, not text. The
    // `+=`/`-=` is one token and the value touches it, as in src/lexer.rs;
    // anything else there (`+=abc`, `+= 1`, `+="1"`) is an error.
    literal_example: ($) =>
      seq(
        field("sign", choice("+=", "-=")),
        field("value", alias(token.immediate(LITERAL), $.literal)),
        optional($.reports),
      ),

    // =>="…" right after an example: the value it reports, a checked value
    // its test compares (over the field's verdict). `=>` and `=` are two
    // tokens, as in a checked expectation.
    reports: ($) => seq("=>", "=", field("value", $.string)),

    // +=>="{ ok: true }", -=>="{ ok: false }": what each accepted (rejected)
    // example of the field reports. `+=>` / `-=>` is one token in
    // src/lexer.rs, never a literal example (no value starts with `>`).
    verdict: ($) =>
      seq(field("sign", choice("+=>", "-=>")), "=", field("value", $.string)),

    // |null, |0: a value the field also takes, whatever its limits say. As
    // with +=, the | and the value touching it are one token in src/lexer.rs:
    // `| null`, `|nil` and `|"x"` are errors.
    or_value: ($) =>
      seq("|", field("value", alias(token.immediate(LITERAL), $.literal))),

    // ^"on a fresh cart, add('penny', value)": how each of the field's
    // examples is tried, a step in plain words.
    field_given: ($) => seq("^", $.string),

    _capability: ($) => seq(alias($.identifier, $.capability), optional(field("note", $.note))),

    // [add, remove] or [add, remove,]: a trailing comma is fine in [actions]
    // (but not in the (arguments) around them), as in the Rust parser.
    actions: ($) =>
      seq(
        "[",
        optional(seq(commaSep1(seq(alias($.identifier, $.action), optional(field("note", $.note)))), optional(","))),
        "]",
      ),

    // `!` strict, `?` can bend: touching the name it marks (<form!>,
    // #email!, @submit?), before any note (#email!"work only").
    strictness: (_) => token.immediate(choice("!", "?")),

    // A string touching the word before it: button"pill shaped", sort"newest first".
    note: (_) =>
      token.immediate(
        choice(
          seq('"', repeat(choice(/[^"\\\n]/, /\\./)), '"'),
          seq("'", repeat(choice(/[^'\\\n]/, /\\./)), "'"),
        ),
      ),
    length_rule: ($) =>
      seq(field("operator", choice(">", ">=", "<", "<=", "=")), $.number),
    not_contains: ($) => seq("!", $.string),
    format: ($) => $.string,

    _value: ($) => choice($.string, alias($.identifier, $.word)),

    identifier: (_) => new RegExp(IDENT),
    number: (_) => /[0-9]+/,
    string: (_) =>
      token(
        choice(
          seq('"', repeat(choice(/[^"\\\n]/, /\\./)), '"'),
          seq("'", repeat(choice(/[^'\\\n]/, /\\./)), "'"),
        ),
      ),
    // <!-- ... -->: the first `-->` after the `<!--` ends it, and the two
    // don't overlap, so `<!--->` is not a comment (as in the Rust lexer).
    // The body is any text without `-->`, then the closing `-->`.
    comment: (_) => token(seq("<!--", /([^-]|-[^-]|--+[^->])*-*-->/)),
    // <!--! ... -->: a kept comment, shown to the implementer (in the brief,
    // prose and spec output). Ordinary comments stay private. It wins over
    // `comment`, which matches the same text.
    kept_comment: (_) => token(prec(1, seq("<!--!", /([^-]|-[^-]|--+[^->])*-*-->/))),
  },
});
