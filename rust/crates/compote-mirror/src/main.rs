//! compote-mirror: a window that shows a device's screen and drives it, through
//! `compote-device mirror-stream` (ADR-58e9, SPEC-2677). It never talks to a device.

mod annexb;
mod decoder;
mod detect;
mod device;
mod events;
mod feed;
mod geometry;
mod keys;
mod paint;
mod pipe;
mod pointer;
mod probe;
mod timing;
mod turn;

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::Parser;
use serde_json::json;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::window::{Window, WindowId};

use annexb::{PictureCounter, VpsFinder};
use decoder::{Decoder, Frame};
use device::{Input, Target};
use events::Event;
use feed::{Feed, Gate};
use geometry::{Rect, Size};
use pointer::{Pointer, Scroll};
use timing::Timing;
use turn::Turn;

/// How long a resize must settle before the decoder is restarted at the new size.
const RESIZE_SETTLE: Duration = Duration::from_millis(200);
/// How long an input error stays in the title.
const NOTICE: Duration = Duration::from_secs(4);
/// One wheel notch, in video pixels.
const WHEEL_LINE: f64 = 100.0;
/// How often the video thread looks at the time when no video arrives.
const TICK: Duration = Duration::from_millis(100);

#[derive(Parser)]
#[command(
    version,
    about = "Show a device's screen in a window and drive it with the mouse and keyboard",
    after_help = format!("Mouse: click and drag to touch, the wheel scrolls. Keys type on the device.\nShortcuts: {}.", keys::SHORTCUTS)
)]
struct Cli {
    #[command(flatten)]
    target: Target,
    /// The compote-device program (default: the one next to compote-mirror, else on PATH).
    #[arg(long)]
    compote_device: Option<PathBuf>,
    /// The ffmpeg program that decodes the video.
    #[arg(long, default_value = "ffmpeg")]
    ffmpeg: String,
    /// Print each input line sent to the device on stderr, with the time (to measure latency).
    #[arg(long)]
    trace: bool,
    /// The hardware decoding ffmpeg uses: auto (hardware when there is any, else
    /// software), none (software), or an ffmpeg hwaccel name (cuda, vaapi, vulkan, ...).
    #[arg(long, default_value = "auto")]
    hwaccel: String,
    /// Measure the latency: touch the picture at X,Y (fractions of its width and height
    /// with the device held in portrait, say 0.5,0.9) again and again, time each touch until
    /// the picture changes there, then print the figures and quit. Pick a spot where a touch
    /// only lights something up, such as a Calculator key.
    #[arg(long, value_name = "X,Y", value_parser = parse_point)]
    latency_probe: Option<(f64, f64)>,
    /// How many touches the latency probe times.
    #[arg(long, default_value_t = 50)]
    samples: usize,
    /// Append compote-device's timing events of the latency probe to this file.
    #[arg(long, hide = true, requires = "latency_probe")]
    timing_log: Option<PathBuf>,
}

fn parse_point(text: &str) -> Result<(f64, f64), String> {
    let parsed = text
        .split_once(',')
        .and_then(|(x, y)| Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?)));
    match parsed {
        Some((x, y)) if (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) => Ok((x, y)),
        _ => Err("expected X,Y as fractions of the picture, such as 0.5,0.9".into()),
    }
}

enum Wake {
    /// A decoded frame is waiting in `Shared::latest`.
    Frame,
    Device(Event),
    /// mirror-stream closed its stderr: it has exited.
    Ended,
}

/// What the window and the video thread share.
#[derive(Default)]
struct Shared {
    /// The decoder the window wants: the crop (displayed size) and the output size.
    wanted: Mutex<Option<(Option<Size>, Size)>>,
    /// The newest decoded frame not yet painted: a slow paint skips frames, never queues them.
    latest: Mutex<Option<Frame>>,
    /// Frames decoded since the start.
    decoded: AtomicUsize,
    /// The hardware accelerator ffmpeg decodes on, once it has said.
    hardware: Mutex<Option<String>>,
    /// What compote-device said of the time, when the probe runs.
    timing: Mutex<Timing>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    if cli.trace {
        // winit says why it drops input (a keymap it can't load, for one) only in its log.
        tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_max_level(tracing_subscriber::filter::LevelFilter::DEBUG)
            .init();
    }
    check_ffmpeg(&cli.ffmpeg)?;
    let program = cli
        .compote_device
        .clone()
        .unwrap_or_else(default_compote_device);
    let Some(found) = device::find(&program, &cli.target)? else {
        return Ok(ExitCode::FAILURE);
    };
    // The device agreed to, even if another one is plugged in meanwhile.
    let target = Target {
        udid: Some(found.udid),
        timing: cli.latency_probe.is_some(),
        ..cli.target.clone()
    };
    let mut child = Command::new(&program)
        .args(device::args(&target))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| {
            format!(
                "can't run {} (--compote-device to name it)",
                program.display()
            )
        })?;
    let input = Input::new(child.stdin.take().context("no stdin")?, cli.trace);
    let video = child.stdout.take().context("no stdout")?;
    let stderr = child.stderr.take().context("no stderr")?;

    let event_loop = EventLoop::<Wake>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let shared = Arc::new(Shared::default());

    let reader = {
        let (proxy, shared) = (proxy.clone(), shared.clone());
        let log = match &cli.timing_log {
            Some(path) => {
                let file = File::options().create(true).append(true).open(path);
                Some(file.with_context(|| format!("can't write {}", path.display()))?)
            }
            None => None,
        };
        std::thread::spawn(move || read_events(stderr, proxy, &shared, log))
    };
    let feeder = {
        let (shared, input) = (shared.clone(), input.clone());
        let (ffmpeg, hwaccel) = (cli.ffmpeg.clone(), cli.hwaccel.clone());
        let timed = target.timing;
        std::thread::spawn(move || {
            feed_decoder(video, &ffmpeg, &hwaccel, &shared, &input, &proxy, timed)
        })
    };

    let mut app = App::new(shared, input.clone(), found.name);
    app.trace = cli.trace;
    app.hwaccel = cli.hwaccel.clone();
    app.probe = cli
        .latency_probe
        .map(|at| probe::Probe::new(at, cli.samples.max(1), Instant::now()));
    event_loop.run_app(&mut app)?;

    input.close();
    finish(&mut child);
    // Its stdout closed with it: the feeder stops, and stops ffmpeg.
    let _ = feeder.join();
    // The reason may come after the window closed: the reader has the last word.
    match reader.join().ok().flatten() {
        Some(reason) => {
            eprintln!("Mirror stopped: {reason}");
            let clean = ["end of input", "interrupted"].contains(&reason.as_str());
            Ok(if clean {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        None => bail!("compote-device exited without saying why"),
    }
}

fn check_ffmpeg(ffmpeg: &str) -> Result<()> {
    // No stdin: ffmpeg reads the terminal, which stops it when run in the background.
    let found = Command::new(ffmpeg)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match found {
        Ok(status) if status.success() => Ok(()),
        _ => bail!(
            "can't run {ffmpeg}: compote-mirror decodes the video with FFmpeg; install it, or name it with --ffmpeg"
        ),
    }
}

fn default_compote_device() -> PathBuf {
    let name = format!("compote-device{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(&name)))
        .filter(|path| path.exists())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Lets mirror-stream stop the stream after its stdin closed, then makes sure it's gone.
/// After a lost link it looks for the device over Wi-Fi to end the mirror there, which it
/// gives up on well before this (TASK-b590).
fn finish(child: &mut Child) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// mirror-stream's stderr: events go to the window, human messages to our stderr.
/// Returns why the stream stopped, if mirror-stream said.
fn read_events(
    stderr: impl Read,
    proxy: EventLoopProxy<Wake>,
    shared: &Shared,
    mut log: Option<File>,
) -> Option<String> {
    let mut stopped = None;
    for line in BufReader::new(stderr).lines() {
        let Ok(line) = line else { break };
        match events::parse(&line) {
            Event::Message(text) => eprintln!("{text}"),
            Event::Timing(event) => {
                lock(&shared.timing).event(&event);
                if let Some(file) = &mut log {
                    let _ = writeln!(file, "{event}");
                }
            }
            event => {
                match &event {
                    Event::InputError { line, reason } => {
                        eprintln!("Input refused ({reason}): {line}")
                    }
                    Event::Stopped { reason } => stopped = Some(reason.clone()),
                    _ => {}
                }
                let _ = proxy.send_event(Wake::Device(event));
            }
        }
    }
    let _ = proxy.send_event(Wake::Ended);
    stopped
}

/// mirror-stream's stdout into ffmpeg. A decoder is (re)started for the size the window
/// wants, on a keyframe: one is asked for, and the new decoder is fed from its VPS on.
/// When ffmpeg falls behind (a hardware decoder starting up, a slow machine) the stream
/// is dropped up to the next keyframe rather than queued: late frames are not shown, unless
/// that keyframe doesn't come (see `feed`). The video is read on a thread of its own, so
/// that a keyframe that doesn't come is asked for again even when nothing arrives.
fn feed_decoder(
    mut video: impl Read + Send + 'static,
    ffmpeg: &str,
    hwaccel: &str,
    shared: &Arc<Shared>,
    input: &Input,
    proxy: &EventLoopProxy<Wake>,
    timed: bool,
) {
    let (chunks, received) = mpsc::sync_channel::<(Vec<u8>, Instant)>(256);
    std::thread::spawn(move || {
        let mut buffer = vec![0u8; 1 << 16];
        while let Ok(n @ 1..) = video.read(&mut buffer) {
            if chunks.send((buffer[..n].to_vec(), Instant::now())).is_err() {
                break;
            }
        }
    });
    let mut finder = VpsFinder::default();
    let mut counter = PictureCounter::default();
    let mut decoder: Option<Decoder> = None;
    let mut gate = Gate::default();
    // Video not fed: its bytes, the pictures that begin in them, when it arrived.
    let mut aside: Vec<(Vec<u8>, usize, Instant)> = Vec::new();
    // The decoder to start on the next keyframe, and when one was last asked for.
    let mut pending: Option<((Option<Size>, Size), Instant)> = None;
    loop {
        let chunk = match received.recv_timeout(TICK) {
            Ok(chunk) => Some(chunk),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let now = Instant::now();
        let wanted = *lock(&shared.wanted);
        let current = decoder.as_ref().map(|d| (d.crop, d.out));
        if let Some(wanted) = wanted
            && Some(wanted) != current
            && pending.is_none_or(|(size, asked)| size != wanted || now >= asked + feed::ASK_AGAIN)
        {
            pending = Some((wanted, now));
            input.send(&json!({"keyframe": true}));
        }
        let mut vps = None;
        let arrived = chunk.is_some();
        if let Some((chunk, at)) = chunk {
            vps = finder.find(&chunk);
            let pictures = counter.count(&chunk);
            if timed {
                lock(&shared.timing).received(pictures, at);
            }
            aside.push((chunk, pictures, at));
        }
        if let (Some(((crop, out), _)), Some(from)) = (pending, vps) {
            decoder = None;
            let (shared, proxy) = (shared.clone(), proxy.clone());
            let hardware = shared.clone();
            let on_frame = move |frame| {
                shared.decoded.fetch_add(1, Ordering::Relaxed);
                if lock(&shared.latest).replace(frame).is_none() {
                    let _ = proxy.send_event(Wake::Frame);
                }
            };
            let on_hardware = move |kind| *lock(&hardware.hardware) = Some(kind);
            match Decoder::spawn(ffmpeg, crop, out, hwaccel, on_frame, on_hardware) {
                Ok(mut started) => {
                    if let Some((chunk, _, at)) = aside.last() {
                        started.write_from(&chunk[from..], *at);
                    }
                    decoder = Some(started);
                    gate = Gate::default();
                }
                Err(e) => eprintln!("Error: {e:#}"),
            }
            pending = None;
            aside.clear();
            continue;
        }
        let Some(d) = decoder.as_mut() else {
            aside.clear();
            continue;
        };
        let step = gate.step(now, d.waiting(now), arrived, vps.is_some());
        if step.ask && pending.is_none() {
            input.send(&json!({"keyframe": true}));
        }
        if step.forget {
            d.clear_backlog();
        }
        let written = match (step.feed, vps, aside.last()) {
            (Feed::Nothing, ..) => continue,
            (Feed::FromKey, Some(from), Some((chunk, _, at))) => d.write_from(&chunk[from..], *at),
            _ => aside
                .iter()
                .all(|(chunk, pictures, at)| d.write(chunk, *pictures, *at)),
        };
        aside.clear();
        if !written {
            eprintln!("warning: ffmpeg stopped; restarting it");
            decoder = None;
        }
    }
}

/// The window's title: the device's name first, which a taskbar cuts last.
fn title(device: &str, picture: Option<(Size, &str)>) -> String {
    match picture {
        Some((size, orientation)) => format!(
            "{device} — compote mirror — {}×{} {orientation}",
            size.w, size.h
        ),
        None => format!("{device} — compote mirror — connecting…"),
    }
}

struct App {
    /// The device's name.
    device: String,
    shared: Arc<Shared>,
    input: Input,
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    /// The video's size and the interface's orientation, from mirror-stream's events.
    video: Option<(Size, String)>,
    /// How the video is turned to be shown upright.
    turn: Turn,
    window_size: Size,
    rect: Option<Rect>,
    frame: Option<Frame>,
    cursor: (f64, f64),
    mods: ModifiersState,
    pointer: Pointer,
    scroll: Scroll,
    resize_at: Option<Instant>,
    notice: Option<(String, Instant)>,
    title: String,
    trace: bool,
    typed: keys::Typed,
    probe: Option<probe::Probe>,
    /// The --hwaccel asked.
    hwaccel: String,
    /// When the probe started, and frames presented since.
    probe_start: Instant,
    presented: usize,
}

impl App {
    fn new(shared: Arc<Shared>, input: Input, device: String) -> Self {
        App {
            device,
            shared,
            input,
            window: None,
            surface: None,
            video: None,
            turn: Turn::None,
            window_size: Size { w: 0, h: 0 },
            rect: None,
            frame: None,
            cursor: (0.0, 0.0),
            mods: ModifiersState::empty(),
            pointer: Pointer::default(),
            scroll: Scroll::default(),
            resize_at: None,
            notice: None,
            title: String::new(),
            trace: false,
            typed: keys::Typed::default(),
            probe: None,
            hwaccel: String::new(),
            probe_start: Instant::now(),
            presented: 0,
        }
    }

    fn video_size(&self) -> Option<Size> {
        self.video.as_ref().map(|(size, _)| *size)
    }

    /// The size of the picture as shown, upright.
    fn picture_size(&self) -> Option<Size> {
        self.video_size().map(|video| self.turn.size(video))
    }

    fn relayout(&mut self) {
        self.rect = self
            .picture_size()
            .and_then(|picture| geometry::fit(picture, self.window_size));
    }

    /// Takes the size and orientation mirror-stream announced: turns the picture, and the
    /// window with it.
    fn on_geometry(&mut self, video: Size, orientation: String) {
        let turn = Turn::of(video, &orientation);
        if self.video_size() != Some(video) || self.turn != turn {
            // The finger is lifted where it is: the picture under it goes elsewhere.
            let lifted = [self.pointer.cancel(), self.scroll.cancel()];
            lifted.into_iter().for_each(|line| self.send(line));
        }
        self.video = Some((video, orientation));
        self.turn = turn;
        self.relayout();
        let picture = turn.size(video);
        if (picture.w > picture.h) == (self.window_size.w > self.window_size.h) {
            self.want_decoder();
        } else {
            // Turn the window with the picture. The decoder is chosen once the window has
            // its new size, which is that of the present one turned, or has kept the old.
            self.resize_at = Some(Instant::now() + RESIZE_SETTLE);
            if let Some(window) = &self.window
                && !window.is_maximized()
                && window.fullscreen().is_none()
            {
                let turned = PhysicalSize::new(self.window_size.h, self.window_size.w);
                if let Some(size) = window.request_inner_size(turned) {
                    self.window_size = Size {
                        w: size.width,
                        h: size.height,
                    };
                    self.relayout();
                }
            }
        }
        // A still screen sends no picture that would show the turn.
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// Asks the video thread for a decoder that outputs the picture at its on-screen size,
    /// not turned: `paint` turns it, so that a turn needs no new decoder, which would wait
    /// for a key picture.
    fn want_decoder(&self) {
        if let (Some(video), Some(rect)) = (self.video_size(), self.rect) {
            *lock(&self.shared.wanted) = Some((
                Some(video),
                self.turn.size(Size {
                    w: rect.w,
                    h: rect.h,
                }),
            ));
        }
    }

    /// The cursor in the video's pixels, which mirror-stream takes, if it is on the picture.
    fn on_picture(&self) -> Option<(f64, f64)> {
        let at = geometry::to_video(self.rect?, self.picture_size()?, self.cursor)?;
        Some(self.turn.to_video(self.video_size()?, at))
    }

    fn clamped(&self) -> Option<(f64, f64)> {
        let at = geometry::to_video_clamped(self.rect?, self.picture_size()?, self.cursor);
        Some(self.turn.to_video(self.video_size()?, at))
    }

    fn send(&self, line: Option<serde_json::Value>) {
        if let Some(line) = line {
            self.input.send(&line);
        }
    }

    /// Paints the newest frame; for the probe, says what it must do.
    fn paint(&mut self) -> Vec<probe::Act> {
        let (Some(surface), Some(window)) = (self.surface.as_mut(), self.window.as_ref()) else {
            return Vec::new();
        };
        let fresh = match lock(&self.shared.latest).take() {
            Some(frame) => {
                self.frame = Some(frame);
                true
            }
            None => false,
        };
        let size = self.window_size;
        let (Some(w), Some(h)) = (NonZeroU32::new(size.w), NonZeroU32::new(size.h)) else {
            return Vec::new();
        };
        if surface.resize(w, h).is_err() {
            return Vec::new();
        }
        let Ok(mut buffer) = surface.buffer_mut() else {
            return Vec::new();
        };
        match (&self.frame, self.rect) {
            (Some(frame), Some(rect)) => paint::blit(
                &frame.pixels,
                frame.size,
                self.turn,
                rect,
                size,
                &mut buffer,
            ),
            _ => buffer.fill(0),
        }
        window.pre_present_notify();
        let _ = buffer.present();
        let presented = Instant::now();
        if !fresh {
            return Vec::new();
        }
        self.presented += 1;
        match (self.probe.as_mut(), &self.frame) {
            (Some(probe), Some(frame)) => probe.on_frame(
                &frame.pixels,
                frame.size,
                frame.received,
                frame.decoded,
                presented,
            ),
            _ => Vec::new(),
        }
    }

    fn act(&mut self, event_loop: &ActiveEventLoop, acts: Vec<probe::Act>) {
        for act in acts {
            match act {
                probe::Act::Touch(phase) => {
                    let (Some(probe_at), Some(video)) = (self.probe_at(), self.video_size()) else {
                        continue;
                    };
                    let at = [
                        (probe_at.0 * video.w as f64) as i64,
                        (probe_at.1 * video.h as f64) as i64,
                    ];
                    self.input.send(&json!({"touch": phase, "at": at}));
                }
                probe::Act::Done => {
                    self.print_report();
                    self.probe = None;
                    event_loop.exit();
                }
            }
        }
    }

    fn probe_at(&self) -> Option<(f64, f64)> {
        self.probe.as_ref().map(|p| p.at())
    }

    fn print_report(&self) {
        let Some(probe) = &self.probe else { return };
        let elapsed = self.probe_start.elapsed().as_secs_f64();
        let decoded = self.shared.decoded.load(Ordering::Relaxed);
        let decoder = match (&*lock(&self.shared.hardware), self.hwaccel.as_str()) {
            (Some(kind), _) => format!("hardware ({kind})"),
            (None, "auto" | "none") => "software".into(),
            (None, asked) => format!("hardware ({asked}, as asked)"),
        };
        eprint!("{}", probe::report(&probe.samples, probe.misses));
        eprint!("{}", lock(&self.shared.timing).report(&probe.samples));
        eprintln!(
            "Decoding: {decoder}. Frames: {decoded} decoded ({:.1}/s), {} presented ({:.1}/s) over {elapsed:.1} s.",
            decoded as f64 / elapsed,
            self.presented,
            self.presented as f64 / elapsed
        );
    }

    /// The title without the notice.
    fn base_title(&self) -> String {
        let picture = self.video.as_ref();
        title(
            &self.device,
            picture.map(|(video, orientation)| (self.turn.size(*video), orientation.as_str())),
        )
    }

    fn update_title(&mut self) {
        let mut title = self.base_title();
        if let Some((notice, until)) = &self.notice {
            if Instant::now() < *until {
                title = format!("{title} — {notice}");
            } else {
                self.notice = None;
            }
        }
        if title != self.title
            && let Some(window) = &self.window
        {
            window.set_title(&title);
            self.title = title;
        }
    }
}

impl ApplicationHandler<Wake> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title(self.base_title())
            .with_inner_size(LogicalSize::new(400.0, 865.0));
        // The app id (Wayland) and class (X11) that window rules match.
        #[cfg(all(unix, not(target_vendor = "apple"), not(target_os = "android")))]
        let attributes = {
            use winit::platform::{
                wayland::WindowAttributesExtWayland, x11::WindowAttributesExtX11,
            };
            let attributes = WindowAttributesExtWayland::with_name(
                attributes,
                "compote-mirror",
                "compote-mirror",
            );
            WindowAttributesExtX11::with_name(attributes, "compote-mirror", "compote-mirror")
        };
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Rc::new(window),
            Err(e) => {
                eprintln!("Error: can't open the window: {e}");
                event_loop.exit();
                return;
            }
        };
        let surface = softbuffer::Context::new(window.clone())
            .and_then(|context| softbuffer::Surface::new(&context, window.clone()));
        match surface {
            Ok(surface) => self.surface = Some(surface),
            Err(e) => {
                eprintln!("Error: can't draw in the window: {e}");
                event_loop.exit();
                return;
            }
        }
        let size = window.inner_size();
        self.window_size = Size {
            w: size.width,
            h: size.height,
        };
        // Input methods hand typed text only to windows that accept it.
        window.set_ime_allowed(true);
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if self.trace
            && let WindowEvent::KeyboardInput { .. }
            | WindowEvent::ModifiersChanged(_)
            | WindowEvent::Focused(_)
            | WindowEvent::Ime(_) = &event
        {
            eprintln!("trace event {event:?}");
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                self.window_size = Size {
                    w: size.width,
                    h: size.height,
                };
                self.relayout();
                self.resize_at = Some(Instant::now() + RESIZE_SETTLE);
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                let acts = self.paint();
                self.act(event_loop, acts);
            }
            WindowEvent::ModifiersChanged(mods) => self.mods = mods.state(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x, position.y);
                if let Some(at) = self.clamped() {
                    {
                        let line = self.pointer.moved(at);
                        self.send(line)
                    };
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    let at = self.on_picture();
                    {
                        let line = self.pointer.press(at);
                        self.send(line)
                    };
                }
                ElementState::Released => {
                    if let Some(at) = self.clamped() {
                        {
                            let line = self.pointer.release(at);
                            self.send(line)
                        };
                    }
                }
            },
            // With an input method (fcitx5, IBus), typed text comes only this way.
            WindowEvent::Ime(Ime::Commit(text)) => {
                let line = self.typed.commit(&text, Instant::now());
                self.send(line);
            }
            WindowEvent::Focused(false) => {
                let line = self.pointer.cancel();
                self.send(line)
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (Some(video), Some(picture), Some(rect)) =
                    (self.video_size(), self.picture_size(), self.rect)
                else {
                    return;
                };
                if self.pointer.is_down() {
                    return;
                }
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y as f64 * WHEEL_LINE,
                    MouseScrollDelta::PixelDelta(p) => p.y * picture.h as f64 / rect.h as f64,
                };
                let at = self.on_picture();
                let by = self.turn.vector((0.0, dy));
                for line in self.scroll.wheel(at, by, video, Instant::now()) {
                    self.input.send(&line);
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == ElementState::Pressed => {
                let line = keys::line(&event.logical_key, event.text.as_deref(), self.mods);
                if let Some(text) = line
                    .as_ref()
                    .and_then(|l| l.get("text"))
                    .and_then(|t| t.as_str())
                {
                    self.typed.key(text, Instant::now());
                }
                // A held key repeats keys and text, never a button.
                let button = line
                    .as_ref()
                    .is_some_and(|l| l.get("button").is_some() || l.get("keyframe").is_some());
                if !(event.repeat && button) {
                    self.send(line);
                }
            }
            _ => {}
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, wake: Wake) {
        match wake {
            // Presented at once: a redraw request would wait for the compositor's next frame.
            Wake::Frame => {
                let acts = self.paint();
                self.act(event_loop, acts);
            }
            Wake::Device(Event::Geometry {
                width,
                height,
                orientation,
                ..
            }) => {
                let video = Size {
                    w: width,
                    h: height,
                };
                self.on_geometry(video, orientation);
            }
            Wake::Device(Event::InputError { reason, .. }) => {
                let notice = if reason == "device locked" {
                    "device locked: unlock it to type".to_string()
                } else {
                    format!("input refused: {reason}")
                };
                self.notice = Some((notice, Instant::now() + NOTICE));
            }
            // Nothing more to show, though mirror-stream may still have the device to tell.
            // The probe's report waits for its last timings.
            Wake::Device(Event::Stopped { .. }) if self.probe.is_none() => event_loop.exit(),
            Wake::Device(Event::Stopped { .. } | Event::Message(_) | Event::Timing(_)) => {}
            Wake::Ended => {
                if self.probe.is_some() {
                    self.print_report();
                }
                event_loop.exit()
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        {
            let line = self.scroll.idle(now);
            self.send(line)
        };
        if self.resize_at.is_some_and(|at| now >= at) {
            self.resize_at = None;
            self.want_decoder();
        }
        self.update_title();
        if let Some(probe) = self.probe.as_mut() {
            let acts = probe.tick(now);
            self.act(event_loop, acts);
        }
        let next = [
            self.probe.as_ref().map(|p| p.deadline()),
            self.scroll.deadline(),
            self.resize_at,
            self.notice.as_ref().map(|(_, until)| *until),
        ]
        .into_iter()
        .flatten()
        .min();
        event_loop.set_control_flow(match next {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: Size = Size { w: 1184, h: 2560 };
    const TALL: Size = Size { w: 592, h: 1280 };
    const WIDE: Size = Size { w: 1280, h: 592 };

    /// A window on a video of this size and orientation, once it has been resized.
    fn app(video: Size, orientation: &str, window: Size) -> App {
        let mut app = App::new(Arc::default(), Input::default(), "Zoé's iPhone".into());
        app.window_size = window;
        app.on_geometry(video, orientation.into());
        app
    }

    fn at(app: &mut App, x: f64, y: f64) -> Option<(f64, f64)> {
        app.cursor = (x, y);
        app.on_picture()
    }

    #[test]
    fn a_click_lands_on_the_video_s_pixel_shown_there() {
        // The same window point, 50 right and 20 down of the picture's top left corner.
        for (video, orientation, window, expected) in [
            (VIDEO, "portrait", TALL, (100.0, 40.0)),
            (VIDEO, "landscape-right", WIDE, (1144.0, 100.0)),
            (VIDEO, "landscape-left", WIDE, (40.0, 2460.0)),
            (VIDEO, "portrait-upside-down", TALL, (1084.0, 2520.0)),
            // Turned by the device itself.
            (
                Size { w: 2560, h: 1184 },
                "landscape-right",
                WIDE,
                (100.0, 40.0),
            ),
        ] {
            let mut app = app(video, orientation, window);
            assert_eq!(at(&mut app, 50.0, 20.0), Some(expected), "{orientation}");
            assert_eq!(app.clamped(), Some(expected), "{orientation}");
        }
    }

    #[test]
    fn the_title_starts_with_the_device_s_name_in_both_orientations() {
        let new = App::new(Arc::default(), Input::default(), "Zoé's iPhone".into());
        assert_eq!(
            new.base_title(),
            "Zoé's iPhone — compote mirror — connecting…"
        );
        assert_eq!(
            app(VIDEO, "portrait", TALL).base_title(),
            "Zoé's iPhone — compote mirror — 1184×2560 portrait"
        );
        assert_eq!(
            app(VIDEO, "landscape-right", WIDE).base_title(),
            "Zoé's iPhone — compote mirror — 2560×1184 landscape-right"
        );
    }

    #[test]
    fn the_black_borders_of_a_turned_picture_are_not_the_picture() {
        let mut app = app(VIDEO, "landscape-right", Size { w: 1280, h: 692 });
        assert_eq!(at(&mut app, 50.0, 49.0), None);
        assert_eq!(at(&mut app, 50.0, 70.0), Some((1144.0, 100.0)));
    }

    #[test]
    fn a_turn_there_and_back_keeps_the_decoder() {
        let mut app = app(VIDEO, "portrait", TALL);
        let wanted = |app: &App| *lock(&app.shared.wanted);
        let decoder = Some((Some(VIDEO), TALL));
        assert_eq!(wanted(&app), decoder);
        for (orientation, window) in [
            ("landscape-right", WIDE),
            ("landscape-left", WIDE),
            ("portrait", TALL),
        ] {
            app.on_geometry(VIDEO, orientation.into());
            // Until the window has its new size, no decoder is asked for.
            assert_eq!(wanted(&app), decoder, "{orientation}");
            app.window_size = window;
            app.relayout();
            app.want_decoder();
            assert_eq!(wanted(&app), decoder, "{orientation}");
        }
    }

    #[test]
    fn a_turn_ends_the_drag_and_the_scroll() {
        let mut app = app(VIDEO, "portrait", TALL);
        app.pointer.press(Some((10.0, 10.0)));
        app.on_geometry(VIDEO, "portrait".into());
        assert!(app.pointer.is_down(), "nothing turned");
        app.scroll
            .wheel(Some((10.0, 10.0)), (0.0, 100.0), VIDEO, Instant::now());
        app.on_geometry(VIDEO, "landscape-right".into());
        assert!(!app.pointer.is_down());
        assert_eq!(app.scroll.deadline(), None);
    }
}
