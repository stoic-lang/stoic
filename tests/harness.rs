//! The node and python reporters `stoic harness` prints, run for real on
//! sample values: every line they write must read as a results line whose
//! value is the expected Stoic value, already in canonical form; every
//! value they can't write faithfully must be refused before anything is
//! written; lines from parallel processes must arrive whole; and what they
//! write must verify. A missing `node` or
//! `python3` skips that reporter with a note. (`spec/harness.stoic` covers
//! the command and the sh reporter.)

use std::path::{Path, PathBuf};
use std::process::Command;

use stoic::results::{Status, parse};

struct Lang {
    name: &'static str,
    interpreter: &'static str,
    /// Where the reporter is written, and the test script beside it.
    module: &'static str,
    script: &'static str,
    /// Observes [`SAMPLES`] in order (`observe(ID, VALUE)`), then
    /// `observe('lab', 'total', 1800)`, `passed('p')`, `failed('f', 'a\nb')`,
    /// `skipped('s')` and `dispute('d', 'why')`.
    samples: &'static str,
    /// Tries each value it can't write, printing `REFUSED <message>` or
    /// `WROTE`, one line each.
    refusals: &'static str,
    /// Observes `t` 100 times, as `obs_<argv[1]>_<i>`.
    many: &'static str,
    /// What [`Lang::refusals`] tries, each named in its message.
    refused: &'static [&'static str],
}

/// Each sample's ID and the canonical value it must be written as.
const SAMPLES: &[(&str, &str)] = &[
    ("int", "1800"),
    ("neg", "-3"),
    ("float", "2.5"),
    ("big", "1000000000000000000000"),
    ("small", "0.0000001"),
    ("tenth", "0.1"),
    ("huge", "1000000000000000000000000000000"),
    ("nil", "null"),
    ("bools", "[true, false]"),
    ("str", "'it\\'s \"q\" \\\\ \\n\\t\\u0007 é 😀'"),
    (
        "obj",
        "{ ok: false, error: 'QTY', 'two words': null, nested: { a: [1, { b: [] }] }, empty: {} }",
    ),
];

const NODE: Lang = Lang {
    name: "node",
    interpreter: "node",
    module: "stoic-results.cjs",
    script: "test.cjs",
    samples: r#"
const s = require('./stoic-results.cjs');
s.observe('int', 1800); s.observe('neg', -3); s.observe('float', 2.5);
s.observe('big', 1e21); s.observe('small', 1e-7); s.observe('tenth', 0.1);
s.observe('huge', 10n ** 30n); s.observe('nil', null); s.observe('bools', [true, false]);
s.observe('str', "it's \"q\" \\ \n\t" + String.fromCharCode(7) + " é 😀");
s.observe('obj', { ok: false, error: 'QTY', 'two words': null, nested: { a: [1, { b: [] }] }, empty: {} });
s.observe('lab', 'total', 1800); s.passed('p'); s.failed('f', 'a\nb'); s.skipped('s'); s.dispute('d', 'why');
"#,
    refusals: r#"
const s = require('./stoic-results.cjs');
class Point { constructor() { this.x = 1; } }
const cycle = {}; cycle.self = cycle;
const values = [undefined, () => 1, Symbol('x'), new Date(0), new Map(), new Set(), NaN,
  Infinity, -Infinity, -0, new Point(), [1, , 2], String.fromCharCode(0xd800), { a: { b: undefined } }, cycle];
for (const v of values) {
  try { s.observe('t', v); console.log('WROTE'); } catch (e) { console.log('REFUSED ' + e.message); }
}
for (const [f, args] of [[s.observe, ['a b', 1]], [s.observe, ['t', 'bad-label', 1]], [s.dispute, ['d', '']]]) {
  try { f(...args); console.log('WROTE'); } catch (e) { console.log('REFUSED ' + e.message); }
}
"#,
    many: r#"
const s = require('./stoic-results.cjs');
for (let i = 0; i < 100; i++) s.observe(`obs_${process.argv[2]}_${i}`, { i, pad: 'x'.repeat(300) });
"#,
    refused: &[
        "undefined",
        "a function",
        "Symbol(x)",
        "a Date (1970-01-01T00:00:00.000Z)",
        "a Map",
        "a Set",
        "NaN",
        "Infinity",
        "-Infinity",
        "-0",
        "an instance of Point",
        "an array hole at [1]",
        "a string with a lone surrogate",
        "undefined at .a.b",
        "a cycle at .self",
        "\"a b\" isn't a test ID",
        "\"bad-label\" isn't a label",
        "dispute d needs a reason",
    ],
};

const PYTHON: Lang = Lang {
    name: "python",
    interpreter: "python3",
    module: "stoic_results.py",
    script: "test.py",
    samples: r#"
import decimal, sys
sys.path.insert(0, '.')
import stoic_results as s
s.observe('int', 1800); s.observe('neg', -3); s.observe('float', 2.5)
s.observe('big', 1e21); s.observe('small', 1e-7); s.observe('tenth', 0.1)
s.observe('huge', 10 ** 30); s.observe('nil', None); s.observe('bools', (True, False))
s.observe('str', "it's \"q\" \\ \n\t" + chr(7) + " é 😀")
s.observe('obj', {'ok': False, 'error': 'QTY', 'two words': None, 'nested': {'a': [1, {'b': []}]}, 'empty': {}})
s.observe('lab', 'total', decimal.Decimal('1800.00')); s.passed('p'); s.failed('f', 'a\nb'); s.skipped('s'); s.dispute('d', 'why')
"#,
    refusals: r#"
import datetime, decimal, enum, sys
sys.path.insert(0, '.')
import stoic_results as s
class Point: pass
class Kind(enum.IntEnum):
    A = 1
cycle = []
cycle.append(cycle)
values = [float('nan'), float('inf'), float('-inf'), -0.0, {1}, b'x', datetime.date(1970, 1, 1),
          {1: 2}, Point(), chr(0xd800), Kind.A, decimal.Decimal('-0'), {'a': {'b': float('nan')}}, cycle]
for v in values:
    try:
        s.observe('t', v); print('WROTE')
    except TypeError as e:
        print('REFUSED', e)
for f, args in [(s.observe, ('a b', 1)), (s.observe, ('t', 'bad-label', 1)), (s.dispute, ('d', ''))]:
    try:
        f(*args); print('WROTE')
    except TypeError as e:
        print('REFUSED', e)
"#,
    many: r#"
import sys
sys.path.insert(0, '.')
import stoic_results as s
for i in range(100):
    s.observe(f'obs_{sys.argv[1]}_{i}', {'i': i, 'pad': 'x' * 300})
"#,
    refused: &[
        "NaN",
        "Infinity",
        "-Infinity",
        "-0.0",
        "{1} (of type set)",
        "b'x' (of type bytes)",
        "datetime.date(1970, 1, 1) (of type date)",
        "the key 1 (of type int)",
        "(of type Point)",
        "a string with a lone surrogate",
        "(of type Kind)",
        "Decimal('-0')",
        "NaN at .a.b",
        "a cycle at [0]",
        "'a b' isn't a test ID",
        "'bad-label' isn't a label",
        "dispute d needs a reason",
    ],
};

fn available(interpreter: &str) -> bool {
    Command::new(interpreter)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stoic-harness-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn stoic(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_stoic"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

/// Run `source` as the language's script in `dir`; its stdout.
fn run(lang: &Lang, dir: &Path, source: &str, args: &[&str]) -> String {
    std::fs::write(dir.join(lang.script), source).unwrap();
    let o = Command::new(lang.interpreter)
        .current_dir(dir)
        .arg(lang.script)
        .args(args)
        .env_remove("STOIC_RESULTS")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{} {}: {}",
        lang.interpreter,
        lang.script,
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

fn results(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("results.txt")).unwrap_or_default()
}

fn check(lang: &Lang) {
    if !available(lang.interpreter) {
        eprintln!(
            "note: {} isn't on PATH; skipping the {} reporter",
            lang.interpreter, lang.name
        );
        return;
    }
    let dir = scratch(lang.name);
    let o = stoic(
        &dir,
        &["harness", "--lang", lang.name, "--out", lang.module],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    // Sample values: each line a result, each value canonical and as expected.
    run(lang, &dir, lang.samples, &[]);
    let text = results(&dir);
    let cases = parse(&text).unwrap_or_else(|e| panic!("{}: {e}\n{text}", lang.name));
    assert_eq!(cases.len(), SAMPLES.len() + 5, "{text}");
    for ((id, want), case) in SAMPLES.iter().zip(&cases) {
        assert_eq!(case.name, *id);
        assert_eq!(case.status, Status::Passed);
        let observed = &case.observed.as_ref().expect("a value").value;
        let value = stoic::values::parse(observed)
            .unwrap_or_else(|| panic!("{}: {id}: {observed} isn't a Stoic value", lang.name));
        assert_eq!(
            value.to_string(),
            *observed,
            "{}: {id} isn't canonical",
            lang.name
        );
        assert_eq!(observed, want, "{}: {id}", lang.name);
    }
    let tail: Vec<&str> = text.lines().skip(SAMPLES.len()).collect();
    assert_eq!(
        tail,
        [
            "pass lab total = 1800",
            "pass p",
            "fail f: a | b",
            "skip s",
            "dispute d: why"
        ],
        "{}",
        lang.name
    );

    // Values it can't write faithfully: refused by name, nothing written.
    let before = results(&dir);
    let out = run(lang, &dir, lang.refusals, &[]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), lang.refused.len(), "{}:\n{out}", lang.name);
    for (line, what) in lines.iter().zip(lang.refused) {
        assert!(
            line.starts_with("REFUSED stoic: ") && line.contains(what),
            "{}: expected a refusal naming {what:?}, got {line:?}",
            lang.name
        );
    }
    assert_eq!(
        results(&dir),
        before,
        "{}: a refused value wrote something",
        lang.name
    );

    // Parallel processes: every line whole.
    std::fs::remove_file(dir.join("results.txt")).unwrap();
    std::fs::write(dir.join(lang.script), lang.many).unwrap();
    let children: Vec<_> = (0..8)
        .map(|n| {
            Command::new(lang.interpreter)
                .current_dir(&dir)
                .arg(lang.script)
                .arg(n.to_string())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut c in children {
        assert!(c.wait().unwrap().success());
    }
    let text = results(&dir);
    let cases = parse(&text).unwrap_or_else(|e| panic!("{}: {e}", lang.name));
    assert_eq!(cases.len(), 800, "{}", lang.name);
    let pad = "x".repeat(300);
    for c in &cases {
        let v = &c.observed.as_ref().expect("a value").value;
        let (_, i) = c.name.rsplit_once('_').unwrap();
        assert_eq!(
            *v,
            format!("{{ i: {i}, pad: '{pad}' }}"),
            "{}: a garbled line",
            lang.name
        );
    }

    // What it writes verifies, run fresh by --run.
    std::fs::write(
        dir.join("s.stoic"),
        "<m:f @call />\n<test:obj=f @call =>=\"{ empty: {}, nested: { a: [1.0, { b: [] }] }, \
         'two words': null, error: \\\"QTY\\\", ok: false }\" />\n",
    )
    .unwrap();
    assert!(stoic(&dir, &["lock", "s.stoic"]).status.success());
    let only_obj: String = lang
        .samples
        .lines()
        .filter(|l| !l.contains("s.observe(") || l.contains("'obj'"))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(dir.join(lang.script), only_obj).unwrap();
    let cmd = format!("{} {}", lang.interpreter, lang.script);
    let o = stoic(&dir, &["verify", "results.txt", "--run", &cmd]);
    let stdout = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success(), "{}:\n{stdout}", lang.name);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn node_reporter() {
    check(&NODE);
}

#[test]
fn python_reporter() {
    check(&PYTHON);
}
