use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use stoic::brief::Against;
use stoic::lock::{self, Lock, Outcome};
use stoic::resolve::FsLoader;
use stoic::span::{Diagnostic, LineIndex};
use stoic::{Format, compile_in};

const USAGE: &str = "\
stoic: compile specs to natural language, and lock and verify the tests they define

USAGE:
    stoic [PATH...] [--format prose|spec|json]
                                              compile each file (or every .stoic file under the
                                              folders), or stdin when PATH is omitted or `-`
                                              (omitted on a terminal: print this help)
    stoic tests PATH... [--format prose|json] list the tests the files (or folders of them) define,
                                              by the ID each must be named
    stoic lock PATH... [--lock LOCK] [--force-unlock] [--per-test] [--as NAME]
                                              freeze those tests and the spec into LOCK [default: stoic.lock]
                                              and list what changed since the lock it replaced; with --as,
                                              only the segments NAME owns (see stoic.segments)
    stoic verify RESULTS... [--run CMD] [--lock LOCK] [--strict] [--against REF | --no-against]
                 [--coverage FILE]... [--watch] [--per-test] [--as NAME]
                                              check test results against the lock; with
                                              --coverage, also the lines changed since REF
                                              that no locked test runs
    stoic check PATH... [--lock LOCK]         before relocking, in one call: compile the files, check
                                              they're formatted, and show what changed since LOCK
    stoic gate PATH... | --staged | --hook TOOL [--lock LOCK] [--against REF] [--results RESULTS]
               [--format prose|json]
                                              spec first, as an agent writes: whether each PATH may be
                                              written now (implementation code waits for the ticket's
                                              locked spec change); exit 0 allow, 2 deny
    stoic gate --refactor WHY | --install TOOL... [--lock LOCK] [--force]
                                              declare a ticket that changes no behaviour, or write
                                              the hooks that make agent tools and git ask the gate
                                              (and, as skill, the agent skill that teaches the loop)
    stoic segments [--lock LOCK]             list the segments of stoic.segments beside LOCK: their
                                              elements, tests, claims, and the reuse between them
    stoic claim SEGMENT... --as NAME [--ttl DURATION] [--take-over] [--lock LOCK]
                                              claim segments for the agent NAME on the stoic-claims
                                              branch, each with a fencing token that only rises
    stoic release SEGMENT... --as NAME [--lock LOCK]
                                              end NAME's claims on the segments
    stoic review [RESULTS...] --as OWNER [--lock LOCK] [--approve | --reject | --accept-observed IDS]
                                              for an owner: what waits in OWNER's segments (changes
                                              the gate refuses others, disputes, WRONG tests), and
                                              settle it: relock as OWNER, take the observed values,
                                              or say what to revert
    stoic merge-lock BASE OURS THEIRS [PATH] | --check [OURS THEIRS] | --install [--lock LOCK]
                                              merge two branches' locks by key as git's merge
                                              driver; --check: the tests changed only in
                                              combination once the specs are merged; --install:
                                              set the driver up for this clone
    stoic brief PATH... [--format prose|json] [--lock PATH] [--against REF | --no-against]
                 [--role implementer|owner] [--as NAME]
                                              print instructions for an AI coding agent: spec, tests, verify command
    stoic harness --lang node|python|sh [--out PATH]
                                              print a results reporter for the tests, in their language:
                                              observe(ID, VALUE) writes `pass ID = VALUE` in Stoic's notation
    stoic fmt [--check] PATH...               format the files (or folders of them) in place; `-` for
                                              stdin to stdout; --check lists files that would change
    stoic init [DIR] [--force]                start a project in DIR [default: .]: an example spec,
                                              .gitattributes, CODEOWNERS example, CI workflow;
                                              existing files are skipped unless --force
    stoic guide [--skill]                     print the guide to writing a spec (short;
                                              docs/REFERENCE.md has the whole language), or the agent skill
    stoic lsp [--stdio]                       run the language server on stdio (--stdio: accepted
                                              for editors that pass it)
    stoic help [COMMAND]                      print this help, or just COMMAND's usage and options
                                              (as `stoic COMMAND --help` does)
    stoic --version                           print stoic's version

OPTIONS:
    -f, --format <FORMAT>   output format: prose, spec or json; tests and brief: prose or json
                            [default: prose]
    --lock <PATH>           lock file [default: stoic.lock]
    --run <CMD>             verify: delete RESULTS, run CMD (your tests), then read the fresh
                            RESULTS it wrote; a stale or hand-placed file can't count
    --force-unlock          lock: remove a guard (LOCK.lock) another host wrote once it's over
                            10 minutes old, and where the filesystem refuses file locks, guard
                            with the file alone (a guard a run holds is never removed)
    --strict                verify: also fail on reported tests that aren't in the lock, on what
                            verify can't enforce in a locked file (a test that checks no value,
                            examples that report no verdict, a rule no example tests), on
                            specs under the lock's roots that it lacks or another lock locks,
                            and on UNSPECIFIED lines (--coverage)
    --against <REF>         verify: trust the lock committed in git REF (e.g. origin/main),
                            not the working copy's; brief: the REF its verify command
                            uses [default: origin/main, when that ref exists]
    --coverage <FILE>       verify: an LCOV report the tests' run wrote (repeatable); with
                            --against REF, each line of implementation changed since REF that
                            no locked test ran is UNSPECIFIED (stoic help verify says how)
    --no-against            verify: check the working copy's lock, as without --against;
                            brief: leave --against out of its verify command, which then checks
                            the working copy's lock (for a workspace that isn't a git repository)
    --watch                 verify: rerun whenever a results file, the lock or a locked file
                            changes (with --run: the lock or a locked file)
    --per-test              verify, lock: one line per changed test, even for several tests
                            of one target that changed only through it (one line for them
                            by default)
    --check                 fmt: write nothing; list the files that would change, exit 1 if any;
                            merge-lock: list the tests changed only in combination
    --install               merge-lock: set up this clone's git to merge LOCK by key; gate: write
                            the hook config of each TOOL given (claude-code, codex, gemini-cli,
                            factory-droid, git, agents-md, skill, or all but git)
    --results <PATH>        gate: the results a failing locked test is read from [default:
                            results.txt]
    --staged                gate: check the files git has staged, for git's pre-commit hook
    --hook <TOOL>           gate: read TOOL's pre-write hook event on stdin and answer it
                            (claude-code, codex, gemini-cli or factory-droid)
    --refactor <WHY>        gate: declare that this ticket changes code but no behaviour, until
                            the next ticket's commit (writes stoic.refactor beside the lock)
    --as <NAME>            lock, verify, brief, claim, release, review: act as the agent NAME
                            [default: $STOIC_AGENT]: with stoic.segments beside the lock, lock
                            relocks only the segments NAME holds (refusing any change outside
                            them), verify splits its counts into NAME's tests and others', brief
                            says what NAME owns, claim and release change NAME's claims, and
                            review lists what waits for NAME in its segments
    --approve               review: relock OWNER's pending changes, as stoic lock --as OWNER does
    --reject                review: write nothing; say what to revert and which tests stand
    --accept-observed <IDS> review: rewrite those tests' checked values in the spec to what RESULTS
                            observed (IDs joined by commas), then relock as --approve does
    --ttl <DURATION>        claim: how long until another agent may take the claim over, like 30m,
                            2h or 1d [default: 2h]; expiry never decides what verifies
    --take-over             claim: take over claims that have expired; their holders' relocks
                            then fail verify against a reviewed lock as STALE
    --role <ROLE>           brief: implementer (never edits the spec; the default) or owner
                            (changes the spec first, then relocks)
    --lang <LANG>           harness: node, python or sh
    --out <PATH>            harness: write the reporter to PATH instead of stdout (making its
                            folders as needed)
    --force                 init: overwrite files that already exist; gate --install: replace
                            a skill folder someone edited
    --skill                 guide: print the agent skill (SKILL.md) instead
    -h, --help              print this help; after COMMAND, just that command's
    -V, --version           print stoic's version

RESULTS is Stoic's own format, one line per test, matched by exact ID:
    pass ada_signs_up
    fail spaces_rejected: shows no error
    skip gmail_rejected: waiting on the mail stub
    dispute fee_rounding: the ticket says half up, the spec half even
";

const CHECK_HELP: &str = "\
stoic check PATH... [--lock LOCK]

Everything to check before relocking, in one call: compile the files (or every .stoic file
under the folders), check each is formatted as `stoic fmt` would write it, and show what
changed since LOCK, as `stoic verify` shows it given no results, but without a line per
locked test. Ends with a one-line summary; exit 0 when all is in order, 1 otherwise.

OPTIONS:
    --lock <PATH>   the lock to compare with [default: stoic.lock]
    -h, --help      print this help
";

const GATE_HELP: &str = "\
stoic gate PATH... [--lock LOCK] [--against REF] [--results RESULTS] [--format prose|json]
stoic gate --staged [--lock LOCK] [--against REF] [--results RESULTS] [--format prose|json]
stoic gate --hook TOOL [--lock LOCK] [--against REF] [--results RESULTS]
stoic gate --refactor WHY [--lock LOCK] [--against REF]
stoic gate --install TOOL... [--lock LOCK] [--results RESULTS] [--force]

Spec first, at the moment an agent writes: whether each PATH may be written now. Specs,
the lock, tests, docs and hidden files always may; implementation code (what stoic.code
beside LOCK lists, or else every other file of the project: under the git work tree's top
folder, or LOCK's folder outside git) only once this ticket's spec change compiles and is
locked: LOCK differs from LOCK as committed in the base (REF; else the last commit whose
subject starts T<digit>, the merge base with origin/main, then with main, or HEAD), or a
locked test fails in RESULTS (the code is being brought to the spec), or stoic.refactor
declares the base. One `allow` or `deny` line per PATH and, on a deny, a `next:` line;
exit 0 allow (stdout), 2 deny (stderr).

OPTIONS:
    --lock <PATH>       the lock [default: stoic.lock]
    --against <REF>     the base the ticket's spec change is measured from
    --results <PATH>    where a failing locked test shows [default: results.txt]; with
                        --install, the hooks it writes read it
    --staged            check what git has staged, for git's pre-commit hook
    --hook <TOOL>       read TOOL's pre-write hook event on stdin and answer in its protocol
    --refactor <WHY>    declare that this ticket changes no behaviour (writes stoic.refactor)
    --install           write the hook config of each TOOL given: claude-code, codex,
                        gemini-cli, factory-droid, git, agents-md, or skill (the agent skill,
                        in .claude/skills, .agents/skills and .kiro/skills); all: every one
                        but git
    --force             with --install skill: replace a skill folder someone edited
    -f, --format <FMT>  prose or json [default: prose]
    -h, --help          print this help
";

const TESTS_HELP: &str = "\
stoic tests PATH... [--format prose|json]

List the tests the files (or every .stoic file under the folders) define, by the ID each
must be named, after a line saying how to report each result.

OPTIONS:
    -f, --format <FORMAT>   prose (that list) or json (an array of { file, id, summary,
                            checks }) [default: prose]
    -h, --help              print this help
";

const LOCK_HELP: &str = "\
stoic lock PATH... [--lock LOCK] [--force-unlock] [--per-test] [--as NAME]

Freeze the tests the files (or every .stoic file under the folders) define, and the spec,
into LOCK, and list what changed since the lock it replaced: each test, and each checked
value (`value fee500: 44 -> 45 (spec/fees.stoic:5)`). Every spec must be under LOCK's
folder, outside hidden folders.

With stoic.segments beside LOCK, a segment with an owner (or a claim, from stoic claim)
changes only in a relock --as its holder: every relock, with --as or without, that would
change what another agent holds (even only through reuse of its own definitions) is
refused, with nothing written, and says whom to ask. What no one holds is open to any
relock. With --as NAME, the entries NAME may change are recomputed and every other one is
copied from LOCK; each segment of NAME's it changes gets NAME's fence in LOCK (its claim's
token, or as its owner, NAME alone). An owner sees what waits for it, and settles it, with
stoic review --as NAME.

OPTIONS:
    --lock <PATH>    the lock to write [default: stoic.lock]
    --force-unlock   remove a guard (LOCK.lock) another host wrote once it's over 10 minutes
                     old, and where the filesystem refuses file locks, guard with the file
                     alone (a guard a run holds is never removed)
    --per-test       one line per changed test, even for several tests of one target that
                     changed only through it (one line for them by default)
    --as <NAME>      relock as the agent NAME, only its segments [default: $STOIC_AGENT]
    -h, --help       print this help
";

const MERGE_LOCK_HELP: &str = "\
stoic merge-lock BASE OURS THEIRS [PATH]
stoic merge-lock --check [OURS THEIRS] [--lock LOCK]
stoic merge-lock --install [--lock LOCK]

Merge two versions of a lock by key, as git's merge driver (%O %A %B %P): THEIRS is merged
into OURS, which is overwritten with the result. Files merge by path, definitions by file
and name, tests by ID; an entry both sides changed, differently, is a conflict: OURS keeps
our side of it, and the run exits 1. PATH, default OURS, is the lock as messages name it.
It compiles nothing, so once the specs are merged too, --check recomputes every test and
lists those whose hash neither side locked: they changed only in combination.

OPTIONS:
    --check          recompute the tests of LOCK's files from the specs on disk, and look
                     each up in OURS and THEIRS: lock files, or git refs [default: HEAD and
                     MERGE_HEAD while git is merging, else HEAD's two parents]
    --install        set up this clone's git to merge LOCK with stoic merge-lock (git config
                     and info/attributes; never .gitattributes)
    --lock <PATH>    with --check or --install: the lock [default: stoic.lock]
    -h, --help       print this help
";

const SEGMENTS_HELP: &str = "\
stoic segments [--lock LOCK]

List the segments stoic.segments (beside LOCK) assigns: each with its owner, elements, how
many tests it has and its claim on the stoic-claims branch, the elements and tests in no
segment, and each reuse between segments (`cart reads billing.money (cart_total)`), from
LOCK alone. stoic.segments holds one segment per line, `segment: element names` or
`segment @owner: element names`, with top-level definitions as elements; `#` starts a
comment.

OPTIONS:
    --lock <PATH>   the lock to read [default: stoic.lock]
    -h, --help      print this help
";

const CLAIM_HELP: &str = "\
stoic claim SEGMENT... --as NAME [--ttl DURATION] [--take-over] [--lock LOCK]

Claim the segments of stoic.segments (beside LOCK) for the agent NAME, all of them or none,
on the stoic-claims branch of the git repository, which every worktree of it shares. Each
new claim gets a fencing token higher than any before it; stoic lock with --as NAME stamps
it into LOCK, so a relock made under a claim since taken over fails stoic verify as STALE.
Claiming a segment NAME holds renews it, keeping its token. A segment another agent holds
is refused; once that claim has expired, --take-over takes it over with a new token.
Expiry only allows a takeover; it never decides what verifies.

OPTIONS:
    --lock <PATH>       the lock whose stoic.segments names the segments [default: stoic.lock]
    --as <NAME>         the agent that holds the claims [default: $STOIC_AGENT]
    --ttl <DURATION>    how long until another agent may take them over, like 30m, 2h or 1d
                        [default: 2h]
    --take-over         take over claims that have expired
    -h, --help          print this help
";

const RELEASE_HELP: &str = "\
stoic release SEGMENT... --as NAME [--lock LOCK]

End NAME's claims on the segments, all of them or none, on the stoic-claims branch. The
tokens issued stay counted, so a later claim gets a higher one. CI releases a change's
claims once it is merged.

OPTIONS:
    --lock <PATH>   the lock beside the stoic.segments the claims are for [default: stoic.lock]
    --as <NAME>     the agent whose claims end [default: $STOIC_AGENT]
    -h, --help      print this help
";

const VERIFY_HELP: &str = "\
stoic verify RESULTS... [--run CMD] [--lock LOCK] [--strict] [--against REF | --no-against]
             [--coverage FILE]... [--watch] [--per-test] [--as NAME]

Check test results against the lock: fail on drift since the lock, and on any locked test
that is missing, skipped, failed or reports a wrong value. Each checked value a drifted
test changed since the lock gets a VALUE line, so a relock shows against --against REF.
Each FILE:LINE names the spec from the current folder (spec/a.stoic:2 for --lock
spec/stoic.lock). The verdict counts what a pass proves: tests with checked values, tests only asserted,
field examples, and rules no example tests. With stoic.segments beside the lock, each
failing and drift line names its segment, and with --as NAME the verdict counts NAME's
tests apart from others'. --against REF also checks who changed each segment, by
stoic.segments as REF has it: SCOPE for a segment with an owner that a relock not --as its
owner changed, and with claims in use, STALE when a claim was taken over or released, and
SCOPE when no claim fences the change. A change to stoic.segments since REF is DRIFT.

With --coverage FILE and --against REF, verify also reads the LCOV report the tests' run
wrote, and asks git which lines of implementation were added or changed since REF (nothing
is checked out; files git doesn't track count whole). Paths are from the project root,
the git work tree's top level, wherever the lock is. Implementation is what stoic.code
beside the lock names (its globs from the project root), or else every file but the
specs, Stoic's files, tests (under test, tests, spec or __tests__, or named like a test),
*.md, hidden paths and what git ignores. Each changed line the report has with no hits, and each changed file it lacks, is
`UNSPECIFIED  FILE:LINES  (changed since REF; no locked test runs it)`; a line the report
has no DA for isn't code. Then `coverage: L/N changed line(s) …` sums it up. --strict
fails on any UNSPECIFIED line: specify the behaviour first (a locked test that runs it),
or remove the code.

OPTIONS:
    --run <CMD>       delete RESULTS, run CMD (your tests), then read the fresh RESULTS it
                      wrote; a stale or hand-placed file can't count. With one RESULTS, CMD
                      gets STOIC_RESULTS set to its absolute path, where reporters write
    --lock <PATH>     the lock to check against [default: stoic.lock]
    --strict          also fail on reported tests that aren't in the lock, on what verify
                      can't enforce in a locked file (a test that checks no value, examples
                      that report no verdict, a rule no example tests), on specs under
                      the lock's roots that it lacks or another lock locks, and on
                      UNSPECIFIED lines (--coverage)
    --against <REF>   trust the lock committed in git REF (e.g. origin/main), not the
                      working copy's
    --coverage <FILE> an LCOV report the tests' run wrote; give it once per report (their
                      hits add up). Needs --against REF. With --run, FILE is deleted before
                      CMD runs, and CMD must write it
    --no-against      check the working copy's lock, as without --against: for saying so
                      explicitly (`stoic verify /dev/null --no-against` before relocking)
    --watch           rerun whenever a results file, the lock or a locked file changes
                      (with --run: the lock or a locked file)
    --per-test        one DRIFT line per changed test, even for several tests of one target
                      that changed only through it (one line for them by default)
    --as <NAME>       the agent whose tests are its own [default: $STOIC_AGENT]
    -h, --help        print this help

RESULTS is Stoic's own format, one line per test, matched by exact ID:
    pass ada_signs_up
    fail spaces_rejected: shows no error
    skip gmail_rejected: waiting on the mail stub
    dispute fee_rounding: the ticket says half up, the spec half even

LCOV, as each test runner writes it (run it with --run, so only a fresh report counts):
    node 22+    node --test --experimental-test-coverage --test-reporter=spec
                --test-reporter-destination=stdout --test-reporter=lcov
                --test-reporter-destination=lcov.info
    c8          c8 --reporter=lcovonly --report-dir=coverage npm test   (coverage/lcov.info)
    jest        jest --coverage --coverageReporters=lcovonly            (coverage/lcov.info)
    vitest      vitest run --coverage.enabled --coverage.reporter=lcovonly  (coverage/lcov.info)
    python      coverage run -m pytest && coverage lcov -o lcov.info    (coverage.py 6.3+)
    pytest-cov  pytest --cov=. --cov-report=lcov:lcov.info
    rust        cargo llvm-cov --lcov --output-path lcov.info           (cargo-llvm-cov)
    go          go test -coverprofile=cover.out ./... &&
                gcov2lcov -infile=cover.out -outfile=lcov.info          (jandelgado/gcov2lcov)
For example: stoic verify results.txt --strict --against origin/main --coverage lcov.info
    --run \"node --test --experimental-test-coverage --test-reporter=lcov --test-reporter-destination=lcov.info\"
";

const REVIEW_HELP: &str = "\
stoic review [RESULTS...] --as OWNER [--lock LOCK] [--approve | --reject | --accept-observed IDS]

For an owner in stoic.segments (beside LOCK): what waits for OWNER's decision in the segments
it holds, and nothing else. CHANGE lines are the changes since LOCK the gate refuses to any
relock but OWNER's, VALUE lines each checked value of OWNER's tests that moved, DISPUTE lines
the tests of OWNER's that RESULTS dispute, with what each expects now, and WRONG lines those
that passed with other values than their spec's. The last line says what to do. Exit 0 when
nothing waits, 1 otherwise. Without an option it writes nothing.

OPTIONS:
    --lock <PATH>             the lock [default: stoic.lock]
    --as <OWNER>              the owner [default: $STOIC_AGENT]; it must hold a segment
    --approve                 relock OWNER's pending changes as they stand: the relock stoic
                              lock --as OWNER makes of what LOCK covers, which refuses any
                              change to what another agent holds
    --reject                  write nothing; say what to revert and which tests stand
    --accept-observed <IDS>   rewrite each test's checked values in its spec to the values
                              RESULTS' pass lines observed (IDs joined by commas, or the option
                              given again), keeping the file formatted, then relock as
                              --approve does. It refuses, writing nothing, a value it can't
                              name unambiguously, a test that isn't OWNER's, and, unless
                              --approve is given too, any other change in OWNER's segments
    -h, --help                print this help
";

const BRIEF_HELP: &str = "\
stoic brief PATH... [--format prose|json] [--lock PATH] [--against REF | --no-against]
            [--role implementer|owner] [--as NAME]

Print instructions for an AI coding agent for the files (or every .stoic file under the
folders): the contract, the spec, the tests to implement and the exact command that
verifies them. With --as NAME and stoic.segments beside the lock, the contract also says
which elements NAME owns and which it must not change.

OPTIONS:
    -f, --format <FORMAT>   prose (Markdown) or json (the same, structured, for tooling)
                            [default: prose]
    --lock <PATH>           the lock its verify command names [default: stoic.lock, or with
                            none here, the stoic.lock nearest above every file given]
    --against <REF>         the git REF whose lock its verify command trusts [default:
                            origin/main, when the files are in a git repository that has it]
    --no-against            leave --against out of its verify command, which then checks
                            the working copy's lock
    --role <ROLE>           implementer (the default): never edit the spec or the lock, and
                            report `dispute ID: why` for a test that looks wrong; owner:
                            change the spec first, review the drift, relock, and say which
                            checked values changed
    --as <NAME>             the agent the brief is for [default: $STOIC_AGENT]
    -h, --help              print this help
";

const HARNESS_HELP: &str = "\
stoic harness --lang node|python|sh [--out PATH]

Print a results reporter for the tests, in their language: observe(ID, VALUE) and
observe(ID, LABEL, VALUE) append `pass ID = VALUE` and `pass ID LABEL = VALUE`, VALUE in
Stoic's value notation (see docs/REFERENCE.md), and passed, failed, skipped and dispute append
the other results. A value it can't write faithfully (undefined, NaN, -0, a Date, Map or
class instance) is an error, never a lossy line. Each line is appended in one write, so
tests in parallel processes can share the file: results.txt, or $STOIC_RESULTS. No
reporter empties it, so delete it before each run, as stoic verify does when it runs the
tests itself.

Put the node reporter where node's test runner won't run it as a test file: not under a
test/ folder and not named *.test.*, *-test.*, *_test.*, test-*.* or test.*. Next to the
spec is a good place (--out stoic-results.cjs); --out warns about a path it would run.

OPTIONS:
    --lang <LANG>   node (CommonJS: keep it as a .cjs file), python (a module) or sh (a file
                    to source; there VALUE is written as given, and observe_text quotes text)
    --out <PATH>    write it to PATH instead of stdout (making its folders as needed)
    -h, --help      print this help
";

const FMT_HELP: &str = "\
stoic fmt [--check] PATH...
stoic fmt [--check] -

Rewrite the files (or every .stoic file under the folders) in place in the canonical
layout; `-` formats stdin to stdout. A file with syntax errors is left unchanged. A tag
wider than 100 columns gets one attribute per line, and a field still too wide one rule
or example per line.

OPTIONS:
    --check      write nothing; list the files that would change, exit 1 if any would
    -h, --help   print this help
";

const INIT_HELP: &str = "\
stoic init [DIR] [--force]

Start a project in DIR [default: .]: an example spec, .gitattributes, a CODEOWNERS
example and a CI workflow. Existing files are skipped unless --force.

OPTIONS:
    --force      overwrite files that already exist
    -h, --help   print this help
";

const GUIDE_HELP: &str = "\
stoic guide [--skill]

Print the guide to writing a spec (docs/WRITING.md; docs/REFERENCE.md has the whole language).

OPTIONS:
    --skill      print the agent skill instead: the SKILL.md stoic gate installs, for
                 an agent tool that loads Agent Skills from elsewhere (its reference,
                 references/WRITING.md, is this guide)
    -h, --help   print this help
";

const LSP_HELP: &str = "\
stoic lsp [--stdio]

Run the language server on stdio.

OPTIONS:
    --stdio      accepted for editors that pass it; stdio is the only transport
    -h, --help   print this help
";

const HELP_HELP: &str = "\
stoic help [COMMAND]

Print the usage of every command, or just COMMAND's usage and options.

OPTIONS:
    -h, --help   print this help
";

/// A subcommand, or compiling (`stoic [PATH...]`): how messages name it, what
/// its `--help` prints, what runs it, and the options it takes.
struct Cmd {
    name: &'static str,
    help: &'static str,
    run: fn(Opts) -> ExitCode,
    /// Every option it takes but `--help`, which every command takes.
    options: &'static [&'static str],
    /// The values its `--format` takes, when it takes `--format`.
    formats: &'static [&'static str],
}

/// `stoic [PATH...]`: what runs when the first argument names no command.
const COMPILE: Cmd = Cmd {
    name: "stoic [PATH...]",
    help: USAGE,
    run: compile,
    options: &["--format"],
    formats: &["prose", "spec", "json"],
};

/// What `tests` and `brief` print: their own text (prose), or JSON.
const PROSE_OR_JSON: &[&str] = &["prose", "json"];

const COMMANDS: &[Cmd] = &[
    Cmd {
        name: "stoic tests",
        help: TESTS_HELP,
        run: tests,
        options: &["--format"],
        formats: PROSE_OR_JSON,
    },
    Cmd {
        name: "stoic lock",
        help: LOCK_HELP,
        run: lock_cmd,
        options: &["--lock", "--force-unlock", "--per-test", "--as"],
        formats: &[],
    },
    Cmd {
        name: "stoic verify",
        help: VERIFY_HELP,
        run: verify,
        options: &[
            "--run",
            "--lock",
            "--strict",
            "--against",
            "--no-against",
            "--coverage",
            "--watch",
            "--per-test",
            "--as",
        ],
        formats: &[],
    },
    Cmd {
        name: "stoic check",
        help: CHECK_HELP,
        run: check,
        options: &["--lock"],
        formats: &[],
    },
    Cmd {
        name: "stoic gate",
        help: GATE_HELP,
        run: gate_cmd,
        options: &[
            "--lock",
            "--against",
            "--results",
            "--staged",
            "--hook",
            "--refactor",
            "--install",
            "--force",
            "--format",
        ],
        formats: PROSE_OR_JSON,
    },
    Cmd {
        name: "stoic segments",
        help: SEGMENTS_HELP,
        run: segments_cmd,
        options: &["--lock"],
        formats: &[],
    },
    Cmd {
        name: "stoic claim",
        help: CLAIM_HELP,
        run: claim_cmd,
        options: &["--lock", "--as", "--ttl", "--take-over"],
        formats: &[],
    },
    Cmd {
        name: "stoic release",
        help: RELEASE_HELP,
        run: release_cmd,
        options: &["--lock", "--as"],
        formats: &[],
    },
    Cmd {
        name: "stoic review",
        help: REVIEW_HELP,
        run: review_cmd,
        options: &[
            "--lock",
            "--as",
            "--approve",
            "--reject",
            "--accept-observed",
        ],
        formats: &[],
    },
    Cmd {
        name: "stoic merge-lock",
        help: MERGE_LOCK_HELP,
        run: merge_lock_cmd,
        options: &["--check", "--install", "--lock"],
        formats: &[],
    },
    Cmd {
        name: "stoic brief",
        help: BRIEF_HELP,
        run: brief,
        options: &[
            "--format",
            "--lock",
            "--against",
            "--no-against",
            "--role",
            "--as",
        ],
        formats: PROSE_OR_JSON,
    },
    Cmd {
        name: "stoic harness",
        help: HARNESS_HELP,
        run: harness,
        options: &["--lang", "--out"],
        formats: &[],
    },
    Cmd {
        name: "stoic fmt",
        help: FMT_HELP,
        run: fmt_cmd,
        options: &["--check"],
        formats: &[],
    },
    Cmd {
        name: "stoic init",
        help: INIT_HELP,
        run: init_cmd,
        options: &["--force"],
        formats: &[],
    },
    Cmd {
        name: "stoic guide",
        help: GUIDE_HELP,
        run: guide,
        options: &["--skill"],
        formats: &[],
    },
    Cmd {
        name: "stoic lsp",
        help: LSP_HELP,
        run: lsp,
        // Editors' LSP clients pass --stdio by convention; stdio is the only
        // transport, so it's accepted and changes nothing.
        options: &["--stdio"],
        formats: &[],
    },
    Cmd {
        name: "stoic help",
        help: HELP_HELP,
        run: help,
        options: &[],
        formats: &[],
    },
];

/// The command `word` names (`lock` for `stoic lock`).
fn command(word: &str) -> Option<&'static Cmd> {
    COMMANDS
        .iter()
        .find(|c| c.name.strip_prefix("stoic ") == Some(word))
}

/// Exit status when stdout is closed early (`stoic tests | head -1`): what a
/// shell reports for a process killed by SIGPIPE. Never 0, so a closed pipe
/// can't turn a failing `stoic verify` into a pass.
const BROKEN_PIPE_EXIT: i32 = 128 + 13;

/// Leave quietly when stdout is closed early instead of panicking with
/// "failed printing to stdout". Any other panic is reported as before.
fn quiet_on_broken_pipe() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("");
        // Windows says "The pipe is being closed. (os error 232)" (or "has
        // been ended", 109) where Unix says "Broken pipe".
        if msg.contains("failed printing to stdout")
            && ["Broken pipe", "(os error 232)", "(os error 109)"]
                .iter()
                .any(|m| msg.contains(m))
        {
            std::process::exit(BROKEN_PIPE_EXIT);
        }
        default(info);
    }));
}

fn main() -> ExitCode {
    quiet_on_broken_pipe();
    stoic::program::pin_git_env();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(args.first().map(String::as_str), Some("--version" | "-V")) {
        println!("stoic {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    match args.first().and_then(|a| command(a)) {
        Some(cmd) => run(&args[1..], cmd),
        None => match args.first().filter(|w| mistyped_command(w)) {
            // `stoic lokc .` would otherwise compile `lokc` (no such file) and `.`.
            Some(word) => usage_error(USAGE, &unknown_command(word)),
            None => run(&args, &COMPILE),
        },
    }
}

/// Whether `word`, first on the command line and no command, is one
/// mistyped: no option, no path on disk, and nothing a path has (`.`, `/`).
fn mistyped_command(word: &str) -> bool {
    !word.is_empty()
        && !word.starts_with('-')
        && !word.contains(['.', '/', '\\'])
        && !Path::new(word).exists()
}

/// `unknown command `W``, then the command nearest `word` within two
/// edits, or else every command.
fn unknown_command(word: &str) -> String {
    let nearest = COMMANDS
        .iter()
        .filter_map(|c| c.name.strip_prefix("stoic "))
        .map(|name| (edit_distance(word, name), name))
        .filter(|(d, _)| *d <= 2)
        .min_by_key(|(d, _)| *d);
    if let Some((_, name)) = nearest {
        return format!("unknown command `{word}`; did you mean `stoic {name}`?");
    }
    let words: Vec<&str> = COMMANDS
        .iter()
        .filter_map(|c| c.name.strip_prefix("stoic "))
        .collect();
    let (last, rest) = words.split_last().expect("commands");
    format!(
        "unknown command `{word}`; the commands are {} and {last}",
        rest.join(", ")
    )
}

/// Levenshtein distance between `a` and `b`, by character.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// Parsed command-line options shared by the subcommands.
#[derive(Default)]
struct Opts {
    positional: Vec<String>,
    format: Option<Format>,
    json: bool,
    lock: Option<PathBuf>,
    strict: bool,
    against: Option<String>,
    /// `--no-against`: `verify` checks the working copy's lock, as it does
    /// without `--against` (said explicitly); `brief`'s verify command leaves
    /// `--against` out, so it does the same.
    no_against: bool,
    watch: bool,
    /// `verify --per-test`, `lock --per-test`: never group changed tests
    /// by target.
    per_test: bool,
    /// `--run CMD`: the test command `verify` runs itself.
    run_cmd: Option<String>,
    /// `verify --coverage FILE`, each time it's given: LCOV reports.
    coverage: Vec<String>,
    /// `fmt --check`: report files that would change, write nothing.
    check: bool,
    /// `init --force`: overwrite files that already exist; `gate --install
    /// --force`: replace a skill folder stoic didn't write as it is.
    force: bool,
    /// `guide --skill`: print the agent skill.
    skill: bool,
    /// `merge-lock --install`: set up git's merge driver.
    install: bool,
    /// `--force-unlock`: `lock` may remove an old guard it can't check.
    force_unlock: bool,
    /// `brief --role`: who the agent is.
    role: stoic::brief::Role,
    /// `harness --lang`, `harness --out`.
    lang: Option<String>,
    out: Option<PathBuf>,
    /// `--as NAME`, or else `STOIC_AGENT`, for the commands taking `--as`:
    /// the agent running it (see `stoic::segments`).
    agent: Option<String>,
    /// Whether `agent` was given with `--as` (not from the environment).
    agent_given: bool,
    /// `claim --ttl`, in seconds.
    ttl: Option<u64>,
    /// `claim --take-over`.
    take_over: bool,
    /// `review --approve`, `review --reject`.
    approve: bool,
    reject: bool,
    /// `review --accept-observed ID[,ID...]`, each time it's given.
    accept: Vec<String>,
    /// `gate --results PATH`: where a failing locked test is read from.
    results: Option<PathBuf>,
    /// `gate --staged`: check what git has staged.
    staged: bool,
    /// `gate --hook TOOL`: read TOOL's hook event on stdin.
    hook: Option<String>,
    /// `gate --refactor WHY`.
    refactor: Option<String>,
    /// What a usage error prints after itself: the command's help.
    help: &'static str,
}

/// What `--as` takes.
const AGENT_NAME: &str = "an agent name of letters, digits, -, _ and .";

fn run(args: &[String], cmd: &Cmd) -> ExitCode {
    let mut o = Opts {
        help: cmd.help,
        ..Opts::default()
    };
    // Every option given, by its long name, in order; checked once all are read.
    let mut given: Vec<&'static str> = Vec::new();
    let mut format: Option<String> = None;
    let mut role: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let name = match a.as_str() {
            "-h" | "--help" => {
                print!("{}", cmd.help);
                return ExitCode::SUCCESS;
            }
            "-f" | "--format" => match it.next() {
                Some(v) => {
                    format = Some(v.clone());
                    "--format"
                }
                None => return usage_error(cmd.help, "--format needs a value"),
            },
            _ if a.starts_with("--format=") => {
                format = Some(a["--format=".len()..].to_string());
                "--format"
            }
            "--lock" => match it.next() {
                Some(v) => {
                    o.lock = Some(PathBuf::from(v));
                    "--lock"
                }
                None => return usage_error(cmd.help, "--lock needs a path"),
            },
            "--strict" => set(&mut o.strict, "--strict"),
            "--stdio" => "--stdio",
            "--check" => set(&mut o.check, "--check"),
            "--force" => set(&mut o.force, "--force"),
            "--skill" => set(&mut o.skill, "--skill"),
            "--install" => set(&mut o.install, "--install"),
            "--watch" => set(&mut o.watch, "--watch"),
            "--per-test" => set(&mut o.per_test, "--per-test"),
            "--force-unlock" => set(&mut o.force_unlock, "--force-unlock"),
            "--staged" => set(&mut o.staged, "--staged"),
            "--results" => match it.next() {
                Some(v) => {
                    o.results = Some(PathBuf::from(v));
                    "--results"
                }
                None => return usage_error(cmd.help, "--results needs a path"),
            },
            "--hook" => match it.next() {
                Some(v) => {
                    o.hook = Some(v.clone());
                    "--hook"
                }
                None => {
                    return usage_error(
                        cmd.help,
                        &format!("--hook needs a tool: {}", or_list(stoic::hooks::TOOLS)),
                    );
                }
            },
            "--refactor" => match it.next().filter(|v| !v.trim().is_empty()) {
                Some(v) => {
                    o.refactor = Some(v.trim().to_string());
                    "--refactor"
                }
                None => {
                    return usage_error(
                        cmd.help,
                        "--refactor needs WHY: what the ticket changes, if not behaviour",
                    );
                }
            },
            "--no-against" => set(&mut o.no_against, "--no-against"),
            "--take-over" => set(&mut o.take_over, "--take-over"),
            "--approve" => set(&mut o.approve, "--approve"),
            "--reject" => set(&mut o.reject, "--reject"),
            "--accept-observed" => {
                let ids: Vec<String> = it
                    .next()
                    .filter(|v| !v.starts_with('-'))
                    .map(|v| {
                        v.split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if ids.is_empty() {
                    return usage_error(cmd.help, "--accept-observed needs a test ID");
                }
                o.accept.extend(ids);
                "--accept-observed"
            }
            "--ttl" => match it.next().and_then(|v| stoic::claims::parse_duration(v)) {
                Some(secs) => {
                    o.ttl = Some(secs);
                    "--ttl"
                }
                None => {
                    return usage_error(
                        cmd.help,
                        "--ttl needs a duration like 30m, 2h or 1d, at most 36500d",
                    );
                }
            },
            "--run" => match it.next() {
                Some(v) => {
                    o.run_cmd = Some(v.clone());
                    "--run"
                }
                None => {
                    return usage_error(cmd.help, "--run needs a command, like --run \"npm test\"");
                }
            },
            "--coverage" => match it.next() {
                Some(v) => {
                    o.coverage.push(v.clone());
                    "--coverage"
                }
                None => {
                    return usage_error(cmd.help, "--coverage needs the path of an LCOV report");
                }
            },
            "--against" => match it.next() {
                Some(v) => {
                    o.against = Some(v.clone());
                    "--against"
                }
                None => return usage_error(cmd.help, "--against needs a git ref"),
            },
            "--lang" => match it.next() {
                Some(v) => {
                    o.lang = Some(v.clone());
                    "--lang"
                }
                None => return usage_error(cmd.help, "--lang needs node, python or sh"),
            },
            "--out" => match it.next() {
                Some(v) => {
                    o.out = Some(PathBuf::from(v));
                    "--out"
                }
                None => return usage_error(cmd.help, "--out needs a path"),
            },
            "--role" => match it.next() {
                Some(v) => {
                    role = Some(v.clone());
                    "--role"
                }
                None => return usage_error(cmd.help, "--role needs implementer or owner"),
            },
            "--as" => match it.next() {
                Some(v) if stoic::segments::valid_name(v) => {
                    o.agent = Some(v.clone());
                    o.agent_given = true;
                    "--as"
                }
                _ => return usage_error(cmd.help, &format!("--as needs {AGENT_NAME}")),
            },
            _ if a.starts_with('-') && a != "-" => {
                return usage_error(cmd.help, &format!("unknown option `{a}`"));
            }
            _ => {
                o.positional.push(a.clone());
                continue;
            }
        };
        given.push(name);
    }
    // An option the command doesn't take is a mistake, never silently ignored.
    if let Some(opt) = given.iter().find(|g| !cmd.options.contains(g)) {
        let takes = if cmd.options.is_empty() {
            "no options".to_string()
        } else {
            cmd.options.join(", ")
        };
        return usage_error(
            cmd.help,
            &format!("{} doesn't take {opt}; it takes {takes}", cmd.name),
        );
    }
    match role.as_deref() {
        None | Some("implementer") => {}
        Some("owner") => o.role = stoic::brief::Role::Owner,
        Some(v) => {
            return usage_error(
                cmd.help,
                &format!("unknown role `{v}` (expected implementer or owner)"),
            );
        }
    }
    // An orchestrator names each agent once, in its environment.
    if cmd.options.contains(&"--as") && o.agent.is_none() {
        match std::env::var("STOIC_AGENT") {
            Ok(v) if v.is_empty() => {}
            Ok(v) if stoic::segments::valid_name(&v) => o.agent = Some(v),
            Ok(_) => {
                return usage_error(cmd.help, &format!("STOIC_AGENT isn't {AGENT_NAME}"));
            }
            Err(_) => {}
        }
    }
    if o.against.is_some() && o.no_against {
        return usage_error(cmd.help, "--against and --no-against contradict each other");
    }
    if let Some(v) = format {
        let takes = or_list(cmd.formats);
        match v.parse::<Format>() {
            Ok(f) if cmd.formats.contains(&v.as_str()) => {
                o.format = Some(f);
                o.json = f == Format::Json;
            }
            Ok(_) => {
                return usage_error(
                    cmd.help,
                    &format!(
                        "{} doesn't take --format {v}; it takes --format {takes}",
                        cmd.name
                    ),
                );
            }
            Err(_) => {
                return usage_error(
                    cmd.help,
                    &format!("unknown format `{v}` (expected {takes})"),
                );
            }
        }
    }
    (cmd.run)(o)
}

/// A flag given: set it, and name it.
fn set(flag: &mut bool, name: &'static str) -> &'static str {
    *flag = true;
    name
}

/// `a`, `a or b`, `a, b or c`.
fn or_list(words: &[&str]) -> String {
    match words.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// Bad arguments: the error, then `help` (the command's own, or the usage).
fn usage_error(help: &str, msg: &str) -> ExitCode {
    eprintln!("error: {msg}\n\n{help}");
    ExitCode::from(2)
}

fn print_diagnostics(path: &Path, diags: &[Diagnostic]) {
    let src = std::fs::read_to_string(path).unwrap_or_default();
    let index = LineIndex::new(&src);
    for d in diags {
        eprint!("{}", index.render(&path.display().to_string(), d));
    }
}

/// The `.stoic` files named by the positional arguments, folders expanded.
/// `None` after printing the error.
fn inputs(o: &Opts) -> Option<Vec<PathBuf>> {
    let given: Vec<PathBuf> = o.positional.iter().map(PathBuf::from).collect();
    match lock::collect_stoic_files(&given) {
        Ok(files) => Some(files),
        Err(e) => {
            eprintln!("error: {e}");
            None
        }
    }
}

// ---------------------------------------------------------------- harness

/// `stoic harness --lang LANG [--out PATH]`: the reporter, printed or written.
fn harness(o: Opts) -> ExitCode {
    if !o.positional.is_empty() {
        return usage_error(o.help, "stoic harness takes no arguments");
    }
    let langs = or_list(stoic::harness::LANGS);
    let Some(lang) = o.lang.as_deref() else {
        return usage_error(o.help, &format!("stoic harness needs --lang {langs}"));
    };
    let Some(text) = stoic::harness::reporter(lang) else {
        return usage_error(
            o.help,
            &format!("unknown language `{lang}` (expected {langs})"),
        );
    };
    match &o.out {
        None => print!("{text}"),
        Some(path) => {
            // The folders on the way to PATH are made as needed.
            let made = match path.parent().filter(|d| !d.as_os_str().is_empty()) {
                Some(dir) => std::fs::create_dir_all(dir),
                None => Ok(()),
            };
            if let Err(e) = made.and_then(|()| std::fs::write(path, text)) {
                eprintln!("error: writing {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
            println!("wrote {}", path.display());
            if lang == "node" && stoic::harness::node_runs_as_test(path) {
                eprintln!("{}", stoic::harness::node_test_warning(path));
            }
        }
    }
    ExitCode::SUCCESS
}

// ---------------------------------------------------------------- guide, lsp, help

fn guide(o: Opts) -> ExitCode {
    if !o.positional.is_empty() {
        return usage_error(o.help, "stoic guide takes no arguments");
    }
    if o.skill {
        print!("{}", stoic::skill::skill_md());
    } else {
        print!("{}", stoic::GUIDE);
    }
    ExitCode::SUCCESS
}

fn lsp(o: Opts) -> ExitCode {
    if !o.positional.is_empty() {
        return usage_error(o.help, "stoic lsp takes no arguments");
    }
    match stoic::lsp::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("stoic lsp: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `stoic help [COMMAND]`: the usage, or what `stoic COMMAND --help` prints.
fn help(o: Opts) -> ExitCode {
    match o.positional.as_slice() {
        [] => print!("{USAGE}"),
        [word] => match command(word) {
            Some(cmd) => print!("{}", cmd.help),
            None => return usage_error(USAGE, &unknown_command(word)),
        },
        _ => return usage_error(USAGE, "stoic help takes at most one command"),
    }
    ExitCode::SUCCESS
}

// ---------------------------------------------------------------- compile

fn compile(o: Opts) -> ExitCode {
    if o.positional.len() > 1 && o.positional.iter().any(|p| p == "-") {
        return usage_error(
            o.help,
            "`stoic -` compiles stdin alone; give files separately",
        );
    }
    // Several files, or a folder of them: each in turn, framed.
    if o.positional.len() > 1 || o.positional.iter().any(|p| Path::new(p).is_dir()) {
        return compile_each(&o);
    }
    let file = o.positional.first().map(String::as_str);
    // A bare `stoic` typed at a prompt would wait silently for a spec on
    // the terminal: say how to use it instead (`stoic -` still reads one).
    if file.is_none() && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let (name, src) = match file {
        None | Some("-") => {
            let mut s = String::new();
            if let Err(e) = std::io::stdin().read_to_string(&mut s) {
                eprintln!("error: reading stdin: {e}");
                return ExitCode::FAILURE;
            }
            ("<stdin>".to_string(), s)
        }
        Some(path) => match std::fs::read_to_string(path) {
            Ok(s) => (path.to_string(), s),
            Err(e) => {
                eprintln!("error: reading {path}: {e}");
                return ExitCode::FAILURE;
            }
        },
    };
    let origin = file.filter(|f| *f != "-").map(Path::new);
    let out = compile_in(&src, o.format.unwrap_or(Format::Prose), origin, &FsLoader);
    let index = LineIndex::new(&src);
    for d in &out.diagnostics {
        eprint!("{}", index.render(&name, d));
    }
    match out.text {
        Some(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        None => ExitCode::FAILURE,
    }
}

/// `stoic PATH...` with several files or a folder: each file compiled on
/// its own, in order. Prose and spec put `==> PATH <==` before each output,
/// with a blank line between; json prints one array of `{ file, spec }`.
/// A file with errors is left out of stdout (its diagnostics are on
/// stderr, as each file's are) and makes the exit 1.
fn compile_each(o: &Opts) -> ExitCode {
    let Some(files) = inputs(o) else {
        return ExitCode::FAILURE;
    };
    let format = o.format.unwrap_or(Format::Prose);
    let mut failed = false;
    let mut json = Vec::new();
    let mut first = true;
    // Each file compiles as on its own, but a file several reach (through
    // `->` or `=file.name`) is analyzed once.
    let session = stoic::resolve::Session::per_file(&FsLoader);
    for path in &files {
        let name = path.display().to_string();
        let src = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: reading {name}: {e}");
                failed = true;
                continue;
            }
        };
        if format == Format::Json {
            // The model as a JSON value directly: what reading back the
            // text `-f json` renders for it would give (nothing in it is a
            // float, so no number changes on the way).
            let (diagnostics, checked) = stoic::diagnose_on(&src, Some(path), &session);
            let index = LineIndex::new(&src);
            for d in &diagnostics {
                eprint!("{}", index.render(&name, d));
            }
            if diagnostics
                .iter()
                .any(|d| d.level == stoic::span::Level::Error)
            {
                failed = true;
                continue;
            }
            let model = stoic::sema::Output {
                elements: &checked.elements,
                comments: &checked.notes,
            };
            let spec = serde_json::to_value(&model).expect("IR serializes");
            json.push(serde_json::json!({ "file": name, "spec": spec }));
            continue;
        }
        let out = stoic::compile_on(&src, format, Some(path), &session);
        let index = LineIndex::new(&src);
        for d in &out.diagnostics {
            eprint!("{}", index.render(&name, d));
        }
        let Some(text) = out.text else {
            failed = true;
            continue;
        };
        if !first {
            println!();
        }
        first = false;
        println!("==> {name} <==");
        print!("{text}");
    }
    if format == Format::Json {
        println!("{}", serde_json::to_string_pretty(&json).expect("json"));
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Many lines for stdout, printed a few kilobytes at a time rather than
/// one write per line (stdout is line-buffered, even into a pipe). The
/// bytes are the same, and a failed write fails as `println!`'s does.
/// Only for runs of lines with nothing printed to stderr between them.
#[derive(Default)]
struct Lines(String);

impl Lines {
    fn line(&mut self, line: std::fmt::Arguments) {
        use std::fmt::Write;
        let _ = self.0.write_fmt(line);
        self.0.push('\n');
        if self.0.len() >= 1 << 15 {
            self.flush();
        }
    }

    fn flush(&mut self) {
        print!("{}", self.0);
        self.0.clear();
    }
}

// ---------------------------------------------------------------- tests

/// `1 test`, `0 tests`, `3 tests`.
fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

fn tests(o: Opts) -> ExitCode {
    if o.positional.is_empty() {
        return usage_error(
            o.help,
            "stoic tests needs at least one .stoic file or folder",
        );
    }
    let Some(files) = inputs(&o) else {
        return ExitCode::FAILURE;
    };
    let mut all = Vec::new();
    let mut failed = false;
    // One session for every file, as `stoic lock` does: a file reached from
    // several (through `->` or `=file.name`) is loaded and parsed once.
    let session = stoic::resolve::Session::new(&FsLoader);
    for path in &files {
        match lock::snapshot_in(path, &session) {
            Ok(s) => all.push((path.display().to_string(), s.tests)),
            Err(d) => {
                print_diagnostics(path, &d);
                failed = true;
            }
        }
    }
    if failed {
        return ExitCode::FAILURE;
    }
    if o.json {
        let out: Vec<_> = all
            .iter()
            .flat_map(|(f, ts)| {
                ts.iter().map(move |t| {
                    let mut v = serde_json::json!({ "file": f, "id": t.id, "summary": t.summary });
                    if !t.checks.is_empty() {
                        v["checks"] = serde_json::json!(t.checks);
                    }
                    v
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&out).expect("json"));
        return ExitCode::SUCCESS;
    }
    let total: usize = all.iter().map(|(_, t)| t.len()).sum();
    println!(
        "{}. Implement each one, and report each result as `pass ID`, `fail ID: why` or `skip ID: why`, one per line.",
        count(total, "test")
    );
    if all
        .iter()
        .any(|(_, ts)| ts.iter().any(|t| !t.checks.is_empty()))
    {
        println!("{}", stoic::brief::CHECKED_NOTE);
    }
    println!();
    let mut out = Lines::default();
    for (f, ts) in &all {
        out.line(format_args!("{f}"));
        // Padded by display columns, not bytes or characters, so `日本`
        // (two wide characters) lines up with `abcd`.
        let width = |id: &str| stoic::width::display_width(id);
        let widest = ts.iter().map(|t| width(&t.id)).max().unwrap_or(0);
        for t in ts {
            let pad = " ".repeat(widest - width(&t.id));
            out.line(format_args!("  {}{pad}  {}", t.id, t.summary));
        }
    }
    out.flush();
    ExitCode::SUCCESS
}

// ---------------------------------------------------------------- lock

fn lock_path(o: &Opts) -> PathBuf {
    o.lock
        .clone()
        .unwrap_or_else(|| PathBuf::from("stoic.lock"))
}

fn lock_dir(lock: &Path) -> PathBuf {
    lock.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The folder `lock` is written into is there, or why it can't be.
fn lock_folder_exists(lock: &Path) -> Result<(), String> {
    let dir = lock_dir(lock);
    let cant = format!(
        "can't write {}: its folder {}",
        lock.display(),
        dir.display()
    );
    match std::fs::metadata(&dir) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(format!("{cant} isn't a folder")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("{cant} doesn't exist (create it first)"))
        }
        Err(e) => Err(format!("{cant} can't be read ({e})")),
    }
}

/// Say which temporary files killed runs left were removed.
fn report_leftovers(removed: &[PathBuf]) {
    if !removed.is_empty() {
        let names: Vec<String> = removed
            .iter()
            .map(|p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        eprintln!(
            "note: removed {} temporary file(s) left by killed runs: {}",
            removed.len(),
            names.join(", ")
        );
    }
}

/// `stoic merge-lock`: merge two locks (git's merge driver), check the
/// merge once the specs are merged, or install the driver (see
/// `stoic::merge`).
fn merge_lock_cmd(o: Opts) -> ExitCode {
    let p = &o.positional;
    let code = if o.check && o.install {
        return usage_error(o.help, "--check and --install contradict each other");
    } else if o.check {
        let sides = match p.as_slice() {
            [] => None,
            [ours, theirs] => Some((ours.as_str(), theirs.as_str())),
            _ => {
                return usage_error(
                    o.help,
                    "stoic merge-lock --check takes two sides (OURS THEIRS) or none",
                );
            }
        };
        stoic::merge::check_cmd(sides, &lock_path(&o))
    } else if o.install {
        if !p.is_empty() {
            return usage_error(o.help, "stoic merge-lock --install takes no arguments");
        }
        stoic::merge::install_cmd(&lock_path(&o))
    } else if o.lock.is_some() {
        return usage_error(
            o.help,
            "stoic merge-lock takes --lock only with --check or --install (give PATH after THEIRS)",
        );
    } else {
        match p.as_slice() {
            [base, ours, theirs, rest @ ..] if rest.len() <= 1 => stoic::merge::merge_cmd(
                Path::new(base),
                Path::new(ours),
                Path::new(theirs),
                rest.first().map(Path::new),
            ),
            _ => {
                return usage_error(
                    o.help,
                    "stoic merge-lock needs BASE, OURS and THEIRS (three locks), and at most PATH \
                     after them",
                );
            }
        }
    };
    ExitCode::from(code)
}

fn lock_cmd(o: Opts) -> ExitCode {
    if o.positional.is_empty() {
        return usage_error(
            o.help,
            "stoic lock needs at least one .stoic file or folder",
        );
    }
    let path = lock_path(&o);
    if let Err(e) = lock_folder_exists(&path) {
        eprintln!("error: {e}; nothing was locked");
        return ExitCode::FAILURE;
    }
    // Who holds what, read before anything is compiled. A stoic.segments
    // with problems gates no less than a sound one: every lock refuses it
    // (its names are checked once the specs are compiled, below).
    let seg_path = stoic::segments::path_for(&path);
    let early = match stoic::segments::load(&path, None) {
        Ok(s) => s,
        Err(problems) => return refuse_segments(&seg_path, problems),
    };
    let scoped = match (&o.agent, &early) {
        (None, _) => None,
        (Some(agent), Some(segs)) => Some((agent.clone(), segs.clone())),
        // Nothing to gate: a plain relock, said.
        (Some(agent), None) => {
            eprintln!(
                "note: there is no {} beside {}, so --as {agent} changes nothing",
                stoic::segments::FILE_NAME,
                path.display()
            );
            None
        }
    };
    // What killed runs left, cleared whether or not this run's specs
    // compile (unless another run holds the guard).
    let swept = lock::sweep(&path, o.force_unlock);
    if let Some(n) = &swept.note {
        eprintln!("note: {n}");
    }
    report_leftovers(&swept.removed);
    let Some(files) = inputs(&o) else {
        return ExitCode::FAILURE;
    };
    // What the lock says before compiling: if it says something else by the
    // time this run writes, another run relocked meanwhile.
    let read_before = std::fs::read_to_string(&path).ok();
    // Compiled without the guard, which is held only while the old lock is
    // read and the new one written (see `lock::replace`).
    let given: Vec<PathBuf> = o.positional.iter().map(PathBuf::from).collect();
    let roots = match stoic::coverage::roots_of(&given, &lock_dir(&path)) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}; nothing was locked");
            return ExitCode::FAILURE;
        }
    };
    let built = match lock::build_with_targets(&files, &lock_dir(&path), &FsLoader) {
        Ok(b) => b,
        Err(e) => {
            report_build_error(e, "nothing was locked");
            return ExitCode::FAILURE;
        }
    };
    let lock::Built {
        mut lock,
        targets,
        lines,
        def_lines,
        warnings,
    } = built;
    // What verify can't enforce is locked anyway, but said: `stoic verify
    // --strict` fails on each.
    for (file, d) in &warnings {
        print_diagnostics(file, d);
    }
    // So are paths some platform can't check out.
    let paths: Vec<&str> = lock.files.iter().map(|f| f.path.as_str()).collect();
    for w in lock::unportable(&paths) {
        eprintln!("warning: {w}");
    }
    lock.roots = roots;
    let before: Option<Lock> = read_before
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());
    let known = |lock: &Lock| {
        let locks: Vec<&Lock> = std::iter::once(lock).chain(before.as_ref()).collect();
        stoic::segments::Known::of(&locks)
    };
    // Every relock is gated by who holds what (see `segments::relock`),
    // and a stoic.segments naming what no locked file defines is refused.
    let segs = if seg_path.exists() {
        match stoic::segments::load(&path, Some(&known(&lock))) {
            Ok(s) => s,
            Err(problems) => return refuse_segments(&seg_path, problems),
        }
    } else {
        None
    };
    let agent = scoped.as_ref().map(|(a, _)| a.as_str());
    let test_lines: Vec<usize> = lines.iter().map(|l| l.test).collect();
    let fresh = stoic::segments::Fresh {
        lock: &lock,
        def_lines: &def_lines,
        test_lines: &test_lines,
    };
    let mut written: Option<stoic::segments::Relocked> = None;
    // The lock as read before compiling, when it still says the same: what
    // parsing it again would give.
    let as_before = |text: &str| {
        before
            .as_ref()
            .filter(|_| read_before.as_deref() == Some(text))
    };
    let made = lock::replace_with(&path, read_before.as_deref(), o.force_unlock, |prev| {
        let old: Option<Lock> = match (prev, agent) {
            (None, _) => None,
            (Some(prev), _) if as_before(prev).is_some() => as_before(prev).cloned(),
            (Some(prev), Some(_)) => {
                Some(serde_json::from_str(prev).map_err(|e| Scoped::Bad(e.to_string()))?)
            }
            // A relock without --as replaces a lock it can't read.
            (Some(prev), None) => serde_json::from_str(prev).ok(),
        };
        let out = match (&old, &segs) {
            // A first lock: nothing locked to change.
            (None, _) => stoic::segments::Relocked {
                lock: lock.clone(),
                open: Vec::new(),
                gated: false,
            },
            (Some(old), Some(segs)) => match stoic::segments::relock(old, &fresh, segs, agent) {
                Ok(r) => r,
                Err(refusal) => return Err(Scoped::Refused(Box::new(old.clone()), refusal)),
            },
            // No segments: everything is open, and no claim fences it.
            (Some(_), None) => stoic::segments::Relocked {
                lock: lock.clone(),
                open: Vec::new(),
                gated: false,
            },
        };
        let json = serde_json::to_string_pretty(&out.lock).expect("json") + "\n";
        written = Some(out);
        Ok(json)
    });
    let replaced =
        match made {
            Err(e) => Err(e),
            Ok(Ok(r)) => {
                let w = written.expect("written when made");
                let last = scoped.as_ref().zip(segs.as_ref()).filter(|_| w.gated).map(
                    |((agent, _), segs)| {
                        stoic::segments::relocked_line(
                            segs,
                            agent,
                            &w.open,
                            &path.display().to_string(),
                        )
                    },
                );
                lock = w.lock;
                Ok((r, last))
            }
            Ok(Err((why, r))) => {
                report_guard(&r, &swept);
                let p = path.display().to_string();
                match why {
                    Scoped::Bad(e) => {
                        eprintln!("error: {p} isn't a valid lock: {e}; nothing was locked")
                    }
                    Scoped::Refused(old, stoic::segments::Refusal::Paths) => eprintln!(
                        "error: this relock covers other files than {p} does; relock the \
                     same ones: {} --as {}; nothing was locked",
                        stoic::coverage::relock_command(&old, &path),
                        agent.unwrap_or_default()
                    ),
                    Scoped::Refused(_, refusal) => {
                        let segs = segs.as_ref().expect("refused by segments");
                        // Refused without --as: said, so an agent that
                        // forgot --as learns how an owner relocks.
                        if agent.is_none()
                            && matches!(refusal, stoic::segments::Refusal::Owned { .. })
                        {
                            eprintln!(
                                "warning: {} gives segments owners; a relock without --as may \
                                 change only what no one owns, and an owner relocks its own \
                                 with --as NAME",
                                stoic::segments::path_for(&path).display()
                            );
                        }
                        for l in stoic::segments::refusal_lines(&refusal, segs, agent, &p) {
                            eprintln!("{l}");
                        }
                    }
                }
                return ExitCode::FAILURE;
            }
        };
    let (replaced, last) = match replaced {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    report_guard(&replaced, &swept);
    if replaced.changed_meanwhile {
        eprintln!(
            "note: {} changed while this run was compiling; relocked on top of it \
             (the changes below are against the lock it replaced)",
            path.display()
        );
    }
    // Compared with the lock actually replaced, not the one read before
    // compiling, so a relock in between shows up in the diff.
    let previous: Option<Lock> = match replaced.previous.as_deref() {
        Some(s) if as_before(s).is_some() => before,
        Some(s) => serde_json::from_str(s).ok(),
        None => None,
    };
    println!(
        "locked {} from {} file(s) into {}",
        count(lock.tests.len(), "test"),
        lock.files.len(),
        path.display()
    );
    if let Some(prev) = previous {
        // A test whose own text changed on a line of its own; tests that
        // changed only through what they test, by target (see `lock::relock`).
        let relock = lock::relock(&lock::diff(&prev, &lock), &lock, &targets, o.per_test);
        for line in &relock.lines {
            println!("  {line}");
        }
        // Each expected value that moved, so the relock can't change one
        // quietly (a hand-edited lock's values, put back, show here too).
        let dir = lock_dir(&path);
        for mut v in lock::relock_values(&prev, &lock, &lines) {
            v.file = lock::shown_path(&dir, &v.file);
            println!("  value {v}");
        }
        if let Some(summary) = relock.summary() {
            println!("  {summary}");
        }
    }
    if let Some(last) = last {
        println!("{last}");
    }
    ExitCode::SUCCESS
}

/// Say why building a lock failed, each error ending `; NOTHING` (what
/// the command didn't do: `nothing was locked`).
fn report_build_error(e: lock::BuildError, nothing: &str) {
    match e {
        lock::BuildError::Compile(file, d) => {
            print_diagnostics(&file, &d);
            eprintln!("error: {} doesn't compile; {nothing}", file.display());
        }
        lock::BuildError::Duplicate(d) => eprintln!("error: {d}; {nothing}"),
        lock::BuildError::Names(clashes) => {
            for c in &clashes {
                eprintln!("error: {c}");
            }
            eprintln!(
                "error: {} name(s) defined in more than one file; {nothing}",
                clashes.len()
            );
        }
        lock::BuildError::Path(_, e) => eprintln!("error: {e}; {nothing}"),
    }
}

/// Why a relock wrote nothing, found under the guard.
enum Scoped {
    /// The lock isn't JSON a lock reads from.
    Bad(String),
    /// See `stoic::segments::Refusal`; with the lock it compared with.
    Refused(Box<Lock>, stoic::segments::Refusal),
}

/// What the guard said while replacing the lock: a stale guard taken
/// over (unless the sweep said so already), and temporary files removed.
fn report_guard(replaced: &lock::Replaced, swept: &lock::Swept) {
    if let Some(n) = replaced
        .note
        .as_ref()
        .filter(|n| Some(*n) != swept.note.as_ref())
    {
        eprintln!("note: {n}");
    }
    report_leftovers(&replaced.removed);
}

/// Refuse a lock because the stoic.segments at `seg_path` has `problems`:
/// each, then the one thing to do.
fn refuse_segments(seg_path: &Path, problems: Vec<String>) -> ExitCode {
    for p in problems {
        eprintln!("error: {p}");
    }
    eprintln!(
        "error: {} has problems; fix the lines above, then relock; nothing was locked",
        seg_path.display()
    );
    ExitCode::FAILURE
}

// ---------------------------------------------------------------- segments

/// `stoic segments [--lock LOCK]`: who owns what, from the lock alone.
fn segments_cmd(o: Opts) -> ExitCode {
    if !o.positional.is_empty() {
        return usage_error(o.help, "stoic segments takes no arguments");
    }
    let path = lock_path(&o);
    // Who holds what, as git says, read while the lock is.
    let claims = stoic::segments::path_for(&path)
        .exists()
        .then(|| claims_ahead(&path));
    let lock = match trusted_lock(&o, &path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    if !stoic::segments::path_for(&path).exists() {
        eprintln!(
            "error: there is no {} beside {}; write one, `segment: element names` per line",
            stoic::segments::FILE_NAME,
            path.display()
        );
        return ExitCode::FAILURE;
    }
    if lock.defs.is_empty() && !lock.files.is_empty() {
        eprintln!(
            "error: {} records no definitions (it was written before segments); relock it \
             first: {}",
            path.display(),
            stoic::coverage::relock_command(&lock, &path)
        );
        return ExitCode::FAILURE;
    }
    let known = stoic::segments::Known::of(&[&lock]);
    let loaded = match claims {
        Some(ahead) => stoic::segments::load_with(&path, Some(&known), || ahead.wait()),
        None => stoic::segments::load(&path, Some(&known)),
    };
    let segs = match loaded {
        Ok(Some(s)) => s,
        Ok(None) => stoic::segments::Segments::default(),
        Err(problems) => {
            for p in problems {
                eprintln!("error: {p}");
            }
            return ExitCode::FAILURE;
        }
    };
    for line in stoic::segments::listing(&lock, &segs) {
        println!("{line}");
    }
    ExitCode::SUCCESS
}

// ---------------------------------------------------------------- claims

/// The segments named, once each, and the agent: what `stoic claim` and
/// `stoic release` need, or the usage error.
fn claim_args(o: &Opts, what: &str) -> Result<(Vec<String>, String), ExitCode> {
    if o.positional.is_empty() {
        return Err(usage_error(
            o.help,
            &format!("stoic {what} needs at least one segment"),
        ));
    }
    let Some(agent) = o.agent.clone() else {
        return Err(usage_error(
            o.help,
            &format!(
                "stoic {what} needs --as NAME (or STOIC_AGENT): the agent that holds the claim"
            ),
        ));
    };
    let mut segments: Vec<String> = Vec::new();
    for s in &o.positional {
        if !segments.contains(s) {
            segments.push(s.clone());
        }
    }
    Ok((segments, agent))
}

/// Why a claim or release stored nothing, printed, then `nothing was
/// VERB`.
fn claims_failed(failed: stoic::claims::Failed<Vec<String>>, verb: &str) -> ExitCode {
    match failed {
        stoic::claims::Failed::Refused(lines) => {
            for l in lines {
                eprintln!("{l}");
            }
            eprintln!("nothing was {verb}");
        }
        stoic::claims::Failed::Raced => eprintln!(
            "error: {} changed twice while this ran (other claims landing at once); run it \
             again; nothing was {verb}",
            stoic::claims::BRANCH
        ),
        stoic::claims::Failed::Git(e) => eprintln!("error: {e}; nothing was {verb}"),
    }
    ExitCode::FAILURE
}

/// The error for a lock folder outside git, where no claims can live.
fn no_git(dir: &Path, verb: &str) -> ExitCode {
    eprintln!(
        "error: claims live on the {} branch of a git repository, and {} isn't in one; \
         nothing was {verb}",
        stoic::claims::BRANCH,
        dir.display()
    );
    ExitCode::FAILURE
}

/// `stoic claim SEGMENT... --as NAME`: claim segments on the claims
/// branch, all or none, never waiting.
fn claim_cmd(o: Opts) -> ExitCode {
    let (wanted, agent) = match claim_args(&o, "claim") {
        Ok(a) => a,
        Err(code) => return code,
    };
    let path = lock_path(&o);
    let dir = lock_dir(&path);
    let segs = match stoic::segments::load(&path, None) {
        Ok(Some(s)) => s,
        Ok(None) => {
            eprintln!(
                "error: stoic claim needs {} beside {}, naming the segments; nothing was claimed",
                stoic::segments::FILE_NAME,
                path.display()
            );
            return ExitCode::FAILURE;
        }
        Err(problems) => {
            for p in problems {
                eprintln!("error: {p}");
            }
            eprintln!(
                "error: {} has problems; nothing was claimed",
                stoic::segments::path_for(&path).display()
            );
            return ExitCode::FAILURE;
        }
    };
    for w in &wanted {
        match segs.list.iter().find(|s| &s.name == w) {
            None => {
                let names: Vec<&str> = segs.list.iter().map(|s| s.name.as_str()).collect();
                eprintln!(
                    "error: {} has no segment `{w}` (segments: {}); nothing was claimed",
                    stoic::segments::FILE_NAME,
                    stoic::segments::and_list(&names)
                );
                return ExitCode::FAILURE;
            }
            Some(s) => {
                if let Some(owner) = s.owner.as_deref().filter(|o| *o != agent) {
                    eprintln!(
                        "error: {w} is owned by {owner} in {}; only {owner} may claim it; \
                         nothing was claimed",
                        stoic::segments::FILE_NAME
                    );
                    return ExitCode::FAILURE;
                }
            }
        }
    }
    if !stoic::claims::in_git(&dir) {
        return no_git(&dir, "claimed");
    }
    let ttl = o.ttl.unwrap_or(2 * 3600);
    let made = stoic::claims::change(&dir, &agent, |board| {
        let now = stoic::claims::now();
        let (claimed, until) = (
            stoic::claims::format_time(now),
            stoic::claims::format_time(now.saturating_add(ttl)),
        );
        let token = board.seq + 1;
        let mut new = board.clone();
        let mut issued = false;
        let mut lines = Vec::new();
        for w in &wanted {
            let claim = stoic::claims::Claim {
                segment: w.clone(),
                holder: agent.clone(),
                token,
                claimed: claimed.clone(),
                expires: until.clone(),
            };
            match board.claims.get(w) {
                // A renewal keeps its token.
                Some(c) if c.holder == agent => {
                    lines.push(format!(
                        "renewed {w} as {agent}: claim {}, until {until}",
                        c.token
                    ));
                    new.claims.insert(
                        w.clone(),
                        stoic::claims::Claim {
                            token: c.token,
                            ..claim
                        },
                    );
                }
                Some(c) if !c.expired(now) => {
                    let mut out = Vec::new();
                    if o.take_over {
                        out.push(format!(
                            "error: {w} is claimed by {} (claim {}) until {}; it can be taken \
                             over only once it expires.",
                            c.holder, c.token, c.expires
                        ));
                    } else {
                        let elements = segs
                            .list
                            .iter()
                            .find(|s| &s.name == w)
                            .map(|s| s.elements.join(", "))
                            .unwrap_or_default();
                        out.push(format!(
                            "error: {w} is claimed by {} (claim {}, until {}). Don't edit {w}'s \
                             elements ({elements}) or their tests.",
                            c.holder, c.token, c.expires
                        ));
                    }
                    out.push(format!(
                        "Next: stop and report \"{w} is held by {} (claim {})\".",
                        c.holder, c.token
                    ));
                    return Err(out);
                }
                Some(c) if !o.take_over => {
                    // The command as it can be run from here: with the lock it was given.
                    let lock_arg = if path == Path::new("stoic.lock") {
                        String::new()
                    } else {
                        format!(" --lock {}", stoic::lock::slashed(&path))
                    };
                    return Err(vec![format!(
                        "error: {w} is claimed by {} (claim {}), which expired at {}; a \
                         coordinator may take it over: stoic claim {w} --as {agent} --take-over\
                         {lock_arg} ({}'s relocks of {w} then fail verify as STALE)",
                        c.holder, c.token, c.expires, c.holder
                    )]);
                }
                Some(c) => {
                    issued = true;
                    lines.push(format!(
                        "took over {w} from {} (claim {}) as {agent}: claim {token}, until {until}",
                        c.holder, c.token
                    ));
                    new.claims.insert(w.clone(), claim);
                }
                None => {
                    issued = true;
                    lines.push(format!(
                        "claimed {w} as {agent}: claim {token}, until {until}"
                    ));
                    new.claims.insert(w.clone(), claim);
                }
            }
        }
        if issued {
            new.seq = token;
        }
        let message = format!("claim {} as {agent}", wanted.join(", "));
        Ok((new, message, lines))
    });
    match made {
        Ok(lines) => {
            for l in lines {
                println!("{l}");
            }
            ExitCode::SUCCESS
        }
        Err(failed) => claims_failed(failed, "claimed"),
    }
}

/// `stoic release SEGMENT... --as NAME`: end NAME's claims, all or none.
fn release_cmd(o: Opts) -> ExitCode {
    let (wanted, agent) = match claim_args(&o, "release") {
        Ok(a) => a,
        Err(code) => return code,
    };
    let dir = lock_dir(&lock_path(&o));
    if !stoic::claims::in_git(&dir) {
        return no_git(&dir, "released");
    }
    let made = stoic::claims::change(&dir, &agent, |board| {
        let mut new = board.clone();
        let mut lines = Vec::new();
        for w in &wanted {
            match board.claims.get(w) {
                None => {
                    return Err(vec![format!(
                        "error: {w} isn't claimed; nothing was released"
                    )]);
                }
                Some(c) if c.holder != agent => {
                    return Err(vec![format!(
                        "error: {w} is held by {} (claim {}), not {agent}; nothing was released",
                        c.holder, c.token
                    )]);
                }
                Some(c) => {
                    lines.push(format!("released {w} (claim {}) as {agent}", c.token));
                    new.claims.remove(w);
                }
            }
        }
        Ok((
            new,
            format!("release {} as {agent}", wanted.join(", ")),
            lines,
        ))
    });
    match made {
        Ok(lines) => {
            for l in lines {
                println!("{l}");
            }
            ExitCode::SUCCESS
        }
        Err(stoic::claims::Failed::Refused(lines)) => {
            for l in lines {
                eprintln!("{l}");
            }
            ExitCode::FAILURE
        }
        Err(failed) => claims_failed(failed, "released"),
    }
}

// ---------------------------------------------------------------- review

/// `stoic review [RESULTS...] --as OWNER`: what waits for OWNER in the
/// segments it holds, and settling it: `--approve` (OWNER's relock),
/// `--accept-observed` (the observed values into the spec, then that
/// relock) or `--reject` (what to revert). It acts only as OWNER: its
/// relock is `stoic lock --as OWNER`'s, which the gate refuses any change
/// to what another agent holds (see `stoic::review`).
fn review_cmd(o: Opts) -> ExitCode {
    // It compiles what the lock covers; a spec given is a mistake.
    if let Some(spec) = o.positional.iter().find(|p| p.ends_with(".stoic")) {
        return usage_error(
            o.help,
            &format!(
                "stoic review takes results files, not specs ({spec}): it reviews what the lock \
                 covers"
            ),
        );
    }
    let Some(owner) = o.agent.clone() else {
        return usage_error(
            o.help,
            "stoic review needs --as OWNER, the owner whose segments it reviews",
        );
    };
    if o.reject && (o.approve || !o.accept.is_empty()) {
        return usage_error(
            o.help,
            "--reject contradicts --approve and --accept-observed",
        );
    }
    if !o.accept.is_empty() && o.positional.is_empty() {
        return usage_error(
            o.help,
            "--accept-observed needs RESULTS, the results that observed the values",
        );
    }
    let path = lock_path(&o);
    let old = match trusted_lock(&o, &path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let seg_path = stoic::segments::path_for(&path);
    let no_segments = || {
        eprintln!(
            "error: there is no {} beside {}, so no one owns anything to review",
            stoic::segments::FILE_NAME,
            path.display()
        );
        ExitCode::FAILURE
    };
    if !seg_path.exists() {
        return no_segments();
    }
    let mut cases = Vec::new();
    for r in &o.positional {
        let bytes = match std::fs::read(r) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("error: reading {r}: {e}");
                return ExitCode::FAILURE;
            }
        };
        match stoic::results::parse_bytes(&bytes) {
            Ok(c) => cases.extend(c),
            Err(e) => {
                eprintln!("error: {r}: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    // What the lock covers, compiled as a relock would.
    let given: Vec<PathBuf> = stoic::coverage::relock_paths(&old, &path)
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let files = match lock::collect_stoic_files(&given) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let built = match lock::build_with_targets(&files, &lock_dir(&path), &FsLoader) {
        Ok(b) => b,
        Err(e) => {
            report_build_error(e, "nothing was reviewed");
            return ExitCode::FAILURE;
        }
    };
    let known = stoic::segments::Known::of(&[&built.lock, &old]);
    let segs = match stoic::segments::load(&path, Some(&known)) {
        Ok(Some(s)) => s,
        Ok(None) => return no_segments(),
        Err(problems) => {
            for p in problems {
                eprintln!("error: {p}");
            }
            eprintln!(
                "error: {} has problems; fix the lines above, then review",
                seg_path.display()
            );
            return ExitCode::FAILURE;
        }
    };
    if segs.owned_by(&owner).is_empty() {
        eprintln!(
            "error: {owner} holds no segment in {}, so nothing is {owner}'s to review",
            seg_path.display()
        );
        return ExitCode::FAILURE;
    }
    let pending = stoic::review::pending(&old, &built, &segs, &owner, &cases);
    let r = Review {
        o: &o,
        owner: &owner,
        path: &path,
        old: &old,
        pending: &pending,
    };
    if !o.accept.is_empty() {
        return r.accept(&built, &segs, &cases);
    }
    if o.reject && !pending.is_empty() {
        return r.reject();
    }
    if o.approve && pending.changed() {
        return r.approve(None);
    }
    r.list(&segs)
}

/// One run of `stoic review`, once it knows what waits.
struct Review<'a> {
    o: &'a Opts,
    owner: &'a str,
    /// The lock, as given.
    path: &'a Path,
    old: &'a Lock,
    pending: &'a stoic::review::Pending,
}

impl Review<'_> {
    /// `stoic review` again, as the next line names it: with its RESULTS,
    /// `--lock` when given, and `--as`.
    fn command(&self) -> String {
        let mut parts = vec!["stoic review".to_string()];
        parts.extend(self.o.positional.iter().cloned());
        if let Some(l) = &self.o.lock {
            parts.push(format!("--lock {}", stoic::lock::slashed(l)));
        }
        parts.push(format!("--as {}", self.owner));
        parts.join(" ")
    }

    /// What waits, one line each, and what to do.
    fn list(&self, segs: &stoic::segments::Segments) -> ExitCode {
        let (p, owner) = (self.pending, self.owner);
        for c in &p.changes {
            println!("CHANGE   {c}");
        }
        for v in &p.values {
            println!("VALUE    {v}");
        }
        for d in &p.disputes {
            let why = d.said.first().map_or("", String::as_str);
            println!("DISPUTE  {}: {why}  ({}; {})", d.id, d.expects, d.at);
        }
        for w in &p.wrong {
            for l in &w.said {
                println!("WRONG    {l}  ({})", w.at);
            }
        }
        if p.is_empty() {
            let mine: Vec<&str> = segs
                .owned_by(owner)
                .iter()
                .map(|s| s.name.as_str())
                .collect();
            let which = match mine.as_slice() {
                [one] => format!("segment {one}"),
                many => format!("segments {}", stoic::segments::and_list(many)),
            };
            println!("next: nothing waits for {owner}'s review ({which}).");
            return ExitCode::SUCCESS;
        }
        let mut choices = Vec::new();
        if p.changed() || !p.disputes.is_empty() {
            let mut c = "--approve to relock them as they stand".to_string();
            if !p.disputes.is_empty() {
                c.push_str(" (edit a disputed test first to settle it)");
            }
            choices.push(c);
        }
        if !p.wrong.is_empty() {
            let ids: Vec<&str> = p.wrong.iter().map(|w| w.id.as_str()).collect();
            choices.push(format!(
                "--accept-observed {} to take the observed values into the spec and relock",
                ids.join(",")
            ));
        }
        choices.push("--reject to say what stands and what to revert".to_string());
        println!(
            "next: {} above, in {owner}'s segments. Decide as {owner}, running {} with: {}.",
            p.counts(),
            self.command(),
            choices.join("; ")
        );
        ExitCode::FAILURE
    }

    /// Relock as the owner: `stoic lock PATHS --as OWNER`, over what the
    /// lock covers, so the gate is the one every relock has. When it is
    /// refused, `undo` (each file and its text before) is written back.
    fn approve(&self, undo: Option<&[(PathBuf, String)]>) -> ExitCode {
        let as_owner = Opts {
            positional: stoic::coverage::relock_paths(self.old, self.path),
            lock: self.o.lock.clone(),
            agent: Some(self.owner.to_string()),
            agent_given: true,
            help: LOCK_HELP,
            ..Opts::default()
        };
        let code = lock_cmd(as_owner);
        if code == ExitCode::SUCCESS {
            let results = match self.o.positional.as_slice() {
                [] => "RESULTS".to_string(),
                given => given.join(" "),
            };
            let lock = self
                .o
                .lock
                .as_ref()
                .map(|l| format!(" --lock {}", stoic::lock::slashed(l)))
                .unwrap_or_default();
            println!(
                "next: approved as {}; rerun the tests, then stoic verify {results}{lock}.",
                self.owner
            );
            return code;
        }
        let undone = match undo {
            Some(files) => {
                for (file, text) in files {
                    if let Err(e) = lock::write_atomic(file, text) {
                        eprintln!("error: putting back {}: {e}", file.display());
                    }
                }
                ", and the spec edits were undone"
            }
            None => "",
        };
        println!(
            "next: nothing was locked{undone}: what the lines above name isn't {}'s to \
             approve; ask its owner, then run this again.",
            self.owner
        );
        ExitCode::FAILURE
    }

    /// What to revert, and which tests stand; nothing written.
    fn reject(&self) -> ExitCode {
        let p = self.pending;
        let one_line = |v: &str| v.split_whitespace().collect::<Vec<_>>().join(" ");
        for c in &p.changes {
            println!("REVERT   {c}");
        }
        for v in &p.values {
            match &v.old {
                Some(old) => println!(
                    "REVERT   {}: put back {} ({}:{})",
                    v.name,
                    one_line(old),
                    v.file,
                    v.line
                ),
                None => println!("REVERT   {}: drop it ({}:{})", v.name, v.file, v.line),
            }
        }
        for w in p.disputes.iter().chain(&p.wrong) {
            println!(
                "KEEP     {}: it stands as locked ({}; {})",
                w.id, w.locked, w.at
            );
        }
        let mut parts = Vec::new();
        if p.changed() {
            parts.push(format!(
                "revert each REVERT line to what {} locked",
                self.path.display()
            ));
        }
        if !p.disputes.is_empty() || !p.wrong.is_empty() {
            parts.push("fix the code so each KEEP test passes as it stands".to_string());
        }
        println!(
            "next: rejected as {}; nothing was locked. Tell the implementer to {}.",
            self.owner,
            parts.join(", and to ")
        );
        ExitCode::SUCCESS
    }

    /// Take the observed values of the tests `--accept-observed` names into
    /// their specs, then relock as the owner; refused whole, writing
    /// nothing, when a value can't be named unambiguously, a test isn't
    /// the owner's, or (without `--approve`) something else of the owner's
    /// changed.
    fn accept(
        &self,
        built: &lock::Built,
        segs: &stoic::segments::Segments,
        cases: &[lock::Case],
    ) -> ExitCode {
        let lock_name = self.path.display().to_string();
        let mut ids: Vec<&str> = Vec::new();
        for id in &self.o.accept {
            if !ids.contains(&id.as_str()) {
                ids.push(id);
            }
        }
        let mut errors = Vec::new();
        let mut accepted = Vec::new();
        for id in ids {
            match stoic::review::accept(self.old, built, segs, self.owner, cases, id, &lock_name) {
                Ok(a) => accepted.push(a),
                Err(e) => errors.push(e),
            }
        }
        // Each file to write: its path, its text before, and after.
        let dir = lock_dir(self.path);
        let mut files: Vec<(PathBuf, String, String)> = Vec::new();
        let sound = errors.is_empty();
        for a in accepted.iter_mut().filter(|_| sound) {
            let file = dir.join(&a.file);
            let i = match files.iter().position(|f| f.0 == file) {
                Some(i) => i,
                None => match std::fs::read_to_string(&file) {
                    Ok(text) => {
                        files.push((file.clone(), text.clone(), text));
                        files.len() - 1
                    }
                    Err(e) => {
                        errors.push(format!("reading {}: {e}", file.display()));
                        continue;
                    }
                },
            };
            match stoic::review::rewrite(&files[i].2, &a.id, &a.values) {
                Ok(done) => {
                    files[i].2 = done.text;
                    // Where each value is now, the file formatted.
                    for (c, line) in a.changes.iter_mut().zip(done.lines) {
                        c.line = line;
                    }
                }
                Err(stoic::review::Unwritable::NotItsOwn(label)) => errors.push(format!(
                    "`{}`'s value{} isn't written in its own element in {}, so it can't be \
                     rewritten unambiguously; edit it by hand",
                    a.id,
                    label.map(|l| format!(" `{l}`")).unwrap_or_default(),
                    a.file
                )),
                Err(stoic::review::Unwritable::Unreadable) => errors.push(format!(
                    "`{}` can't be rewritten in {}: it doesn't read back as the observed \
                     values; edit it by hand",
                    a.id, a.file
                )),
            }
        }
        if !errors.is_empty() {
            for e in &errors {
                eprintln!("error: {e}");
            }
            println!(
                "next: nothing was changed: settle each error above in the spec by hand, then \
                 run this with --approve instead."
            );
            return ExitCode::FAILURE;
        }
        // Accepting values approves the tests accepted, changed only
        // through what they test; anything else of the owner's needs
        // --approve too.
        if !self.o.approve {
            let theirs: Vec<String> = accepted
                .iter()
                .filter(|a| a.own_as_locked)
                .map(|a| format!("~ test `{}` (", a.id))
                .collect();
            let other: Vec<&String> = self
                .pending
                .changes
                .iter()
                .filter(|c| !theirs.iter().any(|t| c.starts_with(t.as_str())))
                .collect();
            if !other.is_empty() {
                eprintln!(
                    "error: {}'s segments have other changes since {lock_name}, which \
                     --accept-observed alone doesn't approve:",
                    self.owner
                );
                for c in other {
                    eprintln!("  {c}");
                }
                println!(
                    "next: nothing was changed: review the changes above, then add --approve \
                     to approve them with the observed values, or run with --reject."
                );
                return ExitCode::FAILURE;
            }
        }
        let mut undo: Vec<(PathBuf, String)> = Vec::new();
        for (file, before, after) in &files {
            if let Err(e) = lock::write_atomic(file, after) {
                eprintln!("error: writing {}: {e}", file.display());
                for (f, text) in &undo {
                    let _ = lock::write_atomic(f, text);
                }
                println!("next: nothing was changed: fix the error above, then run this again.");
                return ExitCode::FAILURE;
            }
            undo.push((file.clone(), before.clone()));
        }
        for a in &accepted {
            for c in &a.changes {
                println!("accepted {c}");
            }
        }
        self.approve(Some(&undo))
    }
}

// ---------------------------------------------------------------- verify

/// The lock to verify against: the working copy's, or with `--against REF`
/// the one committed in REF.
fn trusted_lock(o: &Opts, path: &Path) -> Result<Lock, String> {
    let (text, origin) = match &o.against {
        Some(r) => (
            lock::lock_at_ref(path, r)?,
            format!("{} in {r}", path.display()),
        ),
        None => (
            std::fs::read_to_string(path).map_err(|e| {
                format!("reading {}: {e} ({})", path.display(), missing_lock_hint(o))
            })?,
            path.display().to_string(),
        ),
    };
    serde_json::from_str(&text).map_err(|e| format!("{origin} isn't a valid lock: {e}"))
}

/// What to do about a missing lock: with no `--lock` given, the lock of
/// each folder just below (`spec/stoic.lock`), else create one.
fn missing_lock_hint(o: &Opts) -> String {
    let mut below: Vec<PathBuf> = Vec::new();
    if o.lock.is_none() {
        for entry in std::fs::read_dir(".").into_iter().flatten().flatten() {
            let name = entry.file_name();
            let hidden = name.to_string_lossy().starts_with('.');
            let lock = Path::new(&name).join("stoic.lock");
            if !hidden && entry.path().is_dir() && lock.is_file() {
                below.push(lock);
            }
        }
    }
    below.sort();
    match below.as_slice() {
        [] => "create it with `stoic lock FILE...`".to_string(),
        [one] => format!(
            "no --lock was given, and {0} exists: add --lock {0}",
            one.display()
        ),
        many => format!(
            "no --lock was given; add --lock with one of {}",
            many.iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn verify(o: Opts) -> ExitCode {
    if o.positional.is_empty() {
        return usage_error(o.help, "stoic verify needs at least one results file");
    }
    if !o.coverage.is_empty() && o.against.is_none() {
        return usage_error(
            o.help,
            "--coverage needs --against REF: it checks each line changed since REF (--against HEAD for changes not yet committed)",
        );
    }
    if !o.watch {
        return if verify_once(&o) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    loop {
        // Stamp before running, so a change made during the run isn't missed.
        let paths = watched(&o);
        let before = lock::stamps(&paths);
        println!("──────── stoic verify");
        verify_once(&o);
        println!(
            "watching {} file(s) for changes; Ctrl-C to stop",
            paths.len()
        );
        while !lock::changed_since(&paths, &before) {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}

/// What `--watch` polls: the results files, the lock, and every file it
/// locks. With `--run`, not the results: the run rewrites them itself, which
/// would trigger another run forever.
fn watched(o: &Opts) -> Vec<PathBuf> {
    let path = lock_path(o);
    let mut paths: Vec<PathBuf> = if o.run_cmd.is_some() {
        Vec::new()
    } else {
        o.positional
            .iter()
            .chain(&o.coverage)
            .map(PathBuf::from)
            .collect()
    };
    paths.push(path.clone());
    if let Ok(lock) = trusted_lock(o, &path) {
        let dir = lock_dir(&path);
        paths.extend(lock.files.iter().map(|f| dir.join(&f.path)));
    }
    paths
}

/// `--run`: delete the results files so only this run's output can count,
/// run the test command through the shell, then insist it wrote every one.
/// The command's exit code is reported but doesn't decide anything: failing
/// tests usually exit non-zero, and the results file says which ones failed.
fn run_tests(cmd: &str, results: &[String], coverage: &[String]) -> bool {
    for r in results.iter().chain(coverage) {
        match std::fs::remove_file(r) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                eprintln!("error: removing the old {r}: {e}");
                return false;
            }
        }
    }
    // One results file: tell the reporters where it is, by absolute path, so
    // `verify out/results-a.txt --run CMD` gets their lines even when CMD
    // changes folder.
    let results_at = match results {
        [r] => {
            let path = Path::new(r);
            Some(if path.is_absolute() {
                path.to_path_buf()
            } else {
                std::env::current_dir().map_or_else(|_| path.to_path_buf(), |d| d.join(path))
            })
        }
        _ => None,
    };
    let command = |sh: &std::ffi::OsStr| {
        let mut command = shell(sh, cmd);
        if let Some(abs) = &results_at {
            command.env("STOIC_RESULTS", abs);
        }
        command
    };
    let status = stoic::program::run(SHELL, command, std::process::Command::status);
    match status {
        Ok(s) if !s.success() => eprintln!("note: `{cmd}` exited with {s}"),
        Ok(_) => {}
        Err(e) => {
            eprintln!("error: running `{cmd}`: {e}");
            return false;
        }
    }
    let missing: Vec<&str> = results
        .iter()
        .filter(|r| !Path::new(r).exists())
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        eprintln!(
            "error: `{cmd}` didn't write {}; the tests must write their results there (`stoic harness --lang node|python|sh` prints a reporter that does)",
            missing.join(", ")
        );
        println!("\nNOT verified: no fresh results");
        return false;
    }
    let missing: Vec<&str> = coverage
        .iter()
        .filter(|r| !Path::new(r).exists())
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        eprintln!(
            "error: `{cmd}` didn't write {}; the tests must write their coverage there, in LCOV (stoic help verify says how for each test runner)",
            missing.join(", ")
        );
        println!("\nNOT verified: no fresh coverage");
        return false;
    }
    true
}

/// The platform's shell, by name.
const SHELL: &str = if cfg!(windows) { "cmd" } else { "sh" };

/// `cmd` run by the platform's shell (`program`, which is [`SHELL`] or
/// where PATH has it): `sh -c CMD`, or on Windows `cmd /S /C "CMD"`,
/// passed verbatim. Rust's usual argument quoting escapes inner quotes as
/// `\"`, which cmd.exe doesn't understand, so `--run "npm test -- --grep
/// \"a b\""` would arrive mangled; with `/S`, cmd strips just the outer
/// pair of quotes and runs the rest as written.
fn shell(program: &std::ffi::OsStr, cmd: &str) -> std::process::Command {
    let mut c = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.raw_arg(format!("/S /C \"{cmd}\""));
    }
    #[cfg(not(windows))]
    c.args(["-c", cmd]);
    c
}

/// The git reads a verify run needs once it has compiled, begun before.
struct VerifyAhead {
    /// For [`load_segments`], when there is a stoic.segments.
    claims: Option<ClaimsAhead>,
    /// With `--against REF`: stoic.segments as REF has it, with the claims.
    ref_segs: Option<stoic::par::Pending<Option<stoic::segments::Segments>>>,
}

impl VerifyAhead {
    fn start(o: &Opts, path: &Path) -> VerifyAhead {
        let ref_segs = o.against.clone().map(|r| {
            let path = path.to_path_buf();
            stoic::par::Pending::start(move || stoic::segments::load_at_ref(&path, &r))
        });
        VerifyAhead {
            claims: stoic::segments::path_for(path)
                .exists()
                .then(|| claims_ahead(path)),
            ref_segs,
        }
    }
}

/// One verification run, printed. `true` when verified.
fn verify_once(o: &Opts) -> bool {
    let path = lock_path(o);
    // What git says that nothing here changes, asked now; with --run,
    // after the run, which might.
    let mut ahead = o.run_cmd.is_none().then(|| VerifyAhead::start(o, &path));
    let lock = match trusted_lock(o, &path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: {e}");
            return false;
        }
    };
    if let Some(cmd) = &o.run_cmd
        && !run_tests(cmd, &o.positional, &o.coverage)
    {
        return false;
    }
    let ahead = ahead.take().unwrap_or_else(|| VerifyAhead::start(o, &path));
    let mut cases = Vec::new();
    for r in &o.positional {
        // Bytes, not text: a line that isn't UTF-8 is reported by number.
        let bytes = match std::fs::read(r) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("error: reading {r}: {e}");
                return false;
            }
        };
        // Fail closed: a results file that can't be fully read proves nothing.
        match stoic::results::parse_bytes(&bytes) {
            Ok(c) => cases.extend(c),
            Err(e) => {
                eprintln!("error: {r}: {e}");
                println!("\nNOT verified: {r} isn't a valid results file");
                return false;
            }
        }
    }
    let mut coverage = Vec::new();
    for c in &o.coverage {
        let text = match std::fs::read(c) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => {
                eprintln!("error: reading {c}: {e}");
                return false;
            }
        };
        match stoic::diffcov::parse(&text) {
            Ok(r) => coverage.extend(r),
            Err(e) => {
                eprintln!("error: {c}: {e}");
                println!("\nNOT verified: {c} isn't an LCOV coverage report");
                return false;
            }
        }
    }

    let (mut report, warnings, relocked) =
        lock_report(&lock, &path, &cases, o.strict, o.against.as_deref());
    let segs = load_segments(&path, &mut report, &lock, ahead.claims);
    // Against a reviewed lock, who owns what is as REF has it: a change to
    // stoic.segments since is drift, and doesn't hand anyone a segment.
    let seg_path = stoic::segments::path_for(&path);
    let ref_segs = ahead.ref_segs.and_then(stoic::par::Pending::wait);
    let mut segments_drift = false;
    if let Some(r) = &o.against {
        let then = ref_segs.clone().unwrap_or_default();
        let now = std::fs::read_to_string(&seg_path)
            .map(|t| stoic::segments::read_loosely(&t))
            .unwrap_or_default();
        let (changes, named) = stoic::segments::ownership_changes(&then, &now);
        if !changes.is_empty() {
            segments_drift = true;
            report.drift.push(format!(
                "{} changed since {r}: {}",
                seg_path.display(),
                changes.join("; ")
            ));
            report.drift_about.push(
                named
                    .into_iter()
                    .map(|e| lock::Thing::Def(String::new(), e))
                    .collect(),
            );
        }
    }
    // Against a reviewed lock: each changed segment must have been changed
    // by who holds it, its owner (by its fence) or its live claim.
    let fencing = match (&o.against, ref_segs.as_ref().or(segs.as_ref())) {
        (Some(r), Some(fence_segs)) => {
            let working: Option<Lock> = std::fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok());
            let f =
                stoic::segments::fencing(&lock, working.as_ref().unwrap_or(&lock), fence_segs, r);
            if let Some(e) = &f.error {
                report.errors.push(e.clone());
            }
            f
        }
        _ => stoic::segments::Fencing::default(),
    };
    if o.agent_given && !stoic::segments::path_for(&path).exists() {
        eprintln!(
            "note: there is no {} beside {}, so --as {} changes nothing",
            stoic::segments::FILE_NAME,
            path.display(),
            o.agent.as_deref().unwrap_or_default()
        );
    }
    let layout = stoic::segments::Layout::new(&[&report.now, &lock]);
    let whose = Whose {
        segs: segs.as_ref(),
        layout: &layout,
    };
    // Disputes first: each needs an owner's decision before anything else.
    let disputed: Vec<(&lock::LockedTest, &str)> = report
        .results
        .iter()
        .filter_map(|(t, o)| match o {
            Outcome::Disputed(why) => Some((t, why.as_str())),
            _ => None,
        })
        .collect();
    for (t, why) in &disputed {
        println!("DISPUTE  {}: {why}{}", t.id, whose.test(t));
    }
    print_findings(&report, &warnings, o.per_test, &whose);
    for (tag, line) in &fencing.lines {
        println!("{tag}    {line}");
    }
    let mut out = Lines::default();
    for (t, outcome) in &report.results {
        // Only a line that isn't a pass says whose the test is.
        let tag = || whose.test(t);
        match outcome {
            Outcome::Passed(_) => out.line(format_args!("pass     {}", t.id)),
            Outcome::Missing => {
                out.line(format_args!("MISSING  {}  ({}){}", t.id, t.summary, tag()))
            }
            Outcome::Failed(m) => {
                let first = m
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("");
                out.line(format_args!("FAILED   {}  {first}{}", t.id, tag()))
            }
            Outcome::Skipped(m) => out.line(format_args!("SKIPPED  {}  {m}{}", t.id, tag())),
            // Listed first, above.
            Outcome::Disputed(_) => {}
            Outcome::Wrong(lines) => {
                let tag = tag();
                for l in lines {
                    out.line(format_args!("WRONG    {l}{tag}"));
                }
            }
        }
    }
    out.flush();
    let mut unknown: Vec<(&str, usize)> = Vec::new();
    if o.strict {
        // Each ID once, in the order first reported, however many lines
        // reported it.
        let mut at = std::collections::HashMap::new();
        for u in &report.unknown {
            let i = *at.entry(u.as_str()).or_insert_with(|| {
                unknown.push((u, 0));
                unknown.len() - 1
            });
            unknown[i].1 += 1;
        }
        for &(u, n) in &unknown {
            match n {
                1 => println!("UNKNOWN  {u}  (not in the lock)"),
                n => println!("UNKNOWN  {u}  (not in the lock; reported {n} times)"),
            }
        }
    }
    let diff_coverage = match (&o.against, o.coverage.is_empty()) {
        (Some(r), false) => {
            let own: Vec<String> = o.positional.iter().chain(&o.coverage).cloned().collect();
            match stoic::diffcov::since(&path, r, &coverage, &own) {
                Ok(d) => {
                    print_diff_coverage(&d, r);
                    Some(d)
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    println!("\nNOT verified: the lines changed since {r} can't be read");
                    return false;
                }
            }
        }
        _ => None,
    };
    let unspecified = diff_coverage
        .as_ref()
        .map_or(0, stoic::diffcov::Outcome::unspecified);
    let unspecified_lines = diff_coverage.as_ref().map_or(0, |d| d.findings.len());
    let passed = report
        .results
        .iter()
        .filter(|(_, o)| matches!(o, Outcome::Passed(_)))
        .count();
    let ok = report.ok(o.strict) && fencing.lines.is_empty() && !(o.strict && unspecified > 0);
    // How much a pass proves, said on every verdict: checked values are
    // compared, the rest is only pass or fail.
    // With an agent named, its own tests apart from others': a failing
    // test that isn't its own is someone else's to fix.
    let split = match (&o.agent, whose.segs) {
        (Some(agent), Some(segs)) => Some(whose.split(segs, agent, &report.results)),
        _ => None,
    };
    println!(
        "\n{}: {passed}/{} locked tests passed ({}){}{}{}{}{}",
        if ok { "verified" } else { "NOT verified" },
        report.results.len(),
        report.enforced,
        match disputed.len() {
            0 => String::new(),
            n => format!(", {n} disputed (needs an owner)"),
        },
        drift_summary(&report),
        fencing_summary(&fencing),
        match (unspecified, o.strict) {
            (0, _) => String::new(),
            (n, true) => format!(", {n} changed line(s) no locked test runs"),
            (n, false) =>
                format!(", {n} changed line(s) no locked test runs (--strict fails on them)"),
        },
        split.as_ref().map(|s| s.counts.clone()).unwrap_or_default()
    );
    if !ok {
        let tally = Tally {
            dispute: disputed.len(),
            error: report.errors.len(),
            drift: report.drift_lines_about(o.per_test).len(),
            value: report.values.len(),
            stale: fencing.stale,
            scope: fencing.scope,
            outcomes: &report.results,
            unknown: unknown.len(),
            unspecified: unspecified_lines,
        };
        let action = next_action(&NextOf {
            o,
            lock: &lock,
            path: &path,
            tally: &tally,
            relocked,
            segments_drift: segments_drift.then(|| seg_path.display().to_string()),
            asks: &fencing.asks,
            stale_reports: &fencing.stale_reports,
            stale_claims: &fencing.stale_claims,
            theirs: split.and_then(|s| s.next),
        });
        println!("next: {} above. {action}", tally.counts());
    }
    ok
}

/// How many lines of each kind a verify run printed, for its next line.
struct Tally<'a> {
    dispute: usize,
    error: usize,
    drift: usize,
    value: usize,
    stale: usize,
    scope: usize,
    outcomes: &'a [(lock::LockedTest, Outcome)],
    unknown: usize,
    /// UNSPECIFIED lines (diff coverage).
    unspecified: usize,
}

impl Tally<'_> {
    /// MISSING, FAILED, SKIPPED and WRONG lines (one per wrong value).
    fn tests(&self) -> [(&'static str, usize); 4] {
        let mut n = [("MISSING", 0), ("FAILED", 0), ("SKIPPED", 0), ("WRONG", 0)];
        for (_, o) in self.outcomes {
            match o {
                Outcome::Missing => n[0].1 += 1,
                Outcome::Failed(_) => n[1].1 += 1,
                Outcome::Skipped(_) => n[2].1 += 1,
                Outcome::Wrong(lines) => n[3].1 += lines.len(),
                Outcome::Passed(_) | Outcome::Disputed(_) => {}
            }
        }
        n
    }

    /// `14 DRIFT, 5 VALUE, 2 MISSING`: each kind with lines, in the order
    /// verify prints them.
    fn counts(&self) -> String {
        let mut kinds = vec![
            ("DISPUTE", self.dispute),
            ("ERROR", self.error),
            ("DRIFT", self.drift),
            ("VALUE", self.value),
            ("STALE", self.stale),
            ("SCOPE", self.scope),
        ];
        kinds.extend(self.tests());
        kinds.push(("UNKNOWN", self.unknown));
        kinds.push(("UNSPECIFIED", self.unspecified));
        kinds
            .iter()
            .filter(|(_, n)| *n > 0)
            .map(|(k, n)| format!("{n} {k}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// What a NOT verified run's next line says to do.
struct NextOf<'a> {
    o: &'a Opts,
    /// The lock verify trusted, at `path`.
    lock: &'a Lock,
    path: &'a Path,
    tally: &'a Tally<'a>,
    /// The working copy's lock differs from `--against`'s.
    relocked: bool,
    /// With `--against`: stoic.segments (as named) differs from REF's.
    segments_drift: Option<String>,
    /// The segments changed without their owner, each with the owner.
    asks: &'a [(String, String)],
    /// What each STALE line says to report.
    stale_reports: &'a [String],
    /// Each STALE line's segment and the holder it was relocked as.
    stale_claims: &'a [(String, String)],
    /// With `--as`: the line about others' tests that don't pass.
    theirs: Option<String>,
}

/// The one thing to do after a NOT verified run, the first that applies:
/// report a claim taken over (STALE), review a change since the reviewed lock, fix errors, relock a change
/// since the lock, settle disputes, leave others' tests alone, fix the
/// failing tests, or report only locked ones.
fn next_action(n: &NextOf) -> String {
    let t = n.tally;
    let path = n.path.display();
    // A claim taken over or released: nothing this agent does makes it merge.
    if !n.stale_reports.is_empty() {
        let quoted: Vec<String> = n.stale_reports.iter().map(|r| format!("\"{r}\"")).collect();
        // The take-over that would hand the segments back, one command per holder.
        // (A STALE line is one segment's, so each segment comes once.)
        let segments: Vec<String> = n.stale_claims.iter().map(|(s, _)| s.clone()).collect();
        let mut holders: Vec<&str> = Vec::new();
        for (_, h) in n.stale_claims {
            if !holders.contains(&h.as_str()) {
                holders.push(h);
            }
        }
        let lock_arg = stoic::gate::lock_arg(n.path);
        let commands: Vec<String> = holders
            .iter()
            .map(|h| {
                let held: Vec<&str> = n
                    .stale_claims
                    .iter()
                    .filter(|(_, x)| x == h)
                    .map(|(s, _)| s.as_str())
                    .collect();
                format!(
                    "stoic claim {} --as {h} --take-over{lock_arg}",
                    held.join(" ")
                )
            })
            .collect();
        return format!(
            "Stop: a claim this was relocked under was taken over or released, so these changes \
             can't merge. Report {} and wait; don't claim it back, relock, or edit a spec or a \
             test, to make this pass. Only a coordinator hands {} back, by taking it over once \
             its claim expires: {}.",
            quoted.join(" and "),
            stoic::segments::and_list(&segments),
            commands.join(" or ")
        );
    }
    if let Some(r) = &n.o.against
        && t.drift > 0
    {
        let what = match &n.segments_drift {
            _ if n.relocked => format!("{path} changed since {r}"),
            Some(segs) if t.drift == 1 => format!("{segs} changed since {r}"),
            _ => format!("the specs changed since {path} in {r}"),
        };
        if !n.asks.is_empty() {
            return format!(
                "Stop: {what} ({} value change(s)), and this changes {}, or edit a spec or a \
                 test, to make this pass.",
                t.value,
                stoic::segments::ask(n.asks)
            );
        }
        return format!(
            "Stop: {what} ({} value change(s)); this needs review before going on. Report the \
             DRIFT and VALUE lines and wait; don't relock, or edit a spec or a test, to make \
             this pass.",
            t.value
        );
    }
    if t.error > 0 {
        return "Fix the ERROR lines first: they're in the specs or the lock, not the code."
            .to_string();
    }
    if t.drift > 0 {
        let mut relock = stoic::coverage::relock_command(n.lock, n.path);
        if let Some(agent) = &n.o.agent {
            relock.push_str(&format!(" --as {agent}"));
        }
        return format!(
            "The specs changed since {path}: review the DRIFT and VALUE lines, and relock once \
             they're intended: {relock}."
        );
    }
    if t.dispute > 0 {
        return "Each DISPUTE waits for the spec's owner to settle it: report it, and don't \
                change the test to pass."
            .to_string();
    }
    if let Some(theirs) = &n.theirs {
        return theirs.clone();
    }
    if t.tests().iter().any(|(_, k)| *k > 0) || t.stale + t.scope > 0 {
        return "Fix the code until every locked test runs under its ID, passes and reports the \
                values it checks; don't edit a spec or the lock to make this pass."
            .to_string();
    }
    if t.unspecified > 0 && n.o.strict {
        return "Specify the behaviour first: add or change a test in the spec that runs this \
                code and relock (after review), or remove the code; a test that isn't locked \
                doesn't count."
            .to_string();
    }
    "Report only locked tests: give each UNKNOWN test its locked ID, or drop it; a new test \
     needs a spec and a relock first."
        .to_string()
}

/// The UNSPECIFIED lines of diff coverage since `r`, then its summary line.
fn print_diff_coverage(d: &stoic::diffcov::Outcome, r: &str) {
    use stoic::diffcov::Finding;
    let exclude = stoic::codepaths::FILE_NAME;
    for f in &d.findings {
        match f {
            Finding::Lines { file, from, to } => {
                let at = if from == to {
                    format!("{file}:{from}")
                } else {
                    format!("{file}:{from}-{to}")
                };
                println!("UNSPECIFIED  {at}  (changed since {r}; no locked test runs it)");
            }
            Finding::Missing { file, kind } => {
                let why = match kind {
                    Some((_, true)) => ", so no locked test runs any of it".to_string(),
                    Some((ext, false)) => format!(
                        ", which has no .{ext} file: if it isn't code, exclude it in {exclude}"
                    ),
                    None => format!(": if it isn't code, exclude it in {exclude}"),
                };
                println!(
                    "UNSPECIFIED  {file}  (changed since {r}; not in the coverage report{why})"
                );
            }
        }
    }
    if d.files == 0 {
        println!("coverage: no implementation file changed since {r}");
    } else {
        println!(
            "coverage: {}/{} changed line(s) in {} implementation file(s) since {r} run by locked tests",
            d.run, d.counted, d.files
        );
    }
}

/// Whose each line of verify is: with `stoic.segments` beside the lock,
/// what it adds to a line (`  (segment billing)`); without, nothing.
struct Whose<'a> {
    segs: Option<&'a stoic::segments::Segments>,
    layout: &'a stoic::segments::Layout<'a>,
}

/// What `--as NAME` adds to verify's verdict.
struct Split {
    /// `; yours: P/N passed, others': Q/M passed`.
    counts: String,
    /// When others' tests don't all pass, the line saying not to touch them.
    next: Option<String>,
}

impl Whose<'_> {
    fn tag(&self, about: &lock::About) -> String {
        match self.segs {
            Some(segs) => format!("  {}", self.layout.suffix(segs, about)),
            None => String::new(),
        }
    }

    fn test(&self, t: &lock::LockedTest) -> String {
        self.tag(&vec![lock::Thing::Test(t.file.clone(), t.id.clone())])
    }

    /// `results` split into `agent`'s tests and others'.
    fn split(
        &self,
        segs: &stoic::segments::Segments,
        agent: &str,
        results: &[(lock::LockedTest, Outcome)],
    ) -> Split {
        let (mut yours, mut mine_passed, mut others, mut others_passed) = (0, 0, 0, 0);
        let mut failing: Vec<Option<&stoic::segments::Segment>> = Vec::new();
        let mut failing_n = 0;
        for (t, outcome) in results {
            let seg = self
                .layout
                .segments_of(segs, &lock::Thing::Test(t.file.clone(), t.id.clone()))
                .into_iter()
                .next()
                .flatten();
            let passed = matches!(outcome, Outcome::Passed(_));
            if seg.is_some_and(|s| s.holder() == Some(agent)) {
                yours += 1;
                mine_passed += usize::from(passed);
            } else {
                others += 1;
                others_passed += usize::from(passed);
                if !passed {
                    failing_n += 1;
                    if !failing
                        .iter()
                        .any(|f| f.map(|f| &f.name) == seg.map(|s| &s.name))
                    {
                        failing.push(seg);
                    }
                }
            }
        }
        let rank = |s: &Option<&stoic::segments::Segment>| {
            s.and_then(|s| segs.list.iter().position(|x| x.name == s.name))
                .unwrap_or(usize::MAX)
        };
        failing.sort_by_key(rank);
        let whose: Vec<String> = failing.iter().map(|s| stoic::segments::who(*s)).collect();
        let next = match failing_n {
            0 => None,
            1 => Some(format!(
                "1 test that isn't yours doesn't pass ({}): don't edit it or its spec. Fix your \
                 code so it passes, or report its ID and owner.",
                whose.join("; ")
            )),
            n => Some(format!(
                "{n} tests that aren't yours don't pass ({}): don't edit them or their spec. Fix \
                 your code so they pass, or report each ID and its owner.",
                whose.join("; ")
            )),
        };
        Split {
            counts: format!(
                "; yours: {mine_passed}/{yours} passed, others': {others_passed}/{others} passed"
            ),
            next,
        }
    }
}

/// `stoic.segments` beside the lock at `path`, its names checked against
/// what `lock` and the spec now define; its problems become errors of
/// `report` (so verify fails), and then no line names a segment.
fn load_segments(
    path: &Path,
    report: &mut lock::Report,
    lock: &Lock,
    claims: Option<ClaimsAhead>,
) -> Option<stoic::segments::Segments> {
    let known = stoic::segments::Known::of(&[&report.now, lock]);
    let loaded = match claims {
        Some(ahead) => stoic::segments::load_with(path, Some(&known), || ahead.wait()),
        None => stoic::segments::load(path, Some(&known)),
    };
    match loaded {
        Ok(s) => s,
        Err(problems) => {
            report.errors.extend(problems);
            None
        }
    }
}

/// The claims of the repository holding the lock, being read.
type ClaimsAhead = stoic::par::Pending<Result<Option<stoic::claims::Board>, String>>;

/// Begin reading the claims [`load_segments`] reads for the lock at
/// `path`. Git takes milliseconds to answer and needs nothing a run
/// compiles, so a run that only reads (check, verify) asks before
/// compiling, and gets the answer it would have got after.
fn claims_ahead(path: &Path) -> ClaimsAhead {
    let dir = stoic::claims::lock_dir(path);
    stoic::par::Pending::start(move || stoic::claims::read(&dir))
}

/// `lock` (at `path`) checked against its specs and the reported `cases`,
/// with what verify adds around it: paths out of sight, a working copy
/// that relocked since `against`, and specs the lock doesn't cover. The
/// second part is the warnings; with `strict`, the coverage problems under
/// the lock's roots are errors instead. The third is whether the working
/// copy's lock differs from `against`'s.
fn lock_report(
    lock: &Lock,
    path: &Path,
    cases: &[lock::Case],
    strict: bool,
    against: Option<&str>,
) -> (lock::Report, Vec<String>, bool) {
    let dir = lock_dir(path);
    // Against a lock written before skeletons, the specs as REF has them
    // say what each removed test's skeleton was, so a rename still pairs.
    let then = || match against.map(|r| lock::RefLoader::new(path, r)) {
        Some(Ok(loader)) => lock::tests_at(lock, &dir, &loader),
        _ => Vec::new(),
    };
    let mut report = lock::verify_with(
        lock,
        &dir,
        cases,
        &FsLoader,
        against.map(|_| &then as &dyn Fn() -> Vec<lock::LockedTest>),
    );
    // A path stoic lock would refuse (a hidden copy, one outside the
    // lock's folder) makes verify check something no reviewer sees.
    let hidden = lock::out_of_sight_errors(lock, &dir, &path.display().to_string());
    report.errors.splice(0..0, hidden);
    let mut relocked = false;
    if let Some(r) = against
        && let Some(line) = lock::relock_drift(path, r, lock)
    {
        relocked = true;
        // About whatever the working copy's lock changed.
        let working: Option<Lock> = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());
        report.drift.push(line);
        report.drift_about.push(
            working
                .map(|w| stoic::segments::differences(lock, &w))
                .unwrap_or_default(),
        );
    }
    // A spec nobody enforces is usually a forgotten relock, and a spec
    // locked by another lock isn't gated by this one: warnings, or with
    // --strict errors when they're under a folder the lock covers.
    let mut unlocked = lock::unlocked_neighbours(lock, &dir);
    let under_roots = stoic::coverage::unlocked_under_roots(lock, &dir);
    let others: Vec<String> = stoic::coverage::other_locks(lock, path)
        .iter()
        .map(ToString::to_string)
        .collect();
    let mut warnings = Vec::new();
    if strict {
        // What verify can't enforce (a test that checks no value, examples
        // that report nothing, a rule no example tests) is a warning
        // wherever a spec is compiled, and an error here.
        report.errors.extend(report.enforcement.clone());
        let relock = stoic::coverage::relock_command(lock, path);
        for f in &under_roots {
            report.errors.push(format!(
                "{f} isn't in the lock, so its tests aren't enforced; \
                 the lock covers its folder, so relock: {relock}"
            ));
        }
        report.errors.extend(others.iter().cloned());
        unlocked.retain(|f| !under_roots.contains(f));
    } else {
        unlocked.extend(under_roots);
        unlocked.sort();
        unlocked.dedup();
    }
    for f in unlocked {
        warnings.push(format!(
            "{f} isn't in the lock, so its tests aren't enforced (lock it to include it)"
        ));
    }
    if !strict {
        warnings.extend(others);
    }
    (report, warnings, relocked)
}

/// The ERROR, DRIFT, VALUE and WARNING lines of `report`, in that order.
fn print_findings(report: &lock::Report, warnings: &[String], per_test: bool, whose: &Whose) {
    for e in &report.errors {
        println!("ERROR    {e}");
    }
    for (d, about) in report.drift_lines_about(per_test) {
        println!("DRIFT    {d}{}", whose.tag(&about));
    }
    for v in &report.values {
        println!("VALUE    {v}");
    }
    for w in warnings {
        println!("WARNING  {w}");
    }
}

/// What the fences add to `verify`'s last line: `, 1 stale` and `, 2 out
/// of scope`, each only when there are some.
fn fencing_summary(f: &stoic::segments::Fencing) -> String {
    let mut s = String::new();
    if f.stale > 0 {
        s.push_str(&format!(", {} stale", f.stale));
    }
    if f.scope > 0 {
        s.push_str(&format!(", {} out of scope", f.scope));
    }
    s
}

/// The end of `verify`'s last line: how many errors, how much drifted, and
/// of the tests how (`, 1 error(s), 5 change(s) since the lock (tests: 1
/// changed, 3 only through their target, 1 added, 0 removed)`). Empty
/// without errors or drift.
fn drift_summary(report: &lock::Report) -> String {
    let mut s = String::new();
    if !report.errors.is_empty() {
        s.push_str(&format!(", {} error(s)", report.errors.len()));
    }
    if report.drift.is_empty() {
        return s;
    }
    s.push_str(&format!(
        ", {} change(s) since the lock",
        report.drift.len()
    ));
    if !report.test_drift.is_empty() {
        s.push_str(&format!(" ({})", report.test_drift_counts()));
    }
    s
}

// ---------------------------------------------------------------- check

/// `stoic check PATH...`: compile, formatting and drift in one call, with
/// a summary that says what's wrong, or that nothing is.
fn check(o: Opts) -> ExitCode {
    if o.positional.is_empty() {
        return usage_error(
            o.help,
            "stoic check needs at least one .stoic file or folder",
        );
    }
    let Some(files) = inputs(&o) else {
        return ExitCode::FAILURE;
    };
    let path = lock_path(&o);
    let locked = path.exists();
    // Who holds what, as git says: nothing below changes it, so it's asked
    // now and answers while the specs compile.
    let claims = (locked && stoic::segments::path_for(&path).exists()).then(|| claims_ahead(&path));
    let srcs: Vec<std::io::Result<String>> = files.iter().map(std::fs::read_to_string).collect();
    let bytes = srcs.iter().flatten().map(String::len).sum();
    let parallel = stoic::par::worth(bytes);
    let (mut broken, mut unformatted) = (0, Vec::new());
    let drift = std::thread::scope(|s| {
        // Formatting, and drift (which analyzes on its own), share nothing
        // with compiling each file: done alongside it on a bigger spec.
        let formatted = stoic::par::later(s, parallel, || {
            let changes = |src: &String| stoic::fmt::format(src).is_ok_and(|f| f != *src);
            srcs.iter()
                .map(|src| src.as_ref().is_ok_and(changes))
                .collect::<Vec<bool>>()
        });
        let drift = locked.then(|| {
            stoic::par::later(s, parallel, || {
                let lock = trusted_lock(&o, &path)?;
                let (mut report, warnings, _) = lock_report(&lock, &path, &[], false, None);
                let segs = load_segments(&path, &mut report, &lock, claims);
                Ok::<_, String>((lock, report, warnings, segs))
            })
        });
        // As `stoic FILES` compiles them (each as on its own, a file
        // several reach analyzed once), without rendering what only stdout
        // would show.
        let session = stoic::resolve::Session::per_file(&FsLoader);
        let mut compiles = Vec::with_capacity(files.len());
        for (path, src) in files.iter().zip(&srcs) {
            let name = path.display().to_string();
            let src = match src {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("error: reading {name}: {e}");
                    broken += 1;
                    compiles.push(false);
                    continue;
                }
            };
            let (diagnostics, _) = stoic::diagnose_on(src, Some(path), &session);
            let index = LineIndex::new(src);
            for d in &diagnostics {
                eprint!("{}", index.render(&name, d));
            }
            let ok = !diagnostics
                .iter()
                .any(|d| d.level == stoic::span::Level::Error);
            broken += usize::from(!ok);
            compiles.push(ok);
        }
        drop(session);
        let formatted = formatted.get();
        for ((path, ok), changes) in files.iter().zip(compiles).zip(formatted) {
            if ok && changes {
                unformatted.push(path.display().to_string());
            }
        }
        drift.map(stoic::par::Later::get)
    });

    let mut wrong: Vec<String> = Vec::new();
    if broken > 0 {
        wrong.push(match broken {
            1 => "1 doesn't compile".to_string(),
            n => format!("{n} don't compile"),
        });
    }
    if !unformatted.is_empty() {
        wrong.push(format!("{} not formatted", unformatted.len()));
    }
    let mut relock = None;
    match drift {
        None => {
            wrong.push(format!(
                "{} doesn't exist yet (stoic lock writes it)",
                path.display()
            ));
            for f in &unformatted {
                println!("FORMAT   {f}: not formatted (stoic fmt {f})");
            }
        }
        Some(Err(e)) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
        Some(Ok((lock, report, mut warnings, segs))) => {
            let layout = stoic::segments::Layout::new(&[&report.now, &lock]);
            let whose = Whose {
                segs: segs.as_ref(),
                layout: &layout,
            };
            // A file given that the lock doesn't list, wherever it is.
            let dir = lock_dir(&path);
            for f in &files {
                let rel = lock::relative(f, &dir).unwrap_or_else(|_| f.display().to_string());
                let w = format!(
                    "{rel} isn't in the lock, so its tests aren't enforced (lock it to include it)"
                );
                if !lock.files.iter().any(|l| l.path == rel) && !warnings.contains(&w) {
                    warnings.push(w);
                }
            }
            print_findings(&report, &warnings, false, &whose);
            for f in &unformatted {
                println!("FORMAT   {f}: not formatted (stoic fmt {f})");
            }
            if !report.errors.is_empty() {
                wrong.push(format!("{} error(s)", report.errors.len()));
            }
            if !report.drift.is_empty() {
                let mut d = format!("{} change(s) since {}", report.drift.len(), path.display());
                if !report.test_drift.is_empty() {
                    d.push_str(&format!(" ({})", report.test_drift_counts()));
                }
                wrong.push(d);
                if broken == 0 {
                    relock = Some(stoic::coverage::relock_command(&lock, &path));
                }
            }
        }
    }
    let n = files.len();
    if wrong.is_empty() {
        println!(
            "checked {n} file(s): they compile, are formatted and match {}",
            path.display()
        );
        return ExitCode::SUCCESS;
    }
    let next = relock
        .map(|r| format!("; review them, then relock: {r}"))
        .unwrap_or_default();
    println!("checked {n} file(s): {}{next}", wrong.join(", "));
    ExitCode::FAILURE
}

// ---------------------------------------------------------------- brief

fn brief(o: Opts) -> ExitCode {
    if o.positional.is_empty() {
        return usage_error(
            o.help,
            "stoic brief needs at least one .stoic file or folder",
        );
    }
    // Folders expand to the specs under them, as for check and lock.
    let Some(paths) = inputs(&o) else {
        return ExitCode::FAILURE;
    };
    // The lock its verify command names, and beside which --as reads
    // stoic.segments: with no --lock and no stoic.lock here, the one the
    // specs share above them (`stoic brief spec` for spec/stoic.lock).
    let mut o = o;
    if o.lock.is_none() {
        o.lock = lock_above(&paths);
    }
    let o = o;
    // With no ref given, whether each spec's folder is in git and has the
    // default ref: asked now, answered while the specs compile. Each
    // folder once (git runs per question): its specs share its answers.
    let git_said = (o.against.is_none() && !o.no_against).then(|| {
        let mut seen = std::collections::HashSet::new();
        let folders: Vec<PathBuf> = paths
            .iter()
            .map(|f| f.parent().unwrap_or(Path::new(".")))
            .filter(|d| seen.insert(*d))
            .map(Path::to_path_buf)
            .collect();
        stoic::par::Pending::start(move || {
            lock::work_trees_with_ref(&folders, stoic::brief::DEFAULT_AGAINST)
        })
    });
    // With --as, who holds what, likewise.
    let claims = o.agent.is_some().then(|| {
        let path = lock_path(&o);
        stoic::segments::path_for(&path)
            .exists()
            .then(|| claims_ahead(&path))
    });
    let claims = claims.flatten();
    let mut files = Vec::new();
    let mut failed = false;
    // Each file is briefed as on its own; one several reach is analyzed once.
    let session = stoic::resolve::Session::per_file(&FsLoader);
    for path in &paths {
        let f = path.display().to_string();
        match stoic::brief::file_brief_on(path, &f, &session) {
            Ok(b) => files.push(b),
            Err(d) => {
                print_diagnostics(path, &d);
                eprintln!("error: {f} doesn't compile; fix it before briefing an agent");
                failed = true;
            }
        }
    }
    if failed {
        return ExitCode::FAILURE;
    }
    let lock = o.lock.as_deref().and_then(Path::to_str);
    // Both together never get here (see `run`).
    let against = match (o.against.as_deref(), o.no_against) {
        (Some(r), _) => Against::Ref(r),
        (None, true) => Against::WorkingCopy,
        // No ref given: the default, unless a spec's folder isn't in git,
        // where `--against` could only fail.
        (None, false) => {
            let said = git_said.map(stoic::par::Pending::wait).unwrap_or_default();
            let in_git = said.iter().all(|&(in_git, _)| in_git);
            if in_git && said.iter().all(|&(_, has_ref)| has_ref) {
                Against::DEFAULT
            } else if in_git {
                Against::NoRef
            } else {
                Against::NoGit
            }
        }
    };
    // For an agent, what it owns and what it must leave alone.
    let mut extra = None;
    if let Some(agent) = &o.agent {
        let path = lock_path(&o);
        let loaded = match claims {
            Some(ahead) => stoic::segments::load_with(&path, None, || ahead.wait()),
            None => stoic::segments::load(&path, None),
        };
        match loaded {
            Ok(Some(segs)) => {
                let tops: Vec<String> = files.iter().flat_map(|f| f.defs.clone()).collect();
                let relock = o.role == stoic::brief::Role::Owner;
                extra = Some(stoic::segments::brief_rule(&segs, agent, &tops, relock));
            }
            Ok(None) if o.agent_given => eprintln!(
                "note: there is no {} beside {}, so --as {agent} changes nothing",
                stoic::segments::FILE_NAME,
                path.display()
            ),
            Ok(None) => {}
            Err(problems) => {
                for p in problems {
                    eprintln!("error: {p}");
                }
                return ExitCode::FAILURE;
            }
        }
    }
    let extra = extra.as_deref();
    if o.json {
        let v = stoic::brief::brief_json_for(&files, lock, against, o.role, extra);
        println!("{}", serde_json::to_string_pretty(&v).expect("json"));
    } else {
        print!(
            "{}",
            stoic::brief::brief_for(&files, lock, against, o.role, extra)
        );
    }
    ExitCode::SUCCESS
}

/// With no `stoic.lock` in the current folder, the `stoic.lock` nearest
/// above every one of `files` (in its folder, or one between it and the
/// current folder), when they all have the same one.
fn lock_above(files: &[PathBuf]) -> Option<PathBuf> {
    if Path::new("stoic.lock").exists() {
        return None;
    }
    let mut found: Option<PathBuf> = None;
    for f in files {
        let nearest = f
            .parent()?
            .ancestors()
            .take_while(|d| {
                !d.as_os_str().is_empty()
                    && d.is_relative()
                    && d.components().all(|c| {
                        matches!(
                            c,
                            std::path::Component::Normal(_) | std::path::Component::CurDir
                        )
                    })
            })
            .map(|d| d.join("stoic.lock"))
            .find(|l| l.is_file())?;
        match &found {
            Some(l) if *l != nearest => return None,
            _ => found = Some(nearest),
        }
    }
    found
}

// ---------------------------------------------------------------- fmt

fn fmt_cmd(o: Opts) -> ExitCode {
    if o.positional.is_empty() {
        return usage_error(
            o.help,
            "stoic fmt needs at least one .stoic file or folder, or `-` for stdin",
        );
    }
    if o.positional.iter().any(|p| p == "-") {
        if o.positional.len() > 1 {
            return usage_error(
                o.help,
                "`stoic fmt -` formats stdin alone; give files separately",
            );
        }
        return fmt_stdin(o.check);
    }
    let Some(files) = inputs(&o) else {
        return ExitCode::FAILURE;
    };
    let mut failed = false;
    let mut changed = 0;
    // With --check nothing is written, so every file can be read and
    // formatted first, at once on a bigger spec, keeping only what each
    // gave. Written, each is read just before its turn, after the ones
    // before it were written (two paths can be one file).
    let checked: Vec<Formatted> = if o.check {
        let bytes = files
            .iter()
            .filter_map(|f| std::fs::metadata(f).ok())
            .map(|m| m.len() as usize)
            .sum();
        stoic::par::map(&files, stoic::par::worth(bytes), |f| formatted(f, false))
    } else {
        Vec::new()
    };
    let mut checked = checked.into_iter();
    for path in &files {
        let out = match checked.next().unwrap_or_else(|| formatted(path, true)) {
            Formatted::Unread(e) => {
                eprintln!("error: reading {}: {e}", path.display());
                failed = true;
                continue;
            }
            Formatted::Same => continue,
            Formatted::Changed(out) => out,
            Formatted::Broken(d) => {
                print_diagnostics(path, &d);
                eprintln!(
                    "error: {} has syntax errors; left unchanged",
                    path.display()
                );
                failed = true;
                continue;
            }
        };
        changed += 1;
        if o.check {
            println!("{}", path.display());
        } else if let Err(e) = lock::write_atomic(path, &out) {
            eprintln!("error: writing {}: {e}", path.display());
            failed = true;
        } else {
            println!("formatted {}", path.display());
        }
    }
    if o.check && changed > 0 {
        eprintln!("{changed} file(s) would be reformatted; run `stoic fmt` on them");
        return ExitCode::FAILURE;
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// What formatting a file gave `stoic fmt`.
enum Formatted {
    Unread(std::io::Error),
    /// Syntax errors: left as it is.
    Broken(Vec<Diagnostic>),
    /// Formatted already.
    Same,
    /// The formatted text (empty unless kept).
    Changed(String),
}

/// The file at `path`, formatted; with `keep`, the text when it changes.
fn formatted(path: &Path, keep: bool) -> Formatted {
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => return Formatted::Unread(e),
    };
    match stoic::fmt::format(&src) {
        Err(d) => Formatted::Broken(d),
        Ok(out) if out == src => Formatted::Same,
        Ok(out) => Formatted::Changed(if keep { out } else { String::new() }),
    }
}

/// `stoic fmt -`: stdin to stdout. With `--check`, prints nothing but
/// `<stdin>` when it would change.
fn fmt_stdin(check: bool) -> ExitCode {
    let mut src = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut src) {
        eprintln!("error: reading stdin: {e}");
        return ExitCode::FAILURE;
    }
    match stoic::fmt::format(&src) {
        Ok(out) if check => {
            if out == src {
                ExitCode::SUCCESS
            } else {
                println!("<stdin>");
                ExitCode::FAILURE
            }
        }
        Ok(out) => {
            print!("{out}");
            ExitCode::SUCCESS
        }
        Err(d) => {
            let index = LineIndex::new(&src);
            for d in &d {
                eprint!("{}", index.render("<stdin>", d));
            }
            ExitCode::FAILURE
        }
    }
}

// ---------------------------------------------------------------- init

fn init_cmd(o: Opts) -> ExitCode {
    use stoic::init::Wrote;
    if o.positional.len() > 1 {
        return usage_error(o.help, "stoic init takes at most one folder");
    }
    let dir = PathBuf::from(o.positional.first().map_or(".", String::as_str));
    let done = match stoic::init::scaffold(&dir, o.force) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    for (path, wrote) in &done {
        let path = path.strip_prefix(".").unwrap_or(path).display();
        match wrote {
            Wrote::Created => println!("created    {path}"),
            Wrote::Overwrote => println!("overwrote  {path}"),
            Wrote::Skipped => {
                println!("skipped    {path} (it already exists; --force overwrites it)")
            }
        }
    }
    print!("{}", stoic::init::next_steps(&dir));
    ExitCode::SUCCESS
}

// ---------------------------------------------------------------- gate

/// `stoic gate`: whether paths may be written now (PATH..., `--staged`, or
/// a tool's hook event), or `--refactor` and `--install`.
fn gate_cmd(o: Opts) -> ExitCode {
    let modes = [
        !o.positional.is_empty() && !o.install,
        o.staged,
        o.hook.is_some(),
        o.refactor.is_some(),
        o.install,
    ];
    match modes.iter().filter(|m| **m).count() {
        0 => {
            return usage_error(
                o.help,
                "stoic gate needs PATH..., --staged, --hook TOOL, --refactor WHY or --install TOOL...",
            );
        }
        1 => {}
        _ => {
            return usage_error(
                o.help,
                "stoic gate takes one of PATH..., --staged, --hook, --refactor and --install",
            );
        }
    }
    if o.json && (o.hook.is_some() || o.refactor.is_some() || o.install) {
        return usage_error(o.help, "--format json is for PATH... and --staged");
    }
    if o.force && !o.install {
        return usage_error(o.help, "--force is for --install");
    }
    let opts = stoic::gate::Options {
        lock: lock_path(&o),
        against: o.against.clone(),
        results: o
            .results
            .clone()
            .unwrap_or_else(|| PathBuf::from("results.txt")),
    };
    if o.install {
        return gate_install(&o, &opts);
    }
    if let Some(tool) = &o.hook {
        let Some(tool) = stoic::hooks::tool(tool) else {
            return usage_error(
                o.help,
                &format!(
                    "unknown tool `{tool}` (expected {})",
                    or_list(stoic::hooks::TOOLS)
                ),
            );
        };
        let mut input = String::new();
        if let Err(e) = std::io::stdin().read_to_string(&mut input) {
            eprintln!("error: reading the hook event on stdin: {e}");
            return ExitCode::from(2);
        }
        let answer = stoic::hooks::answer(tool, &input, &opts);
        print!("{}", answer.stdout);
        eprint!("{}", answer.stderr);
        return ExitCode::from(answer.exit);
    }
    if let Some(why) = &o.refactor {
        return match stoic::gate::declare_refactor(&opts, why) {
            Ok(line) => {
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let paths: Vec<(String, PathBuf)> = if o.staged {
        match stoic::gate::staged() {
            Ok(p) => p,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(2);
            }
        }
    } else {
        o.positional
            .iter()
            .map(|p| (p.clone(), PathBuf::from(p)))
            .collect()
    };
    if paths.is_empty() {
        return ExitCode::SUCCESS;
    }
    let verdict = stoic::gate::gate(&paths, &opts);
    if o.json {
        println!("{}", verdict.json());
    } else {
        let text: String = verdict.lines().iter().map(|l| format!("{l}\n")).collect();
        if verdict.allow() {
            print!("{text}");
        } else {
            eprint!("{text}");
        }
    }
    if verdict.allow() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

/// `stoic gate --install TOOL...`: each tool's hook config, written.
fn gate_install(o: &Opts, opts: &stoic::gate::Options) -> ExitCode {
    let names = or_list(stoic::hooks::INSTALLS);
    if o.positional.is_empty() {
        return usage_error(
            o.help,
            &format!("stoic gate --install needs TOOL...: {names}, or all"),
        );
    }
    let mut tools: Vec<&'static str> = Vec::new();
    for name in o.positional.iter().flat_map(|p| p.split(',')) {
        match stoic::hooks::installs(name) {
            Some(t) => {
                for t in t {
                    if !tools.contains(&t) {
                        tools.push(t);
                    }
                }
            }
            None => {
                return usage_error(
                    o.help,
                    &format!("unknown tool `{name}` (expected {names}, or all)"),
                );
            }
        }
    }
    let mut ok = true;
    for t in tools {
        for line in stoic::hooks::install(t, opts, o.force) {
            match line {
                Ok(l) => println!("{l}"),
                Err(l) => {
                    ok = false;
                    println!("{l}");
                }
            }
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
