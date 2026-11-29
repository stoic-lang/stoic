// Targeted checks: each construct of the language gets the scope it should.
const test = require("node:test");
const assert = require("node:assert/strict");
const { scopesOf, tokenize } = require("./tokenize");

/** Assert that `needle` (nth occurrence) in `line` carries `scope`. */
async function has(line, needle, scope, nth = 0) {
  const scopes = await scopesOf(line, needle, nth);
  assert.ok(
    scopes.includes(scope),
    `${JSON.stringify(needle)} in ${JSON.stringify(line)}: expected ${scope}, got ${scopes.join(" ")}`
  );
}

/** Assert that `needle` in `line` carries no scope starting with `prefix`. */
async function lacks(line, needle, prefix, nth = 0) {
  const scopes = await scopesOf(line, needle, nth);
  const hit = scopes.filter((s) => s.startsWith(prefix));
  assert.deepEqual(hit, [], `${JSON.stringify(needle)} in ${JSON.stringify(line)}: unexpected ${hit.join(" ")}`);
}

test("comments", async () => {
  await has("<!-- a <button> in a comment -->", "<button>", "comment.block.stoic");
  const lines = await tokenize("<!-- one\n<button/>\n-->\n<text/>");
  assert.ok(lines[1].every((t) => t.scopes.includes("comment.block.stoic")), "comments span lines");
  assert.ok(lines[3].some((t) => t.scopes.includes("entity.name.tag.stoic")), "code resumes after -->");
});

test("kept comments", async () => {
  await has("<!--! left open: trimming -->", "left open", "comment.block.documentation.stoic");
  await has("<!--! left open: trimming -->", "<!--!", "punctuation.definition.comment.begin.stoic");
  await lacks("<!-- private -->", "private", "comment.block.documentation");
  await lacks("<!-- ! spaced -->", "spaced", "comment.block.documentation");
  await has("<form <!--! in a tag --> #email />", "in a tag", "comment.block.documentation.stoic");
  await has("<form <!--! in a tag --> #email />", "email", "variable.other.field.stoic");
  const lines = await tokenize("<!--!\n  each test uses a fresh form\n-->\n<text/>");
  assert.ok(lines[1].every((t) => t.scopes.includes("comment.block.documentation.stoic")), "kept comments span lines");
  assert.ok(lines[3].some((t) => t.scopes.includes("entity.name.tag.stoic")), "code resumes after -->");
});

test("tags", async () => {
  await has("<button />", "button", "entity.name.tag.stoic");
  await has("<button />", "<", "punctuation.definition.tag.begin.stoic");
  await has("<button />", "/>", "punctuation.definition.tag.end.self-closing.stoic");
  await has("<table>", ">", "punctuation.definition.tag.end.stoic");
  await has("</table>", "table", "entity.name.tag.stoic");
  await has("</table>", "</", "punctuation.definition.tag.begin.stoic");
  await has("<gallery>", "gallery", "meta.tag.stoic");
  await has("<über_größe />", "über_größe", "entity.name.tag.stoic");
});

test("tags span lines", async () => {
  const lines = await tokenize('<form=account\n  #email("email")\n/>\n<text/>');
  assert.ok(lines[1].every((t) => t.scopes.includes("meta.tag.stoic")), "attributes on the next line");
  assert.ok(lines[2][0].scopes.includes("punctuation.definition.tag.end.self-closing.stoic"));
  const text = lines[3].find((t) => t.text === "text");
  assert.ok(text.scopes.includes("entity.name.tag.stoic"));
});

test("repetition", async () => {
  await has("<row* @~hover />", "*", "keyword.operator.repeat.stoic");
  await has('<row*"zebra stripes" />', "*", "keyword.operator.repeat.stoic");
});

test("element names", async () => {
  await has("<button:primary @~+click />", ":", "punctuation.separator.name.stoic");
  await has("<button:primary @~+click />", "primary", "entity.name.type.stoic");
  await has("<test:ada_signs_up=signup />", "ada_signs_up", "entity.name.type.stoic");
});

test("element reuse", async () => {
  await has("<button->like />", "->", "keyword.operator.reuse.stoic");
  await has("<button->like />", "like", "entity.name.type.reference.stoic");
  const line = '<button:share->my-ui."buttons v2".like />';
  await has(line, "my-ui", "entity.name.type.reference.stoic");
  await has(line, '"buttons v2"', "string.quoted.double.reference.stoic");
  await has(line, ".", "punctuation.accessor.stoic");
  await has(line, "like", "entity.name.type.reference.stoic");
  await has(line, "share", "entity.name.type.stoic");
  await has("<button->ui.buttons.like />", "buttons", "entity.name.type.reference.stoic");
  await has("<button->my-ui.2024-set.like />", "2024-set", "entity.name.type.reference.stoic");
});

test("bindings", async () => {
  await has("<text=x />", "=", "keyword.operator.assignment.binding.stoic");
  await has("<text=x />", "x", "variable.other.binding.stoic", 1);
  await has('<table="employees">', '"employees"', "string.quoted.binding.stoic");
  await has("<test:t=forms.signup />", "forms.signup", "variable.other.binding.stoic");
  await has("<test:t=forms.signup />", ".", "punctuation.accessor.stoic");
  await lacks("<text=x />", "x", "entity.name.tag", 1);
});

test("events", async () => {
  await has("<button @click />", "@", "keyword.operator.event.stoic");
  await has("<button @click />", "click", "entity.other.attribute-name.event.stoic");
  await has("<button @swipe_left />", "swipe_left", "entity.other.attribute-name.event.stoic");
  await has("<button @* />", "*", "entity.other.attribute-name.event.stoic");
  await lacks("<button @* />", "*", "keyword.operator.repeat");
});

test("event modifiers", async () => {
  await has("<step @&run />", "&", "storage.modifier.background.stoic");
  await has("<row @~hover />", "~", "storage.modifier.animation.stoic");
  await has("<button @~+click />", "~+", "storage.modifier.animation.quick.stoic");
  await has("<button @~-click />", "~-", "storage.modifier.animation.slow.stoic");
  await has("<button @&~click />", "&", "storage.modifier.background.stoic");
  await has("<button @&~click />", "~", "storage.modifier.animation.stoic");
  await has("<button @~+click />", "click", "entity.other.attribute-name.event.stoic");
});

test("event removal", async () => {
  await has("<button->primary @-hover />", "-", "keyword.operator.removal.stoic", 1);
  await has("<button->primary @-hover />", "hover", "entity.other.attribute-name.event.stoic");
  await lacks("<button->primary @-hover />", "-", "storage.modifier", 1);
});

test("handlers", async () => {
  await has("<button @click=increment />", "=", "keyword.operator.assignment.handler.stoic");
  await has("<button @click=increment />", "increment", "entity.name.function.handler.stoic");
  await has('<button @click="increment x" />', '"increment x"', "string.quoted.double.handler.stoic");
  await has('<button @*="play sound" />', '"play sound"', "string.quoted.double.handler.stoic");
  await lacks('<button @click="increment x" />', '"increment x"', "variable.other.binding");
  await has('<button @click="say \\"hi\\"" />', '\\"', "constant.character.escape.stoic");
});

test("event notes", async () => {
  const line = '<button @~+click"debounce 300ms"="save draft" />';
  await has(line, '"debounce 300ms"', "string.quoted.double.note.stoic");
  await has(line, '"save draft"', "string.quoted.double.handler.stoic");
  await has('<row* @~hover"subtle lift" />', '"subtle lift"', "string.quoted.double.note.stoic");
});

test("fields", async () => {
  await has("<table #id(sort) />", "#", "keyword.operator.field.stoic");
  await has("<table #id(sort) />", "id", "variable.other.field.stoic");
  await has("<table #id(sort) />", "#id(sort)", "meta.field.stoic");
  await has("<form #first_name #email />", "email", "variable.other.field.stoic");
  await lacks("<form #a @click />", "click", "meta.field");
});

test("field removal", async () => {
  await has("<button->like #-count />", "-", "keyword.operator.removal.stoic", 1);
  await has("<button->like #-count />", "count", "variable.other.field.stoic");
});

test("field notes", async () => {
  await has('<form #email"work only"("email") />', '"work only"', "string.quoted.double.note.stoic");
  await has('<form #email"work only"("email") />', '"email"', "string.quoted.double.rule.stoic");
  await lacks('<form #email"work only"("email") />', '"email"', "string.quoted.double.note");
});

test("field values", async () => {
  await has('<deps #react="^19" />', "=", "keyword.operator.assignment.value.stoic");
  await has('<deps #react="^19" />', '"^19"', "string.quoted.value.stoic");
  await has('<deps #vitest(dev)="^3" />', '"^3"', "string.quoted.value.stoic");
  await has('<deps #prisma="^6"(orm, migrations) />', '"^6"', "string.quoted.value.stoic");
  await has('<deps #prisma="^6"(orm, migrations) />', "(", "punctuation.section.args.begin.stoic");
  await has("<service #database=db.users />", "db", "entity.name.type.reference.stoic");
  await has("<service #database=db.users />", "db.users", "variable.other.reference.stoic");
  await has("<table #user=users(index) />", "users", "variable.other.reference.stoic");
  await has('<test:t=signup #username="ada" @submit />', '"ada"', "string.quoted.value.stoic");
});

test("field transforms and inheritance", async () => {
  const line = '<form #name(!" ")->"lowercased + sanitized" #lastname->firstname />';
  await has(line, "->", "keyword.operator.transform.stoic");
  await has(line, '"lowercased + sanitized"', "string.quoted.transform.stoic");
  await has(line, "->", "keyword.operator.transform.stoic", 1);
  await has(line, "firstname", "variable.other.field.inherited.stoic");
  await lacks(line, "->", "keyword.operator.reuse");
});

test("capabilities and actions", async () => {
  const line = "<table #id(sort, filter) #more([add, remove, update])>";
  await has(line, "sort", "support.function.capability.stoic");
  await has(line, "filter", "support.function.capability.stoic");
  await has(line, ",", "punctuation.separator.comma.stoic");
  await has(line, "[", "punctuation.section.actions.begin.stoic");
  await has(line, "remove", "support.function.action.stoic");
  await has(line, "remove", "meta.actions.stoic");
  await has(line, ">", "punctuation.definition.tag.end.stoic");
});

test("capability and action notes", async () => {
  const line = '<table #created(sort"newest first", filter) #more([refund"needs manager approval", view])>';
  await has(line, '"newest first"', "string.quoted.double.note.stoic");
  await has(line, "sort", "support.function.capability.stoic");
  await has(line, '"needs manager approval"', "string.quoted.double.note.stoic");
  await has(line, "view", "support.function.action.stoic");
});

test("limits", async () => {
  const line = "<form #name(>1, <=32, >=3, <2, =4) />";
  for (const [op, nth] of [[">", 0], ["<=", 0], [">=", 0], ["<", 2], ["=", 2]]) {
    await has(line, op, "keyword.operator.comparison.stoic", nth);
  }
  await has(line, "32", "constant.numeric.stoic");
  await has("<form #n(>=3) />", ">=", "keyword.operator.comparison.stoic");
  await has("<form #n(>=3) />", "3", "constant.numeric.stoic");
  await lacks("<form #n(>=3) />", ">=", "punctuation.definition.tag");
});

test("forbidden text and quoted rules", async () => {
  await has('<form #name(!" ") />', "!", "keyword.operator.negation.stoic");
  await has('<form #name(!" ") />', '" "', "string.quoted.rule.stoic");
  await has('<svc #region("eu-west-1") />', '"eu-west-1"', "string.quoted.double.rule.stoic");
});

test("examples", async () => {
  const line = '<form #username(>=3, +"ada", -"a b", -"x") />';
  await has(line, '+"ada"', "markup.inserted.example.stoic");
  await has(line, "+", "punctuation.definition.inserted.stoic");
  await has(line, '"ada"', "string.quoted.example.stoic");
  await has(line, '-"a b"', "markup.deleted.example.stoic");
  await has(line, '-"x"', "markup.deleted.example.stoic");
  await lacks(line, '"ada"', "markup.deleted");
});

test("element notes", async () => {
  await has('<button"pill shaped" />', '"pill shaped"', "string.quoted.double.note.stoic");
  await has('<row*"zebra stripes" />', '"zebra stripes"', "string.quoted.double.note.stoic");
  await has("<button:cta'big' />", "'big'", "string.quoted.single.note.stoic");
  const line = '<button"pill shaped, brand color" @~+click"debounce 300ms"="save draft" />';
  await has(line, '"pill shaped, brand color"', "string.quoted.double.note.stoic");
  await has(line, "~+", "storage.modifier.animation.quick.stoic");
});

test("verdicts", async () => {
  const line = "<cart #qty(>=1, +=1, -=0, -=1.5=>=\"V\", +\"x\"=>='Y', +=>=\"{ ok: true }\", -=>=\"QTY\") />";
  await has(line, "+=>", "markup.inserted.verdict.stoic");
  await has(line, "+=>", "punctuation.definition.inserted.stoic");
  await has(line, '"{ ok: true }"', "string.quoted.expectation.checked.stoic");
  await has(line, "-=>", "markup.deleted.verdict.stoic");
  await has(line, '"QTY"', "string.quoted.expectation.checked.stoic");
  // An example's own: the example, then a checked value.
  await has(line, "1.5", "constant.numeric.example.stoic");
  await has(line, '"V"', "string.quoted.expectation.checked.stoic");
  await has(line, "'Y'", "string.quoted.expectation.checked.stoic");
  await lacks(line, "+=>", "invalid");
});

test("literal examples", async () => {
  const line = "<cart #qty(>=1, +=1, -=-1, -=1.5, -=1e3, -=NaN, +=null, +=true, +\"1\") />";
  await has(line, "+=", "markup.inserted.example.literal.stoic");
  await has(line, "+=", "punctuation.definition.inserted.stoic");
  await has(line, "1", "constant.numeric.example.stoic", 2);
  await has(line, "-=", "punctuation.definition.deleted.stoic");
  await has(line, "-1", "constant.numeric.example.stoic");
  await has(line, "-1", "markup.deleted.example.literal.stoic");
  await has(line, "1.5", "constant.numeric.example.stoic");
  await has(line, "1e3", "constant.numeric.example.stoic");
  await has(line, "NaN", "constant.language.example.stoic");
  await has(line, "null", "constant.language.example.stoic");
  await has(line, "true", "constant.language.example.stoic");
  // Quoted is still text, and `=` alone still a limit.
  await has(line, '"1"', "string.quoted.example.stoic");
  await has("<f #n(=3) />", "=", "keyword.operator.comparison.stoic");
  await lacks("<f #n(=3) />", "=", "markup");
  // Not a value: marked, as the compiler rejects it.
  await has("<f #n(+=abc) />", "abc", "invalid.illegal.literal.stoic");
  await has("<f #n(-=1x) />", "1x", "invalid.illegal.literal.stoic");
});

test("or-values", async () => {
  const line = "<m #d(>=1, |null, |0, |-1.5, +=null) />";
  await has(line, "|", "keyword.operator.or.stoic");
  await has(line, "|", "meta.or-value.stoic");
  await has(line, "null", "constant.language.or.stoic");
  await has(line, "0", "constant.numeric.or.stoic");
  await has(line, "-1.5", "constant.numeric.or.stoic");
  // `+=null` is still an example.
  await has(line, "null", "constant.language.example.stoic", 1);
  // Not a value: marked, as the compiler rejects it.
  await has("<m #d(|nil) />", "nil", "invalid.illegal.literal.stoic");
});

test("given steps on a field", async () => {
  const line = "<cart #qty(^\"on a fresh cart, add('penny', value)\", >=1, +=1) />";
  await has(line, "^", "keyword.operator.given.stoic");
  await has(line, "\"on a fresh cart, add('penny', value)\"", "string.quoted.given.stoic");
  await has(line, "^", "meta.args.stoic");
  await has(line, ">=", "keyword.operator.comparison.stoic");
});

test("given steps", async () => {
  const line = `<test:t=accounts ^"ada signed up" ^ 'then "bob"' #u="ADA" @add="'c', 199" =>"taken">`;
  await has(line, "^", "keyword.operator.given.stoic", 0);
  await has(line, '"ada signed up"', "string.quoted.given.stoic");
  await has(line, "^", "keyword.operator.given.stoic", 1);
  await has(line, `'then "bob"'`, "string.quoted.given.stoic");
  await lacks(line, '"ada signed up"', "invalid");
  await has(line, "#u", "meta.field.stoic");
  await has(line, "add", "entity.other.attribute-name.event.stoic");
  await has(line, "=>", "keyword.operator.expectation.stoic");
  // A `^` inside a value is just text.
  await lacks('<deps #react="^19" />', "^", "keyword.operator.given");
});

test("expectations", async () => {
  const line = '<test:ok=signup #username="ada" @submit =>"account exists" =>!"error shown">';
  await has(line, "=>", "keyword.operator.expectation.stoic");
  await has(line, '"account exists"', "string.quoted.expectation.stoic");
  await has(line, "=>!", "keyword.operator.expectation.stoic");
  await has(line, "!", "keyword.operator.expectation.negated.stoic", 0);
  await has(line, '"error shown"', "string.quoted.expectation.stoic");
  await has(line, "submit", "entity.other.attribute-name.event.stoic");
  await lacks(line, "=>", "punctuation.definition.tag");
  await lacks(line, "=>", "keyword.operator.assignment");
  await has(line, ">", "punctuation.definition.tag.end.stoic", 2);
});

test("checked expectations", async () => {
  const line = `<test:t=add @call =>"saved" =>="{ ok: false, error: 'QTY' }" =>total="1800" => cycles = '2' =>!"error">`;
  await has(line, "=>", "keyword.operator.expectation.stoic", 1);
  await has(line, "=", "keyword.operator.expectation.checked.stoic", 3);
  await has(line, "=", "keyword.operator.expectation.checked.stoic", 5);
  await has(line, `"{ ok: false, error: 'QTY' }"`, "string.quoted.expectation.checked.stoic");
  await lacks(line, `"{ ok: false, error: 'QTY' }"`, "invalid");
  await has(line, "total", "entity.name.label.expectation.stoic");
  await has(line, '"1800"', "string.quoted.expectation.checked.stoic");
  await has(line, "cycles", "entity.name.label.expectation.stoic");
  await has(line, "'2'", "string.quoted.expectation.checked.stoic");
  // Plain expectations are unchanged around them.
  await has(line, '"saved"', "string.quoted.expectation.stoic");
  await lacks(line, '"saved"', "string.quoted.expectation.checked");
  await has(line, "!", "keyword.operator.expectation.negated.stoic", 0);
  await has(line, '"error"', "string.quoted.expectation.stoic");
  await lacks(line, "=", "keyword.operator.assignment", 3);
  await has(line, ">", "punctuation.definition.tag.end.stoic", 5);
});

test("strictness markers", async () => {
  await has("<form! />", "!", "storage.modifier.strictness.strict.stoic");
  await has("<form? />", "?", "storage.modifier.strictness.soft.stoic");
  await has("<form!:signup />", "signup", "entity.name.type.stoic");
  await has('<form?"short" />', '"short"', "string.quoted.double.note.stoic");
  await has("<row?* />", "*", "keyword.operator.repeat.stoic");
  const line = '<form @submit!="create account" @~hover? #email!"work only"("email", !"+") #bio?(<=500) />';
  await has(line, "!", "storage.modifier.strictness.strict.stoic", 0);
  await has(line, "submit", "entity.other.attribute-name.event.stoic");
  await has(line, '"create account"', "string.quoted.double.handler.stoic");
  await has(line, "?", "storage.modifier.strictness.soft.stoic", 0);
  await has(line, "hover", "entity.other.attribute-name.event.stoic");
  await has(line, "!", "storage.modifier.strictness.strict.stoic", 1);
  await has(line, "email", "variable.other.field.stoic");
  await has(line, '"work only"', "string.quoted.double.note.stoic");
  // Inside the parentheses `!` still means "must not contain".
  await has(line, "!", "keyword.operator.negation.stoic", 2);
  await lacks(line, "!", "storage.modifier.strictness", 2);
  await has(line, "?", "storage.modifier.strictness.soft.stoic", 1);
  await has(line, "<=", "keyword.operator.comparison.stoic");
  await has('<test:ok=signup @submit =>!"error" />', "!", "keyword.operator.expectation.negated.stoic");
  await lacks('<test:ok=signup @submit =>!"error" />', "!", "storage.modifier.strictness");
});

test("errors are marked invalid", async () => {
  await has('<button "x" />', '"x"', "invalid.illegal.stray-string.stoic");
  await has('<button @click="oops />', '"oops />', "invalid.illegal.unterminated-string.stoic");
  const lines = await tokenize('<button @click="oops\n<text/>');
  assert.ok(lines[1].some((t) => t.scopes.includes("entity.name.tag.stoic")), "the next line recovers");
  await has("<form #a(sort @click />", "click", "entity.other.attribute-name.event.stoic");
  await has("<form #a([add @click />", "click", "entity.other.attribute-name.event.stoic");
  await has("<form #a(sort <text/>", "text", "entity.name.tag.stoic");
});
