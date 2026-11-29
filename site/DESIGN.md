# The Stoic website: design

This document records the decisions behind the site and why each one was made. The numbers that matter are locked in `spec/site.stoic` and enforced by `pnpm verify`. If this document and the spec disagree, the spec is right, and `stoic verify` will say so.

## 1. What the best sites do (measured, 2026-11-28)

We downloaded the HTML and every stylesheet of Linear, Stripe, Vercel (Geist), rauno.me, Raycast, Family, and Hyperbolic (by Studio Freight, listed as an Awwwards Site of the Day in May 2025), and extracted the real values. The raw files were kept for re-checking. What they share:

| | Range across the seven | What Stoic does |
| --- | --- | --- |
| Display size (desktop) | 64–78px; Stripe deliberately 44px | 107–152px. A serif carries more size than a grotesque, and the headline is two words. |
| Display line-height | 1.0–1.15 | 0.94 |
| Display tracking | −0.02em (Linear, Family) to −0.06em (Vercel) | −0.034em at the top step, easing to 0 at body size, +0.08em on mono labels |
| Body | 15–17px, line-height 1.4–1.6, about −0.01em | 17→19px fluid, 1.55, 0 (Atkinson is drawn for legibility; we don't squeeze it) |
| Section padding | 96–160px, 6–10× body; Raycast up to 224px | 72→160px fluid, 4.2–8.4× body |
| Container | 1008–1344px; gutters 16px phone, 24–46px desktop | 1344px (84rem); gutters 20→64px fluid |
| Prose measure | about 620px, or 36–42ch | 64ch for docs, 34–46ch for ledes |
| Radii | controls 4–8px, cards 12–16px, shells 24–32px | 0 / 3 / 6 / 10px. Deliberately below the range: see §4. |
| Borders | 1px (0.5px on HiDPI) at 5–16% alpha | 1px at 12–14% (`--rule`) and 28–32% (`--rule-strong`) |
| Motion | hover 100–160ms, state 200–300ms, entrance 500ms–1s | 120 / 240 / 480 / 960ms |
| Easing | expo-out (.16,1,.3,1) at four sites; (.25,1,.5,1); (.32,.72,0,1) for sheets | `--ease-out` (.16,1,.3,1), `--ease-settle` (.25,1,.5,1), `--ease-in-out` (.65,0,.35,1) |

What separates the best of them, and what we took:

1. **Tokens, not one-off values.** Linear and Stripe swap token values per breakpoint instead of overriding components. We go one step further: the scale is fluid (`clamp()` from 360px to 1440px), so there is no breakpoint in the type or spacing at all.
2. **Visible structure in place of decoration.** Vercel's 1px guide grid, rauno's cross marks. Stoic uses hairlines as structure: the glyph table, the loop rail in the docs, the drawn rules over the five verbs. There is not a single drop shadow on a card.
3. **A choreographed but optional hero.** Linear's blur and rise, Family's rotating words. Ours tells a story (write, read back, lock, another agent's change, verify) with real compiler output, and it pauses (WCAG 2.2.2), reduces, and degrades to its final frame. The headline is enforced as you watch: its letters arrive loose, a `stoic verify` line crosses them, and each snaps onto the baseline as the line reaches it, *enforced.* turning green. Behind it, a field of glyphs drifts and answers the pointer.
4. **Current CSS.** `text-wrap: balance/pretty`, `color-mix(in oklab)`, scroll-driven animation, cross-document view transitions, Speculation Rules. All progressive: none of them is needed to read the page.

## 2. Tone

**Who it's for.** In order: engineers running AI agents on real codebases, who have watched a green suite hide a regression; tech leads and engineering managers rolling agents out to a team, who need something reviewable; platform and infrastructure engineers, who want one contract across services and pipelines; people building agents, who want cheap models to be safe to use. They're experienced, skeptical of hype, and short on time.

**How it speaks.** Two voices, each where it belongs.

- *Headlines are Jobs.* Short, declarative, concrete, rhythmic. Two beats where possible: "Intent, enforced." "The suite was green. The money was wrong." "Five verbs. One loop." "Cheap models. Expensive guarantees." No adjectives doing a noun's work, and no "revolutionary".
- *Body copy is Matuschak.* Explain the mechanism; reason in public; say what something doesn't do. "Here is how it happens." "Enforcement asks for something in return."

**Rules we hold the copy to.**
- **Stoic speaks for itself.** No statistics, percentages, benchmarks, studies, or comparisons with other tools or ways of working. A language doesn't argue its speed; it runs. The site shows Stoic working (its real output, built with the site) and states what it guarantees by construction. `no_metrics` in the spec holds the prose to that.
- Every terminal on the site is real output from the `stoic` binary at build time.
- Claim the mechanism, not the outcome: "verify compares what the test observed with what you locked", not "never ship a bug again".
- Honesty is the persuasion. A skeptical engineer is converted by the sentence that admits a limit.

## 3. Type

Three faces. Each has a reason to exist, and the reasons rhyme.

- **Newsreader** (Production Type, for Google Fonts) for display and reading. A text face designed for the screen, with optical sizes from 6 to 72 points, so the 150px headline and the 19px docs reading use different drawings of the same letters. Its italic is the site's one flourish ("*enforced.*"). Philosophy: a newspaper face, made for reading closely and believing what you read.
- **Schibsted Grotesk** for text and UI. A grotesque commissioned by Schibsted, the Scandinavian news group, for reading news on screens: open, even and unshowy, so it carries long paragraphs without drawing attention to itself. It sits beside Newsreader the way a newspaper's body text sits beside its headlines, two faces made for the same job of close reading. (It replaced Atkinson Hyperlegible Next, whose legibility shapes read as utilitarian next to Newsreader.)
- **Atkinson Hyperlegible Mono** for code and terminals. The same principle applied to code, which is exactly where a 0 mistaken for an O, or an l for a 1, costs the most. A spec language should be set in a face that can't be misread.

All three are open-source (SIL OFL) and self-hosted, with no font CDN (`faces_locked font_hosts=[]`). Before each build `scripts/fonts.mjs` cuts every variable font to the characters the site's sources use and to the part of each axis the CSS asks for: Newsreader 340–500 at optical sizes 24–72, its italic 340–420 pinned at 72 (its main use is the 150px *enforced.*), Schibsted Grotesk 400–700, Mono 300–700. The four files went from 323 KB to about 113 KB. Astro's Fonts API serves them, preloads them, and generates a fallback fitted to each one's metrics, so text doesn't move when the real font arrives; `_headers` announces them as Early Hints. `fonts_cover_text` checks that no character on any page falls outside the subset.

## 4. Tokens

All in `src/styles/tokens.css`. The palette, faces and rhythm are locked in the spec.

**Colour: marble and basalt, verdigris and cinnabar.** Light is warm marble (`#F3F0E8`) and ink (`#17160F`). Dark is basalt (`#11110E`) and chalk (`#ECE8DD`). The accent is verdigris (`#2D6A58`), the green of old bronze, meaning *verified* and used for links. Cinnabar (`#B0341D`), the Roman red, means *WRONG*. Ochre (`#875810`) means *DRIFT*. Lapis marks values in code. The colours carry the same meaning as the CLI's verdicts, so a colour on the page always says the same thing it says in a terminal. Every text pair is at least WCAG AA, and body text is AAA in both themes (`contrast_*` tests).

**Rhythm: two numbers, doubled.** One unit, `--u`, is the body size. Every distance is the unit × ¼, ½, ¾, 1, 1½, 2, 3, 4, 6 or 8: the doublings of 1 and of 1.5, a perfect fifth (3:2). Any two distances on the page are in a simple ratio, which is what makes a page feel "tailored" without anyone being able to say why. Type follows a fluid modular scale, 1.2 on a phone to 1.333 wide.

**Radii: stone is cut, not moulded.** 0 for structure (sections, tables, the glyph grid), 3px for chips and inline code, 6px for buttons, 10px for cards and consoles, and a circle only for a status dot. An inner radius is the outer one minus the padding between them. It's below what the measured sites use, on purpose: Stoic's character is restraint.

**Negative space and negative spacing.** Display tracking goes negative as size grows. The headline is pulled 0.045em left so the serif of the I sits on the margin (optical alignment). `hanging-punctuation` hangs quotes. The footer's giant wordmark is cut by the bottom of the page. The mobile nav bleeds to the screen edge with negative margins so it scrolls edge to edge.

**Cheap to draw.** Nothing makes the browser redo the whole screen every frame: no blended overlays, no backdrop blur, no animated blur, no `will-change` on repeated elements, the canvas capped at 30fps and 1.5× pixels, links prefetched rather than prerendered (`cheap_to_draw` holds the build to it).

**Motion: things settle; nothing bounces.** Durations double (120 / 240 / 480 / 960ms). There is no spring overshoot anywhere: a stoic interface doesn't wobble. Reveals are opacity, a 0.6em rise and a 6px blur clearing, once, never again. Under `prefers-reduced-motion`, every animation and transition is effectively instant and every element starts in its final place (`reduced_motion` test). If the script fails to load, a failsafe in `<head>` removes the reveal state after 2.5s, so content can never be stuck invisible.

## 5. Documentation: a different approach

Most docs are a reference list with a search box. Stoic's are built around four ideas.

1. **The docs are the loop.** The navigation isn't a table of contents. It's the five verbs (write, lock and verify, build) on a single hairline, with your position as a lit node. You always know where you are in the workflow, not just in the docs.
2. **Every example is a Rosetta stone.** A ` ```stoic ` block in the Markdown becomes the source, highlighted token by token, above the compiler's own English reading of it, produced at build time by the real binary. If an example stops compiling, the build fails. If an example meant to fail starts compiling, the build fails too. The docs can't drift from the language.
3. **The syntax is animated as reading.** When an example scrolls into view, its tokens arrive in reading order (14ms apart), then the English settles in sentence by sentence, the way the compiler reads it. Point at a field, an event or a name and the sentence it became lights up. It's the fastest way to learn a notation: watch it be read.
4. **A specimen sheet, not a keyword list.** Stoic has no keywords, so the reference is a type specimen of its seventeen glyphs (plus "your words"), grouped by family (structure, behaviour, firmness, tests). Each glyph acts out its meaning on hover: the tag opens and closes, the repeat spins, the strict mark stamps down, the checked value drives its arrow into the lock. Only transforms move, so nothing reflows.

## 6. Flow: the landing page as an argument

The order is a sequence of feelings, each answering the one before:

1. **Promise**: "Intent, enforced." With a story that plays in about 14 seconds and ends on WRONG.
2. **Tension**: "The suite was green. The money was wrong." The reader recognises their own fear.
3. **Relief**: five verbs, one loop. The mechanism is simple.
4. **Ease**: no keywords, seventeen glyphs, one line taken apart.
5. **Range**: everything an agent touches. Not a niche tool.
6. **Leverage**: cheap models, expensive guarantees.
7. **Certainty**: three guarantees, each true by construction and shown with the glyph or command that keeps it.
8. **Proof**: this website is a Stoic spec, with its verdict stamped in.
9. **Freedom**: free, open, yours, and how support keeps it independent.
10. **Action**: say what you mean, then hold it.

CTAs repeat at the top and bottom only. In between, the page argues; it doesn't sell.

Installing is one box wherever it appears: a tab per way (macOS & Linux, Windows, Homebrew, Cargo), one command each with a Copy control, opening on the visitor's system, and one quiet line on building from the repository until the first release. The hero keeps only the visitor's command, with a link to the others; the close and the docs show the whole box. Without scripts every command shows, each under its name (`install_per_os`).

## 7. For agents as well as humans

- Most people will meet Stoic through a coding agent, so there is one path for that: [Start with an agent](/docs/start-with-an-agent/), one prompt to paste into any agent (install, `stoic init`, `stoic gate --install all git`, the spec first, a read-back the person confirms, then lock and the loop), with notes for each tool. The hero links to it above the fold, and so does the agents section. `agent_start` checks that every `stoic` command and flag in the prompt is in the binary's own help, so the prompt can't drift from the tool.
- Every docs page and essay has a Markdown twin (`/docs/<slug>.md`, `/why.md`) with `<link rel="alternate" type="text/markdown">`, and a "Copy page as Markdown" control that copies it. Every docs page also has a "Copy for your agent" button with a ready prompt, and links that open the page in Claude or ChatGPT.
- `/llms.txt` follows llmstxt.org, leads with the start page, and tells an agent exactly how to use Stoic; `/llms-full.txt` has every page in one file. `/agent` is a short link to the start page.
- `robots.txt` welcomes every crawler, AI crawlers included: we want models to know Stoic well.
- The HTML is semantic and complete without JavaScript: one `h1` per page, landmarks, stable heading anchors, and `SoftwareSourceCode` structured data.

## 8. Accessibility and i18n

WCAG 2.2 AA throughout, AAA for body text. A skip link is the first focusable element. Focus is always visible. Tabs follow the ARIA pattern with arrow keys. Tables are scrollable regions with labels. The hero's 14-second sequence has a pause control. Every page works with JavaScript off and with motion reduced, and all of this is tested in `spec/site.stoic`.

The site is English-only, but structured for more: every interface string lives in `src/i18n/en.ts` behind a typed dictionary, long-form copy lives in Markdown under `content/`, Astro's i18n routing is configured, and `lang`, `dir`, `hreflang` and `og:locale` are set per page. Another language is a new dictionary file and a content folder, not a refactor.

## 9. Traffic

- **Found:** canonical URLs, an XML sitemap, Open Graph and Twitter cards with a generated 1200×630 image, structured data, Markdown twins and llms.txt for AI search.
- **Fast:** a first visit to the landing page is about 150 KB over the wire: 20 KB of HTML, 13 KB of CSS, 4 KB of JavaScript and 113 KB of fonts, each under a locked budget. Static HTML from a CDN, immutable cached assets, fonts preloaded and sent as Early Hints, pages prefetched on hover via Speculation Rules, and cross-document view transitions, with no client framework.
- **Tried and left out:** `content-visibility: auto` on offscreen sections. It made the footer jump 493px when a reader jumped to the bottom of the page, which `no_layout_shift` caught; the rendering it saves isn't worth that on a page of ten sections.
- **Measured, without surveillance:** analytics is off by default. Set `PUBLIC_CF_BEACON_TOKEN` (Cloudflare Web Analytics) or `PUBLIC_PLAUSIBLE_DOMAIN` (Plausible) at build time; both are cookieless, so no consent banner. CTAs carry `data-track` names (`hero-start`, `copy-install-hero-unix`, `landing-support`, …) that become events in Plausible.
- **Controlled:** `_redirects` holds the short links (`/gh`, `/install`, `/syntax`) and the moved pages (`/sponsor` is now `/support/`), so a URL printed in a talk or a README never has to change. `_headers` sets a strict CSP (with hashes of the exact inline scripts the build produced), HSTS and caching.
