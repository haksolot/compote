//! Tests never reach Apple: a made-up identity that asks its servers to provision it, again and
//! again, looks like an attack, and the files are hundreds of megabytes.

use std::path::Path;

use crate::error::{Error, Result};

/// Fails in a test, and in a program that a test starts. Whatever is about to ask Apple for
/// something calls it first.
pub fn not_in_a_test() -> Result<()> {
    // cargo ends the names of tests with a hash, unlike those of the programs and the examples it
    // builds, wherever it puts them, and gives tests, not `cargo run`, the paths of the programs,
    // which the programs they start inherit.
    let test = std::env::current_exe().is_ok_and(|program| is_named_as_a_test(&program));
    let started_by_one =
        std::env::vars_os().any(|(name, _)| name.to_string_lossy().starts_with("CARGO_BIN_EXE_"));
    if test || started_by_one {
        return Err(Error::new("A test must not reach Apple's servers"));
    }
    Ok(())
}

fn is_named_as_a_test(program: &Path) -> bool {
    let name = program.file_stem().unwrap_or_default().to_string_lossy();
    name.rsplit_once('-').is_some_and(|(_, hash)| {
        hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_is_told_from_a_program_by_its_name() {
        // cargo 1.95, then 1.100, which has no `deps`.
        for test in [
            "target/debug/deps/compote-0a1b2c3d4e5f6789",
            "target/debug/build/compote/0a1b2c3d4e5f6789/out/compote-0a1b2c3d4e5f6789",
        ] {
            assert!(is_named_as_a_test(Path::new(test)), "{test}");
        }
        for program in [
            "compote",
            "compote-adi",
            "compote-0.2.0",
            "debug/examples/watch_probe",
        ] {
            assert!(!is_named_as_a_test(Path::new(program)), "{program}");
        }
        assert!(is_named_as_a_test(&std::env::current_exe().unwrap()));
    }

    #[test]
    fn a_test_does_not_download_apples_files() {
        let folder = tempfile::tempdir().unwrap();
        let error = crate::install_assets(folder.path()).unwrap_err();
        assert!(error.to_string().contains("A test must not"), "{error}");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
