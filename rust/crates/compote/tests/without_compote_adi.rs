//! compote without compote-adi, the program that runs Apple's code: said before anything is
//! downloaded, and by doctor.

use std::path::Path;
use std::process::{Command, Output};

fn compote(folder: &Path, arguments: &[&str]) -> Output {
    compote_with(&folder.join("compote-adi"), folder, arguments)
}

fn compote_with(adi: &Path, folder: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_compote"))
        .args(arguments)
        .env("COMPOTE_ADI", adi)
        // Should compote ask for something all the same: nothing listens there.
        .env("ALL_PROXY", "http://127.0.0.1:9")
        .env("APPDATA", folder)
        .env("XDG_CONFIG_HOME", folder)
        .env("COMPOTE_TMPDIR", folder)
        .env("HOME", folder)
        .output()
        .unwrap()
}

#[test]
fn it_is_said_once_and_nothing_is_downloaded() {
    let folder = tempfile::tempdir().unwrap();
    let output = compote(folder.path(), &["ds", "anisette"]);
    assert!(!output.status.success());
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(errors.matches("COMPOTE_ADI names").count(), 1, "{errors}");
    assert!(!errors.contains("Downloading"), "{errors}");
    let cache = folder.path().join("sh.compote");
    assert!(!cache.join("anisette").exists());

    let report = compote(folder.path(), &["doctor", "--no-devices"]);
    let report = String::from_utf8_lossy(&report.stdout).into_owned();
    assert!(report.contains("compote-adi can't be used"), "{report}");
}

#[test]
fn a_compote_that_a_test_starts_does_not_reach_apple() {
    // Built with the workspace, as on CI.
    let adi = Path::new(env!("CARGO_BIN_EXE_compote"))
        .with_file_name(format!("compote-adi{}", std::env::consts::EXE_SUFFIX));
    if !adi.exists() {
        eprintln!("skipped: {} is not built", adi.display());
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let output = compote_with(&adi, folder.path(), &["ds", "anisette"]);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(errors.contains("A test must not reach Apple"), "{errors}");
}
