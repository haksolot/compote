//! What an SDK is made from: Xcode.xip, an extracted Xcode.app, or a darwin.xtoolsdk that
//! `compote sdk build` made. The two directories are copied, never changed.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use super::extract::{MAX_BYTES, MAX_ENTRIES, Options, Stats, ensure_parent, valid_on_windows};
use super::filter::Filter;
use super::links::{self, PendingLink};

#[derive(Debug, PartialEq)]
pub enum Source {
    Xip(PathBuf),
    App(PathBuf),
    Bundle(PathBuf),
}

impl Source {
    /// Looks at what `path` is, whatever its name.
    pub fn open(path: &Path) -> Result<Self> {
        let metadata = std::fs::metadata(path)
            .with_context(|| format!("Could not read {}", path.display()))?;
        if metadata.is_dir() {
            if path.join("Contents/Developer").is_dir() {
                return Ok(Self::App(path.to_owned()));
            }
            if path.join("Xcode.app/Contents/Developer").is_dir() {
                return Ok(Self::Bundle(path.to_owned()));
            }
            bail!(
                "{} is neither an Xcode.app (it has no Contents/Developer) nor a darwin.xtoolsdk \
                 (it has no Xcode.app)",
                path.display()
            );
        }
        let mut magic = Vec::new();
        std::io::Read::read_to_end(
            &mut std::io::Read::take(std::fs::File::open(path)?, 4),
            &mut magic,
        )?;
        if magic != b"xar!" {
            bail!("{} is not a valid XIP file", path.display());
        }
        Ok(Self::Xip(path.to_owned()))
    }

    pub fn path(&self) -> &Path {
        match self {
            Self::Xip(path) | Self::App(path) | Self::Bundle(path) => path,
        }
    }

    /// Whether it lacks what an update in place would need.
    pub fn is_slim(&self) -> bool {
        matches!(self, Self::Bundle(path) if path.join("slim-marker").exists())
    }
}

/// A file or directory to copy: its path, and its components inside Xcode.app.
struct Found {
    path: PathBuf,
    components: Vec<String>,
    kind: std::fs::FileType,
    size: u64,
}

/// Calls `each` with everything of `app` that `filter` keeps, directories before what is in
/// them. Links are not followed.
fn walk(
    app: &Path,
    filter: &Filter,
    unreadable: &mut Vec<String>,
    mut each: impl FnMut(Found) -> Result<()>,
) -> Result<()> {
    let mut pending = vec![(app.to_owned(), Vec::<String>::new())];
    let mut entries = 0u64;
    while let Some((directory, parents)) = pending.pop() {
        let listing = std::fs::read_dir(&directory)
            .with_context(|| format!("Could not read {}", directory.display()))?;
        for entry in listing {
            let entry = entry?;
            let mut components = parents.clone();
            match entry.file_name().into_string() {
                Ok(name) => components.push(name),
                Err(name) => {
                    unreadable.push(directory.join(name).display().to_string());
                    continue;
                }
            }
            let names: Vec<&str> = components.iter().map(String::as_str).collect();
            if !filter.wants(&names) {
                continue;
            }
            entries += 1;
            if entries > MAX_ENTRIES {
                bail!("{} holds more than any Xcode: refusing it", app.display());
            }
            // Not followed: that of the link itself.
            let metadata = entry.metadata()?;
            let kind = metadata.file_type();
            if kind.is_dir() {
                pending.push((entry.path(), components.clone()));
            }
            each(Found {
                path: entry.path(),
                components,
                kind,
                size: if kind.is_file() { metadata.len() } else { 0 },
            })?;
        }
    }
    Ok(())
}

/// Copies the SDK paths of the Xcode.app `app` under `destination` (which gets
/// `Xcode.app/...`), as [`super::extract::extract`] does from a xip.
pub fn copy_app(
    app: &Path,
    destination: &Path,
    options: &Options,
    before_writing: impl FnOnce(u64) -> Result<()>,
    mut progress: impl FnMut(u8, u64, u64),
) -> Result<Stats> {
    let app = app
        .canonicalize()
        .with_context(|| format!("Could not read {}", app.display()))?;
    let filter = Filter::new(options.flavor);
    let mut total = 0u64;
    walk(&app, &filter, &mut Vec::new(), |found| {
        total += found.size;
        if total > MAX_BYTES {
            bail!("{} holds more than any Xcode: refusing it", app.display());
        }
        Ok(())
    })?;
    if !options.dry_run {
        before_writing(total)?;
    }

    let mut stats = Stats::default();
    let mut symlinks = Vec::new();
    let mut unreadable = Vec::new();
    let root = destination.join("Xcode.app");
    let mut last_report = Instant::now();
    walk(&app, &filter, &mut unreadable, |found| {
        stats.entries += 1;
        stats.archive_bytes += found.size;
        if last_report.elapsed() > Duration::from_millis(500) {
            progress(2, stats.archive_bytes.min(total), total);
            last_report = Instant::now();
        }
        let relative = found.components.join("/");
        // A name of another system's: what is below it fails the same test.
        if let Some(bad) = found.components.iter().find(|c| !valid_on_windows(c)) {
            stats.invalid_names.push(format!("{relative} ({bad:?})"));
            if cfg!(windows) {
                return Ok(());
            }
        }
        let path = found.components.iter().fold(root.clone(), |p, c| p.join(c));
        if found.kind.is_symlink() {
            stats.symlinks += 1;
            let target = std::fs::read_link(&found.path)?;
            let mut target = target.to_string_lossy().into_owned();
            if cfg!(windows) {
                target = target.replace('\\', "/");
            }
            symlinks.push(PendingLink {
                path,
                name: relative,
                target,
            });
        } else if found.kind.is_dir() {
            stats.directories += 1;
            if !options.dry_run {
                std::fs::create_dir_all(&path)
                    .with_context(|| format!("Could not create {}", path.display()))?;
            }
        } else if found.kind.is_file() {
            stats.files += 1;
            stats.bytes += found.size;
            if !options.dry_run {
                ensure_parent(&path)?;
                std::fs::copy(&found.path, &path).with_context(|| {
                    format!(
                        "Could not copy {} to {}",
                        found.path.display(),
                        path.display()
                    )
                })?;
            }
        } else {
            stats
                .symlinks_skipped
                .push((relative, "special file".into()));
        }
        Ok(())
    })?;
    stats.invalid_names.extend(unreadable);
    if !options.dry_run {
        links::make(&root, symlinks, &mut stats)?;
    }
    progress(2, total, total);
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::guard::tests::link;
    use crate::sdk::filter::Flavor;

    fn write(path: PathBuf, contents: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    fn copy(app: &Path, out: &Path, flavor: Flavor) -> Stats {
        let options = Options {
            flavor,
            ..Options::default()
        };
        copy_app(app, out, &options, |_| Ok(()), |_, _, _| {}).unwrap()
    }

    #[test]
    fn tells_the_three_sources() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("sdk");
        let app = bundle.join("Xcode.app");
        std::fs::create_dir_all(app.join("Contents/Developer")).unwrap();
        let xip = dir.path().join("x");
        std::fs::write(&xip, b"xar!....").unwrap();
        assert_eq!(Source::open(&app).unwrap(), Source::App(app.clone()));
        assert_eq!(Source::open(&xip).unwrap(), Source::Xip(xip));
        assert!(!Source::open(&bundle).unwrap().is_slim());
        std::fs::write(bundle.join("slim-marker"), b"").unwrap();
        assert!(Source::open(&bundle).unwrap().is_slim());

        let other = dir.path().join("short");
        std::fs::write(&other, b"xa").unwrap();
        for path in [other, dir.path().to_owned(), dir.path().join("none")] {
            assert!(Source::open(&path).is_err(), "{}", path.display());
        }
    }

    #[test]
    fn copies_what_the_flavor_keeps() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Xcode-beta.app");
        let sdks = "Contents/Developer/Platforms/iPhoneOS.platform/Developer/SDKs";
        write(app.join("Contents/version.plist"), "v");
        write(app.join("Contents/MacOS/Xcode"), "no");
        write(app.join("Contents/Developer/usr/bin/tool"), "tool");
        write(app.join(sdks).join("iPhoneOS.sdk/f"), "file");
        let slim = copy(&app, &dir.path().join("slim"), Flavor::Slim);
        let full = copy(&app, &dir.path().join("full"), Flavor::Full);
        assert_eq!((slim.files, slim.bytes), (2, 5));
        assert_eq!((full.files, full.bytes), (3, 9));
        for (out, tool) in [("slim", false), ("full", true)] {
            let out = dir.path().join(out).join("Xcode.app");
            assert!(out.join(sdks).join("iPhoneOS.sdk/f").is_file());
            assert_eq!(out.join("Contents/Developer/usr/bin/tool").exists(), tool);
            assert!(!out.join("Contents/MacOS").exists());
        }
        // The source is as it was.
        assert!(app.join("Contents/MacOS/Xcode").is_file());
    }

    #[test]
    fn follows_no_link_of_the_source() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Xcode.app");
        let developer = app.join("Contents/Developer");
        write(developer.join("f"), "f");
        write(dir.path().join("secret/key"), "key");
        link(&dir.path().join("secret"), &developer.join("out"));
        link(&developer, &developer.join("loop"));
        let stats = copy(&app, &dir.path().join("sdk"), Flavor::Full);
        let copied = dir.path().join("sdk/Xcode.app/Contents/Developer");
        assert!(copied.join("f").is_file());
        assert!(copied.join("out").symlink_metadata().is_err());
        assert!(copied.join("loop").symlink_metadata().is_err());
        assert_eq!(stats.symlinks_skipped.len(), 2);
        assert!(dir.path().join("secret/key").is_file());
    }
}
