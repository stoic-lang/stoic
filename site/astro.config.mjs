// @ts-check
import { defineConfig, fontProviders } from 'astro/config';

// Fonts are cut to what the site uses by scripts/fonts.mjs before each build;
// Astro serves them, preloads them and fits a fallback to each one's metrics,
// so text doesn't move when the real font arrives.
const local = (name, cssVariable, fallbacks, variants) => ({
  provider: fontProviders.local(),
  name,
  cssVariable,
  fallbacks,
  optimizedFallbacks: true,
  display: /** @type {const} */ ('swap'),
  options: { variants },
});

export default defineConfig({
  site: process.env.SITE_URL ?? 'https://stoic-lang.org', // keep in sync with src/config.ts
  trailingSlash: 'always',
  build: { format: 'directory', inlineStylesheets: 'always' }, // no render-blocking stylesheet requests
  i18n: { locales: ['en'], defaultLocale: 'en', routing: { prefixDefaultLocale: false } },
  devToolbar: { enabled: false },
  compressHTML: true,
  fonts: [
    local('Newsreader', '--font-display', ['Iowan Old Style', 'Palatino Linotype', 'Georgia', 'serif'], [
      { src: ['./src/fonts/newsreader.woff2'], weight: '340 500', style: 'normal' },
      { src: ['./src/fonts/newsreader-italic.woff2'], weight: '340 420', style: 'italic' },
    ]),
    local('Schibsted Grotesk', '--font-text', ['ui-sans-serif', 'system-ui', 'sans-serif'], [
      { src: ['./src/fonts/schibsted-grotesk.woff2'], weight: '400 700', style: 'normal' },
    ]),
    local('Atkinson Hyperlegible Mono', '--font-mono', ['ui-monospace', 'SF Mono', 'Menlo', 'monospace'], [
      { src: ['./src/fonts/atkinson-mono.woff2'], weight: '300 700', style: 'normal' },
    ]),
  ],
  vite: { server: { fs: { allow: ['..'] } } },
});
