//! `stoic fmt` end to end: in place, `--check`, stdin, and refusing files
//! with syntax errors.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stoic-fmt-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn stoic(dir: &Path, args: &[&str], stdin: Option<&str>) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_stoic"))
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(stdin.unwrap_or("").as_bytes()).unwrap();
    drop(pipe);
    child.wait_with_output().unwrap()
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

const MESSY: &str = "<form   #a( >1 )   @go = 'x' />\n\n\n<b/>";
const TIDY: &str = "<form #a(>1) @go=\"x\" />\n\n<b />\n";

#[test]
fn formats_folders_in_place_and_checks() {
    let dir = scratch("inplace");
    std::fs::create_dir_all(dir.join("ui")).unwrap();
    std::fs::create_dir_all(dir.join("target")).unwrap();
    std::fs::create_dir_all(dir.join(".hidden")).unwrap();
    std::fs::write(dir.join("ui/a.stoic"), MESSY).unwrap();
    std::fs::write(dir.join("tidy.stoic"), TIDY).unwrap();
    std::fs::write(dir.join("target/skip.stoic"), MESSY).unwrap();
    std::fs::write(dir.join(".hidden/skip.stoic"), MESSY).unwrap();

    // --check lists what would change, writes nothing, exits 1.
    let o = stoic(&dir, &["fmt", "--check", "."], None);
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    let stdout = out(&o);
    let listed: Vec<&str> = stdout.lines().map(|l| l.trim_start_matches("./")).collect();
    assert_eq!(listed, vec!["ui/a.stoic"]);
    assert!(err(&o).contains("1 file(s) would be reformatted"));
    assert_eq!(
        std::fs::read_to_string(dir.join("ui/a.stoic")).unwrap(),
        MESSY
    );

    let o = stoic(&dir, &["fmt", "."], None);
    assert!(o.status.success(), "{}", err(&o));
    assert!(out(&o).contains("formatted"), "{}", out(&o));
    assert_eq!(
        std::fs::read_to_string(dir.join("ui/a.stoic")).unwrap(),
        TIDY
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("tidy.stoic")).unwrap(),
        TIDY
    );
    // Skipped folders are untouched.
    assert_eq!(
        std::fs::read_to_string(dir.join("target/skip.stoic")).unwrap(),
        MESSY
    );
    assert_eq!(
        std::fs::read_to_string(dir.join(".hidden/skip.stoic")).unwrap(),
        MESSY
    );

    // Now everything is formatted: --check passes quietly.
    let o = stoic(&dir, &["fmt", "--check", "."], None);
    assert!(o.status.success(), "{}{}", out(&o), err(&o));
    assert_eq!(out(&o), "");
}

#[test]
fn files_with_syntax_errors_are_left_alone() {
    let dir = scratch("broken");
    let broken = "<form #a(>x)   />\n";
    std::fs::write(dir.join("broken.stoic"), broken).unwrap();
    std::fs::write(dir.join("ok.stoic"), MESSY).unwrap();
    let o = stoic(&dir, &["fmt", "broken.stoic", "ok.stoic"], None);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        err(&o).contains("expected a number after `>`"),
        "{}",
        err(&o)
    );
    assert!(err(&o).contains("broken.stoic has syntax errors; left unchanged"));
    assert_eq!(
        std::fs::read_to_string(dir.join("broken.stoic")).unwrap(),
        broken
    );
    // The good file is still formatted.
    assert_eq!(std::fs::read_to_string(dir.join("ok.stoic")).unwrap(), TIDY);

    let o = stoic(&dir, &["fmt", "--check", "broken.stoic"], None);
    assert_eq!(o.status.code(), Some(1));
}

#[test]
fn stdin_to_stdout() {
    let dir = scratch("stdin");
    let o = stoic(&dir, &["fmt", "-"], Some(MESSY));
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(out(&o), TIDY);

    let o = stoic(&dir, &["fmt", "--check", "-"], Some(MESSY));
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(out(&o), "<stdin>\n");
    let o = stoic(&dir, &["fmt", "--check", "-"], Some(TIDY));
    assert!(o.status.success());

    let o = stoic(&dir, &["fmt", "-"], Some("<a #b(>x) />"));
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(out(&o), "");
    assert!(err(&o).contains("<stdin>:1:"), "{}", err(&o));

    let o = stoic(&dir, &["fmt"], None);
    assert_eq!(o.status.code(), Some(2));
}
