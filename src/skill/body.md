
# Stoic: spec first

`.stoic` files are the spec; `stoic.lock` freezes their tests; hooks and CI enforce this order. Syntax: `references/WRITING.md` (= `stoic guide`). Options: `stoic help COMMAND`.

**When:** a repository with `stoic.lock` or `.stoic` files, and a task that changes behaviour.

## The loop

Add `--lock LOCK` when the lock isn't `./stoic.lock` (e.g. `--lock spec/stoic.lock`).

1. Edit the spec (say `spec/`): the rule, and a test checking a value.
2. `stoic check spec`: errors, then DRIFT (tests changed, added, removed) and VALUE (`value fee500: 44 -> 45`) since the lock. Make sure each is intended.
3. `stoic lock spec`; name its VALUE lines in your report.
4. `stoic brief spec`: implement from it; copy test IDs exactly.
5. Tests report through `stoic harness --lang node|python|sh --out stoic-results.cjs` (outside `test/`), never by hand.
6. `stoic verify results.txt --strict --run "TEST COMMAND"`, as the brief ends; `--against origin/main` trusts the reviewed lock, `--coverage lcov.info` fails changed lines no locked test runs.

## A test that checks a value

```html
<module:cart @add="add(sku, qty): { ok } or { ok, error }" />
<test:qty_cap=cart
  ^"add('apple', 99)"
  @add="'apple', 1"
  =>="{ ok: false, error: 'QTY' }"
/>
```

`observe('qty_cap', result)` writes `pass qty_cap = { ok: false, error: 'QTY' }`; verify compares it with the locked value. Label several: `=>total="1800"`, `observe(ID, 'total', v)`. `=>"words"` alone checks nothing.

## Verdicts

`verified: …` is done. Otherwise the last line is `next: … above. ACTION`: do exactly that.

- `Stop: …`: a reviewed lock changed. Report the DRIFT and VALUE lines and wait; don't relock or edit a spec or test.
- WRONG, FAILED, MISSING: fix the code. UNSPECIFIED: specify that code, or remove it.

## Gate refusals

A hook (or `stoic gate PATH`, exit 2) denying code means none of these holds yet:

1. this ticket's spec change is locked (steps 1-3);
2. a locked test fails in `results.txt` (run the tests), so code is brought to the spec;
3. no behaviour changes: `stoic gate --refactor "WHY"`, committed.

## Rules

Implementing a brief: {implementer}

Owning the spec (`stoic brief --role owner`): {owner}

`stoic.segments` names owners. Relock only as yourself (`stoic lock spec --as NAME`); blocked by another's segment, report `dispute ID: why`, which its owner settles with `stoic review --as OWNER`. Never relock as another agent, never edit `stoic.lock` by hand.
