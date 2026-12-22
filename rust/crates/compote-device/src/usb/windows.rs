//! The usbmux interface of an iPhone on Windows, through Apple's own USB driver
//! (appleusb.inf, signed by Microsoft and delivered by Windows Update on its own) but
//! without Apple Devices or its service. How it works was found on TASK-26e3:
//!
//! - AppleLowerFilter keeps the iPhone in its photo-only USB configuration until the named
//!   event QUERY_MUX_READY exists, then switches it to the one with usbmux, in about 1 s.
//!   It switches back when the event is gone, so [`MuxReady`] holds it.
//! - AppleUsbFilter refuses WinUSB (error 50) and offers its own device interface, whose
//!   control codes read and write the pipes.

use std::{
    ffi::c_void,
    io,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};

use windows_sys::{
    Win32::{
        Devices::DeviceAndDriverInstallation::{
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW,
            CM_Get_Device_Interface_ListW, CR_SUCCESS,
        },
        Foundation::{
            CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
            INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        },
        System::{
            IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects},
        },
    },
    core::{GUID, w},
};

use super::mux::Pipes;

const QUERY_MUX_READY: windows_sys::core::PCWSTR =
    w!("Global\\com.apple.MobileDeviceProcess.QueryMuxReady");
/// Every USB device.
const USB_DEVICES: GUID = GUID::from_u128(0xa5dcbf10_6530_11d2_901f_00c04fb951ed);
/// What AppleUsbFilter offers for the usbmux interface.
const APPLE_MUX: GUID = GUID::from_u128(0xf0b32be3_6678_4879_9230_e43845d805ee);

/// Codes of AppleUsbFilter for its first pipe, OUT, and its second, IN. The data to write
/// goes in the input buffer, the data read comes in the output one.
const WRITE_PIPE_1: u32 = 0x220041 + 4;
const READ_PIPE_2: u32 = 0x220022 + 8;

/// How long the switch to the usbmux configuration may take.
const SWITCH_TIMEOUT: Duration = Duration::from_secs(8);
const WRITE_TIMEOUT_MS: u32 = 10_000;

struct Handle(HANDLE);

// SAFETY: a kernel handle may be used and closed from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: we own the handle and nothing uses it any more.
        unsafe { CloseHandle(self.0) };
    }
}

/// Keeps iPhones in the configuration that has usbmux.
pub struct MuxReady(#[allow(dead_code)] Handle);

impl MuxReady {
    pub fn hold() -> io::Result<Self> {
        // SAFETY: the name is a constant, null-terminated string.
        let event = unsafe { CreateEventW(null(), 1, 1, QUERY_MUX_READY) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(Handle(event)))
    }
}

/// Paths of the present device interfaces of a class.
fn interfaces(class: &GUID) -> Vec<String> {
    // SAFETY: the buffer has the length that is passed, and the class outlives the calls.
    unsafe {
        let mut length = 0;
        if CM_Get_Device_Interface_List_SizeW(
            &mut length,
            class,
            null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        ) != CR_SUCCESS
        {
            return Vec::new();
        }
        let mut list = vec![0u16; length as usize];
        if CM_Get_Device_Interface_ListW(
            class,
            null(),
            list.as_mut_ptr(),
            length,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        ) != CR_SUCCESS
        {
            return Vec::new();
        }
        list.split(|c| *c == 0)
            .filter(|path| !path.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }
}

/// The USB serial number in the path of an iPhone's, iPad's or iPod's interface. Apple's
/// filter puts it after the class, in its reference string:
/// `\\?\usb#vid_05ac&pid_12a8&mi_01#6&...#{...}\usb#vid_05ac&pid_12a8#00008030001a2b3c4d5e802e#mux1`.
fn serial(path: &str) -> Option<String> {
    let path = path.to_ascii_lowercase();
    let mut parts = path.split('#');
    parts.find(|part| {
        // 1290 to 12af: devices that run iOS. A part with &mi_ is one of their interfaces.
        part.strip_prefix("vid_05ac&pid_")
            .and_then(|product| u16::from_str_radix(product, 16).ok())
            .is_some_and(|product| (0x1290..=0x12af).contains(&product))
    })?;
    parts.next().map(str::to_owned)
}

/// Apple's USB driver in Windows' driver store, if it is there.
pub fn apple_driver() -> Option<std::path::PathBuf> {
    let windows = std::env::var_os("SystemRoot")?;
    let store = std::path::Path::new(&windows).join(r"System32\DriverStore\FileRepository");
    let packages = std::fs::read_dir(store).ok()?.flatten();
    packages
        .filter(|package| {
            let name = package.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("appleusb.inf_") && package.path().is_dir()
        })
        .max_by_key(|package| package.metadata().and_then(|m| m.modified()).ok())
        .map(|package| package.path())
}

/// USB serial numbers of the iPhones plugged in, whatever their configuration.
pub fn plugged_in() -> Vec<String> {
    interfaces(&USB_DEVICES)
        .iter()
        .filter_map(|path| serial(path))
        .collect()
}

/// Opens the usbmux interface of the iPhone with this serial number, waiting for the switch
/// that a held [`MuxReady`] causes.
pub fn open(serial_number: &str) -> io::Result<ApplePipes> {
    let start = Instant::now();
    loop {
        let path = interfaces(&APPLE_MUX)
            .into_iter()
            .find(|path| serial(path).as_deref() == Some(serial_number));
        let error = match path.map(|path| ApplePipes::open(&path)) {
            Some(Ok(pipes)) => return Ok(pipes),
            Some(Err(error)) => error,
            None => io::Error::new(
                io::ErrorKind::NotFound,
                "Windows shows the iPhone without its usbmux interface: Apple's USB driver is \
                 missing. Windows Update installs it (Settings > Windows Update > Advanced \
                 options > Optional updates)",
            ),
        };
        if start.elapsed() > SWITCH_TIMEOUT {
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub struct ApplePipes {
    device: Handle,
    /// Set to end every operation.
    stopped: Handle,
}

/// A manual-reset event, not set.
fn event() -> io::Result<Handle> {
    // SAFETY: no pointer to read is passed.
    let event = unsafe { CreateEventW(null(), 1, 0, null()) };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(Handle(event))
}

impl ApplePipes {
    fn open(path: &str) -> io::Result<Self> {
        let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
        // SAFETY: the path is null-terminated and outlives the call.
        let device = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            )
        };
        if device == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            device: Handle(device),
            stopped: event()?,
        })
    }

    /// Runs one control code to its end and returns the bytes it transferred.
    fn control(
        &self,
        code: u32,
        input: &[u8],
        output: &mut [u8],
        timeout_ms: u32,
    ) -> io::Result<usize> {
        let pointer = |empty: bool, p: *mut c_void| if empty { null_mut() } else { p };
        // SAFETY: the buffers and the OVERLAPPED outlive the operation: this function only
        // returns once it completed, or was cancelled and completed.
        unsafe {
            let event = event()?;
            let mut overlapped: OVERLAPPED = std::mem::zeroed();
            overlapped.hEvent = event.0;
            let started = DeviceIoControl(
                self.device.0,
                code,
                pointer(input.is_empty(), input.as_ptr().cast_mut().cast()),
                input.len() as u32,
                pointer(output.is_empty(), output.as_mut_ptr().cast()),
                output.len() as u32,
                null_mut(),
                &mut overlapped,
            );
            if started == 0 && GetLastError() != ERROR_IO_PENDING {
                return Err(io::Error::last_os_error());
            }
            let events = [event.0, self.stopped.0];
            let waited = WaitForMultipleObjects(2, events.as_ptr(), 0, timeout_ms);
            if waited != WAIT_OBJECT_0 {
                CancelIoEx(self.device.0, &overlapped);
            }
            let mut transferred = 0;
            let done = GetOverlappedResult(self.device.0, &overlapped, &mut transferred, 1);
            if done == 0 {
                return Err(match waited {
                    WAIT_OBJECT_0 => io::Error::last_os_error(),
                    WAIT_TIMEOUT => io::ErrorKind::TimedOut.into(),
                    _ => io::ErrorKind::NotConnected.into(),
                });
            }
            Ok(transferred as usize)
        }
    }
}

impl Pipes for ApplePipes {
    fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        self.control(READ_PIPE_2, &[], buffer, INFINITE)
    }

    fn write(&self, data: &[u8]) -> io::Result<()> {
        let written = self.control(WRITE_PIPE_1, data, &mut [], WRITE_TIMEOUT_MS)?;
        if written != data.len() {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                format!("{written} bytes of {} went to the device", data.len()),
            ));
        }
        Ok(())
    }

    fn stop(&self) {
        // SAFETY: the event lives as long as self.
        unsafe { SetEvent(self.stopped.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_serial_number_of_iphones_only() {
        let mux = r"\\?\usb#vid_05ac&pid_12a8&mi_01#6&18140424&0&0001#{f0b32be3-6678-4879-9230-e43845d805ee}\usb#vid_05ac&pid_12a8#00008030001a2b3c4d5e802e#mux1";
        assert_eq!(serial(mux).as_deref(), Some("00008030001a2b3c4d5e802e"));
        let device = r"\\?\USB#VID_05AC&PID_12A8#00008030001A2B3C4D5E802E#{a5dcbf10-6530-11d2-901f-00c04fb951ed}";
        assert_eq!(serial(device).as_deref(), Some("00008030001a2b3c4d5e802e"));
        let keyboard =
            r"\\?\usb#vid_05ac&pid_024f#5&1234&0&1#{a5dcbf10-6530-11d2-901f-00c04fb951ed}";
        assert_eq!(serial(keyboard), None);
        let hub = r"\\?\usb#vid_8087&pid_0026#5&1234&0&14#{a5dcbf10-6530-11d2-901f-00c04fb951ed}";
        assert_eq!(serial(hub), None);
    }
}
