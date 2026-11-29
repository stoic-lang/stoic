// The social card, drawn at build time with satori (layout) and resvg (pixels).
import { readFileSync } from 'node:fs';
import path from 'node:path';
import satori from 'satori';
import { Resvg } from '@resvg/resvg-js';
import { siteRoot } from './paths';

const font = (pkg: string, file: string) => readFileSync(path.join(siteRoot, 'node_modules/@fontsource', pkg, 'files', file));
const h = (type: string, style: Record<string, unknown>, children?: unknown) => ({ type, props: { style, children } });

const markRects = [
  [2, 2, 20, 3], [5, 7, 2.4, 10], [10.8, 7, 2.4, 10], [16.6, 7, 2.4, 10], [2, 19, 20, 3],
];
const mark = (size: number, color: string) => ({
  type: 'svg',
  props: {
    width: size, height: size, viewBox: '0 0 24 24',
    children: markRects.map(([x, y, w, hh]) => ({ type: 'rect', props: { x, y, width: w, height: hh, fill: color } })),
  },
});

export async function ogPng(): Promise<Uint8Array> {
  const C = { bg: '#11110E', fg: '#ECE8DD', muted: '#ABA697', ok: '#74C2A6', bad: '#F2795F', rule: '#2A2924' };
  const tree = h('div', { width: 1200, height: 630, display: 'flex', flexDirection: 'column', justifyContent: 'flex-start', gap: 120, position: 'relative', background: C.bg, color: C.fg, padding: '56px 72px', fontFamily: 'Newsreader' }, [
    h('div', { display: 'flex', alignItems: 'center', gap: 16, fontSize: 34 }, [mark(36, C.fg), h('span', {}, 'Stoic')]),
    h('div', { display: 'flex', flexDirection: 'column' }, [
      h('div', { display: 'flex', fontSize: 132, lineHeight: 0.95, letterSpacing: '-0.035em' }, [
        h('span', {}, 'Intent, '),
        h('span', { color: C.ok, fontStyle: 'italic' }, 'enforced.'),
      ]),
      h('div', { display: 'flex', fontSize: 36, color: C.muted, marginTop: 24 },
        'A specification language for AI agents. Free and open source.'),
    ]),
    h('div', { display: 'flex', flexDirection: 'column', position: 'absolute', left: 72, top: 500, width: 1056, fontFamily: 'Atkinson Mono', fontSize: 22, borderTop: `1px solid ${C.rule}`, paddingTop: 24, gap: 6 }, [
      h('div', { display: 'flex', color: C.muted }, '$ stoic verify results.txt --strict'),
      h('div', { display: 'flex', color: C.bad }, 'WRONG    fee600 fee: expected 52, observed 53'),
    ]),
  ]);
  const svg = await satori(tree as never, {
    width: 1200,
    height: 630,
    fonts: [
      { name: 'Newsreader', data: font('newsreader', 'newsreader-latin-400-normal.woff'), weight: 400, style: 'normal' },
      { name: 'Newsreader', data: font('newsreader', 'newsreader-latin-400-italic.woff'), weight: 400, style: 'italic' },
      { name: 'Atkinson Mono', data: font('atkinson-hyperlegible-mono', 'atkinson-hyperlegible-mono-latin-400-normal.woff'), weight: 400, style: 'normal' },
    ],
  });
  return new Resvg(svg, { fitTo: { mode: 'width', value: 1200 } }).render().asPng();
}

export function iconPng(size: number, bg = '#F3F0E8', fg = '#17160F'): Uint8Array {
  const rects = markRects.map(([x, y, w, hh]) => `<rect x="${x}" y="${y}" width="${w}" height="${hh}" fill="${fg}"/>`).join('');
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="-6 -6 36 36"><rect x="-6" y="-6" width="36" height="36" fill="${bg}"/>${rects}</svg>`;
  return new Resvg(svg, { fitTo: { mode: 'width', value: size } }).render().asPng();
}
