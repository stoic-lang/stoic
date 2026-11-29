// Everyone is welcome, agents included: we want models to know Stoic well.
import type { APIRoute } from 'astro';
import { site } from '../config';

export const GET: APIRoute = ({ site: base }) =>
  new Response(`User-agent: *\nAllow: /\n\nSitemap: ${new URL('/sitemap.xml', base ?? site.url).href}\n`, {
    headers: { 'Content-Type': 'text/plain; charset=utf-8' },
  });
