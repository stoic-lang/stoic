//! Closing stdout early (`stoic tests | head -1`) must exit quietly with a
//! non-zero status instead of panicking.
use std::io::Read;
use std::process::{Command, Stdio};

#[test]
fn closed_stdout_exits_quietly_and_not_zero() {
    let dir = std::env::temp_dir().join(format!("stoic-pipe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut src = String::new();
    for i in 0..3000 {
        src.push_str(&format!("<f:e{i} #x(+\"a{i}\") />\n"));
    }
    let file = dir.join("big.stoic");
    std::fs::write(&file, src).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_stoic"))
        .arg("tests")
        .arg(&file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Read one chunk, then close our end of the pipe.
    let mut out = child.stdout.take().unwrap();
    let mut buf = [0u8; 64];
    let _ = out.read(&mut buf).unwrap();
    drop(out);
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    let status = child.wait().unwrap();
    assert!(!err.contains("panicked"), "stderr: {err}");
    assert_ne!(
        status.code(),
        Some(0),
        "a closed pipe must not look like success"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
