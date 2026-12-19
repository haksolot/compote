//! HEVC to pixels with FFmpeg, run as a child process: Annex B in on stdin, frames of the
//! exact on-screen size out on stdout as 0RGB words (what softbuffer takes).

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};

use anyhow::{Context, Result};

use crate::geometry::Size;

/// The ffmpeg arguments: no stream probing, no input buffering, no frame pacing, so that
/// each frame comes out as soon as it is decoded (measured: ~42 ms, no drift; TASK-f097).
/// `crop` is the picture's displayed size (the coded size is padded below it).
pub fn args(crop: Option<Size>, out: Size) -> Vec<String> {
    let scale = format!("scale={}:{}:flags=bilinear", out.w, out.h);
    let filter = match crop {
        Some(c) => format!("crop={}:{}:0:0,{scale}", c.w, c.h),
        None => scale,
    };
    [
        "-hide_banner",
        "-loglevel",
        "error",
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
        "-pix_fmt",
        "bgr0",
        "-f",
        "rawvideo",
        "-flush_packets",
        "1",
        "pipe:1",
    ]
    .map(String::from)
    .to_vec()
}

/// A decoded picture, `size` pixels in 0RGB words.
pub struct Frame {
    pub size: Size,
    pub pixels: Vec<u32>,
}

/// A running ffmpeg. Dropping it stops it.
pub struct Decoder {
    child: Child,
    stdin: Option<ChildStdin>,
    pub crop: Option<Size>,
    pub out: Size,
}

impl Decoder {
    /// Starts ffmpeg; `on_frame` is called from a reader thread with each frame.
    pub fn spawn(
        ffmpeg: &str,
        crop: Option<Size>,
        out: Size,
        mut on_frame: impl FnMut(Frame) + Send + 'static,
    ) -> Result<Self> {
        let mut child = Command::new(ffmpeg)
            .args(args(crop, out))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .with_context(|| {
                format!("can't run {ffmpeg}: is FFmpeg installed? (--ffmpeg to name it)")
            })?;
        let stdin = child.stdin.take();
        let mut stdout = child.stdout.take().context("ffmpeg has no stdout")?;
        std::thread::spawn(move || {
            let mut bytes = vec![0u8; out.w as usize * out.h as usize * 4];
            while stdout.read_exact(&mut bytes).is_ok() {
                let pixels = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| u32::from_le_bytes(*p))
                    .collect();
                on_frame(Frame { size: out, pixels });
            }
        });
        Ok(Decoder {
            child,
            stdin,
            crop,
            out,
        })
    }

    /// Feeds it video; false once ffmpeg has gone.
    pub fn write(&mut self, bytes: &[u8]) -> bool {
        let written = self
            .stdin
            .as_mut()
            .is_some_and(|stdin| stdin.write_all(bytes).is_ok());
        if !written {
            self.stdin = None;
        }
        written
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
        let args = args(Some(Size { w: 1184, h: 2560 }), Size { w: 600, h: 1297 });
        assert_eq!(
            args.join(" "),
            "-hide_banner -loglevel error -probesize 32 -analyzeduration 0 -flags low_delay \
             -avioflags direct -f hevc -i pipe:0 -vf crop=1184:2560:0:0,scale=600:1297:flags=bilinear \
             -fps_mode passthrough -pix_fmt bgr0 -f rawvideo -flush_packets 1 pipe:1"
        );
    }

    #[test]
    fn no_crop_before_the_displayed_size_is_known() {
        let args = args(None, Size { w: 400, h: 866 });
        assert!(
            args.join(" ")
                .contains(" -vf scale=400:866:flags=bilinear "),
            "{args:?}"
        );
    }
}
