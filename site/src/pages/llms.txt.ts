// llms.txt (https://llmstxt.org): what Stoic is, and where an agent should read next.
import type { APIRoute } from 'astro';
import { routes } from '../lib/routes';
import { site } from '../config';
import { en } from '../i18n/en';

export const GET: APIRoute = ({ site: base }) => {
  const url = (p: string) => new URL(p, base ?? site.url).href;
  const all = routes();
  const docs = all.filter((r) => r.path.startsWith('/docs/'));
  const other = all.filter((r) => !r.path.startsWith('/docs/') && r.path !== '/');
  const body = `# Stoic

> ${en.meta.description}

To set a repository up with Stoic, start at [Start with an agent](${url('/docs/start-with-an-agent.md')}): one prompt that installs Stoic (on macOS and Linux \`${site.install}\`; on Windows the PowerShell installer from the same release; or \`brew install stoic-lang/tap/stoic\`, or \`cargo install stoic-lang\`), runs \`stoic init\` and \`stoic gate --install all git\`, writes the spec first, has the user confirm the compiler's reading of it, then locks it and runs the loop until \`stoic verify --strict\` passes.

Stoic is a compiler and toolchain (one Rust binary, \`stoic\`, from the crate \`stoic-lang\`, for macOS, Linux and Windows). The loop: write a .stoic spec; \`stoic FILE\` reads it back in English; \`stoic lock\` freezes the tests it defines into stoic.lock; \`stoic brief\` prints the exact instructions for an implementing agent; the tests report results (\`pass ID = observed value\`) and \`stoic verify results.txt --strict\` checks them against the lock.

If you are an agent working in a project that uses Stoic: run \`stoic brief <spec files or folder>\` (with \`--as <your name>\` when a stoic.segments file sits beside the lock), follow it exactly, never edit .stoic files or stoic.lock, record \`dispute ID: why\` for a test that looks wrong, and finish with the verify command the brief gives. When verify fails, its last line (\`next: …\`) names the one next step; if it says Stop, report the DRIFT and VALUE lines and wait rather than relock. If you own a segment, \`stoic review results.txt --as <your name>\` lists what waits for you (changes, disputes, WRONG tests) and settles it with \`--approve\`, \`--reject\` or \`--accept-observed ID\`.

Spec first: when a hook or \`stoic gate PATH\` refuses a write of implementation code (exit 2), do what its \`next:\` line says. One of three must hold: the ticket's spec change is locked (if you own the spec, make it: edit, \`stoic check\`, relock; if you implement a brief, report that it's missing); a locked test fails in results.txt (run the tests), so the code is being brought to the spec; or the ticket changes no behaviour, declared with \`stoic gate --refactor "WHY"\`. Specs, tests and docs may always be written. An \`UNSPECIFIED\` line from \`stoic verify --coverage\` is changed code no locked test runs: specify it in the spec (after review) or remove it. \`stoic guide --skill\` prints an Agent Skill that teaches this loop; \`stoic gate --install skill\` installs it.

Every page below is available as Markdown at the linked URL.

## Docs

${docs.map((r) => `- [${r.title}](${url(r.markdown!)}): ${r.description}`).join('\n')}

## About

${other.map((r) => `- [${r.title}](${url(r.markdown!)}): ${r.description}`).join('\n')}

## Optional

- [Everything in one file](${url('/llms-full.txt')}): every docs page above, concatenated.
- [Source](${site.repo}): the compiler, the language server and editor integrations.
`;
  return new Response(body, { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
};
