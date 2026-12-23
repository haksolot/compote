//! Room on the disk, looked at before gigabytes are written to it.

use std::path::Path;

use anyhow::{Result, bail};

/// Bytes the user can still write where `directory` is; `None` when the system does not say.
#[cfg(windows)]
pub fn available(directory: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path: Vec<u16> = directory.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: `path` ends with a NUL and `free` outlives the call; the others may be null.
    let done = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (done != 0).then_some(free)
}

#[cfg(unix)]
pub fn available(directory: &Path) -> Option<u64> {
    let stat = rustix::fs::statvfs(directory).ok()?;
    stat.f_bavail.checked_mul(stat.f_frsize)
}

/// Refuses to write `bytes` of an SDK's files below `directory` when they would not fit.
pub fn check(directory: &Path, bytes: u64) -> Result<()> {
    match available(directory) {
        Some(free) => fits(bytes, free),
        None => Ok(()),
    }
}

fn fits(bytes: u64, free: u64) -> Result<()> {
    // Files take whole blocks, and Windows may need copies for links.
    let needed = bytes.saturating_add(bytes / 5);
    if free < needed {
        bail!(
            "The SDK needs about {:.1} GB and the disk has {:.1} GB free. Free some space; \
             an SDK installed without --full is smaller.",
            needed as f64 / 1e9,
            free as f64 / 1e9
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_room_left() {
        let dir = tempfile::tempdir().unwrap();
        assert!(available(dir.path()).unwrap() > 0);
        assert!(check(dir.path(), 1).is_ok());
        assert!(check(dir.path(), u64::MAX).is_err());
        assert!(fits(100, 120).is_ok());
        assert!(fits(100, 119).is_err());
    }
}
