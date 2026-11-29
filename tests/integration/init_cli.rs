//! `stoic init` end to end, in a temporary folder.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stoic-init-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn stoic(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_stoic"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

const FILES: [&str; 4] = [
    "spec.stoic",
    ".gitattributes",
    "CODEOWNERS.stoic.example",
    ".github/workflows/stoic-verify.yml",
];

#[test]
fn a_fresh_project_compiles_and_locks() {
    let dir = scratch("fresh");
    let o = stoic(&dir, &["init"]);
    assert!(o.status.success(), "{}", text(&o));
    for f in FILES {
        assert!(dir.join(f).is_file(), "{f} missing");
        assert!(
            text(&o).contains(&format!("created    {f}")),
            "{}",
            text(&o)
        );
    }
    let out = text(&o);
    for step in [
        "stoic spec.stoic",
        "stoic lock .",
        "results.txt",
        "stoic verify results.txt --run \"<your test command>\"",
    ] {
        assert!(out.contains(step), "next steps lack {step}:\n{out}");
    }
    assert!(!out.contains("cd "), "{out}");

    let workflow = std::fs::read_to_string(dir.join(".github/workflows/stoic-verify.yml")).unwrap();
    let shipped = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("editors/ci/stoic-verify.yml"),
    )
    .unwrap();
    assert_eq!(workflow, shipped);
    let attrs = std::fs::read_to_string(dir.join(".gitattributes")).unwrap();
    assert!(
        attrs.lines().any(|l| l == "stoic.lock merge=binary"),
        "{attrs}"
    );

    let o = stoic(&dir, &["spec.stoic"]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("A form `signup`"), "{}", text(&o));
    let o = stoic(&dir, &["lock", "."]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("locked 9 tests from 1 file(s)"),
        "{}",
        text(&o)
    );
    assert!(dir.join("stoic.lock").is_file());
    let o = stoic(&dir, &["fmt", "--check", "."]);
    assert!(o.status.success(), "{}", text(&o));
}

#[test]
fn rerunning_skips_everything_and_force_overwrites() {
    let dir = scratch("rerun");
    assert!(stoic(&dir, &["init"]).status.success());
    let mine = "<button @click=\"mine\" />\n";
    std::fs::write(dir.join("spec.stoic"), mine).unwrap();
    std::fs::write(dir.join(".gitattributes"), "* text=auto\n").unwrap();

    let o = stoic(&dir, &["init"]);
    assert!(o.status.success(), "{}", text(&o));
    for f in FILES {
        assert!(
            text(&o).contains(&format!("skipped    {f} (it already exists")),
            "{}",
            text(&o)
        );
    }
    assert!(!text(&o).contains("created"), "{}", text(&o));
    assert_eq!(
        std::fs::read_to_string(dir.join("spec.stoic")).unwrap(),
        mine
    );
    assert_eq!(
        std::fs::read_to_string(dir.join(".gitattributes")).unwrap(),
        "* text=auto\n"
    );

    let o = stoic(&dir, &["init", "--force"]);
    assert!(o.status.success(), "{}", text(&o));
    for f in FILES {
        assert!(
            text(&o).contains(&format!("overwrote  {f}")),
            "{}",
            text(&o)
        );
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("spec.stoic")).unwrap(),
        stoic::init::SPEC
    );
}

#[test]
fn init_into_a_new_folder() {
    let dir = scratch("folder");
    let o = stoic(&dir, &["init", "app/specs"]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(dir.join("app/specs/spec.stoic").is_file());
    assert!(
        dir.join("app/specs/.github/workflows/stoic-verify.yml")
            .is_file()
    );
    assert!(text(&o).contains("cd app/specs"), "{}", text(&o));

    let o = stoic(&dir, &["init", "a", "b"]);
    assert_eq!(o.status.code(), Some(2));
}
