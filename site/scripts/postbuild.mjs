// After `astro build`: write Cloudflare's _headers (security, caching, a CSP
// that allows exactly the inline scripts the build produced) and _redirects
// (short links we can point anywhere later).
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import path from 'node:path';

const dist = path.resolve('dist');
const repo = 'https://github.com/stoic-lang/stoic'; // keep in sync with src/config.ts

const walk = (dir) =>
  readdirSync(dir).flatMap((f) => {
    const p = path.join(dir, f);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });

const hashes = new Set();
for (const file of walk(dist).filter((f) => f.endsWith('.html'))) {
  const html = readFileSync(file, 'utf8');
  for (const m of html.matchAll(/<script(?![^>]*\bsrc=)([^>]*)>([\s\S]*?)<\/script>/g)) {
    const type = /type="([^"]+)"/.exec(m[1])?.[1];
    if (type === 'application/ld+json' || type === 'speculationrules') continue;
    hashes.add(`'sha256-${createHash('sha256').update(m[2]).digest('base64')}'`);
  }
}

// Early hints: the fonts the pages preload, announced in the response headers so a
// CDN can start sending them before the HTML has arrived.
const preloads = new Set();
for (const file of walk(dist).filter((f) => f.endsWith('.html'))) {
  for (const m of readFileSync(file, 'utf8').matchAll(/<link\b[^>]*rel="preload"[^>]*>/g)) {
    if (!/as="font"/.test(m[0])) continue;
    const href = /href="([^"]+)"/.exec(m[0])?.[1];
    if (href) preloads.add(href);
  }
}
const hints = [...preloads].map((h) => `  Link: <${h}>; rel=preload; as=font; type=font/woff2; crossorigin`).join('\n');

const analytics = [];
if (process.env.PUBLIC_CF_BEACON_TOKEN) analytics.push('https://static.cloudflareinsights.com', 'https://cloudflareinsights.com');
if (process.env.PUBLIC_PLAUSIBLE_DOMAIN) analytics.push('https://plausible.io');

const csp = [
  "default-src 'self'",
  `script-src 'self' 'inline-speculation-rules' ${[...hashes].join(' ')} ${analytics.join(' ')}`.trim(),
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self' data:",
  "font-src 'self'",
  `connect-src 'self' ${analytics.join(' ')}`.trim(),
  "frame-ancestors 'none'",
  "base-uri 'self'",
  "form-action 'self'",
  'upgrade-insecure-requests',
].join('; ');

writeFileSync(
  path.join(dist, '_headers'),
  `/*
  Content-Security-Policy: ${csp}
  X-Content-Type-Options: nosniff
  Referrer-Policy: strict-origin-when-cross-origin
  Permissions-Policy: camera=(), microphone=(), geolocation=(), interest-cohort=()
  Cross-Origin-Opener-Policy: same-origin
  Strict-Transport-Security: max-age=31536000; includeSubDomains; preload
${hints}

/_astro/*
  Cache-Control: public, max-age=31536000, immutable

/*.md
  Content-Type: text/markdown; charset=utf-8
  Cache-Control: public, max-age=3600
  Access-Control-Allow-Origin: *

/llms.txt
  Cache-Control: public, max-age=3600
  Access-Control-Allow-Origin: *

/llms-full.txt
  Cache-Control: public, max-age=3600
  Access-Control-Allow-Origin: *

/og.png
  Cache-Control: public, max-age=86400
`,
);

writeFileSync(
  path.join(dist, '_redirects'),
  `# Short links. Change the targets here; the links stay.
/gh            ${repo}  302
/github        ${repo}  302
/source        ${repo}  302
/install       /docs/#install  302
/install.sh    https://github.com/stoic-lang/stoic/releases/latest/download/stoic-lang-installer.sh  302
/install.ps1   https://github.com/stoic-lang/stoic/releases/latest/download/stoic-lang-installer.ps1  302
/start         /docs/  302
/agent         /docs/start-with-an-agent/  302
/syntax        /docs/glyphs/  301
/evidence      /why/  301
/evidence/     /why/  301
/sponsor       /support/  301
/sponsor/      /support/  301
/docs/syntax   /docs/glyphs/  301
/guide         /docs/writing/  301
/readme        /docs/reference/  301
`,
);

console.log(`postbuild: _headers (${hashes.size} inline script hash(es), ${preloads.size} early hint(s)), _redirects`);
