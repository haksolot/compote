//! Reaching the watch: the iPhone's companion_proxy forwards a port of the watch to a port of
//! the iPhone. Every forward that was asked for is stopped by [`Relay::close`].
//!
//! The order of the requests and the pause before connecting follow isideload's
//! `watch_install.rs` (pull request 22, MIT, (c) nab138 and contributors) and Apparition's
//! `watch.rs` (MIT), which keeps the asking connection open for as long as the forward is used.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use compote_device::{
    idevice::{Idevice, pairing_file::PairingFile, provider::IdeviceProvider},
    lockdown_session,
    usb::UsbProvider,
};
use tokio::time::{sleep, timeout};

use crate::{
    mask::Out,
    wire::{Stream, Wire, dict},
};

const COMPANION: &str = "com.apple.companion_proxy";

/// How long things may take.
#[derive(Clone, Copy)]
pub struct Waits {
    /// One read or write.
    pub read: Duration,
    /// One read while the watch installs or removes an app.
    pub slow_read: Duration,
    /// A whole step.
    pub step: Duration,
    /// The whole `pair` or `install` step.
    pub long_step: Duration,
    /// Between a forward's answer and the only connection to it: the port opens a little late.
    pub settle: Duration,
    /// Between two looks at the person's answer to the watch's Trust prompt.
    pub prompt: Duration,
    /// Stopping one forward.
    pub stop: Duration,
}

pub const WAITS: Waits = Waits {
    read: Duration::from_secs(10),
    slow_read: Duration::from_secs(60),
    step: Duration::from_secs(20),
    long_step: Duration::from_secs(90),
    settle: Duration::from_secs(1),
    prompt: Duration::from_secs(2),
    stop: Duration::from_secs(5),
};

/// The iPhone, as far as the relay needs it.
#[allow(async_fn_in_trait)]
pub trait Phone {
    /// A new connection to the companion proxy, which answers one command per connection.
    async fn companion(&self) -> Result<Stream>;
    /// A connection to one of the iPhone's ports.
    async fn connect(&self, port: u16) -> Result<Stream>;
}

/// An iPhone on USB that already trusts this computer.
pub struct UsbPhone(pub UsbProvider);

impl Phone for UsbPhone {
    async fn companion(&self) -> Result<Stream> {
        let mut lockdown = lockdown_session(&self.0).await?;
        let (port, tls) = lockdown.start_service(COMPANION).await?;
        let stream = self.connect(port).await?;
        if tls {
            return secure(stream, &self.0.get_pairing_file().await?).await;
        }
        Ok(stream)
    }

    async fn connect(&self, port: u16) -> Result<Stream> {
        self.0
            .connect(port)
            .await?
            .get_socket()
            .context("no socket")
    }
}

/// TLS over `stream`, with the keys of `record`.
pub async fn secure(stream: Stream, record: &PairingFile) -> Result<Stream> {
    let mut device = Idevice::new(stream, "compote-probe");
    device.start_session(record, false).await?;
    device.get_socket().context("no socket")
}

struct Forward {
    watch_port: u16,
    /// The connection that asked for the forward.
    _asked_on: Option<Wire>,
}

pub struct Relay<P> {
    pub phone: P,
    pub out: Out,
    pub waits: Waits,
    forwards: Vec<Forward>,
}

impl<P: Phone> Relay<P> {
    pub fn new(phone: P, out: Out, waits: Waits) -> Self {
        Relay {
            phone,
            out,
            waits,
            forwards: Vec::new(),
        }
    }

    async fn companion(&self) -> Result<Wire> {
        let stream = timeout(self.waits.read, self.phone.companion())
            .await
            .map_err(|_| anyhow!("time-out: the iPhone's companion proxy doesn't answer"))?
            .context("connecting to the iPhone's companion proxy")?;
        Ok(Wire::new(stream, self.waits.read))
    }

    /// The UDID of the only paired watch. A forward can't name its watch, so any other number
    /// of watches is refused.
    pub async fn only_watch(&self) -> Result<String> {
        let request = dict([("Command", "GetDeviceRegistry".into())]);
        let answer = self
            .companion()
            .await?
            .ask(&self.out, "GetDeviceRegistry (iPhone)", &request)
            .await?;
        let watches: Vec<&str> = answer
            .get("PairedDevicesArray")
            .and_then(|list| list.as_array())
            .context("the iPhone's answer lists no watch")?
            .iter()
            .filter_map(|udid| udid.as_string())
            .collect();
        match watches[..] {
            [udid] => {
                self.out.hide(udid);
                Ok(udid.to_string())
            }
            _ => bail!(
                "{} watches are paired with the iPhone, not one",
                watches.len()
            ),
        }
    }

    /// Forwards `watch_port` and connects to it, once.
    pub async fn forward(&mut self, watch_port: u16) -> Result<Stream> {
        let mut companion = self.companion().await?;
        // Noted before it is asked for: a step cut short while it waits still stops it.
        self.forwards.push(Forward {
            watch_port,
            _asked_on: None,
        });
        let request = dict([
            ("Command", "StartForwardingServicePort".into()),
            ("GizmoRemotePortNumber", watch_port.into()),
            ("IsServiceLowPriority", false.into()),
            ("PreferWifi", false.into()),
        ]);
        let name = format!("StartForwardingServicePort {watch_port} (iPhone)");
        let answer = companion.ask(&self.out, &name, &request).await?;
        if let Some(forward) = self.forwards.last_mut() {
            forward._asked_on = Some(companion);
        }
        let port = answer
            .get("CompanionProxyServicePort")
            .and_then(|port| port.as_unsigned_integer())
            .and_then(|port| u16::try_from(port).ok())
            .context("the iPhone's answer holds no port")?;
        sleep(self.waits.settle).await;
        timeout(self.waits.read, self.phone.connect(port))
            .await
            .map_err(|_| anyhow!("time-out: connecting to the forwarded port {watch_port}"))?
            .with_context(|| format!("connecting to the forwarded port {watch_port}"))
    }

    /// Stops every forward. Fails if one may still be open.
    pub async fn close(&mut self) -> Result<()> {
        let mut left = Vec::new();
        while let Some(forward) = self.forwards.pop() {
            let port = forward.watch_port;
            let stopped = timeout(self.waits.stop, async {
                let request = dict([
                    ("Command", "StopForwardingServicePort".into()),
                    ("GizmoRemotePortNumber", port.into()),
                ]);
                let name = format!("StopForwardingServicePort {port} (iPhone)");
                self.companion()
                    .await?
                    .ask(&self.out, &name, &request)
                    .await
            })
            .await
            .unwrap_or_else(|_| Err(anyhow!("time-out")));
            if let Err(error) = stopped {
                self.out.say(&format!("stopping port {port}: {error:#}"));
                left.push(port.to_string());
            }
        }
        if !left.is_empty() {
            bail!(
                "the iPhone didn't confirm that it stopped forwarding {}: unplug it to end that",
                left.join(", ")
            );
        }
        Ok(())
    }
}
