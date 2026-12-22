//! Captures of what the device sends and receives, written as pcapng while they come in.
//! `network` reads the packets of its network interfaces and `bluetooth` those of its Bluetooth
//! controller; another kind of capture is another [`Source`].

pub mod bluetooth;
pub mod network;
pub mod pcapng;

use std::{
    fs::File,
    future::Future,
    io::{ErrorKind, Write},
    path::Path,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, bail};
use idevice::IdeviceError;
use tokio::time::Instant;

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

/// A source that calls `notice` once if no packet came from it in the time given.
pub struct Watched<S, F> {
    source: S,
    /// None once a packet came, or the notice was given.
    notice: Option<F>,
    after: Duration,
    /// Counted from the first call to `next`.
    deadline: Option<Instant>,
}

impl<S: Source, F: FnOnce()> Watched<S, F> {
    pub fn new(source: S, after: Duration, notice: F) -> Self {
        Self {
            source,
            notice: Some(notice),
            after,
            deadline: None,
        }
    }

    /// Gives the notice now if no packet came and it wasn't given: the capture is over.
    pub fn finish(mut self) {
        self.give();
    }

    fn give(&mut self) {
        if let Some(notice) = self.notice.take() {
            notice();
        }
    }
}

impl<S: Source, F: FnOnce()> Source for Watched<S, F> {
    async fn next(&mut self) -> Result<Received> {
        if self.notice.is_none() {
            return self.source.next().await;
        }
        let after = self.after;
        let deadline = *self.deadline.get_or_insert_with(|| Instant::now() + after);
        let received = {
            let next = self.source.next();
            tokio::pin!(next);
            // The same `next` goes on after the notice: another one would start in the middle of
            // a message.
            tokio::select! {
                biased;
                received = &mut next => received,
                _ = tokio::time::sleep_until(deadline) => {
                    if let Some(notice) = self.notice.take() {
                        notice();
                    }
                    next.await
                }
            }
        };
        if matches!(received, Ok(Received::Packet(_))) {
            self.notice = None;
        }
        received
    }
}

/// Why the device didn't start its service for `what`. iOS 27.3 lists such services in the
/// tunnel over Wi-Fi, then refuses to start them.
fn refused(error: IdeviceError, wifi: bool, what: &str) -> anyhow::Error {
    let prohibited = error.to_string().contains("ServiceProhibited");
    anyhow::Error::new(error).context(if prohibited && wifi {
        format!("iOS refuses {what} over Wi-Fi. Plug the device in, and pass --usb")
    } else {
        format!("can't start the device's {what} service")
    })
}

/// Microseconds since the Unix epoch, for a packet the device gives no time for.
fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |time| time.as_micros() as u64)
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
    fn a_refusal_over_wifi_says_to_use_the_cable() {
        let prohibited = || IdeviceError::UnknownErrorType("ServiceProhibited".into());
        let wifi = refused(prohibited(), true, "packet capture").to_string();
        assert!(wifi.contains("--usb"), "{wifi}");
        for other in [
            refused(prohibited(), false, "packet capture"),
            refused(IdeviceError::Timeout, true, "packet capture"),
        ] {
            assert!(!other.to_string().contains("Wi-Fi"), "{other}");
        }
    }

    const AFTER: Duration = Duration::from_secs(5);

    /// Gives a packet after a time, in two parts: a `next` dropped between them loses it.
    struct Late {
        after: Duration,
        begun: bool,
    }

    impl Source for Late {
        async fn next(&mut self) -> Result<Received> {
            assert!(!self.begun, "started in the middle of a message");
            self.begun = true;
            tokio::time::sleep(self.after).await;
            self.begun = false;
            Ok(packet(1))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_source_is_noticed_once_and_waited_for() {
        for (seconds, noticed) in [(1, 0), (4, 0), (6, 1), (60, 1)] {
            let given = Rc::new(RefCell::new(0));
            let late = Late {
                after: Duration::from_secs(seconds),
                begun: false,
            };
            let mut source = Watched::new(late, AFTER, || *given.borrow_mut() += 1);
            for _ in 0..3 {
                assert_eq!(source.next().await.unwrap(), packet(1));
            }
            source.finish();
            assert_eq!(*given.borrow(), noticed, "{seconds}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn what_is_not_a_packet_does_not_count_as_one() {
        let given = Rc::new(RefCell::new(0));
        let silent = Fake {
            items: [Received::Unreadable].into(),
            lost: false,
        };
        let mut source = Watched::new(silent, AFTER, || *given.borrow_mut() += 1);
        source.next().await.unwrap();
        let waited = tokio::time::timeout(AFTER * 2, source.next()).await;
        assert!(waited.is_err());
        assert_eq!(*given.borrow(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_capture_that_ends_before_the_notice_gives_it_at_the_end() {
        for lost in [false, true] {
            let given = Rc::new(RefCell::new(0));
            let silent = Fake {
                items: [].into(),
                lost,
            };
            let mut source = Watched::new(silent, AFTER, || *given.borrow_mut() += 1);
            let limits = Limits {
                count: None,
                duration: Some(AFTER / 2),
            };
            let stop = std::future::pending();
            record(&mut source, Vec::new(), limits, stop, |_| {})
                .await
                .unwrap();
            assert_eq!(*given.borrow(), 0);
            source.finish();
            assert_eq!(*given.borrow(), 1);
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
