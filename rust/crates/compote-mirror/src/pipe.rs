//! A pipe roomy enough for whole frames. The usual one (64 KB) makes ffmpeg wait for us
//! some thirty times a frame, which made the video late (TASK-471e).

use std::io::{self, PipeReader, PipeWriter};

/// The most asked for: beyond, a large window's frames get less than two.
const MOST: usize = 32 << 20;

/// A pipe that holds two frames of `frame` bytes, or as much of that as the system allows.
pub fn for_frames(frame: usize) -> io::Result<(PipeReader, PipeWriter)> {
    roomy(frame.saturating_mul(2).min(MOST))
}

#[cfg(windows)]
fn roomy(size: usize) -> io::Result<(PipeReader, PipeWriter)> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Pipes::CreatePipe;

    let (mut read, mut write) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: both pointers are to live locals, and null attributes are allowed (the
    // handles aren't inherited: Command duplicates the one it gives).
    let made = unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), size as u32) };
    if made == 0 {
        return io::pipe();
    }
    // SAFETY: CreatePipe succeeded, so both are open handles that nothing else owns.
    let (read, write) = unsafe {
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    };
    Ok((read.into(), write.into()))
}

#[cfg(target_os = "linux")]
fn roomy(mut size: usize) -> io::Result<(PipeReader, PipeWriter)> {
    let (read, write) = io::pipe()?;
    // Refused beyond /proc/sys/fs/pipe-max-size, 1 MB as a rule: the most it takes.
    while size > 1 << 16 && rustix::pipe::fcntl_setpipe_size(&write, size).is_err() {
        size /= 2;
    }
    Ok((read, write))
}

/// macOS has no way to ask for more.
#[cfg(not(any(windows, target_os = "linux")))]
fn roomy(_size: usize) -> io::Result<(PipeReader, PipeWriter)> {
    io::pipe()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn what_is_written_is_read_then_it_ends() {
        let (mut read, mut write) = for_frames(100).unwrap();
        write.write_all(b"frame").unwrap();
        drop(write);
        let mut got = Vec::new();
        read.read_to_end(&mut got).unwrap();
        assert_eq!(got, b"frame");
    }

    /// macOS keeps its usual pipe.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn it_takes_much_more_than_the_usual_pipe_without_a_reader() {
        let (read, mut write) = for_frames(500 << 10).unwrap();
        let (done, written) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // An unprivileged user on Linux may get less than asked, never this little.
            let _ = done.send(write.write_all(&vec![0; 256 << 10]).is_ok());
        });
        assert_eq!(
            written.recv_timeout(std::time::Duration::from_secs(10)),
            Ok(true)
        );
        drop(read);
    }
}
