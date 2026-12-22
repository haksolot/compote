//! One connection to the companion app: who is there, what it has to capture and play, and
//! how late everything arrives.

use std::{future::Future, time::Duration};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc,
    task::JoinSet,
    time::{Instant, MissedTickBehavior, interval, timeout},
};

use super::{
    clock::{Local, Offset, Sample},
    wav::Format,
    wire::{self, KEYFRAME, Kind, Message, PROTOCOL, Side},
};

/// How long the app gets to listen and prove itself once launched.
const START_TIMEOUT: Duration = Duration::from_secs(10);
const RETRY_EVERY: Duration = Duration::from_millis(200);
/// How long the app gets to say who it is.
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// The app stops capturing when it hears nothing for 5 s.
const PING_EVERY: Duration = Duration::from_millis(500);
const CHUNK: Duration = Duration::from_millis(20);
/// How long before it should be heard a chunk of sound is sent: what the app holds to play
/// without a gap when one is late.
const LEAD: Duration = Duration::from_millis(60);
/// A stream silent for this long has stopped.
const STALL: Duration = Duration::from_millis(500);
const ANSWER_STALL: Duration = Duration::from_millis(1500);
/// How long the last chunks get to be heard.
const LAST_SOUND: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Camera {
    Back,
    Front,
}

/// PCM to play.
pub struct Sound {
    pub format: Format,
    pub samples: Vec<u8>,
}

#[derive(Default)]
pub struct Request {
    pub camera: Option<Camera>,
    pub microphone: bool,
    pub speaker: Option<Sound>,
}

impl Request {
    fn start(&self) -> Value {
        json!({
            "camera": self.camera.map(|c| match c {
                Camera::Back => "back",
                Camera::Front => "front",
            }),
            "microphone": self.microphone,
            "speaker": self.speaker.as_ref().map(|s| json!({
                "rate": s.format.rate,
                "channels": s.format.channels,
            })),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stream {
    Camera,
    Microphone,
    Speaker,
    /// The app's answers to pings: when they stop too, iOS has suspended the whole app.
    App,
}

/// A frame or a piece of sound that made its way. Times are on this computer's clock, in
/// nanoseconds.
#[derive(Debug)]
pub struct Arrival<'a> {
    pub stream: Stream,
    pub keyframe: bool,
    /// When the device captured it; for the speaker, when this computer sent it.
    pub from: i64,
    /// When this computer had it whole; for the speaker, when it started to be heard.
    pub to: i64,
    /// H.264 or PCM; empty for the speaker.
    pub data: &'a [u8],
}

#[derive(Debug)]
pub enum Report<'a> {
    /// The app proved that it is the one compote launched; its Hello.
    Connected(&'a Value),
    /// The first comparison of the clocks.
    Clock(Sample),
    /// What the app says happened to it, with an `event`.
    App(&'a Value),
    Arrived(Arrival<'a>),
    Stalled(Stream),
    /// It came back after this long.
    Resumed(Stream, Duration),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// `stop` finished.
    Stopped,
    /// The app closed the connection, or the device did for it.
    Closed,
    /// The sound was played, and nothing else was asked for.
    Played,
}

#[derive(Debug)]
pub struct Summary {
    pub end: End,
    /// The best comparison of the clocks at the end.
    pub clock: Option<Sample>,
    /// Pieces of sound not sent because the app didn't take them.
    pub unsent: usize,
}

/// A connection to the app that proved itself.
pub struct Connected<S> {
    stream: S,
    hello: Value,
}

/// The connection ended before the app proved itself: it may not be the app just launched.
#[derive(Debug)]
struct Broken;

impl std::fmt::Display for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the companion app closed the connection before it said who it is")
    }
}

/// Connects with `connect` until the app proves that it holds `token`. A connection dropped
/// before that is tried again, as a port where nothing listens yet: the app makes its listener
/// again when it comes to the foreground, and one launched before may still be ending. A wrong
/// answer is an error at once.
pub async fn open<S>(
    token: &str,
    mut connect: impl AsyncFnMut() -> Result<S>,
) -> Result<Connected<S>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        let error = match connect().await {
            Ok(mut stream) => {
                let hello = timeout(HELLO_TIMEOUT, shake_hands(&mut stream, token))
                    .await
                    .context("the companion app doesn't answer")?;
                match hello {
                    Ok(hello) => return Ok(Connected { stream, hello }),
                    Err(error) if error.is::<Broken>() => {
                        // Said, since it should be rare: it tells a slow start from a fault.
                        eprintln!("Trying again: {error:#}.");
                        error
                    }
                    Err(error) => return Err(error),
                }
            }
            Err(error) => error,
        };
        if Instant::now() >= deadline {
            return Err(error);
        }
        tokio::time::sleep(RETRY_EVERY).await;
    }
}

/// Proves to each side that the other holds `token`, and returns the app's Hello.
async fn shake_hands<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    token: &str,
) -> Result<Value> {
    let ours = uuid::Uuid::new_v4().simple().to_string();
    let hello = json!({ "protocol": PROTOCOL, "nonce": ours });
    Message::json(Kind::Hello, 0, hello)
        .write(stream)
        .await
        .context(Broken)?;
    let answer = match Message::read(stream).await {
        Ok(answer) => answer.context(Broken)?,
        Err(error) if error.is::<std::io::Error>() => return Err(error.context(Broken)),
        Err(error) => return Err(error),
    };
    if answer.kind != Kind::Hello {
        bail!("the companion app didn't say who it is");
    }
    let hello = answer.parse_json()?;
    if hello["protocol"] != PROTOCOL {
        bail!(
            "the companion app speaks version {} of the protocol, compote version {PROTOCOL}: install the one that goes with this compote",
            hello["protocol"]
        );
    }
    let text = |key: &str| hello[key].as_str().unwrap_or_default();
    let theirs = text("nonce");
    if !wire::proves(text("proof"), token, Side::App, &ours, theirs) {
        bail!("another app than the one compote launched answers on this port of the device");
    }
    let proof = wire::proof(token, Side::Computer, &ours, theirs);
    Message::json(Kind::Proof, 0, json!({ "proof": proof }))
        .write(stream)
        .await?;
    Ok(hello)
}

/// When something of a stream last came, and whether its silence was reported.
struct Watch {
    stream: Stream,
    limit: Duration,
    last: Option<Instant>,
    stalled: bool,
}

impl Watch {
    fn new(stream: Stream, limit: Duration) -> Self {
        Self {
            stream,
            limit,
            last: None,
            stalled: false,
        }
    }

    fn arrived(&mut self) -> Option<Report<'static>> {
        let gap = self.last.replace(Instant::now())?.elapsed();
        std::mem::take(&mut self.stalled).then_some(Report::Resumed(self.stream, gap))
    }

    fn check(&mut self) -> Option<Report<'static>> {
        if self.stalled || self.last?.elapsed() < self.limit {
            return None;
        }
        self.stalled = true;
        Some(Report::Stalled(self.stream))
    }
}

/// The sound on its way to the app.
struct Player {
    chunks: std::vec::IntoIter<Vec<u8>>,
    began: Option<Instant>,
    sent: u32,
    outstanding: usize,
    unsent: usize,
}

impl Player {
    fn new(sound: Sound) -> Self {
        let frames = sound.format.rate as usize * CHUNK.as_millis() as usize / 1000;
        let size = frames * sound.format.bytes_per_frame();
        let chunks: Vec<_> = sound.samples.chunks(size).map(<[u8]>::to_vec).collect();
        Self {
            chunks: chunks.into_iter(),
            began: None,
            sent: 0,
            outstanding: 0,
            unsent: 0,
        }
    }

    /// Sends the chunks that are due.
    fn send(&mut self, to: &mpsc::Sender<Message>) {
        let Some(began) = self.began else { return };
        while began.elapsed() + LEAD >= CHUNK * self.sent {
            let Some(chunk) = self.chunks.next() else {
                return;
            };
            self.sent += 1;
            match to.try_send(Message::new(Kind::Play, 0, chunk)) {
                Ok(()) => self.outstanding += 1,
                Err(_) => self.unsent += 1,
            }
        }
    }

    fn done(&self) -> bool {
        self.chunks.len() == 0
            && self.began.is_some_and(|began| {
                self.outstanding == 0 || began.elapsed() > CHUNK * self.sent + LAST_SOUND
            })
    }
}

/// Runs the session until `stop` finishes, the app leaves, or the only thing asked for, a
/// sound, was played. `report` is told everything as it happens.
pub async fn run<S>(
    connected: Connected<S>,
    request: Request,
    stop: impl Future<Output = ()>,
    mut report: impl FnMut(Report) -> Result<()>,
) -> Result<Summary>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let clock = Local::new();
    let Connected { stream, hello } = connected;
    report(Report::Connected(&hello))?;

    // Reading and writing each have a task: a suspended app takes nothing, and a write that
    // waits for it must not keep the silence from being noticed. They end with `tasks`.
    let (mut from_app, mut to_app) = tokio::io::split(stream);
    let (sender, mut outgoing) = mpsc::channel::<Message>(64);
    let (arrived, mut incoming) = mpsc::channel(64);
    let mut tasks = JoinSet::new();
    tasks.spawn(async move {
        while let Some(mut message) = outgoing.recv().await {
            message.time = clock.now();
            if message.write(&mut to_app).await.is_err() {
                // The reader sees the end too, and says it.
                return;
            }
        }
    });
    tasks.spawn(async move {
        loop {
            let message = Message::read(&mut from_app).await;
            let last = !matches!(message, Ok(Some(_)));
            if arrived.send((message, clock.now())).await.is_err() || last {
                return;
            }
        }
    });

    let start = request.start();
    let only_sound = request.camera.is_none() && !request.microphone;
    let mut player = request.speaker.map(Player::new);
    let mut offset = Offset::default();
    let mut started = false;
    let mut camera = Watch::new(Stream::Camera, STALL);
    let mut microphone = Watch::new(Stream::Microphone, STALL);
    let mut speaker = Watch::new(Stream::Speaker, STALL);
    let mut app = Watch::new(Stream::App, ANSWER_STALL);

    let mut ping = interval(PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut tick = interval(CHUNK / 2);
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    tokio::pin!(stop);
    let end = loop {
        let (message, at) = tokio::select! {
            () = &mut stop => break End::Stopped,
            _ = ping.tick() => {
                let _ = sender.try_send(Message::new(Kind::Ping, 0, Vec::new()));
                continue;
            }
            _ = tick.tick() => {
                if let Some(player) = &mut player {
                    player.send(&sender);
                    if player.done() && only_sound {
                        break End::Played;
                    }
                    if player.outstanding == 0 {
                        // Nothing is left to hear: this silence is no stall.
                        speaker.last = None;
                    }
                }
                for watch in [&mut camera, &mut microphone, &mut speaker, &mut app] {
                    if let Some(stalled) = watch.check() {
                        report(stalled)?;
                    }
                }
                continue;
            }
            message = incoming.recv() => message.context("reading from the app stopped")?,
        };
        let message = match message {
            Ok(Some(message)) => message,
            Ok(None) => break End::Closed,
            // A connection cut in the middle of a message is an end too.
            Err(error) if error.downcast_ref::<std::io::Error>().is_some() => break End::Closed,
            Err(error) => return Err(error),
        };
        let watch = match message.kind {
            Kind::Pong => &mut app,
            Kind::Video => &mut camera,
            Kind::Audio => &mut microphone,
            Kind::Played => &mut speaker,
            Kind::Event => {
                let event = message.parse_json()?;
                if event["event"] == "started"
                    && event["stream"] == "speaker"
                    && let Some(player) = &mut player
                {
                    player.began.get_or_insert_with(Instant::now);
                }
                report(Report::App(&event))?;
                continue;
            }
            kind => bail!("the companion app sent a {kind:?}, which only compote sends"),
        };
        if let Some(resumed) = watch.arrived() {
            report(resumed)?;
        }
        let stream = watch.stream;
        if message.kind == Kind::Pong {
            offset.add(message.integer(0)?, message.integer(1)?, message.time, at);
            // Only now, so that every frame can be dated.
            if !started && let Some(best) = offset.best() {
                started = true;
                report(Report::Clock(best))?;
                let start = Message::json(Kind::Start, 0, start.clone());
                sender.send(start).await.context("the app left")?;
            }
            continue;
        }
        let device = offset
            .to_local(message.time)
            .context("the app sent something before it was asked")?;
        let (from, to) = if message.kind == Kind::Played {
            if let Some(player) = &mut player {
                player.outstanding = player.outstanding.saturating_sub(1);
            }
            (message.integer(0)? as i64, device)
        } else {
            (device, at as i64)
        };
        report(Report::Arrived(Arrival {
            stream,
            keyframe: message.flags & KEYFRAME != 0,
            from,
            to,
            data: if message.kind == Kind::Played {
                &[]
            } else {
                &message.payload
            },
        }))?;
    };
    // Closes the connection, which is what stops the capture.
    tasks.shutdown().await;
    Ok(Summary {
        end,
        clock: offset.best(),
        unsent: player.map_or(0, |p| p.unsent),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{DuplexStream, duplex};

    const TOKEN: &str = "secret";
    /// How far ahead the fake device's clock is.
    const AHEAD: u64 = 5_000_000_000_000;
    const MS: u64 = 1_000_000;

    /// `run` on the only connection there is.
    async fn run(
        stream: DuplexStream,
        token: &str,
        request: Request,
        stop: impl Future<Output = ()>,
        report: impl FnMut(Report) -> Result<()>,
    ) -> Result<Summary> {
        let mut stream = Some(stream);
        let connected = open(token, async || stream.take().context("a second connection")).await?;
        super::run(connected, request, stop, report).await
    }

    fn both() -> Request {
        Request {
            camera: Some(Camera::Front),
            microphone: true,
            speaker: None,
        }
    }

    /// The app's side of the connection.
    struct FakeApp {
        stream: DuplexStream,
        clock: Local,
    }

    impl FakeApp {
        fn new() -> (DuplexStream, Self) {
            let (ours, stream) = duplex(1 << 20);
            let clock = Local::new();
            (ours, Self { stream, clock })
        }

        fn now(&self) -> u64 {
            self.clock.now() + AHEAD
        }

        async fn send(&mut self, kind: Kind, time: u64, payload: &[u8]) {
            let message = Message::new(kind, time, payload.to_vec());
            let _ = message.write(&mut self.stream).await;
        }

        async fn event(&mut self, event: Value) {
            let time = self.now();
            self.send(Kind::Event, time, event.to_string().as_bytes())
                .await;
        }

        /// Says hello with `token`; returns whether the computer proved that it has it too.
        async fn greet(&mut self, token: &str) -> bool {
            let hello = Message::read(&mut self.stream).await.unwrap().unwrap();
            let theirs = hello.parse_json().unwrap()["nonce"].clone();
            let theirs = theirs.as_str().unwrap();
            let proof = wire::proof(token, Side::App, theirs, "n");
            let hello = json!({ "protocol": PROTOCOL, "nonce": "n", "proof": proof });
            self.send(Kind::Hello, 0, hello.to_string().as_bytes())
                .await;
            let Ok(Some(answer)) = Message::read(&mut self.stream).await else {
                return false;
            };
            assert_eq!(answer.kind, Kind::Proof);
            let proof = answer.parse_json().unwrap()["proof"].clone();
            wire::proves(proof.as_str().unwrap(), token, Side::Computer, theirs, "n")
        }

        /// The next message that is not a ping, answering those.
        async fn next(&mut self) -> Option<Message> {
            loop {
                let message = Message::read(&mut self.stream).await.ok()??;
                if message.kind != Kind::Ping {
                    return Some(message);
                }
                let now = self.now();
                let payload = [message.time.to_be_bytes(), now.to_be_bytes()].concat();
                self.send(Kind::Pong, now, &payload).await;
            }
        }
    }

    #[tokio::test]
    async fn frames_and_sound_arrive_dated_on_our_clock() {
        let (ours, mut app) = FakeApp::new();
        let device = tokio::spawn(async move {
            assert!(app.greet(TOKEN).await);
            let start = app.next().await.unwrap();
            assert_eq!(start.kind, Kind::Start);
            assert_eq!(
                start.parse_json().unwrap(),
                json!({ "camera": "front", "microphone": true, "speaker": null })
            );
            // Captured 40 ms before it is sent.
            let captured = app.now() - 40 * MS;
            let mut frame = Message::new(Kind::Video, captured, b"frame".to_vec());
            frame.flags = KEYFRAME;
            frame.write(&mut app.stream).await.unwrap();
            app.send(Kind::Audio, captured, b"pcm").await;
        });
        let mut seen = Vec::new();
        let summary = run(ours, TOKEN, both(), std::future::pending(), |report| {
            if let Report::Arrived(a) = report {
                let late = (a.to - a.from) as u64;
                assert!((38 * MS..140 * MS).contains(&late), "{late}");
                seen.push((a.stream, a.keyframe, a.data.to_vec()));
            }
            Ok(())
        })
        .await
        .unwrap();
        device.await.unwrap();
        assert_eq!(summary.end, End::Closed);
        assert_eq!(
            seen,
            [
                (Stream::Camera, true, b"frame".to_vec()),
                (Stream::Microphone, false, b"pcm".to_vec())
            ]
        );
    }

    #[tokio::test]
    async fn an_app_without_the_token_gets_nothing() {
        let (ours, mut app) = FakeApp::new();
        let device = tokio::spawn(async move { app.greet("a guess").await });
        let error = run(ours, TOKEN, both(), std::future::pending(), |_| Ok(()))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("another app"), "{error}");
        // Neither the token nor a proof made with it was sent.
        assert!(!device.await.unwrap());
    }

    /// The app's listener was closed with our connection waiting, or the app is ending.
    #[tokio::test]
    async fn a_connection_dropped_before_the_proof_is_made_again() {
        let mut attempts = 0;
        let connected = open(TOKEN, async || {
            attempts += 1;
            let attempt = attempts;
            let (ours, mut app) = FakeApp::new();
            tokio::spawn(async move {
                match attempt {
                    // Hangs up at once, so that our Hello can't be written.
                    1 => {}
                    // Hangs up after our Hello.
                    2 => drop(Message::read(&mut app.stream).await),
                    // Hangs up in the middle of its own.
                    3 => {
                        use tokio::io::AsyncWriteExt;
                        let _ = Message::read(&mut app.stream).await;
                        app.stream.write_all(&[1, 0, 0]).await.unwrap();
                    }
                    _ => assert!(app.greet(TOKEN).await),
                }
            });
            Ok(ours)
        })
        .await
        .unwrap();
        assert_eq!(connected.hello["nonce"], "n");
        assert_eq!(attempts, 4);
    }

    #[tokio::test(start_paused = true)]
    async fn an_app_that_always_hangs_up_is_given_up() {
        let began = Instant::now();
        let error = open(TOKEN, async || Ok(duplex(64).0)).await.err().unwrap();
        assert!(
            error.to_string().contains("closed the connection"),
            "{error}"
        );
        assert!(began.elapsed() >= START_TIMEOUT);
        assert!(began.elapsed() < START_TIMEOUT * 2);
    }

    #[tokio::test]
    async fn stopping_closes_the_connection() {
        let (ours, mut app) = FakeApp::new();
        let device = tokio::spawn(async move {
            app.greet(TOKEN).await;
            assert_eq!(app.next().await.unwrap().kind, Kind::Start);
            // Until the connection ends.
            app.next().await
        });
        let stop = tokio::time::sleep(Duration::from_millis(200));
        let summary = run(ours, TOKEN, both(), stop, |_| Ok(())).await.unwrap();
        assert_eq!(summary.end, End::Stopped);
        assert_eq!(device.await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_silence_is_told_from_a_suspended_app() {
        let (ours, mut app) = FakeApp::new();
        let device = tokio::spawn(async move {
            app.greet(TOKEN).await;
            app.next().await;
            let now = app.now();
            app.send(Kind::Video, now, b"1").await;
            // Goes on answering pings, without a frame.
            let _ = timeout(Duration::from_millis(1000), app.next()).await;
            let now = app.now();
            app.send(Kind::Video, now, b"2").await;
            app.event(json!({ "event": "phase", "phase": "background" }))
                .await;
            // Then nothing at all.
            tokio::time::sleep(Duration::from_millis(2200)).await;
        });
        let mut seen = Vec::new();
        run(ours, TOKEN, both(), std::future::pending(), |report| {
            seen.push(match report {
                Report::Stalled(stream) => format!("stalled {stream:?}"),
                Report::Resumed(stream, gap) => {
                    assert!(gap >= Duration::from_millis(900), "{gap:?}");
                    format!("resumed {stream:?}")
                }
                Report::App(event) => event["phase"].to_string(),
                _ => return Ok(()),
            });
            Ok(())
        })
        .await
        .unwrap();
        device.await.unwrap();
        assert_eq!(
            seen,
            [
                "stalled Camera",
                "resumed Camera",
                "\"background\"",
                "stalled Camera",
                "stalled App"
            ]
        );
    }

    #[tokio::test]
    async fn a_sound_is_sent_at_its_pace_and_ends_the_session() {
        let format = Format {
            rate: 8000,
            channels: 1,
        };
        // 300 ms and a bit: 16 chunks of 20 ms, the last one short.
        let samples: Vec<u8> = (0..4900u32).map(|i| i as u8).collect();
        let (ours, mut app) = FakeApp::new();
        let device = tokio::spawn(async move {
            app.greet(TOKEN).await;
            let start = app.next().await.unwrap().parse_json().unwrap();
            assert_eq!(start["speaker"], json!({ "rate": 8000, "channels": 1 }));
            app.event(json!({ "event": "started", "stream": "speaker" }))
                .await;
            let began = Instant::now();
            let mut heard: Vec<u8> = Vec::new();
            let mut took = Duration::ZERO;
            while let Some(message) = app.next().await {
                assert_eq!(message.kind, Kind::Play);
                took = began.elapsed();
                heard.extend(&message.payload);
                let at = app.now() + 30 * MS;
                app.send(Kind::Played, at, &message.time.to_be_bytes())
                    .await;
            }
            (heard, took)
        });
        let request = Request {
            speaker: Some(Sound {
                format,
                samples: samples.clone(),
            }),
            ..Request::default()
        };
        let mut played = 0;
        let summary = run(ours, TOKEN, request, std::future::pending(), |report| {
            if let Report::Arrived(a) = report {
                assert_eq!(a.stream, Stream::Speaker);
                assert!(a.to - a.from >= 29 * MS as i64, "{}", a.to - a.from);
                played += 1;
            }
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!((summary.end, summary.unsent, played), (End::Played, 0, 16));
        let (heard, took) = device.await.unwrap();
        assert_eq!(heard, samples);
        // Due at 15 x 20 ms, less the lead of 60 ms.
        assert!(took >= Duration::from_millis(230), "{took:?}");
    }
}
