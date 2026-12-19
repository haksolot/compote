//! compote-mirror: a window that shows a device's screen and drives it, through
//! `compote-device mirror-stream` (ADR-58e9, SPEC-2677). It never talks to a device.

mod annexb;
mod decoder;
mod detect;
mod device;
mod events;
mod geometry;
mod keys;
mod paint;
mod pointer;
mod probe;

use std::io::{BufRead, BufReader, Read};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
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
use geometry::{Rect, Size};
use pointer::{Pointer, Scroll};

/// How long a resize must settle before the decoder is restarted at the new size.
const RESIZE_SETTLE: Duration = Duration::from_millis(200);
/// How long an input error stays in the title.
const NOTICE: Duration = Duration::from_secs(4);
/// One wheel notch, in video pixels.
const WHEEL_LINE: f64 = 100.0;
/// Pictures fed to ffmpeg and not yet decoded beyond which the stream is late: the rest is
/// dropped up to the next keyframe, which is asked for.
const MAX_BACKLOG: usize = 3;
/// How long ffmpeg is given to decode what it was fed before the stream resumes.
const CATCH_UP: Duration = Duration::from_millis(200);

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
    /// Measure the latency: touch the picture at X,Y (fractions of its width and height,
    /// say 0.5,0.9) again and again, time each touch until the picture changes there, then
    /// print the figures and quit. Pick a spot where a touch only lights something up,
    /// such as a Calculator key.
    #[arg(long, value_name = "X,Y", value_parser = parse_point)]
    latency_probe: Option<(f64, f64)>,
    /// How many touches the latency probe times.
    #[arg(long, default_value_t = 50)]
    samples: usize,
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
    let mut child = Command::new(&program)
        .args(device::args(&cli.target))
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
        let proxy = proxy.clone();
        std::thread::spawn(move || read_events(stderr, proxy))
    };
    let feeder = {
        let (shared, input) = (shared.clone(), input.clone());
        let (ffmpeg, hwaccel) = (cli.ffmpeg.clone(), cli.hwaccel.clone());
        std::thread::spawn(move || feed_decoder(video, &ffmpeg, &hwaccel, &shared, &input, &proxy))
    };

    let mut app = App::new(shared, input.clone());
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
fn finish(child: &mut Child) {
    let deadline = Instant::now() + Duration::from_secs(5);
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
fn read_events(stderr: impl Read, proxy: EventLoopProxy<Wake>) -> Option<String> {
    let mut stopped = None;
    for line in BufReader::new(stderr).lines() {
        let Ok(line) = line else { break };
        match events::parse(&line) {
            Event::Message(text) => eprintln!("{text}"),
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
/// is dropped up to the next keyframe rather than queued: late frames are never shown.
fn feed_decoder(
    mut video: impl Read,
    ffmpeg: &str,
    hwaccel: &str,
    shared: &Arc<Shared>,
    input: &Input,
    proxy: &EventLoopProxy<Wake>,
) {
    let mut finder = VpsFinder::default();
    let mut counter = PictureCounter::default();
    let mut decoder: Option<Decoder> = None;
    let mut pending: Option<(Option<Size>, Size)> = None;
    // Dropping up to the next VPS: since when, and whether a keyframe was asked for since.
    let mut skipping: Option<(Instant, bool)> = None;
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let n = match video.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let now = Instant::now();
        let chunk = &buffer[..n];
        let vps = finder.find(chunk);
        let pictures = counter.count(chunk);
        let wanted = *lock(&shared.wanted);
        let current = decoder.as_ref().map(|d| (d.crop, d.out));
        if wanted.is_some() && wanted != current && wanted != pending {
            pending = wanted;
            input.send(&json!({"keyframe": true}));
        }
        if let (Some((crop, out)), Some(at)) = (pending, vps) {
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
                    let from = &chunk[at..];
                    started.write(&[0, 0, 0, 1], 0, now);
                    started.write(
                        from,
                        PictureCounter::default().count(&[&[0, 0, 1][..], from].concat()),
                        now,
                    );
                    decoder = Some(started);
                    skipping = None;
                }
                Err(e) => eprintln!("Error: {e:#}"),
            }
            pending = None;
            continue;
        }
        let Some(d) = decoder.as_mut() else { continue };
        match skipping {
            Some((since, asked)) => {
                // Fed nothing more, ffmpeg catches up in a frame or two; a picture it
                // dropped would leave the backlog above zero, hence the time limit.
                if d.backlog() > 0 && now < since + CATCH_UP {
                    continue;
                }
                if !asked {
                    input.send(&json!({"keyframe": true}));
                    skipping = Some((since, true));
                }
                let Some(at) = vps else { continue };
                d.clear_backlog();
                let from = &chunk[at..];
                d.write(&[0, 0, 0, 1], 0, now);
                if !d.write(
                    from,
                    PictureCounter::default().count(&[&[0, 0, 1][..], from].concat()),
                    now,
                ) {
                    eprintln!("warning: ffmpeg stopped; restarting it");
                    decoder = None;
                }
                skipping = None;
            }
            None => {
                // ffmpeg needs what follows a picture to put it out, so it is fed until
                // its first frame; what piled up meanwhile (a hardware decoder takes a
                // second to start) is dropped then.
                if d.started() && d.backlog() > MAX_BACKLOG && vps.is_none() {
                    skipping = Some((now, false));
                    continue;
                }
                if !d.write(chunk, pictures, now) {
                    eprintln!("warning: ffmpeg stopped; restarting it");
                    decoder = None;
                }
            }
        }
    }
}

struct App {
    shared: Arc<Shared>,
    input: Input,
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    /// The picture's size and orientation, from mirror-stream's events.
    video: Option<(Size, String)>,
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
    fn new(shared: Arc<Shared>, input: Input) -> Self {
        App {
            shared,
            input,
            window: None,
            surface: None,
            video: None,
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

    fn relayout(&mut self) {
        self.rect = self
            .video_size()
            .and_then(|video| geometry::fit(video, self.window_size));
    }

    /// Asks the video thread for a decoder that outputs the picture at its on-screen size.
    fn want_decoder(&self) {
        if let (Some(video), Some(rect)) = (self.video_size(), self.rect) {
            *lock(&self.shared.wanted) = Some((
                Some(video),
                Size {
                    w: rect.w,
                    h: rect.h,
                },
            ));
        }
    }

    fn on_picture(&self) -> Option<(f64, f64)> {
        geometry::to_video(self.rect?, self.video_size()?, self.cursor)
    }

    fn clamped(&self) -> Option<(f64, f64)> {
        Some(geometry::to_video_clamped(
            self.rect?,
            self.video_size()?,
            self.cursor,
        ))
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
            (Some(frame), Some(rect)) => {
                paint::blit(&frame.pixels, frame.size, rect, size, &mut buffer)
            }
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
        eprintln!(
            "Decoding: {decoder}. Frames: {decoded} decoded ({:.1}/s), {} presented ({:.1}/s) over {elapsed:.1} s.",
            decoded as f64 / elapsed,
            self.presented,
            self.presented as f64 / elapsed
        );
    }

    fn update_title(&mut self) {
        let mut title = match &self.video {
            Some((size, orientation)) => {
                format!("compote mirror — {}×{} {orientation}", size.w, size.h)
            }
            None => "compote mirror — connecting…".into(),
        };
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
            .with_title("compote mirror — connecting…")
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
                let (Some(video), Some(rect)) = (self.video_size(), self.rect) else {
                    return;
                };
                if self.pointer.is_down() {
                    return;
                }
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y as f64 * WHEEL_LINE,
                    MouseScrollDelta::PixelDelta(p) => p.y * video.h as f64 / rect.h as f64,
                };
                let at = self.on_picture();
                for line in self.scroll.wheel(at, dy, video.h as f64, Instant::now()) {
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
                self.video = Some((video, orientation));
                // Follow a rotation: turn the window when the picture turns.
                if let Some(window) = &self.window
                    && (video.w > video.h) != (self.window_size.w > self.window_size.h)
                {
                    let turned = PhysicalSize::new(self.window_size.h, self.window_size.w);
                    if let Some(size) = window.request_inner_size(turned) {
                        self.window_size = Size {
                            w: size.width,
                            h: size.height,
                        };
                    }
                }
                self.relayout();
                self.want_decoder();
            }
            Wake::Device(Event::InputError { reason, .. }) => {
                let notice = if reason == "device locked" {
                    "device locked: unlock it to type".to_string()
                } else {
                    format!("input refused: {reason}")
                };
                self.notice = Some((notice, Instant::now() + NOTICE));
            }
            Wake::Device(Event::Stopped { .. } | Event::Message(_)) => {}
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
