// Before `astro build`: cut each variable font down to what the site uses.
//
// The characters: every one that appears in the site's sources (its pages,
// strings, docs, the repo README and guide it renders, and what the compiler
// prints into examples), plus printable ASCII and common typography. The weight
// axis: only the range the CSS asks for. Optical size, too, is cut to use:
// Newsreader draws its 150px headline and its 21px reading with different
// shapes, so the upright keeps 24 to 72; the italic is drawn mostly at 150px
// (enforced.), so it is pinned at its display size, 72.
//
// Writes src/fonts/*.woff2 for Astro's Fonts API (which preloads them and fits
// fallbacks to their metrics) and public/_fonts/coverage.json, so the site's
// tests can check that no character on a page falls outside the subset.
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import subsetFont from 'subset-font';

const root = path.resolve('.');
const from = (pkg, file) => path.join(root, 'node_modules', pkg, 'files', file);

const FACES = [
  { out: 'newsreader.woff2', src: from('@fontsource-variable/newsreader', 'newsreader-latin-opsz-normal.woff2'), axes: { wght: { min: 340, max: 500 }, opsz: { min: 24, max: 72 } } },
  { out: 'newsreader-italic.woff2', src: from('@fontsource-variable/newsreader', 'newsreader-latin-opsz-italic.woff2'), axes: { wght: { min: 340, max: 420 }, opsz: 72 } },
  { out: 'schibsted-grotesk.woff2', src: from('@fontsource-variable/schibsted-grotesk', 'schibsted-grotesk-latin-wght-normal.woff2'), axes: { wght: { min: 400, max: 700 } } },
  { out: 'atkinson-mono.woff2', src: from('@fontsource-variable/atkinson-hyperlegible-mono', 'atkinson-hyperlegible-mono-latin-wght-normal.woff2'), axes: { wght: { min: 300, max: 700 } } },
];

// Every character the sources can put on a page.
const walk = (dir) =>
  readdirSync(dir).flatMap((f) => {
    const p = path.join(dir, f);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
const sources = [
  ...walk(path.join(root, 'src')).filter((f) => /\.(astro|ts|css)$/.test(f)),
  ...walk(path.join(root, 'content')),
  path.join(root, 'spec/site.stoic'),
  path.join(root, '../README.md'),
  path.join(root, '../docs/REFERENCE.md'), // the reference page, once the README is short
  path.join(root, '../docs/WRITING.md'),
].filter((f) => existsSync(f));
const chars = new Set();
for (const f of sources) for (const ch of readFileSync(f, 'utf8')) if (ch.codePointAt(0) >= 0x20) chars.add(ch);
// printable ASCII and the typography and symbols the compiler and the site may print
for (let c = 0x20; c <= 0x7e; c++) chars.add(String.fromCodePoint(c));
for (const ch of '‘’‚“”„–—…•·′″‹›€™←↑→↓↗↘⇒−×÷≤≥≠≈∞✓✕✗▣■□●○◆▸▹§¶†‡') chars.add(ch);
const text = [...chars].join('');

mkdirSync(path.join(root, 'src/fonts'), { recursive: true });
mkdirSync(path.join(root, 'public/_fonts'), { recursive: true });
let before = 0;
let after = 0;
for (const face of FACES) {
  const input = readFileSync(face.src);
  const output = await subsetFont(input, text, { targetFormat: 'woff2', variationAxes: face.axes });
  writeFileSync(path.join(root, 'src/fonts', face.out), output);
  before += input.length;
  after += output.length;
  console.log(`fonts: ${face.out} ${(input.length / 1024).toFixed(1)} KB -> ${(output.length / 1024).toFixed(1)} KB`);
}
const codepoints = [...chars].map((ch) => ch.codePointAt(0)).sort((a, b) => a - b);
writeFileSync(path.join(root, 'public/_fonts/coverage.json'), JSON.stringify({ characters: codepoints.length, codepoints }) + '\n');
console.log(`fonts: ${(before / 1024).toFixed(1)} KB -> ${(after / 1024).toFixed(1)} KB, ${codepoints.length} characters`);
