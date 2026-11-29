// Loads syntaxes/stoic.tmLanguage.json the way VS Code does (vscode-textmate +
// the Oniguruma WASM build) and tokenizes text into { text, scopes } tokens.
const fs = require("node:fs");
const path = require("node:path");
const oniguruma = require("vscode-oniguruma");
const vsctm = require("vscode-textmate");

const GRAMMAR = path.join(__dirname, "..", "syntaxes", "stoic.tmLanguage.json");
const WASM = require.resolve("vscode-oniguruma/release/onig.wasm");

let grammarPromise;

function loadGrammar() {
  grammarPromise ??= (async () => {
    const wasm = fs.readFileSync(WASM);
    await oniguruma.loadWASM(wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength));
    const registry = new vsctm.Registry({
      onigLib: Promise.resolve({
        createOnigScanner: (sources) => new oniguruma.OnigScanner(sources),
        createOnigString: (s) => new oniguruma.OnigString(s),
      }),
      loadGrammar: async (scopeName) =>
        scopeName === "source.stoic"
          ? vsctm.parseRawGrammar(fs.readFileSync(GRAMMAR, "utf8"), GRAMMAR)
          : null,
    });
    return registry.loadGrammar("source.stoic");
  })();
  return grammarPromise;
}

/** Tokenize `text`; returns one array of { text, scopes } per line. */
async function tokenize(text) {
  const grammar = await loadGrammar();
  let state = vsctm.INITIAL;
  return text.split(/\r?\n/).map((line) => {
    const { tokens, ruleStack } = grammar.tokenizeLine(line, state);
    state = ruleStack;
    return tokens.map((t) => ({ text: line.slice(t.startIndex, t.endIndex), scopes: t.scopes }));
  });
}

/** Tokens of `text` flattened across lines. */
async function tokens(text) {
  return (await tokenize(text)).flat();
}

/**
 * Scopes shared by every token covering the `nth` (0-based) occurrence of
 * `needle` in `text`.
 */
async function scopesOf(text, needle, nth = 0) {
  if (text.includes("\n")) throw new Error("scopesOf works on a single line");
  const all = await tokens(text);
  let at = -1;
  for (let i = 0; i <= nth; i++) {
    at = text.indexOf(needle, at + 1);
    if (at < 0) throw new Error(`${JSON.stringify(needle)} not found in ${JSON.stringify(text)}`);
  }
  const end = at + needle.length;
  let pos = 0;
  const covering = [];
  for (const t of all) {
    const next = pos + t.text.length;
    if (next > at && pos < end) covering.push(t.scopes);
    pos = next;
  }
  return covering.reduce((a, b) => a.filter((s) => b.includes(s)));
}

module.exports = { loadGrammar, tokenize, tokens, scopesOf };
