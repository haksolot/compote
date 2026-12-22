//! Pairing a device for Wi-Fi, and which devices are: `compote wifi enable` and `compote wifi
//! status`, and the helper's `wifi-enable` and `wifi-status`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use idevice::{
    IdeviceService,
    remote_pairing::{RemotePairingLockdownService, RpPairingFile},
    usbmuxd::{UsbmuxdAddr, UsbmuxdConnection},
};

use crate::{HOST_NAME, lockdown_session, store, usbmuxd_provider};

/// The lockdown domain and key of the device's "network connections" setting.
pub const WIFI_DOMAIN: &str = "com.apple.mobile.wireless_lockdown";
pub const WIFI_KEY: &str = "EnableWifiConnections";

/// Pairs the device `udid` on USB (or the only one) for Wi-Fi: allows network connections
/// and saves a Remote Pairing record in `config`. Running it again is harmless. Returns the
/// device's UDID and the record's path.
pub async fn enable(udid: Option<&str>, config: &Path) -> Result<(String, PathBuf)> {
    let provider = usbmuxd_provider(udid)
        .await
        .context("plug the device in with a USB cable to pair it for Wi-Fi")?;
    let mut lockdown = lockdown_session(&provider).await?;
    let udid = lockdown
        .get_value(Some("UniqueDeviceID"), None)
        .await?
        .as_string()
        .context("the device didn't give its UDID")?
        .to_string();
    lockdown
        .set_value(WIFI_KEY, plist::Value::Boolean(true), Some(WIFI_DOMAIN))
        .await
        .context("enabling network connections")?;
    drop(lockdown);

    // Reuse the saved record: the device then only verifies it instead of pairing anew.
    let existing = match store::remote_pairing_path(config, &udid) {
        Some(path) => RpPairingFile::read_from_file(&path).await.ok(),
        None => None,
    };
    let mut record = existing.unwrap_or_else(|| RpPairingFile::generate(HOST_NAME));
    let service = RemotePairingLockdownService::connect(&provider)
        .await
        .context("can't reach the device's pairing service (needs iOS 17 or later)")?;
    let mut client = service.into_client(HOST_NAME)?;
    // Over USB the device trusts the cable: the code is fixed (as in idevice's tools).
    client
        .connect(&mut record, async || "000000".to_string())
        .await
        .context("pairing for Wi-Fi")?;
    let path = store::save_remote_pairing(config, &udid, &record.to_bytes())?;
    Ok((udid, path))
}

/// The paired devices and the devices on USB, with their Wi-Fi state.
pub async fn statuses(config: &Path) -> Vec<store::WifiStatus> {
    let paired = store::paired_devices(config);
    let mut attached: Vec<(String, Option<bool>)> = Vec::new();
    // No usbmuxd (or no device) just means nothing is on USB.
    if let Ok(mut usbmuxd) = UsbmuxdConnection::default().await
        && let Ok(devices) = usbmuxd.get_devices().await
    {
        for device in devices {
            if attached.iter().any(|(udid, _)| *udid == device.udid) {
                continue;
            }
            let provider = device.to_provider(UsbmuxdAddr::default(), "compote-device");
            let setting = async {
                let mut lockdown = lockdown_session(&provider).await?;
                anyhow::Ok(
                    lockdown
                        .get_value(Some(WIFI_KEY), Some(WIFI_DOMAIN))
                        .await?
                        .as_boolean(),
                )
            };
            attached.push((device.udid.clone(), setting.await.ok().flatten()));
        }
    }
    store::wifi_statuses(&paired, &attached)
}
