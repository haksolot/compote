//! The receiving side.

use std::{
    collections::HashMap,
    io,
    net::IpAddr,
    path::PathBuf,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf},
    time::{Instant, timeout},
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

use crate::{
    AskFile, AskForm, AskRequest, AskResponse, Compression, Device, DiscoverRequest,
    DiscoverResponse, Error, Limits, Offer, TransferError, Upload, bplist, cpio,
    http::{self, Reader, Request},
    tls,
    transfer::{HANDSHAKE, MESSAGE, PARTING, Pace, STALL, blocking, within},
};

/// For the user to answer. Senders wait about 45 s, and should be told before that.
const ANSWER: Duration = Duration::from_secs(30);
/// Connections at once: each may hold a message of a few MB in memory.
const MAX_CONNECTIONS: usize = 16;
const MAX_PER_PEER: usize = 4;

/// The user's answer to an [`AskRequest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Refuse,
    /// `into` is the directory where files go, and `limits` what they may take. Links need
    /// neither.
    Accept {
        into: PathBuf,
        limits: Limits,
    },
}

/// What a connection brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Received {
    /// The sender only looked who is here.
    Nothing,
    /// Where the files and folders are.
    Files(Vec<PathBuf>),
    /// Not to be opened unasked.
    Links(Vec<String>),
}

/// Receives from anyone near, over any stream.
///
/// TLS hides a transfer from the others near, but does not say who sends it: senders are not
/// asked for a certificate, and the names in an [`AskRequest`] are only what they call
/// themselves. Show them as such.
pub struct Receiver {
    device: Device,
    acceptor: TlsAcceptor,
    places: Places,
}

/// How many connections each peer has.
#[derive(Default)]
struct Places(Mutex<HashMap<IpAddr, usize>>);

struct Place<'a> {
    places: &'a Places,
    peer: IpAddr,
}

struct Connection<'a, S> {
    device: &'a Device,
    reader: Reader<ReadHalf<TlsStream<S>>>,
    writer: WriteHalf<TlsStream<S>>,
}

impl Receiver {
    /// The certificate is new each time, and its key stays in memory.
    pub fn new(device: Device) -> io::Result<Self> {
        Ok(Self {
            device,
            acceptor: tls::acceptor()?,
            places: Places::default(),
        })
    }

    /// Serves one connection to its end, which brings one transfer at most. Call it for each
    /// connection, at the same time: 16 are served at once, 4 of them from one `peer`, and
    /// the others end with [`TransferError::Busy`].
    ///
    /// Nothing is accepted before `ask` says so. It is called once at most, and dropped, which
    /// is a refusal, after 30 s or when the sender leaves. Several connections can ask at the
    /// same time.
    ///
    /// After an error, or when this is dropped, nothing that was received stays. Each kind of
    /// wait has its limit, and no error on one connection reaches the others.
    pub async fn serve<S, A>(
        &self,
        peer: IpAddr,
        stream: S,
        ask: impl FnOnce(AskRequest) -> A,
    ) -> Result<Received, TransferError>
    where
        S: AsyncRead + AsyncWrite + Unpin,
        A: Future<Output = Answer>,
    {
        let _place = self.places.take(peer).ok_or(TransferError::Busy)?;
        let stream = within(HANDSHAKE, async {
            let stream = self.acceptor.accept(stream).await;
            stream.map_err(TransferError::Tls)
        })
        .await?;
        let (reader, writer) = tokio::io::split(stream);
        let mut connection = Connection {
            device: &self.device,
            reader: Reader::new(reader),
            writer,
        };
        let result = connection.run(ask).await;
        let _ = timeout(PARTING, connection.part(result.as_ref().err())).await;
        result
    }
}

impl Places {
    fn take(&self, peer: IpAddr) -> Option<Place<'_>> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if held.values().sum::<usize>() >= MAX_CONNECTIONS {
            return None;
        }
        let of_peer = held.entry(peer).or_default();
        if *of_peer >= MAX_PER_PEER {
            return None;
        }
        *of_peer += 1;
        Some(Place { places: self, peer })
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        let mut held = self.places.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(of_peer) = held.get_mut(&self.peer) {
            *of_peer -= 1;
            if *of_peer == 0 {
                held.remove(&self.peer);
            }
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<'_, S> {
    async fn run<A: Future<Output = Answer>>(
        &mut self,
        ask: impl FnOnce(AskRequest) -> A,
    ) -> Result<Received, TransferError> {
        let mut request = within(MESSAGE, self.reader.request()).await?;
        if is_post(&request, "/Discover") {
            self.discover(request).await?;
            // A sender may leave this connection open and come back on another.
            request = match within(MESSAGE, self.reader.request()).await {
                Err(TransferError::Closed | TransferError::Stalled) if self.reader.is_empty() => {
                    return Ok(Received::Nothing);
                }
                request => request?,
            };
        }
        if is_post(&request, "/Upload") {
            return Err(TransferError::NotAccepted);
        }
        if !is_post(&request, "/Ask") {
            return Err(UNKNOWN);
        }
        let ask_request = AskRequest::from_bytes(&self.message(request).await?)?;
        let (form, offer) = (ask_request.form.clone(), ask_request.offer.clone());
        let answer = tokio::select! {
            answer = timeout(ANSWER, ask(ask_request)) => {
                answer.map_err(|_| TransferError::NoAnswer)?
            }
            error = self.reader.hung_up() => return Err(error),
        };
        let Answer::Accept { into, limits } = answer else {
            return Err(TransferError::Refused);
        };
        let accepted = AskResponse {
            receiver_computer_name: self.device.name.clone(),
            receiver_model_name: self.device.model.clone(),
        };
        self.answer("200 OK", "", &accepted.to_bytes()).await?;
        match offer {
            Offer::Links(links) => Ok(Received::Links(links)),
            Offer::Files(files) => {
                let request = within(STALL, self.reader.request()).await?;
                let paths = self.upload(request, form, files, into, limits).await?;
                Ok(Received::Files(paths))
            }
        }
    }

    async fn discover(&mut self, request: Request) -> Result<(), TransferError> {
        DiscoverRequest::from_bytes(&self.message(request).await?)?;
        let response = DiscoverResponse {
            status_code: Some(100),
            receiver_computer_name: Some(self.device.name.clone()),
            receiver_model_name: Some(self.device.model.clone()),
            receiver_media_capabilities: Some(br#"{"Version":1}"#.to_vec()),
            receiver_record: None,
        };
        self.answer("200 OK", "", &response.to_bytes()).await
    }

    async fn upload(
        &mut self,
        mut request: Request,
        form: AskForm,
        files: Vec<AskFile>,
        into: PathBuf,
        limits: Limits,
    ) -> Result<Vec<PathBuf>, TransferError> {
        if !is_post(&request, "/Upload") {
            return Err(UNKNOWN);
        }
        if let (AskForm::Current { transfer_id }, Some(id)) = (form, &request.transfer_id)
            && transfer_id != *id
        {
            return Err(TransferError::Protocol("files of another transfer"));
        }
        let compression = request
            .content_type
            .as_deref()
            .and_then(Compression::from_content_type)
            .ok_or(TransferError::UnknownForm)?;
        // What comes out is limited by the upload. This is for what goes in and gives nothing,
        // with room for what compression can add.
        let mut left = limits
            .bytes
            .saturating_add(limits.bytes / 8)
            .saturating_add((u64::from(limits.entries) + 2) * cpio::MAX_OVERHEAD)
            .saturating_add(64 << 10);
        let mut upload = blocking(move || Upload::new(&into, &files, compression, limits)).await?;
        self.go_on(&request).await?;
        let mut pace = Pace::start();
        while let Some(data) = pace.keep(self.reader.data(&mut request.body)).await? {
            pace.moved(data.len());
            left = left.checked_sub(data.len() as u64).ok_or(Error::TooLarge)?;
            let start = Instant::now();
            let is_whole;
            (upload, is_whole) = blocking(move || {
                let is_whole = upload.write(&data)?;
                Ok::<_, Error>((upload, is_whole))
            })
            .await?;
            pace.excuse(start.elapsed());
            if is_whole {
                break;
            }
        }
        let paths = blocking(move || upload.finish()).await?;
        // The files are here, even if the sender is no more there to know it.
        let _ = self.answer("200 OK", "Connection: close\r\n", b"").await;
        Ok(paths)
    }

    /// The body of a `/Discover` or an `/Ask`.
    async fn message(&mut self, request: Request) -> Result<Vec<u8>, TransferError> {
        self.go_on(&request).await?;
        within(MESSAGE, self.reader.whole(request.body, bplist::MAX_BODY)).await
    }

    async fn go_on(&mut self, request: &Request) -> Result<(), TransferError> {
        if request.waits {
            let answer = b"HTTP/1.1 100 Continue\r\n\r\n";
            within(MESSAGE, http::write(&mut self.writer, answer)).await?;
        }
        Ok(())
    }

    async fn answer(
        &mut self,
        status: &str,
        headers: &str,
        body: &[u8],
    ) -> Result<(), TransferError> {
        let length = body.len();
        let mut answer =
            format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n{headers}\r\n").into_bytes();
        answer.extend(body);
        within(MESSAGE, http::write(&mut self.writer, &answer)).await
    }

    /// Says what was wrong, and hangs up.
    async fn part(&mut self, error: Option<&TransferError>) {
        let status = error.and_then(|error| match error {
            TransferError::Closed | TransferError::Connection(_) | TransferError::Tls(_) => None,
            // The one status that senders are known to take as a refusal.
            TransferError::Refused | TransferError::NoAnswer | TransferError::NotAccepted => {
                Some("401 Unauthorized")
            }
            TransferError::UnknownForm => Some("406 Not Acceptable"),
            TransferError::Stalled => Some("408 Request Timeout"),
            TransferError::Content(Error::Io(_)) => Some("500 Internal Server Error"),
            _ => Some("400 Bad Request"),
        });
        if let Some(status) = status {
            let _ = self.answer(status, "Connection: close\r\n", b"").await;
        }
        let _ = self.writer.shutdown().await;
        // To close while bytes are still coming can make the sender lose the answer.
        self.reader.discard().await;
    }
}

const UNKNOWN: TransferError = TransferError::Protocol("a request that is not known");

fn is_post(request: &Request, path: &str) -> bool {
    request.method == "POST" && request.path == path
}
