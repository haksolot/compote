//! Installing an app: the package goes to PublicStaging over AFC, then installation_proxy
//! installs it, as idevice's install_package_with_callback does, but in two steps that fail
//! with errors of their own, so that a broken upload is reported as one (TASK-273d).

use std::{future::Future, path::Path};

use anyhow::{Context, Result};
use idevice::{
    IdeviceService, RsdService,
    installation_proxy::InstallationProxyClient,
    provider::{IdeviceProvider, RsdProvider},
    rsd::RsdHandshake,
    utils::installation::{
        InstallPackage, prepare_dir_upload, prepare_dir_upload_rsd, prepare_file_upload,
        prepare_file_upload_rsd,
    },
};

/// The context of every error of the upload step.
pub const AFC_UPLOAD: &str = "uploading the app to the device over AFC";

/// An `.app` (a directory, mirrored into PublicStaging and upgraded) or an `.ipa` (a file,
/// uploaded whole and installed), as idevice tells them apart.
enum Package {
    Dir,
    File(Vec<u8>),
}

async fn read_package(path: &Path) -> Result<Package> {
    let metadata = tokio::fs::metadata(path)
        .await
        .with_context(|| format!("reading {}", path.display()))?;
    if metadata.is_dir() {
        return Ok(Package::Dir);
    }
    let data = tokio::fs::read(path)
        .await
        .with_context(|| format!("reading {}", path.display()))?;
    Ok(Package::File(data))
}

/// Installs the `.app` or `.ipa` at `path` through usbmuxd or lockdown over TCP;
/// `on_progress` receives installation_proxy's percentage.
pub async fn install<Fut: Future<Output = ()>>(
    provider: &dyn IdeviceProvider,
    path: &Path,
    on_progress: impl Fn((u64, ())) -> Fut,
) -> Result<()> {
    let package = read_package(path).await?;
    let staged = match &package {
        Package::Dir => prepare_dir_upload(provider, path, None).await,
        Package::File(data) => prepare_file_upload(provider, data, None).await,
    }
    .context(AFC_UPLOAD)?;
    let proxy = InstallationProxyClient::connect(provider)
        .await
        .context("connecting to installation_proxy")?;
    run_install(proxy, &package, staged, on_progress).await
}

/// `install` through the CoreDevice tunnel (Wi-Fi).
pub async fn install_rsd<Fut: Future<Output = ()>>(
    provider: &mut impl RsdProvider,
    handshake: &mut RsdHandshake,
    path: &Path,
    on_progress: impl Fn((u64, ())) -> Fut,
) -> Result<()> {
    let package = read_package(path).await?;
    let staged = match &package {
        Package::Dir => prepare_dir_upload_rsd(provider, handshake, path, None).await,
        Package::File(data) => prepare_file_upload_rsd(provider, handshake, data, None).await,
    }
    .context(AFC_UPLOAD)?;
    let proxy = InstallationProxyClient::connect_rsd(provider, handshake)
        .await
        .context("connecting to installation_proxy")?;
    run_install(proxy, &package, staged, on_progress).await
}

async fn run_install<Fut: Future<Output = ()>>(
    mut proxy: InstallationProxyClient,
    package: &Package,
    staged: InstallPackage,
    on_progress: impl Fn((u64, ())) -> Fut,
) -> Result<()> {
    let InstallPackage {
        remote_package_path,
        options,
    } = staged;
    match package {
        Package::Dir => {
            proxy
                .upgrade_with_callback(remote_package_path, Some(options), on_progress, ())
                .await
        }
        Package::File(_) => {
            proxy
                .install_with_callback(remote_package_path, Some(options), on_progress, ())
                .await
        }
    }
    .context("installing the app")
}

#[cfg(test)]
mod tests {
    //! A fake device: the RSD check-in of the AFC shim, then an AFC peer that lets the
    //! upload reach its first file and then fails it, the way the locked iPhone did over
    //! Wi-Fi on 2026-12-21.

    use std::{
        collections::HashMap,
        sync::atomic::{AtomicU64, Ordering},
    };

    use idevice::{IdeviceError, ReadWrite, rsd::RsdService as RsdServiceEntry};
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

    use super::*;

    const AFC_MAGIC: u64 = 0x4141504c36414643;
    const STATUS: u64 = 0x01;
    const MAKE_DIR: u64 = 0x09;
    const GET_FILE_INFO: u64 = 0x0a;
    const FILE_OPEN: u64 = 0x0d;
    const FILE_OPEN_RESULT: u64 = 0x0e;
    const WRITE: u64 = 0x10;
    const FILE_CLOSE: u64 = 0x14;
    const AFC_SUCCESS: u64 = 0;
    const AFC_UNKNOWN_ERROR: u64 = 1;
    const AFC_OBJECT_NOT_FOUND: u64 = 8;

    #[derive(Clone, Copy, Debug)]
    enum Failure {
        /// The connection drops once the first write is sent: write and close both fail.
        HangUpOnWrite,
        /// The write goes through, the close of the file fails.
        CloseFails,
    }

    #[derive(Debug)]
    struct FakeTunnel(Option<DuplexStream>);

    impl RsdProvider for FakeTunnel {
        async fn connect_to_service_port(
            &mut self,
            _port: u16,
        ) -> Result<Box<dyn ReadWrite>, IdeviceError> {
            Ok(Box::new(self.0.take().expect("one service is connected")))
        }
    }

    fn handshake() -> RsdHandshake {
        let afc = RsdServiceEntry {
            entitlement: String::new(),
            port: 1,
            uses_remote_xpc: false,
            features: None,
            service_version: None,
        };
        RsdHandshake {
            services: HashMap::from([("com.apple.afc.shim.remote".to_owned(), afc)]),
            protocol_version: 2,
            properties: HashMap::new(),
            uuid: String::new(),
        }
    }

    async fn read_plist(stream: &mut DuplexStream) -> plist::Dictionary {
        let len = stream.read_u32().await.unwrap();
        let mut buf = vec![0; len as usize];
        stream.read_exact(&mut buf).await.unwrap();
        plist::from_bytes(&buf).unwrap()
    }

    async fn send_plist(stream: &mut DuplexStream, request: &str) {
        let mut xml = Vec::new();
        plist::Value::Dictionary(plist::Dictionary::from_iter([(
            "Request".to_owned(),
            plist::Value::String(request.to_owned()),
        )]))
        .to_writer_xml(&mut xml)
        .unwrap();
        stream.write_u32(xml.len() as u32).await.unwrap();
        stream.write_all(&xml).await.unwrap();
    }

    /// The opcode of the next AFC request, or None once the client hung up.
    async fn read_afc(stream: &mut DuplexStream) -> Option<u64> {
        let mut header = [0u8; 40];
        stream.read_exact(&mut header).await.ok()?;
        let field = |i: usize| u64::from_le_bytes(header[i * 8..i * 8 + 8].try_into().unwrap());
        assert_eq!(field(0), AFC_MAGIC);
        let mut rest = vec![0u8; field(1) as usize - header.len()];
        stream.read_exact(&mut rest).await.ok()?;
        Some(field(4))
    }

    async fn send_afc(stream: &mut DuplexStream, opcode: u64, value: u64) {
        let mut packet = Vec::new();
        for field in [AFC_MAGIC, 48, 48, 0, opcode, value] {
            packet.extend_from_slice(&field.to_le_bytes());
        }
        stream.write_all(&packet).await.unwrap();
    }

    /// Plays the device side of the upload until `failure` happens; returns the AFC
    /// requests it saw.
    async fn device(mut stream: DuplexStream, failure: Failure) -> Vec<u64> {
        let checkin = read_plist(&mut stream).await;
        assert_eq!(
            checkin.get("Request").and_then(|r| r.as_string()),
            Some("RSDCheckin")
        );
        send_plist(&mut stream, "RSDCheckin").await;
        send_plist(&mut stream, "StartService").await;

        let mut seen = Vec::new();
        while let Some(opcode) = read_afc(&mut stream).await {
            seen.push(opcode);
            match (opcode, failure) {
                (GET_FILE_INFO, _) => send_afc(&mut stream, STATUS, AFC_OBJECT_NOT_FOUND).await,
                (MAKE_DIR, _) => send_afc(&mut stream, STATUS, AFC_SUCCESS).await,
                (FILE_OPEN, _) => send_afc(&mut stream, FILE_OPEN_RESULT, 3).await,
                (WRITE, Failure::HangUpOnWrite) => break,
                (WRITE, Failure::CloseFails) => send_afc(&mut stream, STATUS, AFC_SUCCESS).await,
                (FILE_CLOSE, Failure::CloseFails) => {
                    send_afc(&mut stream, STATUS, AFC_UNKNOWN_ERROR).await
                }
                (other, _) => panic!("unexpected AFC request {other:#x}"),
            }
        }
        seen
    }

    /// Installs a one-file `.app` over the fake tunnel and returns the install's error and
    /// the AFC requests the device saw.
    async fn failing_upload(failure: Failure) -> (anyhow::Error, Vec<u64>) {
        let app = tempfile::tempdir().unwrap();
        let app = app.path().join("Hello.app");
        std::fs::create_dir(&app).unwrap();
        std::fs::write(app.join("Hello"), b"binary").unwrap();

        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let device = tokio::spawn(device(theirs, failure));
        let progress = AtomicU64::new(0);
        let result = install_rsd(&mut FakeTunnel(Some(ours)), &mut handshake(), &app, |_| {
            progress.fetch_add(1, Ordering::Relaxed);
            async {}
        })
        .await;
        assert_eq!(
            progress.load(Ordering::Relaxed),
            0,
            "installation_proxy was reached"
        );
        let error = result.expect_err("the upload failed, so must the install");
        eprintln!("{failure:?}: {error:#}");
        (error, device.await.unwrap())
    }

    #[tokio::test]
    async fn an_upload_cut_during_a_write_is_an_afc_error() {
        let (error, seen) = failing_upload(Failure::HangUpOnWrite).await;
        assert_eq!(seen, [GET_FILE_INFO, MAKE_DIR, MAKE_DIR, FILE_OPEN, WRITE]);
        assert_eq!(error.to_string(), AFC_UPLOAD, "{error:#}");
    }

    #[tokio::test]
    async fn a_file_close_that_fails_is_an_afc_error() {
        let (error, seen) = failing_upload(Failure::CloseFails).await;
        assert_eq!(
            seen,
            [
                GET_FILE_INFO,
                MAKE_DIR,
                MAKE_DIR,
                FILE_OPEN,
                WRITE,
                FILE_CLOSE
            ]
        );
        assert_eq!(error.to_string(), AFC_UPLOAD, "{error:#}");
    }
}
