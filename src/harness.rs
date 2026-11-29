//! `stoic harness`: the results reporters Stoic ships, one per language.
//!
//! Each is a small file the tests use to write results (see
//! [`crate::results`]): `observe(ID, VALUE)` and `observe(ID, LABEL,
//! VALUE)` append `pass ID = VALUE` lines with VALUE in Stoic's value
//! notation ([`crate::values`], canonical form), and `passed`, `failed`,
//! `skipped` and `dispute` the other results. A value a reporter can't
//! write faithfully is an error, never a lossy line, and each line is
//! appended in one write, so tests in parallel processes can share one
//! file. The templates live beside this file and are compiled in.

use std::path::Path;

/// The languages `stoic harness --lang` takes, in the order its messages
/// list them.
pub const LANGS: &[&str] = &["node", "python", "sh"];

/// The reporter for `lang`, or `None` for a language there is none for.
pub fn reporter(lang: &str) -> Option<&'static str> {
    match lang {
        "node" => Some(include_str!("harness/node.cjs")),
        "python" => Some(include_str!("harness/python.py")),
        "sh" => Some(include_str!("harness/sh.sh")),
        _ => None,
    }
}

/// Whether `node --test`, run with no paths, would run `path` as a test
/// file: Node 22 and later run every `.js`, `.cjs`, `.mjs` (and, with type
/// stripping, `.ts`, `.cts`, `.mts`) file under a folder named `test`, or
/// named `*.test.*`, `*-test.*`, `*_test.*`, `test-*.*` or `test.*`. A path
/// under the current folder is taken from there, where `node --test` runs.
pub fn node_runs_as_test(path: &Path) -> bool {
    const EXTS: &[&str] = &["js", "cjs", "mjs", "ts", "cts", "mts"];
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    if !EXTS.contains(&ext) {
        return false;
    }
    let here = std::env::current_dir().ok();
    let rel = here
        .as_deref()
        .and_then(|h| path.strip_prefix(h).ok())
        .unwrap_or(path);
    let in_test_folder = rel
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .any(|c| c.as_os_str() == "test");
    in_test_folder
        || stem == "test"
        || stem.starts_with("test-")
        || [".test", "-test", "_test"]
            .iter()
            .any(|s| stem.ends_with(s))
}

/// The warning `stoic harness --lang node --out PATH` prints when `node
/// --test` would run PATH as a test file (see [`node_runs_as_test`]).
pub fn node_test_warning(path: &Path) -> String {
    format!(
        "warning: node --test runs {} as a test file: by default it runs every JavaScript or \
         TypeScript file under a folder named test, or named *.test.*, *-test.*, *_test.*, \
         test-*.* or test.*. Write the reporter outside those, e.g. next to the spec: stoic \
         harness --lang node --out stoic-results.cjs",
        path.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_test_files_are_told_apart() {
        for p in [
            "test/r.cjs",
            "a/test/b/r.js",
            "r.test.cjs",
            "r-test.mjs",
            "r_test.ts",
            "test-r.cts",
            "test.mts",
        ] {
            assert!(node_runs_as_test(Path::new(p)), "{p}");
        }
        for p in [
            "r.cjs",
            "tests/r.cjs",
            "latest.cjs",
            "contest.js",
            "test/r.txt",
            "testing/r.cjs",
            "r.tests.cjs",
        ] {
            assert!(!node_runs_as_test(Path::new(p)), "{p}");
        }
    }

    #[test]
    fn every_language_has_one_naming_itself() {
        for lang in LANGS {
            let text = reporter(lang).unwrap();
            let first = text.lines().next().unwrap();
            assert!(
                first.contains(&format!("`stoic harness --lang {lang}`")),
                "{first}"
            );
            assert!(text.ends_with('\n'));
        }
        assert!(reporter("ruby").is_none());
    }
}
