//! Tests never reach Apple: a made-up identity that asks its servers to provision it, again and
//! again, looks like an attack, and the files are hundreds of megabytes.

use crate::error::{Error, Result};

/// Fails in a test, and in a program that a test starts. Whatever is about to ask Apple for
/// something calls it first.
pub fn not_in_a_test() -> Result<()> {
    // cargo puts tests in `deps`, unlike the programs and the examples it builds, and gives tests,
    // not `cargo run`, the paths of the programs, which the programs they start inherit.
    let test = std::env::current_exe().is_ok_and(|program| {
        program
            .parent()
            .is_some_and(|folder| folder.ends_with("deps"))
    });
    let started_by_one =
        std::env::vars_os().any(|(name, _)| name.to_string_lossy().starts_with("CARGO_BIN_EXE_"));
    if test || started_by_one {
        return Err(Error::new("A test must not reach Apple's servers"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_test_does_not_download_apples_files() {
        let folder = tempfile::tempdir().unwrap();
        let error = crate::install_assets(folder.path()).unwrap_err();
        assert!(error.to_string().contains("A test must not"), "{error}");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
