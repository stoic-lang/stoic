// Each docs page's Markdown twin, for agents and anyone who'd rather read the source.
import type { APIRoute } from 'astro';
import { docs, renderSlug } from '../../lib/docs';

export function getStaticPaths() {
  return docs.map((d) => ({ params: { slug: d.slug || 'index' }, props: { slug: d.slug } }));
}

export const GET: APIRoute = ({ props }) =>
  new Response(renderSlug(props.slug as string).markdown, { headers: { 'Content-Type': 'text/markdown; charset=utf-8' } });
