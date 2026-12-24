//! `compote ... | head`: the reader of the output goes away before compote is done.

use std::process::{Command, Stdio};

#[test]
fn a_closed_pipe_ends_compote_without_a_panic() {
    let config = tempfile::tempdir().unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = Command::new(env!("CARGO_BIN_EXE_compote"))
        .args(["sdk", "status"])
        .env("APPDATA", config.path())
        .env("XDG_CONFIG_HOME", config.path())
        .stdout(writer)
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stderr, "", "status {:?}", output.status.code());
    // What a shell gives for a program that SIGPIPE ended.
    assert_eq!(output.status.code(), Some(141));
}
