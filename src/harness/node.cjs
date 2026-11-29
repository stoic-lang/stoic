// Stoic results reporter, printed by `stoic harness --lang node`. Regenerate it rather than edit it.
// Save it as a .cjs file where `node --test` won't run it as a test: not under a test/
// folder and not named *.test.*, *-test.*, *_test.*, test-*.* or test.*. Next to the spec
// is a good place: stoic harness --lang node --out stoic-results.cjs
// Then, in a test (the path is from the test file to the reporter):
//   const { observe, passed, failed, skipped, dispute } = require('../stoic-results.cjs');
//   observe('fee500', fee(500));          // pass fee500 = 44
//   observe('checkout', 'total', total);  // pass checkout total = 1800
//   failed('t', err); dispute('t', 'why the test looks wrong');
// Each call appends one line to results.txt (or $STOIC_RESULTS) in one write, so tests in
// parallel processes can share it. Values are written in Stoic's value notation; one it
// can't write faithfully (undefined, NaN, -0, a Date, Map or class instance) throws.
// It never empties the file, so delete it before each run (stoic verify --run does).
'use strict';
const fs = require('fs');

const write = (line) => fs.appendFileSync(process.env.STOIC_RESULTS || 'results.txt', line + '\n');
const bare = (key) => /^[A-Za-z_][A-Za-z0-9_]*$/.test(key);
const step = (key) => (bare(key) ? '.' + key : '[' + text(key) + ']');
const oneLine = (why) => String(why ?? '').split(/\r?\n/).map((l) => l.trim()).filter(Boolean).join(' | ');

function id(value, what = 'a test ID', rule = /^[^\s:=]+$/, needs = "no spaces, ':' or '='") {
  if (typeof value !== 'string' || !rule.test(value)) {
    throw new TypeError(`stoic: ${JSON.stringify(value)} isn't ${what} (${needs})`);
  }
  return value;
}

function text(s) {
  const escape = { '\\': '\\\\', "'": "\\'", '\n': '\\n', '\t': '\\t' };
  let out = "'";
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c >= 0xd800 && c <= 0xdbff && (s.charCodeAt(i + 1) & 0xfc00) === 0xdc00) {
      out += s[i] + s[++i];
    } else if (c >= 0xd800 && c <= 0xdfff) {
      return null;
    } else if (escape[s[i]]) {
      out += escape[s[i]];
    } else if (c < 0x20 || (c >= 0x7f && c <= 0x9f)) {
      out += '\\' + 'u' + c.toString(16).padStart(4, '0');
    } else {
      out += s[i];
    }
  }
  return out + "'";
}

// A finite number's shortest decimal, without the exponent JS may print.
function decimal(n) {
  const m = /^(-?)(\d+)(?:\.(\d+))?e([+-]\d+)$/.exec(String(n));
  if (!m) return String(n);
  const digits = m[2] + (m[3] || '');
  const point = m[2].length + Number(m[4]);
  const body = point <= 0 ? '0.' + '0'.repeat(-point) + digits
    : point >= digits.length ? digits + '0'.repeat(point - digits.length)
    : digits.slice(0, point) + '.' + digits.slice(point);
  return m[1] + body;
}

function encode(v, at = '', seen = []) {
  const no = (what, hint) => {
    throw new TypeError(`stoic: can't write ${what}${at ? ' at ' + at : ''} as a Stoic value` + (hint ? `; ${hint}` : ''));
  };
  if (v === null) return 'null';
  switch (typeof v) {
    case 'boolean': return String(v);
    case 'bigint': return String(v);
    case 'number':
      if (!Number.isFinite(v)) no(String(v));
      if (Object.is(v, -0)) no('-0', 'report 0 if that is what it means');
      return decimal(v);
    case 'string': return text(v) ?? no('a string with a lone surrogate');
    case 'undefined': return no('undefined', 'report null if that is what it means');
    case 'function': return no(`a function (${v.name || 'anonymous'})`);
    case 'symbol': return no(String(v));
  }
  if (seen.includes(v)) no('a cycle');
  seen = [...seen, v];
  if (Array.isArray(v)) {
    const items = [];
    for (let i = 0; i < v.length; i++) {
      if (!(i in v)) no(`an array hole at [${i}]`);
      items.push(encode(v[i], `${at}[${i}]`, seen));
    }
    return '[' + items.join(', ') + ']';
  }
  const proto = Object.getPrototypeOf(v);
  if (v instanceof Date) no(`a Date (${isNaN(v) ? 'invalid' : v.toISOString()})`, 'report date.toISOString()');
  if (v instanceof Map) no('a Map', 'report Object.fromEntries(map)');
  if (v instanceof Set) no('a Set', 'report [...set]');
  if (proto !== Object.prototype && proto !== null) {
    no(`an instance of ${(proto && proto.constructor && proto.constructor.name) || 'a class'}`, 'report a plain object');
  }
  if (Object.getOwnPropertySymbols(v).length) no('an object with symbol keys');
  const keys = Object.keys(v);
  if (!keys.length) return '{}';
  const pairs = keys.map((k) => (bare(k) ? k : text(k) ?? no('a key with a lone surrogate')) + ': ' + encode(v[k], at + step(k), seen));
  return '{ ' + pairs.join(', ') + ' }';
}

function observe(testId, ...rest) {
  if (rest.length !== 1 && rest.length !== 2) throw new TypeError('stoic: use observe(id, value) or observe(id, label, value)');
  let name = id(testId);
  if (rest.length === 2) name += ' ' + id(rest[0], 'a label', /^[\p{L}\p{N}_]+$/u, 'letters, digits and _');
  write(`pass ${name} = ${encode(rest[rest.length - 1])}`);
}

const passed = (testId) => write(`pass ${id(testId)}`);
const report = (word) => (testId, why) => {
  const line = `${word} ${id(testId)}`;
  const message = oneLine(why instanceof Error ? why.message : why);
  write(message ? `${line}: ${message}` : line);
};
const failed = report('fail');
const skipped = report('skip');
function dispute(testId, why) {
  if (!oneLine(why)) throw new TypeError(`stoic: dispute ${id(testId)} needs a reason: why the test looks wrong`);
  report('dispute')(testId, why);
}

module.exports = { observe, passed, failed, skipped, dispute, stoicValue: (v) => encode(v) };
