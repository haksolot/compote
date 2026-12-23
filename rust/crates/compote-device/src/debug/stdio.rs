//! The standard streams of a debug adapter, which carry its protocol and nothing else.

use std::{fs::File, io::Result};

/// The standard input and output of this process, to give to another program. From here on,
/// what this process and those it starts print goes to standard error, and their input is
/// empty.
#[cfg(unix)]
pub fn take_stdio() -> Result<(File, File)> {
    use std::os::fd::{AsFd, AsRawFd};
    let input = File::from(std::io::stdin().as_fd().try_clone_to_owned()?);
    let output = File::from(std::io::stdout().as_fd().try_clone_to_owned()?);
    let empty = File::open("/dev/null")?;
    let stderr = std::io::stderr();
    for (from, to) in [(empty.as_raw_fd(), 0), (stderr.as_raw_fd(), 1)] {
        // SAFETY: both are open, and nothing else owns 0 and 1.
        if unsafe { libc::dup2(from, to) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok((input, output))
}

#[cfg(windows)]
pub fn take_stdio() -> Result<(File, File)> {
    use std::os::windows::io::{AsHandle, AsRawHandle, IntoRawHandle};
    use windows_sys::Win32::System::Console::{STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
    let input = File::from(std::io::stdin().as_handle().try_clone_to_owned()?);
    let output = File::from(std::io::stdout().as_handle().try_clone_to_owned()?);
    // Left open: it is the standard input until the end.
    let empty = File::open("NUL")?.into_raw_handle();
    let stderr = std::io::stderr().as_raw_handle();
    for (stream, handle) in [(STD_INPUT_HANDLE, empty), (STD_OUTPUT_HANDLE, stderr)] {
        // SAFETY: both handles are open, and stay so.
        if unsafe { SetStdHandle(stream, handle) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok((input, output))
}
