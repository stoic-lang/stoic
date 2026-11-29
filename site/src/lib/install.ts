// The install box: one tab per way to install, each one command with a Copy
// control, opening on the visitor's system. It is plain HTML so a Markdown page
// (```install in the docs) and an Astro page can both place it; its styles are in
// styles/base.css and its tabs are the site's tab pattern (scripts/site.ts).
//
// Without scripts every panel shows, each under its own label. With them
// (html.js, set before the first paint), the panels share one cell behind the
// tabs, and the one for the visitor's system (html[data-os]) is on show from the
// first paint: CSS picks it until the tab script takes over.
import { site } from '../config';
import { strings } from '../i18n';
import { esc } from './stoic';

const t = strings(undefined);
type Install = (typeof site.installs)[number];

/** One command beside its Copy control: the site's .copy box. */
export function copyBox(install: Install, track: string, extra = ''): string {
  return `<div class="copy" data-os="${install.id}"${extra}><code>${esc(install.command)}</code><button type="button" class="swap" data-copy="${esc(install.command)}" data-track="${esc(track)}"><span data-when="idle">${esc(t.ui.copy)}</span><span data-when="done">${esc(t.ui.copied)}</span></button></div>`;
}

/** The pre-release line, with the command that builds from the repository. */
const note = () => `<p class="install-note">${esc(t.install.note[0])} <code>${esc(site.installFromSource)}</code> ${esc(t.install.note[1])}</p>`;

/** The whole box. `where` names it in ids and analytics, so a page can hold more than one. */
export function installHtml(where: string): string {
  const id = (i: Install) => `install-${where}-${i.id}`;
  const tabs = site.installs
    .map(
      (i, n) =>
        `<button type="button" role="tab" id="${id(i)}-tab" aria-controls="${id(i)}" aria-selected="${n === 0}" tabindex="${n === 0 ? 0 : -1}" data-os="${i.id}" data-for="${i.os.join(' ')}">${esc(t.install.tabs[i.id])}</button>`,
    )
    .join('');
  const panels = site.installs
    .map(
      (i, n) =>
        `<div class="install-panel" role="tabpanel" id="${id(i)}" aria-labelledby="${id(i)}-tab" data-os="${i.id}"${n === 0 ? '' : ' data-off'}><p class="install-label label">${esc(t.install.tabs[i.id])}</p>${copyBox(i, `copy-install-${where}-${i.id}`)}</div>`,
    )
    .join('');
  return `<div class="install" data-install data-tabs><div class="tablist" role="tablist" aria-label="${esc(t.install.label)}">${tabs}</div><div class="install-panels">${panels}</div>${note()}</div>`;
}

/** The same, for a Markdown twin or a text file: every command as plain text. */
export function installMarkdown(): string {
  const lines = site.installs.map((i) => `- ${t.install.plain[i.id]}: \`${i.command}\``);
  return `${lines.join('\n')}\n\n${t.install.note[0]} \`${site.installFromSource}\` ${t.install.note[1]}`;
}
