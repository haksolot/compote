//! What the sender and the receiver share.

use std::{io, time::Duration};

use tokio::time::{Instant, timeout, timeout_at};

use crate::Error;

/// For TLS to be set up.
pub const HANDSHAKE: Duration = Duration::from_secs(10);
/// For a whole message, or an answer that no user has to give, to pass.
pub const MESSAGE: Duration = Duration::from_secs(10);
/// How long files may stay without moving, by [`PROGRESS`] bytes at least.
pub const STALL: Duration = Duration::from_secs(30);
/// Less than any radio carries: a peer that sends byte by byte does not count as moving.
const PROGRESS: usize = 32 << 10;
/// To part from the other device once all is said.
pub const PARTING: Duration = Duration::from_secs(2);

/// What this device says of itself. Anyone near can read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    /// Such as `MacBookPro18,1`. The other device picks an icon from it.
    pub model: String,
    /// The name of its mDNS service: 12 hexadecimal digits, by chance.
    pub id: String,
}

/// How a transfer failed, on either side.
#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error("the transfer was refused")]
    Refused,
    #[error("no one answered the request in time")]
    NoAnswer,
    #[error("there are too many connections already")]
    Busy,
    #[error("files were sent that no one had accepted")]
    NotAccepted,
    #[error("the other device closed the connection before the end")]
    Closed,
    #[error("the other device stopped, or was too slow")]
    Stalled,
    #[error("TLS failed: {0}")]
    Tls(io::Error),
    #[error("the connection failed: {0}")]
    Connection(io::Error),
    #[error("the other device does not follow the protocol: {0}")]
    Protocol(&'static str),
    #[error("the other device sent files in a form that is not known")]
    UnknownForm,
    #[error("the other device answered {path} with status {code}")]
    Status { path: &'static str, code: u16 },
    /// A message, or the files themselves. [`Error::Io`] is about files on this computer.
    #[error(transparent)]
    Content(#[from] Error),
}

pub async fn within<T>(
    delay: Duration,
    work: impl Future<Output = Result<T, TransferError>>,
) -> Result<T, TransferError> {
    timeout(delay, work)
        .await
        .unwrap_or(Err(TransferError::Stalled))
}

/// Watches that files keep coming.
pub struct Pace {
    until: Instant,
    moved: usize,
}

impl Pace {
    pub fn start() -> Self {
        Self {
            until: Instant::now() + STALL,
            moved: 0,
        }
    }

    pub async fn keep<T>(
        &self,
        work: impl Future<Output = Result<T, TransferError>>,
    ) -> Result<T, TransferError> {
        timeout_at(self.until, work)
            .await
            .unwrap_or(Err(TransferError::Stalled))
    }

    pub fn moved(&mut self, bytes: usize) {
        self.moved += bytes;
        if self.moved >= PROGRESS {
            *self = Self::start();
        }
    }

    /// Does not count time that was lost here.
    pub fn excuse(&mut self, lost: Duration) {
        self.until += lost;
    }
}

/// Runs what reads or writes files out of the way of the connections.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(error) => match error.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(cancelled) => Err(Error::Io(cancelled.into())),
        },
    }
}
