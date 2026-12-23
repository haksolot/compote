//! A `mirror-stream` session: the displayservice stream to stdout, stdin lines to HID.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use idevice::{
    ReadWrite, RsdService,
    core_device::{
        ButtonState, CallInfoBlob, DisplayServiceClient, HevcDepacketizer, IndigoHidClient,
        RtpPacket, UniversalHidServiceClient, build_frame_ack, build_keyframe_request,
        build_liveness, build_rctl, build_screen_audio_offer, build_start_audio_parameters,
        build_start_video_parameters, is_rtcp, negotiation::build_screen_video_offer_with,
    },
    lockdown::LockdownClient,
    notification_proxy::NotificationProxyClient,
    rsd::RsdHandshake,
    tcp::handle::AdapterHandle,
    xpc::{Dictionary, XPCObject},
};
use tokio::io::AsyncBufReadExt;

use super::{
    events::{self, Announcer, Orientation},
    feedback::{Every, Liveness},
    geometry::Geometry,
    input,
    keyboard::Layout,
    leftover,
    lock::{self, LockGate},
    order::{Order, Packet},
    orientation::{self, SpringBoard},
    outlet::{Offer, Outlet},
    perform::{self, Hid, Job},
    plan::{self, Action},
    sps,
    tuning::{self, Tuning},
    video_out::{self, Chunk},
};

use crate::timing;

/// How long the device may send nothing before the session is considered over.
const SILENCE: Duration = Duration::from_secs(10);
/// How often the receiver control report is due, as Device Hub sends it (TASK-1d2a).
const TICK: Duration = Duration::from_millis(50);
/// Chunks of video (about one RTP packet each) waiting for stdout: a few seconds' worth.
const OUTPUT_QUEUE: usize = 1024;
/// When to ask for a second keyframe after the first: a player started with
/// `-fflags nobuffer` discards what it reads while probing, the first keyframe with it,
/// and the device sends no other until one is asked for.
const SECOND_KEYFRAME: Duration = Duration::from_secs(1);

/// How long to wait before asking for another keyframe after a loss: the device ignores
/// requests that come sooner (TASK-471e).
const ASK_AGAIN: Duration = Duration::from_millis(400);
/// How long the gesture under way may take to end once the session has.
const LAST_GESTURE: Duration = Duration::from_secs(2);
/// Why the session ended when its stdin did.
const END_OF_INPUT: &str = "end of input";

/// How long the device may take to confirm the end of the stream.
const STOP: Duration = Duration::from_secs(3);

pub struct Options {
    /// The hardware-keyboard layout; guessed from the device's locale when `None`.
    pub layout: Option<Layout>,
    /// Send keyboard input without knowing that the device is unlocked.
    pub allow_keyboard: bool,
    pub tuning: Tuning,
    /// Where a session that ends without the device's knowledge is remembered, by UDID.
    pub config: PathBuf,
    pub udid: String,
}

fn event(json: serde_json::Value) {
    eprintln!("@compote {json}");
}

/// An access unit delimiter (NAL type 35). Written after a picture's last packet, it
/// lets a decoder close the picture at once instead of waiting for the next one's first
/// unit: a whole frame sooner (17 ms measured at 60 fps, TASK-4ad9).
const AUD: [u8; 7] = [0, 0, 0, 1, 0x46, 0x01, 0x50];

/// The depacketizer's output for one RTP packet, closed with an AUD when the packet
/// ends a picture (`marker`).
pub fn close_picture(mut out: Vec<u8>, marker: bool) -> Vec<u8> {
    if marker {
        out.extend_from_slice(&AUD);
    }
    out
}

/// RTP packets to Annex B.
#[derive(Default)]
pub struct Pictures {
    order: Order,
    depacketizer: HevcDepacketizer,
    /// The depacketizer is given numbers without a gap: `order` deals with those.
    seq: u16,
}

impl Pictures {
    /// The stream one packet lets out, and whether packets before it were given up.
    pub fn push(&mut self, packet: Packet) -> (Vec<u8>, bool) {
        /// An aggregation packet of no unit: it only ends the unit left unfinished.
        const NOTHING: [u8; 2] = [48 << 1, 1];
        let through = self.order.push(packet);
        let mut out = Vec::new();
        if through.lost
            && let Some(first) = through.packets.first()
        {
            self.feed(first.timestamp, &NOTHING);
        }
        for packet in &through.packets {
            self.feed(packet.timestamp, &packet.payload);
            out.extend(close_picture(
                self.depacketizer.take_output(),
                packet.marker,
            ));
        }
        (out, through.lost)
    }

    fn feed(&mut self, timestamp: u32, payload: &[u8]) {
        self.depacketizer.push(self.seq, timestamp, payload);
        self.seq = self.seq.wrapping_add(1);
    }
}

/// The size the device negotiated for the video, from `startmediastream`'s answer.
pub fn negotiated_size(answer: &plist::Value) -> Option<(u32, u32)> {
    let config = stream_config(answer)?;
    let dimension = |key: &str| {
        config
            .get(key)?
            .as_unsigned_integer()
            .and_then(|v| u32::try_from(v).ok())
            .filter(|&v| v > 0)
    };
    Some((dimension("CustomWidth")?, dimension("CustomHeight")?))
}

/// The SSRC the device expects our RTCP feedback from (`RemoteSSRC` in the answer).
pub fn feedback_ssrc(answer: &plist::Value) -> Option<u32> {
    let ssrc = stream_config(answer)?
        .get("RemoteSSRC")?
        .as_unsigned_integer()?;
    u32::try_from(ssrc).ok()
}

/// `params` with another access network type.
fn on_network(network: i64, mut params: Dictionary) -> Dictionary {
    if let Some(XPCObject::Dictionary(options)) = params.get_mut("options") {
        let int = Dictionary::from_iter([("int".to_owned(), XPCObject::Int64(network))]);
        options.insert(
            "AVCMediaStreamNegotiatorAccessNetworkType".into(),
            XPCObject::Dictionary(int),
        );
    }
    params
}

fn stream_config(answer: &plist::Value) -> Option<&plist::Dictionary> {
    answer
        .as_dictionary()?
        .get("connection")?
        .as_dictionary()?
        .get("streamConfig")?
        .as_dictionary()
}

pub async fn run(
    handle: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
    options: Options,
) -> Result<()> {
    let layout = match options.layout {
        Some(layout) => {
            eprintln!("Keyboard layout: {}", layout.name());
            layout
        }
        None => {
            let locale = device_locale(handle, handshake).await;
            let layout = Layout::for_locale(locale.as_deref().unwrap_or(""));
            eprintln!(
                "Keyboard layout: {} (from the device locale {}; --keyboard-layout to change it)",
                layout.name(),
                locale.as_deref().unwrap_or("unknown"),
            );
            layout
        }
    };

    // Lock notifications, so that keyboard input only goes to an unlocked device.
    let (lock_tx, mut lock_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let watching_lock = match NotificationProxyClient::connect_rsd(handle, handshake).await {
        Ok(mut np) => {
            match np
                .observe_notifications(&[lock::LOCKCOMPLETE, lock::LOCKSTATE])
                .await
            {
                Ok(()) => {
                    tokio::spawn(async move {
                        while let Ok(name) = np.receive_notification().await {
                            if lock_tx.send(name).is_err() {
                                break;
                            }
                        }
                    });
                    true
                }
                Err(e) => {
                    eprintln!("warning: can't follow the lock state: {e}");
                    false
                }
            }
        }
        Err(e) => {
            eprintln!("warning: can't follow the lock state: {e}");
            false
        }
    };
    if !options.allow_keyboard {
        if watching_lock {
            eprintln!("Keyboard input is refused until the device is seen unlocking.");
        } else {
            eprintln!(
                "Keyboard input is refused: the lock state is unknown (--allow-keyboard to type anyway)."
            );
        }
    }

    let tuning = options.tuning;
    let mut display = DisplayServiceClient::connect_rsd(handle, handshake)
        .await
        .context("connecting to the display service; is the developer disk image mounted?")?;
    let audio_udp = handle.bind_udp(0).await?;
    let video_udp = handle.bind_udp(0).await?;
    // Written before the device starts anything: a process killed later can't write it.
    let mark = leftover::Mark::set(&options.config, &options.udid).unwrap_or_else(|e| {
        eprintln!("warning: can't remember that the mirror is open: {e:#}");
        None
    });
    let ends = Ends {
        receiver_ip: handle.host_ip().to_string(),
        audio_port: audio_udp.local_port(),
        video_port: video_udp.local_port(),
        sender_ip: handle.peer_ip().to_string(),
    };
    let ended = match start(&mut display, &ends, &tuning).await {
        Ok(started) => {
            let audio = tokio::spawn(keep_audio(audio_udp, started.audio_ssrc));
            let reason = stream(
                handle,
                handshake,
                &video_udp,
                started.negotiated,
                started.video_ssrc,
                layout,
                options.allow_keyboard,
                watching_lock,
                &mut lock_rx,
                &tuning,
            )
            .await;
            audio.abort();
            Ok(reason)
        }
        Err(e) => Err(e),
    };
    // Also when the video didn't start: the audio may have.
    let stopped = match tokio::time::timeout(STOP, display.stop_media_stream()).await {
        Ok(Ok(_)) => true,
        Ok(Err(e)) => {
            eprintln!("warning: stopping the stream: {e}");
            false
        }
        Err(_) => {
            eprintln!("warning: stopping the stream: no answer from the device");
            false
        }
    };
    if let Some(mark) = mark {
        if stopped {
            mark.clear();
        } else {
            mark.leave();
        }
    }
    let reason = ended?;
    // First: a viewer has nothing more to show.
    event(events::stopped(&reason));
    if !stopped {
        leftover::end_over_wifi(&options.config, &options.udid).await;
    }
    Ok(())
}

/// The addresses of the two streams.
struct Ends {
    receiver_ip: String,
    audio_port: u16,
    video_port: u16,
    sender_ip: String,
}

/// What the device answered to the start of the two streams.
struct Started {
    negotiated: (u32, u32),
    /// RTCP feedback is only honoured from the SSRC the device assigned us.
    video_ssrc: u32,
    audio_ssrc: u32,
}

fn call_info() -> CallInfoBlob {
    CallInfoBlob {
        call_id: 0,
        client_version: 1,
        device_type: "Mac17,7".into(),
        framework_version: "2205.3.1".into(),
        os_version: "25F71".into(),
        device_name: None,
        audio_device_uid: None,
    }
}

fn call_id() -> String {
    uuid::Uuid::new_v4().to_string().to_uppercase()
}

/// `params` with the time the device waits for a silent receiver, where idevice asks for an
/// hour.
fn giving_up_after(secs: u64, mut params: Dictionary) -> Dictionary {
    params.insert("timeout".into(), XPCObject::UInt64(secs));
    params
}

/// What starts the session: the video is refused without it.
fn audio_request(ends: &Ends, tuning: &Tuning, session: uuid::Uuid) -> Result<Dictionary> {
    Ok(giving_up_after(
        tuning.audio_timeout(),
        build_start_audio_parameters(
            &ends.receiver_ip,
            ends.audio_port,
            &ends.sender_ip,
            50000,
            build_screen_audio_offer(&call_id(), &call_info())?,
            tuning.client,
            session,
        ),
    ))
}

fn video_request(
    ends: &Ends,
    tuning: &Tuning,
    session: uuid::Uuid,
    our_ssrc: u32,
) -> Result<Dictionary> {
    let offer = build_screen_video_offer_with(
        &call_id(),
        &call_info(),
        our_ssrc,
        &tuning.features,
        tuning.bitrate,
    )?;
    let params = build_start_video_parameters(
        &ends.receiver_ip,
        ends.video_port,
        &ends.sender_ip,
        50001,
        offer,
        tuning.client,
        1,
        session,
    );
    Ok(giving_up_after(
        tuning.timeout,
        on_network(tuning.network, params),
    ))
}

async fn start(
    display: &mut DisplayServiceClient<Box<dyn ReadWrite>>,
    ends: &Ends,
    tuning: &Tuning,
) -> Result<Started> {
    let session = uuid::Uuid::new_v4();
    let random = || uuid::Uuid::new_v4().as_u128() as u32;
    let audio = display
        .start_media_stream(audio_request(ends, tuning, session)?)
        .await
        .context("starting the screen-sharing session")?;
    let our_ssrc = random();
    let video = display
        .start_media_stream(video_request(ends, tuning, session, our_ssrc)?)
        .await
        .context("starting the video stream")?;
    if timing::stamp().is_some() {
        eprintln!("Asked: {tuning:?}");
        for (what, answer) in [("Negotiated", &video), ("Negotiated for audio", &audio)] {
            match stream_config(answer) {
                Some(config) => eprintln!("{what}: {}", tuning::describe(config)),
                None => eprintln!("{what}: no stream configuration in the answer"),
            }
        }
    }
    Ok(Started {
        negotiated: negotiated_size(&video).unwrap_or((0, 0)),
        video_ssrc: feedback_ssrc(&video).unwrap_or(our_ssrc),
        audio_ssrc: feedback_ssrc(&audio).unwrap_or_else(random),
    })
}

/// Keeps the audio stream, which nobody listens to, alive: the device ends it too when its
/// receiver is silent. Reads what comes, which would pile up otherwise.
async fn keep_audio(audio: idevice::tcp::handle::UdpSocketHandle, our_ssrc: u32) {
    let mut liveness = Liveness::new(TICK, Instant::now());
    let mut tick = tokio::time::interval(Liveness::PERIOD);
    let mut heard = false;
    loop {
        tokio::select! {
            datagram = audio.recv() => {
                let Ok(datagram) = datagram else { return };
                liveness.heard(datagram.source_port);
                if !heard && timing::stamp().is_some() {
                    eprintln!("The audio stream is heard: reports go to its port.");
                }
                heard = true;
            }
            _ = tick.tick() => {
                if let Some(port) = liveness.due(Instant::now()) {
                    let _ = audio.send_to(port, build_liveness(our_ssrc, "compote", &[])).await;
                }
            }
        }
    }
}

/// Runs the session until it ends, and returns why.
#[allow(clippy::too_many_arguments)]
async fn stream(
    handle: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
    video: &idevice::tcp::handle::UdpSocketHandle,
    negotiated: (u32, u32),
    our_ssrc: u32,
    layout: Layout,
    allow_keyboard: bool,
    watching_lock: bool,
    lock_rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
    tuning: &Tuning,
) -> String {
    // Started first, to have answered by the first keyframe.
    let (answers, mut asked) = tokio::sync::watch::channel(None);
    tokio::spawn(orientation::follow(
        SpringBoard::new(handle.clone(), handshake.clone()),
        answers,
    ));
    // dtuhidd needs a moment to accept the HID surfaces once the stream is up (TASK-ba08).
    tokio::time::sleep(Duration::from_millis(300)).await;
    let touch = match UniversalHidServiceClient::connect_rsd(handle, handshake).await {
        Ok(c) => c,
        Err(e) => return format!("error: connecting to the touch service: {e}"),
    };
    let indigo = match IndigoHidClient::connect_rsd(handle, handshake).await {
        Ok(c) => c,
        Err(e) => return format!("error: connecting to the button and keyboard service: {e}"),
    };

    // Input is carried out by its own task: a gesture that lasts must not stop the video.
    let (jobs, queued) = tokio::sync::mpsc::unbounded_channel::<Job>();
    let stop = Arc::new(AtomicBool::new(false));
    let performer = tokio::spawn({
        let stop = stop.clone();
        async move {
            let mut hid = DeviceHid { touch, indigo };
            perform::perform(&mut hid, queued, &stop, |job, result| {
                if let Err(e) = result {
                    let reason = format!("the device refused it: {e}");
                    event(events::input_error(&job.line, &reason));
                } else if let (Some(read), Some(sent)) = (job.read, timing::stamp()) {
                    let line = job.line.clone();
                    // Later, once the USB pipe has taken it.
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        event(timing::input(&line, read, sent));
                    });
                }
            })
            .await;
        }
    });
    let reason = pump(
        video,
        negotiated,
        our_ssrc,
        layout,
        allow_keyboard,
        watching_lock,
        lock_rx,
        &mut asked,
        &jobs,
        tuning,
    )
    .await;
    // At the end of input, what was asked is done first. Otherwise only the gesture under
    // way is, so that no finger stays down.
    drop(jobs);
    if reason == END_OF_INPUT {
        let _ = performer.await;
    } else {
        stop.store(true, Ordering::Relaxed);
        // A device that is gone may never take it.
        let _ = tokio::time::timeout(LAST_GESTURE, performer).await;
    }
    reason
}

/// The device's touch, button and keyboard services.
struct DeviceHid {
    touch: UniversalHidServiceClient<Box<dyn ReadWrite>>,
    indigo: IndigoHidClient<Box<dyn ReadWrite>>,
}

impl Hid for DeviceHid {
    async fn act(&mut self, action: Action) -> Result<(), String> {
        match action {
            Action::Touch { state, x, y } => self.touch.send_touchscreen(state, x, y, None).await,
            Action::Button { usage, down } => {
                let usage = u64::from(usage);
                self.indigo.send_button(0x0C, usage, state(down)).await
            }
            Action::Key { usage, down } => {
                self.indigo
                    .send_keyboard(u64::from(usage), state(down))
                    .await
            }
            // The session sends the one, `perform` waits for the other.
            Action::RequestKeyframe | Action::Sleep { .. } => Ok(()),
        }
        .map_err(|e| e.to_string())
    }
}

/// Moves the video to stdout and the input lines to `jobs` until the session ends, and
/// returns why.
#[allow(clippy::too_many_arguments)]
async fn pump(
    video: &idevice::tcp::handle::UdpSocketHandle,
    negotiated: (u32, u32),
    our_ssrc: u32,
    layout: Layout,
    allow_keyboard: bool,
    watching_lock: bool,
    lock_rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
    asked: &mut tokio::sync::watch::Receiver<Option<Orientation>>,
    jobs: &tokio::sync::mpsc::UnboundedSender<Job>,
    tuning: &Tuning,
) -> String {
    let start = Instant::now();
    let mut gate = LockGate::default();
    // stdout is written by its own thread, so a viewer that stops reading can't stall input.
    let (video_tx, video_rx) = tokio::sync::mpsc::channel::<Chunk<timing::Picture>>(OUTPUT_QUEUE);
    let stdout = match video_out::stdout() {
        Ok(stdout) => stdout,
        Err(e) => return format!("error: opening the output: {e}"),
    };
    std::thread::spawn(move || {
        video_out::write(video_rx, stdout, |picture: timing::Picture| {
            if let Some(written) = timing::stamp() {
                event(picture.event(written));
            }
        })
    });
    let mut outlet = Outlet::default();
    let mut second_keyframe_at: Option<Instant> = None;
    let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
    let mut pictures = Pictures::default();
    let mut timed = timing::Pictures::default();
    let mut lost_asked: Option<Instant> = None;
    let mut announcer = Announcer::default();
    let mut coded: Option<(u32, u32)> = None;
    let mut device_port: Option<u16> = None;
    let mut media_ssrc = 0u32;
    let mut base_seq: Option<u16> = None;
    let mut highest_seq = 0u16;
    let mut frames = 0u16;
    let mut last_ts: Option<u32> = None;
    let mut fir_seq = 0u8;
    let mut control = tuning.control.map(|period| Every::new(period, TICK, start));
    let mut liveness = Liveness::new(TICK, start);
    let mut last_packet = Instant::now();
    let mut tick = tokio::time::interval(TICK);
    let interrupted = tokio::signal::ctrl_c();
    tokio::pin!(interrupted);

    loop {
        tokio::select! {
            _ = &mut interrupted => return "interrupted".into(),
            datagram = video.recv() => {
                let Ok(datagram) = datagram else {
                    return "the tunnel closed".into();
                };
                last_packet = Instant::now();
                liveness.heard(datagram.source_port);
                let arrived = timing::stamp();
                if is_rtcp(&datagram.data) {
                    if let Some(report) = arrived.and_then(|at| timing::report(&datagram.data, at)) {
                        event(report);
                    }
                    continue;
                }
                let Some(packet) = RtpPacket::parse(&datagram.data) else { continue };
                device_port.get_or_insert(datagram.source_port);
                media_ssrc = packet.ssrc;
                let base = *base_seq.get_or_insert(packet.sequence_number);
                highest_seq = packet.sequence_number.wrapping_sub(base);
                if last_ts != Some(packet.timestamp) {
                    last_ts = Some(packet.timestamp);
                    frames = frames.wrapping_add(1);
                }
                if let Some(at) = arrived {
                    timed.packet(packet.timestamp, datagram.data.len(), at);
                }
                let (out, lost) = pictures.push(Packet {
                    seq: packet.sequence_number,
                    timestamp: packet.timestamp,
                    marker: packet.marker,
                    payload: packet.payload.to_vec(),
                });
                if lost
                    && lost_asked.is_none_or(|at| at.elapsed() >= ASK_AGAIN)
                    && let Some(port) = device_port
                {
                    // What follows refers to a picture that is not whole.
                    lost_asked = Some(Instant::now());
                    eprintln!("The device's video lost a packet: asking for a keyframe.");
                    fir_seq = fir_seq.wrapping_add(1);
                    let request = build_keyframe_request(our_ssrc, "compote", media_ssrc, &[], fir_seq);
                    let _ = video.send_to(port, request).await;
                }
                if !out.is_empty() {
                    let scan = sps::scan(&out);
                    if let Some(size) = scan.sps_size {
                        coded = Some(size);
                    }
                    if video_tx.is_closed() {
                        return "output closed".into();
                    }
                    match outlet.offer(scan.vps, video_tx.capacity() > 0) {
                        Offer::Send => {
                            let note = arrived.and_then(|_| timed.picture(&out));
                            if video_tx.try_send(Chunk { bytes: out, note }).is_err() {
                                return "output closed".into();
                            }
                            if scan.keyframe && let Some(size) = coded {
                                let geometry = Geometry::displayed(size, negotiated);
                                let orientation = known_or_guessed(*asked.borrow(), size);
                                if let Some(e) = announcer.on_keyframe(geometry, orientation) {
                                    if e["event"] == "mirror-started" {
                                        second_keyframe_at = Some(Instant::now() + SECOND_KEYFRAME);
                                    }
                                    event(e);
                                }
                            }
                        }
                        Offer::Drop { request_keyframe } => {
                            if request_keyframe && let Some(port) = device_port {
                                eprintln!("The output is falling behind: dropping video until the next keyframe.");
                                fir_seq = fir_seq.wrapping_add(1);
                                let request = build_keyframe_request(our_ssrc, "compote", media_ssrc, &[], fir_seq);
                                let _ = video.send_to(port, request).await;
                            }
                        }
                    }
                }
                if packet.marker && tuning.ack && let Some(port) = device_port {
                    let _ = video.send_to(port, build_frame_ack(our_ssrc, packet.timestamp)).await;
                }
            }
            _ = tick.tick() => {
                if last_packet.elapsed() > SILENCE {
                    return "the device stopped sending video".into();
                }
                // Receiver feedback, as Device Hub sends it (TASK-1d2a).
                if let Some(port) = device_port {
                    if second_keyframe_at.is_some_and(|at| Instant::now() >= at) {
                        second_keyframe_at = None;
                        fir_seq = fir_seq.wrapping_add(1);
                        let request = build_keyframe_request(our_ssrc, "compote", media_ssrc, &[], fir_seq);
                        let _ = video.send_to(port, request).await;
                    }
                    if control.as_mut().is_some_and(|c| c.due(Instant::now())) {
                        let clock = start.elapsed().as_millis() as u16;
                        let _ = video.send_to(port, build_rctl(our_ssrc, clock, frames, highest_seq)).await;
                    }
                }
                if let Some(port) = liveness.due(Instant::now()) {
                    let _ = video.send_to(port, build_liveness(our_ssrc, "compote", &[])).await;
                }
            }
            Ok(()) = asked.changed() => {
                let answer = *asked.borrow_and_update();
                if let Some(e) = answer.and_then(|now| announcer.on_orientation(now)) {
                    event(e);
                }
            }
            Some(name) = lock_rx.recv() => {
                gate.on_notification(&name, start.elapsed().as_secs_f64());
            }
            line = lines.next_line() => {
                let read = timing::stamp();
                let line = match line {
                    Ok(Some(line)) => line,
                    Ok(None) | Err(_) => return END_OF_INPUT.into(),
                };
                if line.trim().is_empty() {
                    continue;
                }
                let (geometry, orientation) = announcer.current().unwrap_or_else(|| {
                    let size = coded.unwrap_or(negotiated);
                    (Geometry::displayed(size, negotiated), known_or_guessed(*asked.borrow(), size))
                });
                let planned = input::parse(&line).and_then(|input| {
                    if plan::uses_keyboard(&input) && !allow_keyboard {
                        if !watching_lock {
                            return Err("device lock state unknown (--allow-keyboard to type anyway)".into());
                        }
                        gate.keyboard(start.elapsed().as_secs_f64()).map_err(String::from)?;
                    }
                    if geometry.width == 0 || geometry.height == 0 {
                        return Err("no picture yet".into());
                    }
                    plan::plan(&input, geometry, orientation, layout)
                });
                let actions = match planned {
                    Ok(actions) => actions,
                    Err(reason) => {
                        event(events::input_error(&line, &reason));
                        continue;
                    }
                };
                if actions.contains(&Action::RequestKeyframe) {
                    if let Some(port) = device_port {
                        fir_seq = fir_seq.wrapping_add(1);
                        let request = build_keyframe_request(our_ssrc, "compote", media_ssrc, &[], fir_seq);
                        let _ = video.send_to(port, request).await;
                    }
                    continue;
                }
                let _ = jobs.send(Job { line, actions, read });
            }
        }
    }
}

fn state(down: bool) -> ButtonState {
    if down {
        ButtonState::Down
    } else {
        ButtonState::Up
    }
}

/// SpringBoard's last answer or, before any, a guess from the picture's shape.
fn known_or_guessed(answer: Option<Orientation>, coded: (u32, u32)) -> Orientation {
    answer.unwrap_or(if coded.0 > coded.1 {
        Orientation::LandscapeLeft
    } else {
        Orientation::Portrait
    })
}

async fn device_locale(handle: &mut AdapterHandle, handshake: &mut RsdHandshake) -> Option<String> {
    let mut lockdown = LockdownClient::connect_rsd(handle, handshake).await.ok()?;
    let value = lockdown
        .get_value(Some("Locale"), Some("com.apple.international"))
        .await
        .ok()?;
    value.as_string().map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_packet_of_a_picture_is_closed_with_an_aud() {
        let slice = vec![0, 0, 0, 1, 0x02, 0x01, 0xd0];
        assert_eq!(
            close_picture(slice.clone(), true),
            [0, 0, 0, 1, 0x02, 0x01, 0xd0, 0, 0, 0, 1, 0x46, 0x01, 0x50]
        );
        assert_eq!(close_picture(slice.clone(), false), slice);
    }

    #[test]
    fn a_marker_with_no_output_still_closes_the_picture() {
        assert_eq!(
            close_picture(Vec::new(), true),
            [0, 0, 0, 1, 0x46, 0x01, 0x50]
        );
        assert_eq!(close_picture(Vec::new(), false), Vec::<u8>::new());
    }

    /// Pushes (number, timestamp, marker, payload) and returns what came out of each.
    fn pictures(packets: &[(u16, u32, bool, &[u8])]) -> Vec<(Vec<u8>, bool)> {
        let mut pictures = Pictures::default();
        let push = |&(seq, timestamp, marker, payload): &(u16, u32, bool, &[u8])| {
            pictures.push(Packet {
                seq,
                timestamp,
                marker,
                payload: payload.to_vec(),
            })
        };
        packets.iter().map(push).collect()
    }

    /// Fragments of a slice (type 1): the first, a middle one, the last.
    const FIRST: &[u8] = &[0x62, 0x01, 0x81, 0xd0, 0xaa];
    const MIDDLE: &[u8] = &[0x62, 0x01, 0x01, 0xbb];
    const LAST: &[u8] = &[0x62, 0x01, 0x41, 0xcc];

    #[test]
    fn a_picture_comes_out_with_its_last_packet() {
        let out = pictures(&[
            (9, 1, false, FIRST),
            (10, 1, false, MIDDLE),
            (11, 1, true, LAST),
        ]);
        assert!(out[0].0.is_empty() && out[1].0.is_empty());
        let slice = [0, 0, 0, 1, 0x02, 0x01, 0xd0, 0xaa, 0xbb, 0xcc];
        assert_eq!(out[2], ([&slice[..], &AUD].concat(), false));
    }

    #[test]
    fn a_lost_packet_costs_its_picture_and_two_at_most_of_waiting() {
        let whole: &[u8] = &[0x02, 0x01, 0xd0, 0xee];
        let out = pictures(&[
            (9, 1, false, FIRST),
            // 10 is lost.
            (11, 1, true, LAST),
            (12, 2, true, whole),
            (13, 3, true, whole),
        ]);
        assert!(out[1].0.is_empty());
        let (video, lost) = &out[2];
        assert!(lost);
        // Nothing of the broken slice, and the next picture whole.
        let next = [&[0, 0, 0, 1][..], whole, &AUD].concat();
        assert!(video.ends_with(&next), "{video:x?}");
        assert!(
            !video.contains(&0xaa) && !video.contains(&0xcc),
            "{video:x?}"
        );
        assert!(!out[3].1 && out[3].0.ends_with(&next));
    }

    fn answer(width: i64, height: i64) -> plist::Value {
        let mut config = plist::Dictionary::new();
        config.insert("CustomWidth".into(), plist::Value::Integer(width.into()));
        config.insert("CustomHeight".into(), plist::Value::Integer(height.into()));
        config.insert("Framerate".into(), plist::Value::Integer(60.into()));
        let mut connection = plist::Dictionary::new();
        connection.insert("streamConfig".into(), plist::Value::Dictionary(config));
        let mut root = plist::Dictionary::new();
        root.insert("connection".into(), plist::Value::Dictionary(connection));
        plist::Value::Dictionary(root)
    }

    #[test]
    fn reads_the_negotiated_size() {
        // The shape of the answer the iPhone gave in TASK-1d2a.
        assert_eq!(negotiated_size(&answer(1184, 2560)), Some((1184, 2560)));
    }

    #[test]
    fn reads_the_ssrc_the_device_expects_feedback_from() {
        let mut answer = answer(1184, 2560);
        // The value the iPhone answered in TASK-1d2a.
        answer
            .as_dictionary_mut()
            .and_then(|d| d.get_mut("connection"))
            .and_then(|c| c.as_dictionary_mut())
            .and_then(|c| c.get_mut("streamConfig"))
            .and_then(|c| c.as_dictionary_mut())
            .unwrap()
            .insert(
                "RemoteSSRC".into(),
                plist::Value::Integer(4266005123u64.into()),
            );
        assert_eq!(feedback_ssrc(&answer), Some(4266005123));
        assert_eq!(feedback_ssrc(&plist::Value::Boolean(true)), None);
    }

    /// TASK-b590: idevice asks for 3600 s, and the iPhone kept the mirror for as long.
    #[test]
    fn both_streams_ask_the_device_to_give_up_on_a_silent_receiver() {
        let ends = Ends {
            receiver_ip: "fd00::2".into(),
            audio_port: 1,
            video_port: 2,
            sender_ip: "fd00::1".into(),
        };
        let session = uuid::Uuid::nil();
        let timeouts = |tuning: &Tuning| {
            [
                audio_request(&ends, tuning, session).unwrap(),
                video_request(&ends, tuning, session, 7).unwrap(),
            ]
            .map(|params| match params.get("timeout") {
                Some(XPCObject::UInt64(secs)) => *secs,
                other => panic!("{other:?}"),
            })
        };
        let asked = timeouts(&Tuning::default());
        assert_eq!(asked, [20, 20]);
        // Within the 30 s the task allows, and after we would have given up ourselves.
        assert!(asked.iter().all(|&s| s < 30 && s > SILENCE.as_secs()));
        let tuning = Tuning {
            timeout: 40,
            audio_timeout: Some(3600),
            ..Tuning::default()
        };
        assert_eq!(timeouts(&tuning), [3600, 40]);
    }

    #[test]
    fn no_size_without_a_stream_config() {
        assert_eq!(
            negotiated_size(&plist::Value::Dictionary(plist::Dictionary::new())),
            None
        );
        assert_eq!(negotiated_size(&answer(0, 2560)), None);
    }
}
