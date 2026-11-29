import path from 'node:path';
// Astro bundles pages before rendering them, so module-relative paths don't
// survive; builds always run from site/.
export const siteRoot = process.env.STOIC_SITE_ROOT ?? process.cwd();
export const repoRoot = path.resolve(siteRoot, '..');
