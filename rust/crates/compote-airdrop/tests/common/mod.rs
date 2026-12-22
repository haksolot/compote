//! Peers written by hand, that share no code with compote's own TLS and HTTP.

#![allow(dead_code, reason = "each test file uses a part of it")]

use std::{
    net::{IpAddr, Ipv6Addr},
    path::Path,
    sync::Arc,
};

use compote_airdrop::{AskFile, Compression, Device, Limits};
use rustls::{
    ClientConfig, DigitallySignedStruct, ServerConfig, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::aws_lc_rs,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, duplex};
use tokio_rustls::{TlsAcceptor, TlsConnector, client, server};

pub const PEER: IpAddr = IpAddr::V6(Ipv6Addr::LOCALHOST);

pub const LIMITS: Limits = Limits {
    bytes: 1 << 20,
    entries: 100,
};

pub fn device(name: &str) -> Device {
    Device {
        name: name.into(),
        model: "Example1,1".into(),
        id: "0123456789ab".into(),
    }
}

pub fn file(name: &str, size: u64) -> AskFile {
    AskFile {
        name: name.into(),
        file_type: "public.data".into(),
        size: Some(size),
        path: format!("./{name}"),
        is_directory: false,
    }
}

pub fn is_empty(dir: &Path) -> bool {
    std::fs::read_dir(dir).unwrap().next().is_none()
}

#[derive(Debug)]
struct Anyone;

impl ServerCertVerifier for Anyone {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        aws_lc_rs::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// The TLS of a sender that is not compote.
pub async fn raw_sender<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    version: &'static rustls::SupportedProtocolVersion,
) -> client::TlsStream<S> {
    let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_protocol_versions(&[version])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Anyone))
        .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
        .connect("example.invalid".try_into().unwrap(), stream)
        .await
        .unwrap()
}

/// The TLS of a receiver that is not compote.
pub async fn raw_receiver<S: AsyncRead + AsyncWrite + Unpin>(stream: S) -> server::TlsStream<S> {
    let made = rcgen::generate_simple_self_signed(vec!["example.invalid".into()]).unwrap();
    let key = PrivatePkcs8KeyDer::from(made.signing_key.serialize_der());
    let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], key.into())
        .unwrap();
    TlsAcceptor::from(Arc::new(config))
        .accept(stream)
        .await
        .unwrap()
}

/// Two ends of a connection in memory. On a paused clock a socket would seem to stall.
pub fn pipe() -> (DuplexStream, DuplexStream) {
    duplex(64 << 10)
}

/// Reads until `end` was read. All of it, as text.
pub async fn read_until(stream: &mut (impl AsyncRead + Unpin), end: &[u8]) -> String {
    let mut got = Vec::new();
    while !got.ends_with(end) {
        match stream.read_u8().await {
            Ok(byte) => got.push(byte),
            Err(error) => panic!("{error} after {:?}", String::from_utf8_lossy(&got)),
        }
    }
    String::from_utf8_lossy(&got).into_owned()
}

/// The status line of the answer, the rest of its head being read too.
pub async fn status(stream: &mut (impl AsyncRead + Unpin)) -> String {
    let head = read_until(stream, b"\r\n\r\n").await;
    head.lines().next().unwrap().to_owned()
}

pub async fn send(stream: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) {
    stream.write_all(bytes).await.unwrap();
    stream.flush().await.unwrap();
}

/// A request with its length.
pub fn post(path: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let length = body.len();
    let head = format!("POST {path} HTTP/1.1\r\n{headers}Content-Length: {length}\r\n\r\n");
    [head.as_bytes(), body].concat()
}

/// The body of an /Upload that holds `./<name>`.
pub fn archive(name: &str, data: &[u8], compression: Compression) -> Vec<u8> {
    let mut writer = compote_airdrop::ArchiveWriter::new(Vec::new(), compression).unwrap();
    writer
        .file(
            &format!("./{name}"),
            data.len() as u64,
            std::time::UNIX_EPOCH,
            data,
        )
        .unwrap();
    writer.finish().unwrap()
}
