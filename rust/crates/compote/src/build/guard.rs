//! Keeps what a project names inside the directories compote writes to: a project can come from
//! anyone, and its names become paths that builds create, overwrite and remove.

use std::path::{Component, Path, PathBuf};

use anyhow::{Result, bail};
use sha2::{Digest, Sha256};

/// Whether `name` is one plain file name, on every system: a project is shared between them.
fn is_plain(name: &str) -> bool {
    // Windows drops dots and spaces at the end: `.. ` is `..` there.
    if name.is_empty() || name.ends_with(['.', ' ']) {
        return false;
    }
    if name
        .chars()
        .any(|c| matches!(c, '/' | '\\' | ':') || c.is_control())
    {
        return false;
    }
    // `NUL`, and `nul.txt` too, are devices in any directory of Windows.
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_uppercase();
    let numbered = ["COM", "LPT"].iter().any(|device| {
        stem.strip_prefix(device).is_some_and(|n| {
            let mut n = n.chars();
            matches!(n.next(), Some('0'..='9' | '¹' | '²' | '³')) && n.next().is_none()
        })
    });
    !numbered
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
}

/// Refuses a name that is not one plain file name. `what` says what it names.
pub fn plain_name(what: &str, name: &str) -> Result<()> {
    if !is_plain(name) {
        bail!(
            "{what} is '{name}', which can't be the name of a file: it must not be empty, hold '/', '\\' or ':', end with a dot or a space, or be a device of Windows."
        );
    }
    Ok(())
}

/// A plain name for a directory of compote's own, for names that Xcode lets hold anything.
pub fn directory_name(name: &str) -> String {
    if is_plain(name) {
        return name.to_owned();
    }
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    let digest = Sha256::digest(name.as_bytes());
    let digest: String = digest[..4].iter().map(|b| format!("{b:02x}")).collect();
    format!("{safe}-{digest}")
}

/// Refuses to write or remove `path` unless it is below `zone`, with no link on the way from
/// `zone`, itself included, to it: a project can bring links in a directory of compote's.
pub fn inside(zone: &Path, path: &Path) -> Result<()> {
    let Ok(below) = path.strip_prefix(zone) else {
        bail!("{} is outside of {}", path.display(), zone.display());
    };
    if below.as_os_str().is_empty()
        || !below
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        bail!("{} is outside of {}", path.display(), zone.display());
    }
    let mut here = zone.to_owned();
    refuse_link(&here)?;
    for component in below.components() {
        here.push(component);
        refuse_link(&here)?;
    }
    Ok(())
}

/// Junctions of Windows are links too.
fn refuse_link(path: &Path) -> Result<()> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        bail!(
            "{} is a link, and compote does not write through links in its build directory: remove it.",
            path.display()
        );
    }
    Ok(())
}

/// A directory of a former build below `compote` in the project's directory `root`: it holds no
/// link, at any depth, that a write would go through. What is in `swiftpm`, the build directory
/// of SwiftPM's, is its own: it makes links there.
pub fn output(root: &Path, path: &Path, swiftpm: Option<&Path>) -> Result<()> {
    inside(&root.join("compote"), path)?;
    if path.is_dir() {
        no_links(path, swiftpm)?;
    }
    Ok(())
}

fn no_links(directory: &Path, swiftpm: Option<&Path>) -> Result<()> {
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            refuse_link(&path)?;
        }
        if kind.is_dir() && Some(path.as_path()) != swiftpm {
            no_links(&path, swiftpm)?;
        }
    }
    Ok(())
}

/// Removes a directory of a former build, if it is there.
pub fn remove_directory(zone: &Path, path: &Path) -> Result<()> {
    inside(zone, path)?;
    if path.exists() {
        std::fs::remove_dir_all(path)
            .map_err(|e| anyhow::anyhow!("Could not remove {}: {e}", path.display()))?;
    }
    Ok(())
}

/// Copies a file or a directory. Links are followed, and what they lead to is copied: the copy
/// has none. A directory that would be copied into itself is refused.
pub fn copy_recursively(source: &Path, destination: &Path) -> Result<()> {
    if source.is_dir() {
        // The destination may not be there yet: its first parent that is.
        let mut existing = destination;
        while !existing.exists() {
            match existing.parent() {
                Some(parent) => existing = parent,
                None => break,
            }
        }
        if let (Ok(from), Ok(to)) = (source.canonicalize(), existing.canonicalize())
            && to.starts_with(&from)
        {
            bail!(
                "{} holds the directory it would be copied to, {}",
                source.display(),
                destination.display()
            );
        }
    }
    copy(source, destination, &mut Vec::new())
}

fn copy(source: &Path, destination: &Path, parents: &mut Vec<PathBuf>) -> Result<()> {
    if !source.is_dir() {
        std::fs::copy(source, destination)?;
        return Ok(());
    }
    let real = source.canonicalize()?;
    if parents.contains(&real) {
        bail!("{} is a link to a directory it is in", source.display());
    }
    parents.push(real);
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        copy(&entry.path(), &destination.join(entry.file_name()), parents)?;
    }
    parents.pop();
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A link to a directory: a junction on Windows, where symbolic links need a privilege.
    pub fn link(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        {
            let status = std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                // `/` starts an option of mklink's.
                .arg(link.to_string_lossy().replace('/', "\\"))
                .arg(target.to_string_lossy().replace('/', "\\"))
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
        }
    }

    #[test]
    fn tells_plain_names() {
        for name in [
            "App.app", "My App", "Café", "a..b", ".hidden", "console", "COM10", "x-é+1",
        ] {
            assert!(is_plain(name), "{name}");
            assert_eq!(directory_name(name), name);
        }
        for name in [
            "",
            ".",
            "..",
            "...",
            ".. ",
            "a/b",
            "a\\b",
            "C:",
            "C:x",
            "a\0b",
            "a\nb",
            "nul",
            "NUL.app",
            "Com1",
            "lpt9.txt",
            "con .x",
            "/",
            "\\\\host\\x",
        ] {
            assert!(!is_plain(name), "{name:?}");
            assert!(is_plain(&directory_name(name)), "{name:?}");
        }
        assert_ne!(directory_name("a/b"), directory_name("a\\b"));
    }

    #[test]
    fn inside_follows_neither_dots_nor_links() {
        let dir = tempfile::tempdir().unwrap();
        let zone = dir.path().join("zone");
        std::fs::create_dir_all(zone.join("a")).unwrap();
        std::fs::create_dir_all(dir.path().join("other/a")).unwrap();
        assert!(inside(&zone, &zone.join("a/new")).is_ok());
        for path in ["", "a/../..", "../other", "a/../../other/a"] {
            assert!(inside(&zone, &zone.join(path)).is_err(), "{path}");
        }
        assert!(inside(&zone, &dir.path().join("other")).is_err());
        link(&dir.path().join("other"), &zone.join("link"));
        assert!(inside(&zone, &zone.join("link/a")).is_err());
        assert!(remove_directory(&zone, &zone.join("link")).is_err());
        assert!(dir.path().join("other/a").is_dir());
    }

    #[test]
    fn copies_end() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        std::fs::create_dir_all(from.join("sub")).unwrap();
        std::fs::write(from.join("sub/x"), "x").unwrap();
        copy_recursively(&from, &dir.path().join("to")).unwrap();
        assert!(dir.path().join("to/sub/x").is_file());
        assert!(copy_recursively(&from, &from.join("sub/deeper/copy")).is_err());
        // A link to a directory elsewhere is copied as a directory.
        link(&dir.path().join("to"), &from.join("elsewhere"));
        copy_recursively(&from, &dir.path().join("second")).unwrap();
        let copied = dir.path().join("second/elsewhere");
        assert!(copied.join("sub/x").is_file());
        assert!(!std::fs::symlink_metadata(copied).unwrap().is_symlink());
        // And one to its own parent stops the copy.
        link(&from, &from.join("sub/loop"));
        assert!(copy_recursively(&from, &dir.path().join("third")).is_err());
    }
}
