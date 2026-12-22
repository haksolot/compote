//! An iPhone the kernel sees on USB but usbmuxd doesn't list. usbmuxd drops a device
//! whose bulk transfer stalls ("RX transfer stalled" in its log) and only takes devices
//! back when they arrive on the bus, so a plugged-in iPhone stays invisible until the
//! cable is replugged (TASK-2d6b). Saying so beats a bare "no device connected".

use std::fs;
use std::path::Path;

/// An Apple device on USB that exposes the usbmux interface.
#[derive(Debug, PartialEq)]
pub struct UsbIphone {
    /// sysfs name, the bus and port path, such as `1-3`.
    pub port: String,
    /// The USB serial number: the UDID without its dash.
    pub serial: String,
}

/// The usbmux-capable Apple devices under a sysfs `devices` folder
/// (`/sys/bus/usb/devices` on Linux). Unreadable entries are skipped.
pub fn usb_iphones(sysfs_devices: &Path) -> Vec<UsbIphone> {
    let Ok(entries) = fs::read_dir(sysfs_devices) else {
        return Vec::new();
    };
    let mut found: Vec<UsbIphone> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let port = entry.file_name().to_string_lossy().into_owned();
            if port.contains(':') || read(&path.join("idVendor"))? != "05ac" {
                return None;
            }
            let serial = read(&path.join("serial"))?;
            has_usbmux_interface(&path, &port).then_some(UsbIphone { port, serial })
        })
        .collect();
    found.sort_by(|a, b| a.port.cmp(&b.port));
    found
}

/// usbmux is vendor class 0xff, subclass 0xfe, protocol 0x02, in the active configuration.
fn has_usbmux_interface(device: &Path, port: &str) -> bool {
    let Ok(entries) = fs::read_dir(device) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        name.starts_with(&format!("{port}:"))
            && read(&path.join("bInterfaceClass")).as_deref() == Some("ff")
            && read(&path.join("bInterfaceSubClass")).as_deref() == Some("fe")
            && read(&path.join("bInterfaceProtocol")).as_deref() == Some("02")
    })
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

/// Whether a UDID names this USB serial: newer UDIDs carry a dash the serial lacks.
pub fn same_device(udid: &str, serial: &str) -> bool {
    udid.replace('-', "").eq_ignore_ascii_case(serial)
}

/// What to say when usbmuxd doesn't list a device: `None` unless an iPhone (the one
/// asked for, when a UDID is given) sits on USB all the same.
pub fn explain_missing(udid: Option<&str>, on_usb: &[UsbIphone]) -> Option<String> {
    let iphone = on_usb
        .iter()
        .find(|d| udid.is_none_or(|udid| same_device(udid, &d.serial)))?;
    Some(format!(
        "an iPhone is plugged in (USB port {}, serial {}) but usbmuxd doesn't list it: \
         usbmuxd drops a device after a stalled USB transfer ('RX transfer stalled' in \
         `journalctl -u usbmuxd`) and doesn't take it back while it stays plugged in. \
         Unplug the iPhone and plug it in again",
        iphone.port, iphone.serial
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use std::path::PathBuf;

    #[cfg(target_os = "linux")]
    /// A sysfs `devices` folder holding one device with the given interfaces.
    fn sysfs(vendor: &str, interfaces: &[(&str, &str, &str)]) -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let devices = root.path().to_path_buf();
        let device = devices.join("1-3");
        fs::create_dir_all(&device).unwrap();
        fs::write(device.join("idVendor"), format!("{vendor}\n")).unwrap();
        fs::write(device.join("serial"), "00008030001A2B3C4D5E802E\n").unwrap();
        for (i, (class, sub, proto)) in interfaces.iter().enumerate() {
            let interface = device.join(format!("1-3:4.{i}"));
            fs::create_dir_all(&interface).unwrap();
            fs::write(interface.join("bInterfaceClass"), class).unwrap();
            fs::write(interface.join("bInterfaceSubClass"), sub).unwrap();
            fs::write(interface.join("bInterfaceProtocol"), proto).unwrap();
        }
        // An interface entry at the top level, as sysfs lists them, must not count as a device.
        fs::create_dir_all(devices.join("1-3:4.0")).unwrap();
        (root, devices)
    }

    // The interfaces of the iPhone in config 4 when usbmuxd lost it on 2026-12-19:
    // PTP, usbmux, NCM (ipheth).
    #[cfg(target_os = "linux")]
    const IPHONE: [(&str, &str, &str); 3] =
        [("06", "01", "01"), ("ff", "fe", "02"), ("ff", "fd", "01")];

    // A fake sysfs tree needs ':' in directory names, which Windows forbids.
    #[cfg(target_os = "linux")]
    #[test]
    fn finds_the_iphone_usbmuxd_dropped() {
        let (_root, devices) = sysfs("05ac", &IPHONE);
        assert_eq!(
            usb_iphones(&devices),
            vec![UsbIphone {
                port: "1-3".into(),
                serial: "00008030001A2B3C4D5E802E".into()
            }]
        );
    }

    // A fake sysfs tree needs ':' in directory names, which Windows forbids.
    #[cfg(target_os = "linux")]
    #[test]
    fn ignores_other_vendors_and_apple_devices_without_usbmux() {
        let (_root, devices) = sysfs("046d", &IPHONE);
        assert!(usb_iphones(&devices).is_empty());
        let (_root, devices) = sysfs("05ac", &[("03", "01", "01")]);
        assert!(usb_iphones(&devices).is_empty());
    }

    // A fake sysfs tree needs ':' in directory names, which Windows forbids.
    #[cfg(target_os = "linux")]
    #[test]
    fn names_the_stall_and_the_replug() {
        let (_root, devices) = sysfs("05ac", &IPHONE);
        let message = explain_missing(None, &usb_iphones(&devices)).unwrap();
        assert!(message.contains("RX transfer stalled"), "{message}");
        assert!(message.contains("plug it in again"), "{message}");
        assert!(message.contains("1-3"), "{message}");
    }

    // A fake sysfs tree needs ':' in directory names, which Windows forbids.
    #[cfg(target_os = "linux")]
    #[test]
    fn matches_the_udid_with_its_dash() {
        let (_root, devices) = sysfs("05ac", &IPHONE);
        let on_usb = usb_iphones(&devices);
        assert!(explain_missing(Some("00008030-001A2B3C4D5E802E"), &on_usb).is_some());
        assert!(explain_missing(Some("00008110-000000000000001E"), &on_usb).is_none());
    }

    #[test]
    fn nothing_to_explain_without_an_iphone_on_usb() {
        assert_eq!(explain_missing(None, &[]), None);
        assert!(usb_iphones(Path::new("/nonexistent/sysfs")).is_empty());
    }
}
