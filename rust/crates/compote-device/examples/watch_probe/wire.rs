//! One connection: length-prefixed XML plists, each read and write with a time-out.

use std::{fmt, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use compote_device::idevice::ReadWrite;
use plist::{Dictionary, Value};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

use crate::mask::{Out, show};

pub type Stream = Box<dyn ReadWrite>;

/// No answer the probe reads is near this.
const LARGEST_ANSWER: u32 = 16 << 20;

/// The device answered, and the answer is no.
#[derive(Debug)]
pub struct Refused {
    pub request: String,
    pub error: String,
    pub detail: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} was refused: {}", self.request, self.error)?;
        if !self.detail.is_empty() {
            write!(f, " ({})", self.detail)?;
        }
        Ok(())
    }
}

impl std::error::Error for Refused {}

/// The name of the refusal, when `error` is one.
pub fn refusal(error: &anyhow::Error) -> Option<&str> {
    error
        .downcast_ref::<Refused>()
        .map(|refused| refused.error.as_str())
}

pub struct Wire {
    pub stream: Stream,
    /// The longest one read or write may take.
    pub wait: Duration,
}

impl Wire {
    pub fn new(stream: Stream, wait: Duration) -> Self {
        Wire { stream, wait }
    }

    pub async fn write(&mut self, bytes: &[u8]) -> Result<()> {
        timeout(self.wait, async {
            self.stream.write_all(bytes).await?;
            self.stream.flush().await
        })
        .await
        .map_err(|_| anyhow!("time-out: the device takes no data"))?
        .context("the connection broke while sending")
    }

    pub async fn send(&mut self, request: &Dictionary) -> Result<()> {
        let mut body = Vec::new();
        plist::to_writer_xml(&mut body, request)?;
        let mut frame = u32::try_from(body.len())?.to_be_bytes().to_vec();
        frame.extend(body);
        self.write(&frame).await
    }

    pub async fn read(&mut self) -> Result<Dictionary> {
        let body = timeout(self.wait, async {
            let mut length = [0; 4];
            self.stream.read_exact(&mut length).await?;
            let length = u32::from_be_bytes(length);
            if length > LARGEST_ANSWER {
                return Err(std::io::Error::other(format!(
                    "an answer of {length} bytes"
                )));
            }
            let mut body = vec![0; length as usize];
            self.stream.read_exact(&mut body).await?;
            Ok(body)
        })
        .await
        .map_err(|_| anyhow!("time-out: no answer in {:?}", self.wait))?
        .context("the device closed the connection without an answer")?;
        plist::from_bytes(&body).context("the answer is not a plist")
    }

    /// Reads one answer to `request`, prints it, and fails if it is a refusal.
    pub async fn answer(&mut self, out: &Out, request: &str) -> Result<Dictionary> {
        let answer = self.read().await.with_context(|| request.to_string())?;
        out.say(&format!("<- {}", show(&answer)));
        refuse_errors(request, &answer)?;
        Ok(answer)
    }

    /// Sends `fields`, printed as `request`, and reads one answer.
    pub async fn ask(
        &mut self,
        out: &Out,
        request: &str,
        fields: &Dictionary,
    ) -> Result<Dictionary> {
        out.say(&format!("-> {request}"));
        self.send(fields)
            .await
            .with_context(|| request.to_string())?;
        self.answer(out, request).await
    }
}

pub fn refuse_errors(request: &str, answer: &Dictionary) -> Result<()> {
    let Some(error) = answer.get("Error") else {
        return Ok(());
    };
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        Value::Integer(number) => number.to_string(),
        other => format!("{other:?}"),
    };
    let detail: Vec<String> = ["ErrorString", "ErrorDescription", "ErrorDetail"]
        .iter()
        .filter_map(|key| answer.get(key).map(text))
        .collect();
    bail!(Refused {
        request: request.to_string(),
        error: text(error),
        detail: detail.join("; "),
    })
}

/// A plist dictionary from its fields.
pub fn dict<const N: usize>(fields: [(&str, Value); N]) -> Dictionary {
    fields
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}
