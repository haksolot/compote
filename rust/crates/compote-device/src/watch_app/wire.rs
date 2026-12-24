//! One connection to the iPhone or the watch: length-prefixed XML plists, each read and write
//! with a time-out.

use std::{fmt, time::Duration};

use anyhow::{Context, Result, bail};
use idevice::ReadWrite;
use plist::{Dictionary, Value};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

pub type Stream = Box<dyn ReadWrite>;

/// No answer read here is near this.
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
            write!(f, " ({})", shorten(&self.detail))?;
        }
        Ok(())
    }
}

impl std::error::Error for Refused {}

/// The device didn't answer.
#[derive(Debug)]
pub enum Broken {
    /// In time.
    Silent(Duration),
    /// It closed the connection, or can't be reached.
    Closed(String),
}

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Broken::Silent(wait) => write!(f, "no answer in {} s", wait.as_secs()),
            Broken::Closed(why) => write!(f, "the connection was closed: {why}"),
        }
    }
}

impl std::error::Error for Broken {}

/// The name of the refusal, when `error` is one.
pub fn refusal(error: &anyhow::Error) -> Option<&str> {
    error
        .downcast_ref::<Refused>()
        .map(|refused| refused.error.as_str())
}

/// `work` within `wait`, its failure being one of the connection.
pub async fn within<T, E: fmt::Display>(
    wait: Duration,
    work: impl Future<Output = Result<T, E>>,
) -> Result<T, Broken> {
    match timeout(wait, work).await {
        Ok(Ok(done)) => Ok(done),
        Ok(Err(error)) => Err(Broken::Closed(format!("{error:#}"))),
        Err(_) => Err(Broken::Silent(wait)),
    }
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

    pub async fn write(&mut self, bytes: &[u8]) -> Result<(), Broken> {
        within(self.wait, async {
            self.stream.write_all(bytes).await?;
            self.stream.flush().await
        })
        .await
    }

    pub async fn send(&mut self, request: &Dictionary) -> Result<()> {
        let mut body = Vec::new();
        plist::to_writer_xml(&mut body, request)?;
        let mut frame = u32::try_from(body.len())?.to_be_bytes().to_vec();
        frame.extend(body);
        Ok(self.write(&frame).await?)
    }

    async fn read(&mut self) -> Result<Dictionary> {
        let body = within(self.wait, async {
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
        .await?;
        plist::from_bytes(&body).context("the answer is not a plist")
    }

    /// Reads one answer to `request`, and fails if it is a refusal.
    pub async fn answer(&mut self, request: &str) -> Result<Dictionary> {
        let answer = self.read().await.with_context(|| request.to_string())?;
        refuse_errors(request, &answer)?;
        Ok(answer)
    }

    /// Sends `fields`, named `request` in errors, and reads one answer.
    pub async fn ask(&mut self, request: &str, fields: &Dictionary) -> Result<Dictionary> {
        self.send(fields)
            .await
            .with_context(|| request.to_string())?;
        self.answer(request).await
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

/// The port an answer gives under `key`.
pub fn port(answer: &Dictionary, key: &str) -> Result<u16> {
    answer
        .get(key)
        .and_then(|port| port.as_unsigned_integer())
        .and_then(|port| u16::try_from(port).ok())
        .with_context(|| format!("the answer holds no {key}"))
}

pub fn is_true(answer: &Dictionary, key: &str) -> bool {
    answer.get(key).and_then(|yes| yes.as_boolean()) == Some(true)
}

/// Apple's description of an error, down to what a person can use: of a chain of errors, the
/// first and the one under all the others, each as its domain, its code and its sentence.
fn shorten(detail: &str) -> String {
    const LONGEST: usize = 300;
    let mut parts = detail.split("Error Domain=");
    let before = parts.next().unwrap_or_default();
    let errors: Vec<String> = parts
        .filter_map(|error| {
            let (domain, rest) = error.split_once(" Code=")?;
            let (code, rest) = rest.split_once(' ')?;
            let text = rest.split("UserInfo=").next()?;
            Some(format!(
                "{domain} {code}: {}",
                text.trim().trim_matches('"')
            ))
        })
        .collect();
    let mut short = match errors.as_slice() {
        [] => detail.to_string(),
        [one] => format!("{before}{one}"),
        [first, .., last] => format!("{before}{first}; {last}"),
    };
    if let Some((end, _)) = short.char_indices().nth(LONGEST) {
        short.truncate(end);
        short.push('\u{2026}');
    }
    short
}

/// A plist dictionary from its fields.
pub fn dict<const N: usize>(fields: [(&str, Value); N]) -> Dictionary {
    fields
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_s_errors_are_shortened() {
        let one =
            r#"Error Domain=IXErrorDomain Code=48 "Held (pid 3)." UserInfo={Line=4, Text=Held}"#;
        assert_eq!(shorten(one), "IXErrorDomain 48: Held (pid 3).");
        let chain = r#"Error Domain=A Code=17 "Got error" UserInfo={NSUnderlyingError=0x7d {Error Domain=B Code=-2 "Uninstalled" UserInfo={Line=1}}}"#;
        assert_eq!(shorten(chain), "A 17: Got error; B -2: Uninstalled");
        let led = r#"Failed: Error Domain=A Code=1 "No" UserInfo={}"#;
        assert_eq!(shorten(led), "Failed: A 1: No");
        assert_eq!(shorten("A plain sentence."), "A plain sentence.");
        let long = shorten(&"\u{e9}".repeat(5000));
        assert_eq!(long.chars().count(), 301);
        assert!(long.ends_with('\u{2026}'));
    }
}
