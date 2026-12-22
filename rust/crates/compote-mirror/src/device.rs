//! compote-device mirror-stream as a child process: its stdin takes input lines, its
//! stdout is the video, its stderr the events (SPEC-2677).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use serde_json::Value;

/// How compote-device is to be reached and what it is to mirror.
#[derive(Debug, Default, Clone, clap::Args)]
pub struct Target {
    /// The device to mirror (default: the only one connected).
    #[arg(long)]
    pub udid: Option<String>,
    /// Reach the device over Wi-Fi.
    #[arg(long)]
    pub wifi: bool,
    /// With --wifi, the device's address.
    #[arg(long, requires = "wifi")]
    pub host: Option<String>,
    /// Mount the developer disk image from this folder if needed.
    #[arg(long)]
    pub ddi: Option<PathBuf>,
    /// The device's hardware-keyboard layout: us or fr (default: from its locale).
    #[arg(long)]
    pub keyboard_layout: Option<String>,
    /// Type even when the device can't be seen unlocking.
    #[arg(long)]
    pub allow_keyboard: bool,
}

/// The device to mirror, as compote-device found it.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct Found {
    pub udid: String,
    /// Already made fit for a title by compote-device.
    pub name: String,
}

/// Has compote-device find the device before the window opens. It asks about one compote has
/// never worked with on our terminal, which mirror-stream couldn't: we hold its stdin and
/// stderr. `None` when it failed or the user said no: it has said why.
pub fn find(program: &Path, target: &Target) -> Result<Option<Found>> {
    let output = Command::new(program)
        .args(reach(target))
        .arg("mirror-device")
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| {
            format!(
                "can't run {} (--compote-device to name it)",
                program.display()
            )
        })?;
    if !output.status.success() {
        return Ok(None);
    }
    serde_json::from_slice(&output.stdout)
        .map(Some)
        .context("compote-device didn't say which device it found")
}

/// compote-device's arguments for a mirror-stream session.
pub fn args(target: &Target) -> Vec<String> {
    let mut args = reach(target);
    let mut push = |flag: &str, value: Option<String>| {
        args.push(flag.into());
        args.extend(value);
    };
    push("mirror-stream", None);
    if let Some(ddi) = &target.ddi {
        push("--ddi", Some(ddi.display().to_string()));
    }
    if let Some(layout) = &target.keyboard_layout {
        push("--keyboard-layout", Some(layout.clone()));
    }
    if target.allow_keyboard {
        push("--allow-keyboard", None);
    }
    args
}

/// compote-device's arguments that say which device, and how to reach it.
fn reach(target: &Target) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    let mut push = |flag: &str, value: Option<String>| {
        args.push(flag.into());
        args.extend(value);
    };
    if let Some(udid) = &target.udid {
        push("--udid", Some(udid.clone()));
    }
    if target.wifi {
        push("--wifi", None);
    }
    if let Some(host) = &target.host {
        push("--host", Some(host.clone()));
    }
    args
}

/// mirror-stream's stdin, shared by whoever sends input.
#[derive(Clone, Default)]
pub struct Input {
    stdin: Arc<Mutex<Option<std::process::ChildStdin>>>,
    trace: bool,
}

impl Input {
    /// With `trace`, each line sent is also printed on stderr with the time it was sent.
    pub fn new(stdin: std::process::ChildStdin, trace: bool) -> Self {
        Input {
            stdin: Arc::new(Mutex::new(Some(stdin))),
            trace,
        }
    }

    /// Sends one line; a closed stdin (the session ended) is ignored.
    pub fn send(&self, line: &Value) {
        if self.trace {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            eprintln!("trace {:.3} sent {line}", now.as_secs_f64());
        }
        let mut stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pipe) = stdin.as_mut()
            && writeln!(pipe, "{line}")
                .and_then(|()| pipe.flush())
                .is_err()
        {
            *stdin = None;
        }
    }

    /// Closes stdin, which ends the session cleanly.
    pub fn close(&self) {
        self.stdin.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usb_session_with_defaults() {
        assert_eq!(args(&Target::default()), ["mirror-stream"]);
    }

    #[test]
    fn every_option_is_passed_on() {
        let target = Target {
            udid: Some("00008130-X".into()),
            wifi: true,
            host: Some("192.168.1.18".into()),
            ddi: Some("/ddi".into()),
            keyboard_layout: Some("fr".into()),
            allow_keyboard: true,
        };
        assert_eq!(
            args(&target).join(" "),
            "--udid 00008130-X --wifi --host 192.168.1.18 mirror-stream --ddi /ddi --keyboard-layout fr --allow-keyboard"
        );
    }
}
