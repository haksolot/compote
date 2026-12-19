//! A `mirror-stream` session: the displayservice stream to stdout, stdin lines to HID.

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use idevice::{
    RsdService,
    core_device::{
        ButtonState, CallInfoBlob, DisplayServiceClient, HevcDepacketizer, IndigoHidClient,
        RtpPacket, UniversalHidServiceClient, build_frame_ack, build_keyframe_request,
        build_liveness, build_rctl, build_screen_audio_offer, build_screen_video_offer,
        build_start_audio_parameters, build_start_video_parameters, is_rtcp,
    },
    lockdown::LockdownClient,
    notification_proxy::NotificationProxyClient,
    rsd::RsdHandshake,
    springboardservices::{InterfaceOrientation, SpringBoardServicesClient},
    tcp::handle::AdapterHandle,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

use super::{
    events::{self, Announcer, Orientation},
    geometry::Geometry,
    input,
    keyboard::Layout,
    lock::{self, LockGate},
    outlet::{Offer, Outlet},
    plan::{self, Action},
    sps,
};

/// What the controller supports; Device Hub sends 140 for screen sharing (TASK-1d2a).
const CLIENT_SUPPORTED_FEATURES: u64 = 140;
/// How long the device may send nothing before the session is considered over.
const SILENCE: Duration = Duration::from_secs(10);
/// Chunks of video (about one RTP packet each) waiting for stdout: a few seconds' worth.
const OUTPUT_QUEUE: usize = 1024;
/// When to ask for a second keyframe after the first: a player started with
/// `-fflags nobuffer` discards what it reads while probing, the first keyframe with it,
/// and the device sends no other until one is asked for.
const SECOND_KEYFRAME: Duration = Duration::from_secs(1);

pub struct Options {
    /// The hardware-keyboard layout; guessed from the device's locale when `None`.
    pub layout: Option<Layout>,
    /// Send keyboard input without knowing that the device is unlocked.
    pub allow_keyboard: bool,
}

fn event(json: serde_json::Value) {
    eprintln!("@compote {json}");
}

/// The size the device negotiated for the video, from `startmediastream`'s answer.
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

    let mut display = DisplayServiceClient::connect_rsd(handle, handshake)
        .await
        .context("connecting to the display service; is the developer disk image mounted?")?;
    let audio_udp = handle.bind_udp(0).await?;
    let video_udp = handle.bind_udp(0).await?;
    let receiver_ip = handle.host_ip().to_string();
    let sender_ip = handle.peer_ip().to_string();
    let call_info = CallInfoBlob {
        call_id: 0,
        client_version: 1,
        device_type: "Mac17,7".into(),
        framework_version: "2205.3.1".into(),
        os_version: "25F71".into(),
        device_name: None,
        audio_device_uid: None,
    };
    let session = uuid::Uuid::new_v4();
    let call_id = || uuid::Uuid::new_v4().to_string().to_uppercase();
    display
        .start_media_stream(build_start_audio_parameters(
            &receiver_ip,
            audio_udp.local_port(),
            &sender_ip,
            50000,
            build_screen_audio_offer(&call_id(), &call_info)?,
            CLIENT_SUPPORTED_FEATURES,
            session,
        ))
        .await
        .context("starting the screen-sharing session")?;
    let our_ssrc = uuid::Uuid::new_v4().as_u128() as u32;
    let answer = display
        .start_media_stream(build_start_video_parameters(
            &receiver_ip,
            video_udp.local_port(),
            &sender_ip,
            50001,
            build_screen_video_offer(&call_id(), &call_info, our_ssrc)?,
            CLIENT_SUPPORTED_FEATURES,
            1,
            session,
        ))
        .await
        .context("starting the video stream")?;
    let negotiated = negotiated_size(&answer).unwrap_or((0, 0));
    // RTCP feedback is only honoured from the SSRC the device assigned us.
    let our_ssrc = feedback_ssrc(&answer).unwrap_or(our_ssrc);

    let reason = stream(
        handle,
        handshake,
        &video_udp,
        negotiated,
        our_ssrc,
        layout,
        options.allow_keyboard,
        watching_lock,
        &mut lock_rx,
    )
    .await;
    if let Err(e) = display.stop_media_stream().await {
        eprintln!("warning: stopping the stream: {e}");
    }
    drop(audio_udp);
    event(events::stopped(&reason));
    Ok(())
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
) -> String {
    // dtuhidd needs a moment to accept the HID surfaces once the stream is up (TASK-ba08).
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut touch = match UniversalHidServiceClient::connect_rsd(handle, handshake).await {
        Ok(c) => c,
        Err(e) => return format!("error: connecting to the touch service: {e}"),
    };
    let mut indigo = match IndigoHidClient::connect_rsd(handle, handshake).await {
        Ok(c) => c,
        Err(e) => return format!("error: connecting to the button and keyboard service: {e}"),
    };
    let mut springboard = SpringBoardServicesClient::connect_rsd(handle, handshake)
        .await
        .ok();

    let start = Instant::now();
    let mut gate = LockGate::default();
    // stdout is written by its own task, so a viewer that stops reading can't stall input.
    let (video_tx, mut video_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(OUTPUT_QUEUE);
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(chunk) = video_rx.recv().await {
            if stdout.write_all(&chunk).await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    });
    let mut outlet = Outlet::default();
    let mut second_keyframe_at: Option<Instant> = None;
    let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
    let mut depacketizer = HevcDepacketizer::new();
    let mut announcer = Announcer::default();
    let mut coded: Option<(u32, u32)> = None;
    let mut orientation = Orientation::Portrait;
    let mut device_port: Option<u16> = None;
    let mut media_ssrc = 0u32;
    let mut base_seq: Option<u16> = None;
    let mut highest_seq = 0u16;
    let mut frames = 0u16;
    let mut last_ts: Option<u32> = None;
    let mut fir_seq = 0u8;
    let mut last_rctl = Instant::now();
    let mut last_rr = Instant::now();
    let mut last_packet = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(50));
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
                if is_rtcp(&datagram.data) {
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
                depacketizer.push(packet.sequence_number, packet.timestamp, packet.payload);
                let out = close_picture(depacketizer.take_output(), packet.marker);
                if !out.is_empty() {
                    let scan = sps::scan(&out);
                    if let Some(size) = scan.sps_size {
                        if coded != Some(size) {
                            orientation = interface_orientation(&mut springboard, size).await;
                        }
                        coded = Some(size);
                    }
                    if video_tx.is_closed() || writer.is_finished() {
                        return "output closed".into();
                    }
                    match outlet.offer(scan.vps, video_tx.capacity() > 0) {
                        Offer::Send => {
                            if video_tx.try_send(out).is_err() {
                                return "output closed".into();
                            }
                            if scan.keyframe && let Some(size) = coded {
                                let geometry = Geometry::displayed(size, negotiated);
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
                if packet.marker && let Some(port) = device_port {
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
                    if last_rctl.elapsed() >= Duration::from_millis(50) {
                        last_rctl = Instant::now();
                        let clock = start.elapsed().as_millis() as u16;
                        let _ = video.send_to(port, build_rctl(our_ssrc, clock, frames, highest_seq)).await;
                    }
                    if last_rr.elapsed() >= Duration::from_secs(1) {
                        last_rr = Instant::now();
                        let _ = video.send_to(port, build_liveness(our_ssrc, "compote", &[])).await;
                    }
                }
            }
            Some(name) = lock_rx.recv() => {
                gate.on_notification(&name, start.elapsed().as_secs_f64());
            }
            line = lines.next_line() => {
                let line = match line {
                    Ok(Some(line)) => line,
                    Ok(None) | Err(_) => return "end of input".into(),
                };
                if line.trim().is_empty() {
                    continue;
                }
                let geometry = announcer
                    .current()
                    .map(|(g, _)| g)
                    .unwrap_or_else(|| Geometry::displayed(coded.unwrap_or(negotiated), negotiated));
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
                    plan::plan(&input, geometry, layout)
                });
                let actions = match planned {
                    Ok(actions) => actions,
                    Err(reason) => {
                        event(events::input_error(&line, &reason));
                        continue;
                    }
                };
                for action in actions {
                    let sent = match action {
                        Action::Touch { state, x, y } => touch.send_touchscreen(state, x, y, None).await,
                        Action::Button { usage, down } => {
                            indigo.send_button(0x0C, usage as u64, state(down)).await
                        }
                        Action::Key { usage, down } => indigo.send_keyboard(usage as u64, state(down)).await,
                        Action::Sleep { ms } => {
                            tokio::time::sleep(Duration::from_millis(ms)).await;
                            Ok(())
                        }
                        Action::RequestKeyframe => {
                            if let Some(port) = device_port {
                                fir_seq = fir_seq.wrapping_add(1);
                                let request = build_keyframe_request(our_ssrc, "compote", media_ssrc, &[], fir_seq);
                                let _ = video.send_to(port, request).await;
                            }
                            Ok(())
                        }
                    };
                    if let Err(e) = sent {
                        event(events::input_error(&line, &format!("the device refused it: {e}")));
                        break;
                    }
                }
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

/// SpringBoard's interface orientation, or one guessed from the picture's shape.
async fn interface_orientation(
    springboard: &mut Option<SpringBoardServicesClient>,
    coded: (u32, u32),
) -> Orientation {
    if let Some(client) = springboard {
        match client.get_interface_orientation().await {
            Ok(InterfaceOrientation::Portrait) => return Orientation::Portrait,
            Ok(InterfaceOrientation::PortraitUpsideDown) => return Orientation::PortraitUpsideDown,
            Ok(InterfaceOrientation::LandscapeLeft) => return Orientation::LandscapeLeft,
            Ok(InterfaceOrientation::LandscapeRight) => return Orientation::LandscapeRight,
            _ => {}
        }
    }
    if coded.0 > coded.1 {
        Orientation::LandscapeLeft
    } else {
        Orientation::Portrait
    }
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

    #[test]
    fn no_size_without_a_stream_config() {
        assert_eq!(
            negotiated_size(&plist::Value::Dictionary(plist::Dictionary::new())),
            None
        );
        assert_eq!(negotiated_size(&answer(0, 2560)), None);
    }
}
