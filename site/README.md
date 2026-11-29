# stoic-lang.org

The Stoic website: a landing page, the docs, and two essays. It's built with Astro as static HTML, and the site is itself a Stoic spec. [`spec/site.stoic`](spec/site.stoic) locks its palette, typefaces, rhythm, contrast, accessibility, page weight, links and agent-facing files, and `pnpm verify` holds every build to them.

Design decisions and the research behind them: [DESIGN.md](DESIGN.md).

## Run it

```sh
cargo build --release          # in the repo root: the site compiles every example with this binary
cd site
pnpm install
pnpm dev                       # http://localhost:4321
pnpm verify                    # build, run the site's tests, stoic verify --strict, stamp the verdict
```

The build looks for the compiler at `$STOIC_BIN`, then `../target/release/stoic`, then `stoic` on the PATH.

## How it's put together

| Where | What |
| --- | --- |
| `spec/site.stoic`, `stoic.lock` | the site's contract (every test checks a value; `mark_aligned` measures layout in headless Chrome via `test/browser.mjs`, so set `CHROME_BIN` if Chrome isn't in a standard place) |
| `test/site.test.mjs` | reads `dist/` and reports what it observes through Stoic's node reporter |
| `src/styles/tokens.css` | every design token; palette, faces and rhythm are locked |
| `scripts/fonts.mjs` | runs first in `pnpm build`: cuts each variable font to the characters and axis ranges the site uses (`src/fonts/`, generated), and writes the coverage the tests check |
| `src/lib/stoic.ts` | the tokenizer behind the highlighting and the syntax animations, and the bridge to the compiler |
| `src/lib/docs.ts` | Markdown rendering: each ` ```stoic ` fence is compiled at build time (` ```stoic error ` must fail, ` ```stoic source ` isn't compiled) |
| `src/lib/install.ts` | the install box, a tab per way to install that opens on the visitor's system: a ` ```install ` fence in the docs, the final call to action, and the hero's one command; the Markdown twin lists every command |
| `src/lib/demo.ts` | the hero's session, run for real at build time |
| `content/docs/*.md`, `content/pages/*.md` | the docs and essays; `../docs/WRITING.md` is rendered too, and the reference is `../docs/REFERENCE.md` (or `../README.md` while there is no REFERENCE.md) |
| `src/i18n/en.ts` | every interface string |
| `scripts/postbuild.mjs` | writes `_headers` (CSP with the build's inline-script hashes, caching) and `_redirects` (short links) |
| `scripts/stamp.mjs` | writes the passing verdict into the footer and the "proof of work" section |

To change a locked token: edit `spec/site.stoic`, run `stoic check spec`, relock with `stoic lock spec --lock stoic.lock`, then change the CSS. `pnpm verify` fails with `WRONG` until both agree.

## Configuration

`src/config.ts` holds what changes between deployments: the domain (`https://stoic-lang.org`, or `SITE_URL` at build time), the repository (`github.com/stoic-lang/stoic`), the install commands (one per tab of the install box) and the contact address. `scripts/postbuild.mjs` repeats the repository URL for `_redirects`. The support page, `/support/` (the old `/sponsor/` redirects there), links to no sponsorship account until Stoic has one of its own (spec: `no_borrowed_accounts`).

## Analytics

Off by default. Both options are cookieless, so they need no consent banner. Set one at build time:

```sh
PUBLIC_CF_BEACON_TOKEN=… pnpm build      # Cloudflare Web Analytics
PUBLIC_PLAUSIBLE_DOMAIN=stoic-lang.org pnpm build   # Plausible, with outbound-link and tagged events
```

The CSP in `_headers` allows the chosen provider automatically. Elements with `data-track="name"` send that event to Plausible when they're clicked or used to copy.

## Deploy

`wrangler.jsonc` serves `dist/` as Cloudflare static assets, which honour `_headers` and `_redirects`. The `Site` workflow (`.github/workflows/site.yml`) verifies every push and pull request, verifying PRs against the lock on the base branch. It deploys `main` only when the repository variable `DEPLOY_SITE` is `true` and the `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` secrets are set.
