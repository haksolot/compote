//! The watch app's way against a fake iPhone and watch, TLS included, on a paused clock.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

use idevice::{Idevice, pairing_file::PairingFile, syslog_relay::SyslogRelayClient};
use rsa::{
    RsaPrivateKey, RsaPublicKey,
    pkcs1::EncodeRsaPublicKey,
    pkcs8::{EncodePrivateKey, LineEnding},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};
use tokio_rustls::{TlsAcceptor, rustls};

use super::{conduit::END, conduit::crc32, *};
use crate::{consent::NotAllowed, store};

const IPHONE: &str = "00008110-000000000000001E";
const WATCH: &str = "00008030-001A2B3C4D5E802E";
const OTHER: &str = "00008110-001A2B3C00000000";
const APP: &str = "dev.example.hello";
const CLOSED: &str = "the conduit was closed, nothing sent";
const FREE_PROFILE: &str = "The bundle being installed is authorized by a free provisioning \
    profile, but apps validated by those are not allowed to be installed from this source.";

/// What the watch answers while the iPhone installs the app too, as seen on one.
const HELD: &str = "Error Domain=IXErrorDomain Code=48 \"Coordinator found for \
    [dev.example.hello/Invalid] with UUID 00000000-0000-0000-0000-000000000000 was process-scoped, \
    but not for client streaming_zip_conduit (pid 369).\" UserInfo={FunctionName=-[IXSCoordinatorManager \
    _lookupCoordinatorForIdentity:checkingScopeForConnection:error:], NSLocalizedFailureReason=A \
    coordinated install exists for this identity, but it's scoped to a different process., \
    SourceFileLine=407}";
/// What it told the iPhone's own install when the app was removed under it.
const CANCELED: &str = "Error Domain=IXErrorDomain Code=24 \"Client appconduitd (pid 265) requested \
    uninstall for dev.example.hello\" UserInfo={SourceFileLine=197, \
    NSLocalizedFailureReason=Uninstall requested error.}";

/// How long an install of the iPhone's stays stuck, as seen.
const STUCK: Duration = Duration::from_secs(298);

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
    /// How long an install takes.
    installs_in: Duration,
    /// When the iPhone's own install of the app begins and ends: it holds the app meanwhile.
    attempt: Option<(Instant, Instant)>,
    /// compote's transfer came in the middle of it, and it then stays stuck.
    disturbed: bool,
    /// When the iPhone, no longer trusting the app, removes it from the watch.
    removal: Option<Instant>,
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
            installs_in: Duration::from_secs(20),
            attempt: None,
            disturbed: false,
            removal: None,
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

    /// Whether the iPhone's own install holds the app. Asking is what disturbs it.
    fn holds(&self) -> bool {
        let mut state = self.0.lock().unwrap();
        let Some((start, end)) = state.attempt else {
            return false;
        };
        let now = Instant::now();
        let held = start <= now && now < end;
        if held && !state.disturbed {
            state.disturbed = true;
            state.attempt = Some((start, end.max(start + STUCK)));
        }
        held
    }

    /// The iPhone's log, from now on: what it says of its work on the app, as it happens.
    async fn write_log(self, mut stream: DuplexStream) -> Result<()> {
        let mut said = Instant::now();
        loop {
            sleep(Duration::from_millis(100)).await;
            let now = Instant::now();
            let (attempt, removal) = {
                let state = self.0.lock().unwrap();
                (state.attempt, state.removal)
            };
            let second = Duration::from_secs(1);
            let mut lines = vec![(now, "SpringBoard[1]", "dev.example.hello: noise")];
            if let Some((start, end)) = attempt {
                lines.push((
                    start,
                    "appconduitd(M)[2]",
                    "dev.example.hello: Sending install start",
                ));
                lines.push((
                    end,
                    "appconduitd(M)[2]",
                    "Failed to install app dev.example.hello : Error",
                ));
                lines.push((
                    end + second,
                    "appconduitd(M)[2]",
                    "Setting state to installed for dev.example.hello",
                ));
            }
            if let Some(at) = removal {
                lines.push((
                    at - 3 * second,
                    "appconduitd(M)[2]",
                    "dev.example.hello: app is no longer trusted so removing from watch",
                ));
                lines.push((
                    at - Duration::from_millis(100),
                    "appconduitd(M)[2]",
                    "Setting state to removed for dev.example.hello",
                ));
            }
            for (at, process, words) in lines {
                if said < at && at <= now {
                    let line = format!("Dec 24 12:00:00 iPhone {process} <Notice>: {words}\n\0");
                    stream.write_all(line.as_bytes()).await?;
                }
            }
            said = now;
            self.removes();
        }
    }

    /// Whether the iPhone's removal of the app is due. It happens once.
    fn removes(&self) -> bool {
        let mut state = self.0.lock().unwrap();
        let due = state.removal.is_some_and(|at| at <= Instant::now());
        if due {
            state.removal = None;
            state.installed.retain(|app| app != APP);
        }
        due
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
            .find(|(name, _)| {
                *name == request
                    || request
                        .strip_prefix(*name)
                        .is_some_and(|rest| rest.starts_with(' '))
            })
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
        let command = field(&request, "Command");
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
            let what = field(&request, "Request");
            let name = match what.as_str() {
                "GetValue" => format!("GetValue {}", field(&request, "Key")),
                "StartService" => format!("StartService {}", field(&request, "Service")),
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
                    let key = field(&request, "Key");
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
                    if trusted != Some(field(&request, "HostID")) {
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
                    let port: u16 = match field(&request, "Service").as_str() {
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
        for key in record.keys() {
            assert!(!key.contains("PrivateKey"), "{key} was sent");
        }
        assert_eq!(record["DevicePublicKey"].as_data(), Some(&device_key()[..]));
        state.trusted = Some(field(record, "HostID"));
        // What a watch keeps: the certificate signed for its own key.
        let mut whole = record.clone();
        let key = keys()
            .0
            .to_pkcs8_pem(LineEnding::LF)
            .unwrap()
            .as_bytes()
            .to_vec();
        whole.insert("HostPrivateKey".into(), Value::Data(key.clone()));
        whole.insert("RootPrivateKey".into(), Value::Data(key));
        let whole = PairingFile::from_value(&Value::Dictionary(whole)).unwrap();
        state.certificate = whole.device_certificate.to_vec();
        dict([("Request", "Pair".into())])
    }

    async fn installer(self, mut stream: Stream) -> Result<()> {
        let request = read(&mut stream).await?;
        let command = field(&request, "Command");
        if command == "Uninstall" {
            let app = field(&request, "ApplicationIdentifier");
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
        self.removes();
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
        self.note(format!("transfer {}", field(&request, "MediaSubdir")));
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
        let internal = |text: &str| {
            progress(dict([
                ("Error", "APIInternalError".into()),
                ("ErrorDescription", text.into()),
            ]))
        };
        if self.holds() {
            return write(&mut stream, &internal(HELD)).await;
        }
        let half = [
            ("Status", "VerifyingApplication".into()),
            ("PercentComplete", 50.into()),
        ];
        write(&mut stream, &progress(dict(half))).await?;
        let wait = self.0.lock().unwrap().installs_in;
        sleep(wait).await;
        if self.removes() {
            return write(&mut stream, &internal(CANCELED)).await;
        }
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

    async fn log(&self) -> Result<SyslogRelayClient> {
        let (ours, theirs) = duplex(1 << 16);
        match self.fault("log") {
            Some(Fault::Silent) => std::future::pending().await,
            Some(_) => drop(theirs),
            None => drop(tokio::spawn(self.clone().write_log(theirs))),
        }
        Ok(SyslogRelayClient::new(Idevice::new(Box::new(ours), "")))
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

fn field(fields: &Dictionary, key: &str) -> String {
    let value = fields.get(key).and_then(|value| value.as_string());
    value
        .with_context(|| format!("no {key}"))
        .unwrap()
        .to_string()
}

// MARK: - The person

struct FakePerson {
    trusts: bool,
    wants_reveal: bool,
    asked: RefCell<Vec<&'static str>>,
    said: RefCell<Vec<String>>,
    /// How many times the app was shown as all sent.
    sent: Cell<usize>,
    /// When a visit of the watch is interrupted.
    interrupt: Option<Duration>,
}

fn person() -> FakePerson {
    FakePerson {
        trusts: true,
        wants_reveal: false,
        asked: RefCell::default(),
        said: RefCell::default(),
        sent: Cell::default(),
        interrupt: None,
    }
}

impl FakePerson {
    fn said(&self, words: &str) -> bool {
        self.said.borrow().iter().any(|line| line.contains(words))
    }
}

impl Person for FakePerson {
    async fn trust(&self) -> Result<()> {
        self.asked.borrow_mut().push("trust");
        match self.trusts {
            true => Ok(()),
            false => Err(NotAllowed::new("not confirmed".into()).into()),
        }
    }

    async fn reveal(&self) -> Result<bool> {
        self.asked.borrow_mut().push("reveal");
        Ok(self.wants_reveal)
    }

    fn say(&self, line: &str) {
        self.said.borrow_mut().push(line.into());
    }

    fn progress(&self, percent: u64) {
        assert!(percent <= 100);
        self.sent.set(self.sent.get() + usize::from(percent == 100));
    }

    async fn interrupted(&self) {
        match self.interrupt {
            Some(after) => sleep(after).await,
            None => std::future::pending().await,
        }
    }
}

// MARK: - Doing it

/// A signed watch app, with a file large enough to fill the fake's buffers.
fn write_app(directory: &Path) -> PathBuf {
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

async fn install(fake: &Fake, config: &Path, person: &FakePerson) -> Result<()> {
    let app = write_app(config);
    let mut watch = WatchApps::open(fake, config, IPHONE, person, WAITS).await?;
    watch.install(&app, None).await.map(|_| ())
}

async fn uninstall(fake: &Fake, config: &Path) -> Result<bool> {
    let person = person();
    let mut watch = WatchApps::open(fake, config, IPHONE, &person, WAITS).await?;
    watch.uninstall(APP).await
}

async fn forget(fake: &Fake, config: &Path) -> Result<bool> {
    let person = person();
    let mut watch = WatchApps::open(fake, config, IPHONE, &person, WAITS).await?;
    watch.forget().await
}

fn text<T>(done: Result<T>) -> String {
    match done {
        Ok(_) => panic!("it went through"),
        Err(error) => format!("{error:#}"),
    }
}

fn has_record(config: &Path) -> bool {
    store::watch_pairing_path(config, WATCH).is_file()
}

fn config() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn count(lines: &[String], what: &str) -> usize {
    lines.iter().filter(|line| line.starts_with(what)).count()
}

// MARK: - Installing

#[tokio::test(start_paused = true)]
async fn the_first_time_the_person_then_the_watch_are_asked() {
    let config = config();
    let (fake, person) = (Fake::new().with(|state| state.prompts = 3), person());
    install(&fake, config.path(), &person).await.unwrap();
    assert_eq!(*person.asked.borrow(), ["trust"]);
    assert!(person.said("Accept on the Apple Watch"));
    assert_eq!(count(&fake.asked(), "Pair"), 4);
    assert_eq!(fake.0.lock().unwrap().installed, [APP]);
    fake.check_all_stopped();
    // An update asks nothing.
    let person = self::person();
    install(&fake, config.path(), &person).await.unwrap();
    assert!(person.asked.borrow().is_empty());
    assert_eq!(count(&fake.asked(), "Pair"), 4);
}

#[tokio::test(start_paused = true)]
async fn without_a_yes_the_watch_is_not_reached() {
    let config = config();
    let (fake, mut person) = (Fake::new(), person());
    person.trusts = false;
    let error = install(&fake, config.path(), &person).await.unwrap_err();
    assert!(error.is::<NotAllowed>(), "{error:#}");
    assert_eq!(fake.log(), ["GetDeviceRegistry"]);
    assert!(!has_record(config.path()));
}

#[tokio::test(start_paused = true)]
async fn the_app_is_streamed_once_then_looked_up() {
    let config = config();
    let fake = Fake::paired(config.path());
    install(&fake, config.path(), &person()).await.unwrap();
    let asked = fake.asked();
    assert_eq!(count(&asked, "transfer PublicStaging/Hello.app.ipa"), 1);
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
async fn a_watch_that_forgot_compote_is_asked_again() {
    let config = config();
    let fake = Fake::paired(config.path()).with(|state| state.trusted = None);
    let person = person();
    install(&fake, config.path(), &person).await.unwrap();
    assert_eq!(*person.asked.borrow(), ["trust"]);
    let asked = fake.asked();
    let order: Vec<&str> = asked
        .iter()
        .map(String::as_str)
        .filter(|line| ["StartSession", "Pair"].contains(line))
        .collect();
    assert_eq!(order, ["StartSession", "Pair", "StartSession"]);
    fake.check_all_stopped();
}

#[tokio::test(start_paused = true)]
async fn developer_mode_is_explained_and_shown_only_if_wanted() {
    for wants_reveal in [false, true] {
        let config = config();
        let fake = Fake::paired(config.path()).with(|state| state.developer_mode = false);
        let mut person = person();
        person.wants_reveal = wants_reveal;
        let error = text(install(&fake, config.path(), &person).await);
        for words in ["Privacy & Security > Developer Mode", "Nothing was sent"] {
            assert!(error.contains(words), "{error}");
        }
        assert_eq!(*person.asked.borrow(), ["reveal"]);
        assert_eq!(count(&fake.asked(), "transfer"), 0);
        // 1 and 2 would turn it on.
        let action = format!("amfi {:?}", dict([("action", 0u64.into())]));
        let sent: Vec<String> = fake.asked();
        let sent: Vec<&String> = sent
            .iter()
            .filter(|line| line.starts_with("amfi"))
            .collect();
        match wants_reveal {
            true => assert_eq!(sent, [&action]),
            false => assert!(sent.is_empty()),
        }
        assert_eq!(person.said("now shows"), wants_reveal);
        fake.check_all_stopped();
    }
}

#[tokio::test(start_paused = true)]
async fn any_other_number_of_watches_is_refused() {
    for (watches, words) in [
        (vec![], "No Apple Watch is paired"),
        (vec![WATCH, OTHER], "2 Apple Watches are paired"),
        (vec!["../x"], "no usable UDID"),
    ] {
        let config = config();
        let fake = Fake::new().with(|state| state.watches = watches);
        let error = text(install(&fake, config.path(), &person()).await);
        assert!(error.contains(words), "{error}");
        assert_eq!(fake.log(), ["GetDeviceRegistry"]);
    }
}

#[tokio::test(start_paused = true)]
async fn another_watch_that_answers_is_not_paired() {
    let config = config();
    let fake = Fake::new().with(|state| state.udid = OTHER);
    let error = text(install(&fake, config.path(), &person()).await);
    assert!(error.contains("not the one paired"), "{error}");
    assert_eq!(count(&fake.asked(), "Pair"), 0);
    assert!(!has_record(config.path()));
}

// MARK: - When it goes wrong

/// What the person reads, for each way the watch has to say no or nothing.
#[tokio::test(start_paused = true)]
async fn each_failure_says_what_to_do_and_leaves_no_forward() {
    use Fault::*;
    type Case = (bool, &'static str, Fault, &'static str);
    let cases: [Case; 13] = [
        // Locked, or restarting.
        (true, "StartSession", Silent, "Unlock it"),
        (
            true,
            "StartSession",
            Refuse("PasswordProtected"),
            "is locked",
        ),
        (
            true,
            "StartSession",
            HangUp,
            "connection to the Apple Watch was cut",
        ),
        (false, "GetValue DevicePublicKey", Silent, "Unlock it"),
        (false, "Pair", Refuse("PasswordProtected"), "is locked"),
        (
            false,
            "Pair",
            Refuse("UserDeniedPairing"),
            "told not to trust compote",
        ),
        (false, "Pair", Silent, "Unlock it"),
        (
            false,
            "Pair",
            HangUp,
            "connection to the Apple Watch was cut",
        ),
        (
            true,
            "StartForwardingServicePort 62078",
            Refuse("NoSocket"),
            "NoSocket",
        ),
        (
            true,
            "install",
            Refuse("ApplicationVerificationFailed"),
            FREE_PROFILE,
        ),
        (true, "install", Silent, "may still finish installing"),
        (true, "install", HangUp, "may still finish installing"),
        // Refused before the app is all sent: the reason is still the watch's.
        (
            true,
            "transfer",
            Refuse("PackageInspectionFailed"),
            "PackageInspectionFailed",
        ),
    ];
    for (paired, request, fault, words) in cases {
        let config = config();
        let fake = match paired {
            true => Fake::paired(config.path()),
            false => Fake::new(),
        };
        let fake = fake.with(|state| state.faults = vec![(request, fault)]);
        let person = person();
        let start = Instant::now();
        let error = text(install(&fake, config.path(), &person).await);
        assert!(error.contains(words), "{request}: {error}");
        assert!(start.elapsed() < Duration::from_secs(150), "{request}");
        // No silent second try.
        assert!(count(&fake.log(), request) <= 1, "{request}");
        assert!(!person.said("warning"), "{:?}", person.said);
        fake.check_all_stopped();
        assert!(!relay::left(config.path(), IPHONE), "{request}");
    }
}

#[tokio::test(start_paused = true)]
async fn nobody_answers_on_the_watch() {
    let config = config();
    let fake = Fake::new().with(|state| state.prompts = usize::MAX);
    let start = Instant::now();
    let error = text(install(&fake, config.path(), &person()).await);
    assert!(
        error.contains("Nobody answered on the Apple Watch"),
        "{error}"
    );
    assert!(start.elapsed() < Duration::from_secs(150));
    fake.check_all_stopped();
}

#[tokio::test(start_paused = true)]
async fn an_app_the_watch_does_not_list_is_not_installed() {
    let config = config();
    let fake = Fake::paired(config.path()).with(|state| state.forgets_app = true);
    let error = text(install(&fake, config.path(), &person()).await);
    assert!(error.contains("doesn't list it"), "{error}");
}

// MARK: - The iPhone acts on the watch too

fn seconds(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

/// A paired watch that has the app, just updated on the iPhone: its own install begins in 2 s,
/// and the watch refuses it 3 s later.
fn updated(config: &Path) -> Fake {
    let start = Instant::now() + seconds(2);
    Fake::paired(config).with(|state| {
        state.installed = vec![APP.into()];
        state.attempt = Some((start, start + seconds(3)));
    })
}

#[tokio::test(start_paused = true)]
async fn compote_stays_away_from_the_iphone_s_own_install() {
    for fault in [None, Some(Fault::HangUp), Some(Fault::Silent)] {
        let config = config();
        let fake = updated(config.path());
        // Without the log, a fixed time does it.
        let fake = fake.with(|state| state.faults.extend(fault.map(|fault| ("log", fault))));
        let start = Instant::now();
        let person = person();
        install(&fake, config.path(), &person).await.unwrap();
        assert_eq!(count(&fake.asked(), "transfer"), 1);
        assert!(start.elapsed() < seconds(45), "{:?}", start.elapsed());
        assert!(!fake.0.lock().unwrap().disturbed);
        fake.check_all_stopped();
    }
}

#[tokio::test(start_paused = true)]
async fn a_stuck_install_is_waited_for() {
    for deaf in [false, true] {
        let config = config();
        // Begun by an earlier update: nothing in the log until it ends.
        let now = Instant::now();
        let fake = Fake::paired(config.path()).with(|state| {
            state.attempt = Some((now - seconds(1), now + STUCK));
            if deaf {
                state.faults = vec![("log", Fault::HangUp)];
            }
        });
        let person = person();
        install(&fake, config.path(), &person).await.unwrap();
        assert!(now.elapsed() < STUCK + seconds(70), "{:?}", now.elapsed());
        assert!(count(&fake.asked(), "transfer") <= 12);
        // One line, which says how long, and one progress.
        assert_eq!(person.said.borrow().len(), 1, "{:?}", person.said);
        assert!(person.said("up to 6 minutes"));
        assert!(person.said("Nothing is broken"));
        assert_eq!(person.sent.get(), 1);
        fake.check_all_stopped();
    }
}

#[tokio::test(start_paused = true)]
async fn an_install_that_gets_stuck_by_itself_is_not_disturbed() {
    let config = config();
    let fake = updated(config.path()).with(|state| {
        let (start, _) = state.attempt.unwrap();
        state.attempt = Some((start, start + STUCK));
    });
    let start = Instant::now();
    let person = person();
    install(&fake, config.path(), &person).await.unwrap();
    assert!(start.elapsed() < STUCK + seconds(45));
    assert_eq!(count(&fake.asked(), "transfer"), 1);
    assert!(person.said("up to 6 minutes"));
}

#[tokio::test(start_paused = true)]
async fn an_iphone_that_never_ends_is_an_error_that_starts_with_its_meaning() {
    let config = config();
    let start = Instant::now();
    let fake = Fake::paired(config.path())
        .with(|state| state.attempt = Some((start, start + seconds(86_400))));
    let error = text(install(&fake, config.path(), &person()).await);
    assert!(start.elapsed() > STUCK);
    assert!(start.elapsed() < WAITS.busy + seconds(30));
    assert!(error.starts_with("The iPhone is still"), "{error}");
    assert!(error.contains("after 6 minutes"), "{error}");
    assert!(
        error.contains("IXErrorDomain 48: Coordinator found"),
        "{error}"
    );
    for noise in ["UserInfo", "SourceFileLine", "Error Domain"] {
        assert!(!error.contains(noise), "{error}");
    }
    fake.check_all_stopped();
}

#[tokio::test(start_paused = true)]
async fn an_app_the_iphone_removes_is_installed_after_that() {
    let config = config();
    let removal = Instant::now() + seconds(4);
    let fake = Fake::paired(config.path()).with(|state| {
        state.installed = vec![APP.into()];
        state.removal = Some(removal);
    });
    install(&fake, config.path(), &person()).await.unwrap();
    assert_eq!(count(&fake.asked(), "transfer"), 1);
    assert_eq!(fake.0.lock().unwrap().installed, [APP]);
}

#[tokio::test(start_paused = true)]
async fn an_app_the_iphone_removes_later_is_installed_again() {
    // While compote installs it, and just after. The log is what would have told.
    for (installs_in, removal) in [(20, 25), (2, 18)] {
        let config = config();
        let removal = Instant::now() + seconds(removal);
        let fake = Fake::paired(config.path()).with(|state| {
            state.installed = vec![APP.into()];
            state.installs_in = seconds(installs_in);
            state.removal = Some(removal);
            state.faults = vec![("log", Fault::HangUp)];
        });
        install(&fake, config.path(), &person()).await.unwrap();
        // Whatever the iPhone still had to do is done.
        sleep(seconds(60)).await;
        fake.removes();
        assert!(fake.0.lock().unwrap().installed.contains(&APP.to_string()));
        assert_eq!(count(&fake.asked(), "transfer"), 2, "{installs_in}");
        fake.check_all_stopped();
    }
}

#[tokio::test(start_paused = true)]
async fn the_build_the_watch_has_is_not_sent_again() {
    let config = config();
    let fake = Fake::paired(config.path());
    let person = person();
    let app = write_app(config.path());
    let mut watch = WatchApps::open(&fake, config.path(), IPHONE, &person, WAITS)
        .await
        .unwrap();
    let first = watch.install(&app, None).await.unwrap();
    assert!(!first.kept);
    let again = watch.install(&app, Some(first.build)).await.unwrap();
    assert!(again.kept);
    assert_eq!(count(&fake.asked(), "transfer"), 1);
    // Removed meanwhile, or changed.
    fake.0.lock().unwrap().installed.clear();
    let again = watch.install(&app, Some(first.build)).await.unwrap();
    assert!(!again.kept);
    std::fs::write(app.join("Hello"), "another build").unwrap();
    let other = watch.install(&app, Some(first.build)).await.unwrap();
    assert!(!other.kept);
    assert_ne!(other.build, first.build);
    assert_eq!(count(&fake.asked(), "transfer"), 3);
}

#[tokio::test(start_paused = true)]
async fn waiting_for_the_iphone_can_be_interrupted() {
    let config = config();
    let start = Instant::now();
    let fake = updated(config.path()).with(|state| {
        let (start, _) = state.attempt.unwrap();
        state.attempt = Some((start, start + STUCK));
    });
    let mut person = person();
    person.interrupt = Some(seconds(4));
    let error = text(install(&fake, config.path(), &person).await);
    assert!(error.contains("interrupted"), "{error}");
    assert!(start.elapsed() < seconds(20));
    assert_eq!(count(&fake.asked(), "transfer"), 0);
    fake.check_all_stopped();
}

#[tokio::test(start_paused = true)]
async fn an_iphone_unplugged_midway_is_one_message_and_its_ports_are_stopped_later() {
    let config = config();
    let gone = [
        ("transfer", Fault::HangUp),
        ("StopForwardingServicePort", Fault::HangUp),
    ];
    let fake = Fake::paired(config.path()).with(|state| state.faults = gone.to_vec());
    let person = person();
    let error = text(install(&fake, config.path(), &person).await);
    assert!(error.contains("The iPhone no longer answers"), "{error}");
    assert!(!person.said("warning"), "{:?}", person.said);
    assert!(relay::left(config.path(), IPHONE));

    // Plugged in again: any command that reaches it stops them, and only once.
    let fake = Fake::new();
    end_leftovers(&fake, config.path(), IPHONE).await;
    let mut log = fake.log();
    log.sort();
    assert_eq!(
        log,
        [
            "StopForwardingServicePort 6002",
            "StopForwardingServicePort 62078"
        ]
    );
    assert!(!relay::left(config.path(), IPHONE));
    end_leftovers(&fake, config.path(), IPHONE).await;
    assert_eq!(fake.log().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_leftover_the_iphone_no_longer_knows_is_forgotten() {
    for (fault, kept) in [(Fault::Refuse("Unknown"), false), (Fault::Silent, true)] {
        let config = config();
        let note = store::watch_forwards_path(config.path(), IPHONE);
        std::fs::create_dir_all(note.parent().unwrap()).unwrap();
        std::fs::write(&note, "62078\n").unwrap();
        let fake =
            Fake::new().with(|state| state.faults = vec![("StopForwardingServicePort", fault)]);
        end_leftovers(&fake, config.path(), IPHONE).await;
        assert_eq!(relay::left(config.path(), IPHONE), kept);
    }
}

#[tokio::test(start_paused = true)]
async fn a_port_left_open_after_a_success_is_only_a_warning() {
    let config = config();
    let fault = ("StopForwardingServicePort", Fault::Refuse("NoSocket"));
    let fake = Fake::paired(config.path()).with(|state| state.faults = vec![fault]);
    let person = person();
    install(&fake, config.path(), &person).await.unwrap();
    assert!(person.said("warning: the iPhone didn't confirm"));
    assert!(relay::left(config.path(), IPHONE));
}

#[tokio::test(start_paused = true)]
async fn two_computers_programs_do_not_share_the_watch() {
    let config = config();
    let fake = Fake::paired(config.path());
    let person = person();
    let first = WatchApps::open(&fake, config.path(), IPHONE, &person, WAITS).await;
    let error = text(install(&fake, config.path(), &person).await);
    assert!(error.contains("another compote"), "{error}");
    drop(first);
    install(&fake, config.path(), &person).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn an_interruption_stops_the_forwards_too() {
    for (request, paired) in [("Pair", false), ("install", true)] {
        let config = config();
        let fake = match paired {
            true => Fake::paired(config.path()),
            false => Fake::new(),
        };
        let fake = fake.with(|state| state.faults = vec![(request, Fault::Silent)]);
        let mut person = person();
        person.interrupt = Some(Duration::from_secs(8));
        let error = text(install(&fake, config.path(), &person).await);
        assert!(error.contains("interrupted"), "{error}");
        assert_eq!(count(&fake.asked(), request).min(1), usize::from(!paired));
        fake.check_all_stopped();
        // What was being asked of the watch can still be undone.
        assert!(has_record(config.path()));
    }
}

#[tokio::test(start_paused = true)]
async fn looking_for_an_app_asks_nothing() {
    let config = config();
    let person = person();
    let has = async |fake: &Fake| {
        let mut watch = WatchApps::open(fake, config.path(), IPHONE, &person, WAITS).await?;
        watch.has(APP).await
    };
    let error = text(has(&Fake::new()).await);
    assert!(error.contains("doesn't trust compote"), "{error}");
    let fake = Fake::paired(config.path());
    assert!(!has(&fake).await.unwrap());
    let fake = fake.with(|state| state.installed = vec![APP.into()]);
    assert!(has(&fake).await.unwrap());
    fake.check_all_stopped();
    let fake = fake.with(|state| state.trusted = None);
    let error = text(has(&fake).await);
    assert!(error.contains("no longer trusts compote"), "{error}");
    assert_eq!(count(&fake.asked(), "Pair"), 0);
    assert!(person.asked.borrow().is_empty());
}

// MARK: - Undoing

#[tokio::test(start_paused = true)]
async fn forgetting_is_checked_before_the_record_goes() {
    let config = config();
    let fake = Fake::paired(config.path());
    assert!(forget(&fake, config.path()).await.unwrap());
    assert_eq!(fake.asked(), ["Unpair", "StartSession"]);
    assert!(!has_record(config.path()));
    fake.check_all_stopped();
    assert!(!forget(&fake, config.path()).await.unwrap());

    // A watch that never took it says so to both requests.
    let fake = Fake::paired(config.path()).with(|state| {
        state.trusted = None;
        state.faults = vec![("Unpair", Fault::Refuse(UNTRUSTED))];
    });
    assert!(forget(&fake, config.path()).await.unwrap());
    assert!(!has_record(config.path()));
}

#[tokio::test(start_paused = true)]
async fn the_record_stays_while_the_watch_may_take_it() {
    let config = config();
    let still = Fake::paired(config.path()).with(|state| state.takes_unpair = false);
    let error = text(forget(&still, config.path()).await);
    assert!(error.contains("may still trust compote"), "{error}");
    assert!(has_record(config.path()));
    for request in ["Unpair", "StartSession"] {
        for fault in [
            Fault::Silent,
            Fault::HangUp,
            Fault::Refuse("PasswordProtected"),
        ] {
            let fake = Fake::paired(config.path()).with(|state| {
                state.takes_unpair = false;
                state.faults = vec![(request, fault)];
            });
            text(forget(&fake, config.path()).await);
            assert!(has_record(config.path()), "{request}");
            fake.check_all_stopped();
        }
    }
}

#[tokio::test(start_paused = true)]
async fn uninstall_removes_the_app_it_is_given() {
    let config = config();
    let other = "com.example.other".to_string();
    let fake =
        Fake::paired(config.path()).with(|state| state.installed = vec![other.clone(), APP.into()]);
    assert!(uninstall(&fake, config.path()).await.unwrap());
    assert_eq!(fake.0.lock().unwrap().installed, [other]);
    fake.check_all_stopped();
    assert!(!uninstall(&fake, config.path()).await.unwrap());
    assert_eq!(count(&fake.asked(), "Uninstall"), 1);

    let fake = Fake::paired(config.path()).with(|state| {
        state.installed = vec![APP.into()];
        state.forgets_app = true;
    });
    let error = text(uninstall(&fake, config.path()).await);
    assert!(error.contains("still lists it"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn uninstall_never_asks_the_watch_for_trust() {
    let config = config();
    let error = text(uninstall(&Fake::new(), config.path()).await);
    assert!(error.contains("doesn't trust compote"), "{error}");
    let fake = Fake::paired(config.path()).with(|state| state.trusted = None);
    let error = text(uninstall(&fake, config.path()).await);
    assert!(error.contains("no longer trusts compote"), "{error}");
    assert_eq!(count(&fake.asked(), "Pair"), 0);
}

// MARK: - The rest

#[test]
fn crc32_is_the_zip_one() {
    assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
}

#[test]
fn only_a_signed_watch_app_is_read() {
    let directory = config();
    let app = write_app(directory.path());
    let error = |path: &Path| text(App::read(path));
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
#[cfg(unix)]
fn the_record_is_for_the_user_alone() {
    use std::os::unix::fs::PermissionsExt;
    let config = config();
    Fake::paired(config.path());
    let path = store::watch_pairing_path(config.path(), WATCH);
    let mode = std::fs::metadata(path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}
