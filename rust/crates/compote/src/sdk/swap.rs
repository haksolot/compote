//! Replacing a directory without ever being without it: the new one is written beside it, then
//! takes its place in two renames. Cut short between the two, [`recover`] puts the former back.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

fn beside(directory: &Path, suffix: &str) -> PathBuf {
    let mut name = directory.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    directory.with_file_name(name)
}

fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn remove(path: &Path) -> Result<()> {
    if exists(path) {
        std::fs::remove_dir_all(path)
            .with_context(|| format!("Could not remove {}", path.display()))?;
    }
    Ok(())
}

/// Removes a former directory under the name of an unfinished one: `.old` is always whole, as
/// [`recover`] takes it for one.
fn discard(old: &Path, unfinished: &Path) -> Result<()> {
    remove(unfinished)?;
    if exists(old) {
        std::fs::rename(old, unfinished)
            .with_context(|| format!("Could not remove {}", old.display()))?;
        remove(unfinished)?;
    }
    Ok(())
}

/// Puts the former directory back when a replacement was cut short between its two renames.
pub fn recover(directory: &Path) {
    let old = beside(directory, ".old");
    if exists(&old) && !exists(directory) {
        let _ = std::fs::rename(old, directory);
    }
}

/// A directory being written beside the one it will replace; removed unless [`Self::commit`]
/// is reached.
pub struct Replacement {
    destination: PathBuf,
    path: PathBuf,
}

impl Replacement {
    /// Clears what a former replacement that was cut short left.
    pub fn new(destination: &Path) -> Result<Self> {
        recover(destination);
        let new = Self {
            destination: destination.to_owned(),
            path: beside(destination, ".tmp"),
        };
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Could not create {}", parent.display()))?;
        }
        discard(&beside(destination, ".old"), &new.path)?;
        std::fs::create_dir(&new.path)
            .with_context(|| format!("Could not create {}", new.path.display()))?;
        Ok(new)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Takes the place of the destination.
    pub fn commit(self) -> Result<()> {
        let old = beside(&self.destination, ".old");
        let replaces = exists(&self.destination);
        if replaces {
            std::fs::rename(&self.destination, &old).with_context(|| {
                format!(
                    "Could not replace {}, which stays as it was: is a build using it?",
                    self.destination.display()
                )
            })?;
        }
        if let Err(error) = std::fs::rename(&self.path, &self.destination) {
            recover(&self.destination);
            return Err(error)
                .with_context(|| format!("Could not write {}", self.destination.display()));
        }
        if replaces && let Err(error) = discard(&old, &self.path) {
            eprintln!("warning: {error:#}; the next install or update removes it");
        }
        Ok(())
    }
}

impl Drop for Replacement {
    fn drop(&mut self) {
        // After a commit nothing is there any more.
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Removes `directory`, and what replacements that were cut short left beside it. It goes
/// away at once: one that is half removed is never found under its name.
pub fn remove_all(directory: &Path) -> Result<()> {
    let going = beside(directory, ".tmp");
    discard(&beside(directory, ".old"), &going)?;
    std::fs::rename(directory, &going).with_context(|| {
        format!(
            "Could not remove {}: is a build using it?",
            directory.display()
        )
    })?;
    remove(&going)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory(path: &Path, contents: &str) {
        std::fs::create_dir_all(path).unwrap();
        std::fs::write(path.join("f"), contents).unwrap();
    }

    fn contents(path: &Path) -> String {
        std::fs::read_to_string(path.join("f")).unwrap()
    }

    #[test]
    fn replaces_only_at_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = dir.path().join("config/sdk");
        let new = Replacement::new(&sdk).unwrap();
        std::fs::write(new.path().join("f"), "1").unwrap();
        assert!(!sdk.exists());
        new.commit().unwrap();
        assert_eq!(contents(&sdk), "1");

        // Given up on: the former stays.
        let new = Replacement::new(&sdk).unwrap();
        std::fs::write(new.path().join("f"), "2").unwrap();
        assert_eq!(contents(&sdk), "1");
        drop(new);
        assert_eq!(contents(&sdk), "1");

        let new = Replacement::new(&sdk).unwrap();
        std::fs::write(new.path().join("f"), "3").unwrap();
        new.commit().unwrap();
        assert_eq!(contents(&sdk), "3");
        assert_eq!(
            std::fs::read_dir(dir.path().join("config"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn recovers_wherever_it_was_cut_short() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = dir.path().join("sdk");
        let (old, tmp) = (dir.path().join("sdk.old"), dir.path().join("sdk.tmp"));
        // While the new one was written.
        directory(&sdk, "former");
        directory(&tmp, "partial");
        recover(&sdk);
        assert_eq!(contents(&sdk), "former");
        // Between the two renames.
        std::fs::rename(&sdk, &old).unwrap();
        recover(&sdk);
        assert_eq!(contents(&sdk), "former");
        assert!(!old.exists());
        // While the former was removed: the new one is in place.
        directory(&old, "half removed");
        recover(&sdk);
        assert_eq!(contents(&sdk), "former");
        // And the next replacement clears it all.
        drop(Replacement::new(&sdk).unwrap());
        assert!(!old.exists() && !tmp.exists());
        assert_eq!(contents(&sdk), "former");
    }

    #[cfg(windows)]
    #[test]
    fn a_directory_in_use_stays() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sdk = dir.path().join("sdk");
        directory(&sdk, "former");
        let new = Replacement::new(&sdk).unwrap();
        std::fs::write(new.path().join("f"), "new").unwrap();
        let open = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(sdk.join("f"))
            .unwrap();
        assert!(new.commit().is_err());
        drop(open);
        assert_eq!(contents(&sdk), "former");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn removes_all_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = dir.path().join("sdk");
        for name in ["sdk", "sdk.old", "sdk.tmp"] {
            directory(&dir.path().join(name), "x");
        }
        remove_all(&sdk).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        assert!(remove_all(&sdk).is_err());
    }
}
