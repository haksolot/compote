//! Prototype: the camera, microphone and speaker of an iPhone, through compote's companion
//! app (`examples/companion`), which listens on a loopback port of the device that compote
//! reaches over USB. Nothing is decoded here (ADR-58e9): frames are H.264 as the device
//! encoded them, sound is PCM.

pub mod clock;
pub mod session;
pub mod wav;
pub mod wire;

use std::time::Duration;

use anyhow::{Context, Result, bail};
use idevice::{ReadWrite, provider::IdeviceProvider};

use crate::Link;

/// The port the app listens on, unless told otherwise.
pub const PORT: u16 = 27420;
/// How long the app gets to start listening once launched.
const START_TIMEOUT: Duration = Duration::from_secs(10);

/// A secret for one launch of the app: 244 random bits, in hexadecimal.
pub fn new_token() -> String {
    let half = || uuid::Uuid::new_v4().simple().to_string();
    half() + &half()
}

/// The arguments that make the app listen on `port` for whoever holds `token`.
pub fn launch_arguments(token: &str, port: u16) -> Vec<String> {
    [
        "--compote-token",
        token,
        "--compote-port",
        &port.to_string(),
    ]
    .map(str::to_owned)
    .into()
}

/// Connects to the app on `port` over USB, waiting for it to listen.
pub async fn connect(link: &Link, port: u16) -> Result<Box<dyn ReadWrite>> {
    let Link::Usb(provider) = link else {
        bail!("the companion app is only reached over USB: it listens on the device's loopback");
    };
    let deadline = tokio::time::Instant::now() + START_TIMEOUT;
    loop {
        match provider.connect(port).await {
            Ok(device) => return device.get_socket().context("the connection has no socket"),
            Err(error) if tokio::time::Instant::now() > deadline => {
                return Err(error).with_context(|| {
                    format!("the companion app doesn't listen on port {port} of the device")
                });
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}
