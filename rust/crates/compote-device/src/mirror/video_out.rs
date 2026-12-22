//! The video to stdout, from a thread of its own: what waits goes in one write.

use std::io::Write;

use tokio::sync::mpsc::Receiver;

/// The most joined in one write: what a viewer reads at once, a few times over.
const MOST: usize = 256 << 10;

/// A piece of the elementary stream, with what to say once it is written.
pub struct Chunk<T> {
    pub bytes: Vec<u8>,
    pub note: Option<T>,
}

/// Writes the chunks that come until there are no more, or `out` is closed. Those that
/// came while the last ones were written go together: a picture is some ten packets, and a
/// write for each costs as many turns of the scheduler, long ones on a busy computer
/// (TASK-4ad9). Nothing waits for a chunk that isn't there yet.
pub fn write<T>(mut chunks: Receiver<Chunk<T>>, mut out: impl Write, mut written: impl FnMut(T)) {
    while let Some(first) = chunks.blocking_recv() {
        let mut bytes = first.bytes;
        let mut notes: Vec<T> = first.note.into_iter().collect();
        while bytes.len() < MOST
            && let Ok(next) = chunks.try_recv()
        {
            bytes.extend(next.bytes);
            notes.extend(next.note);
        }
        if out.write_all(&bytes).and_then(|()| out.flush()).is_err() {
            return;
        }
        notes.into_iter().for_each(&mut written);
    }
}

/// Stdout without the standard library's buffer, which cuts each write at its last 0x0A.
pub fn stdout() -> std::io::Result<std::fs::File> {
    #[cfg(windows)]
    let handle = std::os::windows::io::AsHandle::as_handle(&std::io::stdout()).try_clone_to_owned();
    #[cfg(unix)]
    let handle = std::os::fd::AsFd::as_fd(&std::io::stdout()).try_clone_to_owned();
    Ok(handle?.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    /// Keeps each write apart; the first ones may take their time.
    struct Slow<F: FnMut()>(Vec<Vec<u8>>, F);
    impl<F: FnMut()> Write for Slow<F> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.push(bytes.to_vec());
            self.1();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn what_came_during_a_write_goes_in_the_next_one() {
        let (tx, rx) = mpsc::channel(16);
        let chunk = |bytes: &[u8], note| Chunk {
            bytes: bytes.to_vec(),
            note,
        };
        tx.try_send(chunk(b"a", Some(1))).unwrap();
        let mut late = Some(tx);
        let mut out = Slow(Vec::new(), move || {
            if let Some(tx) = late.take() {
                tx.try_send(chunk(b"b\n", None)).unwrap();
                tx.try_send(chunk(b"c", None)).unwrap();
                tx.try_send(chunk(b"d", Some(2))).unwrap();
            }
        });
        let mut notes = Vec::new();
        write(rx, &mut out, |n| notes.push(n));
        assert_eq!(out.0, [&b"a"[..], b"b\ncd"]);
        assert_eq!(notes, [1, 2]);
    }

    #[test]
    fn stdout_takes_whole_writes() {
        let text = b"video_out: a line\nand more\n";
        assert_eq!(stdout().unwrap().write(text).unwrap(), text.len());
    }

    #[test]
    fn a_closed_output_ends_it() {
        struct Closed;
        impl Write for Closed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (tx, rx) = mpsc::channel::<Chunk<()>>(1);
        let chunk = Chunk {
            bytes: vec![1],
            note: None,
        };
        tx.try_send(chunk).unwrap();
        write(rx, Closed, |()| ());
        assert!(tx.is_closed());
    }
}
