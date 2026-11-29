// Glyphs as outlines, at build time: each glyph string is shaped with HarfBuzz in
// the site's mono face (pinned at the tiles' weight) and turned into one SVG path
// per character. As outlines they can be drawn stroke by stroke, masked and melted,
// which text can't. Nothing here ships to the browser but the paths.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import * as hb from 'harfbuzzjs';
import subsetFont from 'subset-font';
import { siteRoot } from './paths';

const FACES = {
  mono: { file: 'node_modules/@fontsource-variable/atkinson-hyperlegible-mono/files/atkinson-hyperlegible-mono-latin-wght-normal.woff2', axes: { wght: 300 }, track: -0.04 },
  italic: { file: 'node_modules/@fontsource-variable/newsreader/files/newsreader-latin-opsz-italic.woff2', axes: { wght: 360, opsz: 72 }, track: -0.02 },
  display: { file: 'node_modules/@fontsource-variable/newsreader/files/newsreader-latin-opsz-normal.woff2', axes: { wght: 340, opsz: 72 }, track: -0.06 },
} as const;
type FaceName = keyof typeof FACES;
const UPEM = 1000;
const ASCENT = 800; // the baseline sits 0.8em down a 1em box, as the text did

export interface GlyphChar {
  ch: string;
  d: string;
  x: number; // pen position, in em
  w: number; // advance, in em
}
export interface GlyphOutline {
  width: number; // in em
  viewBox: string;
  chars: GlyphChar[];
}

const fonts = new Map<FaceName, Promise<{ font: hb.Font; upem: number }>>();
function font(face: FaceName): Promise<{ font: hb.Font; upem: number }> {
  if (!fonts.has(face)) fonts.set(face, (async () => {
    const woff2 = readFileSync(path.join(siteRoot, FACES[face].file));
    // every printable ASCII character and the few the glyphs use beyond it
    let text = '…−';
    for (let c = 0x20; c <= 0x7e; c++) text += String.fromCodePoint(c);
    const ttf = await subsetFont(woff2, text, { targetFormat: 'sfnt', variationAxes: FACES[face].axes });
    const hbFace = new hb.Face(new hb.Blob(ttf));
    return { font: new hb.Font(hbFace), upem: hbFace.upem };
  })());
  return fonts.get(face)!;
}

const cache = new Map<string, GlyphOutline>();
export async function outline(text: string, face: FaceName = 'mono'): Promise<GlyphOutline> {
  const key = face + '|' + text;
  const hit = cache.get(key);
  if (hit) return hit;
  const { font: f, upem } = await font(face);
  const k = UPEM / upem; // every face is drawn at 1000 units to the em, whatever its own
  const TRACK = FACES[face].track;
  const buf = new hb.Buffer();
  buf.addText(text);
  buf.guessSegmentProperties();
  hb.shape(f, buf);
  const glyphs = buf.getGlyphInfosAndPositions();
  const chars: GlyphChar[] = [];
  let pen = 0;
  const step = (adv: number) => adv + TRACK * UPEM;
  glyphs.forEach((g) => {
    const ch = [...text][g.cluster] ?? '';
    // font units, y up -> SVG units, y down, placed at the pen
    const d = f
      .glyphToJson(g.codepoint)
      .map((c) => {
        const v: string[] = [];
        for (let i = 0; i < c.values.length; i += 2) v.push(`${Math.round(c.values[i] * k + pen)} ${Math.round(-c.values[i + 1] * k)}`);
        return c.type + v.join(' ');
      })
      .join('');
    chars.push({ ch, d, x: pen / UPEM, w: ((g.xAdvance ?? 0) * k) / UPEM });
    pen += step((g.xAdvance ?? 0) * k);
  });
  const width = Math.max(0, pen - TRACK * UPEM);
  const out = { width: width / UPEM, viewBox: `0 ${-ASCENT} ${Math.round(width)} ${UPEM}`, chars };
  cache.set(key, out);
  return out;
}
