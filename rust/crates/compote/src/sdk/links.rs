//! The symlinks of an SDK, made once every file is in place. An archive or a bundle can come
//! from anyone: a link is made only when it leads inside the SDK, whatever links are on its way.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::extract::{MAX_BYTES, MAX_ENTRIES, Stats, ensure_parent};
use crate::build::guard;

/// A symlink to make once every file is in place.
pub struct PendingLink {
    pub path: PathBuf,
    /// Its path inside Xcode.app, for reports.
    pub name: String,
    pub target: String,
}

/// Where a link leads.
#[derive(Debug, PartialEq)]
enum Lead {
    /// To this file or directory of the SDK.
    Inside(PathBuf),
    /// To nothing yet; `plain` when no `..` follows the missing name, so that whatever is made
    /// there later cannot take the link outside.
    Missing {
        plain: bool,
    },
    Outside,
}

/// Follows `target` from `parent` as the system does, links included. `root` is canonical.
fn follow(root: &Path, parent: &Path, target: &str) -> Lead {
    // On Windows, `C:x`, `\x` and `..\x` are paths too.
    if target.is_empty() || target.starts_with('/') || cfg!(windows) && target.contains(['\\', ':'])
    {
        return Lead::Outside;
    }
    let Ok(mut here) = parent.canonicalize() else {
        return Lead::Outside;
    };
    if !here.starts_with(root) {
        return Lead::Outside;
    }
    let mut missing = false;
    let mut plain = true;
    for component in target.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                plain &= !missing;
                here.pop();
                if !here.starts_with(root) {
                    return Lead::Outside;
                }
            }
            name => {
                here.push(name);
                match here.symlink_metadata() {
                    Ok(metadata) if metadata.is_symlink() => match here.canonicalize() {
                        Ok(real) if real.starts_with(root) => here = real,
                        Ok(_) => return Lead::Outside,
                        Err(_) => missing = true,
                    },
                    Ok(_) => {}
                    Err(_) => missing = true,
                }
            }
        }
    }
    if missing {
        Lead::Missing { plain }
    } else {
        Lead::Inside(here)
    }
}

/// Makes the symlinks below `root`. On Windows a symlink is made for a file or a directory, so
/// its target must exist: links to links are made in passes, and links whose target is not in
/// the SDK are left out. A symlink Windows refuses (no Developer Mode) becomes a copy of its
/// target.
pub fn make(root: &Path, mut pending: Vec<PendingLink>, stats: &mut Stats) -> Result<()> {
    if pending.is_empty() {
        return Ok(());
    }
    let root = root
        .canonicalize()
        .with_context(|| format!("Could not read {}", root.display()))?;
    loop {
        let before = pending.len();
        let mut waiting = Vec::new();
        for link in pending {
            ensure_parent(&link.path)?;
            let parent = link.path.parent().context("symlink without a parent")?;
            match follow(&root, parent, &link.target) {
                Lead::Inside(real) => make_one(&link, &real, stats)?,
                Lead::Missing { .. } => waiting.push(link),
                Lead::Outside => {
                    let why = format!("its target {} is outside of the SDK", link.target);
                    stats.symlinks_skipped.push((link.name, why));
                }
            }
        }
        if waiting.len() == before || waiting.is_empty() {
            pending = waiting;
            break;
        }
        pending = waiting;
    }
    for link in pending {
        let parent = link.path.parent().context("symlink without a parent")?;
        if cfg!(unix) && follow(&root, parent, &link.target) == (Lead::Missing { plain: true }) {
            make_one(&link, Path::new(&link.target), stats)?;
        } else {
            let why = format!("target {} is not in the SDK", link.target);
            stats.symlinks_skipped.push((link.name, why));
        }
    }
    Ok(())
}

fn make_one(link: &PendingLink, real: &Path, stats: &mut Stats) -> Result<()> {
    if link.path.symlink_metadata().is_ok() {
        let why = "another entry has its name".to_owned();
        stats.symlinks_skipped.push((link.name.clone(), why));
        return Ok(());
    }
    if symlink(&link.target, real, &link.path).is_err() {
        if cfg!(unix) {
            bail!("Could not create the symlink {}", link.path.display());
        }
        if !copy(real, &link.path, stats)? {
            let why = format!("its target {} is a directory it is in", link.target);
            stats.symlinks_skipped.push((link.name.clone(), why));
            return Ok(());
        }
        stats.symlinks_copied += 1;
    }
    Ok(())
}

#[cfg(unix)]
fn symlink(target: &str, _real: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn symlink(target: &str, real: &Path, link: &Path) -> std::io::Result<()> {
    let target = target.replace('/', "\\");
    if real.is_dir() {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

/// Copies what a link leads to in its place; false when that holds the link itself.
fn copy(real: &Path, link: &Path, stats: &mut Stats) -> Result<bool> {
    let parent = link.parent().context("symlink without a parent")?;
    if parent.canonicalize()?.starts_with(real) {
        return Ok(false);
    }
    // Copies of copies double at each link: they count towards the limits.
    measure(real, stats)?;
    guard::copy_recursively(real, link)
        .with_context(|| format!("Could not copy {} to {}", real.display(), link.display()))?;
    Ok(true)
}

fn measure(path: &Path, stats: &mut Stats) -> Result<()> {
    let metadata = path.symlink_metadata()?;
    stats.copied_entries += 1;
    if metadata.is_file() {
        stats.copied_bytes += metadata.len();
    }
    if stats.copied_bytes > MAX_BYTES || stats.copied_entries > MAX_ENTRIES {
        bail!("The links of this SDK would take more space than any Xcode");
    }
    if metadata.is_dir() {
        for entry in std::fs::read_dir(path)? {
            measure(&entry?.path(), stats)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::guard::tests::link as directory_link;

    #[test]
    fn follows_links_as_the_system_does() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir_all(root.join("a/b/c")).unwrap();
        std::fs::create_dir_all(dir.path().join("other")).unwrap();
        std::fs::write(root.join("a/f"), b"f").unwrap();
        directory_link(&root.join("a/b/c"), &root.join("a/deep"));
        directory_link(&root.join("a"), &root.join("a/b/c/up"));
        directory_link(&dir.path().join("other"), &root.join("out"));
        let root = root.canonicalize().unwrap();
        let a = root.join("a");
        for (target, inside) in [
            ("f", "a/f"),
            ("./b//c", "a/b/c"),
            ("../a/f", "a/f"),
            // `..` leaves the directory the link leads to, not the one it is in.
            ("deep/../../f", "a/f"),
            ("deep/up/f", "a/f"),
        ] {
            let expected = Lead::Inside(inside.split('/').fold(root.clone(), |p, c| p.join(c)));
            assert_eq!(follow(&root, &a, target), expected, "{target}");
        }
        for target in [
            "",
            "/etc",
            "../..",
            "../../root/a/f",
            "../out",
            "../out/x",
            "deep/up/../..",
        ] {
            assert_eq!(follow(&root, &a, target), Lead::Outside, "{target}");
        }
        assert_eq!(follow(&root, &a, "new/x"), Lead::Missing { plain: true });
        assert_eq!(
            follow(&root, &a, "new/../x"),
            Lead::Missing { plain: false }
        );
        assert_eq!(follow(&root, &root.join("out"), "x"), Lead::Outside);
        if cfg!(windows) {
            for target in ["..\\..\\x", "C:x", "\\\\host\\share"] {
                assert_eq!(follow(&root, &a, target), Lead::Outside, "{target}");
            }
        }
    }

    #[test]
    fn copies_stand_in_for_links() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/b/f"), b"file").unwrap();
        let mut stats = Stats::default();
        assert!(!copy(&root.join("a"), &root.join("a/b/loop"), &mut stats).unwrap());
        assert!(!root.join("a/b/loop").exists());
        assert!(copy(&root.join("a/b"), &root.join("c"), &mut stats).unwrap());
        assert_eq!(std::fs::read(root.join("c/f")).unwrap(), b"file");
        assert_eq!((stats.copied_bytes, stats.copied_entries), (4, 2));
        stats.copied_bytes = MAX_BYTES;
        assert!(copy(&root.join("a/b"), &root.join("d"), &mut stats).is_err());
        assert!(!root.join("d").exists());
    }
}
