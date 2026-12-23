//! The SDK's `toolset/`: the `ld64.lld` the build links with, and the tools next to it.
//!
//! The Swift implementation downloads xtool's darwin-tools-linux-llvm and OpenAppleMacros,
//! neither built for Windows. Here the toolset comes, on Windows and Linux, from the
//! `ld64.lld` compote's CI builds (`llvm.rs`), since the Swift toolchain's `ld64.lld` cannot
//! link for Apple platforms on Windows; on other hosts from the installed Swift toolchain;
//! or from a directory given with `--toolset`. OpenAppleMacrosServer comes from compote's
//! own release too (`macros.rs`), installed beside it by `compote sdk install`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::extract::copy_tree;

const EXE: &str = std::env::consts::EXE_SUFFIX;

enum Source {
    /// A toolchain's `usr/bin`, with `ld64.lld`.
    Toolchain(PathBuf),
    /// A ready toolset directory (`bin/ld64.lld`, optionally `bin/OpenAppleMacrosServer`
    /// and `plugins/`), e.g. an extracted darwin-tools-linux-llvm.
    Directory(PathBuf),
}

/// Everything the SDK's `toolset/` is made of, found (and downloaded) before anything long
/// starts, so that a missing linker fails fast.
pub struct Toolset {
    linker: Source,
    /// compote's OpenAppleMacrosServer, when its release has one for the host; a directory
    /// given by the user brings its own.
    macros: Option<PathBuf>,
}

impl Toolset {
    /// `directory` is the user's `--toolset`; `arch` that of the computer the SDK is for.
    pub fn find(directory: Option<&Path>, arch: &str) -> Result<Self> {
        if let Some(directory) = directory {
            return Ok(Self {
                linker: Source::Directory(directory.to_owned()),
                macros: None,
            });
        }
        let macros = super::macros::for_arch(arch);
        Ok(Self {
            linker: Source::find(arch)?,
            macros: macros.map(super::macros::ensure).transpose()?,
        })
    }

    pub fn install(&self, toolset: &Path) -> Result<()> {
        self.linker.install(toolset)?;
        if let Some(directory) = &self.macros {
            super::macros::install(directory, toolset)?;
        }
        Ok(())
    }
}

impl Source {
    /// For another `arch` than this computer's, only compote's release will do. For this one:
    /// the toolchain of `COMPOTE_LD64_LLD`, else compote's own `ld64.lld` release for this
    /// host (downloaded once into the cache), else the toolchain of the `swift` on PATH.
    fn find(arch: &str) -> Result<Self> {
        if arch != std::env::consts::ARCH {
            let archive = super::llvm::for_arch(arch).with_context(|| {
                format!(
                    "compote has no linker for {}: its SDK can only be built there",
                    super::llvm::host(arch)
                )
            })?;
            return Ok(Self::Toolchain(super::llvm::ensure(archive)?));
        }
        let linker = format!("ld64.lld{EXE}");
        if let Some(path) = std::env::var_os("COMPOTE_LD64_LLD") {
            let path = PathBuf::from(path);
            if !path.is_file() {
                bail!(
                    "COMPOTE_LD64_LLD points to {}, which is not a file",
                    path.display()
                );
            }
            return Ok(Self::Toolchain(
                path.parent()
                    .context("COMPOTE_LD64_LLD has no parent")?
                    .to_owned(),
            ));
        }
        if let Some(archive) = super::llvm::for_arch(arch) {
            return Ok(Self::Toolchain(super::llvm::ensure(archive)?));
        }
        let mut candidates = Vec::new();
        if let Some(swift) = find_on_path(&format!("swift{EXE}")) {
            candidates.push(swift.parent().map(Path::to_owned));
            if let Ok(real) = swift.canonicalize() {
                candidates.push(real.parent().map(Path::to_owned));
            }
        }
        for bin in candidates.into_iter().flatten() {
            if bin.join(&linker).is_file() {
                return Ok(Self::Toolchain(bin));
            }
        }
        bail!(
            "Could not find {linker} in a Swift toolchain: install Swift (https://swift.org/install), \
             set COMPOTE_LD64_LLD to an ld64.lld, or pass --toolset <dir> with bin/{linker}"
        )
    }

    /// Fills `toolset` (`<bundle>/toolset`).
    fn install(&self, toolset: &Path) -> Result<()> {
        let bin = toolset.join("bin");
        match self {
            Self::Directory(dir) => {
                copy_tree(dir, toolset)
                    .with_context(|| format!("Could not copy the toolset {}", dir.display()))?;
            }
            Self::Toolchain(dir) => {
                std::fs::create_dir_all(&bin)?;
                let mut files = vec![format!("ld64.lld{EXE}")];
                // SwiftPM's librarian for Apple targets, named by toolset.json.
                if dir.join(format!("llvm-lib{EXE}")).is_file() {
                    files.push(format!("llvm-lib{EXE}"));
                }
                if cfg!(windows) {
                    let mut dlls = Vec::new();
                    for file in &files {
                        dlls_needed(dir, file, &mut dlls)?;
                    }
                    files.extend(dlls);
                }
                for file in files {
                    link_or_copy(&dir.join(&file), &bin.join(&file))?;
                }
            }
        }
        let linker = bin.join(format!("ld64.lld{EXE}"));
        if !linker.is_file() {
            bail!("The toolset has no {}", linker.display());
        }
        Ok(())
    }
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// Hard-links `from` to `to` (free, and it survives a toolchain update), else copies it.
fn link_or_copy(from: &Path, to: &Path) -> Result<()> {
    if to.symlink_metadata().is_ok() {
        std::fs::remove_file(to)?;
    }
    if std::fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)
        .with_context(|| format!("Could not copy {} to {}", from.display(), to.display()))?;
    Ok(())
}

/// Adds to `out` the DLLs of `dir` that `file` imports, recursively: a Windows executable
/// copied away from its toolchain still has to find them next to it.
fn dlls_needed(dir: &Path, file: &str, out: &mut Vec<String>) -> Result<()> {
    let data = std::fs::read(dir.join(file))
        .with_context(|| format!("Could not read {}", dir.join(file).display()))?;
    for name in pe_imports(&data).unwrap_or_default() {
        let local = std::fs::read_dir(dir).ok().and_then(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .find(|n| n.eq_ignore_ascii_case(&name))
        });
        if let Some(local) = local
            && !out.contains(&local)
        {
            out.push(local.clone());
            dlls_needed(dir, &local, out)?;
        }
    }
    Ok(())
}

/// The DLL names in a PE file's import table.
pub fn pe_imports(data: &[u8]) -> Option<Vec<String>> {
    let u16_at = |o: usize| Some(u16::from_le_bytes(data.get(o..o + 2)?.try_into().ok()?));
    let u32_at = |o: usize| Some(u32::from_le_bytes(data.get(o..o + 4)?.try_into().ok()?));
    if data.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(0x3c)? as usize;
    if data.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let coff = pe + 4;
    let sections = u16_at(coff + 2)? as usize;
    let optional_size = u16_at(coff + 16)? as usize;
    let optional = coff + 20;
    let directories = match u16_at(optional)? {
        0x10b => optional + 96,
        0x20b => optional + 112,
        _ => return None,
    };
    let import_rva = u32_at(directories + 8)?;
    if import_rva == 0 {
        return Some(Vec::new());
    }
    let section_table = optional + optional_size;
    let to_offset = |rva: u32| -> Option<usize> {
        (0..sections).find_map(|i| {
            let s = section_table + i * 40;
            let virtual_size = u32_at(s + 8)?;
            let virtual_address = u32_at(s + 12)?;
            let raw_size = u32_at(s + 16)?;
            let raw_pointer = u32_at(s + 20)?;
            let size = virtual_size.max(raw_size);
            (rva >= virtual_address && rva < virtual_address + size)
                .then(|| (rva - virtual_address + raw_pointer) as usize)
        })
    };
    let mut names = Vec::new();
    let mut descriptor = to_offset(import_rva)?;
    loop {
        let name_rva = u32_at(descriptor + 12)?;
        if name_rva == 0 {
            break;
        }
        let start = to_offset(name_rva)?;
        let end = start + data.get(start..)?.iter().position(|&b| b == 0)?;
        names.push(String::from_utf8_lossy(&data[start..end]).into_owned());
        descriptor += 20;
    }
    Some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal PE32+ image importing `a.dll` and `B.DLL`.
    fn pe() -> Vec<u8> {
        let mut d = vec![0u8; 0x400];
        d[..2].copy_from_slice(b"MZ");
        d[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        d[0x80..0x84].copy_from_slice(b"PE\0\0");
        let coff = 0x84;
        d[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
        d[coff + 16..coff + 18].copy_from_slice(&240u16.to_le_bytes());
        let optional = coff + 20;
        d[optional..optional + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        // Import directory at RVA 0x1000.
        d[optional + 120..optional + 124].copy_from_slice(&0x1000u32.to_le_bytes());
        let section = optional + 240;
        d[section + 8..section + 12].copy_from_slice(&0x200u32.to_le_bytes());
        d[section + 12..section + 16].copy_from_slice(&0x1000u32.to_le_bytes());
        d[section + 16..section + 20].copy_from_slice(&0x200u32.to_le_bytes());
        d[section + 20..section + 24].copy_from_slice(&0x200u32.to_le_bytes());
        // Two descriptors then a null one, names at 0x1100 and 0x1110.
        d[0x200 + 12..0x200 + 16].copy_from_slice(&0x1100u32.to_le_bytes());
        d[0x200 + 32..0x200 + 36].copy_from_slice(&0x1110u32.to_le_bytes());
        d[0x300..0x305].copy_from_slice(b"a.dll");
        d[0x310..0x315].copy_from_slice(b"B.DLL");
        d
    }

    #[test]
    fn reads_pe_imports() {
        assert_eq!(pe_imports(&pe()).unwrap(), ["a.dll", "B.DLL"]);
        assert!(pe_imports(b"\x7fELF").is_none());
    }

    #[test]
    fn links_the_linker_and_its_dlls() {
        let dir = tempfile::tempdir().unwrap();
        let toolchain = dir.path().join("usr/bin");
        std::fs::create_dir_all(&toolchain).unwrap();
        std::fs::write(toolchain.join(format!("ld64.lld{EXE}")), pe()).unwrap();
        std::fs::write(toolchain.join("a.dll"), b"MZ").unwrap();
        std::fs::write(toolchain.join("b.dll"), b"MZ").unwrap();
        std::fs::write(toolchain.join("unrelated.dll"), b"MZ").unwrap();
        let toolset = dir.path().join("toolset");
        Source::Toolchain(toolchain).install(&toolset).unwrap();
        let bin = toolset.join("bin");
        assert!(bin.join(format!("ld64.lld{EXE}")).is_file());
        assert_eq!(bin.join("a.dll").is_file(), cfg!(windows));
        assert_eq!(bin.join("b.dll").is_file(), cfg!(windows));
        assert!(!bin.join("unrelated.dll").exists());
    }

    #[test]
    fn copies_a_toolset_directory() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("darwin-tools");
        std::fs::create_dir_all(source.join("bin")).unwrap();
        std::fs::create_dir_all(source.join("plugins")).unwrap();
        std::fs::write(source.join(format!("bin/ld64.lld{EXE}")), b"").unwrap();
        std::fs::write(source.join("plugins/libSwiftUIMacros.so"), b"").unwrap();
        let toolset = dir.path().join("toolset");
        Source::Directory(source).install(&toolset).unwrap();
        assert!(toolset.join("plugins/libSwiftUIMacros.so").is_file());
        let empty = dir.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(
            Source::Directory(empty)
                .install(&dir.path().join("t2"))
                .is_err()
        );
    }
}
