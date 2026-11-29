// language-configuration.json: valid, and its patterns do what they say.
const test = require("node:test");
const assert = require("node:assert/strict");
const config = require("../language-configuration.json");

// VS Code compiles these as JavaScript regexes with the `u` flag.
const re = (source) => new RegExp(source, "u");

test("words include unicode letters and dashed reference parts", () => {
  const word = re(`^(?:${config.wordPattern})$`);
  for (const w of ["button", "über_größe", "my-ui", "2024-set", "swipe_left"]) assert.match(w, word);
  for (const w of ["@click", "#id", "a.b", "->x"]) assert.doesNotMatch(w, word);
});

test("indentation follows open and close tags", () => {
  const inc = re(config.indentationRules.increaseIndentPattern);
  const dec = re(config.indentationRules.decreaseIndentPattern);
  assert.match('<table=orders #id(sort)>', inc);
  assert.match("  <list=todos #more([remove])>  <!-- items -->", inc);
  assert.match('<table:orders=postgres #total(>=0) #status("a | b")>', inc);
  assert.doesNotMatch("<button @click />", inc);
  assert.doesNotMatch("<text>hi</text>", inc);
  assert.doesNotMatch("</table>", inc);
  assert.doesNotMatch("<!-- comment -->", inc);
  assert.match("  </table>", dec);
});

test("comments toggle with <!-- -->", () => {
  assert.deepEqual(config.comments.blockComment, ["<!--", "-->"]);
});
