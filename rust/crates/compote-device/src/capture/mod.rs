//! Captures of what the device sends and receives, written as pcapng while they come in.
//! `network` reads the packets of its network interfaces; another kind of capture is another
//! [`Source`].

pub mod network;
pub mod pcapng;

use std::{
    fs::File,
    future::Future,
    io::{ErrorKind, Write},
    path::Path,
    time::Duration,
};

use anyhow::{Context, Result, bail};

/// A packet as it goes to the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    /// The interface it went through, such as `en0`.
    pub interface: String,
    /// What `data` starts with: a LINKTYPE_ value of [`pcapng`].
    pub link_type: u16,
    /// Microseconds since the Unix epoch.
    pub time: u64,
    pub direction: Option<Direction>,
    pub comment: Option<String>,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
}

/// What a [`Source`] received.
#[derive(Debug, PartialEq, Eq)]
pub enum Received {
    Packet(Packet),
    /// A packet the filter leaves out.
    Filtered,
    /// A packet compote doesn't understand.
    Unreadable,
}

/// Where packets come from.
pub trait Source {
    /// The next packet. An error means there won't be any other.
    fn next(&mut self) -> impl Future<Output = Result<Received>>;
}

/// When to stop by itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct Limits {
    pub duration: Option<Duration>,
    /// Packets written.
    pub count: Option<u64>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub written: u64,
    /// Bytes of the packets written.
    pub bytes: u64,
    pub filtered: u64,
    pub unreadable: u64,
}

/// Why a capture ended.
#[derive(Debug)]
pub enum End {
    /// Asked to, or a limit was reached.
    Stopped,
    /// The program reading the output went away.
    ReaderGone,
    /// The device was unplugged, or stopped sending.
    Lost(anyhow::Error),
}

/// Writes what `source` gives to `out` until `stop`, a limit, or the loss of the device.
/// `on_packet` receives the counts after each packet.
///
/// Every block is handed to `out` whole, in one write, so that the output can be read
/// whenever the capture ends.
pub async fn record(
    source: &mut impl Source,
    out: impl Write,
    limits: Limits,
    stop: impl Future<Output = ()>,
    mut on_packet: impl FnMut(&Counts),
) -> Result<(Counts, End)> {
    let mut counts = Counts::default();
    let mut writer = match pcapng::Writer::new(out) {
        Ok(writer) => writer,
        Err(error) => return write_failed(error, counts),
    };
    let deadline = async {
        match limits.duration {
            Some(duration) => tokio::time::sleep(duration).await,
            None => std::future::pending().await,
        }
    };
    tokio::pin!(stop, deadline);
    while limits.count.is_none_or(|count| counts.written < count) {
        // Biased: a flood of packets doesn't delay the end. Dropping `next` halfway through a
        // message is fine, since nothing is read after it.
        let received = tokio::select! {
            biased;
            _ = &mut stop => break,
            _ = &mut deadline => break,
            received = source.next() => received,
        };
        match received {
            Ok(Received::Packet(packet)) => {
                if let Err(error) = writer.packet(&packet) {
                    return write_failed(error, counts);
                }
                counts.written += 1;
                counts.bytes += packet.data.len() as u64;
            }
            Ok(Received::Filtered) => counts.filtered += 1,
            Ok(Received::Unreadable) => counts.unreadable += 1,
            Err(error) => return Ok((counts, End::Lost(error))),
        }
        on_packet(&counts);
    }
    Ok((counts, End::Stopped))
}

fn write_failed(error: std::io::Error, counts: Counts) -> Result<(Counts, End)> {
    if error.kind() == ErrorKind::BrokenPipe {
        return Ok((counts, End::ReaderGone));
    }
    Err(error).context("writing the capture")
}

/// Creates the file of a capture, readable by its owner only. One that exists is not replaced:
/// it may be a capture too, or be open to others.
pub fn create_file(path: &Path) -> Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => bail!(
            "{} already exists. Delete it, or give another name.",
            path.display()
        ),
        file => file.with_context(|| format!("creating {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use pcapng::tests::{Block, read};
    use std::{cell::RefCell, collections::VecDeque, rc::Rc};

    /// Gives `items`, then an error if `lost`, else nothing for ever.
    struct Fake {
        items: VecDeque<Received>,
        lost: bool,
    }

    impl Source for Fake {
        async fn next(&mut self) -> Result<Received> {
            match self.items.pop_front() {
                Some(received) => Ok(received),
                None if self.lost => Err(anyhow!("unplugged")),
                None => std::future::pending().await,
            }
        }
    }

    fn packet(byte: u8) -> Received {
        Received::Packet(Packet {
            interface: "en0".into(),
            link_type: pcapng::LINKTYPE_RAW,
            time: 1_000_000,
            direction: None,
            comment: None,
            data: vec![byte; 5],
        })
    }

    fn fake(lost: bool) -> Fake {
        Fake {
            items: [
                packet(1),
                Received::Filtered,
                packet(2),
                Received::Unreadable,
                packet(3),
            ]
            .into(),
            lost,
        }
    }

    fn data(file: &[u8]) -> Vec<u8> {
        read(file)
            .into_iter()
            .filter_map(|block| match block {
                Block::Packet { data, .. } => Some(data[0]),
                _ => None,
            })
            .collect()
    }

    const ALL: Counts = Counts {
        written: 3,
        bytes: 15,
        filtered: 1,
        unreadable: 1,
    };

    #[tokio::test]
    async fn an_interrupted_capture_is_a_valid_file() {
        let mut file = Vec::new();
        let (ask, asked) = tokio::sync::oneshot::channel();
        let mut ask = Some(ask);
        let (counts, end) = record(
            &mut fake(false),
            &mut file,
            Limits::default(),
            async { asked.await.unwrap() },
            // Ctrl-C while waiting for a fourth packet.
            |counts| {
                if counts.written == 3 {
                    ask.take().unwrap().send(()).unwrap();
                }
            },
        )
        .await
        .unwrap();
        assert!(matches!(end, End::Stopped));
        assert_eq!(counts, ALL);
        assert_eq!(data(&file), [1, 2, 3]);
    }

    #[tokio::test]
    async fn an_interruption_before_any_packet_leaves_a_valid_file() {
        let mut file = Vec::new();
        let (counts, _) = record(
            &mut fake(false),
            &mut file,
            Limits::default(),
            async {},
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(counts, Counts::default());
        assert_eq!(read(&file), [Block::Section]);
    }

    #[tokio::test]
    async fn losing_the_device_keeps_what_came_before() {
        let mut file = Vec::new();
        let (counts, end) = record(
            &mut fake(true),
            &mut file,
            Limits::default(),
            std::future::pending(),
            |_| {},
        )
        .await
        .unwrap();
        assert!(matches!(end, End::Lost(error) if error.to_string() == "unplugged"));
        assert_eq!(counts, ALL);
        assert_eq!(data(&file), [1, 2, 3]);
    }

    #[tokio::test]
    async fn the_count_is_of_packets_written() {
        let mut file = Vec::new();
        let limits = Limits {
            count: Some(2),
            duration: None,
        };
        let (counts, end) = record(
            &mut fake(true),
            &mut file,
            limits,
            std::future::pending(),
            |_| {},
        )
        .await
        .unwrap();
        assert!(matches!(end, End::Stopped));
        assert_eq!((counts.written, counts.filtered), (2, 1));
        assert_eq!(data(&file), [1, 2]);
    }

    #[tokio::test]
    async fn the_duration_ends_a_silent_capture() {
        let mut file = Vec::new();
        let limits = Limits {
            count: None,
            duration: Some(Duration::from_millis(20)),
        };
        let (_, end) = record(
            &mut fake(false),
            &mut file,
            limits,
            std::future::pending(),
            |_| {},
        )
        .await
        .unwrap();
        assert!(matches!(end, End::Stopped));
        assert_eq!(data(&file), [1, 2, 3]);
    }

    /// Keeps each write apart, and refuses them once `left` is 0.
    struct Pipe {
        writes: Rc<RefCell<Vec<Vec<u8>>>>,
        left: usize,
    }

    impl Write for Pipe {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.left == 0 {
                return Err(ErrorKind::BrokenPipe.into());
            }
            self.left -= 1;
            self.writes.borrow_mut().push(bytes.to_vec());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_killed_capture_is_a_valid_file_after_any_write() {
        let writes = Rc::default();
        let pipe = Pipe {
            writes: Rc::clone(&writes),
            left: usize::MAX,
        };
        record(
            &mut fake(true),
            pipe,
            Limits::default(),
            std::future::pending(),
            |_| {},
        )
        .await
        .unwrap();
        let writes = writes.borrow();
        // The section, the interface and three packets.
        assert_eq!(writes.len(), 5);
        for end in 1..=writes.len() {
            assert_eq!(read(&writes[..end].concat()).len(), end);
        }
    }

    #[tokio::test]
    async fn a_reader_that_leaves_ends_the_capture() {
        for (left, written) in [(0, 0), (3, 1)] {
            let pipe = Pipe {
                writes: Rc::default(),
                left,
            };
            let (counts, end) = record(
                &mut fake(false),
                pipe,
                Limits::default(),
                std::future::pending(),
                |_| {},
            )
            .await
            .unwrap();
            assert!(matches!(end, End::ReaderGone));
            assert_eq!(counts.written, written);
        }
    }

    #[test]
    fn the_file_is_private_and_never_replaced() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.pcapng");
        create_file(&path).unwrap().write_all(b"first").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let error = create_file(&path).unwrap_err().to_string();
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
    }
}
