//! Files compote keeps: the config directory and owner-only writes.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub use crate::build::sdk::persistent_directory as config_directory;

/// Writes `data` to `path` atomically, readable only by the user on Unix.
pub fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)
        .with_context(|| format!("Could not create {}", parent.display()))?;
    let tmp = tmp_path(path);
    std::fs::write(&tmp, data).with_context(|| format!("Could not write {}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path).with_context(|| format!("Could not write {}", path.display()))
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}
