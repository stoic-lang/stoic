# Security policy

## Reporting a vulnerability

Please report security issues privately to **emir@stoic-lang.org**, not in a public
issue. Include what you found, how to reproduce it, and what it affects. You can expect
an acknowledgement within a few days.

Examples of what counts: a way to make `stoic verify` or `stoic gate` accept what they
should refuse (a lock edited by hand, a test loosened without review), a path that
escapes the project root, or code execution from a spec or a lock file.

## Supported versions

The latest release and the `main` branch are supported. Fixes land on `main` and ship in
the next release; older releases don't get backports.
