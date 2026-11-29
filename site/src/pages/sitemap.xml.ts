import type { APIRoute } from 'astro';
import { routes } from '../lib/routes';
import { site } from '../config';

export const GET: APIRoute = ({ site: base }) => {
  const today = new Date().toISOString().slice(0, 10);
  const urls = routes()
    .map((r) => `  <url><loc>${new URL(r.path, base ?? site.url).href}</loc><lastmod>${today}</lastmod><priority>${r.path === '/' ? '1.0' : r.path.startsWith('/docs/') ? '0.8' : '0.6'}</priority></url>`)
    .join('\n');
  return new Response(`<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${urls}\n</urlset>\n`, {
    headers: { 'Content-Type': 'application/xml; charset=utf-8' },
  });
};
