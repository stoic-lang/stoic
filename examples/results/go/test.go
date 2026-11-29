// The tests for ../spec.stoic, as a std-only Go program (no `go test`).
// They write results.txt in the current folder: one `pass ID`, `fail ID: why`
// or `skip ID: why` line per test, using the exact IDs from `stoic tests`.
//
//	stoic verify results.txt --run "go run go/test.go" --strict
package main

import (
	"fmt"
	"os"
	"strings"
	"unicode/utf8"
)

// The implementation (normally in its own package).
var accounts = map[string]bool{}

func validUsername(name string) bool {
	return utf8.RuneCountInString(name) >= 3 && !strings.Contains(name, " ")
}

func submit(username string) error {
	if !validUsername(username) {
		return fmt.Errorf("invalid username %q", username)
	}
	accounts[username] = true
	return nil
}

// A minimal harness: run each test, record its outcome, never stop early.
// A test returns nil to pass, an error to fail, or Skip to skip; a panic fails.
type Skip string

func (s Skip) Error() string { return string(s) }

var lines []string

func test(id string, body func() error) {
	defer func() {
		if r := recover(); r != nil {
			lines = append(lines, fmt.Sprintf("fail %s: %s", id, oneLine(fmt.Sprint(r))))
		}
	}()
	switch err := body().(type) {
	case nil:
		lines = append(lines, "pass "+id)
	case Skip:
		lines = append(lines, fmt.Sprintf("skip %s: %s", id, oneLine(err.Error())))
	default:
		lines = append(lines, fmt.Sprintf("fail %s: %s", id, oneLine(err.Error())))
	}
}

func oneLine(s string) string { return strings.Join(strings.Fields(s), " ") }

func check(ok bool, why string) error {
	if ok {
		return nil
	}
	return fmt.Errorf("%s", why)
}

func main() {
	test("signup_username_accepts_ada", func() error {
		return check(validUsername("ada"), "rejected ada")
	})
	test("signup_username_rejects_a_b", func() error {
		return check(!validUsername("a b"), "accepted a b")
	})
	test("ada_signs_up", func() error {
		if err := submit("ada"); err != nil {
			return err
		}
		return check(accounts["ada"], "no account for ada")
	})

	if err := os.WriteFile("results.txt", []byte(strings.Join(lines, "\n")+"\n"), 0o644); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
