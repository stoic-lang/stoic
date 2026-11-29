// After a passing `stoic verify`: write its verdict into the built pages, so
// the site says, in its own footer, that it kept its promises this build.
import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import path from 'node:path';

const stoic = process.env.STOIC_BIN ?? (existsSync('../target/release/stoic') ? '../target/release/stoic' : 'stoic');
let out;
try {
  out = execFileSync(stoic, ['verify', 'results.txt', '--strict'], { encoding: 'utf8' });
} catch (e) {
  console.error('stamp: verify did not pass; nothing stamped');
  process.exit(1);
}
const verdict = out.trim().split('\n').pop();
const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;');
const walk = (dir) => readdirSync(dir).flatMap((f) => (statSync(path.join(dir, f)).isDirectory() ? walk(path.join(dir, f)) : [path.join(dir, f)]));
let n = 0;
for (const f of walk('dist').filter((f) => f.endsWith('.html'))) {
  const html = readFileSync(f, 'utf8');
  const next = html
    .replace(/(<p class="verdict"[^>]*data-verdict[^>]*>stoic verify --strict: )<span[^>]*>[^<]*<\/span>/, `$1<span class="ok">${esc(verdict)}</span>`)
    .replace(/(<code class="verdict-line"[^>]*data-verdict-line[^>]*>)[^<]*(<\/code>)/, `$1<span class="v-verified">${esc(verdict)}</span>$2`);
  if (next !== html) {
    writeFileSync(f, next);
    n++;
  }
}
console.log(`stamp: "${verdict}" on ${n} page(s)`);
