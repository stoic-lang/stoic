// The site's only shared script. Everything it does is an enhancement: the
// HTML already holds every word, and with motion reduced nothing moves.
const root = document.documentElement;
const reduce = matchMedia('(prefers-reduced-motion: reduce)');
// Tell the failsafe in <head> that reveals will be handled; without this, content is shown as-is.
root.setAttribute('data-ready', '');

// --- reveals: sections settle in once, as they arrive -----------------------
const io = new IntersectionObserver(
  (entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      const el = e.target as HTMLElement;
      el.classList.add('is-in');
      io.unobserve(el);
      if (el.matches('.rosetta[data-anim]')) {
        const tokens = el.querySelectorAll('.ro-code [class^="t-"]').length;
        const wait = reduce.matches ? 0 : Math.min(tokens, 80) * 14 + 360;
        setTimeout(() => el.classList.add('is-read'), wait);
      }
    }
  },
  { rootMargin: '0px 0px -4% 0px', threshold: 0 },
);
// What is on the first screen at load is simply there: it was painted whole and
// never waits. Only what is further down is marked as waiting, hidden while it is
// out of sight, and revealed as it arrives.
const waiting = [...document.querySelectorAll<HTMLElement>('[data-reveal], [data-split], .rosetta[data-anim]')].filter(
  (el) => el.getBoundingClientRect().top > innerHeight,
);
for (const el of waiting) {
  if (reduce.matches) continue;
  el.classList.add('wait');
  io.observe(el);
}
// At the very end of a page there is no more scrolling to bring the last things in:
// reveal whatever is still waiting once the reader gets there.
const atEnd = () => {
  if (innerHeight + scrollY < document.documentElement.scrollHeight - 2) return;
  for (const el of waiting) {
    if (el.classList.contains('is-in')) continue;
    el.classList.add('is-in');
    io.unobserve(el);
    if (el.matches('.rosetta[data-anim]')) el.classList.add('is-read');
  }
  removeEventListener('scroll', atEnd);
};
addEventListener('scroll', atEnd, { passive: true });

// --- light that follows the pointer ------------------------------------------
// Only the card under the pointer moves its light, once a frame: one layout read,
// then one write, never a read and a write per card per event.
document.querySelectorAll<HTMLElement>('[data-spot-area]').forEach((area) => {
  let queued = false;
  let last: PointerEvent | null = null;
  area.addEventListener(
    'pointermove',
    (e) => {
      last = e;
      if (queued) return;
      queued = true;
      requestAnimationFrame(() => {
        queued = false;
        const spot = (last?.target as HTMLElement | null)?.closest<HTMLElement>('[data-spot]');
        if (!spot || !last) return;
        const r = spot.getBoundingClientRect();
        spot.style.setProperty('--mx', `${last.clientX - r.left}px`);
        spot.style.setProperty('--my', `${last.clientY - r.top}px`);
      });
    },
    { passive: true },
  );
});

// --- magnetic buttons: they lean a little toward the pointer ----------------------
if (!reduce.matches && matchMedia('(pointer: fine)').matches) {
  document.querySelectorAll<HTMLElement>('[data-magnetic]').forEach((el) => {
    el.style.transition = 'transform 480ms cubic-bezier(0.16, 1, 0.3, 1)';
    let rect: DOMRect | null = null;
    let queued = false;
    el.addEventListener('pointerenter', () => (rect = el.getBoundingClientRect()));
    el.addEventListener(
      'pointermove',
      (e) => {
        if (queued || !rect) return;
        queued = true;
        requestAnimationFrame(() => {
          queued = false;
          if (!rect) return;
          const x = (e.clientX - (rect.left + rect.width / 2)) / (rect.width / 2);
          const y = (e.clientY - (rect.top + rect.height / 2)) / (rect.height / 2);
          el.style.transform = `translate(${(x * 6).toFixed(2)}px, ${(y * 5).toFixed(2)}px)`;
        });
      },
      { passive: true },
    );
    el.addEventListener('pointerleave', () => {
      rect = null;
      el.style.transform = '';
    });
  });
}

// --- rosetta: point at a token, see the sentence it became ------------------
document.querySelectorAll<HTMLElement>('.rosetta').forEach((fig) => {
  const sentences = [...fig.querySelectorAll<HTMLElement>('.sentence')];
  if (!sentences.length) return;
  let lit: string | null = null;
  const light = (name: string | null) => {
    if (name === lit) return;
    lit = name;
    fig.classList.toggle('has-focus', !!name);
    for (const s of sentences) s.classList.toggle('is-lit', !!name && (s.dataset.refs ?? '').split(' ').includes(name));
  };
  // The highlight stays on while the pointer is over the code, moving from name
  // to name; the gaps between tokens don't switch it off. Leaving the code does.
  const code = fig.querySelector<HTMLElement>('.ro-code');
  code?.addEventListener('pointerover', (e) => {
    const tok = (e.target as HTMLElement).closest<HTMLElement>('[data-ref]');
    if (tok) light(tok.dataset.ref ?? null);
  });
  code?.addEventListener('pointerleave', () => light(null));
});

// --- copy buttons -------------------------------------------------------------
document.querySelectorAll<HTMLButtonElement>('[data-copy]').forEach((btn) => {
  btn.addEventListener('click', async () => {
    const source = btn.dataset.copy?.startsWith('#') ? document.querySelector(btn.dataset.copy)?.textContent : btn.dataset.copy;
    try {
      const url = btn.dataset.copyUrl;
      if (url && typeof ClipboardItem !== 'undefined') {
        // The page's Markdown twin, fetched inside the click so Safari still counts it as the reader's copy.
        const blob = fetch(url).then(async (r) => new Blob([(await r.text()).trim()], { type: 'text/plain' }));
        await navigator.clipboard.write([new ClipboardItem({ 'text/plain': blob })]);
      } else {
        const text = url ? await (await fetch(url)).text() : source;
        if (!text) return;
        await navigator.clipboard.writeText(text.trim());
      }
      // Both labels live in the button; this only picks which one shows.
      btn.dataset.done = '';
      setTimeout(() => delete btn.dataset.done, 1600);
      track(btn.dataset.track ?? 'copy');
    } catch {
      /* clipboard refused: the text is still on the page to select */
    }
  });
});

// --- theme: system, light, dark ------------------------------------------------
// The visible label follows data-theme in CSS. A switch is one change: every
// colour transition is held off while it happens, and where the browser can,
// the old and new pages crossfade once, as a whole.
const themes = ['system', 'light', 'dark'] as const;
const current = () => (root.dataset.theme as 'light' | 'dark' | undefined) ?? 'system';
const apply = (next: (typeof themes)[number]) => {
  root.classList.add('theme-switching');
  if (next === 'system') delete root.dataset.theme;
  else root.dataset.theme = next;
  void root.offsetWidth; // commit the new colours with transitions off
  requestAnimationFrame(() => requestAnimationFrame(() => root.classList.remove('theme-switching')));
};
document.querySelector('[data-theme-toggle]')?.addEventListener('click', () => {
  const next = themes[(themes.indexOf(current()) + 1) % themes.length];
  const doc = document as Document & { startViewTransition?: (cb: () => void) => unknown };
  if (doc.startViewTransition && !reduce.matches) doc.startViewTransition(() => apply(next));
  else apply(next);
  try {
    if (next === 'system') localStorage.removeItem('stoic-theme');
    else localStorage.setItem('stoic-theme', next);
  } catch {
    /* storage blocked: the choice lasts for this page */
  }
});

// --- tabs: progressive, the panels are all in the HTML ---------------------------
document.querySelectorAll<HTMLElement>('[data-tabs]').forEach((box) => {
  const tabs = [...box.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
  const panels = [...box.querySelectorAll<HTMLElement>('[role="tabpanel"]')];
  const select = (i: number, focus = false) => {
    tabs.forEach((t, j) => {
      t.setAttribute('aria-selected', String(i === j));
      t.tabIndex = i === j ? 0 : -1;
    });
    // Every panel keeps its place in one grid cell, so the box is as tall as the
    // tallest panel and the page below never moves when the tab changes.
    panels.forEach((p, j) => {
      p.toggleAttribute('data-off', i !== j);
      p.inert = i !== j;
      if (i === j) p.querySelectorAll('.rosetta[data-anim]').forEach((r) => r.classList.add('is-in', 'is-read'));
    });
    if (focus) tabs[i].focus();
  };
  box.classList.add('is-tabbed');
  // A tab may name the systems it is for (data-for, the install box's); it opens for a visitor on one.
  const os = root.dataset.os;
  const mine = os ? tabs.findIndex((t) => (t.dataset.for ?? '').split(' ').includes(os)) : -1;
  tabs.forEach((t, i) => {
    t.addEventListener('click', () => select(i));
    t.addEventListener('keydown', (e) => {
      const k = e.key;
      if (k === 'ArrowRight' || k === 'ArrowLeft' || k === 'Home' || k === 'End') {
        e.preventDefault();
        const n = k === 'Home' ? 0 : k === 'End' ? tabs.length - 1 : (i + (k === 'ArrowRight' ? 1 : -1) + tabs.length) % tabs.length;
        select(n, true);
      }
    });
  });
  select(Math.max(0, mine));
});

// --- analytics: only when a provider was configured at build time ----------------
function track(name: string) {
  const w = window as unknown as { plausible?: (n: string) => void };
  w.plausible?.(name);
}
document.querySelectorAll<HTMLElement>('[data-track]').forEach((el) => {
  if (el.matches('[data-copy]')) return;
  el.addEventListener('click', () => track(el.dataset.track!));
});
