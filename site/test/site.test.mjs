// The site's tests. Each one inspects the built site in dist/ and reports what
// it observed; `stoic verify` compares those observations with spec/site.stoic.
// Nothing here reads the spec's expected values: only the inputs of its
// examples (the paths), from `stoic tests --format json`.
import { createRequire } from 'node:module';
import { execFile, execFileSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { gzipSync } from 'node:zlib';
import path from 'node:path';

const require = createRequire(import.meta.url);
const { observe, failed } = require('./stoic-results.cjs');
import { withBrowser, serve } from './browser.mjs';

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const dist = path.join(root, 'dist');
const stoic = process.env.STOIC_BIN ?? (existsSync(path.join(root, '../target/release/stoic')) ? path.join(root, '../target/release/stoic') : 'stoic');

if (!existsSync(path.join(dist, 'index.html'))) {
  console.error('dist/ is empty: run `pnpm build` first');
  process.exit(1);
}

// ---------- reading the build ----------
const walk = (dir) =>
  readdirSync(dir).flatMap((f) => {
    const p = path.join(dir, f);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
const files = walk(dist);
const rel = (f) => '/' + path.relative(dist, f).split(path.sep).join('/');
const pages = files.filter((f) => f.endsWith('.html')).map((f) => ({ file: f, url: rel(f).replace(/index\.html$/, ''), html: readFileSync(f, 'utf8') }));
const contentPages = pages.filter((p) => p.url !== '/404.html');
const landing = pages.find((p) => p.url === '/');
const cssFiles = files.filter((f) => f.endsWith('.css'));
const css = cssFiles.map((f) => readFileSync(f, 'utf8')).join('\n') + pages.map((p) => [...p.html.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)].map((m) => m[1]).join('\n')).join('\n');
const gz = (s) => gzipSync(s).length;

/** The last definition of a custom property in the light :root block. */
function prop(name) {
  const found = [...css.matchAll(new RegExp(`(?:^|[;{\\s])${name}:([^;}]+)`, 'g'))].map((m) => m[1].trim());
  if (!found.length) throw new Error(`no ${name} in the built CSS`);
  return found[0];
}
const hex = (v) => (/^#[0-9a-f]{6}$/i.test(v) ? v.toUpperCase() : v);

function luminance(h) {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16) / 255).map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
function contrast(a, b) {
  const [l1, l2] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (l1 + 0.05) / (l2 + 0.05);
}
const level = (ratio) => (ratio >= 7 ? 'AAA' : ratio >= 4.5 ? 'AA' : ratio >= 3 ? 'AA large' : 'fail');

const attr = (tag, name) => new RegExp(`\\b${name}="([^"]*)"`).exec(tag)?.[1];
const ids = (html) => new Set([...html.matchAll(/\bid="([^"]+)"/g)].map((m) => m[1]));
const pageAt = (url) => pages.find((p) => p.url === url);

// ---------- the tests ----------
const tests = JSON.parse(execFileSync(stoic, ['tests', 'spec', '--format', 'json'], { cwd: root, encoding: 'utf8' }));
const run = (id, fn) => {
  try {
    fn();
  } catch (e) {
    failed(id, e);
  }
};

// pages.path: does each example's page exist?
for (const t of tests.filter((t) => t.id.startsWith('pages_path_'))) {
  run(t.id, () => {
    const p = /(?:accepts|rejects) "([^"]*)"/.exec(t.summary)[1];
    observe(t.id, existsSync(path.join(dist, p, 'index.html')));
  });
}

const palette = () => ({
  marble: hex(prop('--marble')), ink: hex(prop('--ink')), muted: hex(prop('--muted')), basalt: hex(prop('--basalt')),
  chalk: hex(prop('--chalk')), verdigris: hex(prop('--verdigris')), cinnabar: hex(prop('--cinnabar')), ochre: hex(prop('--ochre')),
});

run('palette_locked', () => {
  for (const [k, v] of Object.entries(palette())) observe('palette_locked', k, v);
});

run('faces_locked', () => {
  // Astro's Fonts API serves each face under an alias with a hash (Newsreader-ed7d37e3c262498d): the face is still Newsreader
  const family = (v) => prop(v).split(',')[0].replace(/["']/g, '').replace(/ Variable$/, '').replace(/-[0-9a-f]{16}$/, '').trim();
  const faces = [...css.matchAll(/@font-face\s*{([^}]*)}/g)].map((m) => m[1]);
  const declared = new Set(faces.map((f) => /font-family:\s*["']?([^;"']+)/.exec(f)?.[1].replace(/ Variable$/, '').replace(/-[0-9a-f]{16}$/, '')));
  for (const [label, v] of [['display', '--font-display'], ['text', '--font-text'], ['mono', '--font-mono']]) {
    const f = family(v);
    observe('faces_locked', label, declared.has(f) ? f : null);
  }
  const hosts = new Set();
  for (const f of faces) for (const m of f.matchAll(/url\(["']?([^"')]+)/g)) if (/^https?:/.test(m[1])) hosts.add(new URL(m[1]).host);
  observe('faces_locked', 'font_hosts', [...hosts].sort());
});

run('rhythm_locked', () => {
  const steps = ['3xs', '2xs', 'xs', 's', 'm', 'l', 'xl', '2xl', '3xl', '4xl'];
  observe('rhythm_locked', 'space', steps.map((s) => Number(/var\(--u\)\s*\*\s*([\d.]+)/.exec(prop(`--space-${s}`))[1])));
  observe('rhythm_locked', 'radius', [0, 1, 2, 3].map((i) => parseFloat(prop(`--r-${i}`)) || 0));
  observe('rhythm_locked', 'duration', [1, 2, 3, 4].map((i) => {
    const v = prop(`--d-${i}`);
    return v.endsWith('ms') ? parseFloat(v) : Math.round(parseFloat(v) * 1000);
  }));
});

run('contrast_text', () => {
  const p = palette();
  observe('contrast_text', 'light', level(contrast(p.ink, p.marble)));
  observe('contrast_text', 'dark', level(contrast(p.chalk, p.basalt)));
});
run('contrast_secondary', () => {
  const p = palette();
  observe('contrast_secondary', 'level', level(contrast(p.muted, p.marble)));
});
run('contrast_signals', () => {
  const p = palette();
  for (const k of ['verdigris', 'cinnabar', 'ochre']) observe('contrast_signals', k, level(contrast(p[k], p.marble)));
});

run('one_h1', () => observe('one_h1', 'offenders', pages.filter((p) => (p.html.match(/<h1[\s>]/g) ?? []).length !== 1).map((p) => p.url)));
run('lang_set', () =>
  observe('lang_set', 'offenders', pages.filter((p) => !/<html[^>]*\blang="en"[^>]*\bdir="ltr"/.test(p.html)).map((p) => p.url)),
);
run('titled_and_described', () => {
  observe('titled_and_described', 'untitled', pages.filter((p) => !/<title>[^<]+<\/title>/.test(p.html)).map((p) => p.url));
  observe('titled_and_described', 'undescribed', pages.filter((p) => !/<meta name="description" content="[^"]{20,}"/.test(p.html)).map((p) => p.url));
});
run('images_have_alt', () =>
  observe('images_have_alt', 'offenders', pages.flatMap((p) => [...p.html.matchAll(/<img\b[^>]*>/g)].filter((m) => attr(m[0], 'alt') === undefined).map(() => p.url))),
);
run('skip_link', () =>
  observe('skip_link', 'offenders', pages.filter((p) => {
    const body = p.html.slice(p.html.indexOf('<body'));
    const first = /<(a|button|input|select|textarea)\b[^>]*>/.exec(body)?.[0] ?? '';
    return attr(first, 'href') !== '#main' || !ids(p.html).has('main');
  }).map((p) => p.url)),
);
run('reduced_motion', () => {
  const block = /@media\s*\(prefers-reduced-motion:\s*reduce\)\s*{([\s\S]*?})\s*}/.exec(css)?.[1] ?? '';
  observe('reduced_motion', 'respected', /animation-duration:\s*\.?0?\.01ms\s*!important/.test(block) && /transition-duration/.test(block));
});
run('animations_pausable', () => {
  const total = parseFloat(/--total:\s*([\d.]+)ms/.exec(landing.html)?.[1] ?? '0');
  observe('animations_pausable', 'pause_control', total <= 5000 || /<button[^>]*data-console-toggle/.test(landing.html));
});

run('links_resolve', () => {
  const broken = [];
  for (const p of pages) {
    for (const m of p.html.matchAll(/<a\b[^>]*\bhref="([^"]+)"/g)) {
      const href = m[1].replace(/&amp;/g, '&');
      if (/^(https?:|mailto:)/.test(href)) continue;
      const [target, hash] = href.split('#');
      const url = target === '' ? p.url : new URL(target, 'https://x' + p.url).pathname;
      const file = url.endsWith('/') ? path.join(dist, url, 'index.html') : path.join(dist, url);
      if (!existsSync(file)) {
        broken.push(`${p.url} -> ${href}`);
        continue;
      }
      if (hash && url.endsWith('/') && !ids(pageAt(url)?.html ?? '').has(decodeURIComponent(hash))) broken.push(`${p.url} -> ${href}`);
    }
  }
  observe('links_resolve', 'broken', [...new Set(broken)].sort());
});

run('examples_compiled', () => {
  const uncompiled = [];
  for (const p of pages) {
    [...p.html.matchAll(/<figure class="rosetta[^"]*" data-stoic="rosetta"[\s\S]*?<\/figure>/g)].forEach((m, i) => {
      if (!/class="ro-prose"[^>]*>\s*<p>/.test(m[0]) && !/class="ro-diag"/.test(m[0])) uncompiled.push(`${p.url}#${i}`);
    });
  }
  observe('examples_compiled', 'uncompiled', uncompiled);
});

const docsPages = contentPages.filter((p) => p.url.startsWith('/docs/'));
const slugOf = (url) => url.replace(/^\/docs\//, '').replace(/\/$/, '') || 'index';
run('markdown_twins', () =>
  observe('markdown_twins', 'missing', docsPages.filter((p) => !existsSync(path.join(dist, 'docs', `${slugOf(p.url)}.md`))).map((p) => p.url)),
);
run('llms_txt', () => {
  const llms = readFileSync(path.join(dist, 'llms.txt'), 'utf8');
  observe('llms_txt', 'unlisted', docsPages.filter((p) => !llms.includes(p.url) && !llms.includes(`/docs/${slugOf(p.url)}.md`)).map((p) => p.url));
});
run('sitemap', () => {
  const xml = readFileSync(path.join(dist, 'sitemap.xml'), 'utf8');
  const locs = new Set([...xml.matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => new URL(m[1]).pathname));
  observe('sitemap', 'unlisted', contentPages.filter((p) => !locs.has(p.url)).map((p) => p.url));
});
// starting with an agent
const START = '/docs/start-with-an-agent/';
const unescape = (s) => s.replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&');
run('agent_start', () => {
  const hero = /<section[^>]*class="[^"]*\bhero\b[\s\S]*?<\/section>/.exec(landing.html)?.[0] ?? '';
  observe('agent_start', 'hero_link', new RegExp(`<a\\b[^>]*href="${START}"`).test(hero));
  const page = pageAt(START);
  const prompts = page ? [...page.html.matchAll(/<figure\b[^>]*data-prompt[\s\S]*?<\/figure>/g)].map((m) => m[0]) : [];
  const copyable = prompts.map((f) => /<button\b[^>]*data-copy="([^"]+)"/.exec(f)?.[1]).filter(Boolean).map(unescape);
  observe('agent_start', 'prompts', copyable.length);
  // every `stoic …` command in the prompt: its subcommand has help, and that help names each --flag
  const unknown = [];
  const help = new Map();
  const helpOf = (sub) => {
    if (!help.has(sub)) {
      try {
        help.set(sub, execFileSync(stoic, sub ? ['help', sub] : ['--help'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }));
      } catch {
        help.set(sub, null);
      }
    }
    return help.get(sub);
  };
  for (const text of copyable) {
    for (const m of text.matchAll(/`(stoic(?: [^`]*)?)`/g)) {
      const words = m[1].split(/\s+/).slice(1);
      const sub = words[0] && /^[a-z][a-z-]*$/.test(words[0]) ? words[0] : '';
      const h = helpOf(sub);
      if (h === null) {
        unknown.push(m[1]);
        continue;
      }
      for (const flag of words.filter((w) => w.startsWith('--'))) if (!h.includes(flag.replace(/=.*/, ''))) unknown.push(`${m[1]} (${flag})`);
    }
  }
  observe('agent_start', 'unknown', unknown);
});
// The HTML without every <div data-off>: what shows before a script picks something else.
function withoutOff(html) {
  for (;;) {
    const open = /<div\b[^>]*\sdata-off\b[^>]*>/.exec(html);
    if (!open) return html;
    const tags = /<\/?div\b[^>]*>/g;
    tags.lastIndex = open.index;
    let depth = 0;
    let t;
    while ((t = tags.exec(html))) {
      depth += t[0][1] === '/' ? -1 : 1;
      if (!depth) break;
    }
    if (depth) return html;
    html = html.slice(0, open.index) + html.slice(tags.lastIndex);
  }
}
run('install_line', () => {
  // the install lines: a <code> beside a copy control, in a .copy box
  const commandsIn = (html) => {
    const boxes = [...html.matchAll(/<div\b[^>]*class="copy"[^>]*>([\s\S]*?)<\/div>/g)].map((m) => m[1]);
    const shown = boxes.map((b) => /<code\b[^>]*>([\s\S]*?)<\/code>/.exec(b)?.[1]).filter(Boolean).map(unescape);
    const copied = boxes.map((b) => /data-copy="([^"]+)"/.exec(b)?.[1]).filter(Boolean).map(unescape);
    return [...new Set([...shown, ...copied].map((c) => c.trim()))];
  };
  const defaults = commandsIn(withoutOff(landing.html));
  observe('install_line', 'default', defaults.length === 1 ? defaults[0] : defaults);
  observe('install_line', 'downloads', [...new Set(commandsIn(landing.html).flatMap((c) => c.match(/https:\/\/[^\s"']+/g) ?? []))].sort());
  observe('install_line', 'cargo', defaults.some((c) => /\bcargo\b/.test(c)));
});
run('old_links_kept', () => {
  const lines = readFileSync(path.join(dist, '_redirects'), 'utf8').split('\n').map((l) => l.trim().split(/\s+/));
  const moved = {};
  for (const from of ['/sponsor', '/sponsor/']) {
    const line = lines.find((l) => l[0] === from);
    moved[from] = line ? line.slice(1).join(' ') : null;
  }
  observe('old_links_kept', 'moved', moved);
});
run('examples_formatted', () => {
  // the source of every example that compiles, as the page shows it, against what `stoic fmt` writes
  const unformatted = [];
  for (const p of pages) {
    [...p.html.matchAll(/<figure class="rosetta[^"]*" data-stoic="rosetta" data-compiled="ok"[\s\S]*?<pre class="ro-code"[^>]*><code>([\s\S]*?)<\/code><\/pre>/g)].forEach((m, i) => {
      const source = unescape(m[1].replace(/<[^>]+>/g, '')) + '\n';
      const formatted = execFileSync(stoic, ['fmt', '-'], { input: source, encoding: 'utf8' });
      if (formatted !== source) unformatted.push(`${p.url}#${i}`);
    });
  }
  observe('examples_formatted', 'unformatted', unformatted);
});

run('llms_txt_leads', () => {
  const llms = readFileSync(path.join(dist, 'llms.txt'), 'utf8');
  const first = /\]\(([^)]+)\)/.exec(llms)?.[1];
  observe('llms_txt_leads', 'first', first ? new URL(first, 'https://x').pathname : null);
});
run('copy_page', () => {
  const twinOf = (url) => (url.startsWith('/docs/') ? `/docs/${slugOf(url)}.md` : `${url.replace(/\/$/, '')}.md`);
  const targets = contentPages.filter((p) => p.url.startsWith('/docs/') || p.url === '/why/' || p.url === '/support/');
  observe(
    'copy_page',
    'missing',
    targets
      .filter((p) => {
        const twin = twinOf(p.url);
        return !new RegExp(`<button\\b[^>]*data-copy-url="${twin}"`).test(p.html) || !existsSync(path.join(dist, twin));
      })
      .map((p) => p.url),
  );
});
run('canonical_domain', () => {
  const urls = pages.flatMap((p) => [...p.html.matchAll(/<link rel="canonical" href="([^"]+)"/g)].map((m) => m[1]));
  urls.push(...[...readFileSync(path.join(dist, 'sitemap.xml'), 'utf8').matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => m[1]));
  // llms.txt links to this site and to the repository; only the site's own links count here
  const llms = [...readFileSync(path.join(dist, 'llms.txt'), 'utf8').matchAll(/\]\((https?:[^)]+)\)/g)].map((m) => m[1]);
  urls.push(...llms.filter((u) => !/github\.com/.test(u)));
  observe('canonical_domain', 'offsite', [...new Set(urls.filter((u) => new URL(u).origin !== 'https://stoic-lang.org'))].sort());
});
run('one_contact', () => {
  const support = pageAt('/support/');
  observe('one_contact', 'support', support ? /href="mailto:([^"?]+)/.exec(support.html)?.[1] ?? null : null);
  // addresses in code are an example's data (ada@acme.com); everything else is the site speaking
  const others = new Set();
  const outsideCode = (f, text) =>
    f.endsWith('.html')
      ? text.replace(/<(figure|pre|code|script|style)\b[\s\S]*?<\/\1>/g, '')
      : text.replace(/```[\s\S]*?```/g, '').replace(/`[^`\n]*`/g, '');
  for (const f of files.filter((f) => /\.(html|md|txt|xml)$|_headers$|_redirects$/.test(f))) {
    for (const m of outsideCode(f, readFileSync(f, 'utf8')).matchAll(/[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}/g)) {
      if (m[0] !== 'emir@stoic-lang.org') others.add(m[0]);
    }
  }
  observe('one_contact', 'others', [...others].sort());
});
run('no_borrowed_accounts', () => {
  const platform = /^https?:\/\/(?:www\.)?(?:github\.com\/sponsors\/|opencollective\.com\/|patreon\.com\/|ko-fi\.com\/|liberapay\.com\/|buymeacoffee\.com\/)/i;
  // the support page first: it is where such a link would go, so it must be there to be read
  const support = pageAt('/support/');
  if (!support) throw new Error('no /support/ page to read');
  const targets = [support, ...pages.filter((p) => p !== support)].flatMap((p) => [...p.html.matchAll(/\bhref="([^"]+)"/g)].map((m) => m[1]));
  const redirects = path.join(dist, '_redirects');
  if (existsSync(redirects)) {
    for (const line of readFileSync(redirects, 'utf8').split('\n')) {
      const target = line.trim().startsWith('#') ? undefined : line.trim().split(/\s+/)[1];
      if (target) targets.push(target);
    }
  }
  observe('no_borrowed_accounts', 'platforms', [...new Set(targets.filter((t) => platform.test(t)))].sort());
});
run('structured_data', () => {
  const ld = JSON.parse(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/.exec(landing.html)[1]);
  observe('structured_data', 'type', ld['@type']);
});

run('landing_js_budget', () => {
  let bytes = 0;
  for (const m of landing.html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/g)) {
    const type = attr(m[1], 'type');
    if (type === 'application/ld+json' || type === 'speculationrules') continue;
    const src = attr(m[1], 'src');
    bytes += gz(src ? (src.startsWith('/') ? readFileSync(path.join(dist, src)) : '') : m[2]);
  }
  observe('landing_js_budget', 'within', bytes <= 24 * 1024);
  console.log(`landing JS: ${(bytes / 1024).toFixed(1)} KB gzipped`);
});
run('css_budget', () => {
  // CSS is inlined into each page: measure the landing page's, plus any stylesheet files
  const inline = [...landing.html.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)].map((m) => m[1]).join('\n');
  const bytes = gz(inline) + cssFiles.reduce((n, f) => n + gz(readFileSync(f)), 0);
  observe('css_budget', 'within', bytes <= 48 * 1024);
  console.log(`CSS: ${(bytes / 1024).toFixed(1)} KB gzipped`);
});
run('no_third_party', () => {
  const hosts = new Set();
  for (const p of pages) {
    for (const m of p.html.matchAll(/<(?:script|img|iframe|video|audio|source)\b[^>]*\bsrc="([^"]+)"/g)) if (/^https?:/.test(m[1])) hosts.add(new URL(m[1]).host);
    for (const m of p.html.matchAll(/<link\b[^>]*rel="(?:stylesheet|preload|modulepreload)"[^>]*>/g)) {
      const href = attr(m[0], 'href');
      if (href && /^https?:/.test(href)) hosts.add(new URL(href).host);
    }
  }
  // the one analytics provider chosen at build time, if any, is the only host allowed
  if (process.env.PUBLIC_CF_BEACON_TOKEN) hosts.delete('static.cloudflareinsights.com');
  if (process.env.PUBLIC_PLAUSIBLE_DOMAIN) hosts.delete('plausible.io');
  observe('no_third_party', 'hosts', [...hosts].sort());
});

// mark.alignment: measured in a browser, once the fonts are in.
const MARK = `(async () => {
  await document.fonts.ready;
  const word = document.querySelector('.brand .word');
  const mark = document.querySelector('.brand svg').getBoundingClientRect();
  const probe = document.createElement('span');
  probe.style.cssText = 'display:inline-block;width:0;height:0;vertical-align:baseline';
  word.appendChild(probe);
  const baseline = probe.getBoundingClientRect().top;
  probe.remove();
  const cs = getComputedStyle(word);
  // The cap height: the top of an H (flat, no overshoot) as the font draws it. Drawn at 16x the
  // scale (same font size, so the same optical size), so a renderer that snaps the glyph to whole
  // pixels (Linux hints it, and measureText reports the snapped box) moves it by 1/32px at most.
  const K = 16, size = parseFloat(cs.fontSize), at = size * 1.5;
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = Math.ceil(size * 2 * K);
  const ctx = canvas.getContext('2d', { willReadFrequently: true });
  ctx.scale(K, K);
  ctx.font = cs.fontStyle + ' ' + cs.fontWeight + ' ' + cs.fontSize + ' ' + cs.fontFamily;
  ctx.fillText('H', size * 0.25, at);
  const px = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
  let ascent = 0;
  for (let y = 0; y < canvas.height && !ascent; y++) {
    let ink = 0; // the row's most-covered pixel: its alpha is how much of the row the edge fills
    for (let x = 0; x < canvas.width; x++) ink = Math.max(ink, px[(y * canvas.width + x) * 4 + 3]);
    if (ink) ascent = at - (y + 1 - ink / 255) / K;
  }
  if (!ascent) throw new Error('the H drew nothing');
  const capTop = baseline - ascent;
  return { top: Math.round(mark.top - capTop), bottom: Math.round(mark.bottom - baseline) };
})()`;
try {
  await withBrowser(dist, async (page) => {
    observe('mark_aligned', 'desktop', await page.measure('/', 1440, 900, MARK));
    observe('mark_aligned', 'phone', await page.measure('/', 390, 844, MARK));
  });
} catch (e) {
  failed('mark_aligned', e);
}

// ---------- steadiness: real pointer and click events in a browser ----------
const STEADY = ['no_layout_shift', 'labels_keep_width', 'tabs_keep_height', 'hover_steady', 'theme_switch_whole', 'glyph_hover_still', 'glyphs_act', 'glyphs_return', 'glyphs_stay_visible', 'glyph_acts_smooth', 'glyph_techniques', 'glyphs_in_card', 'loop_node_whole', 'header_persists'];
try {
  await withBrowser(dist, async (page) => {
    await page.goto('/', 1440, 900);
    // Bring every section in and let the reveals and the hero finish, so only interaction is measured.
    await page.eval(`(async () => { for (let y = 0; y < document.body.scrollHeight; y += 500) { scrollTo(0, y); await new Promise((r) => setTimeout(r, 40)); } scrollTo(0, 0); return true; })()`);
    await page.sleep(16000);
    await page.eval(`(() => { window.__shift = 0; new PerformanceObserver((l) => { for (const e of l.getEntries()) window.__shift += e.value; }).observe({ type: 'layout-shift' }); return true; })()`);

    // header_persists
    observe('header_persists', 'name', await page.eval(`getComputedStyle(document.querySelector('.site-header')).viewTransitionName`));

    // labels_keep_width: click each control whose label changes; it must change, and keep its width.
    const resized = [];
    let running = 0;
    const width = (sel) => page.eval(`document.querySelector(${JSON.stringify(sel)}).getBoundingClientRect().width`);
    const label = (sel) => page.eval(`document.querySelector(${JSON.stringify(sel)}).innerText.trim()`); // the visible label
    for (const [name, sel, clicks] of [['copy', '.hero [data-copy]', 1], ['theme', '[data-theme-toggle]', 3], ['console', '[data-console-toggle]', 1]]) {
      const c = await page.centre(sel);
      for (let i = 0; i < clicks; i++) {
        const [w0, l0] = [await width(sel), await label(sel)];
        await page.click(c.x, c.y);
        await page.sleep(80);
        const [w1, l1] = [await width(sel), await label(sel)];
        if (l0 === l1) resized.push(`${name}: label never changed (${l0})`);
        else if (Math.abs(w1 - w0) > 0.5) resized.push(`${name}: ${l0} -> ${l1} (${(w1 - w0).toFixed(1)}px)`);
        if (name === 'theme') {
          // theme_switch_whole: right after a switch, no colour should still be easing on its own.
          running = Math.max(running, await page.eval(`document.getAnimations().filter((a) => a.constructor.name === 'CSSTransition' && /color|background|border/.test(a.transitionProperty) && a.playState === 'running').length`));
        }
        await page.sleep(400);
      }
    }
    observe('labels_keep_width', 'resized', resized);
    observe('theme_switch_whole', 'running', running);

    // tabs_keep_height
    const tabs = await page.eval(`document.querySelectorAll('.domains [role=tab]').length`);
    const boxHeight = () => page.eval(`document.querySelector('.domains').getBoundingClientRect().height`);
    const h0 = await boxHeight();
    let jump = 0;
    for (let i = 0; i < tabs; i++) {
      const c = await page.centre(`.domains [role=tab]:nth-of-type(${i + 1})`);
      await page.click(c.x, c.y);
      await page.sleep(120);
      jump = Math.max(jump, Math.abs((await boxHeight()) - h0));
    }
    observe('tabs_keep_height', 'jump', Math.round(jump));

    // hover_steady: sweep across the visible example's first line of tokens.
    await page.click((await page.centre('.domains [role=tab]:nth-of-type(1)')).x, (await page.centre('.domains [role=tab]:nth-of-type(1)')).y);
    const line = await page.eval(`(() => {
      const fig = document.querySelector('.domains [role=tabpanel]:not([hidden]):not([data-off]) .rosetta');
      fig.scrollIntoView({ block: 'center', behavior: 'instant' });
      const refs = [...fig.querySelectorAll('.ro-code [data-ref]')].slice(0, 5).map((t) => t.getBoundingClientRect());
      const code = fig.querySelector('.ro-code').getBoundingClientRect();
      window.__flips = 0;
      let on = fig.classList.contains('has-focus');
      new MutationObserver(() => { const now = fig.classList.contains('has-focus'); if (now !== on) { window.__flips++; on = now; } }).observe(fig, { attributes: true, attributeFilter: ['class'] });
      return { x0: code.left + 4, y: refs[0].top + refs[0].height / 2, x1: refs[refs.length - 1].left + refs[refs.length - 1].width / 2 };
    })()`);
    await page.move(line.x0, line.y);
    await page.move(line.x1, line.y, 40);
    await page.sleep(300);
    observe('hover_steady', 'flips', await page.eval('window.__flips'));

    // no_layout_shift: everything above, plus hovering the header and the buttons.
    for (const sel of ['.site-header nav a', '.hero .btn', '.agents .card', '.site-footer a']) {
      const c = await page.centre(sel);
      await page.move(c.x, c.y);
      await page.sleep(150);
    }
    observe('no_layout_shift', 'shift', Math.round((await page.eval('window.__shift')) * 1000));

    // glyphs_act and glyph_hover_still: hover every tile; its characters must animate,
    // each tile its own way, and the glyph's layout box must never change size.
    await page.goto('/docs/glyphs/', 1440, 900);
    await page.sleep(1500);
    const tiles = await page.eval(`document.querySelectorAll('.glyph-table .tile').length`);
    let resize = 0;
    let animated = 0;
    const unsettled = [];
    const vanished = [];
    const jumps = [];
    const escaped = [];
    const techniques = new Set();
    const signatures = new Set();
    for (let i = 1; i <= tiles; i++) {
      const sel = `.glyph-table .tile:nth-child(${i})`;
      const layout = `(() => { const g = document.querySelector(${JSON.stringify(sel + ' .g')}); return [g.offsetWidth, g.offsetHeight]; })()`;
      await page.move(5, 5, 2);
      await page.sleep(250);
      const c = await page.centre(sel);
      const before = await page.eval(layout);
      // follow the act on every frame: each character's centre and opacity, everything it
      // draws against the card's edges, and the techniques its animations use
      await page.eval(`(() => {
        const tile = document.querySelector(${JSON.stringify(sel)}), g = tile.querySelector('.g'), card = tile.querySelector('a');
        const em = parseFloat(getComputedStyle(g).fontSize);
        const cs = [...g.querySelectorAll('.c')].filter((c) => c.getBBox().width > 0);
        const parts = [...g.querySelectorAll('path')];
        const centre = (c) => { const r = c.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; };
        let prev = cs.map(centre);
        window.__gs = { min: 1, jump: 0, on: true, escaped: false, tech: [] };
        const tech = new Set();
        const f = () => {
          cs.forEach((c, i) => {
            window.__gs.min = Math.min(window.__gs.min, +getComputedStyle(c).opacity);
            const now = centre(c);
            window.__gs.jump = Math.max(window.__gs.jump, Math.hypot(now.x - prev[i].x, now.y - prev[i].y) / em);
            prev[i] = now;
          });
          const k = card.getBoundingClientRect();
          for (const p of parts) {
            const r = p.getBoundingClientRect();
            if (!r.width) continue;
            const seen = +getComputedStyle(p).opacity * +getComputedStyle(p.parentElement).opacity;
            if (seen > 0.05 && (r.left < k.left - 0.5 || r.right > k.right + 0.5 || r.top < k.top - 0.5 || r.bottom > k.bottom + 0.5)) window.__gs.escaped = true;
          }
          for (const a of document.getAnimations()) {
            const t = a.effect && a.effect.target;
            if (!t || !g.contains(t) || a.playState !== 'running') continue;
            const props = new Set(a.effect.getKeyframes().flatMap((kf) => Object.keys(kf)));
            // a spring may be the animation's easing or a keyframe's
            const easing = [getComputedStyle(t).animationTimingFunction, ...a.effect.getKeyframes().map((kf) => kf.easing || '')].join(' ');
            if (props.has('strokeDashoffset')) tech.add('draw');
            if (props.has('clipPath') && !t.closest('.tear')) tech.add('mask');
            if (/linear\\(/.test(easing) && /\\b1\\.[1-9]/.test(easing)) tech.add('elastic');
            if (t.closest('.goo') && +getComputedStyle(t.closest('.goo')).opacity > 0) tech.add('viscous');
            if (t.closest('.tear')) tech.add('glitch');
          }
          window.__gs.tech = [...tech];
          if (window.__gs.on) requestAnimationFrame(f);
        };
        requestAnimationFrame(f);
        return true;
      })()`);
      await page.move(c.x, c.y, 3);
      await page.sleep(220);
      const names = await page.eval(`(() => { const g = document.querySelector(${JSON.stringify(sel + ' .g')}); return [...new Set(document.getAnimations().filter((a) => a.animationName && g.contains(a.effect.target)).map((a) => a.animationName))].sort(); })()`);
      const during = await page.eval(layout);
      await page.sleep(700);
      await page.sleep(500);
      const after = await page.eval(layout);
      const id = await page.eval(`document.querySelector(${JSON.stringify(sel)}).dataset.id`);
      // Read the rest once the act is over, not after a guess at how long it takes: every
      // finite animation in the glyph has finished (a slow runner starts them late), then a
      // frame has drawn its end.
      const act = await page.eval(`(async () => {
        const g = document.querySelector(${JSON.stringify(sel + ' .g')});
        const acts = document.getAnimations().filter((a) => a.effect && a.effect.target && g.contains(a.effect.target) && a.effect.getComputedTiming().endTime !== Infinity);
        await Promise.all(acts.map((a) => a.finished.catch(() => {})));
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        window.__gs.on = false; const rest = [...document.querySelectorAll(${JSON.stringify(sel + ' .c')})].every((c) => { const cs = getComputedStyle(c); return ['none', 'matrix(1, 0, 0, 1, 0, 0)'].includes(cs.transform) && cs.translate === 'none' && cs.rotate === 'none' && cs.scale === 'none' && cs.opacity === '1'; }); return { min: window.__gs.min, jump: window.__gs.jump, rest, escaped: window.__gs.escaped, tech: window.__gs.tech }; })()`);
      for (const t of act.tech) techniques.add(t);
      if (act.escaped) escaped.push(id);
      if (!act.rest) unsettled.push(id);
      if (act.min < 0.2) vanished.push(id);
      if (act.jump > 1 / 7) jumps.push(`${id} (${act.jump.toFixed(2)}em)`);
      if (names.length) animated++;
      signatures.add(names.join('+'));
      for (const box of [during, after]) resize = Math.max(resize, Math.abs(box[0] - before[0]), Math.abs(box[1] - before[1]));
    }
    observe('glyph_hover_still', 'resize', Math.round(resize));
    observe('glyphs_act', 'animated', animated);
    observe('glyphs_act', 'distinct', [...signatures].filter(Boolean).length);
    observe('glyphs_return', 'unsettled', unsettled);
    observe('glyphs_stay_visible', 'vanished', vanished);
    observe('glyph_acts_smooth', 'jumps', jumps);
    observe('glyph_techniques', 'used', [...techniques].sort());
    observe('glyphs_in_card', 'escaped', escaped);

    // loop_node_whole: the lit node's halo inside the nav's visible box
    observe('loop_node_whole', 'clipped', await page.eval(`(() => {
      const nav = document.querySelector('.loopnav'), group = nav.querySelector('.group.here');
      const n = nav.getBoundingClientRect(), g = group.getBoundingClientRect(), dot = getComputedStyle(group, '::before');
      const spread = Math.max(0, ...[...dot.boxShadow.matchAll(/(-?[\\d.]+)px/g)].map((m) => +m[1]).filter((v, i) => i % 4 === 3));
      const left = g.left + parseFloat(dot.left) - spread, top = g.top + parseFloat(dot.top) - spread;
      const right = g.left + parseFloat(dot.left) + parseFloat(dot.width) + spread, bottom = g.top + parseFloat(dot.top) + parseFloat(dot.height) + spread;
      const inner = { left: n.left + nav.clientLeft, top: n.top + nav.clientTop, right: n.left + nav.clientLeft + nav.clientWidth, bottom: n.top + nav.clientTop + nav.clientHeight };
      return Math.ceil(Math.max(0, inner.left - left, top < inner.top ? inner.top - top : 0, right - inner.right, bottom - inner.bottom));
    })()`));
  });
} catch (e) {
  for (const id of STEADY) failed(id, e);
}

// focus_keeps_shape: read the built CSS.
run('focus_keeps_shape', () => {
  const reshaping = [];
  for (const m of css.matchAll(/([^{}]*:focus(?:-visible|-within)?[^{}]*)\{([^}]*)\}/g)) {
    if (/(^|;|\s)(border-radius|padding|margin|width|height|border-width)\s*:/.test(m[2])) reshaping.push(m[1].trim());
  }
  observe('focus_keeps_shape', 'reshaping', [...new Set(reshaping)]);
});

// ---------- wow: the landing page's motion, with motion allowed and reduced ----------
const WOW = ['field_alive', 'still_when_reduced', 'headlines_whole', 'hero_title_lands', 'cheap_to_draw'];
try {
  await withBrowser(dist, async (page) => {
    const frames = () => page.eval('window.__stoicField ? window.__stoicField.frames : -1');

    // field_alive: frames while on screen, none while scrolled away
    await page.goto('/', 1440, 900);
    await page.sleep(1200);
    const a = await frames();
    await page.sleep(1000);
    const b = await frames();
    observe('field_alive', 'on_screen', b - a > 20);
    await page.eval(`scrollTo({ top: document.body.scrollHeight, behavior: 'instant' }), true`);
    await page.sleep(400);
    const c = await frames();
    await page.sleep(1000);
    observe('field_alive', 'off_screen', (await frames()) - c);

    // cheap_to_draw, at runtime: the field's frame rate and pixel density on a 2x screen
    const expensive = [];
    await page.goto('/', 1440, 900, { dpr: 2 });
    await page.sleep(900);
    const f0 = await frames();
    await page.sleep(1000);
    const fps = (await frames()) - f0;
    if (fps > 32) expensive.push(`the hero field drew ${fps} frames in a second`);
    const density = await page.eval(`(() => { const c = document.querySelector('[data-field]'); return c.width / c.clientWidth; })()`);
    if (density > 1.5) expensive.push(`the hero field draws at ${density}x device pixels`);
    if ((await page.eval(`getComputedStyle(document.querySelector('[data-field]')).maskImage`)) !== 'none') expensive.push('the hero field is masked in CSS');

    // hero_title_lands: every letter on its baseline once the animation is over
    const settledNow = `(() => {
      const chis = [...document.querySelectorAll('.ht .chi')];
      const rest = (el) => { const cs = getComputedStyle(el); return ['none', '0px', '0px 0px'].includes(cs.translate) && ['none', '0deg'].includes(cs.rotate) && cs.opacity === '1' && getComputedStyle(el.parentElement).opacity === '1'; };
      return chis.length > 0 && chis.every(rest);
    })()`;
    await page.goto('/', 1440, 900);
    await page.sleep(3600);
    const motionSettled = await page.eval(settledNow);
    const green = await page.eval(`(() => {
      const probe = document.createElement('span'); probe.style.color = 'var(--ok)'; document.body.append(probe);
      const ok = getComputedStyle(probe).color; probe.remove();
      return [...document.querySelectorAll('.ht .hw')].map((w) => [...w.querySelectorAll('.chi')].filter((c) => getComputedStyle(c).color === ok).map((c) => c.textContent).join('')).filter(Boolean).join(' ');
    })()`);

    await page.goto('/', 1440, 900, { reduce: true });
    await page.eval(`(async () => { for (let y = 0; y < document.body.scrollHeight; y += 700) { scrollTo({ top: y, behavior: 'instant' }); await new Promise((r) => setTimeout(r, 30)); } return true; })()`);
    await page.sleep(1500);
    observe('still_when_reduced', 'looping', await page.eval(`document.getAnimations().filter((a) => a.playState === 'running' && a.effect && a.effect.getComputedTiming().iterations === Infinity).length`));
    observe('still_when_reduced', 'field_frames', await frames());
    observe('headlines_whole', 'hidden_words', await page.eval(`[...document.querySelectorAll('[data-split] .wi')].filter((wi) => {
      const box = wi.parentElement.getBoundingClientRect(), r = wi.getBoundingClientRect();
      return r.top >= box.bottom - 1 || r.bottom <= box.top + 1 || getComputedStyle(wi).opacity === '0' || !wi.textContent.trim();
    }).length`));
    observe('hero_title_lands', 'settled', { motion: motionSettled, reduced: await page.eval(settledNow) });
    observe('hero_title_lands', 'green', green);

    // cheap_to_draw, in the build: blending, backdrop blur, animated blur, layers, prerendering
    for (const m of css.matchAll(/([^{}]+)\{[^}]*mix-blend-mode\s*:/g)) expensive.push(`mix-blend-mode on ${m[1].trim()}`);
    for (const m of css.matchAll(/([^{}]+)\{[^}]*backdrop-filter\s*:/g)) expensive.push(`backdrop-filter on ${m[1].trim()}`);
    for (const m of css.matchAll(/@keyframes\s+([\w-]+)\s*\{((?:[^{}]*\{[^}]*\})*)[^{}]*\}/g)) if (/blur\(/.test(m[2])) expensive.push(`a blur animated in @keyframes ${m[1]}`);
    for (const m of css.matchAll(/([^{}]+)\{([^}]*)\}/g)) if (/filter\s*:[^;]*blur\(/.test(m[2]) && /transition[^;]*(filter|all)/.test(m[2])) expensive.push(`a blur transition on ${m[1].trim()}`);
    for (const m of css.matchAll(/([^{}]+)\{[^}]*will-change\s*:/g)) {
      const cls = [...m[1].matchAll(/\.([\w-]+)/g)].map((c) => c[1]).pop();
      const most = cls ? Math.max(...pages.map((p) => (p.html.match(new RegExp(`class="[^"]*\\b${cls}\\b`, 'g')) ?? []).length)) : 0;
      if (most > 3) expensive.push(`will-change on .${cls}, repeated ${most} times`);
    }
    if (/"prerender"/.test(/<script type="speculationrules">([\s\S]*?)<\/script>/.exec(landing.html)?.[1] ?? '')) expensive.push('links are prerendered');
    observe('cheap_to_draw', 'expensive', [...new Set(expensive)]);
  });
} catch (e) {
  for (const id of WOW) failed(id, e);
}

// voice.claims: the site says what Stoic does and shows it working; it never scores it.
// Prose only: code, terminals and examples are the product working, not claims.
const prose = (html) =>
  html
    .replace(/<(script|style|template|svg|pre|code)\b[\s\S]*?<\/\1>/g, ' ')
    .replace(/<figure\b[\s\S]*?<\/figure>/g, ' ')
    .replace(/<[^>]+>/g, ' ')
    .replace(/&[a-z#0-9]+;/g, ' ')
    .replace(/\s+/g, ' ');
const METRICS = [
  ['a percentage', /\d+(?:[.,]\d+)?\s?%/],
  ['a benchmark or study', /\b(?:benchmarks?|pilot|stud(?:y|ies)|evidence|arxiv|swe-bench|preprint)\b/i],
  // comparisons with other tools or ways of working; "compared with the lock" is verify's own behaviour, not a claim
  ['a comparison', /REQUIREMENTS\.md|\b(?:[Ff]aster|[Bb]etter|[Cc]heaper|[Ss]afer|[Ss]tronger|more reliable) than\b|\bvs\.?\s|\bunlike (?:other|plain|Markdown)/],
];
run('no_metrics', () => {
  const ours = (url) => url === '/' || url === '/why/' || url === '/support/' || url.startsWith('/docs/');
  const found = [];
  for (const p of contentPages.filter((p) => ours(p.url))) {
    const main = /<main\b[\s\S]*?<\/main>/.exec(p.html)?.[0] ?? p.html;
    const text = prose(main);
    for (const [what, re] of METRICS) {
      const m = re.exec(text);
      if (m) found.push(`${p.url}: ${what} ("${text.slice(Math.max(0, m.index - 30), m.index + m[0].length + 30).trim()}")`);
    }
  }
  observe('no_metrics', 'found', found);
});
run('guarantees_shown', () => {
  const list = /<ol class="guarantees"[\s\S]*?<\/ol>/.exec(landing.html)?.[0] ?? '';
  const shown = [...list.matchAll(/<li\b[\s\S]*?<\/li>/g)].filter((m) => /<code\b/.test(m[0]) && prose(m[0]).trim().length > 20);
  observe('guarantees_shown', 'count', shown.length);
});

// anatomy_exact: the one-line anatomy, measured as drawn, at a wide and a narrow width.
try {
  await withBrowser(dist, async (page) => {
    const layout = { misaligned: [], overlaps: [], crossed: [], outside: [], miscoloured: [], unmet: [] };
    for (const [w, h] of [[1440, 900], [390, 844]]) {
      await page.goto('/', w, h);
      await page.eval(`(() => { document.querySelector('.anatomy').scrollIntoView({ block: 'center', behavior: 'instant' }); return true; })()`);
      await page.sleep(2200); // the marks draw in on reveal; measure them settled
      const r = await page.eval(`(() => {
        const out = { misaligned: [], overlaps: [], crossed: [], outside: [], miscoloured: [], unmet: [] };
        const frame = document.querySelector('.anatomy .frame');
        const visible = document.querySelector('.anatomy .line:not(.ghost) code');
        // a range over characters [a, b) of the visible line, across its highlight spans
        const range = (a, b) => {
          const walk = document.createTreeWalker(visible, NodeFilter.SHOW_TEXT);
          const rg = document.createRange();
          let pos = 0, n, started = false;
          while ((n = walk.nextNode())) {
            const len = n.textContent.length;
            if (!started && a < pos + len) { rg.setStart(n, a - pos); started = true; }
            if (started && b <= pos + len) { rg.setEnd(n, b - pos); break; }
            pos += len;
          }
          return rg.getBoundingClientRect();
        };
        const segs = [...document.querySelectorAll('.anatomy .seg')];
        if (!segs.length) out.misaligned.push('no part is marked');
        const labs = segs.map((s) => s.querySelector('.lab'));
        const z = (el) => +getComputedStyle(el).zIndex || 0;
        const hit = (a, b) => a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1;
        for (const s of segs) {
          const name = s.dataset.label, at = +s.dataset.at, len = +s.dataset.len;
          const chars = range(at, at + len), u = s.querySelector('.u').getBoundingClientRect();
          if (Math.abs(chars.left - u.left) > 1 || Math.abs(chars.right - u.right) > 1) out.misaligned.push(name + ' (' + Math.round(u.left - chars.left) + 'px, ' + Math.round(u.right - chars.right) + 'px)');
          // the colour of the part's middle character, as the line draws it
          const walk = document.createTreeWalker(visible, NodeFilter.SHOW_TEXT);
          let pos = 0, n, mid = at + Math.floor(len / 2), colour = '';
          while ((n = walk.nextNode())) { if (mid < pos + n.textContent.length) { colour = getComputedStyle(n.parentElement).color; break; } pos += n.textContent.length; }
          if (getComputedStyle(s.querySelector('.u')).backgroundColor !== colour) out.miscoloured.push(name);
          const stem = s.querySelector('.stem').getBoundingClientRect(), lab = s.querySelector('.lab').getBoundingClientRect();
          if (Math.abs(stem.left - lab.left) > 1) out.unmet.push(name + ' (' + Math.round(stem.left - lab.left) + 'px)');
        }
        for (let i = 0; i < labs.length; i++) for (let j = i + 1; j < labs.length; j++)
          if (hit(labs[i].getBoundingClientRect(), labs[j].getBoundingClientRect())) out.overlaps.push(segs[i].dataset.label + '/' + segs[j].dataset.label);
        segs.forEach((s, i) => {
          const stem = s.querySelector('.stem');
          labs.forEach((l, j) => { if (i !== j && hit(stem.getBoundingClientRect(), l.getBoundingClientRect()) && z(stem) >= z(l)) out.crossed.push(s.dataset.label + ' over ' + segs[j].dataset.label); });
        });
        const f = frame.getBoundingClientRect(), fig = document.querySelector('.anatomy').getBoundingClientRect();
        for (const el of document.querySelectorAll('.anatomy .lab, .anatomy .stem, .anatomy .u')) {
          const b = el.getBoundingClientRect();
          if (b.bottom > f.bottom + 1 || b.top < f.top - 1) out.outside.push((el.closest('.seg').dataset.label) + ' ' + el.className + ' cut off');
        }
        if (${w} >= 1024 && frame.scrollWidth > frame.clientWidth + 1) out.outside.push('the line scrolls at ${w}px');
        if (fig.right > document.documentElement.clientWidth + 1) out.outside.push('the figure is wider than the page');
        return out;
      })()`);
      for (const k of Object.keys(layout)) layout[k].push(...r[k].map((x) => `${x} at ${w}`));
    }
    observe('anatomy_exact', 'layout', layout);
  });
} catch (e) {
  failed('anatomy_exact', e);
}

// first visit: what the landing page downloads, and how much work it asks for.
run('fallbacks_fitted', () => {
  const faces = [...css.matchAll(/@font-face\s*{([^}]*)}/g)].map((m) => m[1]);
  const unfitted = [];
  for (const v of ['--font-display', '--font-text', '--font-mono']) {
    const families = prop(v).split(',').map((f) => f.trim().replace(/^["']|["']$/g, ''));
    const fitted = families.some((f) => faces.some((face) => face.includes(f) && /size-adjust\s*:/.test(face) && /ascent-override\s*:/.test(face) && /local\(/.test(face)));
    if (!fitted) unfitted.push(v);
  }
  observe('fallbacks_fitted', 'unfitted', unfitted);
});
run('fonts_cover_text', () => {
  const coverage = new Set(JSON.parse(readFileSync(path.join(dist, '_fonts/coverage.json'), 'utf8')).codepoints);
  const missing = new Set();
  for (const p of pages) {
    const text = p.html
      .replace(/<(script|style|svg)\b[\s\S]*?<\/\1>/g, ' ')
      .replace(/<[^>]+>/g, ' ')
      .replace(/&#(\d+);/g, (_, n) => String.fromCodePoint(+n))
      .replace(/&#x([0-9a-f]+);/gi, (_, n) => String.fromCodePoint(parseInt(n, 16)))
      .replace(/&(amp|lt|gt|quot|apos|nbsp);/g, (_, e) => ({ amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ' })[e]);
    for (const ch of text) if (!/\s/.test(ch) && !coverage.has(ch.codePointAt(0))) missing.add(ch);
  }
  observe('fonts_cover_text', 'missing', [...missing].sort());
});
try {
  await withBrowser(dist, async (page) => {
    const reqs = await page.network('/', 1440, 900);
    const fonts = reqs.filter((r) => r.type === 'Font');
    const bytes = fonts.reduce((n, r) => n + r.bytes, 0);
    observe('fonts_budget', 'within', bytes > 0 && bytes <= 140 * 1024);
    console.log(`fonts on the landing page: ${(bytes / 1024).toFixed(1)} KB in ${fonts.length} file(s)`);
    const pathOf = (u) => new URL(u, 'http://x').pathname;
    const preloads = [...landing.html.matchAll(/<link\b[^>]*rel="preload"[^>]*>/g)].map((m) => m[0]).filter((l) => /as="font"/.test(l)).map((l) => pathOf(attr(l, 'href')));
    const headers = existsSync(path.join(dist, '_headers')) ? readFileSync(path.join(dist, '_headers'), 'utf8') : '';
    observe('fonts_preloaded', 'unpreloaded', fonts.map((f) => pathOf(f.url)).filter((u) => !preloads.includes(u)));
    observe('fonts_preloaded', 'unhinted', preloads.filter((u) => !headers.includes(`<${u}>; rel=preload; as=font`)));
  });
} catch (e) {
  for (const id of ['fonts_budget', 'fonts_preloaded']) failed(id, e);
}

// pages_fit: no page is wider than the window at phone, tablet and desktop widths.
try {
  await withBrowser(dist, async (page) => {
    const wider = [];
    for (const p of contentPages) {
      for (const w of [360, 390, 820, 1024, 1440]) {
        await page.goto(p.url, w, 900, { reduce: true });
        const over = await page.eval(`document.documentElement.scrollWidth - document.documentElement.clientWidth`);
        if (over > 1) wider.push(`${p.url} at ${w}px (${over}px too wide)`);
      }
    }
    observe('pages_fit', 'wider', wider);
  });
} catch (e) {
  failed('pages_fit', e);
}

// install_per_os: the install boxes and the hero's command, as visitors on each system see them.
try {
  await withBrowser(dist, async (page) => {
    const visitors = {
      windows: { userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36', platform: 'Windows', navigatorPlatform: 'Win32' },
      macos: { userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36', platform: 'macOS', navigatorPlatform: 'MacIntel' },
      linux: { userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36', platform: 'Linux', navigatorPlatform: 'Linux x86_64' },
    };
    // every install box on the page: its tabs that hold one command with a Copy control that copies it, and the tab(s) on show
    const BOXES = `[...document.querySelectorAll('[data-install]')].map((box) => {
      const seen = (el) => el.checkVisibility({ visibilityProperty: true });
      const panels = [...box.querySelectorAll('[role=tabpanel]')];
      const tabs = [...box.querySelectorAll('[role=tab]')].map((t) => {
        const p = document.getElementById(t.getAttribute('aria-controls'));
        const copies = p ? [...p.querySelectorAll('.copy')] : [];
        const code = copies[0]?.querySelector('code')?.textContent.trim();
        const copy = copies[0]?.querySelector('[data-copy]')?.dataset.copy?.trim();
        return { label: t.textContent.trim(), ok: copies.length === 1 && !!code && code === copy, runs: code?.split(/\\s+/)[0], panel: p };
      });
      const shown = tabs.filter((t) => t.panel && seen(t.panel)).map((t) => t.label);
      const note = box.lastElementChild;
      return {
        tabs: tabs.filter((t) => t.ok).map((t) => t.label),
        runs: tabs.filter((t) => t.ok).map((t) => t.runs),
        chosen: panels.length > 1 && shown.length === panels.length ? 'all' : shown.join(', '),
        note: !!note && note.classList.contains('install-note') && /cargo install --git /.test(note.textContent),
      };
    })`;
    const HERO = `[...document.querySelectorAll('.hero .copy')].filter((c) => c.checkVisibility({ visibilityProperty: true })).map((c) => c.querySelector('code').textContent.trim().split(/\\s+/)[0])`;
    const one = (values) => {
      const distinct = [...new Set(values.map((v) => JSON.stringify(v)))].map((v) => JSON.parse(v));
      return distinct.length === 1 ? distinct[0] : distinct;
    };
    const chosen = {};
    const hero = {};
    const all = [];
    for (const [who, ua] of [...Object.entries(visitors), ['no_script', visitors.linux]]) {
      const scripts = who !== 'no_script';
      const boxes = [];
      for (const url of ['/', '/docs/']) {
        await page.goto(url, 1440, 900, { ua, scripts, reduce: true });
        await page.sleep(200);
        const found = await page.eval(BOXES);
        if (!found.length) boxes.push({ tabs: [], runs: [], chosen: `no install box on ${url}`, note: false });
        boxes.push(...found);
        if (url === '/') hero[who] = one(await page.eval(HERO));
      }
      chosen[who] = one(boxes.map((b) => b.chosen));
      all.push(...boxes);
    }
    observe('install_per_os', 'tabs', one(all.map((b) => b.tabs)));
    observe('install_per_os', 'runs', one(all.map((b) => b.runs)));
    observe('install_per_os', 'chosen', chosen);
    observe('install_per_os', 'hero', hero);
    observe('install_per_os', 'note', all.every((b) => b.note));
  });
} catch (e) {
  failed('install_per_os', e);
}

// the hero: the headline on cue, the words clear of the field, no false controls.
try {
  await withBrowser(dist, async (page) => {
    await page.goto('/', 1440, 900);
    await page.sleep(400);
    const cue = await page.eval(`(() => {
      const ht = document.querySelector('.hero .ht');
      const box = ht.getBoundingClientRect();
      const chs = [...ht.querySelectorAll('.ch')];
      // where the letters are (their own boxes, whatever their animation is doing to their insides)
      const left = Math.min(...chs.map((c) => c.getBoundingClientRect().left)), right = Math.max(...chs.map((c) => c.getBoundingClientRect().right));
      const widthMatches = Math.abs(box.width - (right - left)) <= 2;
      const timed = chs.every((c) => { const r = c.getBoundingClientRect(); const f = parseFloat(getComputedStyle(c).getPropertyValue('--f')); return Math.abs(f - (r.left + r.width / 2 - box.left) / box.width) <= 0.02; });
      return { fontsReady: !!(window.__ht && window.__ht.fontsReady), inStep: widthMatches && timed && ht.classList.contains('go') };
    })()`);
    observe('hero_title_on_cue', 'fonts_ready', cue.fontsReady);
    observe('hero_title_on_cue', 'in_step', cue.inStep);

    await page.sleep(2500);
    observe('hero_words_clear', 'under_words', await page.eval(`(() => {
      const c = document.querySelector('[data-field]'), ctx = c.getContext('2d'), cr = c.getBoundingClientRect(), k = c.width / cr.width;
      let most = 0;
      for (const el of document.querySelectorAll('.hero .ht, .hero .lede, .hero .ctas')) {
        const r = el.getBoundingClientRect();
        const x = Math.max(0, Math.floor((r.left - cr.left) * k)), y = Math.max(0, Math.floor((r.top - cr.top) * k));
        const w = Math.min(c.width - x, Math.ceil(r.width * k)), h = Math.min(c.height - y, Math.ceil(r.height * k));
        if (w <= 0 || h <= 0) continue;
        const px = ctx.getImageData(x, y, w, h).data;
        for (let i = 3; i < px.length; i += 4) if (px[i] > most) most = px[i];
      }
      return most;
    })()`));

    observe('no_false_controls', 'fake', await page.eval(`[...document.querySelectorAll('.console *')].filter((el) => {
      if (el.closest('button, a')) return false;
      const tabLike = el.classList.contains('tab') && !el.classList.contains('is-on');
      return tabLike || getComputedStyle(el).cursor === 'pointer';
    }).map((el) => el.className || el.tagName)`));
  });
} catch (e) {
  for (const id of ['hero_title_on_cue', 'hero_words_clear', 'no_false_controls']) failed(id, e);
}


// scrollbars_ours: a block that scrolls sideways has a thin scrollbar in the site's colours.
try {
  await withBrowser(dist, async (page) => {
    const foreign = [];
    for (const [url, w] of [['/', 390], ['/docs/', 390], ['/docs/everywhere/', 390], ['/docs/reference/', 390], ['/docs/everywhere/', 1440]]) {
      await page.goto(url, w, 844);
      const found = await page.eval(`[...document.querySelectorAll('main *')].filter((el) => { const cs = getComputedStyle(el); return /auto|scroll/.test(cs.overflowX) && el.scrollWidth > el.clientWidth + 1; }).filter((el) => { const cs = getComputedStyle(el); return cs.scrollbarWidth !== 'none' && (cs.scrollbarWidth !== 'thin' || cs.scrollbarColor === 'auto'); }).map((el) => (el.className || el.tagName).toString().split(' ')[0])`);
      for (const f of found) foreign.push(`${f} on ${url} at ${w}`);
    }
    observe('scrollbars_ours', 'foreign', [...new Set(foreign)]);
  });
} catch (e) {
  failed('scrollbars_ours', e);
}

// all_revealed: scroll each page to its very end; nothing waiting to be revealed may stay hidden.
try {
  await withBrowser(dist, async (page) => {
    const hidden = [];
    for (const url of ['/', '/docs/glyphs/', '/docs/', '/why/']) {
      await page.goto(url, 1440, 900);
      await page.eval(`(async () => { for (let y = 0; y <= document.body.scrollHeight; y += 300) { scrollTo({ top: y, behavior: 'instant' }); await new Promise((r) => setTimeout(r, 60)); } scrollTo({ top: document.body.scrollHeight, behavior: 'instant' }); return true; })()`);
      await page.sleep(1800);
      // hidden: marked as waiting, and never revealed (what was on the first screen never waits)
      const left = await page.eval(`[...document.querySelectorAll('[data-reveal], [data-split], .rosetta[data-anim]')].filter((el) => el.classList.contains('wait') && !el.classList.contains('is-in')).map((el) => (el.dataset.id || el.id || el.className).toString().split(' ')[0])`);
      for (const l of left) hidden.push(`${url} ${l}`);
    }
    observe('all_revealed', 'hidden', hidden);
  });
} catch (e) {
  failed('all_revealed', e);
}

// no_outlined_text: a stroke on a variable font shows its overlapping contours.
run('no_outlined_text', () => {
  const stroked = [];
  for (const m of css.matchAll(/([^{}]+)\{[^}]*-webkit-text-stroke(?:-width)?\s*:\s*([^;}]+)/g)) {
    if (!/^\s*0(px)?\s*$/.test(m[2])) stroked.push(m[1].trim().replace(/\[data-astro-cid-\w+\]/g, ''));
  }
  observe('no_outlined_text', 'stroked', [...new Set(stroked)]);
});

// opens_whole: open each page; nothing on its first screen fades in after the first paint, and nothing shifts.
try {
  await withBrowser(dist, async (page) => {
    let shift = 0;
    const fading = [];
    for (const url of ['/', '/docs/', '/docs/glyphs/', '/why/']) {
      await page.goto(url, 1440, 900);
      const r = await page.eval(`(async () => {
        let s = 0;
        new PerformanceObserver((l) => { for (const e of l.getEntries()) s += e.value; }).observe({ type: 'layout-shift', buffered: true });
        await new Promise((res) => setTimeout(res, 250));
        // what is on the first screen and still not fully there (the hero headline and the field are the one deliberate entrance)
        const fading = [...document.querySelectorAll('main *')].filter((el) => {
          if (el.closest('.ht, [data-field], .console, .hero .stage, .anchor')) return false;
          const r = el.getBoundingClientRect();
          if (r.bottom <= 0 || r.top >= innerHeight || !r.width || !r.height) return false;
          if (!el.textContent.trim() || el.children.length) return false;
          let o = 1;
          for (let a = el; a && a !== document.body; a = a.parentElement) o *= +getComputedStyle(a).opacity;
          return o < 0.98;
        }).map((el) => (el.className || el.tagName).toString().split(' ')[0]);
        await new Promise((res) => setTimeout(res, 2250));
        return { s, fading: [...new Set(fading)] };
      })()`);
      shift = Math.max(shift, r.s);
      for (const f of r.fading) fading.push(`${url} ${f}`);
    }
    observe('opens_whole', 'shift', Math.round(shift * 1000));
    observe('opens_whole', 'fading', fading);
  });
} catch (e) {
  failed('opens_whole', e);
}

// impeccable_clean: Impeccable's design anti-pattern detector over the served pages.
// Accepted, as the spec says: the cream palette (the brand's marble), the compiler's own
// repeated names inside an example, and advisories.
{
  const ACCEPTED = new Set(['cream-palette', 'repeated-container-text']);
  try {
    const site = await serve(dist);
    const findings = [];
    try {
      for (const url of ['/', '/docs/', '/docs/glyphs/', '/why/']) {
        // asynchronously: the server answering Impeccable runs in this same process
        const out = await new Promise((resolve, reject) => {
          execFile('npx', ['-y', 'impeccable@4.12.0', 'detect', '--json', site.origin + url], { encoding: 'utf8', timeout: 180000, maxBuffer: 8 << 20 }, (err, stdout) => {
            if (err && err.code !== 2) reject(err); // 2: findings, still a scan
            else resolve(stdout);
          });
        });
        for (const f of JSON.parse(out)) {
          if (f.severity === 'advisory' || ACCEPTED.has(f.antipattern)) continue;
          findings.push(`${url} ${f.antipattern}: ${String(f.snippet).slice(0, 80)}`);
        }
      }
    } finally {
      await site.close();
    }
    observe('impeccable_clean', 'findings', findings);
  } catch (e) {
    failed('impeccable_clean', e);
  }
}

// glyphs_visibly_act: an act that runs but changes no pixel is no act at all.
try {
  await withBrowser(dist, async (page) => {
    await page.goto('/docs/glyphs/', 1440, 900);
    await page.eval(`window.scrollTo(0, document.documentElement.scrollHeight); 1`);
    await new Promise((r) => setTimeout(r, 1500));
    const ids = await page.eval(`[...document.querySelectorAll('.glyph-table:not(.compact) .tile')].map((t) => t.dataset.id)`);
    const unseen = [];
    const seenBy = {};
    for (const id of ids) {
      await page.centre(`.tile[data-id='${id}'] a`);
      await page.move(4, 450);
      await new Promise((r) => setTimeout(r, 300));
      // the glyph's own box, in document coordinates (the screenshot clip's frame)
      const box = await page.eval(`(() => { const a = document.querySelector(".tile[data-id='${id}'] a"), g = a.querySelector('.gs').getBoundingClientRect(), c = a.getBoundingClientRect();
        return { x: c.left + scrollX, y: g.top + scrollY - 10, width: c.width, height: g.height + 20, cx: c.left + c.width / 2, cy: c.top + c.height / 2 }; })()`);
      const shot = () => page.capture({ x: box.x, y: box.y, width: box.width, height: box.height });
      // frames through the act, then the same tile still hovered once the act is over:
      // the hover's own background is in both, so only the act can tell them apart
      await page.move(box.cx, box.cy);
      // Let the hover's own transitions settle, then hold the act's animations still and
      // step them through their own timelines, so the frames don't depend on how fast this
      // machine takes screenshots (a slow runner used to miss a short act entirely).
      await new Promise((r) => setTimeout(r, 400));
      const sel = JSON.stringify(`.tile[data-id='${id}'] a`);
      await page.eval(`(() => { const a = document.querySelector(${sel});
        window.__act = a.getAnimations({ subtree: true }).filter((x) => x instanceof CSSAnimation && isFinite(x.effect.getComputedTiming().endTime));
        for (const x of window.__act) x.pause(); return window.__act.length; })()`);
      const frames = [];
      for (const at of [0.1, 0.2, 0.3, 0.45, 0.6, 0.8]) {
        await page.eval(`(() => { for (const x of window.__act) x.currentTime = x.effect.getComputedTiming().endTime * ${at}; return 1; })()`);
        await new Promise((r) => setTimeout(r, 60));
        frames.push(await shot());
      }
      await page.eval(`(() => { for (const x of window.__act) x.finish(); window.__act = []; return 1; })()`);
      await new Promise((r) => setTimeout(r, 150));
      const after = await shot();
      // how much visibly differs (a channel moves by more than a fifth), as a share of the
      // glyph's ink: an edge
      // fringe from a copy under the ink is not an act
      const seen = await page.eval(`(async () => {
        const load = (b) => new Promise((r) => { const i = new Image(); i.onload = () => r(i); i.src = 'data:image/png;base64,' + b; });
        const px = async (b) => { const i = await load(b), c = new OffscreenCanvas(i.width, i.height), x = c.getContext('2d'); x.drawImage(i, 0, 0); return x.getImageData(0, 0, i.width, i.height).data; };
        const base = await px(${JSON.stringify(after)});
        // the glyph's ink at rest: pixels far from the tile's background (its top-left corner)
        let ink = 0;
        for (let k = 0; k < base.length; k += 4) if (Math.max(Math.abs(base[k] - base[0]), Math.abs(base[k + 1] - base[1]), Math.abs(base[k + 2] - base[2])) > 51) ink++;
        let most = 0;
        for (const f of ${JSON.stringify(frames)}) {
          const d = await px(f);
          let n = 0;
          for (let k = 0; k < d.length; k += 4) if (Math.max(Math.abs(d[k] - base[k]), Math.abs(d[k + 1] - base[k + 1]), Math.abs(d[k + 2] - base[k + 2])) > 51) n++;
          most = Math.max(most, n);
        }
        return Math.round((100 * most) / Math.max(ink, 1));
      })()`);
      seenBy[id] = seen;
      const changed = seen >= 30; // at least 30% of the glyph's own ink area visibly changes
      if (!changed) unseen.push(id);
      await page.move(4, 450);
      await new Promise((r) => setTimeout(r, 200));
    }
    if (process.env.SEEN) console.error(JSON.stringify(seenBy));
    observe('glyphs_visibly_act', 'unseen', unseen);
  });
} catch (e) {
  failed('glyphs_visibly_act', e);
}
