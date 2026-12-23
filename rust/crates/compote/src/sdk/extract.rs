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
use super::filter::{self, Filter, Flavor};
use super::links::{self, PendingLink};
use super::{pbzx, xar};

pub struct Options {
    /// Read and filter, but write nothing.
    pub dry_run: bool,
    /// What to keep of Xcode.
    pub flavor: Flavor,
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
            flavor: Flavor::Slim,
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
    /// What these copies hold.
    pub copied_bytes: u64,
    pub copied_entries: u64,
    /// Symlinks left out, with the reason: target outside the SDK, or not representable.
    pub symlinks_skipped: Vec<(String, String)>,
    /// Paths whose name is not valid on Windows.
    pub invalid_names: Vec<String>,
    /// Paths that differ from an earlier one only by case.
    pub case_collisions: Vec<String>,
    /// Files written with Apple's hard-link placeholder instead of data: should stay empty.
    pub placeholders: Vec<String>,
}

/// Far more than an Xcode holds (27.3 has 10.4 GB in 167,526 entries): an archive beyond these
/// is made to fill the disk or the memory.
pub const MAX_BYTES: u64 = 60 << 30;
pub const MAX_ENTRIES: u64 = 2_000_000;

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
/// Between the two, `before_writing` is given the bytes that the second will write, and can
/// refuse. `progress` is called now and then with the pass (1 or 2), the bytes of the xip read so
/// far in that pass, and its size.
pub fn extract(
    xip: &Path,
    destination: &Path,
    options: &Options,
    before_writing: impl FnOnce(u64) -> Result<()>,
    mut progress: impl FnMut(u8, u64, u64),
) -> Result<Stats> {
    let filter = Filter::new(options.flavor);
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
    let (mut entries, mut archive_bytes, mut wanted_bytes) = (0u64, 0u64, 0u64);
    while let Some(header) = archive.next_header()? {
        report(1, &read, total, false);
        entries += 1;
        archive_bytes += header.file_size;
        if archive_bytes > MAX_BYTES || entries > MAX_ENTRIES {
            bail!("{} holds more than any Xcode: refusing it", xip.display());
        }
        if header.kind() == Kind::File
            && wants(&header.name)
            // A hard-linked set counts once.
            && (header.nlink <= 1 || needed.insert((header.dev, header.ino)))
        {
            wanted_bytes += header.file_size;
        }
    }
    report(1, &read, total, true);
    drop(archive);
    if !options.dry_run {
        before_writing(wanted_bytes)?;
    }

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
        if components.iter().any(|c| matches!(*c, "." | "..")) {
            bail!("The xip names a file outside of Xcode: {:?}", header.name);
        }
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
        links::make(&app, symlinks, &mut stats)?;
    }
    Ok(stats)
}

pub fn ensure_parent(path: &Path) -> Result<()> {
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
        // Never setuid, and always for its owner to read and replace.
        let mode = header.permissions() & 0o777 | 0o600;
        file.set_permissions(std::fs::Permissions::from_mode(mode))?;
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
        let mut announced = 0;
        let stats = extract(
            &xip,
            &out,
            &Options::default(),
            |bytes| {
                announced = bytes;
                Ok(())
            },
            |pass, read, total| {
                calls += 1;
                assert!(pass == 1 || pass == 2);
                assert!(read <= total);
            },
        )
        .unwrap();
        // The three files, and the one kept aside for its link.
        assert_eq!(announced, stats.bytes + 12);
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
        let stats = extract(
            &xip,
            &out,
            &options,
            |_| panic!("nothing is written"),
            |_, _, _| {},
        )
        .unwrap();
        assert!(!out.exists());
        assert_eq!(stats.files, 3);
        assert_eq!(stats.bytes, 8 + 2 + 11);
        assert_eq!(stats.hard_links, 2);
    }

    const SDKS: &str = "./Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/Developer/SDKs";

    /// Extracts an archive of `entries` (name, mode, data) in `<dir>/out`.
    fn extract_entries(dir: &Path, entries: &[(&str, u32, &[u8])]) -> Result<Stats> {
        let mut a = Vec::new();
        for (ino, (name, mode, data)) in entries.iter().enumerate() {
            entry(&mut a, name, *mode, ino as u32 + 1, 1, data);
        }
        trailer(&mut a);
        let xip = dir.join("Xcode.xip");
        let content = crate::sdk::pbzx::tests::pbzx(&a, 200);
        std::fs::write(&xip, crate::sdk::xar::tests::xar_with_content(&content)).unwrap();
        extract(
            &xip,
            &dir.join("out"),
            &Options::default(),
            |_| Ok(()),
            |_, _, _| {},
        )
    }

    #[test]
    fn a_full_sdk_keeps_developer_whole() {
        let dir = tempfile::tempdir().unwrap();
        let xip = dir.path().join("Xcode.xip");
        std::fs::write(&xip, sample_xip()).unwrap();
        let options = Options {
            flavor: Flavor::Full,
            ..Options::default()
        };
        let out = dir.path().join("out");
        extract(&xip, &out, &options, |_| Ok(()), |_, _, _| {}).unwrap();
        let contents = out.join("Xcode.app/Contents");
        assert!(contents.join("version.plist").is_file());
        assert!(!contents.join("MacOS").exists());
        let swift = contents.join("Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift");
        assert!(
            swift
                .join("macosx/prebuilt-modules/27.3/F.swiftmodule")
                .is_file()
        );
    }

    #[test]
    fn writes_nothing_when_there_is_no_room() {
        let dir = tempfile::tempdir().unwrap();
        let xip = dir.path().join("Xcode.xip");
        std::fs::write(&xip, sample_xip()).unwrap();
        let out = dir.path().join("out");
        let refuse = |_| bail!("no room");
        assert!(extract(&xip, &out, &Options::default(), refuse, |_, _, _| {}).is_err());
        assert!(!out.exists());
    }

    #[test]
    fn refuses_names_that_lead_outside() {
        let dir = tempfile::tempdir().unwrap();
        let name = format!("{SDKS}/../../../../../../../../evil");
        let result = extract_entries(
            dir.path(),
            &[
                (SDKS, S_IFDIR | 0o755, b""),
                (&name, S_IFREG | 0o644, b"evil"),
            ],
        );
        assert!(!dir.path().join("evil").exists());
        assert!(result.is_err());
    }

    #[test]
    fn links_never_lead_outside() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret");
        std::fs::create_dir_all(&secret).unwrap();
        std::fs::write(secret.join("key"), b"key").unwrap();
        let at = |name: &str| format!("{SDKS}/{name}");
        let absolute = secret.to_string_lossy().replace('\\', "/");
        let stats = extract_entries(
            dir.path(),
            &[
                (&at("a/b"), S_IFDIR | 0o755, b""),
                (&at("a/b/f"), S_IFREG | 0o644, b"f"),
                (
                    &at("direct"),
                    S_IFLNK | 0o755,
                    b"../../../../../../../../secret",
                ),
                (&at("direct/planted"), S_IFLNK | 0o755, b"../a/b/f"),
                (
                    &at("round"),
                    S_IFLNK | 0o755,
                    b"a/b/../../../../../../../../../../secret/key",
                ),
                (&at("absolute"), S_IFLNK | 0o755, absolute.as_bytes()),
                (&at("inside"), S_IFLNK | 0o755, b"a/b/f"),
            ],
        )
        .unwrap();
        let sdks = dir.path().join("out").join(&SDKS[2..]);
        assert!(!secret.join("planted").exists());
        for name in ["direct/key", "round", "absolute/key"] {
            assert!(std::fs::read(sdks.join(name)).is_err(), "{name}");
        }
        assert_eq!(std::fs::read(sdks.join("inside")).unwrap(), b"f");
        assert_eq!(stats.symlinks_skipped.len(), 3);
    }

    /// Without the privilege to make links, Windows gets a copy: one of the directory the link
    /// is in would never end.
    #[test]
    fn a_link_to_its_own_directory_ends() {
        let dir = tempfile::tempdir().unwrap();
        let result = extract_entries(
            dir.path(),
            &[
                (&format!("{SDKS}/a/f"), S_IFREG | 0o644, b"f"),
                (&format!("{SDKS}/a/loop"), S_IFLNK | 0o755, b"../a"),
            ],
        );
        let stats = result.unwrap();
        let a = dir.path().join("out").join(&SDKS[2..]).join("a");
        assert!(a.join("f").is_file());
        if a.join("loop").symlink_metadata().is_err() {
            assert_eq!(stats.symlinks_skipped.len(), 1);
        }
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
