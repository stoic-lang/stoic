// Layout can only be observed in a browser: serve dist/ and drive headless
// Chrome over the DevTools protocol. No dependencies (Node's own http and
// WebSocket). If Chrome isn't there, the caller's test fails; it never skips.
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { existsSync, mkdtempSync, readFileSync, statSync } from 'node:fs';
import { rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';

const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.woff2': 'font/woff2', '.svg': 'image/svg+xml', '.png': 'image/png', '.txt': 'text/plain', '.xml': 'application/xml', '.md': 'text/markdown' };

function chromePath() {
  const candidates = [
    process.env.CHROME_BIN,
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/usr/bin/google-chrome',
    '/usr/bin/google-chrome-stable',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
  ];
  const found = candidates.find((c) => c && existsSync(c));
  if (!found) throw new Error('no Chrome found for layout tests; set CHROME_BIN');
  return found;
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Serve dist/ on a free local port; for tools that drive their own browser. */
export async function serve(dist) {
  const server = createServer((req, res) => {
    let p = path.join(dist, decodeURIComponent(new URL(req.url, 'http://x').pathname));
    if (existsSync(p) && statSync(p).isDirectory()) p = path.join(p, 'index.html');
    if (!existsSync(p)) return res.writeHead(404).end();
    res.writeHead(200, { 'Content-Type': TYPES[path.extname(p)] ?? 'application/octet-stream' }).end(readFileSync(p));
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  return { origin: `http://127.0.0.1:${server.address().port}`, close: () => new Promise((r) => server.close(r)) };
}

/** Run fn(page) against dist/ in headless Chrome; page.measure(url, width, height, expr) returns expr's value. */
export async function withBrowser(dist, fn) {
  const server = createServer((req, res) => {
    let p = path.join(dist, decodeURIComponent(new URL(req.url, 'http://x').pathname));
    if (existsSync(p) && statSync(p).isDirectory()) p = path.join(p, 'index.html');
    if (!existsSync(p)) return res.writeHead(404).end();
    res.writeHead(200, { 'Content-Type': TYPES[path.extname(p)] ?? 'application/octet-stream' }).end(readFileSync(p));
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const origin = `http://127.0.0.1:${server.address().port}`;
  const profile = mkdtempSync(path.join(tmpdir(), 'stoic-site-chrome-'));
  const chrome = spawn(chromePath(), ['--headless=new', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=0', `--user-data-dir=${profile}`, 'about:blank'], { stdio: ['ignore', 'ignore', 'pipe'], detached: process.platform !== 'win32' });
  try {
    // Chrome prints the DevTools endpoint on stderr.
    const wsUrl = await new Promise((resolve, reject) => {
      let buf = '';
      const t = setTimeout(() => reject(new Error('Chrome did not start')), 15000);
      chrome.stderr.on('data', (d) => {
        buf += d;
        const m = /DevTools listening on (ws:\/\/\S+)/.exec(buf);
        if (m) {
          clearTimeout(t);
          resolve(m[1]);
        }
      });
    });
    const port = new URL(wsUrl).port;
    let target;
    for (let i = 0; i < 50 && !target; i++) {
      try {
        target = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((t) => t.type === 'page');
      } catch {}
      if (!target) await sleep(100);
    }
    const ws = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((r, j) => ((ws.onopen = r), (ws.onerror = j)));
    let id = 0;
    const pending = new Map();
    ws.onmessage = (m) => {
      const d = JSON.parse(m.data);
      if (d.id && pending.has(d.id)) {
        pending.get(d.id)(d);
        pending.delete(d.id);
      }
    };
    const send = (method, params = {}) =>
      new Promise((r) => {
        const i = ++id;
        pending.set(i, r);
        ws.send(JSON.stringify({ id: i, method, params }));
      });
    await send('Page.enable');
    // Copy buttons write to the clipboard; let them, so their labels really change.
    await send('Browser.grantPermissions', { origin, permissions: ['clipboardReadWrite', 'clipboardSanitizedWrite'] }).catch(() => {});
    await send('Emulation.setFocusEmulationEnabled', { enabled: true });
    const evaluate = async (expression) => {
      const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
      if (r.result?.exceptionDetails) throw new Error(r.result.exceptionDetails.exception?.description ?? r.result.exceptionDetails.text);
      return r.result.result.value;
    };
    const mouse = (type, x, y) => send('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' ? 'none' : 'left', clickCount: type === 'mouseMoved' ? 0 : 1 });
    const page = {
      /** ua: { userAgent, platform } to visit as someone on that system; scripts: false to visit with scripts off. */
      async goto(url, width = 1440, height = 900, { reduce = false, dpr = 1, ua, scripts = true } = {}) {
        await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: dpr, mobile: width < 600 });
        if (ua) {
          const metadata = { brands: [{ brand: 'Chromium', version: '130' }], fullVersion: '130.0.0.0', platform: ua.platform, platformVersion: '10.0.0', architecture: 'x86', model: '', mobile: false };
          await send('Emulation.setUserAgentOverride', { userAgent: ua.userAgent, platform: ua.navigatorPlatform ?? '', userAgentMetadata: metadata });
        }
        await send('Emulation.setScriptExecutionDisabled', { value: !scripts });
        // A fixed system theme (dark), so every theme switch really changes colours, on any machine.
        await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'dark' }, { name: 'prefers-reduced-motion', value: reduce ? 'reduce' : 'no-preference' }] });
        await send('Page.navigate', { url: origin + url });
        await sleep(600);
        await evaluate('document.fonts.ready.then(() => true)');
      },
      eval: evaluate,
      sleep,
      /** Move the pointer to (x, y) in small steps, as a hand would. */
      async move(x, y, steps = 6) {
        const from = page.at ?? { x: 0, y: 0 };
        for (let i = 1; i <= steps; i++) await mouse('mouseMoved', from.x + ((x - from.x) * i) / steps, from.y + ((y - from.y) * i) / steps);
        page.at = { x, y };
      },
      async click(x, y) {
        await page.move(x, y);
        await mouse('mousePressed', x, y);
        await mouse('mouseReleased', x, y);
      },
      /** The centre of the first element matching selector, scrolled into view. */
      async centre(selector) {
        return evaluate(`(() => { const e = document.querySelector(${JSON.stringify(selector)}); if (!e) throw new Error('no ${selector.replace(/'/g, '')}'); e.scrollIntoView({ block: 'center', behavior: 'instant' }); const r = e.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`);
      },
      /** A region of the page (document coordinates) as base64 PNG, for comparing moments. */
      async capture(clip) {
        const r = await send('Page.captureScreenshot', { format: 'png', clip: { ...clip, scale: 1 } });
        if (!r.result?.data) throw new Error('no screenshot: ' + JSON.stringify(r.error ?? r).slice(0, 200));
        return r.result.data;
      },
      /** A PNG of the viewport, for looking at a moment by eye. */
      async shot(file, clip) {
        const r = await send('Page.captureScreenshot', { format: 'png', ...(clip ? { clip: { ...clip, scale: 1 } } : {}) });
        (await import('node:fs')).writeFileSync(file, Buffer.from(r.result.data, 'base64'));
      },
      /** Every request a navigation makes, with its type and size on the wire, once the page settles. */
      async network(url, width = 1440, height = 900, settle = 2500) {
        const seen = new Map();
        const on = (m) => {
          const d = JSON.parse(m.data);
          if (d.method === 'Network.responseReceived') seen.set(d.params.requestId, { url: d.params.response.url, type: d.params.type, bytes: 0 });
          if (d.method === 'Network.loadingFinished' && seen.has(d.params.requestId)) seen.get(d.params.requestId).bytes = d.params.encodedDataLength;
        };
        ws.addEventListener('message', on);
        await send('Network.enable');
        await send('Network.setCacheDisabled', { cacheDisabled: true });
        await page.goto(url, width, height);
        await sleep(settle);
        ws.removeEventListener('message', on);
        await send('Network.disable');
        return [...seen.values()];
      },
      async measure(url, width, height, expression) {
        await page.goto(url, width, height);
        return evaluate(expression);
      },
    };
    const out = await fn(page);
    ws.close();
    return out;
  } finally {
    await stop(chrome);
    server.close();
    await removeProfile(profile);
  }
}

/** Stop Chrome and its helpers, and wait until Chrome has exited. */
async function stop(chrome) {
  if (!chrome.pid || chrome.exitCode !== null || chrome.signalCode !== null) return;
  const exited = new Promise((r) => chrome.once('exit', r));
  const signal = (s) => {
    try {
      // The whole group (Chrome was started as its leader), so its helpers stop writing to the profile too.
      process.platform === 'win32' ? chrome.kill(s) : process.kill(-chrome.pid, s);
    } catch {}
  };
  signal('SIGTERM');
  const timer = setTimeout(() => signal('SIGKILL'), 5000);
  await exited;
  clearTimeout(timer);
  if (process.platform !== 'win32') signal('SIGKILL'); // any helper still in the group
}

/** Remove Chrome's profile. Its helpers can still be writing as Chrome exits, so retry; and a
 * folder left in the temp dir is never a test's failure, so give up quietly after a few seconds. */
async function removeProfile(profile) {
  for (let i = 0; i < 20; i++) {
    try {
      await rm(profile, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
      return;
    } catch {
      await sleep(200);
    }
  }
  console.error(`note: left Chrome's profile ${profile} behind`);
}
