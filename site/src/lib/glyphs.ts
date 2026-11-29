// The seventeen glyphs of Stoic. Each example is compiled at build time; the
// glyphs page and the landing page read from here.
export interface Glyph {
  id: string;
  glyph: string;
  name: string;
  says: string;
  example: string;
  family: 'structure' | 'behaviour' | 'firmness' | 'tests';
}

export const glyphs: Glyph[] = [
  { id: 'element', glyph: '< />', name: 'Element', family: 'structure', says: 'A thing. Any word is a tag: nothing is a keyword.', example: '<gallery>\n  <card />\n</gallery>' },
  { id: 'name', glyph: ':', name: 'Name', family: 'structure', says: 'Names an element, so it can be reused or tested.', example: '<button:like />' },
  { id: 'bind', glyph: '=', name: 'Bind', family: 'structure', says: 'Binds an element to data, or gives a field a value.', example: '<table:orders=postgres #region="eu-west-1" />' },
  { id: 'reuse', glyph: '->', name: 'Reuse', family: 'structure', says: 'A copy of another element, to adjust. Leave things out with #- and @-.', example: '<service:api #replicas(>=3) @crash="page oncall" />\n<service:worker->api @-crash />' },
  { id: 'repeat', glyph: '*', name: 'Repeat', family: 'structure', says: 'One per entry of the parent’s data.', example: '<list=todos>\n  <row* @click="open todo" />\n</list>' },
  { id: 'field', glyph: '#', name: 'Field', family: 'structure', says: 'A property, with its rules: limits, matches, capabilities.', example: '<form #username(>=3, <=20, !" ") />' },
  { id: 'event', glyph: '@', name: 'Event', family: 'behaviour', says: 'A trigger, and what it does, in plain words.', example: '<pipeline @push="run checks" @tag="release" />' },
  { id: 'note', glyph: '"…"', name: 'Note', family: 'behaviour', says: 'A quoted string touching a word fine-tunes that word.', example: '<button"pill shaped" @click"debounce 300ms"="save" />' },
  { id: 'modifiers', glyph: '~ &', name: 'How it runs', family: 'behaviour', says: 'An animation (~, quick ~+, slow ~-), or in the background (&).', example: '<card @~hover @&open="prefetch the photo" />' },
  { id: 'strict', glyph: '!', name: 'Strict', family: 'firmness', says: 'No exceptions. On an element, it holds for everything inside.', example: '<form!:payment #amount(>0) />' },
  { id: 'bend', glyph: '?', name: 'Can bend', family: 'firmness', says: 'A preference, not a rule.', example: '<form #bio?(<=500) />' },
  { id: 'or', glyph: '|', name: 'Or-value', family: 'firmness', says: 'A value the field takes whatever its limits say.', example: '<job #retries(>=1, |null) />' },
  { id: 'examples', glyph: '+ −', name: 'Examples', family: 'tests', says: 'Accepted and rejected inputs. Each one is a test.', example: '<form:signup #username(>=3, +"ada", -"ad",\n  +=>="\'ok\'", -=>="\'TOO_SHORT\'") />' },
  { id: 'given', glyph: '^', name: 'Given', family: 'tests', says: 'A step that has happened before the action.', example: '<cart:c @add="add an item" />\n<test:full=c ^"99 items in the cart" @add =>="\'FULL\'" />' },
  { id: 'expect', glyph: '=>', name: 'Expect', family: 'tests', says: 'What must, or must not (=>!), happen. Guidance for the test.', example: '<form:f @submit="save" />\n<test:saves=f @submit =>"saved" =>!"error shown" =>status="201" />' },
  { id: 'checked', glyph: '=>=', name: 'Checked value', family: 'tests', says: 'An exact value the test reports back. Verify compares it with the lock.', example: '<method:fee @call="8.75% of amount" />\n<test:fee600=fee @call="600" =>fee="52" />' },
  { id: 'kept', glyph: '<!--!', name: 'Kept comment', family: 'tests', says: 'Guidance the implementer sees, for what a rule can’t say.', example: '<!--! Left open: whether emails are trimmed. Your choice. -->\n<form #email("email") />' },
];

/** One line, taken apart: each part says where it starts (in characters) and what it is. */
export const anatomy = {
  line: '<form!:signup #email"work only"("email", +"ada@acme.com") @submit="create account" />',
  parts: [
    { at: 1, text: 'form', label: 'element', glyph: 'element' },
    { at: 5, text: '!', label: 'strict', glyph: 'strict' },
    { at: 6, text: ':signup', label: 'name', glyph: 'name' },
    { at: 14, text: '#email', label: 'field', glyph: 'field' },
    { at: 20, text: '"work only"', label: 'note', glyph: 'note' },
    { at: 32, text: '"email"', label: 'rule', glyph: 'field' },
    { at: 41, text: '+"ada@acme.com"', label: 'example', glyph: 'examples' },
    { at: 58, text: '@submit', label: 'event', glyph: 'event' },
    { at: 66, text: '"create account"', label: 'handler', glyph: 'event' },
  ],
};
