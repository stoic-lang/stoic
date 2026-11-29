# Writing results.txt

Stoic doesn't run, read or know about any test runner. The project's own
tests, in whatever language, write one line per test to a file, using the
exact IDs `stoic tests` prints:

```text
pass signup_username_accepts_ada
fail signup_username_rejects_a_b: accepted a b
skip ada_signs_up: waiting on the mail stub
```

Each example here implements the three tests of [`spec.stoic`](spec.stoic)
with no dependencies: a tiny harness runs every test, catches errors (or
panics) as `fail ID: message`, and writes `results.txt` at the end.

| Language | Test command |
| --- | --- |
| JavaScript | `node javascript/test.js` |
| Python | `python3 python/test.py` |
| Rust | `rustc rust/test.rs -o test-bin && ./test-bin` |
| Go | `go run go/test.go` |
| POSIX sh | `sh shell/test.sh` |

From this folder:

```sh
stoic lock spec.stoic
stoic verify results.txt --run "node javascript/test.js" --strict
```

`--run` deletes `results.txt`, runs the command and only accepts the fresh
file it wrote, so in CI the results can only come from the tests themselves.
In a real project, use your own test setup the same way: wherever a test
passes, fails or skips, record its line.
