//! Devices plugged in with a cable, and the connections to their ports.
//!
//! On Windows and Linux compote speaks usbmux to the iPhone itself ([`mux`]) and keeps its own
//! pairing records, so nothing has to be installed beside it (ADR-4d50). When usbmuxd or
//! Apple's service runs, it already holds the iPhone: two programs can't speak usbmux to it at
//! once, so compote goes through that one then. On macOS usbmuxd belongs to the system.

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;

pub mod mux;
#[cfg(any(windows, target_os = "linux"))]
mod own;

use std::{future::Future, path::Path, pin::Pin};

use anyhow::{Context, Result};
use idevice::{
    Idevice, IdeviceError,
    pairing_file::PairingFile,
    provider::{IdeviceProvider, UsbmuxdProvider},
    usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdConnection},
};

#[cfg(windows)]
pub use platform::apple_driver;

/// A device on USB.
pub struct Attached {
    pub udid: String,
    pub provider: UsbProvider,
}

/// How to connect to a device on USB.
#[derive(Debug, Clone)]
pub enum UsbProvider {
    /// Through the usbmuxd that runs on this computer.
    Usbmuxd(UsbmuxdProvider),
    /// Through compote's own usbmux.
    #[cfg(any(windows, target_os = "linux"))]
    Own(own::OwnProvider),
}

impl UsbProvider {
    fn inner(&self) -> &dyn IdeviceProvider {
        match self {
            UsbProvider::Usbmuxd(provider) => provider,
            #[cfg(any(windows, target_os = "linux"))]
            UsbProvider::Own(provider) => provider,
        }
    }

    /// Pairs with the device unless it is done, asking its user to trust this computer.
    /// usbmuxd pairs by itself.
    pub async fn ensure_paired(&self) -> Result<()> {
        match self {
            UsbProvider::Usbmuxd(_) => Ok(()),
            #[cfg(any(windows, target_os = "linux"))]
            UsbProvider::Own(provider) => provider.ensure_paired().await,
        }
    }
}

impl IdeviceProvider for UsbProvider {
    fn connect(
        &self,
        port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Idevice, IdeviceError>> + Send>> {
        self.inner().connect(port)
    }

    fn label(&self) -> &str {
        self.inner().label()
    }

    fn get_pairing_file(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<PairingFile, IdeviceError>> + Send>> {
        self.inner().get_pairing_file()
    }
}

/// The devices on USB, each once.
pub async fn attached(
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(unused))] config: &Path,
) -> Result<Vec<Attached>> {
    #[cfg(any(windows, target_os = "linux"))]
    if !own::usbmuxd_runs().await {
        return own::attached(config);
    }
    let mut usbmuxd = UsbmuxdConnection::default()
        .await
        .context("can't connect to usbmuxd; is it running?")?;
    let mut devices: Vec<Attached> = Vec::new();
    for device in usbmuxd.get_devices().await? {
        if matches!(device.connection_type, Connection::Usb)
            && devices.iter().all(|d| d.udid != device.udid)
        {
            let provider = device.to_provider(UsbmuxdAddr::default(), "compote-device");
            devices.push(Attached {
                udid: device.udid,
                provider: UsbProvider::Usbmuxd(provider),
            });
        }
    }
    Ok(devices)
}
