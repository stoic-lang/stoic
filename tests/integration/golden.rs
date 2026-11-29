//! Golden tests: every `tests/fixtures/*.stoic` is compiled to each format
//! and compared with the matching `.prose` / `.spec` / `.json` file.
//! Run with `UPDATE_GOLDEN=1 cargo test` to rewrite the expected files.

use std::path::Path;

use stoic::resolve::FsLoader;
use stoic::{Format, compile_in};

#[test]
fn fixtures() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    let mut failures = Vec::new();
    let mut count = 0;

    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for src_path in entries
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "stoic"))
    {
        let src = std::fs::read_to_string(src_path).unwrap();
        for (ext, fmt) in [
            ("prose", Format::Prose),
            ("spec", Format::Spec),
            ("json", Format::Json),
        ] {
            count += 1;
            let actual = compile_in(&src, fmt, Some(src_path), &FsLoader)
                .text
                .unwrap_or_else(|| panic!("{} failed to compile", src_path.display()));
            let expected_path = src_path.with_extension(ext);
            if update {
                std::fs::write(&expected_path, &actual).unwrap();
                continue;
            }
            match std::fs::read_to_string(&expected_path) {
                Ok(expected) if expected == actual => {}
                Ok(expected) => failures.push(format!(
                    "{}:\n--- expected\n{expected}--- actual\n{actual}",
                    expected_path.display()
                )),
                Err(_) => failures.push(format!(
                    "{} is missing (run with UPDATE_GOLDEN=1)",
                    expected_path.display()
                )),
            }
        }
    }
    assert!(count > 0, "no fixtures found");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
