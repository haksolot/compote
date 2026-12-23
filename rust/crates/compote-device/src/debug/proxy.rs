//! debugserver's connection, on a port of this computer.

use std::{
    io::Write,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    path::PathBuf,
    time::Duration,
};

use anyhow::{Context, Result};
use idevice::ReadWrite;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::Instant,
};

use super::{Debugged, memory::Memory, packets, peer};

/// What the app printed just before it stopped can arrive after the stop. Past this delay it
/// is shown without waiting for the app to run again.
const LATE_OUTPUT: Duration = Duration::from_millis(200);
/// How long debugserver gets to let the app go once the debugger is gone.
const LEAVING: Duration = Duration::from_secs(3);
/// Bytes of the app's output in one packet.
const OUTPUT_CHUNK: usize = 1024;

/// A port of 127.0.0.1, chosen by the system, where one debugger reaches a debugged app.
///
/// The port only opens for the time the debugger takes to connect. Any program of this
/// computer can connect to it meanwhile, whoever runs it: one that isn't the debugger
/// compote started, or a program that one started, is hung up on.
pub struct Proxy {
    listener: TcpListener,
    address: SocketAddrV4,
    libraries: Option<PathBuf>,
}

impl Proxy {
    pub async fn new() -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .context("opening a port for the debugger")?;
        let SocketAddr::V4(address) = listener.local_addr()? else {
            unreachable!("bound to an IPv4 address");
        };
        Ok(Self {
            listener,
            address,
            libraries: None,
        })
    }

    /// Keeps the code and the symbols of iOS's libraries that the debugger reads in
    /// `directory`, for the next sessions.
    pub fn keep_libraries_in(mut self, directory: PathBuf) -> Self {
        self.libraries = Some(directory);
        self
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    /// Waits for the process `debugger`, then carries packets between it and `app` until one
    /// of them hangs up. The app is left running, unless the debugger closed it.
    ///
    /// `ended` is when that process ends: it may never connect.
    ///
    /// The app's output goes to the debugger, which shows it. What comes while the app is
    /// stopped can't: it goes to `late`, or waits for the app to run when there is none.
    pub async fn serve(
        self,
        app: Debugged,
        debugger: u32,
        ended: impl Future<Output = ()>,
        late: Option<&mut (dyn Write + Send)>,
    ) -> Result<()> {
        tokio::pin!(ended);
        let client = loop {
            let (client, from) = tokio::select! {
                accepted = self.listener.accept() => accepted?,
                () = &mut ended => {
                    leave(app.server, &State::default(), Default::default()).await;
                    return Ok(());
                }
            };
            let SocketAddr::V4(from) = from else { continue };
            if peer::is(debugger, from, self.address) != Some(false) {
                break client;
            }
            eprintln!("Refused a connection to the debugger's port from another program.");
        };
        // Nobody else gets in.
        drop(self.listener);
        client.set_nodelay(true)?;
        carry(client, app, Memory::new(self.libraries), late).await
    }
}

async fn carry(
    mut client: TcpStream,
    app: Debugged,
    mut memory: Memory,
    mut late: Option<&mut (dyn Write + Send)>,
) -> Result<()> {
    let Debugged {
        mut server,
        mut output,
        ..
    } = app;
    let mut state = State::default();
    let (mut from_client, mut from_server) =
        (packets::Splitter::default(), packets::Splitter::default());
    let mut buffers = (vec![0; 1 << 16], vec![0; 1 << 16], vec![0; 1 << 13]);
    let mut printed = Vec::new();
    let mut show_at = Instant::now();
    loop {
        tokio::select! {
            read = client.read(&mut buffers.0) => {
                let read = read.unwrap_or(0);
                if read == 0 {
                    break;
                }
                for piece in from_client.feed(&buffers.0[..read]) {
                    if state.idle()
                        && let Some(packet) = packets::payload(&piece)
                        && let Some(answer) =
                            memory.answer(packet, &mut *server, &mut from_server).await
                    {
                        let _ = client.write_all(&answer).await;
                        continue;
                    }
                    state.sent(&piece);
                    server.write_all(&piece).await.context("the device hung up")?;
                }
                server.flush().await.context("the device hung up")?;
                if state.running {
                    print(&mut client, &mut printed).await;
                }
            }
            read = server.read(&mut buffers.1) => {
                let read = read.unwrap_or(0);
                if read == 0 {
                    // The app ended and was let go, or the device went away: lldb says so.
                    state.gone = true;
                    break;
                }
                for mut piece in from_server.feed(&buffers.1[..read]) {
                    if state.running && packets::payload(&piece).is_some_and(packets::stops) {
                        print(&mut client, &mut printed).await;
                        show_at = Instant::now() + LATE_OUTPUT;
                    }
                    let question = state.received(&piece);
                    if let (Some(question), Some(answer)) = (question, packets::payload(&piece)) {
                        if question == b"x0,0" {
                            memory.binary = answer == b"OK";
                        } else if question.starts_with(b"jGetLoadedDynamicLibrariesInfos:") {
                            memory.learn(answer, &mut *server, &mut from_server).await;
                        } else if question.starts_with(b"qSupported") {
                            piece = packets::packet(&packets::uncompressed(answer));
                        }
                    }
                    // A client that is gone reads as such above.
                    let _ = client.write_all(&piece).await;
                }
            }
            read = read_output(&mut output, &mut buffers.2) => {
                if read == 0 {
                    output = None;
                    continue;
                }
                if printed.is_empty() && !state.running {
                    show_at = show_at.max(Instant::now());
                }
                printed.extend_from_slice(&buffers.2[..read]);
                if state.running {
                    print(&mut client, &mut printed).await;
                }
            }
            _ = tokio::time::sleep_until(show_at), if late.is_some() && !printed.is_empty() => {
                if let Some(late) = &mut late {
                    let _ = late.write_all(&printed).and_then(|()| late.flush());
                }
                printed.clear();
            }
        }
    }
    if !state.gone {
        leave(server, &state, from_server).await;
    }
    Ok(())
}

/// What the packets that went through tell.
#[derive(Default)]
struct State {
    /// lldb waits for the app to stop: the only time debugserver may send output.
    running: bool,
    /// The app is no longer debugged: it ended, or lldb detached from it or closed it.
    gone: bool,
    /// Packets are no longer acknowledged.
    quiet: bool,
    /// The packet debugserver has yet to answer.
    question: Option<Vec<u8>>,
}

impl State {
    /// Whether the proxy may ask debugserver something itself.
    fn idle(&self) -> bool {
        self.quiet && !self.running && self.question.is_none()
    }

    fn sent(&mut self, piece: &[u8]) {
        let Some(payload) = packets::payload(piece) else {
            return;
        };
        if packets::resumes(payload) {
            self.running = true;
        } else if matches!(payload, b"k" | b"D") || payload.starts_with(b"D;") {
            self.gone = true;
        }
        self.question = Some(payload.to_vec());
    }

    /// Returns the packet that `piece` answers.
    fn received(&mut self, piece: &[u8]) -> Option<Vec<u8>> {
        let payload = packets::payload(piece)?;
        if self.running && packets::stops(payload) {
            self.running = false;
            self.gone |= matches!(payload.first(), Some(b'W' | b'X'));
        }
        if self.running {
            return None;
        }
        let question = self.question.take()?;
        self.quiet |= question == b"QStartNoAckMode" && payload == b"OK";
        Some(question)
    }
}

/// Gives `printed` to lldb as debugserver gives the output of an app it launched itself.
async fn print(client: &mut TcpStream, printed: &mut Vec<u8>) {
    for chunk in printed.chunks(OUTPUT_CHUNK) {
        let payload = format!("O{}", crate::afc::hex(chunk));
        let packet = packets::packet(payload.as_bytes());
        let _ = client.write_all(&packet).await;
    }
    printed.clear();
}

async fn read_output(output: &mut Option<Box<dyn ReadWrite>>, buffer: &mut [u8]) -> usize {
    match output {
        Some(output) => output.read(buffer).await.unwrap_or(0),
        None => std::future::pending().await,
    }
}

async fn leave(mut server: Box<dyn ReadWrite>, state: &State, splitter: packets::Splitter) {
    let _ = tokio::time::timeout(LEAVING, let_go(&mut server, state, splitter)).await;
}

/// Has debugserver detach from the app, stopping it first if it runs, when lldb ended without
/// doing so.
async fn let_go(
    server: &mut Box<dyn ReadWrite>,
    state: &State,
    mut splitter: packets::Splitter,
) -> Result<()> {
    let mut buffer = [0; 4096];
    let mut waiting = state.running;
    if waiting {
        server.write_all(b"\x03").await?;
        server.flush().await?;
    }
    while waiting {
        let read = server.read(&mut buffer).await?;
        if read == 0 {
            return Ok(());
        }
        for piece in splitter.feed(&buffer[..read]) {
            waiting &= !packets::payload(&piece).is_some_and(packets::stops);
        }
    }
    server.write_all(&packets::packet(b"D")).await?;
    server.flush().await?;
    // Its answer, so that it isn't cut off before it obeys.
    let _ = server.read(&mut buffer).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::DuplexStream;

    /// A `Write` that can be looked at.
    #[derive(Clone, Default)]
    struct Shown(Arc<Mutex<Vec<u8>>>);

    impl Write for Shown {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Session {
        client: TcpStream,
        server: DuplexStream,
        output: DuplexStream,
        shown: Shown,
        proxy: tokio::task::JoinHandle<Result<()>>,
    }

    async fn session(debugger: u32) -> Session {
        let proxy = Proxy::new().await.unwrap();
        let address = proxy.address;
        assert!(address.ip().is_loopback());
        let (server, theirs) = tokio::io::duplex(1 << 12);
        let (output, printed) = tokio::io::duplex(1 << 12);
        let app = Debugged::new(500, Box::new(theirs), Some(Box::new(printed)));
        let shown = Shown::default();
        let mut late = shown.clone();
        let proxy = tokio::spawn(async move {
            let never = std::future::pending();
            proxy.serve(app, debugger, never, Some(&mut late)).await
        });
        let client = TcpStream::connect(address).await.unwrap();
        Session {
            client,
            server,
            output,
            shown,
            proxy,
        }
    }

    async fn expect(from: &mut (impl AsyncReadExt + Unpin), bytes: &[u8]) {
        let mut read = vec![0; bytes.len()];
        let all = tokio::time::timeout(Duration::from_secs(10), from.read_exact(&mut read));
        all.await.expect("nothing came").unwrap();
        assert_eq!(
            String::from_utf8_lossy(&read),
            String::from_utf8_lossy(bytes)
        );
    }

    #[tokio::test]
    async fn the_output_goes_to_lldb_only_while_the_app_runs() {
        let mut s = session(std::process::id()).await;
        s.client.write_all(b"+$qC#b4").await.unwrap();
        expect(&mut s.server, b"+$qC#b4").await;
        s.server.write_all(b"$QC1#00").await.unwrap();
        expect(&mut s.client, b"$QC1#00").await;

        s.client.write_all(b"$c#63").await.unwrap();
        expect(&mut s.server, b"$c#63").await;
        s.output.write_all(b"hi").await.unwrap();
        expect(&mut s.client, &packets::packet(b"O6869")).await;

        // Stopped: lldb would take output for the answer to what it asks next.
        s.server.write_all(b"$T05thread:1;#00").await.unwrap();
        expect(&mut s.client, b"$T05thread:1;#00").await;
        s.output.write_all(b"late").await.unwrap();
        tokio::time::sleep(LATE_OUTPUT * 3).await;
        assert_eq!(*s.shown.0.lock().unwrap(), b"late");
        s.server.write_all(b"$OK#9a").await.unwrap();
        expect(&mut s.client, b"$OK#9a").await;
    }

    #[tokio::test]
    async fn a_debugger_that_vanishes_leaves_the_app_running() {
        let mut s = session(std::process::id()).await;
        s.client.write_all(b"$c#63").await.unwrap();
        expect(&mut s.server, b"$c#63").await;
        drop(s.client);
        expect(&mut s.server, b"\x03").await;
        s.server.write_all(b"$O6869#00$T11#00").await.unwrap();
        expect(&mut s.server, b"$D#44").await;
        s.server.write_all(b"$OK#9a").await.unwrap();
        s.proxy.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_debugger_that_never_comes_leaves_the_app_running() {
        let (mut server, theirs) = tokio::io::duplex(1 << 12);
        let app = Debugged::new(500, Box::new(theirs), None);
        let proxy = Proxy::new().await.unwrap();
        let proxy = tokio::spawn(proxy.serve(app, 1, async {}, None));
        expect(&mut server, b"$D#44").await;
        server.write_all(b"$OK#9a").await.unwrap();
        proxy.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn an_app_let_go_or_closed_is_not_touched_again() {
        for end in [&b"$D#44"[..], b"$k#6b"] {
            let mut s = session(std::process::id()).await;
            s.client.write_all(end).await.unwrap();
            expect(&mut s.server, end).await;
            drop(s.client);
            s.proxy.await.unwrap().unwrap();
            let mut rest = Vec::new();
            s.server.read_to_end(&mut rest).await.unwrap();
            assert!(rest.is_empty(), "{rest:?}");
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[tokio::test]
    async fn another_program_is_hung_up_on() {
        let mut s = session(u32::MAX).await;
        let _ = s.client.write_all(b"$k#6b").await;
        // Closed, with or without an error.
        let mut buffer = [0; 16];
        let read = s.client.read(&mut buffer);
        let read = tokio::time::timeout(Duration::from_secs(10), read)
            .await
            .unwrap();
        assert!(matches!(read, Ok(0) | Err(_)));
        // The debugger can still come, and nothing reached the app.
        assert!(!s.proxy.is_finished());
        s.proxy.abort();
        let _ = s.proxy.await;
        let mut rest = Vec::new();
        s.server.read_to_end(&mut rest).await.unwrap();
        assert!(rest.is_empty());
    }
}
