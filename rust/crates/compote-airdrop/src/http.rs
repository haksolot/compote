//! HTTP/1.1, as much of it as AirDrop uses, read strictly: what could be cut in two ways is
//! refused, and everything that is kept in memory has a limit.

use bytes::{Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::TransferError;

/// The first line and the headers together. Real ones are a few hundred bytes.
const MAX_HEAD: usize = 16 << 10;
const MAX_HEADERS: usize = 64;
/// The line before a chunk, or one after the last.
const MAX_LINE: usize = 1024;
/// Answers that come before the final one.
const MAX_INTERIM: usize = 8;
/// What is read at a time.
const READ: usize = 16 << 10;

pub struct Reader<R> {
    stream: R,
    /// Read and not used yet.
    buffer: BytesMut,
}

pub struct Request {
    pub method: String,
    pub path: String,
    pub content_type: Option<String>,
    pub transfer_id: Option<String>,
    /// The sender waits for a `100 Continue` before the body.
    pub waits: bool,
    pub body: Body,
}

pub struct Response {
    pub code: u16,
    pub body: Body,
}

/// What is still to be read of a body.
pub enum Body {
    Length(u64),
    ChunkSize,
    Chunk(u64),
    /// The bytes read so far of the lines after the last chunk.
    Trailer(usize),
    UntilClosed,
    Ended,
}

impl<R: AsyncRead + Unpin> Reader<R> {
    pub fn new(stream: R) -> Self {
        Self {
            stream,
            buffer: BytesMut::new(),
        }
    }

    pub async fn request(&mut self) -> Result<Request, TransferError> {
        let head = self.head().await?;
        let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
        let mut request = httparse::Request::new(&mut headers);
        let (Ok(httparse::Status::Complete(_)), Some(method), Some(path)) =
            (request.parse(&head), request.method, request.path)
        else {
            return Err(TransferError::Protocol("not an HTTP request"));
        };
        let text = |name| {
            let value = header(request.headers, name)?;
            Some(String::from_utf8_lossy(value).into_owned())
        };
        Ok(Request {
            method: method.to_owned(),
            path: path.to_owned(),
            content_type: text("Content-Type"),
            transfer_id: text("TransferID"),
            waits: header(request.headers, "Expect")
                .is_some_and(|value| value.eq_ignore_ascii_case(b"100-continue")),
            body: body(request.headers)?.unwrap_or(Body::Ended),
        })
    }

    /// The final answer: those that only say to go on are skipped.
    pub async fn response(&mut self) -> Result<Response, TransferError> {
        for _ in 0..MAX_INTERIM {
            let head = self.head().await?;
            let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
            let mut response = httparse::Response::new(&mut headers);
            let (Ok(httparse::Status::Complete(_)), Some(code)) =
                (response.parse(&head), response.code)
            else {
                return Err(TransferError::Protocol("not an HTTP response"));
            };
            let body = match code {
                100..=199 => continue,
                204 | 304 => Body::Ended,
                _ => body(response.headers)?.unwrap_or(Body::UntilClosed),
            };
            return Ok(Response { code, body });
        }
        Err(TransferError::Protocol("it only says to go on"))
    }

    /// The next bytes of a body, `None` at its end.
    pub async fn data(&mut self, body: &mut Body) -> Result<Option<Bytes>, TransferError> {
        loop {
            match body {
                Body::Ended | Body::Length(0) => return Ok(None),
                Body::Chunk(0) => {
                    if !self.line().await?.is_empty() {
                        return Err(TransferError::Protocol("a chunk is longer than its size"));
                    }
                    *body = Body::ChunkSize;
                }
                Body::Length(left) | Body::Chunk(left) => {
                    if self.buffer.is_empty() {
                        self.fill().await?;
                    }
                    let len = (self.buffer.len() as u64).min(*left);
                    *left -= len;
                    return Ok(Some(self.buffer.split_to(len as usize).freeze()));
                }
                Body::ChunkSize => {
                    *body = match chunk_size(&self.line().await?)? {
                        0 => Body::Trailer(0),
                        size => Body::Chunk(size),
                    };
                }
                Body::Trailer(read) => {
                    let line = self.line().await?;
                    *read += line.len() + 2;
                    if line.is_empty() {
                        *body = Body::Ended;
                    } else if *read > MAX_HEAD {
                        return Err(TransferError::Protocol("too many headers"));
                    }
                }
                Body::UntilClosed => {
                    if self.buffer.is_empty()
                        && let Err(error) = self.fill().await
                    {
                        *body = Body::Ended;
                        return match error {
                            TransferError::Closed => Ok(None),
                            error => Err(error),
                        };
                    }
                    return Ok(Some(self.buffer.split().freeze()));
                }
            }
        }
    }

    /// A body of at most `max` bytes.
    pub async fn whole(&mut self, mut body: Body, max: usize) -> Result<Vec<u8>, TransferError> {
        let mut whole = Vec::new();
        while let Some(data) = self.data(&mut body).await? {
            if data.len() > max - whole.len() {
                return Err(TransferError::Protocol("a message is too long"));
            }
            whole.extend_from_slice(&data);
        }
        Ok(whole)
    }

    /// Ends when the other device hangs up. What it sends before is kept for later, until
    /// there is too much of it: then nothing is read, and its hanging up is not seen.
    pub async fn hung_up(&mut self) -> TransferError {
        while self.buffer.len() < 4 * READ {
            if let Err(error) = self.fill().await {
                return error;
            }
        }
        std::future::pending().await
    }

    /// Reads and forgets, until the other device hangs up.
    pub async fn discard(&mut self) {
        loop {
            self.buffer.clear();
            if self.fill().await.is_err() {
                return;
            }
        }
    }

    /// Whether nothing of another message has come.
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// Up to and with the empty line.
    async fn head(&mut self) -> Result<Bytes, TransferError> {
        const END: &[u8] = b"\r\n\r\n";
        let mut searched = 0;
        loop {
            let end = find(&self.buffer[searched..], END).map(|at| searched + at + END.len());
            if end.unwrap_or(self.buffer.len()) > MAX_HEAD {
                return Err(TransferError::Protocol("the headers are too long"));
            }
            if let Some(end) = end {
                return Ok(self.buffer.split_to(end).freeze());
            }
            searched = self.buffer.len().saturating_sub(END.len() - 1);
            self.fill().await?;
        }
    }

    /// Without its end.
    async fn line(&mut self) -> Result<Bytes, TransferError> {
        loop {
            if let Some(end) = find(&self.buffer, b"\r\n") {
                let line = self.buffer.split_to(end).freeze();
                let _ = self.buffer.split_to(2);
                return Ok(line);
            }
            if self.buffer.len() > MAX_LINE {
                return Err(TransferError::Protocol("a line is too long"));
            }
            self.fill().await?;
        }
    }

    /// Reads once. Nothing is lost if this is dropped before its end.
    async fn fill(&mut self) -> Result<(), TransferError> {
        self.buffer.reserve(READ);
        match self.stream.read_buf(&mut self.buffer).await {
            Ok(0) => Err(TransferError::Closed),
            Ok(_) => Ok(()),
            Err(error) => Err(failed(error)),
        }
    }
}

pub async fn write(
    stream: &mut (impl AsyncWrite + Unpin),
    bytes: &[u8],
) -> Result<(), TransferError> {
    // Without the flush, TLS may keep some of it.
    let written = async {
        stream.write_all(bytes).await?;
        stream.flush().await
    };
    written.await.map_err(failed)
}

fn failed(error: std::io::Error) -> TransferError {
    use std::io::ErrorKind::*;
    match error.kind() {
        UnexpectedEof | BrokenPipe | ConnectionReset | ConnectionAborted => TransferError::Closed,
        _ => TransferError::Connection(error),
    }
}

fn find(text: &[u8], what: &[u8]) -> Option<usize> {
    text.windows(what.len()).position(|part| part == what)
}

fn header<'a>(headers: &[httparse::Header<'a>], name: &str) -> Option<&'a [u8]> {
    let header = headers.iter().find(|h| h.name.eq_ignore_ascii_case(name))?;
    Some(header.value)
}

/// How the body is cut (RFC 9112, section 6), `None` when nothing says it.
fn body(headers: &[httparse::Header]) -> Result<Option<Body>, TransferError> {
    let mut body = None;
    for header in headers {
        let this = if header.name.eq_ignore_ascii_case("Content-Length") {
            Body::Length(number(header.value, 10).ok_or(TransferError::Protocol("not a length"))?)
        } else if !header.name.eq_ignore_ascii_case("Transfer-Encoding") {
            continue;
        } else if header.value.eq_ignore_ascii_case(b"chunked") {
            Body::ChunkSize
        } else {
            return Err(TransferError::Protocol("an unknown transfer encoding"));
        };
        if body.replace(this).is_some() {
            return Err(TransferError::Protocol("a length is given twice"));
        }
    }
    Ok(body)
}

fn chunk_size(line: &[u8]) -> Result<u64, TransferError> {
    let size = line.split(|byte| *byte == b';').next().unwrap_or(line);
    number(size.trim_ascii_end(), 16).ok_or(TransferError::Protocol("not the size of a chunk"))
}

/// Digits only: `from_str_radix` alone also takes a sign.
fn number(text: &[u8], radix: u32) -> Option<u64> {
    let text = std::str::from_utf8(text).ok()?;
    if !text.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    u64::from_str_radix(text, radix).ok()
}
