//! Restarting and switching off a device, through diagnostics_relay: over lockdown on USB,
//! and through its shim in the tunnel over Wi-Fi. Neither needs the developer disk image.

use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use idevice::{
    IdeviceError, IdeviceService, RsdService, diagnostics_relay::DiagnosticsRelayClient,
};

use crate::Link;

/// How long the device gets to open the service and confirm.
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Restart,
    Shutdown,
}

impl PowerAction {
    fn doing(self) -> &'static str {
        match self {
            PowerAction::Restart => "restarting the device",
            PowerAction::Shutdown => "shutting down the device",
        }
    }
}

impl Link {
    /// Restarts or switches off the device; returns once it has accepted.
    pub async fn power(&mut self, action: PowerAction) -> Result<()> {
        let work = async {
            let mut relay = match self {
                Link::Usb(provider) => DiagnosticsRelayClient::connect(provider).await,
                Link::Wifi { handle, handshake } => {
                    DiagnosticsRelayClient::connect_rsd(handle, handshake).await
                }
            }
            .context("can't reach the device's diagnostics service")?;
            request(&mut relay, action).await
        };
        tokio::time::timeout(TIMEOUT, work)
            .await
            .unwrap_or_else(|_| {
                Err(anyhow!(
                    "the device didn't answer within {} seconds",
                    TIMEOUT.as_secs()
                ))
            })
            .context(action.doing())
    }
}

async fn request(relay: &mut DiagnosticsRelayClient, action: PowerAction) -> Result<()> {
    let answer = match action {
        PowerAction::Restart => relay.restart().await,
        PowerAction::Shutdown => relay.shutdown().await,
    };
    answer.map_err(|error| match error {
        // It may have gone down before its answer got through: don't claim either way.
        IdeviceError::Socket(error) => anyhow!(
            "the connection closed before the device confirmed ({error}); look at the device to see whether it obeyed"
        ),
        error => error.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

    fn relay() -> (DiagnosticsRelayClient, DuplexStream) {
        let (ours, theirs) = tokio::io::duplex(4096);
        let idevice = idevice::Idevice::new(Box::new(ours), "test");
        (DiagnosticsRelayClient::new(idevice), theirs)
    }

    /// Reads one length-prefixed plist and returns its Request.
    async fn read_request(device: &mut DuplexStream) -> String {
        let length = device.read_u32().await.unwrap();
        let mut body = vec![0; length as usize];
        device.read_exact(&mut body).await.unwrap();
        let request: plist::Dictionary = plist::from_bytes(&body).unwrap();
        request["Request"].as_string().unwrap().to_owned()
    }

    async fn answer(device: &mut DuplexStream, status: &str) {
        let mut answer = plist::Dictionary::new();
        answer.insert("Status".into(), status.into());
        let mut body = Vec::new();
        plist::to_writer_xml(&mut body, &answer).unwrap();
        device.write_u32(body.len() as u32).await.unwrap();
        device.write_all(&body).await.unwrap();
    }

    #[tokio::test]
    async fn each_action_sends_its_own_request() {
        for (action, expected) in [
            (PowerAction::Restart, "Restart"),
            (PowerAction::Shutdown, "Shutdown"),
        ] {
            let (mut client, mut device) = relay();
            let (result, sent) = tokio::join!(request(&mut client, action), async {
                let sent = read_request(&mut device).await;
                answer(&mut device, "Success").await;
                sent
            });
            result.unwrap();
            assert_eq!(sent, expected);
        }
    }

    #[tokio::test]
    async fn a_refusal_is_an_error() {
        let (mut client, mut device) = relay();
        let (result, _) = tokio::join!(request(&mut client, PowerAction::Shutdown), async {
            read_request(&mut device).await;
            answer(&mut device, "Failure").await;
        });
        let message = format!("{:#}", result.unwrap_err());
        assert!(message.contains("Shutdown"), "{message}");
    }

    #[tokio::test]
    async fn a_connection_lost_before_the_answer_is_not_a_success() {
        let (mut client, mut device) = relay();
        let (result, _) = tokio::join!(request(&mut client, PowerAction::Restart), async move {
            read_request(&mut device).await;
            drop(device);
        });
        let message = result.unwrap_err().to_string();
        assert!(message.contains("before the device confirmed"), "{message}");
    }
}
