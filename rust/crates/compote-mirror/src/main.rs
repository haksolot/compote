//! compote-mirror: a window that shows a device's screen and drives it, through
//! `compote-device mirror-stream` (ADR-58e9, SPEC-2677). It never talks to a device.

mod annexb;
mod decoder;
mod device;
mod events;
mod geometry;
mod keys;
mod paint;
mod pointer;

use std::io::{BufRead, BufReader, Read};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
use std::rc::Rc;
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

use annexb::VpsFinder;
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
        let (shared, input, ffmpeg) = (shared.clone(), input.clone(), cli.ffmpeg.clone());
        std::thread::spawn(move || feed_decoder(video, &ffmpeg, &shared, &input, &proxy))
    };

    let mut app = App::new(shared, input.clone());
    app.trace = cli.trace;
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
fn feed_decoder(
    mut video: impl Read,
    ffmpeg: &str,
    shared: &Arc<Shared>,
    input: &Input,
    proxy: &EventLoopProxy<Wake>,
) {
    let mut finder = VpsFinder::default();
    let mut decoder: Option<Decoder> = None;
    let mut pending: Option<(Option<Size>, Size)> = None;
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let n = match video.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let chunk = &buffer[..n];
        let wanted = *lock(&shared.wanted);
        let current = decoder.as_ref().map(|d| (d.crop, d.out));
        if wanted.is_some() && wanted != current && wanted != pending {
            pending = wanted;
            input.send(&json!({"keyframe": true}));
        }
        let vps = finder.find(chunk);
        if let (Some((crop, out)), Some(at)) = (pending, vps) {
            decoder = None;
            let (shared, proxy) = (shared.clone(), proxy.clone());
            let on_frame = move |frame| {
                if lock(&shared.latest).replace(frame).is_none() {
                    let _ = proxy.send_event(Wake::Frame);
                }
            };
            match Decoder::spawn(ffmpeg, crop, out, on_frame) {
                Ok(mut started) => {
                    started.write(&[0, 0, 0, 1]);
                    started.write(&chunk[at..]);
                    decoder = Some(started);
                }
                Err(e) => eprintln!("Error: {e:#}"),
            }
            pending = None;
            continue;
        }
        if let Some(d) = decoder.as_mut()
            && !d.write(chunk)
        {
            eprintln!("warning: ffmpeg stopped; restarting it");
            decoder = None;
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

    fn paint(&mut self) {
        let (Some(surface), Some(window)) = (self.surface.as_mut(), self.window.as_ref()) else {
            return;
        };
        if let Some(frame) = lock(&self.shared.latest).take() {
            self.frame = Some(frame);
        }
        let size = self.window_size;
        let (Some(w), Some(h)) = (NonZeroU32::new(size.w), NonZeroU32::new(size.h)) else {
            return;
        };
        if surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buffer) = surface.buffer_mut() else {
            return;
        };
        match (&self.frame, self.rect) {
            (Some(frame), Some(rect)) => {
                paint::blit(&frame.pixels, frame.size, rect, size, &mut buffer)
            }
            _ => buffer.fill(0),
        }
        window.pre_present_notify();
        let _ = buffer.present();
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
            WindowEvent::RedrawRequested => self.paint(),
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
            Wake::Frame => {
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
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
            Wake::Ended => event_loop.exit(),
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
        let next = [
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
