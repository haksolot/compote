//! compote's own usbmux as an idevice provider, with compote's own pairing records.

use std::{
    collections::HashMap,
    fs::{File, TryLockError},
    future::Future,
    io,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use idevice::{
    Idevice, IdeviceError, IdeviceService, lockdown::LockdownClient, pairing_file::PairingFile,
    provider::IdeviceProvider,
};

use super::{Attached, UsbProvider, mux::Mux, platform};
use crate::{HOST_NAME, store};

const LABEL: &str = "compote-device";
/// How long another compote command may keep the device before we give up on it.
const BUSY_TIMEOUT: Duration = Duration::from_secs(3);
/// How long starting usbmux may take: the first tries can meet the iPhone while it changes
/// USB configuration.
const START_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the user has to unlock the iPhone and to answer it.
const TRUST_TIMEOUT: Duration = Duration::from_secs(120);

/// Whether a usbmuxd answers where every tool looks for it: the system's or Apple's service, or
/// the one USBMUXD_SOCKET_ADDRESS names.
pub async fn usbmuxd_runs() -> bool {
    if std::env::var_os("USBMUXD_SOCKET_ADDRESS").is_some() {
        return true;
    }
    #[cfg(windows)]
    let connecting = tokio::net::TcpStream::connect(("127.0.0.1", 27015));
    // A socket left by a stopped usbmuxd refuses the connection.
    #[cfg(not(windows))]
    let connecting = tokio::net::UnixStream::connect("/var/run/usbmuxd");
    matches!(
        tokio::time::timeout(Duration::from_millis(500), connecting).await,
        Ok(Ok(_))
    )
}

pub fn attached(config: &Path) -> Result<Vec<Attached>> {
    Ok(platform::plugged_in()
        .into_iter()
        .map(|serial| Attached {
            udid: udid(&serial),
            provider: UsbProvider::Own(OwnProvider {
                udid: udid(&serial),
                serial,
                config: config.to_owned(),
            }),
        })
        .collect())
}

/// The UDID of the device with this USB serial number: since 2018 it has a dash the serial
/// number lacks.
fn udid(serial: &str) -> String {
    match serial.split_at_checked(8) {
        Some((chip, id)) if serial.len() == 24 => format!("{chip}-{id}").to_uppercase(),
        _ => serial.to_owned(),
    }
}

/// usbmux with one device, kept until the process ends: letting go of the iPhone makes it
/// change its USB configuration, which takes a second each way.
struct Session {
    mux: Mux,
    _lock: File,
}

fn session(serial: &str, udid: &str, config: &Path) -> io::Result<Arc<Session>> {
    static SESSIONS: OnceLock<Mutex<HashMap<String, Arc<Session>>>> = OnceLock::new();
    static READY: OnceLock<platform::MuxReady> = OnceLock::new();

    let mut sessions = SESSIONS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(session) = sessions.get(serial).filter(|s| s.mux.alive()) {
        return Ok(session.clone());
    }
    // Gone with the cable: free its lock before taking it again.
    sessions.remove(serial);
    let lock = lock(config, udid)?;
    if READY.get().is_none() {
        let _ = READY.set(platform::MuxReady::hold()?);
    }
    let start = Instant::now();
    let mux = loop {
        let started = platform::open(serial).and_then(|pipes| Mux::start(Arc::new(pipes)));
        match started {
            Ok(mux) => break mux,
            Err(error)
                if start.elapsed() > START_TIMEOUT
                    || error.kind() == io::ErrorKind::PermissionDenied =>
            {
                return Err(error);
            }
            Err(error) => {
                tracing::debug!("starting usbmux: {error}");
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    };
    let session = Arc::new(Session { mux, _lock: lock });
    sessions.insert(serial.to_owned(), session.clone());
    Ok(session)
}

/// Takes the device for this process: two of them speaking usbmux to it would each read
/// answers meant for the other.
fn lock(config: &Path, udid: &str) -> io::Result<File> {
    /// When this process last waited in vain. One command connects several times: only its
    /// first try waits, or it would take half a minute to say that the device is busy.
    static GAVE_UP: Mutex<Option<Instant>> = Mutex::new(None);

    let mut gave_up = GAVE_UP.lock().unwrap_or_else(|p| p.into_inner());
    let patience = match *gave_up {
        Some(at) if at.elapsed() < Duration::from_secs(30) => Duration::ZERO,
        _ => BUSY_TIMEOUT,
    };
    let file = store::usb_lock(config, udid).map_err(io::Error::other)?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => {
                *gave_up = None;
                return Ok(file);
            }
            Err(TryLockError::Error(error)) => return Err(error),
            Err(TryLockError::WouldBlock) if start.elapsed() < patience => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(TryLockError::WouldBlock) => {
                *gave_up = Some(Instant::now());
                return Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "another compote command is using this device over USB; stop it first, or \
                     use --network",
                ));
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct OwnProvider {
    serial: String,
    udid: String,
    config: PathBuf,
}

impl OwnProvider {
    /// Checks compote's pairing record with the device, and pairs if there is none or if the
    /// device forgot it.
    pub async fn ensure_paired(&self) -> Result<()> {
        if let Ok(record) = self.get_pairing_file().await {
            let mut lockdown = LockdownClient::connect(self).await?;
            match lockdown.start_session(&record).await {
                Ok(_) => return Ok(()),
                Err(IdeviceError::InvalidHostID) => {}
                Err(error) => return Err(error).context("opening a session with the device"),
            }
        }
        self.pair().await
    }

    async fn pair(&self) -> Result<()> {
        eprintln!("Unlock the device, tap Trust when it asks, and enter its passcode.");
        let host = uuid::Uuid::new_v4().to_string().to_uppercase();
        let system = uuid::Uuid::new_v4().to_string().to_uppercase();
        let pairing = async {
            loop {
                let mut lockdown = LockdownClient::connect(self).await?;
                match lockdown.pair(&host, &system, Some(HOST_NAME)).await {
                    Err(IdeviceError::PasswordProtected) => {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                    result => return result,
                }
            }
        };
        let record = match tokio::time::timeout(TRUST_TIMEOUT, pairing).await {
            Ok(Ok(record)) => record,
            Ok(Err(IdeviceError::UserDeniedPairing)) => {
                bail!("the device was told not to trust this computer; run the command again")
            }
            Ok(Err(error)) => return Err(error).context("pairing with the device"),
            Err(_) => bail!("the device wasn't told to trust this computer in time"),
        };
        store::save_usb_pairing(&self.config, &self.udid, &record.serialize()?)?;
        Ok(())
    }
}

impl IdeviceProvider for OwnProvider {
    fn connect(
        &self,
        port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Idevice, IdeviceError>> + Send>> {
        let device = self.clone();
        Box::pin(async move {
            let session = tokio::task::spawn_blocking(move || {
                session(&device.serial, &device.udid, &device.config)
            })
            .await
            .map_err(io::Error::other)??;
            let stream = session.mux.connect(port).await?;
            Ok(Idevice::new(Box::new(stream), LABEL))
        })
    }

    fn label(&self) -> &str {
        LABEL
    }

    fn get_pairing_file(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<PairingFile, IdeviceError>> + Send>> {
        let path = store::usb_pairing_path(&self.config, &self.udid);
        Box::pin(async move { PairingFile::read_from_file(path) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn udids_get_their_dash_back() {
        assert_eq!(
            udid("00008030001a2b3c4d5e802e"),
            "00008030-001A2B3C4D5E802E"
        );
        let old = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(udid(old), old);
    }

    #[test]
    fn a_device_is_used_by_one_command_at_a_time() {
        let config = tempfile::tempdir().unwrap();
        let first = lock(config.path(), "A").unwrap();
        assert_eq!(
            lock(config.path(), "A").unwrap_err().kind(),
            io::ErrorKind::ResourceBusy
        );
        let again = Instant::now();
        lock(config.path(), "A").unwrap_err();
        assert!(again.elapsed() < Duration::from_secs(1), "waited twice");
        lock(config.path(), "B").unwrap();
        drop(first);
        lock(config.path(), "A").unwrap();
    }
}
