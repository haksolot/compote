//! Reaching the watch: the iPhone's companion_proxy forwards a port of the watch to a port of
//! the iPhone. The ports forwarded are written in the iPhone's folder before they are asked
//! for, and struck out once the iPhone confirms that it stopped: what a killed compote left
//! open, the next one stops.
//!
//! The order of the requests and the pause before connecting follow isideload's
//! `watch_install.rs` (pull request 22, MIT, (c) nab138 and contributors) and Apparition's
//! `watch.rs` (MIT), which keeps the asking connection open for as long as the forward is used.

use std::{
    fs::{File, TryLockError},
    io::{Read, Seek, Write},
    path::Path,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use idevice::{
    Idevice, pairing_file::PairingFile, provider::IdeviceProvider, syslog_relay::SyslogRelayClient,
};
use tokio::time::sleep;

use super::wire::{Broken, Stream, Wire, dict, port, within};
use crate::{Link, lockdown_session, store};

const COMPANION: &str = "com.apple.companion_proxy";
/// The same, in the CoreDevice tunnel.
const COMPANION_RSD: &str = "com.apple.companion_proxy.shim.remote";

/// How long things may take.
#[derive(Clone, Copy)]
pub struct Waits {
    /// One read or write.
    pub read: Duration,
    /// One read while the watch installs or removes an app, or one write of a part of it.
    pub slow: Duration,
    /// The person's answer to the watch's Trust prompt.
    pub person: Duration,
    /// Between two looks at that answer.
    pub prompt: Duration,
    /// Between a forward's answer and the only connection to it: the port opens a little late.
    pub settle: Duration,
    /// Stopping one forward.
    pub stop: Duration,
    /// For the iPhone to end what it does itself with the app on the watch, from the moment its
    /// iOS app is installed.
    pub busy: Duration,
    /// How long its log says nothing of the app before it is taken to do nothing.
    pub quiet: Duration,
    /// Instead, when its log can't be read.
    pub unheard: Duration,
    /// Between two tries, when its log doesn't say that it ended.
    pub again: Duration,
    /// The same, when its log can't be read.
    pub again_unheard: Duration,
    /// How long the person waits without a word.
    pub wordless: Duration,
    /// From the start of an install, how long the iPhone may take to remove the app: it did
    /// 3 s after its own was updated.
    pub removal: Duration,
}

pub const WAITS: Waits = Waits {
    read: Duration::from_secs(10),
    slow: Duration::from_secs(120),
    person: Duration::from_secs(120),
    prompt: Duration::from_secs(2),
    settle: Duration::from_secs(1),
    // Windows leaves a program 5 s when its window is closed, with two forwards to stop.
    stop: Duration::from_secs(2),
    // An install of the iPhone's that the watch didn't answer lasted 298 s.
    busy: Duration::from_secs(360),
    // Its install began 2 to 3 s after the iOS app's, with a line each second, and the watch
    // refused it 3 s later.
    quiet: Duration::from_secs(5),
    unheard: Duration::from_secs(12),
    again: Duration::from_secs(60),
    again_unheard: Duration::from_secs(30),
    wordless: Duration::from_secs(10),
    removal: Duration::from_secs(10),
};

/// The iPhone, as far as the relay needs it.
#[allow(async_fn_in_trait)]
pub trait Phone {
    /// A new connection to the companion proxy, which answers one command per connection.
    async fn companion(&self) -> Result<Stream>;
    async fn connect(&self, port: u16) -> Result<Stream>;
    /// The iPhone's log, from now on.
    async fn log(&self) -> Result<SyslogRelayClient>;
}

impl Phone for Link {
    async fn companion(&self) -> Result<Stream> {
        match self {
            Link::Usb(provider) => {
                let mut lockdown = lockdown_session(provider).await?;
                let (port, tls) = lockdown.start_service(COMPANION).await?;
                let stream = self.connect(port).await?;
                if tls {
                    return secure(stream, &provider.get_pairing_file().await?).await;
                }
                Ok(stream)
            }
            Link::Wifi { handshake, .. } => {
                let service = handshake.services.get(COMPANION_RSD);
                let port = service.context("the iPhone has no companion proxy")?.port;
                let mut device = Idevice::new(self.connect(port).await?, "compote");
                device.rsd_checkin().await?;
                device.get_socket().context("no socket")
            }
        }
    }

    async fn connect(&self, port: u16) -> Result<Stream> {
        match self {
            Link::Usb(provider) => {
                let device = provider.connect(port).await?;
                device.get_socket().context("no socket")
            }
            Link::Wifi { handle, .. } => Ok(Box::new(handle.clone().connect(port).await?)),
        }
    }

    async fn log(&self) -> Result<SyslogRelayClient> {
        self.clone().syslog().await
    }
}

/// TLS over `stream`, with the keys of `record`.
pub async fn secure(stream: Stream, record: &PairingFile) -> Result<Stream> {
    let mut device = Idevice::new(stream, "compote");
    device.start_session(record, false).await?;
    device.get_socket().context("no socket")
}

struct Forward {
    watch_port: u16,
    /// The connection that asked for the forward.
    _asked_on: Option<Wire>,
}

pub struct Relay<'a, P> {
    pub phone: &'a P,
    pub waits: Waits,
    forwards: Vec<Forward>,
    /// The ports that may be forwarded. Locked: one compote at a time uses the watch.
    noted: File,
}

/// Whether an earlier compote may have left ports forwarded on the iPhone `udid`.
pub fn left(config: &Path, udid: &str) -> bool {
    std::fs::metadata(store::watch_forwards_path(config, udid)).is_ok_and(|file| file.len() > 0)
}

impl<'a, P: Phone> Relay<'a, P> {
    /// The relay of the iPhone `udid`. Stops first what an earlier compote left forwarded.
    pub async fn open(phone: &'a P, config: &Path, udid: &str, waits: Waits) -> Result<Self> {
        let mut noted = store::open_watch_forwards(config, udid)?;
        match noted.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                bail!("another compote is using the Apple Watch: wait for it to end")
            }
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        let mut text = String::new();
        noted.read_to_string(&mut text)?;
        let mut relay = Relay {
            phone,
            waits,
            forwards: Vec::new(),
            noted,
        };
        for watch_port in text.lines().filter_map(|line| line.parse().ok()) {
            relay.forwards.push(Forward {
                watch_port,
                _asked_on: None,
            });
        }
        // A refusal settles it too: the iPhone answers, and may have dropped them long ago.
        let mut kept = Vec::new();
        while let Some(forward) = relay.forwards.pop() {
            match relay.stop(forward.watch_port).await {
                Err(error) if error.is::<Broken>() => kept.push(forward),
                _ => {}
            }
        }
        relay.forwards = kept;
        relay.note()?;
        Ok(relay)
    }

    fn note(&mut self) -> Result<()> {
        let ports: String = self
            .forwards
            .iter()
            .map(|forward| format!("{}\n", forward.watch_port))
            .collect();
        self.noted.set_len(0)?;
        self.noted.rewind()?;
        self.noted.write_all(ports.as_bytes())?;
        self.noted
            .sync_data()
            .context("noting the forwarded ports")?;
        Ok(())
    }

    async fn companion(&self) -> Result<Wire> {
        let stream = within(self.waits.read, self.phone.companion())
            .await
            .context("connecting to the iPhone's companion proxy")?;
        Ok(Wire::new(stream, self.waits.read))
    }

    /// The UDIDs of the watches paired with the iPhone.
    pub async fn watches(&self) -> Result<Vec<String>> {
        let request = dict([("Command", "GetDeviceRegistry".into())]);
        let mut companion = self.companion().await?;
        let answer = companion.ask("listing the watches", &request).await?;
        let watches = answer.get("PairedDevicesArray").and_then(|w| w.as_array());
        Ok(watches
            .into_iter()
            .flatten()
            .filter_map(|udid| udid.as_string().map(str::to_string))
            .collect())
    }

    /// Forwards `watch_port` and connects to it, once.
    pub async fn forward(&mut self, watch_port: u16) -> Result<Stream> {
        let mut companion = self.companion().await?;
        // Noted before it is asked for: a command cut short while it waits still stops it.
        self.forwards.push(Forward {
            watch_port,
            _asked_on: None,
        });
        self.note()?;
        let request = dict([
            ("Command", "StartForwardingServicePort".into()),
            ("GizmoRemotePortNumber", watch_port.into()),
            ("IsServiceLowPriority", false.into()),
            ("PreferWifi", false.into()),
        ]);
        let answer = companion.ask("reaching the watch", &request).await?;
        if let Some(forward) = self.forwards.last_mut() {
            forward._asked_on = Some(companion);
        }
        let port = port(&answer, "CompanionProxyServicePort")?;
        sleep(self.waits.settle).await;
        within(self.waits.read, self.phone.connect(port))
            .await
            .context("connecting to the watch")
    }

    async fn stop(&self, watch_port: u16) -> Result<()> {
        let request = dict([
            ("Command", "StopForwardingServicePort".into()),
            ("GizmoRemotePortNumber", watch_port.into()),
        ]);
        let asked = async {
            let mut companion = self.companion().await?;
            companion.ask("leaving the watch", &request).await
        };
        match tokio::time::timeout(self.waits.stop, asked).await {
            Ok(answer) => answer.map(drop),
            Err(_) => Err(Broken::Silent(self.waits.stop).into()),
        }
    }

    /// Stops every forward. Fails if one may still be open: it stays noted.
    pub async fn close(&mut self) -> Result<()> {
        let mut kept = Vec::new();
        let mut failed = None;
        while let Some(forward) = self.forwards.pop() {
            if let Err(error) = self.stop(forward.watch_port).await {
                failed = Some(error);
                kept.push(forward);
            }
        }
        self.forwards = kept;
        self.note()?;
        failed.map_or(Ok(()), Err)
    }
}
