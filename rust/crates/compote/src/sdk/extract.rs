//! Streams a xip into a directory, writing only the paths the [`Filter`] keeps: xar, then
//! pbzx chunks decompressed in parallel, then the cpio entries, one by one.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

use super::cpio::{self, Kind};
use super::filter::{self, Filter};
use super::{pbzx, xar};

pub struct Options {
    /// Read and filter, but write nothing.
    pub dry_run: bool,
    /// Threads decompressing chunks.
    pub threads: usize,
    /// Chunks held at once (16 MiB each once decompressed in Xcode's xip).
    pub in_flight: usize,
}

impl Default for Options {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        let threads = cores.clamp(1, 4);
        Self {
            dry_run: false,
            threads,
            in_flight: threads * 2,
        }
    }
}

/// What an extraction did.
#[derive(Debug, Default)]
pub struct Stats {
    pub entries: u64,
    pub archive_bytes: u64,
    pub directories: u64,
    pub files: u64,
    pub bytes: u64,
    /// Later members of a hard-linked set, made as hard links (or copies) of the first.
    pub hard_links: u64,
    /// First members of a hard-linked set left out of the SDK but kept aside, because a
    /// later member is in the SDK and carries no data.
    pub kept_aside: u64,
    pub symlinks: u64,
    /// Symlinks that could not be made and were replaced by a copy of their target.
    pub symlinks_copied: u64,
    /// Symlinks left out, with the reason: target outside the SDK, or not representable.
    pub symlinks_skipped: Vec<(String, String)>,
    /// Paths whose name is not valid on Windows.
    pub invalid_names: Vec<String>,
    /// Paths that differ from an earlier one only by case.
    pub case_collisions: Vec<String>,
    /// Files written with Apple's hard-link placeholder instead of data: should stay empty.
    pub placeholders: Vec<String>,
}

/// A symlink to make once every file is in place.
struct PendingLink {
    path: PathBuf,
    name: String,
    target: String,
}

/// The data of all but the first member of a hard-linked set in Xcode's archive: `NULLcanary`
/// then zeros, as long as the real file. The first member, wherever it is, has the data.
const PLACEHOLDER: &[u8] = b"NULLcanary";

/// Where first members of hard-linked sets that the SDK leaves out are kept until the end.
const ASIDE: &str = ".hard-links";

type Archive = cpio::Archive<BufReader<pbzx::Decoder>>;

fn open(xip: &Path, options: &Options, read: &Arc<AtomicU64>) -> Result<(Archive, u64)> {
    let mut input = File::open(xip).with_context(|| format!("Could not open {}", xip.display()))?;
    let files =
        xar::read_files(&mut input).with_context(|| format!("Could not read {}", xip.display()))?;
    let content = xar::content(&files)?.clone();
    input.seek(SeekFrom::Start(content.offset))?;
    let counting = Counting {
        inner: BufReader::with_capacity(1 << 20, input).take(content.length),
        read: Arc::clone(read),
    };
    let decoder = pbzx::Decoder::new(counting, options.threads, options.in_flight)?;
    Ok((
        cpio::Archive::new(BufReader::with_capacity(1 << 20, decoder)),
        content.length,
    ))
}

/// Extracts the SDK paths of `xip` under `destination` (which gets `Xcode.app/...`).
///
/// Xcode's archive stores a hard-linked file's data only in the first member of its set, and
/// that member can be outside the SDK (the Swift shims of iPhoneOS.sdk are linked to
/// WatchSimulator.sdk's, which comes first). So a first pass reads the headers and notes the
/// sets with a member in the SDK, and the second keeps their first member aside if needed.
///
/// `progress` is called now and then with the pass (1 or 2), the bytes of the xip read so
/// far in that pass, and its size.
pub fn extract(
    xip: &Path,
    destination: &Path,
    options: &Options,
    mut progress: impl FnMut(u8, u64, u64),
) -> Result<Stats> {
    let filter = Filter::default();
    let wants = |name: &str| {
        let components = filter::app_components(name);
        !components.is_empty() && filter.wants(&components)
    };
    let mut last_report = std::time::Instant::now();
    let mut report = |pass: u8, read: &AtomicU64, total: u64, force: bool| {
        if force || last_report.elapsed() > Duration::from_millis(500) {
            progress(pass, read.load(Ordering::Relaxed), total);
            last_report = std::time::Instant::now();
        }
    };

    // Pass 1: the hard-linked sets the SDK needs.
    let read = Arc::new(AtomicU64::new(0));
    let (mut archive, total) = open(xip, options, &read)?;
    let mut needed: HashSet<(u32, u32)> = HashSet::new();
    while let Some(header) = archive.next_header()? {
        report(1, &read, total, false);
        if header.kind() == Kind::File && header.nlink > 1 && wants(&header.name) {
            needed.insert((header.dev, header.ino));
        }
    }
    report(1, &read, total, true);
    drop(archive);

    // Pass 2: the files.
    let read = Arc::new(AtomicU64::new(0));
    let (mut archive, total) = open(xip, options, &read)?;
    let mut stats = Stats::default();
    let mut lower_paths: HashSet<String> = HashSet::new();
    let mut first_members: HashMap<(u32, u32), PathBuf> = HashMap::new();
    let mut symlinks: Vec<PendingLink> = Vec::new();
    let mut buffer = vec![0u8; 1 << 20];
    let app = destination.join("Xcode.app");
    let aside = destination.join(ASIDE);

    while let Some(header) = archive.next_header()? {
        stats.entries += 1;
        stats.archive_bytes += header.file_size;
        report(2, &read, total, false);
        let kind = header.kind();
        let key = (header.dev, header.ino);
        let linked = kind == Kind::File && header.nlink > 1 && needed.contains(&key);
        let first_member = linked && !first_members.contains_key(&key);
        let components = filter::app_components(&header.name);
        let mut wanted = !components.is_empty() && filter.wants(&components);
        let relative = components.join("/");
        if wanted && let Some(bad) = components.iter().find(|c| !valid_on_windows(c)) {
            stats.invalid_names.push(format!("{relative} ({bad:?})"));
            wanted = !cfg!(windows);
        }

        if !wanted {
            if first_member {
                let path = aside.join(format!("{}-{}", header.dev, header.ino));
                if !options.dry_run {
                    ensure_parent(&path)?;
                    let prefix = read_prefix(&mut archive, &header)?;
                    write_file(&mut archive, &path, &header, &prefix, &mut buffer)?;
                }
                first_members.insert(key, path);
                stats.kept_aside += 1;
            }
            continue;
        }

        if !lower_paths.insert(relative.to_lowercase()) && kind != Kind::Directory {
            stats.case_collisions.push(relative.clone());
        }
        let path = components.iter().fold(app.clone(), |p, c| p.join(c));

        match kind {
            Kind::Directory => {
                stats.directories += 1;
                if !options.dry_run {
                    std::fs::create_dir_all(&path)
                        .with_context(|| format!("Could not create {}", path.display()))?;
                }
            }
            Kind::Symlink => {
                stats.symlinks += 1;
                let target = String::from_utf8(archive.read_data(64 << 10)?)
                    .with_context(|| format!("The target of {relative} is not UTF-8"))?;
                symlinks.push(PendingLink {
                    path,
                    name: relative,
                    target,
                });
            }
            Kind::File => {
                let prefix = read_prefix(&mut archive, &header)?;
                if linked && !first_member && prefix == PLACEHOLDER {
                    stats.hard_links += 1;
                    if !options.dry_run {
                        ensure_parent(&path)?;
                        link_or_copy(&first_members[&key], &path)?;
                    }
                    continue;
                }
                if prefix == PLACEHOLDER {
                    stats.placeholders.push(relative.clone());
                }
                stats.files += 1;
                stats.bytes += header.file_size;
                if !options.dry_run {
                    ensure_parent(&path)?;
                    write_file(&mut archive, &path, &header, &prefix, &mut buffer)?;
                }
                if first_member {
                    first_members.insert(key, path);
                }
            }
            Kind::Other => {
                stats
                    .symlinks_skipped
                    .push((relative, format!("special file, mode {:o}", header.mode)));
            }
        }
    }
    report(2, &read, total, true);

    if !options.dry_run {
        if aside.exists() {
            std::fs::remove_dir_all(&aside)
                .with_context(|| format!("Could not remove {}", aside.display()))?;
        }
        make_symlinks(symlinks, &mut stats)?;
    }
    Ok(stats)
}

fn ensure_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.is_dir()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Could not create {}", parent.display()))?;
    }
    Ok(())
}

/// The first bytes of the entry's data, enough to tell a hard-link placeholder.
fn read_prefix<R: Read>(archive: &mut cpio::Archive<R>, header: &cpio::Header) -> Result<Vec<u8>> {
    let mut prefix = vec![0u8; header.file_size.min(PLACEHOLDER.len() as u64) as usize];
    archive
        .data()
        .read_exact(&mut prefix)
        .with_context(|| format!("Truncated archive at {}", header.name))?;
    Ok(prefix)
}

/// Writes the entry's data, of which `prefix` was already read.
fn write_file<R: Read>(
    archive: &mut cpio::Archive<R>,
    path: &Path,
    header: &cpio::Header,
    prefix: &[u8],
    buffer: &mut [u8],
) -> Result<()> {
    let mut file =
        File::create(path).with_context(|| format!("Could not create {}", path.display()))?;
    file.write_all(prefix)
        .with_context(|| format!("Could not write {}", path.display()))?;
    let mut data = archive.data();
    let mut written = prefix.len() as u64;
    loop {
        let n = data
            .read(buffer)
            .with_context(|| format!("Could not extract {}", path.display()))?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n])
            .with_context(|| format!("Could not write {}", path.display()))?;
        written += n as u64;
    }
    if written != header.file_size {
        bail!("Truncated archive at {}", path.display());
    }
    let _ = file.set_modified(UNIX_EPOCH + Duration::from_secs(header.mtime));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(header.permissions()))?;
    }
    Ok(())
}

fn link_or_copy(original: &Path, link: &Path) -> Result<()> {
    if link.symlink_metadata().is_ok() {
        std::fs::remove_file(link)?;
    }
    if std::fs::hard_link(original, link).is_err() {
        std::fs::copy(original, link).with_context(|| {
            format!(
                "Could not link or copy {} to {}",
                original.display(),
                link.display()
            )
        })?;
    }
    Ok(())
}

/// Makes the symlinks. On Windows a symlink is made for a file or a directory, so its target
/// must exist: links to links are made in passes, and links whose target is not in the SDK
/// are left out. A symlink Windows refuses (no Developer Mode) becomes a copy of its target.
fn make_symlinks(mut pending: Vec<PendingLink>, stats: &mut Stats) -> Result<()> {
    loop {
        let before = pending.len();
        let mut waiting = Vec::new();
        for link in pending {
            match make_symlink(&link, stats)? {
                Made::Yes => {}
                Made::TargetMissing => waiting.push(link),
            }
        }
        if waiting.is_empty() {
            return Ok(());
        }
        if waiting.len() == before {
            for link in waiting {
                if cfg!(windows) {
                    stats.symlinks_skipped.push((
                        link.name,
                        format!("target {} is not in the SDK", link.target),
                    ));
                }
            }
            return Ok(());
        }
        pending = waiting;
    }
}

enum Made {
    Yes,
    TargetMissing,
}

#[cfg(unix)]
fn make_symlink(link: &PendingLink, _stats: &mut Stats) -> Result<Made> {
    ensure_parent(&link.path)?;
    if link.path.symlink_metadata().is_ok() {
        std::fs::remove_file(&link.path)?;
    }
    std::os::unix::fs::symlink(&link.target, &link.path)
        .with_context(|| format!("Could not create the symlink {}", link.path.display()))?;
    Ok(Made::Yes)
}

#[cfg(windows)]
fn make_symlink(link: &PendingLink, stats: &mut Stats) -> Result<Made> {
    if link.target.starts_with('/') {
        stats.symlinks_skipped.push((
            link.name.clone(),
            format!("absolute target {}", link.target),
        ));
        return Ok(Made::Yes);
    }
    let target = link.target.replace('/', "\\");
    let parent = link.path.parent().context("symlink without a parent")?;
    let resolved = parent.join(&target);
    let Ok(metadata) = std::fs::metadata(&resolved) else {
        return Ok(Made::TargetMissing);
    };
    ensure_parent(&link.path)?;
    if link.path.symlink_metadata().is_ok() {
        remove_any(&link.path)?;
    }
    let made = if metadata.is_dir() {
        std::os::windows::fs::symlink_dir(&target, &link.path)
    } else {
        std::os::windows::fs::symlink_file(&target, &link.path)
    };
    if made.is_err() {
        copy_tree(&resolved, &link.path)?;
        stats.symlinks_copied += 1;
    }
    Ok(Made::Yes)
}

#[cfg(not(any(unix, windows)))]
fn make_symlink(link: &PendingLink, stats: &mut Stats) -> Result<Made> {
    stats
        .symlinks_skipped
        .push((link.name.clone(), "no symlinks on this platform".into()));
    Ok(Made::Yes)
}

#[cfg(windows)]
fn remove_any(path: &Path) -> Result<()> {
    let metadata = path.symlink_metadata()?;
    if metadata.is_dir() {
        std::fs::remove_dir_all(path)?;
    } else {
        std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))?;
    }
    Ok(())
}

/// Copies a file or a directory, following symlinks.
pub fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    let metadata = std::fs::metadata(from)?;
    if metadata.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        std::fs::copy(from, to)
            .with_context(|| format!("Could not copy {} to {}", from.display(), to.display()))?;
    }
    Ok(())
}

/// Whether a path component can be a file name on Windows.
pub fn valid_on_windows(name: &str) -> bool {
    if name.is_empty() || name.ends_with('.') && name != "." && name != ".." || name.ends_with(' ')
    {
        return false;
    }
    if name
        .chars()
        .any(|c| c < ' ' || matches!(c, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*'))
    {
        return false;
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    !reserved
}

struct Counting<R> {
    inner: R,
    read: Arc<AtomicU64>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sdk::cpio::tests::{entry, trailer};
    use crate::sdk::cpio::{S_IFDIR, S_IFLNK, S_IFREG};

    /// A small xip with an SDK file, a dropped file, symlinks and a hard-linked pair.
    pub fn sample_xip() -> Vec<u8> {
        let mut a = Vec::new();
        let dev = "./Xcode.app/Contents/Developer";
        let sdks = format!("{dev}/Platforms/iPhoneOS.platform/Developer/SDKs");
        let lib = format!("{dev}/Toolchains/XcodeDefault.xctoolchain/usr/lib");
        entry(&mut a, ".", S_IFDIR | 0o755, 1, 3, b"");
        entry(&mut a, "./Xcode.app", S_IFDIR | 0o755, 2, 3, b"");
        entry(&mut a, "./Xcode.app/Contents", S_IFDIR | 0o755, 3, 3, b"");
        entry(
            &mut a,
            "./Xcode.app/Contents/version.plist",
            S_IFREG | 0o644,
            4,
            1,
            b"<plist/>",
        );
        entry(
            &mut a,
            "./Xcode.app/Contents/MacOS",
            S_IFDIR | 0o755,
            5,
            2,
            b"",
        );
        entry(
            &mut a,
            "./Xcode.app/Contents/MacOS/Xcode",
            S_IFREG | 0o755,
            6,
            1,
            &[7u8; 5000],
        );
        entry(
            &mut a,
            &format!("{sdks}/iPhoneOS.sdk"),
            S_IFDIR | 0o755,
            7,
            2,
            b"",
        );
        entry(
            &mut a,
            &format!("{sdks}/iPhoneOS.sdk/SDKSettings.json"),
            S_IFREG | 0o644,
            8,
            1,
            b"{}",
        );
        entry(
            &mut a,
            &format!("{sdks}/iPhoneOS27.3.sdk"),
            S_IFLNK | 0o755,
            9,
            1,
            b"iPhoneOS.sdk",
        );
        entry(
            &mut a,
            &format!("{sdks}/Settings.json"),
            S_IFLNK | 0o755,
            10,
            1,
            b"iPhoneOS27.3.sdk/SDKSettings.json",
        );
        entry(
            &mut a,
            &format!("{sdks}/Outside"),
            S_IFLNK | 0o755,
            11,
            1,
            b"../../../../../MacOS/Xcode",
        );
        // As in Xcode's archive, only the first member of a hard-linked set has the data, the
        // others a placeholder as long. Here the first member is left out of the SDK.
        let placeholder = |len: usize| {
            let mut p = PLACEHOLDER.to_vec();
            p.resize(len, 0);
            p
        };
        let shared = b"shared data!";
        entry(
            &mut a,
            "./Xcode.app/Contents/MacOS/shared",
            S_IFREG | 0o644,
            12,
            3,
            shared,
        );
        entry(
            &mut a,
            &format!("{lib}/swift/a.dylib"),
            S_IFREG | 0o644,
            12,
            3,
            &placeholder(shared.len()),
        );
        entry(
            &mut a,
            "./Xcode.app/Contents/MacOS/shared2",
            S_IFREG | 0o644,
            12,
            3,
            &placeholder(shared.len()),
        );
        // Here it is in the SDK.
        entry(
            &mut a,
            &format!("{lib}/swift/b.swiftmodule"),
            S_IFREG | 0o644,
            13,
            2,
            b"module data",
        );
        entry(
            &mut a,
            &format!("{lib}/swift_static/b.swiftmodule"),
            S_IFREG | 0o644,
            13,
            2,
            &placeholder(11),
        );
        entry(
            &mut a,
            &format!("{lib}/swift/macosx/prebuilt-modules/27.3/F.swiftmodule"),
            S_IFREG | 0o644,
            14,
            1,
            b"x",
        );
        trailer(&mut a);
        crate::sdk::xar::tests::xar_with_content(&crate::sdk::pbzx::tests::pbzx(&a, 200))
    }

    #[test]
    fn extracts_only_the_sdk() {
        let dir = tempfile::tempdir().unwrap();
        let xip = dir.path().join("Xcode.xip");
        std::fs::write(&xip, sample_xip()).unwrap();
        let out = dir.path().join("out");
        let mut calls = 0;
        let stats = extract(&xip, &out, &Options::default(), |pass, read, total| {
            calls += 1;
            assert!(pass == 1 || pass == 2);
            assert!(read <= total);
        })
        .unwrap();
        assert!(calls >= 1);

        let app = out.join("Xcode.app/Contents");
        assert_eq!(
            std::fs::read(app.join("version.plist")).unwrap(),
            b"<plist/>"
        );
        assert!(!app.join("MacOS").exists());
        let sdks = app.join("Developer/Platforms/iPhoneOS.platform/Developer/SDKs");
        assert_eq!(
            std::fs::read(sdks.join("iPhoneOS27.3.sdk/SDKSettings.json")).unwrap(),
            b"{}"
        );
        assert_eq!(std::fs::read(sdks.join("Settings.json")).unwrap(), b"{}");
        let lib = app.join("Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib");
        assert_eq!(
            std::fs::read(lib.join("swift_static/b.swiftmodule")).unwrap(),
            b"module data"
        );
        assert!(!lib.join("swift/macosx/prebuilt-modules").exists());

        assert_eq!(
            std::fs::read(lib.join("swift/a.dylib")).unwrap(),
            b"shared data!"
        );
        assert!(!out.join(ASIDE).exists());
        assert_eq!(stats.entries, 17);
        assert_eq!(stats.hard_links, 2);
        assert_eq!(stats.kept_aside, 1);
        assert!(stats.placeholders.is_empty());
        assert_eq!(stats.symlinks, 3);
        assert!(stats.invalid_names.is_empty());
        if cfg!(windows) {
            // The target is in Xcode.app but not in the SDK.
            assert_eq!(
                stats.symlinks_skipped.len(),
                1,
                "{:?}",
                stats.symlinks_skipped
            );
        }
    }

    #[test]
    fn dry_run_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let xip = dir.path().join("Xcode.xip");
        std::fs::write(&xip, sample_xip()).unwrap();
        let out = dir.path().join("out");
        let options = Options {
            dry_run: true,
            ..Options::default()
        };
        let stats = extract(&xip, &out, &options, |_, _, _| {}).unwrap();
        assert!(!out.exists());
        assert_eq!(stats.files, 3);
        assert_eq!(stats.bytes, 8 + 2 + 11);
        assert_eq!(stats.hard_links, 2);
    }

    #[test]
    fn checks_windows_names() {
        for good in [
            "a.h",
            "Foo.framework",
            ".",
            "..",
            "console.h",
            "COM0",
            "a b",
        ] {
            assert!(valid_on_windows(good), "{good}");
        }
        for bad in [
            "a:b", "x?", "aux", "con.d", "NUL.txt", "com1", "LPT9.h", "end.", "end ", "a\\b",
            "q\"", "\u{1}",
        ] {
            assert!(!valid_on_windows(bad), "{bad}");
        }
    }
}
