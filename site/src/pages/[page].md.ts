import type { APIRoute } from 'astro';
import { essays, renderEssay } from '../lib/docs';

export function getStaticPaths() {
  return essays.map((d) => ({ params: { page: d.slug } }));
}

export const GET: APIRoute = ({ params }) =>
  new Response(renderEssay(params.page as string).markdown, { headers: { 'Content-Type': 'text/markdown; charset=utf-8' } });
