//! The usbmux interface of an iPhone on Linux, through the kernel's usbfs.
//!
//! The iPhone starts in its photo-only USB configuration. One with usbmux is chosen here, as
//! usbmuxd does. Opening the device needs the udev rule `compote setup` installs.

use std::{
    io,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use nusb::{
    Device, Endpoint, MaybeFuture,
    descriptors::TransferType,
    transfer::{Buffer, Bulk, Direction, In, Out},
};

use super::mux::Pipes;

/// Class, subclass and protocol of the usbmux interface.
const USBMUX: (u8, u8, u8) = (0xff, 0xfe, 0x02);
/// Reads waiting in the kernel, so that it always has a buffer for the device to fill.
const READS: usize = 4;
const READ_SIZE: usize = 16 << 10;
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// How often a waiting read looks whether it has to stop.
const STOP_POLL: Duration = Duration::from_millis(200);

/// Nothing has to be held for the iPhone to keep the configuration we chose.
pub struct MuxReady;

impl MuxReady {
    pub fn hold() -> io::Result<Self> {
        Ok(Self)
    }
}

/// USB serial numbers of the iPhones, iPads and iPods plugged in.
pub fn plugged_in() -> Vec<String> {
    devices()
        .unwrap_or_default()
        .into_iter()
        .map(|(serial, _)| serial)
        .collect()
}

fn devices() -> io::Result<Vec<(String, nusb::DeviceInfo)>> {
    Ok(nusb::list_devices()
        .wait()?
        // 1290 to 12af: devices that run iOS.
        .filter(|d| d.vendor_id() == 0x05ac && (0x1290..=0x12af).contains(&d.product_id()))
        .filter_map(|d| {
            let serial = d.serial_number()?.trim_matches('\0').to_ascii_lowercase();
            Some((serial, d))
        })
        .collect())
}

/// Where usbmux is on the device: configuration, interface, and its two pipes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Location {
    configuration: u8,
    interface: u8,
    output: u8,
    input: u8,
}

fn locate(device: &Device) -> Option<Location> {
    let active = device
        .active_configuration()
        .ok()
        .map(|c| c.configuration_value());
    let found: Vec<Location> = device
        .configurations()
        .filter_map(|configuration| {
            let setting = configuration
                .interface_alt_settings()
                .find(|i| (i.class(), i.subclass(), i.protocol()) == USBMUX)?;
            let pipe = |direction| {
                setting
                    .endpoints()
                    .find(|e| e.transfer_type() == TransferType::Bulk && e.direction() == direction)
                    .map(|e| e.address())
            };
            Some(Location {
                configuration: configuration.configuration_value(),
                interface: setting.interface_number(),
                output: pipe(Direction::Out)?,
                input: pipe(Direction::In)?,
            })
        })
        .collect();
    // Changing configuration cuts what else uses the device: keep the active one if it will do.
    found
        .iter()
        .find(|l| Some(l.configuration) == active)
        .or(found.first())
        .copied()
}

pub struct UsbfsPipes {
    output: Mutex<Endpoint<Bulk, Out>>,
    input: Mutex<Endpoint<Bulk, In>>,
    stopped: AtomicBool,
}

/// Opens the usbmux interface of the device with this serial number.
pub fn open(serial: &str) -> io::Result<UsbfsPipes> {
    let (_, info) = devices()?
        .into_iter()
        .find(|(s, _)| s == serial)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "the device was unplugged"))?;
    let device = info.open().wait().map_err(|error| match error.kind() {
        nusb::ErrorKind::PermissionDenied => io::Error::new(
            io::ErrorKind::PermissionDenied,
            "you may not use this device over USB; run `compote setup` to allow it",
        ),
        _ => error.into(),
    })?;
    let location = locate(&device).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "the device offers no usbmux interface",
        )
    })?;
    tracing::debug!("usbmux is at {location:?}");
    let active = device.active_configuration().ok();
    if active.as_ref().map(|c| c.configuration_value()) != Some(location.configuration) {
        // The kernel refuses to change configuration while a driver holds an interface.
        for interface in active.iter().flat_map(|c| c.interfaces()) {
            let _ = device.detach_kernel_driver(interface.interface_number());
        }
        device.set_configuration(location.configuration).wait()?;
    }
    let interface = device
        .detach_and_claim_interface(location.interface)
        .wait()?;
    let output = interface.endpoint::<Bulk, Out>(location.output)?;
    let mut input = interface.endpoint::<Bulk, In>(location.input)?;
    for _ in 0..READS {
        input.submit(Buffer::new(READ_SIZE));
    }
    Ok(UsbfsPipes {
        output: Mutex::new(output),
        input: Mutex::new(input),
        stopped: AtomicBool::new(false),
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Pipes for UsbfsPipes {
    fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut input = lock(&self.input);
        let done = loop {
            if self.stopped.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::NotConnected.into());
            }
            if let Some(done) = input.wait_next_complete(STOP_POLL) {
                break done;
            }
        };
        done.status?;
        let length = done.actual_len;
        buffer
            .get_mut(..length)
            .ok_or(io::ErrorKind::InvalidInput)?
            .copy_from_slice(&done.buffer[..length]);
        let mut again = done.buffer;
        again.clear();
        again.set_requested_len(READ_SIZE);
        input.submit(again);
        Ok(length)
    }

    fn write(&self, data: &[u8]) -> io::Result<()> {
        let done = lock(&self.output).transfer_blocking(data.into(), WRITE_TIMEOUT);
        done.status?;
        if done.actual_len != data.len() {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                format!(
                    "{} bytes of {} went to the device",
                    done.actual_len,
                    data.len()
                ),
            ));
        }
        Ok(())
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }
}
