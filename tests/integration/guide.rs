//! `stoic guide` prints docs/WRITING.md, and every example in it compiles.
use std::process::Command;

#[test]
fn every_example_in_the_guide_compiles() {
    let guide = stoic::GUIDE;
    let mut n = 0;
    for block in guide.split("```html\n").skip(1) {
        let src = block.split("```").next().unwrap();
        let out = stoic::compile(src, stoic::Format::Prose);
        let errors: Vec<_> = out
            .diagnostics
            .iter()
            .filter(|d| d.level == stoic::span::Level::Error)
            .collect();
        assert!(
            errors.is_empty(),
            "example {n} doesn't compile: {errors:?}\n{src}"
        );
        n += 1;
    }
    assert!(n >= 2, "the guide should have examples");
}

#[test]
fn guide_prints_the_guide() {
    let out = Command::new(env!("CARGO_BIN_EXE_stoic"))
        .arg("guide")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8(out.stdout).unwrap(), stoic::GUIDE);
}

#[test]
fn the_guide_stays_short() {
    // It's read by every spec writer: keep it a guide, not a second README.
    let words = stoic::GUIDE.split_whitespace().count();
    assert!(words < 1500, "the guide has grown to {words} words");
}
