// Every real example in tests/fixtures must tokenize without throwing and
// without `invalid` scopes.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { tokenize } = require("./tokenize");

const FIXTURES = path.join(__dirname, "..", "..", "..", "tests", "fixtures");

function stoicFiles(dir) {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) return stoicFiles(p);
    return e.name.endsWith(".stoic") ? [p] : [];
  });
}

const files = stoicFiles(FIXTURES);

test("fixtures exist", () => {
  assert.ok(files.length >= 10, `only ${files.length} fixtures in ${FIXTURES}`);
});

for (const file of files) {
  test(`tokenizes ${path.relative(FIXTURES, file)}`, async () => {
    const lines = await tokenize(fs.readFileSync(file, "utf8"));
    lines.forEach((tokens, i) => {
      for (const t of tokens) {
        const bad = t.scopes.filter((s) => s.startsWith("invalid"));
        assert.deepEqual(bad, [], `line ${i + 1}: ${JSON.stringify(t.text)} is ${bad.join(" ")}`);
        // Everything but whitespace is recognized as something.
        const leaf = t.scopes.filter((s) => s !== "source.stoic" && !s.startsWith("meta."));
        if (t.text.trim()) {
          assert.ok(leaf.length > 0, `line ${i + 1}: ${JSON.stringify(t.text)} is unscoped (${t.scopes.join(" ")})`);
        }
      }
    });
  });
}
