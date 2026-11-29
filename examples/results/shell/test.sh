#!/bin/sh
# The tests for ../spec.stoic, in POSIX sh. They write results.txt in the
# current folder: one `pass ID`, `fail ID: why` or `skip ID: why` line per
# test, using the exact IDs from `stoic tests`.
#
#   stoic verify results.txt --run "sh shell/test.sh" --strict

# The implementation (normally its own script).
valid_username() {
  [ "${#1}" -ge 3 ] && case $1 in *" "*) false ;; *) true ;; esac
}
ACCOUNTS=$(mktemp) || exit 1
trap 'rm -f "$ACCOUNTS"' EXIT
submit() {
  valid_username "$1" || { echo "invalid username \"$1\""; return 1; }
  echo "$1" >>"$ACCOUNTS"
}

# A minimal harness: each test is a function that prints why it failed and
# returns 1, or prints why it skips and returns 2. Run them all, never stop early.
: >results.txt
test_case() {
  why=$("$2" 2>&1)
  status=$?
  why=$(printf '%s' "$why" | tr '\n\t' '  ')
  case $status in
    0) echo "pass $1" ;;
    2) echo "skip $1: $why" ;;
    *) echo "fail $1: ${why:-exit status $status}" ;;
  esac >>results.txt
}

accepts_ada() { valid_username "ada" || { echo "rejected ada"; return 1; }; }
rejects_a_b() { ! valid_username "a b" || { echo "accepted a b"; return 1; }; }
ada_signs_up() {
  submit "ada" || return 1
  grep -qx "ada" "$ACCOUNTS" || { echo "no account for ada"; return 1; }
}

test_case signup_username_accepts_ada accepts_ada
test_case signup_username_rejects_a_b rejects_a_b
test_case ada_signs_up ada_signs_up
