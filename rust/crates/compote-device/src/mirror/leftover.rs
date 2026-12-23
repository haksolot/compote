//! A mirror whose end the device wasn't told of: the cable was pulled, or this process was
//! killed. The device ends it by itself (`tuning::GIVE_UP`); should it not, compote does the
//! next time it reaches the device (TASK-b590).
//!
//! What remembers is a file in the device's folder, written before the stream starts and
//! removed once the device confirmed its end. The process that shows the mirror holds a lock
//! on it, which the system releases when the process dies however it dies: a file nobody
//! locks is a mirror left behind.

use std::{
    fs::{File, TryLockError},
    future::Future,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Result;
use idevice::{
    IdeviceError, RsdService, core_device::DisplayServiceClient, provider::IdeviceProvider,
    rsd::RsdHandshake, tcp::handle::AdapterHandle,
};

use super::tuning::GIVE_UP;
use crate::store;

/// How long ending a mirror left behind may hold up the command that found it.
const END: Duration = Duration::from_secs(5);
/// How long a session that lost its link looks for the device over Wi-Fi.
const OVER_WIFI: Duration = Duration::from_secs(12);

/// Says that a mirror is under way, for as long as it is held.
pub struct Mark {
    path: PathBuf,
    _lock: File,
}

impl Mark {
    /// `None` when another process mirrors the device: the mark is its own.
    pub fn set(config: &Path, udid: &str) -> Result<Option<Mark>> {
        let file = store::open_mirror_mark(config, udid)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Mark {
                path: store::mirror_mark_path(config, udid),
                _lock: file,
            })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }

    /// The device confirmed the end.
    pub fn clear(self) {
        forget(&self.path);
    }

    /// The device wasn't told: the mark stays, for whoever reaches it next.
    pub fn leave(self) {}
}

fn forget(path: &Path) {
    if let Err(e) = std::fs::remove_file(path) {
        eprintln!("warning: can't remove {}: {e}", path.display());
    }
}

/// Whether a mirror was left behind on the device, as far as this computer knows.
pub fn left(config: &Path, udid: &str) -> bool {
    File::open(store::mirror_mark_path(config, udid)).is_ok_and(|file| file.try_lock().is_ok())
}

/// Ends with `stop` the mirror left behind on the device, if there is one. Returns what to
/// tell the user.
async fn settle(
    config: &Path,
    udid: &str,
    stop: impl Future<Output = Result<(), IdeviceError>>,
) -> Option<String> {
    if !left(config, udid) {
        return None;
    }
    let failed = match tokio::time::timeout(END, stop).await {
        Ok(Ok(())) => {
            forget(&store::mirror_mark_path(config, udid));
            return Some(
                "An earlier mirror was cut off: made sure that it is over on the device.".into(),
            );
        }
        // The developer disk image is gone, so the device restarted: nothing is mirrored.
        Ok(Err(IdeviceError::ServiceNotFound)) => {
            forget(&store::mirror_mark_path(config, udid));
            return None;
        }
        Ok(Err(e)) => e.to_string(),
        Err(_) => "no answer".into(),
    };
    Some(format!(
        "warning: can't end the mirror an earlier session left on the device: {failed}"
    ))
}

async fn stop(
    handle: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
) -> Result<(), IdeviceError> {
    let mut display = DisplayServiceClient::connect_rsd(handle, handshake).await?;
    display.stop_media_stream().await.map(drop)
}

/// Ends the mirror left behind on the device just reached, if any, and says so.
pub async fn end(
    config: &Path,
    udid: &str,
    handle: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
) {
    if let Some(line) = settle(config, udid, stop(handle, handshake)).await {
        eprintln!("{line}");
    }
}

/// [`end`] for a device on USB, through a tunnel of its own.
pub async fn end_over_usb(config: &Path, udid: &str, provider: &dyn IdeviceProvider) {
    let stop = async {
        let (mut handle, mut handshake) = crate::usb_tunnel(provider)
            .await
            .map_err(|e| IdeviceError::InternalError(format!("{e:#}")))?;
        stop(&mut handle, &mut handshake).await
    };
    if let Some(line) = settle(config, udid, stop).await {
        eprintln!("{line}");
    }
}

/// After a session lost its link: looks for the device over Wi-Fi, if it is paired for it,
/// and ends the mirror there. Ctrl-C gives up.
pub async fn end_over_wifi(config: &Path, udid: &str) {
    if !left(config, udid) {
        return;
    }
    if store::remote_pairing_path(config, udid).is_some() {
        eprintln!("The link was lost: looking for the device over Wi-Fi to end the mirror there.");
        let reach = async {
            let target = crate::wifi_target(config, Some(udid), None).await?;
            // Reaching it is enough: that ends what was left behind, and says so.
            crate::remote_tunnel(target).await.map(drop)
        };
        tokio::select! {
            reached = tokio::time::timeout(OVER_WIFI, reach) => {
                if let Ok(Err(e)) = reached {
                    eprintln!("warning: {}", crate::describe_error(&e));
                }
            }
            _ = tokio::signal::ctrl_c() => {}
        }
        if !left(config, udid) {
            return;
        }
    }
    eprintln!(
        "The device wasn't told that the mirror is over: it should end it by itself within {GIVE_UP} seconds, and compote makes sure of it when it next reaches the device."
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const UDID: &str = "00008030-001A2B3C4D5E802E";

    async fn settled(config: &Path, answer: Result<(), IdeviceError>) -> (Option<String>, bool) {
        let asked = std::cell::Cell::new(false);
        let line = settle(config, UDID, async {
            asked.set(true);
            answer
        })
        .await;
        (line, asked.get())
    }

    #[tokio::test]
    async fn a_session_that_ended_well_leaves_nothing_to_do() {
        let config = tempfile::tempdir().unwrap();
        assert_eq!(settled(config.path(), Ok(())).await, (None, false));
        let mark = Mark::set(config.path(), UDID).unwrap().unwrap();
        mark.clear();
        assert_eq!(settled(config.path(), Ok(())).await, (None, false));
    }

    #[tokio::test]
    async fn a_mirror_left_behind_is_ended_once_and_told() {
        let config = tempfile::tempdir().unwrap();
        Mark::set(config.path(), UDID).unwrap().unwrap().leave();
        assert!(!left(config.path(), "another device"));
        let (line, asked) = settled(config.path(), Ok(())).await;
        assert!(asked && line.unwrap().contains("made sure"));
        assert_eq!(settled(config.path(), Ok(())).await, (None, false));
    }

    #[tokio::test]
    async fn a_mirror_someone_is_watching_is_left_alone() {
        let config = tempfile::tempdir().unwrap();
        let watched = Mark::set(config.path(), UDID).unwrap().unwrap();
        assert!(Mark::set(config.path(), UDID).unwrap().is_none());
        assert_eq!(settled(config.path(), Ok(())).await, (None, false));
        watched.leave();
        assert!(left(config.path(), UDID));
    }

    #[tokio::test]
    async fn a_failure_is_told_and_tried_again_next_time() {
        let config = tempfile::tempdir().unwrap();
        Mark::set(config.path(), UDID).unwrap().unwrap().leave();
        let failure = Err(IdeviceError::InternalError("busy".into()));
        let (line, _) = settled(config.path(), failure).await;
        assert!(line.unwrap().starts_with("warning: "));
        assert!(left(config.path(), UDID));
    }

    #[tokio::test(start_paused = true)]
    async fn a_device_that_does_not_answer_holds_nobody_up() {
        let config = tempfile::tempdir().unwrap();
        Mark::set(config.path(), UDID).unwrap().unwrap().leave();
        let start = tokio::time::Instant::now();
        let line = settle(config.path(), UDID, std::future::pending()).await;
        assert!(line.unwrap().ends_with("no answer"));
        assert_eq!(start.elapsed(), END);
        assert!(left(config.path(), UDID));
    }

    #[tokio::test]
    async fn a_device_that_restarted_has_nothing_to_end() {
        let config = tempfile::tempdir().unwrap();
        Mark::set(config.path(), UDID).unwrap().unwrap().leave();
        let (line, _) = settled(config.path(), Err(IdeviceError::ServiceNotFound)).await;
        assert_eq!(line, None);
        assert!(!left(config.path(), UDID));
    }

    /// The process that holds the mark in `a_killed_process_leaves_its_mark`.
    #[test]
    #[ignore = "run by a_killed_process_leaves_its_mark"]
    fn hold_the_mark_until_killed() {
        let Some(config) = std::env::var_os("COMPOTE_TEST_MARK") else {
            return;
        };
        let _mark = Mark::set(Path::new(&config), UDID).unwrap().unwrap();
        std::fs::write(Path::new(&config).join("held"), "").unwrap();
        std::thread::sleep(Duration::from_secs(60));
    }

    #[test]
    fn a_killed_process_leaves_its_mark() {
        let config = tempfile::tempdir().unwrap();
        let name = "mirror::leftover::tests::hold_the_mark_until_killed";
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--ignored"])
            .env("COMPOTE_TEST_MARK", config.path())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        while !config.path().join("held").exists() && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let while_shown = left(config.path(), UDID);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(config.path().join("held").exists(), "the child never ran");
        assert!(!while_shown);
        assert!(left(config.path(), UDID));
    }
}
