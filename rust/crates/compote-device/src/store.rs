//! Where compote keeps what it knows about devices: one folder per device under the
//! compote config directory, readable only by the user.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

/// File name of a device's Remote Pairing record.
pub const REMOTE_PAIRING: &str = "remote-pairing.plist";

/// The compote config directory, as the Swift implementation resolves it:
/// `$XDG_CONFIG_HOME/compote`, else `~/.config/compote`; `%APPDATA%\compote` on Windows.
pub fn config_dir(env: &HashMap<String, String>, home: &Path) -> PathBuf {
    if cfg!(windows)
        && let Some(appdata) = env.get("APPDATA").filter(|v| !v.is_empty())
    {
        return PathBuf::from(appdata).join("compote");
    }
    match env.get("XDG_CONFIG_HOME").map(PathBuf::from) {
        // The XDG spec says to ignore relative paths.
        Some(xdg) if xdg.is_absolute() => xdg.join("compote"),
        _ => home.join(".config").join("compote"),
    }
}

/// Folder of the device `udid`.
pub fn device_dir(config: &Path, udid: &str) -> PathBuf {
    config.join("devices").join(udid)
}

/// File name of the record of a device paired over USB by compote itself ("Trust This
/// Computer"), where usbmuxd would keep its own.
pub const USB_PAIRING: &str = "usb-pairing.plist";

/// Writes the device's Remote Pairing record, replacing any previous one, with owner-only permissions.
pub fn save_remote_pairing(config: &Path, udid: &str, record: &[u8]) -> Result<PathBuf> {
    save_record(config, udid, REMOTE_PAIRING, record)
}

/// Writes the device's USB pairing record, as [`save_remote_pairing`] does its own.
pub fn save_usb_pairing(config: &Path, udid: &str, record: &[u8]) -> Result<PathBuf> {
    save_record(config, udid, USB_PAIRING, record)
}

/// File name of the record with which an Apple Watch trusts compote, in the watch's folder.
const WATCH_PAIRING: &str = "watch-pairing.plist";

/// Writes the watch's trust record, as [`save_remote_pairing`] does its own.
pub fn save_watch_pairing(config: &Path, udid: &str, record: &[u8]) -> Result<PathBuf> {
    save_record(config, udid, WATCH_PAIRING, record)
}

/// Where the trust record of the watch `udid` is, or will be.
pub fn watch_pairing_path(config: &Path, udid: &str) -> PathBuf {
    device_dir(config, udid).join(WATCH_PAIRING)
}

/// The file that lists the ports of the watch that the iPhone `udid` may be forwarding for
/// compote; locked by the process that uses them (see `watch_app::relay`).
pub fn watch_forwards_path(config: &Path, udid: &str) -> PathBuf {
    device_dir(config, udid).join("watch-forwards")
}

/// Opens the file of [`watch_forwards_path`] to read and write it, created if needed.
pub fn open_watch_forwards(config: &Path, udid: &str) -> Result<std::fs::File> {
    create_private_dir(&device_dir(config, udid))?;
    let path = watch_forwards_path(config, udid);
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))
}

/// Where the device's USB pairing record is, or will be.
pub fn usb_pairing_path(config: &Path, udid: &str) -> PathBuf {
    device_dir(config, udid).join(USB_PAIRING)
}

/// The file whose lock says that a compote process speaks to the device over USB.
pub fn usb_lock(config: &Path, udid: &str) -> Result<std::fs::File> {
    let dir = device_dir(config, udid);
    create_private_dir(&dir)?;
    let path = dir.join("usb.lock");
    write_private(&path, &[])?;
    std::fs::File::open(&path).with_context(|| format!("opening {}", path.display()))
}

/// The file that says a mirror was started on the device and not known to have ended; locked
/// by the process that shows it (see `mirror::leftover`).
pub fn mirror_mark_path(config: &Path, udid: &str) -> PathBuf {
    device_dir(config, udid).join("mirror-open")
}

/// Creates the file of [`mirror_mark_path`] unless it is there, and opens it.
pub fn open_mirror_mark(config: &Path, udid: &str) -> Result<std::fs::File> {
    create_private_dir(&device_dir(config, udid))?;
    let path = mirror_mark_path(config, udid);
    write_private(&path, &[])?;
    std::fs::File::open(&path).with_context(|| format!("opening {}", path.display()))
}

fn save_record(config: &Path, udid: &str, name: &str, record: &[u8]) -> Result<PathBuf> {
    let devices = config.join("devices");
    create_private_dir(&devices)?;
    let dir = device_dir(config, udid);
    create_private_dir(&dir)?;
    let path = dir.join(name);
    // Write next to it, then rename: a crash never leaves a truncated record.
    let temporary = dir.join(format!(".{name}.tmp"));
    write_private(&temporary, record)?;
    std::fs::rename(&temporary, &path).with_context(|| format!("saving {}", path.display()))?;
    Ok(path)
}

/// The device's Remote Pairing record, if one was saved.
pub fn remote_pairing_path(config: &Path, udid: &str) -> Option<PathBuf> {
    let path = device_dir(config, udid).join(REMOTE_PAIRING);
    path.is_file().then_some(path)
}

/// File name of the mark of a device its user agreed to work with (see `consent`).
const USED: &str = "used";

/// Remembers that the user agreed to work with the device.
pub fn mark_used(config: &Path, udid: &str) -> Result<()> {
    save_record(config, udid, USED, b"").map(drop)
}

/// Whether compote has worked with the device: the user agreed to, or paired it for Wi-Fi.
pub fn is_used(config: &Path, udid: &str) -> bool {
    device_dir(config, udid).join(USED).is_file() || remote_pairing_path(config, udid).is_some()
}

/// UDIDs of the devices that have a Remote Pairing record, sorted.
pub fn paired_devices(config: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(config.join("devices")) else {
        return Vec::new();
    };
    let mut udids: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().join(REMOTE_PAIRING).is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    udids.sort();
    udids
}

/// File name of the address where a device last answered over Wi-Fi.
pub const LAST_ADDRESS: &str = "last-address";

/// Remembers where the device answered: iOS stops advertising itself over mDNS while it
/// sleeps, but still answers at its address.
pub fn save_last_address(config: &Path, udid: &str, address: std::net::SocketAddr) -> Result<()> {
    let dir = device_dir(config, udid);
    create_private_dir(&dir)?;
    let temporary = dir.join(format!(".{LAST_ADDRESS}.tmp"));
    write_private(&temporary, address.to_string().as_bytes())?;
    let path = dir.join(LAST_ADDRESS);
    std::fs::rename(&temporary, &path).with_context(|| format!("saving {}", path.display()))
}

/// Where the device last answered over Wi-Fi, if known.
pub fn last_address(config: &Path, udid: &str) -> Option<std::net::SocketAddr> {
    std::fs::read_to_string(device_dir(config, udid).join(LAST_ADDRESS))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// What `wifi-status` reports for one device.
#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WifiStatus {
    pub udid: String,
    /// A Remote Pairing record is saved for it.
    pub paired: bool,
    /// Whether the device accepts network connections; known only while it is on USB.
    pub network_connections: Option<bool>,
}

/// Every paired device, then every device on USB that isn't paired.
/// `attached` gives the USB devices with their network connections setting, if it could be read.
pub fn wifi_statuses(paired: &[String], attached: &[(String, Option<bool>)]) -> Vec<WifiStatus> {
    let setting = |udid: &str| {
        attached
            .iter()
            .find(|(u, _)| u == udid)
            .and_then(|(_, s)| *s)
    };
    let mut statuses: Vec<WifiStatus> = paired
        .iter()
        .map(|udid| WifiStatus {
            udid: udid.clone(),
            paired: true,
            network_connections: setting(udid),
        })
        .collect();
    for (udid, network_connections) in attached {
        if !paired.contains(udid) {
            statuses.push(WifiStatus {
                udid: udid.clone(),
                paired: false,
                network_connections: *network_connections,
            });
        }
    }
    statuses
}

fn create_private_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn write_private(path: &Path, contents: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .with_context(|| format!("writing {}", path.display()))?;
    file.write_all(contents)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    #[cfg(not(windows))]
    fn config_dir_honors_absolute_xdg_config_home() {
        let dir = config_dir(
            &env(&[("XDG_CONFIG_HOME", "/tmp/xdg")]),
            Path::new("/home/me"),
        );
        assert_eq!(dir, PathBuf::from("/tmp/xdg/compote"));
    }

    #[test]
    #[cfg(not(windows))]
    fn config_dir_defaults_to_dot_config() {
        assert_eq!(
            config_dir(&env(&[]), Path::new("/home/me")),
            PathBuf::from("/home/me/.config/compote")
        );
        // A relative XDG_CONFIG_HOME is invalid per the XDG spec and ignored, as in Swift.
        let relative = config_dir(&env(&[("XDG_CONFIG_HOME", "rel")]), Path::new("/home/me"));
        assert_eq!(relative, PathBuf::from("/home/me/.config/compote"));
    }

    #[test]
    #[cfg(windows)]
    fn config_dir_uses_appdata_on_windows() {
        let dir = config_dir(
            &env(&[("APPDATA", r"C:\Users\me\AppData\Roaming")]),
            Path::new(r"C:\Users\me"),
        );
        assert_eq!(dir, PathBuf::from(r"C:\Users\me\AppData\Roaming\compote"));
    }

    #[test]
    fn remembers_the_last_address() {
        let config = tempfile::tempdir().unwrap();
        assert_eq!(last_address(config.path(), "UDID"), None);
        let address: std::net::SocketAddr = "192.168.1.18:49152".parse().unwrap();
        save_last_address(config.path(), "UDID", address).unwrap();
        assert_eq!(last_address(config.path(), "UDID"), Some(address));
        let other: std::net::SocketAddr = "[fe80::1]:49152".parse().unwrap();
        save_last_address(config.path(), "UDID", other).unwrap();
        assert_eq!(last_address(config.path(), "UDID"), Some(other));
        // An address alone doesn't make a device paired.
        assert!(paired_devices(config.path()).is_empty());
    }

    #[test]
    fn ignores_a_garbled_last_address() {
        let config = tempfile::tempdir().unwrap();
        let dir = device_dir(config.path(), "UDID");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(LAST_ADDRESS), "not an address").unwrap();
        assert_eq!(last_address(config.path(), "UDID"), None);
    }

    #[test]
    fn device_dir_is_per_udid() {
        let dir = device_dir(Path::new("/c"), "00008030-001A2B3C4D5E802E");
        assert_eq!(
            dir,
            Path::new("/c")
                .join("devices")
                .join("00008030-001A2B3C4D5E802E")
        );
    }

    #[test]
    fn saves_and_finds_the_remote_pairing_record() {
        let config = tempfile::tempdir().unwrap();
        assert_eq!(remote_pairing_path(config.path(), "UDID"), None);
        let path = save_remote_pairing(config.path(), "UDID", b"first").unwrap();
        assert_eq!(
            path,
            config.path().join("devices/UDID/remote-pairing.plist")
        );
        assert_eq!(
            remote_pairing_path(config.path(), "UDID"),
            Some(path.clone())
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
    }

    #[test]
    fn saving_twice_keeps_one_record_with_the_latest_content() {
        let config = tempfile::tempdir().unwrap();
        save_remote_pairing(config.path(), "UDID", b"first").unwrap();
        let path = save_remote_pairing(config.path(), "UDID", b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        let files: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(files.len(), 1, "no temporary file left behind");
    }

    #[test]
    fn paired_devices_lists_only_devices_with_a_record() {
        let config = tempfile::tempdir().unwrap();
        assert!(
            paired_devices(config.path()).is_empty(),
            "no devices folder yet"
        );
        save_remote_pairing(config.path(), "BBBB", b"r").unwrap();
        save_remote_pairing(config.path(), "AAAA", b"r").unwrap();
        std::fs::create_dir_all(config.path().join("devices/EMPTY")).unwrap();
        assert_eq!(paired_devices(config.path()), vec!["AAAA", "BBBB"]);
    }

    #[test]
    fn statuses_merge_paired_and_attached_devices() {
        let paired = vec!["AAAA".to_string(), "BBBB".to_string()];
        let attached = vec![("BBBB".to_string(), Some(true)), ("CCCC".to_string(), None)];
        let status = |udid: &str, paired, network_connections| WifiStatus {
            udid: udid.into(),
            paired,
            network_connections,
        };
        assert_eq!(
            wifi_statuses(&paired, &attached),
            vec![
                status("AAAA", true, None),
                status("BBBB", true, Some(true)),
                status("CCCC", false, None)
            ]
        );
    }

    #[test]
    fn status_serializes_in_camel_case() {
        let status = WifiStatus {
            udid: "A".into(),
            paired: true,
            network_connections: Some(false),
        };
        assert_eq!(
            serde_json::to_string(&status).unwrap(),
            r#"{"udid":"A","paired":true,"networkConnections":false}"#
        );
    }

    #[test]
    #[cfg(unix)]
    fn record_and_folders_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let config = tempfile::tempdir().unwrap();
        let path = save_remote_pairing(config.path(), "UDID", b"secret").unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600, "record");
        assert_eq!(mode(path.parent().unwrap()), 0o700, "device folder");
        assert_eq!(
            mode(&config.path().join("devices")),
            0o700,
            "devices folder"
        );
    }
}
