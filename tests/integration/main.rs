//! The integration tests, as one test binary: each file here is a module.
//!
//! Cargo runs test binaries one after another, so sixteen of them took the
//! sum of their run times (the sleep-bound `watch_run` and
//! `lock_concurrency` alone ~13 s) plus sixteen links; as modules of one
//! binary they run side by side on the harness's threads. Run one file's
//! tests with `cargo test --test integration watch_run::`.
//!
//! `self_spec`, `multi_agent`, `scaling` and `harness` stay their own
//! binaries: CI, the README and the specs name them.

mod brief;
mod broken_pipe;
mod conflict_markers;
mod fields;
mod fmt;
mod fmt_cli;
mod golden;
mod guide;
mod init_cli;
mod links;
mod lock_concurrency;
mod lsp_stdio;
mod outline;
mod results_examples;
mod verify_cli;
mod watch_run;

/// A file added here without a `mod` line above would never run.
#[test]
fn every_file_here_is_a_module() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/integration");
    let main = std::fs::read_to_string(dir.join("main.rs")).unwrap();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if let Some(module) = name.strip_suffix(".rs")
            && module != "main"
        {
            assert!(
                main.contains(&format!("\nmod {module};\n")),
                "tests/integration/{name} has no `mod {module};` in main.rs"
            );
        }
    }
}
