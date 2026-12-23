//! The Bluetooth advertisement that wakes AirDrop on the devices near.
//!
//! An iPhone keeps AWDL off until it hears one. This sends it through the system's own
//! Bluetooth: BlueZ over D-Bus on Linux, WinRT on Windows. Neither needs root, administrator
//! or a driver, and neither touches the Wi-Fi card.
//!
//! [`Advertiser::start`] starts it, dropping the [`Advertiser`] stops it. Bluetooth is never
//! switched on or off: when it is off or absent, the [`BleError`] says so.
//!
//! When the program is killed, BlueZ removes the advertisement as soon as the program's D-Bus
//! connection closes. Windows goes on for a while: 11 s, measured once on Windows 11 with an Intel
//! AX201; Microsoft documents nothing about it.
//!
//! The layout is owly's specification's (MIT, `docs/SPEC.md`, BLE-1 to BLE-5). It also asks for
//! a connectable advertisement every 100 ms. BlueZ is asked for both; WinRT lets a program
//! choose neither.

#[cfg(target_os = "linux")]
mod bluez;
#[cfg(target_os = "linux")]
use bluez as system;
#[cfg(windows)]
mod winrt;
#[cfg(windows)]
use winrt as system;

/// Apple's Bluetooth company identifier, which the manufacturer data belongs to.
pub const COMPANY: u16 = 0x004c;

/// AirDrop's advertisement with no contact hash: it wakes the devices that receive from
/// everyone, and tells nothing about the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Advertisement {
    tag: [u8; 3],
}

impl Advertisement {
    /// With a tag of its own, as Apple's devices change theirs with their Bluetooth address.
    pub fn random() -> Self {
        let [a, b, c, ..] = *uuid::Uuid::new_v4().as_bytes();
        Self::with_tag([a, b, c])
    }

    pub fn with_tag(tag: [u8; 3]) -> Self {
        Self { tag }
    }

    /// The manufacturer data, after the company identifier.
    pub fn manufacturer_data(&self) -> [u8; 20] {
        let mut data = [0; 20];
        data[0] = 0x05; // AirDrop
        data[1] = 18; // the length of what follows
        data[2] = 0x40;
        data[3..6].copy_from_slice(&self.tag);
        data[10] = 3; // the version
        // 11..19: four contact hashes of two bytes, none here.
        data
    }
}

/// Why the advertisement is not sent.
#[derive(Debug, thiserror::Error)]
pub enum BleError {
    #[error("Bluetooth is off: switch it on in the system's settings, then try again")]
    Off,
    #[error("this computer has no Bluetooth adapter, or its driver is not working")]
    Absent,
    #[error("this computer's Bluetooth adapter cannot advertise (it needs Bluetooth Low Energy)")]
    Unsupported,
    #[error(
        "Bluetooth is busy with the advertisements of other programs: close one, then try again"
    )]
    Busy,
    #[error(
        "the system's Bluetooth service does not answer: check that BlueZ is installed and \
         that bluetooth.service is running"
    )]
    NoService,
    #[error("the system stopped the Bluetooth advertisement")]
    Stopped,
    #[error("Bluetooth failed: {0}")]
    System(String),
}

/// An advertisement being sent. Dropping it stops it.
pub struct Advertiser(system::Advertiser);

impl Advertiser {
    /// Returns once the system says that it sends the advertisement. Must run on a Tokio
    /// runtime with its timer, and with its I/O on Linux.
    pub async fn start(advertisement: &Advertisement) -> Result<Self, BleError> {
        system::Advertiser::start(advertisement).await.map(Self)
    }

    /// Waits until the system stops the advertisement by itself, and says why. BlueZ says
    /// nothing when Bluetooth is only switched off: it resumes when it is on again.
    pub async fn stopped(&mut self) -> BleError {
        self.0.stopped().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bytes_are_airdrops_with_no_contact_hash() {
        assert_eq!(COMPANY.to_le_bytes(), [0x4c, 0x00]);
        assert_eq!(
            Advertisement::with_tag([0xa1, 0xb2, 0xc3]).manufacturer_data(),
            [
                0x05, 0x12, // AirDrop, 18 bytes
                0x40, 0xa1, 0xb2, 0xc3, // the tag
                0, 0, 0, 0, 3, // the version
                0, 0, 0, 0, 0, 0, 0, 0, // no contact hash
                0,
            ]
        );
    }

    #[test]
    fn a_random_tag_changes_only_the_tag() {
        let one = Advertisement::random();
        let (a, b) = (
            one.manufacturer_data(),
            Advertisement::random().manufacturer_data(),
        );
        assert_eq!((&a[..3], &a[6..]), (&b[..3], &b[6..]));
        assert!((0..4).any(|_| Advertisement::random() != one));
    }

    #[test]
    fn the_api_can_be_used_from_a_spawned_task() {
        fn send<T: Send>(_: T) {}
        send(async {
            let mut advertiser = Advertiser::start(&Advertisement::random()).await?;
            Err::<(), _>(advertiser.stopped().await)
        });
    }
}
