//! compote without compote-adi, the program that runs Apple's code: said before anything is
//! downloaded, and by doctor.

use std::process::{Command, Output};

fn compote(folder: &std::path::Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_compote"))
        .args(arguments)
        .env("COMPOTE_ADI", folder.join("compote-adi"))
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
