// The docs: Markdown files rendered at build time. The same files are served
// as each page's Markdown twin (/docs/<slug>.md), so humans and agents
// read one source (an ```install box becomes the plain list of its commands).
import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { Marked, type Tokens } from 'marked';
import { compile, esc, highlight, proseHtml } from './stoic';
import { site } from '../config';
import { installHtml, installMarkdown } from './install';

import { siteRoot as root } from './paths';

export interface Doc {
  slug: string; // '' for /docs/
  file: string; // relative to site/
  verb?: string; // the loop step it belongs to
  /** README and WRITING use ```html for Stoic, and some of their examples span files. */
  external?: boolean;
  title?: string;
  description?: string;
  /**
   * Passages of a repository file the site says differently: the site carries no
   * benchmark or measurement (spec: claims, no_metrics), and a story about a silent
   * change is about another agent. Each `from` must still be in the file, or the build
   * fails, so a fix at the source is noticed and its rewrite dropped.
   */
  rewrites?: [from: string, to: string][];
}

/**
 * The reference is the repository's long reference, docs/REFERENCE.md, once it has one;
 * until then it's the README, which held the whole reference.
 */
const referenceFile = existsSync(path.join(root, '../docs/REFERENCE.md')) ? '../docs/REFERENCE.md' : '../README.md';

export const docs: Doc[] = [
  { slug: '', file: 'content/docs/index.md', verb: 'start' },
  { slug: 'start-with-an-agent', file: 'content/docs/start-with-an-agent.md', verb: 'start' },
  { slug: 'glyphs', file: 'content/docs/glyphs.md', verb: 'write' },
  { slug: 'everywhere', file: 'content/docs/everywhere.md', verb: 'write' },
  { slug: 'tests', file: 'content/docs/tests.md', verb: 'write' },
  { slug: 'lock-and-verify', file: 'content/docs/lock-and-verify.md', verb: 'lock' },
  { slug: 'agents', file: 'content/docs/agents.md', verb: 'build' },
  { slug: 'writing', file: '../docs/WRITING.md', verb: 'guide', external: true, title: 'Writing a spec', description: 'The short guide to writing a good Stoic spec quickly: the loop, the shape that works for code modules, how many tests to write, and how to change a spec later.' },
  {
    slug: 'reference',
    file: referenceFile,
    verb: 'guide',
    external: true,
    title: 'Reference',
    description: 'The whole Stoic language and toolchain in one page: every command, the syntax, the grammar, tests, locking, results and verifying.',
  },
];

export interface Heading {
  depth: number;
  text: string;
  id: string;
}

export interface Rendered {
  slug: string;
  title: string;
  description: string;
  kicker: string;
  html: string;
  headings: Heading[];
  markdown: string;
  examples: number;
}

const slugify = (s: string) =>
  s
    .toLowerCase()
    .replace(/<[^>]+>/g, '')
    .replace(/[`*_]/g, '')
    .replace(/[^\p{L}\p{N}\s-]/gu, '')
    .trim()
    .replace(/\s+/g, '-');

function frontmatter(src: string): { data: Record<string, string>; body: string } {
  const m = /^---\n([\s\S]*?)\n---\n/.exec(src);
  if (!m) return { data: {}, body: src };
  const data: Record<string, string> = {};
  for (const line of m[1].split('\n')) {
    const kv = /^(\w+):\s*(.*)$/.exec(line);
    if (kv) data[kv[1]] = kv[2].replace(/^["']|["']$/g, '');
  }
  return { data, body: src.slice(m[0].length) };
}

const TERMINAL_WORDS =
  /^(pass|WRONG|MISSING|DRIFT|VALUE|ERROR|FORMAT|DISPUTE|FAILED|SKIPPED|UNKNOWN|WARNING|dispute|fail|skip|verified:|NOT verified:|locked|error:|warning:)(\s|$)/;

/** A shell transcript: prompts, comments and stoic's verdict words get their own class. */
export function terminalHtml(src: string): string {
  return src
    .split('\n')
    .map((line) => {
      if (/^\$ /.test(line)) return `<span class="ln cmd"><span class="pr" aria-hidden="true">$</span> ${esc(line.slice(2))}</span>`;
      const m = TERMINAL_WORDS.exec(line.trimStart());
      if (m) {
        const word = m[1].replace(/:$/, '').replace(/\s.*/, '').toLowerCase();
        const cls = word === 'not' || /^not/i.test(m[1]) ? 'not' : word;
        return `<span class="ln v-${cls}">${esc(line)}</span>`;
      }
      const hash = line.indexOf(' # ');
      if (/^\s*#/.test(line)) return `<span class="ln com">${esc(line)}</span>`;
      if (hash > 0)
        return `<span class="ln">${esc(line.slice(0, hash))}<span class="com">${esc(line.slice(hash))}</span></span>`;
      return `<span class="ln">${esc(line)}</span>`;
    })
    .join('\n');
}

let exampleCount = 0;

/** A Stoic example, read back by the compiler. */
export function rosetta(source: string, opts: { title?: string; expect?: 'ok' | 'error' | 'source' } = {}): string {
  const expect = opts.expect ?? 'ok';
  const code = highlight(source.replace(/\n$/, ''));
  const label = opts.title ? `<span class="ro-file">${esc(opts.title)}</span>` : '';
  if (expect === 'source') {
    return `<figure class="rosetta is-source" data-stoic="source"><div class="ro-head">${label}<span class="ro-tag">Stoic</span></div><pre class="ro-code" tabindex="0"><code>${code}</code></pre></figure>`;
  }
  const out = compile(source);
  if (expect === 'ok' && !out.ok) {
    throw new Error(`A Stoic example doesn't compile:\n${source}\n\n${out.diagnostics}`);
  }
  if (expect === 'error' && out.ok) {
    throw new Error(`A Stoic example marked \`error\` compiles cleanly:\n${source}`);
  }
  exampleCount++;
  const reading =
    expect === 'error'
      ? `<pre class="ro-diag" aria-label="Compiler diagnostics">${terminalHtml(out.diagnostics)}</pre>`
      : `<div class="ro-prose" lang="en">${proseHtml(out.prose)}</div>${
          out.diagnostics ? `<pre class="ro-diag is-warn">${terminalHtml(out.diagnostics)}</pre>` : ''
        }`;
  return `<figure class="rosetta" data-stoic="rosetta" data-compiled="${out.ok ? 'ok' : 'error'}" data-anim>
<div class="ro-head">${label}<span class="ro-tag">Stoic</span></div>
<pre class="ro-code" tabindex="0"><code>${code}</code></pre>
<figcaption class="ro-read"><span class="ro-tag">${expect === 'error' ? 'The compiler refuses' : 'The compiler reads it back'}</span>${reading}</figcaption>
</figure>`;
}

/** Repository files the site renders as pages. */
const pagesOf: Record<string, string> = {
  'docs/WRITING.md': '/docs/writing/',
  [path.posix.normalize(`site/${referenceFile}`)]: '/docs/reference/',
};

/** A prompt to paste into a coding agent: shown whole, with a control that copies it. */
function promptHtml(text: string): string {
  const body = text.replace(/\n$/, '');
  return `<figure class="prompt" data-prompt>
<div class="ro-head"><span class="ro-file">Prompt</span><button type="button" class="swap" data-copy="${esc(body)}" data-track="copy-start-prompt"><span data-when="idle">Copy</span><span data-when="done">Copied</span></button></div>
<pre class="plain" tabindex="0"><code>${esc(body)}</code></pre>
</figure>`;
}

/** A link in `file` (relative to site/): a page of the site when it renders the target, else the file in the repository. */
function linkFor(href: string, file: string): string {
  if (/^(https?:|mailto:|#)/.test(href) || href.startsWith('/')) return href;
  const [target, hash] = href.split('#');
  // resolved against the linking file's folder, from the repository root
  const resolved = path.posix.normalize(path.posix.join(path.posix.dirname(path.posix.normalize(`site/${file}`)), target));
  const page = pagesOf[resolved];
  if (page) return page + (hash ? '#' + hash : '');
  // the README, once it isn't the reference, is the repository's front page
  if (resolved === 'README.md') return site.repo + (hash ? '#' + hash : '');
  // a folder is a tree on GitHub, a file a blob
  return `${site.repo}/${target.endsWith('/') ? 'tree' : 'blob'}/main/${resolved.replace(/\/$/, '')}${hash ? '#' + hash : ''}`;
}

export function render(doc: Doc): Rendered {
  let raw = readFileSync(path.join(root, doc.file), 'utf8');
  for (const [from, to] of doc.rewrites ?? []) {
    if (!raw.includes(from)) throw new Error(`${doc.file} no longer says this, so drop its rewrite in src/lib/docs.ts:\n${from}`);
    raw = raw.replace(from, to);
  }
  const { data, body } = frontmatter(raw);
  const headings: Heading[] = [];
  const seen = new Map<string, number>();
  let title = doc.title ?? data.title ?? '';
  const before = exampleCount;

  const marked = new Marked({ gfm: true });
  marked.use({
    renderer: {
      heading({ tokens, depth, text: raw }: Tokens.Heading) {
        // `## Title {#id}` sets the anchor explicitly
        const explicit = /\s*\{#([\w-]+)\}\s*$/.exec(raw);
        const text = explicit ? raw.slice(0, explicit.index) : raw;
        const inner = explicit ? esc(text).replace(/`([^`]+)`/g, '<code>$1</code>') : this.parser.parseInline(tokens);
        if (depth === 1) {
          if (!title) title = text.replace(/`/g, '');
          return ''; // the layout prints the page's one h1
        }
        let id = explicit ? explicit[1] : slugify(text);
        const n = seen.get(id) ?? 0;
        seen.set(id, n + 1);
        if (n) id += '-' + n;
        const level = Math.min(depth, 4);
        if (depth <= 3) headings.push({ depth, text: text.replace(/`/g, ''), id });
        return `<h${level} id="${id}"><a class="anchor" href="#${id}" aria-hidden="true" tabindex="-1">§</a>${inner}</h${level}>\n`;
      },
      code({ text, lang }: Tokens.Code) {
        const [kind, ...rest] = (lang ?? '').split(/\s+/);
        const title = rest.find((r) => r.startsWith('title='))?.slice(6);
        if (kind === 'prompt') return promptHtml(text);
        if (kind === 'install') return installHtml(doc.slug || 'docs');
        if (kind === 'stoic') {
          const mode = rest.includes('error') ? 'error' : rest.includes('source') ? 'source' : 'ok';
          return rosetta(text, { title, expect: mode });
        }
        if (kind === 'html' && doc.external) return rosetta(text, { expect: 'source' });
        if (kind === 'sh' || kind === 'console' || kind === 'text' || kind === '') {
          return `<pre class="term" tabindex="0"><code>${terminalHtml(text)}</code></pre>`;
        }
        return `<pre class="plain" tabindex="0" data-lang="${esc(kind)}"><code>${esc(text)}</code></pre>`;
      },
      link({ href, title: t, tokens }: Tokens.Link) {
        const to = linkFor(href, doc.file);
        const external = /^https?:/.test(to);
        return `<a href="${esc(to)}"${t ? ` title="${esc(t)}"` : ''}${external ? ' rel="noopener"' : ''}>${this.parser.parseInline(tokens)}</a>`;
      },
      table(token: Tokens.Table) {
        const head = token.header.map((c) => `<th scope="col">${this.parser.parseInline(c.tokens)}</th>`).join('');
        const rows = token.rows
          .map((r) => `<tr>${r.map((c) => `<td>${this.parser.parseInline(c.tokens)}</td>`).join('')}</tr>`)
          .join('');
        return `<div class="table" tabindex="0" role="region" aria-label="Table"><table><thead><tr>${head}</tr></thead><tbody>${rows}</tbody></table></div>`;
      },
    },
  });

  const html = marked.parse(body, { async: false }) as string;
  const first = /<p>([\s\S]*?)<\/p>/.exec(html)?.[1].replace(/<[^>]+>/g, '') ?? '';
  return {
    slug: doc.slug,
    title: title || 'Stoic',
    description: doc.description ?? data.description ?? first.slice(0, 180),
    kicker: data.kicker ?? doc.verb ?? '',
    html,
    headings,
    // the twin is the file as written, with the install box as the list of its commands
    markdown: raw.replace(/^```install[^\n]*\n(?:(?!```)[^\n]*\n)*```$/m, installMarkdown()),
    examples: exampleCount - before,
  };
}

const memo = new Map<string, Rendered>();
export function renderSlug(slug: string): Rendered {
  const hit = memo.get(slug);
  if (hit) return hit;
  const doc = docs.find((d) => d.slug === slug);
  if (!doc) throw new Error(`no doc ${slug}`);
  const r = render(doc);
  memo.set(slug, r);
  return r;
}

export const docHref = (slug: string) => (slug ? `/docs/${slug}/` : '/docs/');
export const twinHref = (slug: string) => `/docs/${slug || 'index'}.md`;

/** Long-form pages outside the docs, rendered the same way, with Markdown twins at /<slug>.md. */
export const essays: Doc[] = [
  { slug: 'why', file: 'content/pages/why.md' },
  { slug: 'support', file: 'content/pages/support.md' },
];
const essayMemo = new Map<string, Rendered>();
export function renderEssay(slug: string): Rendered {
  const hit = essayMemo.get(slug);
  if (hit) return hit;
  const doc = essays.find((d) => d.slug === slug);
  if (!doc) throw new Error(`no page ${slug}`);
  const r = render(doc);
  essayMemo.set(slug, r);
  return r;
}
