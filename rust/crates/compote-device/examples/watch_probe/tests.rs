//! Each step against a fake iPhone and watch, TLS included, on a paused clock.

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use anyhow::{Context, Result};
use clap::Parser;
use compote_device::idevice::pairing_file::PairingFile;
use plist::{Dictionary, Value};
use rsa::{
    RsaPrivateKey, RsaPublicKey,
    pkcs1::EncodeRsaPublicKey,
    pkcs8::{EncodePrivateKey, LineEnding},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex},
    time::{Instant, sleep},
};
use tokio_rustls::{TlsAcceptor, rustls};

use crate::{
    Args,
    conduit::{App, END, crc32},
    mask::{Out, mask},
    record::{self, Record},
    relay::{Phone, Relay, WAITS},
    step as command_step,
    steps::{Step, run},
    wire::{Stream, dict},
};

const WATCH: &str = "00008030-001A2B3C4D5E802E";
const OTHER: &str = "00008110-001A2B3C00000000";
const APP: &str = "dev.example.hello";
const CLOSED: &str = "the conduit was closed, nothing sent";
const FREE_PROFILE: &str = "The bundle being installed is authorized by a free provisioning \
    profile, but apps validated by those are not allowed to be installed from this source.";

// MARK: - The fake

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    Refuse(&'static str),
    Silent,
    HangUp,
}

struct State {
    watches: Vec<&'static str>,
    /// The UDID the forwarded watch gives.
    udid: &'static str,
    log: Vec<String>,
    /// The iPhone's port of each forwarded port of the watch.
    ports: HashMap<u16, u16>,
    faults: Vec<(&'static str, Fault)>,
    /// How many times `Pair` answers that the prompt is up.
    prompts: usize,
    takes_unpair: bool,
    trusted: Option<String>,
    certificate: Vec<u8>,
    developer_mode: bool,
    installed: Vec<String>,
    /// The app is said to be installed, and isn't.
    forgets_app: bool,
    reveals: bool,
    files: Vec<(String, Vec<u8>)>,
}

#[derive(Clone)]
struct Fake(Arc<Mutex<State>>);

fn keys() -> &'static (RsaPrivateKey, RsaPrivateKey) {
    static KEYS: OnceLock<(RsaPrivateKey, RsaPrivateKey)> = OnceLock::new();
    KEYS.get_or_init(|| {
        let other = std::thread::spawn(|| record::new_key().unwrap());
        (record::new_key().unwrap(), other.join().unwrap())
    })
}

fn device_key() -> Vec<u8> {
    let key = RsaPublicKey::from(&keys().1);
    key.to_pkcs1_pem(LineEnding::LF).unwrap().into_bytes()
}

impl Fake {
    fn new() -> Self {
        Fake(Arc::new(Mutex::new(State {
            watches: vec![WATCH],
            udid: WATCH,
            log: Vec::new(),
            ports: HashMap::new(),
            faults: Vec::new(),
            prompts: 0,
            takes_unpair: true,
            trusted: None,
            certificate: Vec::new(),
            developer_mode: true,
            installed: Vec::new(),
            forgets_app: false,
            reveals: true,
            files: Vec::new(),
        })))
    }

    fn with(self, change: impl FnOnce(&mut State)) -> Self {
        change(&mut self.0.lock().unwrap());
        self
    }

    /// A watch that trusts the record it writes in `directory`.
    fn paired(directory: &Path) -> Self {
        let mut record = Record::new(
            directory,
            WATCH,
            &keys().0,
            &device_key(),
            "02:00:00:00:00:01",
        )
        .unwrap();
        record.set("HostID", "HOST".into());
        record.save().unwrap();
        Fake::new().with(|state| {
            state.trusted = Some("HOST".into());
            state.certificate = record.keys().unwrap().device_certificate.to_vec();
        })
    }

    /// Installs or removes, unless the watch only says so.
    fn change(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.0.lock().unwrap();
        if !state.forgets_app {
            change(&mut state);
        }
    }

    fn log(&self) -> Vec<String> {
        self.0.lock().unwrap().log.clone()
    }

    fn note(&self, line: String) {
        self.0.lock().unwrap().log.push(line);
    }

    /// What was asked of the watch itself.
    fn asked(&self) -> Vec<String> {
        let mut log = self.log();
        log.retain(|line| !line.contains("ervicePort") && line != "GetDeviceRegistry");
        log
    }

    fn fault(&self, request: &str) -> Option<Fault> {
        let faults = &self.0.lock().unwrap().faults;
        faults
            .iter()
            .find(|(name, _)| *name == request)
            .map(|f| f.1)
    }

    /// Every forward asked for was stopped, and before its connection was closed.
    fn check_all_stopped(&self) {
        let log = self.log();
        for (at, line) in log.iter().enumerate() {
            if let Some(port) = line.strip_prefix("StartForwardingServicePort ") {
                let after = |text: String| log[at..].iter().position(|l| *l == text);
                let stopped = after(format!("StopForwardingServicePort {port}"));
                assert!(stopped.is_some(), "{port} still forwarded: {log:#?}");
                let closed = after(format!("closed the forwardingServicePort {port}"));
                assert!(closed.is_none_or(|c| Some(c) > stopped), "{port}: {log:#?}");
            }
        }
    }

    async fn iphone(self, mut stream: DuplexStream) -> Result<()> {
        let request = read(&mut stream).await?;
        let command = text(&request, "Command");
        let port = request
            .get("GizmoRemotePortNumber")
            .and_then(|p| p.as_unsigned_integer());
        let name = match port {
            Some(port) => format!("{command} {port}"),
            None => command.clone(),
        };
        self.note(name.clone());
        let port = port.unwrap_or(0) as u16;
        if self.failed(&name, &mut stream).await? {
            return Ok(());
        }
        let answer = match command.as_str() {
            "GetDeviceRegistry" => {
                let watches = self.0.lock().unwrap().watches.clone();
                let watches = watches.into_iter().map(Value::from).collect();
                dict([("PairedDevicesArray", Value::Array(watches))])
            }
            "StartForwardingServicePort" => {
                let mut state = self.0.lock().unwrap();
                let local = 50_000 + state.ports.len() as u16;
                state.ports.insert(local, port);
                dict([("CompanionProxyServicePort", local.into())])
            }
            "StopForwardingServicePort" => dict([("Command", "ComandSuccess".into())]),
            other => panic!("the iPhone was asked for {other}"),
        };
        write(&mut stream, &answer).await?;
        if command == "StartForwardingServicePort" {
            let _ = stream.read_u8().await;
            self.note(format!("closed the forwardingServicePort {port}"));
        }
        Ok(())
    }

    /// Plays the fault of `request`, if it has one: whether it did.
    async fn failed(
        &self,
        request: &str,
        stream: &mut (impl AsyncWriteExt + Unpin),
    ) -> Result<bool> {
        match self.fault(request) {
            None => return Ok(false),
            Some(Fault::Refuse(error)) => write(stream, &dict([("Error", error.into())])).await?,
            Some(Fault::Silent) => std::future::pending().await,
            Some(Fault::HangUp) => {}
        }
        Ok(true)
    }

    async fn tls(&self, stream: Stream) -> Result<Stream> {
        let certificate = self.0.lock().unwrap().certificate.clone();
        let key = keys().1.to_pkcs8_der()?.as_bytes().to_vec();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.into()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(key).into(),
        )?;
        Ok(Box::new(
            TlsAcceptor::from(Arc::new(config)).accept(stream).await?,
        ))
    }

    async fn watch(self, port: u16, stream: DuplexStream) -> Result<()> {
        let stream: Stream = Box::new(stream);
        match port {
            62078 => self.lockdown(stream).await,
            6001 => self.clone().installer(self.tls(stream).await?).await,
            6002 => match self.tls(stream).await {
                Ok(stream) => self.conduit(stream).await,
                // Closed before the fake's side of the handshake was over.
                Err(_) => {
                    self.note(CLOSED.into());
                    Ok(())
                }
            },
            6003 => {
                let mut stream = self.tls(stream).await?;
                let request = read(&mut stream).await?;
                self.note(format!("amfi {request:?}"));
                if !self.failed("amfi", &mut stream).await? {
                    let reveals = self.0.lock().unwrap().reveals;
                    write(&mut stream, &dict([("success", reveals.into())])).await?;
                }
                Ok(())
            }
            other => panic!("port {other} of the watch"),
        }
    }

    async fn lockdown(self, mut stream: Stream) -> Result<()> {
        loop {
            let request = read(&mut stream).await?;
            let what = text(&request, "Request");
            let name = match what.as_str() {
                "GetValue" => format!("GetValue {}", text(&request, "Key")),
                "StartService" => format!("StartService {}", text(&request, "Service")),
                _ => what.clone(),
            };
            self.note(name.clone());
            if self.failed(&name, &mut stream).await? {
                if matches!(self.fault(&name), Some(Fault::Refuse(_))) {
                    continue;
                }
                return Ok(());
            }
            let answer = match what.as_str() {
                "QueryType" => dict([("Type", "com.apple.mobile.lockdown".into())]),
                "GetValue" => {
                    let key = text(&request, "Key");
                    let state = self.0.lock().unwrap();
                    let value: Value = match key.as_str() {
                        "ProductType" => "Watch9,9".into(),
                        "ProductVersion" => "9.9".into(),
                        "UniqueDeviceID" => state.udid.into(),
                        "WiFiAddress" => "02:00:00:00:00:01".into(),
                        "DevicePublicKey" => Value::Data(device_key()),
                        "DeveloperModeStatus" => state.developer_mode.into(),
                        other => panic!("the watch was asked for {other}"),
                    };
                    dict([("Key", key.into()), ("Value", value)])
                }
                "Pair" => self.pair(&request),
                "Unpair" => {
                    let mut state = self.0.lock().unwrap();
                    if state.takes_unpair {
                        state.trusted = None;
                    }
                    dict([("Request", "Unpair".into())])
                }
                "StartSession" => {
                    let trusted = self.0.lock().unwrap().trusted.clone();
                    if trusted != Some(text(&request, "HostID")) {
                        dict([("Error", "InvalidHostID".into())])
                    } else {
                        let answer = dict([
                            ("EnableSessionSSL", true.into()),
                            ("SessionID", "SECRETSESSION".into()),
                        ]);
                        write(&mut stream, &answer).await?;
                        stream = self.tls(stream).await?;
                        continue;
                    }
                }
                "StartService" => {
                    let port: u16 = match text(&request, "Service").as_str() {
                        "com.apple.mobile.installation_proxy" => 6001,
                        "com.apple.streaming_zip_conduit" => 6002,
                        "com.apple.amfi.lockdown" => 6003,
                        other => panic!("the watch was asked to start {other}"),
                    };
                    dict([("Port", port.into()), ("EnableServiceSSL", true.into())])
                }
                other => panic!("the watch was asked for {other}"),
            };
            write(&mut stream, &answer).await?;
        }
    }

    fn pair(&self, request: &Dictionary) -> Dictionary {
        let mut state = self.0.lock().unwrap();
        if state.prompts > 0 {
            state.prompts -= 1;
            return dict([("Error", "PairingDialogResponsePending".into())]);
        }
        let record = request["PairRecord"].as_dictionary().unwrap();
        assert!(!record.contains_key("HostPrivateKey"));
        assert_eq!(record["DevicePublicKey"].as_data(), Some(&device_key()[..]));
        state.trusted = Some(text(record, "HostID"));
        // What a watch keeps: the certificate signed for its own key.
        let mut whole = record.clone();
        let key = keys()
            .0
            .to_pkcs8_pem(LineEnding::LF)
            .unwrap()
            .as_bytes()
            .to_vec();
        whole.insert("HostPrivateKey".into(), Value::Data(key));
        let whole = PairingFile::from_value(&Value::Dictionary(whole)).unwrap();
        state.certificate = whole.device_certificate.to_vec();
        dict([("Request", "Pair".into())])
    }

    async fn installer(self, mut stream: Stream) -> Result<()> {
        let request = read(&mut stream).await?;
        let command = text(&request, "Command");
        if command == "Uninstall" {
            let app = text(&request, "ApplicationIdentifier");
            self.note(format!("Uninstall {app}"));
            if self.failed("Uninstall", &mut stream).await? {
                return Ok(());
            }
            write(
                &mut stream,
                &dict([("Status", "RemovingApplication".into())]),
            )
            .await?;
            self.change(|state| state.installed.retain(|installed| *installed != app));
            return write(&mut stream, &dict([("Status", "Complete".into())])).await;
        }
        assert_eq!(command, "Lookup");
        let asked = request["ClientOptions"].as_dictionary().unwrap()["BundleIDs"]
            .as_array()
            .unwrap()
            .clone();
        self.note(format!("Lookup {asked:?}"));
        if self.failed("Lookup", &mut stream).await? {
            return Ok(());
        }
        let installed = self.0.lock().unwrap().installed.clone();
        let found = installed
            .into_iter()
            .filter(|app| asked.contains(&app.as_str().into()))
            .map(|app| {
                (
                    app,
                    Value::Dictionary(dict([("CFBundleVersion", "1".into())])),
                )
            })
            .collect();
        write(
            &mut stream,
            &dict([("LookupResult", Value::Dictionary(found))]),
        )
        .await
    }

    async fn conduit(self, mut stream: Stream) -> Result<()> {
        let Ok(request) = read(&mut stream).await else {
            self.note(CLOSED.into());
            return Ok(());
        };
        self.note(format!("transfer {}", text(&request, "MediaSubdir")));
        if self.failed("transfer", &mut stream).await? {
            return Ok(());
        }
        loop {
            let mut magic = [0; 4];
            stream.read_exact(&mut magic).await?;
            if magic == END {
                break;
            }
            assert_eq!(&magic, b"PK\x03\x04");
            let mut header = [0; 26];
            stream.read_exact(&mut header).await?;
            let number = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
            let length = |at: usize| u16::from_le_bytes(header[at..at + 2].try_into().unwrap());
            let mut name = vec![0; length(22) as usize];
            stream.read_exact(&mut name).await?;
            stream.read_exact(&mut vec![0; length(24) as usize]).await?;
            let mut data = vec![0; number(18) as usize];
            stream.read_exact(&mut data).await?;
            assert_eq!(number(14), number(18), "stored: both sizes are the same");
            assert_eq!(number(10), crc32(&data));
            let file = (String::from_utf8(name)?, data);
            self.0.lock().unwrap().files.push(file);
        }
        self.note("all received".into());
        let progress = |fields| dict([("InstallProgressDict", Value::Dictionary(fields))]);
        match self.fault("install") {
            Some(Fault::Refuse(error)) => {
                let fields = [
                    ("Error", error.into()),
                    ("ErrorDescription", FREE_PROFILE.into()),
                ];
                return write(&mut stream, &progress(dict(fields))).await;
            }
            Some(Fault::Silent) => std::future::pending().await,
            Some(Fault::HangUp) => return Ok(()),
            None => {}
        }
        let half = [
            ("Status", "VerifyingApplication".into()),
            ("PercentComplete", 50.into()),
        ];
        write(&mut stream, &progress(dict(half))).await?;
        sleep(Duration::from_secs(20)).await;
        self.change(|state| state.installed.push(APP.into()));
        write(&mut stream, &dict([("Status", "DataComplete".into())])).await
    }
}

impl Phone for Fake {
    async fn companion(&self) -> Result<Stream> {
        let (ours, theirs) = duplex(1 << 16);
        tokio::spawn(self.clone().iphone(theirs));
        Ok(Box::new(ours))
    }

    async fn connect(&self, port: u16) -> Result<Stream> {
        let watch_port = self.0.lock().unwrap().ports[&port];
        let (ours, theirs) = duplex(1 << 16);
        tokio::spawn(self.clone().watch(watch_port, theirs));
        Ok(Box::new(ours))
    }
}

async fn read(stream: &mut (impl AsyncReadExt + Unpin)) -> Result<Dictionary> {
    let mut body = vec![0; stream.read_u32().await? as usize];
    stream.read_exact(&mut body).await?;
    Ok(plist::from_bytes(&body)?)
}

async fn write(stream: &mut (impl AsyncWriteExt + Unpin), answer: &Dictionary) -> Result<()> {
    let mut body = Vec::new();
    plist::to_writer_xml(&mut body, answer)?;
    stream.write_u32(body.len() as u32).await?;
    stream.write_all(&body).await?;
    Ok(stream.flush().await?)
}

fn text(fields: &Dictionary, key: &str) -> String {
    let value = fields.get(key).and_then(|value| value.as_string());
    value
        .with_context(|| format!("no {key}"))
        .unwrap()
        .to_string()
}

// MARK: - Performing a step

struct Done {
    result: Result<()>,
    printed: String,
}

impl Done {
    fn error(&self) -> String {
        match &self.result {
            Ok(()) => panic!("it went through:\n{}", self.printed),
            Err(error) => format!("{error:#}"),
        }
    }

    fn ok(&self) {
        if let Err(error) = &self.result {
            panic!("{error:#}\n{}", self.printed);
        }
    }
}

async fn perform(fake: &Fake, step: Step) -> Done {
    interrupted(fake, step, std::future::pending()).await
}

async fn interrupted(fake: &Fake, step: Step, interrupt: impl Future<Output = ()>) -> Done {
    let mut relay = Relay::new(fake.clone(), Out::quiet(), WAITS);
    let result = run(&mut relay, &step, interrupt).await;
    Done {
        result,
        printed: relay.out.text(),
    }
}

fn pair(directory: &Path) -> Step {
    Step::Pair {
        directory: directory.into(),
        key: Some(Box::new(keys().0.clone())),
    }
}

fn unpair(directory: &Path) -> Step {
    Step::Unpair {
        directory: directory.into(),
    }
}

fn session(directory: &Path) -> Step {
    Step::Session {
        directory: directory.into(),
        bundle_id: APP.into(),
    }
}

fn reveal(directory: &Path) -> Step {
    Step::Reveal {
        directory: directory.into(),
    }
}

fn uninstall(directory: &Path) -> Step {
    Step::Uninstall {
        directory: directory.into(),
        bundle_id: APP.into(),
    }
}

/// A signed app, with a file large enough to fill the fake's buffers.
fn write_app(directory: &Path) -> std::path::PathBuf {
    let app = directory.join("Hello.app");
    std::fs::create_dir_all(app.join("Frameworks/A.framework")).unwrap();
    let info = dict([
        ("CFBundleIdentifier", APP.into()),
        (
            "CFBundleSupportedPlatforms",
            Value::Array(vec!["WatchOS".into()]),
        ),
    ]);
    plist::to_file_xml(app.join("Info.plist"), &info).unwrap();
    std::fs::write(app.join("embedded.mobileprovision"), "profile").unwrap();
    std::fs::write(app.join("Hello"), vec![7; 300_000]).unwrap();
    std::fs::write(app.join("Frameworks/A.framework/A"), "a").unwrap();
    app
}

fn install(directory: &Path) -> Step {
    Step::Install {
        directory: directory.into(),
        app: App::read(&write_app(directory)).unwrap(),
    }
}

fn record_file(directory: &Path) -> bool {
    Record::exists(directory)
}

// MARK: - The steps

#[tokio::test(start_paused = true)]
async fn query_reads_three_things_with_no_pairing() {
    let fake = Fake::new();
    let done = perform(&fake, Step::Query).await;
    done.ok();
    assert_eq!(
        fake.log()[..6],
        [
            "GetDeviceRegistry",
            "StartForwardingServicePort 62078",
            "QueryType",
            "GetValue ProductType",
            "GetValue ProductVersion",
            "StopForwardingServicePort 62078",
        ]
    );
    fake.check_all_stopped();
    assert!(
        done.printed.contains(r#"Value: "Watch9,9""#),
        "{}",
        done.printed
    );
    assert!(!done.printed.contains(WATCH), "{}", done.printed);
}

#[tokio::test(start_paused = true)]
async fn any_other_number_of_watches_is_refused() {
    for watches in [vec![], vec![WATCH, OTHER]] {
        let fake = Fake::new().with(|state| state.watches = watches);
        let done = perform(&fake, Step::Query).await;
        assert!(done.error().contains("not one"), "{}", done.error());
        assert_eq!(fake.log(), ["GetDeviceRegistry"]);
        assert!(!done.printed.contains("0000"), "{}", done.printed);
    }
}

#[tokio::test(start_paused = true)]
async fn pair_waits_for_the_person_and_makes_a_record_that_opens_a_session() {
    let directory = tempfile::tempdir().unwrap();
    let fake = Fake::new().with(|state| state.prompts = 3);
    let done = perform(&fake, pair(directory.path())).await;
    done.ok();
    let asked = fake.asked();
    assert_eq!(asked.iter().filter(|line| *line == "Pair").count(), 4);
    assert!(!asked.contains(&"StartSession".to_string()));
    fake.check_all_stopped();
    for secret in [WATCH, "02:00:00:00:00:01", "PRIVATE", "CERTIFICATE"] {
        assert!(!done.printed.contains(secret), "{}", done.printed);
    }
    perform(&fake, session(directory.path())).await.ok();
}

#[tokio::test(start_paused = true)]
async fn the_record_is_on_disk_before_the_watch_is_asked() {
    for fault in [
        Fault::Silent,
        Fault::HangUp,
        Fault::Refuse("UserDeniedPairing"),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let fake = Fake::new().with(|state| state.faults = vec![("Pair", fault)]);
        let error = perform(&fake, pair(directory.path())).await.error();
        assert!(error.contains("file is kept"), "{error}");
        assert!(record_file(directory.path()));
        // Asked again, it is the same identity.
        let first = Record::load(directory.path()).unwrap().only(&["HostID"]);
        let fake = Fake::new();
        perform(&fake, pair(directory.path())).await.ok();
        let again = Record::load(directory.path()).unwrap().only(&["HostID"]);
        assert_eq!(first, again);
    }
}

#[tokio::test(start_paused = true)]
async fn pair_ends_when_the_person_never_answers() {
    let directory = tempfile::tempdir().unwrap();
    let fake = Fake::new().with(|state| state.prompts = usize::MAX);
    let start = Instant::now();
    let error = perform(&fake, pair(directory.path())).await.error();
    assert!(error.contains("over 90s"), "{error}");
    assert!(start.elapsed() < Duration::from_secs(100));
    fake.check_all_stopped();
}

#[tokio::test(start_paused = true)]
async fn pair_stops_at_a_device_that_is_not_the_watch() {
    let directory = tempfile::tempdir().unwrap();
    let fake = Fake::new().with(|state| state.udid = OTHER);
    let done = perform(&fake, pair(directory.path())).await;
    assert!(done.error().contains("not the paired watch's"));
    assert!(!fake.asked().contains(&"Pair".to_string()));
    assert!(!record_file(directory.path()));
    assert!(!done.printed.contains(OTHER), "{}", done.printed);
}

#[tokio::test(start_paused = true)]
async fn unpair_deletes_the_file_once_the_watch_refuses_the_record() {
    let directory = tempfile::tempdir().unwrap();
    let fake = Fake::paired(directory.path());
    perform(&fake, unpair(directory.path())).await.ok();
    assert_eq!(fake.asked(), ["Unpair", "StartSession"]);
    assert!(!record_file(directory.path()));
    fake.check_all_stopped();

    // A watch that never took it says so to both requests.
    let fake = Fake::paired(directory.path()).with(|state| {
        state.trusted = None;
        state.faults = vec![("Unpair", Fault::Refuse("InvalidHostID"))];
    });
    perform(&fake, unpair(directory.path())).await.ok();
    assert!(!record_file(directory.path()));
}

#[tokio::test(start_paused = true)]
async fn unpair_keeps_the_file_in_any_other_case() {
    let directory = tempfile::tempdir().unwrap();
    let still = Fake::paired(directory.path()).with(|state| state.takes_unpair = false);
    let error = perform(&still, unpair(directory.path())).await.error();
    assert!(error.contains("still takes the record"), "{error}");
    assert!(record_file(directory.path()));
    for request in ["Unpair", "StartSession"] {
        for fault in [
            Fault::Silent,
            Fault::HangUp,
            Fault::Refuse("PasswordProtected"),
        ] {
            let fake = Fake::paired(directory.path()).with(|state| {
                state.takes_unpair = false;
                state.faults = vec![(request, fault)];
            });
            perform(&fake, unpair(directory.path())).await.error();
            assert!(record_file(directory.path()), "{request}");
            fake.check_all_stopped();
        }
    }
}

#[tokio::test(start_paused = true)]
async fn session_asks_three_things_and_sends_the_installer_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let fake = Fake::paired(directory.path())
        .with(|state| state.installed = vec!["com.example.private".into(), APP.into()]);
    let done = perform(&fake, session(directory.path())).await;
    done.ok();
    // The fake notes the end of a connection a little after it.
    sleep(Duration::from_secs(1)).await;
    let mut asked = fake.asked();
    asked.sort();
    assert_eq!(
        asked,
        [
            "GetValue DeveloperModeStatus",
            "Lookup [String(\"dev.example.hello\")]",
            "StartService com.apple.mobile.installation_proxy",
            "StartService com.apple.streaming_zip_conduit",
            "StartSession",
            CLOSED,
        ]
    );
    fake.check_all_stopped();
    assert!(done.printed.contains("dev.example.hello is installed"));
    for secret in ["private", "SECRETSESSION", "HOST"] {
        assert!(!done.printed.contains(secret), "{}", done.printed);
    }
}

#[tokio::test(start_paused = true)]
async fn session_goes_on_after_a_refusal_and_reports_it() {
    let directory = tempfile::tempdir().unwrap();
    let refused = (
        "StartService com.apple.mobile.installation_proxy",
        Fault::Refuse("InvalidService"),
    );
    let fake = Fake::paired(directory.path()).with(|state| state.faults = vec![refused]);
    let error = perform(&fake, session(directory.path())).await.error();
    assert!(error.contains("InvalidService"), "{error}");
    assert!(
        fake.asked()
            .contains(&"StartService com.apple.streaming_zip_conduit".to_string())
    );
}

#[tokio::test(start_paused = true)]
async fn reveal_sends_action_0_and_nothing_else() {
    let directory = tempfile::tempdir().unwrap();
    let fake = Fake::paired(directory.path());
    perform(&fake, reveal(directory.path())).await.ok();
    let asked = fake.asked();
    assert_eq!(
        asked[..2],
        ["StartSession", "StartService com.apple.amfi.lockdown"]
    );
    assert_eq!(
        asked[2..],
        [format!("amfi {:?}", dict([("action", 0u64.into())]))]
    );
    fake.check_all_stopped();

    let fake = Fake::paired(directory.path()).with(|state| state.reveals = false);
    let error = perform(&fake, reveal(directory.path())).await.error();
    assert!(error.contains("doesn't say"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn install_streams_the_app_once_then_looks_it_up() {
    let directory = tempfile::tempdir().unwrap();
    let fake = Fake::paired(directory.path());
    let done = perform(&fake, install(directory.path())).await;
    done.ok();
    let asked = fake.asked();
    let transfers = asked
        .iter()
        .filter(|line| line.starts_with("transfer"))
        .count();
    assert_eq!(transfers, 1);
    assert!(asked.contains(&"transfer PublicStaging/Hello.app.ipa".to_string()));
    assert_eq!(
        asked.last().unwrap(),
        "Lookup [String(\"dev.example.hello\")]"
    );
    fake.check_all_stopped();
    let state = fake.0.lock().unwrap();
    let names: Vec<&str> = state.files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "META-INF/",
            "META-INF/com.apple.ZipMetadata.plist",
            "Payload/Hello.app/Frameworks/A.framework/A",
            "Payload/Hello.app/Hello",
            "Payload/Hello.app/Info.plist",
            "Payload/Hello.app/embedded.mobileprovision",
        ]
    );
    assert_eq!(state.files[3].1, vec![7; 300_000]);
    let metadata: Dictionary = plist::from_bytes(&state.files[1].1).unwrap();
    let total: usize = state.files[2..].iter().map(|(_, data)| data.len()).sum();
    assert_eq!(metadata["RecordCount"], 6u64.into());
    assert_eq!(metadata["TotalUncompressedBytes"], (total as u64).into());
}

#[tokio::test(start_paused = true)]
async fn install_sends_nothing_without_developer_mode() {
    let directory = tempfile::tempdir().unwrap();
    let fake = Fake::paired(directory.path()).with(|state| state.developer_mode = false);
    let error = perform(&fake, install(directory.path())).await.error();
    assert!(error.contains("Developer Mode is off"), "{error}");
    assert_eq!(
        fake.asked(),
        ["StartSession", "GetValue DeveloperModeStatus"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_refused_install_keeps_the_whole_error() {
    let directory = tempfile::tempdir().unwrap();
    let refused = ("install", Fault::Refuse("ApplicationVerificationFailed"));
    let fake = Fake::paired(directory.path()).with(|state| state.faults = vec![refused]);
    let done = perform(&fake, install(directory.path())).await;
    for text in ["ApplicationVerificationFailed", FREE_PROFILE] {
        assert!(done.error().contains(text), "{}", done.error());
        assert!(done.printed.contains(text), "{}", done.printed);
    }
    // Refused before the app is all sent: the reason is still the watch's, not the broken pipe.
    let early = ("transfer", Fault::Refuse("PackageInspectionFailed"));
    let fake = Fake::paired(directory.path()).with(|state| state.faults = vec![early]);
    let error = perform(&fake, install(directory.path())).await.error();
    assert!(error.contains("PackageInspectionFailed"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn an_app_the_watch_does_not_list_is_not_installed() {
    let directory = tempfile::tempdir().unwrap();
    let fake = Fake::paired(directory.path()).with(|state| state.forgets_app = true);
    let error = perform(&fake, install(directory.path())).await.error();
    assert!(error.contains("doesn't list it"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn uninstall_removes_the_app_it_is_given() {
    let directory = tempfile::tempdir().unwrap();
    let other = "com.example.other".to_string();
    let fake = Fake::paired(directory.path())
        .with(|state| state.installed = vec![other.clone(), APP.into()]);
    perform(&fake, uninstall(directory.path())).await.ok();
    assert_eq!(fake.0.lock().unwrap().installed, [other]);
    fake.check_all_stopped();

    let fake = Fake::paired(directory.path()).with(|state| {
        state.installed = vec![APP.into()];
        state.forgets_app = true;
    });
    let error = perform(&fake, uninstall(directory.path())).await.error();
    assert!(error.contains("still lists it"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn a_record_is_for_one_watch() {
    let directory = tempfile::tempdir().unwrap();
    for step in [session, reveal, uninstall, unpair, install, pair] {
        let fake = Fake::paired(directory.path()).with(|state| {
            state.watches = vec![OTHER];
            state.udid = OTHER;
        });
        let error = perform(&fake, step(directory.path())).await.error();
        assert!(error.contains("another watch"), "{error}");
        let sent = ["Pair", "Unpair", "StartSession"];
        assert!(
            !fake
                .asked()
                .iter()
                .any(|line| sent.contains(&line.as_str()))
        );
    }
}

// MARK: - When it goes wrong

/// Each step's own request: refused, never answered, and cut. In all cases the step fails in
/// time, says why, asks once, and leaves no forward.
#[tokio::test(start_paused = true)]
async fn every_step_ends_well_when_its_request_does_not() {
    type Make = fn(&Path) -> Step;
    let steps: [(&'static str, Make); 8] = [
        ("QueryType", |_| Step::Query),
        ("StartForwardingServicePort 62078", |_| Step::Query),
        ("Pair", pair),
        ("Unpair", unpair),
        ("Lookup", session),
        ("amfi", reveal),
        ("install", install),
        ("Uninstall", uninstall),
    ];
    for (request, make) in steps {
        let faults = [
            (Fault::Refuse("SomeRefusal"), "SomeRefusal"),
            (Fault::Silent, "time-out"),
            (Fault::HangUp, "closed the connection"),
        ];
        for (fault, words) in faults {
            let directory = tempfile::tempdir().unwrap();
            let fake = Fake::paired(directory.path()).with(|state| {
                state.takes_unpair = false;
                state.faults = vec![(request, fault)];
            });
            let start = Instant::now();
            let done = perform(&fake, make(directory.path())).await;
            let error = done.error();
            // What the watch thinks of the record settles `unpair`, not its first refusal.
            if !(request == "Unpair" && words == "SomeRefusal") {
                assert!(error.contains(words), "{request}: {error}");
            }
            assert!(
                start.elapsed() <= Duration::from_secs(95),
                "{request}: {error}"
            );
            let first = request.split(' ').next().unwrap();
            let times = fake
                .log()
                .iter()
                .filter(|line| line.starts_with(first))
                .count();
            assert!(
                times <= 1 || first.starts_with("Start"),
                "{request}: {times}"
            );
            fake.check_all_stopped();
        }
    }
}

#[tokio::test(start_paused = true)]
async fn one_silent_read_ends_before_the_step_does() {
    let fake = Fake::new().with(|state| state.faults = vec![("QueryType", Fault::Silent)]);
    let error = perform(&fake, Step::Query).await.error();
    assert_eq!(error, "QueryType: time-out: no answer in 10s");
}

#[tokio::test(start_paused = true)]
async fn an_interrupt_stops_the_forwards_too() {
    let directory = tempfile::tempdir().unwrap();
    let steps = [
        ("Pair", pair(directory.path()), "`unpair` removes both"),
        (
            "install",
            install(directory.path()),
            "`uninstall` removes it",
        ),
        (
            "StartForwardingServicePort 62078",
            Step::Query,
            "nothing was written",
        ),
    ];
    for (request, step, words) in steps {
        let fake = Fake::paired(directory.path())
            .with(|state| state.faults = vec![(request, Fault::Silent)]);
        let done = interrupted(&fake, step, sleep(Duration::from_secs(8))).await;
        let error = done.error();
        assert!(
            error.contains("interrupted") && error.contains(words),
            "{error}"
        );
        fake.check_all_stopped();
    }
}

#[tokio::test(start_paused = true)]
async fn a_forward_that_may_be_left_is_said() {
    for fault in [Fault::Silent, Fault::HangUp, Fault::Refuse("NoSocket")] {
        let fake = Fake::new()
            .with(|state| state.faults = vec![("StopForwardingServicePort 62078", fault)]);
        let error = perform(&fake, Step::Query).await.error();
        assert!(error.contains("62078: unplug it"), "{error}");
    }
}

// MARK: - The rest

#[test]
fn what_names_a_device_or_a_person_is_masked() {
    for secret in [
        WATCH,
        "0123456789abcdef0123456789abcdef01234567",
        "6F1D2C3B-0000-4000-8000-1234567890AB",
        "a0:b1:c2:d3:e4:f5",
        "TEAMID1234",
        "FAKE0SERIAL1",
    ] {
        let line = mask(&format!("at /var/{secret}/x.app: \"{secret}\", {secret}."));
        assert_eq!(line, "at /var/<masked>/x.app: \"<masked>\", <masked>.");
    }
    let kept = "MIInstallerErrorDomain Code=111 com.apple.mobile.lockdown Watch9,9 0x1234 62078";
    assert_eq!(mask(kept), kept);
    let out = Out::quiet();
    out.hide("odd name");
    out.say("the odd name here");
    assert_eq!(out.text(), "the <masked> here");
}

#[test]
fn an_answer_hides_the_fields_that_tell() {
    let answer = dict([
        ("DeviceName", "Watch of someone".into()),
        ("Key", "UniqueDeviceID".into()),
        ("HostCertificate", "short".into()),
        ("Value", Value::Data(vec![1; 9])),
    ]);
    let shown = crate::mask::show(&answer);
    assert_eq!(
        shown,
        r#"{DeviceName: <masked>, Key: "UniqueDeviceID", HostCertificate: <masked>, Value: <9 bytes>}"#
    );
}

#[test]
fn crc32_is_the_zip_one() {
    assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
}

#[test]
fn only_a_signed_watch_app_is_read() {
    let directory = tempfile::tempdir().unwrap();
    let app = write_app(directory.path());
    let error = |path: &Path| format!("{:#}", App::read(path).err().expect("it was read"));
    assert!(error(directory.path()).contains("not an .app"));
    std::fs::remove_file(app.join("embedded.mobileprovision")).unwrap();
    assert!(error(&app).contains("not signed"));
    let phone = dict([(
        "CFBundleSupportedPlatforms",
        Value::Array(vec!["iPhoneOS".into()]),
    )]);
    plist::to_file_xml(app.join("Info.plist"), &phone).unwrap();
    assert!(error(&app).contains("not built for a watch"));
}

#[test]
fn the_command_line_asks_for_what_it_must() {
    let parse = |line: &str| Args::try_parse_from(line.split(' '));
    assert!(parse("probe query").is_err(), "no --udid");
    assert!(
        parse("probe --udid X pair --record d").is_err(),
        "no --yes-write-trust-record"
    );
    assert!(parse("probe --udid X uninstall --record d --bundle-id *").is_err());
    assert!(
        parse("probe --udid X session --record d").is_err(),
        "no --bundle-id"
    );
    assert!(parse("probe --udid X query").is_ok());

    let repository = tempfile::tempdir().unwrap();
    std::fs::create_dir(repository.path().join(".git")).unwrap();
    let inside = repository.path().join("keys");
    let line = [
        "probe",
        "--udid",
        "X",
        "pair",
        "--yes-write-trust-record",
        "--record",
    ];
    let args = Args::try_parse_from(
        line.into_iter()
            .map(Into::into)
            .chain([inside.into_os_string()]),
    );
    let error = command_step(args.unwrap().command)
        .err()
        .expect("it was accepted");
    assert!(error.to_string().contains("git repository"), "{error}");
}
