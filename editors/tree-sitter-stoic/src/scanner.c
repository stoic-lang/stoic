/*
 * External scanner for Stoic.
 *
 * All of its tokens are zero-width: they never consume text, they only look
 * ahead and decide whether the parser may go on.
 *
 * _eof_close
 *   The compiler accepts an element left unclosed at the end of the file
 *   (`<form #email("email")` with no `/>`, or `<table><row/>` with no
 *   `</table>`) with a warning. To mirror that, this token is produced only
 *   when nothing but whitespace and comments remains. It never fires
 *   mid-file.
 *
 * _tag_start, _children_start, _close_tag_start
 *   A closing tag must name the innermost open element (`<a></b>` is an
 *   error in the Rust parser). The scanner keeps the stack of open element
 *   names: _tag_start (after `<`) remembers the tag name ahead, and
 *   _children_start (before the `>` that opens children) pushes it, so a
 *   self-closing `<b/>` or a broken `<b @x` never lands on the stack.
 *   _close_tag_start (after `</`) is produced, and the stack popped, only
 *   when the name ahead matches the top of the stack; otherwise the
 *   internal lexer sees a name where none is allowed and the parse fails.
 *
 * The stack is serialized into tree-sitter's 1024-byte buffer, innermost
 * first. Names are kept to their first MAX_NAME bytes; when a very deep
 * stack does not fit, the outermost entries come back as wildcards that
 * match any closing tag (so deep nesting can only make the check more
 * lenient, never reject valid input).
 */

#include "tree_sitter/array.h"
#include "tree_sitter/parser.h"

#include <string.h>

enum TokenType {
  EOF_CLOSE,
  TAG_START,
  CHILDREN_START,
  CLOSE_TAG_START,
  ERROR_SENTINEL,
};

#define MAX_NAME 64
#define WILDCARD 0xFF

typedef struct {
  uint8_t len; // WILDCARD for an entry lost to serialization
  char bytes[MAX_NAME];
} Name;

typedef struct {
  Array(Name) open; // open elements, outermost first
  Name pending;     // the tag name after the last `<`
} Scanner;

void *tree_sitter_stoic_external_scanner_create(void) {
  Scanner *s = ts_calloc(1, sizeof(Scanner));
  array_init(&s->open);
  return s;
}

void tree_sitter_stoic_external_scanner_destroy(void *payload) {
  Scanner *s = payload;
  array_delete(&s->open);
  ts_free(s);
}

static unsigned write_name(char *buffer, unsigned at, const Name *n) {
  unsigned len = n->len == WILDCARD ? 0 : n->len;
  buffer[at++] = (char)n->len;
  memcpy(buffer + at, n->bytes, len);
  return at + len;
}

unsigned tree_sitter_stoic_external_scanner_serialize(void *payload, char *buffer) {
  Scanner *s = payload;
  uint32_t total = s->open.size > 0xFFFF ? 0xFFFF : s->open.size;
  unsigned at = 4; // total (2 bytes), written (2 bytes)
  at = write_name(buffer, at, &s->pending);
  uint32_t written = 0;
  for (uint32_t i = total; i > 0; i--) {
    const Name *n = array_get(&s->open, i - 1);
    unsigned need = 1 + (n->len == WILDCARD ? 0 : n->len);
    if (at + need > TREE_SITTER_SERIALIZATION_BUFFER_SIZE) break;
    at = write_name(buffer, at, n);
    written++;
  }
  buffer[0] = (char)(total & 0xFF);
  buffer[1] = (char)(total >> 8);
  buffer[2] = (char)(written & 0xFF);
  buffer[3] = (char)(written >> 8);
  return at;
}

static unsigned read_name(const char *buffer, unsigned at, unsigned length, Name *n) {
  if (at >= length) {
    n->len = WILDCARD;
    return at;
  }
  n->len = (uint8_t)buffer[at++];
  unsigned len = n->len == WILDCARD ? 0 : n->len;
  if (len > MAX_NAME || at + len > length) {
    n->len = WILDCARD;
    return length;
  }
  memcpy(n->bytes, buffer + at, len);
  return at + len;
}

void tree_sitter_stoic_external_scanner_deserialize(void *payload, const char *buffer,
                                                    unsigned length) {
  Scanner *s = payload;
  array_clear(&s->open);
  s->pending.len = 0;
  if (length < 4) return;
  uint32_t total = (uint8_t)buffer[0] | ((uint32_t)(uint8_t)buffer[1] << 8);
  uint32_t written = (uint8_t)buffer[2] | ((uint32_t)(uint8_t)buffer[3] << 8);
  if (written > total) written = total;
  unsigned at = read_name(buffer, 4, length, &s->pending);
  array_grow_by(&s->open, total); // zero-filled
  for (uint32_t i = 0; i < total - written; i++) array_get(&s->open, i)->len = WILDCARD;
  for (uint32_t i = 0; i < written; i++) {
    at = read_name(buffer, at, length, array_get(&s->open, total - 1 - i));
  }
}

// Unicode White_Space, which is what Rust's char::is_whitespace (and the
// grammar's extras) use.
static bool is_space(int32_t c) {
  return (c >= 0x09 && c <= 0x0D) || c == 0x20 || c == 0x85 || c == 0xA0 || c == 0x1680 ||
         (c >= 0x2000 && c <= 0x200A) || c == 0x2028 || c == 0x2029 || c == 0x202F ||
         c == 0x205F || c == 0x3000;
}

// Where a name ends. The grammar's identifier regex decides what a valid
// name is; this only has to find the same end for valid names, so any
// non-ASCII character that is not whitespace counts as part of the name.
static bool is_name_char(int32_t c) {
  if (c < 0x80) {
    return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') ||
           c == '_';
  }
  return !is_space(c);
}

// Skip whitespace and <!-- comments -->. Returns false when it stops on
// something that can't be skipped and has already consumed part of it (a
// `<` that doesn't open a comment, or an unterminated comment): no token
// of ours can start there.
static bool skip_trivia(TSLexer *lexer) {
  for (;;) {
    if (is_space(lexer->lookahead)) {
      lexer->advance(lexer, false);
      continue;
    }
    if (lexer->lookahead != '<') return true;
    lexer->advance(lexer, false);
    for (const char *p = "!--"; *p; p++) {
      if (lexer->lookahead != *p) return false;
      lexer->advance(lexer, false);
    }
    // The body ends at the first `-->`.
    unsigned dashes = 0;
    for (;;) {
      if (lexer->eof(lexer)) return false;
      int32_t c = lexer->lookahead;
      lexer->advance(lexer, false);
      if (c == '>' && dashes >= 2) break;
      dashes = c == '-' ? dashes + 1 : 0;
    }
  }
}

static void push_utf8(Name *n, int32_t c) {
  char buf[4];
  unsigned len;
  if (c < 0x80) {
    buf[0] = (char)c;
    len = 1;
  } else if (c < 0x800) {
    buf[0] = (char)(0xC0 | (c >> 6));
    buf[1] = (char)(0x80 | (c & 0x3F));
    len = 2;
  } else if (c < 0x10000) {
    buf[0] = (char)(0xE0 | (c >> 12));
    buf[1] = (char)(0x80 | ((c >> 6) & 0x3F));
    buf[2] = (char)(0x80 | (c & 0x3F));
    len = 3;
  } else {
    buf[0] = (char)(0xF0 | (c >> 18));
    buf[1] = (char)(0x80 | ((c >> 12) & 0x3F));
    buf[2] = (char)(0x80 | ((c >> 6) & 0x3F));
    buf[3] = (char)(0x80 | (c & 0x3F));
    len = 4;
  }
  if (n->len + len > MAX_NAME) return; // keep the prefix
  memcpy(n->bytes + n->len, buf, len);
  n->len += len;
}

static void read_tag_name(TSLexer *lexer, Name *n) {
  n->len = 0;
  while (!lexer->eof(lexer) && is_name_char(lexer->lookahead)) {
    push_utf8(n, lexer->lookahead);
    lexer->advance(lexer, false);
  }
}

static bool same_name(const Name *a, const Name *b) {
  if (a->len == WILDCARD || b->len == WILDCARD) return true;
  return a->len == b->len && memcmp(a->bytes, b->bytes, a->len) == 0;
}

bool tree_sitter_stoic_external_scanner_scan(void *payload, TSLexer *lexer,
                                             const bool *valid_symbols) {
  Scanner *s = payload;
  bool recovering = valid_symbols[ERROR_SENTINEL];

  // Every token ends right here (zero width): the element ends after its
  // last attribute rather than after the trailing whitespace.
  lexer->mark_end(lexer);
  if (!skip_trivia(lexer)) return false;

  if (valid_symbols[EOF_CLOSE] && lexer->eof(lexer)) {
    lexer->result_symbol = EOF_CLOSE;
    return true;
  }
  // During error recovery every symbol is "valid"; leave the stack alone.
  if (recovering) return false;

  if (valid_symbols[TAG_START]) {
    read_tag_name(lexer, &s->pending);
    if (s->pending.len == 0) return false;
    lexer->result_symbol = TAG_START;
    return true;
  }

  if (valid_symbols[CHILDREN_START] && lexer->lookahead == '>') {
    array_push(&s->open, s->pending);
    lexer->result_symbol = CHILDREN_START;
    return true;
  }

  if (valid_symbols[CLOSE_TAG_START]) {
    if (s->open.size == 0) return false;
    Name name;
    read_tag_name(lexer, &name);
    if (name.len == 0 || !same_name(array_back(&s->open), &name)) return false;
    array_pop(&s->open);
    lexer->result_symbol = CLOSE_TAG_START;
    return true;
  }

  return false;
}
