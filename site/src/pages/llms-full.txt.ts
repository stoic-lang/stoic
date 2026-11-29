import type { APIRoute } from 'astro';
import { docs, essays, renderEssay, renderSlug } from '../lib/docs';

export const GET: APIRoute = () => {
  const parts = [
    ...docs.map((d) => renderSlug(d.slug)),
    ...essays.map((e) => renderEssay(e.slug)),
  ].map((r) => r.markdown.replace(/^---\n[\s\S]*?\n---\n/, '').trim());
  return new Response(parts.join('\n\n---\n\n') + '\n', { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
};
