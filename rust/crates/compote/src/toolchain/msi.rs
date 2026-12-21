//! Windows Installer packages (`.msi`), unpacked without installing them.
//!
//! An MSI is a database: its `File` table names each file, its `Component` table the directory
//! it goes in, its `Directory` table the tree, and its `Media` table the cabinet that holds it
//! (a file's member name in the cabinet is its `File` key). Unpacking writes the files of the
//! chosen cabinets under one directory of that tree, as `msiexec /a` would, without the
//! registry, the services or the custom actions of an install.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use msi::Select;

/// A file of the package and where it goes, relative to the unpacked root.
#[derive(Debug, Clone, PartialEq)]
pub struct PackageFile {
    pub key: String,
    pub path: PathBuf,
    pub size: u64,
    pub cabinet: String,
}

/// The files of `package` whose directory lies under the directory `root` (an id of its
/// `Directory` table), with their cabinet. Files outside `root` are an error. A directory a
/// custom action of type 35 sets to `[Other]` or `[Other]sub\dir` is taken as that one.
pub fn files<F: std::io::Read + std::io::Seek>(
    package: &mut msi::Package<F>,
    root: &str,
) -> Result<Vec<PackageFile>> {
    let mut directories = HashMap::new();
    for row in package.select_rows(Select::table("Directory"))? {
        directories.insert(
            text(&row["Directory"]),
            (
                row["Directory_Parent"].as_str().map(str::to_owned),
                text(&row["DefaultDir"]),
            ),
        );
    }
    if package.has_table("CustomAction") {
        for row in package.select_rows(Select::table("CustomAction"))? {
            let kind = row["Type"].as_int().unwrap_or(0);
            if kind & 0x3f != 35 {
                continue;
            }
            let directory = text(&row["Source"]);
            let target = text(&row["Target"]);
            let (other, rest) = target
                .strip_prefix('[')
                .and_then(|t| t.split_once(']'))
                .with_context(|| format!("Directory {directory} is set to {target:?}"))?;
            let mut parent = other.to_owned();
            // `[Other]a\b` becomes the chain Other -> a -> b.
            for (i, part) in rest.split('\\').filter(|p| !p.is_empty()).enumerate() {
                let id = format!("{directory}#{i}");
                directories.insert(id.clone(), (Some(parent), part.to_owned()));
                parent = id;
            }
            directories.insert(directory, (Some(parent), String::from(".")));
        }
    }
    let mut components = HashMap::new();
    for row in package.select_rows(Select::table("Component"))? {
        components.insert(text(&row["Component"]), text(&row["Directory_"]));
    }
    let mut media: Vec<(i32, String)> = Vec::new();
    for row in package.select_rows(Select::table("Media"))? {
        let last = row["LastSequence"].as_int().unwrap_or(0);
        media.push((last, text(&row["Cabinet"])));
    }
    media.sort();

    let mut resolved: HashMap<String, PathBuf> = HashMap::new();
    let mut files = Vec::new();
    for row in package.select_rows(Select::table("File"))? {
        let key = text(&row["File"]);
        let component = text(&row["Component_"]);
        let directory = components
            .get(&component)
            .with_context(|| format!("File {key}: no component {component}"))?;
        let dir = match resolved.get(directory) {
            Some(dir) => dir.clone(),
            None => {
                let dir = directory_path(&directories, directory, root)?.with_context(|| {
                    format!("File {key}: directory {directory} is not under {root}")
                })?;
                resolved.insert(directory.clone(), dir.clone());
                dir
            }
        };
        let name = long_name(&text(&row["FileName"]));
        check_component(&name).with_context(|| format!("File {key}"))?;
        let sequence = row["Sequence"].as_int().unwrap_or(0);
        let cabinet = media
            .iter()
            .find(|(last, _)| sequence <= *last)
            .map(|(_, cabinet)| cabinet.clone())
            .with_context(|| format!("File {key}: no media for sequence {sequence}"))?;
        files.push(PackageFile {
            key,
            path: dir.join(name),
            size: row["FileSize"].as_int().unwrap_or(0) as u64,
            cabinet,
        });
    }
    Ok(files)
}

/// Unpacks the files of the MSI at `path` that its cabinets `cabinets` hold (external, beside
/// it) into `out`, which stands for the directory `root`. Returns how many it wrote.
pub fn unpack(path: &Path, root: &str, cabinets: &[&str], out: &Path) -> Result<usize> {
    let mut package =
        msi::open(path).with_context(|| format!("Could not open {}", path.display()))?;
    let all =
        files(&mut package, root).with_context(|| format!("Could not read {}", path.display()))?;
    let known: HashSet<&str> = all.iter().map(|f| f.cabinet.as_str()).collect();
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut written = 0;
    for cabinet in cabinets {
        if !known.contains(cabinet) {
            bail!("{} has no cabinet {cabinet}", path.display());
        }
        if cabinet.starts_with('#') {
            bail!(
                "{}: embedded cabinet {cabinet} is not supported",
                path.display()
            );
        }
        let wanted: HashMap<&str, &PackageFile> = all
            .iter()
            .filter(|f| f.cabinet == *cabinet)
            .map(|f| (f.key.as_str(), f))
            .collect();
        let mut seen = HashSet::new();
        super::cab::extract_file(&dir.join(cabinet), |entry| {
            let Some(file) = wanted.get(entry.name.as_str()) else {
                return Ok(None);
            };
            if entry.size != file.size {
                bail!(
                    "{}: {} bytes in the cabinet, {} in the package",
                    entry.name,
                    entry.size,
                    file.size
                );
            }
            seen.insert(file.key.clone());
            let target = out.join(&file.path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("Could not create {}", parent.display()))?;
            }
            let file = std::fs::File::create(&target)
                .with_context(|| format!("Could not write {}", target.display()))?;
            Ok(Some(std::io::BufWriter::new(file)))
        })?;
        let missing: Vec<&str> = wanted
            .keys()
            .filter(|k| !seen.contains(**k))
            .copied()
            .collect();
        if !missing.is_empty() {
            bail!(
                "{cabinet} lacks {} of its files: {}",
                missing.len(),
                missing.join(", ")
            );
        }
        written += seen.len();
    }
    Ok(written)
}

/// The path of `directory` under `root`, `None` when it is not under it.
fn directory_path(
    directories: &HashMap<String, (Option<String>, String)>,
    directory: &str,
    root: &str,
) -> Result<Option<PathBuf>> {
    let mut parts = Vec::new();
    let mut current = directory.to_owned();
    for _ in 0..256 {
        if current == root {
            parts.reverse();
            return Ok(Some(parts.iter().collect()));
        }
        let Some((parent, default)) = directories.get(&current) else {
            bail!("No directory {current}");
        };
        let name = long_name(target_part(default));
        if name != "." {
            check_component(&name).with_context(|| format!("Directory {current}"))?;
            parts.push(name);
        }
        match parent {
            Some(parent) if parent != &current => current = parent.clone(),
            _ => return Ok(None),
        }
    }
    bail!("Directory {directory}: the tree loops")
}

/// `target:source` names the target first.
fn target_part(default_dir: &str) -> &str {
    default_dir.split(':').next().unwrap_or(default_dir)
}

/// `short|long` to `long`.
fn long_name(name: &str) -> String {
    name.rsplit('|').next().unwrap_or(name).to_owned()
}

fn check_component(name: &str) -> Result<()> {
    if name.is_empty() || name == ".." || name.contains(['/', '\\', ':']) {
        bail!("unsafe name {name:?}");
    }
    Ok(())
}

fn text(value: &msi::Value) -> String {
    match value {
        msi::Value::Str(s) => s.clone(),
        msi::Value::Int(i) => i.to_string(),
        msi::Value::Null | msi::Value::Binary => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use msi::{Category, Column, Insert, PackageType, Value};
    use std::io::{Cursor, Write};

    /// A package with two files under `INSTALLROOT/Tool/usr/bin`, one in `a.cab`, one in `b.cab`,
    /// and one file outside `INSTALLROOT` when `outside`.
    fn package(outside: bool) -> msi::Package<Cursor<Vec<u8>>> {
        let mut p = msi::Package::create(PackageType::Installer, Cursor::new(Vec::new())).unwrap();
        p.create_table(
            "Directory",
            vec![
                Column::build("Directory").primary_key().id_string(72),
                Column::build("Directory_Parent").nullable().id_string(72),
                Column::build("DefaultDir")
                    .category(Category::DefaultDir)
                    .string(255),
            ],
        )
        .unwrap();
        p.insert_rows(Insert::into("Directory").rows(vec![
            vec![
                Value::from("TARGETDIR"),
                Value::Null,
                Value::from("SourceDir"),
            ],
            vec![
                Value::from("LocalAppDataFolder"),
                Value::from("TARGETDIR"),
                Value::from("LocalApp"),
            ],
            vec![
                Value::from("INSTALLROOT"),
                Value::from("LocalAppDataFolder"),
                Value::from("Swift"),
            ],
            vec![
                Value::from("tool"),
                Value::from("INSTALLROOT"),
                Value::from("abcdefgh|Tool"),
            ],
            vec![Value::from("usr"), Value::from("tool"), Value::from("usr")],
            vec![Value::from("same"), Value::from("usr"), Value::from(".")],
            vec![
                Value::from("bin"),
                Value::from("same"),
                Value::from("bin:src"),
            ],
            vec![
                Value::from("SETBYACTION"),
                Value::from("TARGETDIR"),
                Value::from("."),
            ],
        ]))
        .unwrap();
        p.create_table(
            "Component",
            vec![
                Column::build("Component").primary_key().id_string(72),
                Column::build("Directory_").id_string(72),
            ],
        )
        .unwrap();
        p.insert_rows(Insert::into("Component").rows(vec![
            vec![Value::from("c1"), Value::from("bin")],
            vec![Value::from("c2"), Value::from("TARGETDIR")],
            vec![Value::from("c3"), Value::from("SETBYACTION")],
        ]))
        .unwrap();
        p.create_table(
            "CustomAction",
            vec![
                Column::build("Action").primary_key().id_string(72),
                Column::build("Type").int16(),
                Column::build("Source").nullable().string(72),
                Column::build("Target").nullable().string(255),
            ],
        )
        .unwrap();
        p.insert_rows(Insert::into("CustomAction").rows(vec![
            vec![
                Value::from("SetIt"),
                Value::Int(291),
                Value::from("SETBYACTION"),
                Value::from("[bin]lib\\x64"),
            ],
            vec![
                Value::from("Other"),
                Value::Int(65),
                Value::from("dll"),
                Value::from("Entry"),
            ],
        ]))
        .unwrap();
        p.create_table(
            "Media",
            vec![
                Column::build("DiskId").primary_key().int16(),
                Column::build("LastSequence").int32(),
                Column::build("Cabinet").nullable().string(255),
            ],
        )
        .unwrap();
        p.insert_rows(Insert::into("Media").rows(vec![
            vec![Value::Int(1), Value::Int(1), Value::from("a.cab")],
            vec![Value::Int(2), Value::Int(3), Value::from("b.cab")],
        ]))
        .unwrap();
        p.create_table(
            "File",
            vec![
                Column::build("File").primary_key().id_string(72),
                Column::build("Component_").id_string(72),
                Column::build("FileName").string(255),
                Column::build("FileSize").int32(),
                Column::build("Sequence").int32(),
            ],
        )
        .unwrap();
        let mut rows = vec![
            vec![
                Value::from("f1"),
                Value::from("c1"),
                Value::from("swift.exe"),
                Value::Int(5),
                Value::Int(1),
            ],
            vec![
                Value::from("f2"),
                Value::from("c1"),
                Value::from("SWIFTC~1.EXE|swiftc.exe"),
                Value::Int(6),
                Value::Int(2),
            ],
            vec![
                Value::from("f4"),
                Value::from("c3"),
                Value::from("a.lib"),
                Value::Int(3),
                Value::Int(2),
            ],
        ];
        if outside {
            rows.push(vec![
                Value::from("f3"),
                Value::from("c2"),
                Value::from("x"),
                Value::Int(1),
                Value::Int(3),
            ]);
        }
        p.insert_rows(Insert::into("File").rows(rows)).unwrap();
        p
    }

    #[test]
    fn resolves_paths_under_the_root_and_their_cabinets() {
        let mut p = package(false);
        let files = files(&mut p, "INSTALLROOT").unwrap();
        let bin = Path::new("Tool").join("usr").join("bin");
        assert_eq!(
            files,
            [
                PackageFile {
                    key: "f1".into(),
                    path: bin.join("swift.exe"),
                    size: 5,
                    cabinet: "a.cab".into()
                },
                PackageFile {
                    key: "f2".into(),
                    path: bin.join("swiftc.exe"),
                    size: 6,
                    cabinet: "b.cab".into()
                },
                PackageFile {
                    key: "f4".into(),
                    path: bin.join("lib").join("x64").join("a.lib"),
                    size: 3,
                    cabinet: "b.cab".into()
                },
            ]
        );
    }

    #[test]
    fn refuses_a_file_outside_the_root() {
        let mut p = package(true);
        let error = files(&mut p, "INSTALLROOT").unwrap_err();
        assert!(
            format!("{error:#}").contains("not under INSTALLROOT"),
            "{error:#}"
        );
    }

    #[test]
    fn unpacks_only_the_chosen_cabinets() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = package(false);
        p.flush().unwrap();
        let data = p.into_inner().unwrap().into_inner();
        std::fs::write(dir.path().join("t.msi"), data).unwrap();
        /// A cabinet's name and its members (key, content).
        type Cabinet<'a> = (&'a str, &'a [(&'a str, &'a [u8])]);
        let cabinets: [Cabinet; 2] = [
            ("a.cab", &[("f1", b"swift")]),
            ("b.cab", &[("f2", b"swiftc"), ("f4", b"lib")]),
        ];
        for (cabinet, files) in cabinets {
            let mut builder = cab::CabinetBuilder::new();
            let folder = builder.add_folder(cab::CompressionType::None);
            for (key, _) in files {
                folder.add_file(*key);
            }
            let mut writer = builder
                .build(std::fs::File::create(dir.path().join(cabinet)).unwrap())
                .unwrap();
            for (_, content) in files {
                writer
                    .next_file()
                    .unwrap()
                    .unwrap()
                    .write_all(content)
                    .unwrap();
            }
            writer.finish().unwrap();
        }
        let out = dir.path().join("out");
        let n = unpack(&dir.path().join("t.msi"), "INSTALLROOT", &["b.cab"], &out).unwrap();
        assert_eq!(n, 2);
        let bin = out.join("Tool").join("usr").join("bin");
        assert_eq!(std::fs::read(bin.join("swiftc.exe")).unwrap(), b"swiftc");
        assert_eq!(
            std::fs::read(bin.join("lib").join("x64").join("a.lib")).unwrap(),
            b"lib"
        );
        assert!(!bin.join("swift.exe").exists());
        let error = unpack(&dir.path().join("t.msi"), "INSTALLROOT", &["c.cab"], &out).unwrap_err();
        assert!(error.to_string().contains("no cabinet c.cab"), "{error:#}");
    }

    #[test]
    fn names() {
        assert_eq!(long_name("SWIFTC~1.EXE|swiftc.exe"), "swiftc.exe");
        assert_eq!(long_name(target_part("abc|Tool:src")), "Tool");
        assert!(check_component("..").is_err());
        assert!(check_component("a\\b").is_err());
        assert!(check_component("6.4.4+Asserts").is_ok());
    }
}
