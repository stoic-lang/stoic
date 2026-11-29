// Every HTML page the site builds, for the sitemap, llms.txt and the tests' expectations.
import { docs, docHref, essays, renderEssay, renderSlug, twinHref } from './docs';

export interface Route { path: string; title: string; description: string; markdown?: string }

export function routes(): Route[] {
  return [
    { path: '/', title: 'Stoic', description: 'Intent, enforced.', markdown: '/docs/index.md' },
    ...docs.map((d) => {
      const r = renderSlug(d.slug);
      return { path: docHref(d.slug), title: r.title, description: r.description, markdown: twinHref(d.slug) };
    }),
    ...essays.map((e) => {
      const r = renderEssay(e.slug);
      return { path: `/${e.slug}/`, title: r.title, description: r.description, markdown: `/${e.slug}.md` };
    }),
  ];
}
