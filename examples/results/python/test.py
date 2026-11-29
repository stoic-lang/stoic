"""The tests for ../spec.stoic, in plain Python (no pytest). They write
results.txt in the current folder: one `pass ID`, `fail ID: why` or
`skip ID: why` line per test, using the exact IDs from `stoic tests`.

    stoic verify results.txt --run "python3 python/test.py" --strict
"""

# The implementation (normally in its own module).
accounts = set()


def valid_username(name):
    return len(name) >= 3 and " " not in name


def submit(username):
    if not valid_username(username):
        raise ValueError(f'invalid username "{username}"')
    accounts.add(username)


# A minimal harness: run each test, record its outcome, never stop early.
class Skip(Exception):
    pass


lines = []


def test(test_id):
    def run(body):
        try:
            body()
            lines.append(f"pass {test_id}")
        except Skip as e:
            lines.append(f"skip {test_id}: {' '.join(str(e).split())}")
        except Exception as e:  # any error is a failure, not a crash
            why = " ".join(str(e).split()) or type(e).__name__
            lines.append(f"fail {test_id}: {why}")
        return body

    return run


@test("signup_username_accepts_ada")
def _():
    assert valid_username("ada"), "rejected ada"


@test("signup_username_rejects_a_b")
def _():
    assert not valid_username("a b"), "accepted a b"


@test("ada_signs_up")
def _():
    submit("ada")
    assert "ada" in accounts, "no account for ada"


# newline="\n": results.txt ends its lines in "\n" on Windows too.
with open("results.txt", "w", newline="\n") as f:
    f.write("\n".join(lines) + "\n")
