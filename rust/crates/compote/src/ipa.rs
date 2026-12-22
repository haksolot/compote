//! `compote dev build --ipa`: packs a built `.app` into `Payload/<App>.app` in a zip beside it,
//! as the Swift implementation does, which moves the `.app` into the archive.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use zip::CompressionMethod;
use zip::write::{SimpleFileOptions, ZipWriter};

/// Packs `app` into `<app without .app>.ipa`, removes `app` and returns the .ipa's path.
pub fn package(app: &Path) -> Result<PathBuf> {
    if !app.is_dir() {
        bail!("{} is not an app bundle", app.display());
    }
    let ipa = app.with_extension("ipa");
    archive(app, "Payload", &ipa)?;
    std::fs::remove_dir_all(app).with_context(|| format!("Could not remove {}", app.display()))?;
    Ok(ipa)
}

/// Zips the directory `source` into `to`, under its own name in the folder `parent` of the
/// archive ("" for none).
pub fn archive(source: &Path, parent: &str, to: &Path) -> Result<()> {
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .with_context(|| format!("{} has no file name", source.display()))?;
    let partial = to.with_added_extension("partial");
    let prefix = match parent {
        "" => name.to_owned(),
        parent => format!("{parent}/{name}"),
    };
    let mut entries = Vec::new();
    walk(source, &prefix, &mut entries)?;
    let total: u64 = entries.iter().map(|e| e.size).sum();

    let mut zip = ZipWriter::new(
        File::create(&partial)
            .with_context(|| format!("Could not create {}", partial.display()))?,
    );
    let directory = SimpleFileOptions::default().unix_permissions(0o755);
    if !parent.is_empty() {
        zip.add_directory(format!("{parent}/"), directory)?;
    }
    let mut done = 0u64;
    let mut buffer = Vec::new();
    for entry in &entries {
        match &entry.kind {
            Kind::Directory => zip.add_directory(format!("{}/", entry.name), directory)?,
            Kind::Symlink(target) => zip.add_symlink(&entry.name, target, directory)?,
            Kind::File => {
                buffer.clear();
                File::open(&entry.path)
                    .and_then(|mut f| f.read_to_end(&mut buffer))
                    .with_context(|| format!("Could not read {}", entry.path.display()))?;
                let mode = if is_mach_o(&buffer) { 0o755 } else { 0o644 };
                zip.start_file(
                    &entry.name,
                    SimpleFileOptions::default()
                        .compression_method(CompressionMethod::Deflated)
                        .unix_permissions(mode)
                        .large_file(buffer.len() as u64 >= u32::MAX as u64),
                )?;
                zip.write_all(&buffer)?;
                done += entry.size;
                if let Some(percent) = (done * 100).checked_div(total) {
                    print!("\rPackaging... {percent}%");
                    let _ = std::io::stdout().flush();
                }
            }
        }
    }
    zip.finish()?;
    println!();

    if to.exists() {
        std::fs::remove_file(to).with_context(|| format!("Could not replace {}", to.display()))?;
    }
    std::fs::rename(&partial, to).with_context(|| format!("Could not write {}", to.display()))
}

enum Kind {
    Directory,
    File,
    Symlink(String),
}

struct Entry {
    path: PathBuf,
    name: String,
    kind: Kind,
    size: u64,
}

/// The entries under `dir`, named under `prefix`, sorted so the archive is reproducible.
fn walk(dir: &Path, prefix: &str, entries: &mut Vec<Entry>) -> Result<()> {
    entries.push(Entry {
        path: dir.to_owned(),
        name: prefix.to_owned(),
        kind: Kind::Directory,
        size: 0,
    });
    let mut children: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("Could not read {}", dir.display()))?
        .collect::<std::io::Result<_>>()?;
    children.sort_by_key(|c| c.file_name());
    for child in children {
        let path = child.path();
        let name = format!("{prefix}/{}", child.file_name().to_string_lossy());
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            let target = std::fs::read_link(&path)?;
            entries.push(Entry {
                path,
                name,
                kind: Kind::Symlink(target.to_string_lossy().replace('\\', "/")),
                size: 0,
            });
        } else if meta.is_dir() {
            walk(&path, &name, entries)?;
        } else {
            entries.push(Entry {
                path,
                name,
                kind: Kind::File,
                size: meta.len(),
            });
        }
    }
    Ok(())
}

/// Whether `data` starts like a Mach-O file or a fat binary, which must stay executable.
fn is_mach_o(data: &[u8]) -> bool {
    let Some(magic) = data.get(..4) else {
        return false;
    };
    let magic = u32::from_be_bytes([magic[0], magic[1], magic[2], magic[3]]);
    matches!(
        magic,
        0xfeed_face | 0xfeed_facf | 0xcefa_edfe | 0xcffa_edfe | 0xcafe_babe | 0xcafe_babf
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_the_app_under_payload_and_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Hello.app");
        std::fs::create_dir_all(app.join("Frameworks/Lib.framework")).unwrap();
        std::fs::write(app.join("Info.plist"), b"<plist/>").unwrap();
        std::fs::write(app.join("Hello"), [0xcf, 0xfa, 0xed, 0xfe, 1, 2, 3]).unwrap();
        std::fs::write(
            app.join("Frameworks/Lib.framework/Lib"),
            [0xcf, 0xfa, 0xed, 0xfe],
        )
        .unwrap();
        std::fs::write(app.join("Old.ipa"), b"x").unwrap();
        std::fs::write(dir.path().join("Hello.ipa"), b"stale").unwrap();

        let ipa = package(&app).unwrap();
        assert_eq!(ipa, dir.path().join("Hello.ipa"));
        assert!(!app.exists());
        assert!(!dir.path().join("Hello.ipa.partial").exists());

        let mut archive = zip::ZipArchive::new(File::open(&ipa).unwrap()).unwrap();
        let mut names = Vec::new();
        for i in 0..archive.len() {
            let file = archive.by_index(i).unwrap();
            names.push((file.name().to_owned(), file.unix_mode().map(|m| m & 0o777)));
        }
        assert_eq!(
            names,
            [
                ("Payload/".to_owned(), Some(0o755)),
                ("Payload/Hello.app/".to_owned(), Some(0o755)),
                ("Payload/Hello.app/Frameworks/".to_owned(), Some(0o755)),
                (
                    "Payload/Hello.app/Frameworks/Lib.framework/".to_owned(),
                    Some(0o755)
                ),
                (
                    "Payload/Hello.app/Frameworks/Lib.framework/Lib".to_owned(),
                    Some(0o755)
                ),
                ("Payload/Hello.app/Hello".to_owned(), Some(0o755)),
                ("Payload/Hello.app/Info.plist".to_owned(), Some(0o644)),
                ("Payload/Hello.app/Old.ipa".to_owned(), Some(0o644)),
            ]
        );
        let mut info = String::new();
        archive
            .by_name("Payload/Hello.app/Info.plist")
            .unwrap()
            .read_to_string(&mut info)
            .unwrap();
        assert_eq!(info, "<plist/>");
    }

    #[test]
    fn refuses_what_is_not_a_bundle() {
        let dir = tempfile::tempdir().unwrap();
        assert!(package(&dir.path().join("Missing.app")).is_err());
    }
}
