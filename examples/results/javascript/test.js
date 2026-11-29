// The tests for ../spec.stoic, in plain Node (no framework). They write
// results.txt in the current folder: one `pass ID`, `fail ID: why` or
// `skip ID: why` line per test, using the exact IDs from `stoic tests`.
//
//   stoic verify results.txt --run "node javascript/test.js" --strict

const fs = require("fs");

// The implementation (normally in its own module).
const accounts = new Set();
const validUsername = (name) => name.length >= 3 && !name.includes(" ");
function submit(username) {
  if (!validUsername(username)) throw new Error(`invalid username "${username}"`);
  accounts.add(username);
}

// A minimal harness: run each test, record its outcome, never stop early.
class Skip extends Error {}
const lines = [];
function test(id, body) {
  try {
    body();
    lines.push(`pass ${id}`);
  } catch (e) {
    const why = String(e && e.message ? e.message : e).replace(/\s+/g, " ");
    lines.push(`${e instanceof Skip ? "skip" : "fail"} ${id}: ${why}`);
  }
}
function assert(ok, message) {
  if (!ok) throw new Error(message);
}

test("signup_username_accepts_ada", () => {
  assert(validUsername("ada"), "rejected ada");
});
test("signup_username_rejects_a_b", () => {
  assert(!validUsername("a b"), "accepted a b");
});
test("ada_signs_up", () => {
  submit("ada");
  assert(accounts.has("ada"), "no account for ada");
});

fs.writeFileSync("results.txt", lines.join("\n") + "\n");
