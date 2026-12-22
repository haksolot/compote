//! What compote and the companion app say to each other: messages of a 16-byte header and a
//! payload, integers big-endian.
//!
//! | bytes | |
//! |---|---|
//! | 0 | kind |
//! | 1 | flags: bit 0, a video frame that decodes by itself |
//! | 2-3 | zero |
//! | 4-7 | length of the payload |
//! | 8-15 | time on the sender's clock, in nanoseconds |
//!
//! Hello, Proof, Start and Event carry JSON. The time is when the first sample or the frame was
//! captured for Video and Audio, when the message was written for Ping, Pong and Play, and when
//! the sound started to be heard for Played.

use anyhow::{Context, Result, bail};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const PROTOCOL: u64 = 1;
/// A keyframe is far below this; more means that the stream is out of step.
const MAX_PAYLOAD: u32 = 16 << 20;
pub const KEYFRAME: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// Both ways: `protocol`, `nonce`, and from the app `proof`.
    Hello = 1,
    /// To the app: `proof`.
    Proof = 2,
    /// To the app: what to capture and play.
    Start = 3,
    /// To the app, empty.
    Ping = 4,
    /// To the app: PCM to play.
    Play = 5,
    /// An H.264 frame in Annex B, keyframes with their parameter sets.
    Video = 0x81,
    /// PCM from the microphone.
    Audio = 0x82,
    /// The Ping's time, then when it was received.
    Pong = 0x83,
    /// The Play's time.
    Played = 0x84,
    /// JSON with an `event`.
    Event = 0x85,
}

impl Kind {
    fn from(byte: u8) -> Option<Self> {
        use Kind::*;
        [
            Hello, Proof, Start, Ping, Play, Video, Audio, Pong, Played, Event,
        ]
        .into_iter()
        .find(|k| *k as u8 == byte)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub kind: Kind,
    pub flags: u8,
    pub time: u64,
    pub payload: Vec<u8>,
}

impl Message {
    pub fn new(kind: Kind, time: u64, payload: Vec<u8>) -> Self {
        Self {
            kind,
            flags: 0,
            time,
            payload,
        }
    }

    pub fn json(kind: Kind, time: u64, value: serde_json::Value) -> Self {
        Self::new(kind, time, value.to_string().into_bytes())
    }

    pub fn parse_json(&self) -> Result<serde_json::Value> {
        serde_json::from_slice(&self.payload)
            .with_context(|| format!("the companion app sent a broken {:?}", self.kind))
    }

    /// The `index`th 64-bit integer of the payload.
    pub fn integer(&self, index: usize) -> Result<u64> {
        let bytes = self.payload.get(index * 8..index * 8 + 8);
        let bytes = bytes.with_context(|| format!("{:?} is too short", self.kind))?;
        Ok(u64::from_be_bytes(bytes.try_into().expect("8 bytes")))
    }

    pub async fn write(&self, to: &mut (impl AsyncWrite + Unpin)) -> std::io::Result<()> {
        let mut bytes = Vec::with_capacity(16 + self.payload.len());
        bytes.extend([self.kind as u8, self.flags, 0, 0]);
        bytes.extend((self.payload.len() as u32).to_be_bytes());
        bytes.extend(self.time.to_be_bytes());
        bytes.extend(&self.payload);
        to.write_all(&bytes).await?;
        to.flush().await
    }

    /// The next message, or None when the connection ended between two.
    pub async fn read(from: &mut (impl AsyncRead + Unpin)) -> Result<Option<Self>> {
        let mut header = [0; 16];
        if from.read(&mut header[..1]).await? == 0 {
            return Ok(None);
        }
        from.read_exact(&mut header[1..]).await?;
        let length = u32::from_be_bytes(header[4..8].try_into().expect("4 bytes"));
        let Some(kind) = Kind::from(header[0]).filter(|_| length <= MAX_PAYLOAD) else {
            bail!("this is not the companion app's protocol: {header:02x?}");
        };
        let mut payload = vec![0; length as usize];
        from.read_exact(&mut payload).await?;
        Ok(Some(Self {
            kind,
            flags: header[1],
            time: u64::from_be_bytes(header[8..].try_into().expect("8 bytes")),
            payload,
        }))
    }
}

/// Which side proves that it holds the token. A proof of one can't be sent back as the other's.
#[derive(Debug, Clone, Copy)]
pub enum Side {
    App,
    Computer,
}

/// HMAC-SHA256 keyed by the token over the side and both nonces, in hexadecimal: the token
/// itself never goes to whoever listens on the port.
fn mac(token: &str, side: Side, computer: &str, app: &str) -> Hmac<Sha256> {
    let side = match side {
        Side::App => "app",
        Side::Computer => "computer",
    };
    let mut mac = Hmac::<Sha256>::new_from_slice(token.as_bytes()).expect("any key length");
    mac.update(format!("{side}:{computer}:{app}").as_bytes());
    mac
}

pub fn proof(token: &str, side: Side, computer: &str, app: &str) -> String {
    let bytes = mac(token, side, computer, app).finalize().into_bytes();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// In constant time.
pub fn proves(proof: &str, token: &str, side: Side, computer: &str, app: &str) -> bool {
    let bytes: Option<Vec<u8>> = (0..proof.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(proof.get(i..i + 2)?, 16).ok())
        .collect();
    bytes.is_some_and(|b| mac(token, side, computer, app).verify_slice(&b).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_message_is_read_as_it_was_written() {
        let message = Message {
            kind: Kind::Video,
            flags: KEYFRAME,
            time: 0x0102_0304_0506_0708,
            payload: vec![9, 8, 7],
        };
        let mut bytes = Vec::new();
        message.write(&mut bytes).await.unwrap();
        // The app's Wire.swift writes the same bytes.
        assert_eq!(
            bytes,
            [0x81, 1, 0, 0, 0, 0, 0, 3, 1, 2, 3, 4, 5, 6, 7, 8, 9, 8, 7]
        );
        let mut from = bytes.as_slice();
        assert_eq!(Message::read(&mut from).await.unwrap(), Some(message));
        assert_eq!(Message::read(&mut from).await.unwrap(), None);
    }

    #[tokio::test]
    async fn another_protocol_is_refused() {
        let mut from = b"HTTP/1.1 400 Bad Request".as_slice();
        assert!(Message::read(&mut from).await.is_err());
        // Cut in the middle of a header.
        assert!(Message::read(&mut [1u8, 0].as_slice()).await.is_err());
    }

    #[test]
    fn a_proof_is_good_for_one_side_one_token_and_one_connection() {
        let good = proof("token", Side::App, "a", "b");
        assert_eq!(
            good,
            // printf 'app:a:b' | openssl dgst -sha256 -hmac token
            "0b230523cd6f774754e2269d5b73fe3bd5534a7753c95c362ba1f9fe8750c337"
        );
        assert!(proves(&good, "token", Side::App, "a", "b"));
        assert!(!proves(&good, "token", Side::Computer, "a", "b"));
        assert!(!proves(&good, "other", Side::App, "a", "b"));
        assert!(!proves(&good, "token", Side::App, "a", "c"));
        for broken in ["", "0", "zz", "é0", &good[2..]] {
            assert!(!proves(broken, "token", Side::App, "a", "b"), "{broken}");
        }
    }
}
