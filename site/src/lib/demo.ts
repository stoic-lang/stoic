// The hero's session, run for real at build time: write a spec, compile it,
// lock it, then verify two result files, before and after another agent's change.
// Whatever the hero shows is what this version of stoic printed.
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { stoicBin } from './stoic';

export const heroSpec = `<method:fee @call="fee(amount): 8.75%, half to even"
  #amount(>=1, +=500, -=0,
    +=>="{ ok: true }", -=>="{ ok: false }") />
<test:fee500=fee @call="500" =>fee="44" />
<test:fee600=fee @call="600" =>fee="52" />`;

export const otherAgentDiff = {
  title: 'agent-b · “simplify rounding”',
  removed: 'return halfEven(amount * 0.0875);',
  added: 'return Math.round(amount * 0.0875);',
};

const goodResults = `pass fee_amount_accepts_500 = { ok: true }
pass fee_amount_rejects_0 = { ok: false }
pass fee500 fee = 44
pass fee600 fee = 52
`;
// Math.round(52.5) is 53; half-to-even gives 52. 43.75 rounds to 44 either way.
const afterOtherAgent = goodResults.replace('fee600 fee = 52', 'fee600 fee = 53');

export interface Session {
  prose: string;
  lock: string;
  verifyGood: string;
  verifyBad: string;
  testsPassing: number;
}

let memo: Session | undefined;

export function heroSession(): Session {
  if (memo) return memo;
  const dir = mkdtempSync(path.join(tmpdir(), 'stoic-hero-'));
  const run = (args: string[]) => {
    const r = spawnSync(stoicBin(), args, { cwd: dir, encoding: 'utf8' });
    if (r.error) throw new Error(`stoic: couldn't run the compiler (${r.error.message})`);
    return (r.stdout + r.stderr).trim();
  };
  try {
    writeFileSync(path.join(dir, 'fees.stoic'), heroSpec + '\n');
    const prose = run(['fees.stoic']);
    const lock = run(['lock', 'fees.stoic']).split('\n')[0];
    writeFileSync(path.join(dir, 'good.txt'), goodResults);
    writeFileSync(path.join(dir, 'results.txt'), afterOtherAgent);
    const verifyGood = run(['verify', 'good.txt', '--strict']);
    const verifyBad = run(['verify', 'results.txt', '--strict']);
    if (!/^verified:/m.test(verifyGood) || !/WRONG/.test(verifyBad)) {
      throw new Error(`The hero session no longer tells its story:\n${verifyGood}\n---\n${verifyBad}`);
    }
    memo = { prose, lock, verifyGood, verifyBad, testsPassing: goodResults.trim().split('\n').length };
    return memo;
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
