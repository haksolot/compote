//! The sending side.

use std::{
    io::{self, Write},
    pin::pin,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf},
    sync::mpsc,
    time::timeout,
};
use tokio_rustls::{TlsConnector, client::TlsStream};
use uuid::Uuid;

use crate::{
    ArchiveWriter, AskFile, AskForm, AskRequest, Compression, Device, DiscoverRequest,
    DiscoverResponse, Error, Offer, TransferError, bplist,
    http::{self, Reader, Response},
    names::Platform,
    receive, tls,
    transfer::{HANDSHAKE, MESSAGE, PARTING, STALL, blocking, within},
};

/// For the other user to answer. Some receivers never give up by themselves.
const ANSWER: Duration = Duration::from_secs(60);
/// For a receiver to put the files in their place once it has them all.
const PLACING: Duration = Duration::from_secs(60);

/// How much of the archive is sent at a time.
const PIECE: usize = 32 << 10;

/// The only paths a request can have: an unknown one crashes the sharing service of an
/// iPhone.
#[derive(Clone, Copy)]
enum Path {
    Discover,
    Ask,
    Upload,
}

impl Path {
    fn as_str(self) -> &'static str {
        match self {
            Self::Discover => "/Discover",
            Self::Ask => "/Ask",
            Self::Upload => "/Upload",
        }
    }
}

/// Sends to a receiver, over any stream that leads to it.
///
/// TLS hides a transfer from the others near, but does not say who receives it: any device
/// can present such a certificate, and give itself any name. The user chooses a name, not a
/// device that was checked.
pub struct Sender {
    device: Device,
    connector: TlsConnector,
}

struct Connection<S> {
    reader: Reader<ReadHalf<TlsStream<S>>>,
    writer: WriteHalf<TlsStream<S>>,
}

impl Sender {
    pub fn new(device: Device) -> io::Result<Self> {
        Ok(Self {
            device,
            connector: tls::connector()?,
        })
    }

    /// Asks a receiver who it is, on a connection used for nothing else. It wants to be shown
    /// to the user only if the answer has a name.
    pub async fn discover<S: AsyncRead + AsyncWrite + Unpin>(
        &self,
        stream: S,
    ) -> Result<DiscoverResponse, TransferError> {
        let request = DiscoverRequest {
            sender_record: None,
            sender_computer_name: Some(self.device.name.clone()),
            sender_model_name: Some(self.device.model.clone()),
            sender_id: Some(self.device.id.clone()),
        };
        let mut connection = self.connect(stream).await?;
        connection.post(Path::Discover, &request.to_bytes()).await?;
        let response = within(MESSAGE, connection.reader.response()).await?;
        let response = match response.code {
            200 => {
                let body = connection.reader.whole(response.body, bplist::MAX_BODY);
                DiscoverResponse::from_bytes(&within(MESSAGE, body).await?)?
            }
            401 => DiscoverResponse {
                status_code: Some(401),
                ..Default::default()
            },
            code => return Err(status(Path::Discover, code)),
        };
        connection.close().await;
        Ok(response)
    }

    /// Offers links. They are delivered once this returns. A user who does not answer is
    /// waited for a minute.
    pub async fn send_links<S: AsyncRead + AsyncWrite + Unpin>(
        &self,
        stream: S,
        links: Vec<String>,
    ) -> Result<(), TransferError> {
        if links.is_empty() {
            return Err(NOTHING.into());
        }
        let (connection, _) = self
            .ask(stream, Offer::Links(links), &transfer_id())
            .await?;
        connection.close().await;
        Ok(())
    }

    /// Offers `files`, and sends them if they are accepted.
    ///
    /// `write` is then called, on a thread that may block, to put each of them in the archive
    /// at its [`path`](AskFile::path), with what is in the folders. [`Compression::DvZip`] is
    /// for a receiver of which nothing is known.
    pub async fn send_files<S: AsyncRead + AsyncWrite + Unpin>(
        &self,
        stream: S,
        files: Vec<AskFile>,
        compression: Compression,
        write: impl FnOnce(&mut ArchiveWriter<UploadBody>) -> Result<(), Error> + Send + 'static,
    ) -> Result<(), TransferError> {
        if files.is_empty() {
            return Err(NOTHING.into());
        }
        receive::listed(&files, Platform::Other)?;
        let id = transfer_id();
        let (mut connection, response) = self.ask(stream, Offer::Files(files), &id).await?;
        // The names in it are of no use here.
        let body = connection.reader.whole(response.body, bplist::MAX_BODY);
        within(MESSAGE, body).await?;

        let head = head(
            Path::Upload,
            &format!(
                "TransferID: {id}\r\nTotalBytes: 0\r\nContent-Type: {}\r\n\
                 Transfer-Encoding: chunked\r\n",
                compression.content_type()
            ),
        );
        let (to, pieces) = mpsc::channel(4);
        let made = blocking(move || {
            let body = UploadBody {
                piece: Vec::new(),
                to,
            };
            let mut archive = ArchiveWriter::new(body, compression)?;
            write(&mut archive)?;
            Ok(archive.finish()?.end()?)
        });
        connection.upload(&head, pieces, made).await?;
        connection.close().await;
        Ok(())
    }

    /// The connection on which the offer was accepted, and the answer.
    async fn ask<S: AsyncRead + AsyncWrite + Unpin>(
        &self,
        stream: S,
        offer: Offer,
        transfer_id: &str,
    ) -> Result<(Connection<S>, Response), TransferError> {
        let request = AskRequest {
            form: AskForm::Current {
                transfer_id: transfer_id.to_owned(),
            },
            sender_computer_name: self.device.name.clone(),
            sender_model_name: self.device.model.clone(),
            sender_id: self.device.id.clone(),
            // What a Mac's Finder says. Whether another is taken is not known.
            bundle_id: "com.apple.finder".into(),
            sender_record: None,
            file_icon: None,
            offer,
        };
        let mut connection = self.connect(stream).await?;
        connection.post(Path::Ask, &request.to_bytes()).await?;
        let response = timeout(ANSWER, connection.reader.response())
            .await
            .map_err(|_| TransferError::NoAnswer)??;
        match response.code {
            200 => Ok((connection, response)),
            401 => Err(TransferError::Refused),
            code => Err(status(Path::Ask, code)),
        }
    }

    async fn connect<S: AsyncRead + AsyncWrite + Unpin>(
        &self,
        stream: S,
    ) -> Result<Connection<S>, TransferError> {
        let stream = within(HANDSHAKE, async {
            let stream = self.connector.connect(tls::no_name(), stream).await;
            stream.map_err(TransferError::Tls)
        })
        .await?;
        let (reader, writer) = tokio::io::split(stream);
        Ok(Connection {
            reader: Reader::new(reader),
            writer,
        })
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    async fn post(&mut self, path: Path, body: &[u8]) -> Result<(), TransferError> {
        let mut request = head(
            path,
            &format!(
                "Content-Type: application/octet-stream\r\nContent-Length: {}\r\n",
                body.len()
            ),
        );
        request.extend(body);
        within(MESSAGE, http::write(&mut self.writer, &request)).await
    }

    async fn upload(
        &mut self,
        head: &[u8],
        mut pieces: mpsc::Receiver<Piece>,
        made: impl Future<Output = Result<(), Error>>,
    ) -> Result<(), TransferError> {
        let Self { reader, writer } = self;
        // Set once the end of the archive is being sent: a receiver may answer as soon as it
        // has read it.
        let is_ending = AtomicBool::new(false);
        let send = async {
            within(MESSAGE, http::write(writer, head)).await?;
            while let Some(piece) = pieces.recv().await {
                is_ending.store(piece.is_last, Ordering::Relaxed);
                within(STALL, http::write(writer, &piece.to_chunk())).await?;
            }
            Ok::<_, TransferError>(())
        };
        let send = async { tokio::try_join!(send, async { Ok(made.await?) }) };
        let mut response = pin!(reader.response());
        let response = tokio::select! {
            biased;
            sent = send => match sent {
                Ok(_) => within(PLACING, response).await?,
                Err(error @ TransferError::Content(_)) => return Err(error),
                // It may have said why before it hung up.
                Err(error) => match timeout(PARTING, response).await {
                    Ok(Ok(response)) => response,
                    _ => return Err(error),
                },
            },
            response = &mut response => response?,
        };
        match response.code {
            200 if is_ending.into_inner() => Ok(()),
            200 => Err(TransferError::Protocol(
                "it took the files before their end",
            )),
            code => Err(status(Path::Upload, code)),
        }
    }

    async fn close(mut self) {
        let _ = timeout(PARTING, self.writer.shutdown()).await;
    }
}

const NOTHING: Error = Error::Message("nothing is offered");

fn status(path: Path, code: u16) -> TransferError {
    TransferError::Status {
        path: path.as_str(),
        code,
    }
}

fn head(path: Path, headers: &str) -> Vec<u8> {
    format!(
        "POST {} HTTP/1.1\r\nUser-Agent: AirDrop/1.0\r\nConnection: keep-alive\r\n{headers}\r\n",
        path.as_str()
    )
    .into_bytes()
}

fn transfer_id() -> String {
    Uuid::new_v4().to_string().to_uppercase()
}

/// A part of the archive on its way.
struct Piece {
    data: Vec<u8>,
    is_last: bool,
}

impl Piece {
    fn to_chunk(&self) -> Vec<u8> {
        let mut chunk = Vec::with_capacity(self.data.len() + 32);
        if !self.data.is_empty() {
            chunk.extend(format!("{:x}\r\n", self.data.len()).as_bytes());
            chunk.extend(&self.data);
            chunk.extend(b"\r\n");
        }
        if self.is_last {
            chunk.extend(b"0\r\n\r\n");
        }
        chunk
    }
}

/// Where [`Sender::send_files`] has the archive written.
pub struct UploadBody {
    piece: Vec<u8>,
    to: mpsc::Sender<Piece>,
}

impl UploadBody {
    fn end(mut self) -> io::Result<()> {
        self.pass(true)
    }

    fn pass(&mut self, is_last: bool) -> io::Result<()> {
        let data = std::mem::take(&mut self.piece);
        // Nobody takes it once the transfer has failed.
        self.to
            .blocking_send(Piece { data, is_last })
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
}

impl Write for UploadBody {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.piece.extend(data);
        if self.piece.len() >= PIECE {
            self.pass(false)?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
