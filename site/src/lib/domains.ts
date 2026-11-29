// "One language for everything an agent touches": one example per domain,
// each compiled at build time.
export const domains = [
  {
    id: 'interface',
    label: 'Interfaces',
    file: 'feed.stoic',
    blurb: 'Components, states and interactions. Notes carry the taste: “pill shaped”, “debounce 300ms”.',
    source: `<gallery=photos #caption(edit) #more([like, share"copies a link"])>
  <card* @~hover"subtle lift" @tap="open photo" />
</gallery>
<button"pill shaped" @~+click"debounce 300ms"="save draft" />`,
  },
  {
    id: 'data',
    label: 'Data',
    file: 'db.stoic',
    blurb: 'Tables, relations and the rules on each column. A field that names another element is a reference, not a copy.',
    source: `<table:users=postgres #id("uuid", primary) #email("email", unique)->"lowercased">
  <row* @&insert="send welcome email" />
</table>
<table:orders=postgres #user=users(index) #total(>=0) #status("pending | paid | shipped") />`,
  },
  {
    id: 'infrastructure',
    label: 'Infrastructure',
    file: 'infra.stoic',
    blurb: 'Services, limits and what happens when things fail. Reuse with ->, and say what to leave out.',
    source: `<service:api=container #image="ghcr.io/acme/api" #replicas(>=3, <=10) #region("eu-west-1")
  @deploy="roll out one zone at a time" @crash="restart and page oncall" />
<service:worker->api @-crash #replicas(>=1, <=4) @&message="process jobs from the queue" />`,
  },
  {
    id: 'pipelines',
    label: 'CI/CD',
    file: 'ci.stoic',
    blurb: 'Pipelines as steps, each a plain-words instruction with what to do on failure.',
    source: `<pipeline:main @push="run checks" @tag="release to production">
  <step:test @run="cargo test" @fail="block the merge" />
  <step:lint @&run="cargo clippy -D warnings" />
  <step:deploy @run="staging, then production" @fail="roll back" />
</pipeline>`,
  },
  {
    id: 'modules',
    label: 'Modules',
    file: 'cart.stoic',
    blurb: 'Methods, their errors in check order, and examples that are tests, each reporting a value verify compares.',
    source: `<module!:cart #file="cart.mjs" #export="createCart(catalog)">
  <method:add @call="add(sku, qty = 1)" #errors="UNKNOWN_SKU, then QTY"
    #qty("an integer", ^"on a fresh cart, add('apple', value)", >=1, <=99,
      +=1, +=99, -=0, -=100, +=>="{ ok: true }", -=>="{ ok: false, error: 'QTY' }") />
</module>`,
  },
  {
    id: 'stacks',
    label: 'Stacks',
    file: 'stack.stoic',
    blurb: 'Languages, frameworks and versions, written once and reused by every app that shares them.',
    source: `<project:shop #language="typescript" #framework="next.js 15" #runtime="node 22">
  <dependencies #react="^19" #prisma="^6"(orm, migrations) #zod="^3" />
</project>
<service:api->shop #runtime="bun 1.2" />`,
  },
];
