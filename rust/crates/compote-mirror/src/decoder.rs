//! HEVC to pixels with FFmpeg, run as a child process: Annex B in on stdin, frames of the
//! exact on-screen size out on stdout as 0RGB words (what softbuffer takes).

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context, Result};

use crate::annexb::PictureCounter;
use crate::feed::Waiting;
use crate::geometry::Size;
use crate::pipe;

/// What one line of ffmpeg's log (`-loglevel level+verbose`) means to us.
#[derive(Debug, PartialEq, Eq)]
pub enum Log {
    /// It decodes on this hardware accelerator.
    Hardware(String),
    /// An error, worth showing (without its level tag).
    Show(String),
    Quiet,
}

pub fn log_line(line: &str) -> Log {
    if let Some((_, rest)) = line.split_once("Using auto hwaccel type ") {
        let kind = rest;
        return Log::Hardware(kind.split_whitespace().next().unwrap_or("").to_string());
    }
    for level in ["[error] ", "[fatal] ", "[panic] "] {
        if let Some(at) = line.find(level) {
            return Log::Show(format!("{}{}", &line[..at], &line[at + level.len()..]));
        }
    }
    Log::Quiet
}

/// The ffmpeg arguments: no stream probing, no input buffering, no frame pacing, so that
/// each frame comes out as soon as it is decoded (TASK-f097, TASK-4ad9). `crop` is the
/// picture's displayed size (the coded size is padded below it); `hwaccel` is an ffmpeg
/// hwaccel name, `auto` (hardware when there is any, software otherwise) or `none`.
pub fn args(crop: Option<Size>, out: Size, hwaccel: &str) -> Vec<String> {
    let scale = format!("scale={}:{}:flags=bilinear", out.w, out.h);
    let filter = match crop {
        Some(c) => format!("crop={}:{}:0:0,{scale}", c.w, c.h),
        None => scale,
    };
    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "level+verbose"]
        .map(String::from)
        .to_vec();
    if hwaccel != "none" {
        args.extend(["-hwaccel".into(), hwaccel.into()]);
    }
    args.extend(
        [
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-flags",
            "low_delay",
            "-avioflags",
            "direct",
            "-f",
            "hevc",
            "-i",
            "pipe:0",
            "-vf",
            &filter,
            "-fps_mode",
            "passthrough",
            // ffmpeg's rawvideo encoder works in frame threads, which hold each picture
            // until the next one: on a still screen the last one never came (TASK-471e).
            "-threads",
            "1",
            "-pix_fmt",
            "bgr0",
            "-f",
            "rawvideo",
            "-flush_packets",
            "1",
            "pipe:1",
        ]
        .map(String::from),
    );
    args
}

/// A decoded picture, `size` pixels in 0RGB words, with when its picture began to
/// arrive from mirror-stream (if known) and when it was decoded.
pub struct Frame {
    pub size: Size,
    pub pixels: Vec<u32>,
    pub received: Option<Instant>,
    pub decoded: Instant,
}

/// A running ffmpeg. Dropping it stops it.
pub struct Decoder {
    child: Child,
    stdin: Option<ChildStdin>,
    pub crop: Option<Size>,
    pub out: Size,
    /// When each picture fed and not yet decoded began to arrive, oldest first.
    arrivals: Arc<Mutex<VecDeque<Instant>>>,
    started: Arc<AtomicBool>,
}

impl Decoder {
    /// Starts ffmpeg; `on_frame` is called from a reader thread with each frame, and
    /// `on_hardware` once if it decodes on a hardware accelerator.
    pub fn spawn(
        ffmpeg: &str,
        crop: Option<Size>,
        out: Size,
        hwaccel: &str,
        mut on_frame: impl FnMut(Frame) + Send + 'static,
        on_hardware: impl FnOnce(String) + Send + 'static,
    ) -> Result<Self> {
        let frame = out.w as usize * out.h as usize * 4;
        let (mut stdout, output) = pipe::for_frames(frame).context("no pipe for ffmpeg")?;
        // Our end of `output` closes with the Command, at the end of this statement: the
        // frames then end when ffmpeg does.
        let mut child = Command::new(ffmpeg)
            .args(args(crop, out, hwaccel))
            .stdin(Stdio::piped())
            .stdout(output)
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| {
                format!("can't run {ffmpeg}: is FFmpeg installed? (--ffmpeg to name it)")
            })?;
        let stdin = child.stdin.take();
        let stderr = child.stderr.take().context("ffmpeg has no stderr")?;
        std::thread::spawn(move || {
            let mut on_hardware = Some(on_hardware);
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                match log_line(&line) {
                    Log::Hardware(kind) => {
                        if let Some(report) = on_hardware.take() {
                            report(kind);
                        }
                    }
                    Log::Show(text) => eprintln!("ffmpeg: {text}"),
                    Log::Quiet => {}
                }
            }
        });
        let arrivals: Arc<Mutex<VecDeque<Instant>>> = Arc::default();
        let started = Arc::new(AtomicBool::new(false));
        {
            let (arrivals, started) = (arrivals.clone(), started.clone());
            std::thread::spawn(move || {
                let mut bytes = vec![0u8; frame];
                while stdout.read_exact(&mut bytes).is_ok() {
                    let decoded = Instant::now();
                    let received = arrivals
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .pop_front();
                    let pixels = bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| u32::from_le_bytes(*p))
                        .collect();
                    started.store(true, Ordering::Relaxed);
                    on_frame(Frame {
                        size: out,
                        pixels,
                        received,
                        decoded,
                    });
                }
            });
        }
        Ok(Decoder {
            child,
            stdin,
            crop,
            out,
            arrivals,
            started,
        })
    }

    /// Feeds it video; false once ffmpeg has gone. `pictures` begin in `bytes`, which
    /// arrived `at`.
    pub fn write(&mut self, bytes: &[u8], pictures: usize, at: Instant) -> bool {
        if pictures > 0 {
            let mut arrivals = self.arrivals.lock().unwrap_or_else(|e| e.into_inner());
            arrivals.extend(std::iter::repeat_n(at, pictures));
            // Pictures ffmpeg dropped would pile up: keep no more than ten seconds' worth.
            while arrivals.len() > 600 {
                arrivals.pop_front();
            }
        }
        let written = self
            .stdin
            .as_mut()
            .is_some_and(|stdin| stdin.write_all(bytes).is_ok());
        if !written {
            self.stdin = None;
        }
        written
    }

    /// Feeds it video from a NAL unit's header on, its start code being in what was dropped.
    pub fn write_from(&mut self, unit: &[u8], at: Instant) -> bool {
        let bytes = [&[0, 0, 0, 1], unit].concat();
        let pictures = PictureCounter::default().count(&bytes);
        self.write(&bytes, pictures, at)
    }

    /// The pictures fed and not yet decoded. Until its first frame ffmpeg is never late:
    /// a hardware decoder takes a second to start, and needs video for that.
    pub fn waiting(&self, now: Instant) -> Waiting {
        let arrivals = self.arrivals.lock().unwrap_or_else(|e| e.into_inner());
        let mut waiting = Waiting::new(&arrivals, now);
        waiting.late &= self.started.load(Ordering::Relaxed);
        waiting
    }

    /// Forgets the pictures fed and not decoded: ffmpeg dropped them, or the stream
    /// starts again at a keyframe.
    pub fn clear_backlog(&self) {
        self.arrivals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // Killed before its pipes close, so that it has nothing to complain about.
        let _ = self.child.kill();
        self.stdin = None;
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crops_to_the_displayed_size_and_scales_to_the_window() {
        let args = args(
            Some(Size { w: 1184, h: 2560 }),
            Size { w: 600, h: 1297 },
            "auto",
        );
        assert_eq!(
            args.join(" "),
            "-hide_banner -loglevel level+verbose -hwaccel auto -probesize 32 -analyzeduration 0 \
             -flags low_delay -avioflags direct -f hevc -i pipe:0 \
             -vf crop=1184:2560:0:0,scale=600:1297:flags=bilinear \
             -fps_mode passthrough -threads 1 -pix_fmt bgr0 -f rawvideo -flush_packets 1 pipe:1"
        );
    }

    #[test]
    fn no_crop_before_the_displayed_size_is_known() {
        let args = args(None, Size { w: 400, h: 866 }, "auto");
        assert!(
            args.join(" ")
                .contains(" -vf scale=400:866:flags=bilinear "),
            "{args:?}"
        );
    }

    #[test]
    fn software_decoding_asks_for_no_hwaccel() {
        let none = args(None, Size { w: 400, h: 866 }, "none").join(" ");
        assert!(!none.contains("-hwaccel"), "{none}");
        let cuda = args(None, Size { w: 400, h: 866 }, "cuda").join(" ");
        assert!(cuda.contains(" -hwaccel cuda "), "{cuda}");
    }

    /// Needs ffmpeg, as the mirror does: without it, says so and passes.
    #[test]
    fn the_last_picture_of_a_still_screen_comes_out() {
        let ffmpeg = Command::new("ffmpeg")
            .arg("-version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status();
        if !ffmpeg.is_ok_and(|status| status.success()) {
            eprintln!("skipped: no ffmpeg on PATH");
            return;
        }
        // 8 pictures, then nothing, the input left open; compote-device closes each
        // picture with an access unit delimiter.
        let video = include_bytes!("../testdata/moving.h265");
        let (frames, decoded) = std::sync::mpsc::channel();
        let out = Size { w: 64, h: 64 };
        let mut decoder = Decoder::spawn(
            "ffmpeg",
            None,
            out,
            "none",
            move |_| {
                let _ = frames.send(());
            },
            |_| {},
        )
        .unwrap();
        let now = Instant::now();
        assert!(decoder.write(video, 8, now));
        assert!(decoder.write(&[0, 0, 0, 1, 0x46, 0x01, 0x50], 0, now));
        for n in 1..=8 {
            decoded
                .recv_timeout(std::time::Duration::from_secs(20))
                .unwrap_or_else(|_| panic!("picture {n} of 8 is held by ffmpeg"));
        }
        assert_eq!(decoder.waiting(Instant::now()).count, 0);
    }

    #[test]
    fn ffmpeg_log_lines() {
        assert_eq!(
            log_line(
                "[vist#0:0/hevc @ 0x1] [dec:hevc @ 0x2] [info] Using auto hwaccel type cuda with new default device."
            ),
            Log::Hardware("cuda".into())
        );
        assert_eq!(
            log_line("[hevc @ 0x3] [error] Could not find ref with POC 4"),
            Log::Show("[hevc @ 0x3] Could not find ref with POC 4".into())
        );
        assert_eq!(
            log_line("[fatal] Invalid argument"),
            Log::Show("Invalid argument".into())
        );
        assert_eq!(log_line("[info] Stream #0:0: Video: hevc"), Log::Quiet);
        assert_eq!(
            log_line("[verbose] Using auto hwaccel type vaapi with new default device."),
            Log::Hardware("vaapi".into())
        );
        assert_eq!(
            log_line("[warning] deprecated pixel format used"),
            Log::Quiet
        );
    }
}
