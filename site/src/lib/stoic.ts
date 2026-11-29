// Build-time Stoic support: a tokenizer for highlighting and animating the
// syntax, and a bridge to the real compiler so every example on the site is
// the compiler's own reading of it. Nothing here ships to the browser.
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import path from 'node:path';
import { repoRoot } from './paths';

/** Where the compiler lives: $STOIC_BIN, the repo's release build, or `stoic` on PATH. */
export function stoicBin(): string {
  if (process.env.STOIC_BIN) return process.env.STOIC_BIN;
  const local = path.join(repoRoot, 'target/release/stoic');
  if (existsSync(local)) return local;
  return 'stoic';
}

export interface Compiled {
  ok: boolean;
  prose: string;
  diagnostics: string;
}

const cache = new Map<string, Compiled>();

/** Compile a Stoic snippet to English prose with the real compiler. */
export function compile(source: string, format: 'prose' | 'spec' = 'prose'): Compiled {
  const key = format + '\0' + source;
  const hit = cache.get(key);
  if (hit) return hit;
  const run = spawnSync(stoicBin(), ['-', '--format', format], { input: source, encoding: 'utf8' });
  if (run.error) {
    throw new Error(
      `stoic: couldn't run the compiler (${run.error.message}). Build it with \`cargo build --release\` in the repo root, or set STOIC_BIN.`,
    );
  }
  const out: Compiled = { ok: run.status === 0, prose: run.stdout.trim(), diagnostics: run.stderr.trim() };
  cache.set(key, out);
  return out;
}

/** The compiler's version line, e.g. "stoic 0.1.0". */
export function stoicVersion(): string {
  try {
    return execFileSync(stoicBin(), ['--version'], { encoding: 'utf8' }).trim();
  } catch {
    return 'stoic';
  }
}

// ---------------------------------------------------------------------------
// Tokenizer. Kinds (CSS class t-<kind>):
//   p   punctuation  < </ > /> ( ) [ ] ,     tag  element tag
//   nm  :name        rf  reference after -> or =     sg  sigils : -> =
//   ev  @event       fd  #field          rm  #-x @-x removal
//   mk  ! ? marker   rp  * repeat        s   "string"
//   ex  => expectation                   xs  + - += -= +=> -=> example sign
//   gv  ^ given      cm  >= <= > < = limit   n  number / literal
//   or  | or-value   op  ! must-not-contain
//   c   <!-- -->     kc  <!--! -->       id  any other word      w  whitespace
// ---------------------------------------------------------------------------
export interface Token {
  k: string;
  v: string;
  /** a name this token refers to, for linking it to the prose */
  ref?: string;
}

const IDENT = /[\p{L}\p{N}_]/u;
const isIdent = (c: string | undefined) => !!c && IDENT.test(c);
const LITERAL = /^[+-]?(?:\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|Infinity)|^(?:true|false|null|NaN)/;

export function tokenize(src: string): Token[] {
  const out: Token[] = [];
  let i = 0;
  let inTag = false;
  let depth = 0;
  let head = false; // between the tag name and the first attribute
  const push = (k: string, v: string, ref?: string) => {
    if (!v) return;
    const last = out[out.length - 1];
    if (last && last.k === k && (k === 'w' || k === 'id') && !ref && !last.ref) last.v += v;
    else out.push(ref ? { k, v, ref } : { k, v });
  };
  const ident = (from: number) => {
    let j = from;
    while (j < src.length && isIdent(src[j])) j++;
    return src.slice(from, j);
  };
  const str = (from: number) => {
    const q = src[from];
    let j = from + 1;
    while (j < src.length && src[j] !== q && src[j] !== '\n') j += src[j] === '\\' ? 2 : 1;
    return src.slice(from, Math.min(j + 1, src.length));
  };
  const ref = (from: number) => {
    // part ( "." part )*, part = WORD ( "-" WORD )* | STRING
    let j = from;
    for (;;) {
      if (src[j] === '"' || src[j] === "'") j += str(j).length;
      else {
        const w = ident(j);
        if (!w) break;
        j += w.length;
        while (src[j] === '-' && isIdent(src[j + 1])) j += 1 + ident(j + 1).length;
      }
      if (src[j] === '.' && (isIdent(src[j + 1]) || src[j + 1] === '"')) j++;
      else break;
    }
    return src.slice(from, j);
  };

  while (i < src.length) {
    const c = src[i];
    const rest = src.slice(i, i + 5);
    if (rest.startsWith('<!--')) {
      const end = src.indexOf('-->', i + 4);
      const stop = end < 0 ? src.length : end + 3;
      push(src[i + 4] === '!' ? 'kc' : 'c', src.slice(i, stop));
      i = stop;
      continue;
    }
    if (/\s/.test(c)) {
      let j = i;
      while (j < src.length && /\s/.test(src[j])) j++;
      push('w', src.slice(i, j));
      i = j;
      continue;
    }
    if (!inTag) {
      if (rest.startsWith('</')) {
        push('p', '</');
        const t = ident(i + 2);
        push('tag', t);
        i += 2 + t.length;
        continue;
      }
      if (c === '<') {
        push('p', '<');
        const t = ident(i + 1);
        push('tag', t);
        i += 1 + t.length;
        inTag = !!t;
        head = true;
        depth = 0;
        continue;
      }
      if (c === '>') {
        push('p', '>');
        i++;
        continue;
      }
      push('id', c);
      i++;
      continue;
    }

    // inside a tag
    if (depth === 0 && rest.startsWith('/>')) {
      push('p', '/>');
      i += 2;
      inTag = false;
      continue;
    }
    if (c === '"' || c === "'") {
      const s = str(i);
      push('s', s);
      i += s.length;
      continue;
    }
    if (rest.startsWith('=>')) {
      let j = i + 2;
      if (src[j] === '!') j++;
      else {
        const label = ident(j);
        if (src[j + label.length] === '=') j += label.length + 1;
        else if (src[j] === '=') j++;
      }
      push('ex', src.slice(i, j));
      i = j;
      continue;
    }
    if (depth === 0 && c === '>') {
      push('p', '>');
      i++;
      inTag = false;
      continue;
    }
    if (rest.startsWith('->')) {
      push('sg', '->');
      const r = ref(i + 2);
      if (r) push('rf', r, r.split('.').pop());
      i += 2 + r.length;
      continue;
    }
    if (c === '@' || c === '#') {
      if (src[i + 1] === '-') {
        const name = src[i + 2] === '*' ? '*' : ident(i + 2);
        push('rm', src.slice(i, i + 2 + name.length));
        i += 2 + name.length;
        continue;
      }
      let j = i + 1;
      if (c === '@') while ('&~+-'.includes(src[j]) && j < src.length) j++;
      const name = src[j] === '*' ? '*' : ident(j);
      push(c === '@' ? 'ev' : 'fd', src.slice(i, j + name.length), name === '*' ? undefined : name);
      i = j + name.length;
      head = false;
      continue;
    }
    if (depth === 0 && c === ':') {
      push('sg', ':');
      const n = ident(i + 1);
      push('nm', n, n);
      i += 1 + n.length;
      continue;
    }
    if (depth === 0 && (c === '!' || c === '?')) {
      push('mk', c);
      i++;
      continue;
    }
    if (depth === 0 && c === '*') {
      push('rp', c);
      i++;
      continue;
    }
    if (c === '(' || c === '[') {
      depth++;
      push('p', c);
      i++;
      continue;
    }
    if (c === ')' || c === ']') {
      depth = Math.max(0, depth - 1);
      push('p', c);
      i++;
      continue;
    }
    if (c === ',') {
      push('p', c);
      i++;
      continue;
    }
    if (c === '^') {
      push('gv', c);
      i++;
      continue;
    }
    if (depth > 0) {
      if (rest.startsWith('+=>') || rest.startsWith('-=>')) {
        const j = src[i + 3] === '=' ? i + 4 : i + 3;
        push('xs', src.slice(i, j));
        i = j;
        continue;
      }
      if ((c === '+' || c === '-') && src[i + 1] === '=') {
        push('xs', c + '=');
        const lit = LITERAL.exec(src.slice(i + 2));
        if (lit) push('n', lit[0]);
        i += 2 + (lit ? lit[0].length : 0);
        continue;
      }
      if ((c === '+' || c === '-') && (src[i + 1] === '"' || src[i + 1] === "'")) {
        push('xs', c);
        i++;
        continue;
      }
      const cmp = /^(>=|<=|>|<|=)/.exec(rest);
      if (cmp) {
        push('cm', cmp[0]);
        i += cmp[0].length;
        continue;
      }
      if (c === '|') {
        push('or', c);
        const lit = LITERAL.exec(src.slice(i + 1));
        if (lit) push('n', lit[0]);
        i += 1 + (lit ? lit[0].length : 0);
        continue;
      }
      if (c === '!') {
        push('op', c);
        i++;
        continue;
      }
      const lit = /^\d+(?:\.\d+)?/.exec(src.slice(i));
      if (lit) {
        push('n', lit[0]);
        i += lit[0].length;
        continue;
      }
    }
    if (c === '=') {
      push('sg', '=');
      const r = ref(i + 1);
      if (r && src[i + 1] !== '"' && src[i + 1] !== "'") {
        push('rf', r, r.split('.').pop());
        i += 1 + r.length;
      } else i++;
      continue;
    }
    if (isIdent(c)) {
      const w = ident(i);
      push(head && out[out.length - 1]?.k === 'p' ? 'tag' : 'id', w);
      i += w.length;
      continue;
    }
    push('id', c);
    i++;
  }
  return out;
}

const escapeMap: Record<string, string> = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' };
export const esc = (s: string) => s.replace(/[&<>"]/g, (ch) => escapeMap[ch]);

/** Tokens as HTML spans. Each visible token carries --i, its order, for staggered reveals. */
export function highlight(src: string): string {
  let n = 0;
  return tokenize(src)
    .map((t) => {
      if (t.k === 'w') return esc(t.v);
      const ref = t.ref ? ` data-ref="${esc(t.ref)}"` : '';
      return `<span class="t-${t.k}"${ref} style="--i:${n++}">${esc(t.v)}</span>`;
    })
    .join('');
}

/** Prose as sentences, each tagged with the names it mentions, so a token can find its sentence. */
export function proseHtml(prose: string): string {
  return prose
    .split('\n')
    .filter(Boolean)
    .map((line) => {
      const spans = splitSentences(line).map((s, idx) => {
        const refs = new Set<string>();
        for (const m of s.matchAll(/`([^`]+)`/g)) refs.add(m[1].split('.').pop()!);
        for (const m of s.matchAll(/\bon (\w+)/g)) refs.add(m[1]);
        const body = esc(s).replace(/`([^`]+)`/g, '<code>$1</code>');
        return `<span class="sentence" data-refs="${esc([...refs].join(' '))}" style="--s:${idx}">${body}</span>`;
      });
      return `<p>${spans.join(' ')}</p>`;
    })
    .join('');
}

/** Split English prose into sentences, keeping quoted text and code spans whole. */
export function splitSentences(line: string): string[] {
  const out: string[] = [];
  let cur = '';
  let quote = false;
  let code = false;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    cur += ch;
    if (ch === '`') code = !code;
    else if (ch === '"' && !code) quote = !quote;
    else if (ch === '.' && !quote && !code && (line[i + 1] === ' ' || i === line.length - 1)) {
      out.push(cur.trim());
      cur = '';
    }
  }
  if (cur.trim()) out.push(cur.trim());
  return out;
}
