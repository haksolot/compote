//! The watch app of a free account, put straight on the paired Apple Watch (ADR-9b78).
//!
//! watchOS refuses such an app when it comes through the iPhone, and takes it from its own
//! developer service. The iPhone's companion proxy forwards the watch's lockdown port; the
//! watch trusts an identity of compote's own, once its owner accepts; and
//! `com.apple.streaming_zip_conduit` takes the app. compote never turns Developer Mode on.

mod conduit;
mod iphone;
mod record;
mod relay;
#[cfg(test)]
mod tests;
mod wire;

use std::{fmt, path::Path, time::Duration};

use anyhow::{Context, Error, Result, anyhow, bail};
use plist::{Dictionary, Value};
use tokio::time::{Instant, sleep, sleep_until};

pub use relay::{Phone, WAITS, Waits};

use conduit::App;
use iphone::Work;
use record::Record;
use relay::{Relay, secure};
use wire::{Broken, Refused, Stream, Wire, dict, is_true, port, refusal, refuse_errors, within};

const LOCKDOWN_PORT: u16 = 62078;
const CONDUIT: &str = "com.apple.streaming_zip_conduit";
const INSTALLER: &str = "com.apple.mobile.installation_proxy";
const AMFI: &str = "com.apple.amfi.lockdown";
/// What the watch no longer trusts, or never did.
const UNTRUSTED: &str = "InvalidHostID";
/// How much of the app goes in one write.
const PART: usize = 64 << 10;
/// Between two looks at what the iPhone does.
const LOOK: Duration = Duration::from_millis(250);

const UNLOCK: &str = "The Apple Watch doesn't answer. Unlock it, keep it on your wrist or its charger, near the iPhone, and try again. After a restart it answers only once unlocked";
const TURN_ON: &str = "Developer Mode is off on the Apple Watch, and only you can turn it on. On the watch: Settings > Privacy & Security > Developer Mode. The watch restarts and asks to confirm; unlock it, then try again. Nothing was sent to the watch";

/// Who uses the command: what is asked and said on the way.
#[allow(async_fn_in_trait)]
pub trait Person {
    /// Fails unless the person agrees that compote writes a trust record on the watch.
    async fn trust(&self) -> Result<()>;
    /// Whether the person wants the Developer Mode setting shown on the watch.
    async fn reveal(&self) -> Result<bool>;
    fn say(&self, line: &str);
    fn progress(&self, percent: u64);
    /// Returns once the command is asked to end.
    async fn interrupted(&self);
}

/// The command was asked to end while the watch was used.
#[derive(Debug)]
pub struct Interrupted;

impl fmt::Display for Interrupted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("interrupted")
    }
}

impl std::error::Error for Interrupted {}

#[derive(Debug)]
struct DeveloperModeOff;

impl fmt::Display for DeveloperModeOff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(TURN_ON)
    }
}

impl std::error::Error for DeveloperModeOff {}

/// The watch took the app, and doesn't have it.
#[derive(Debug)]
struct Removed;

impl fmt::Display for Removed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("The Apple Watch says that it installed the app, but doesn't list it")
    }
}

impl std::error::Error for Removed {}

/// How an install ended.
pub struct Installed {
    /// Names this very build, signature included.
    pub build: u64,
    /// Whether the watch had it already, and nothing was sent.
    pub kept: bool,
}

/// The one watch paired with an iPhone.
pub struct WatchApps<'a, P, H> {
    config: &'a Path,
    person: &'a H,
    relay: Relay<'a, P>,
    /// The watch's.
    udid: String,
    /// Whether the progress of sending the app was shown: once, however many tries.
    shown: bool,
}

/// Stops what an earlier compote left forwarded on the iPhone `udid`, just reached.
pub async fn end_leftovers(phone: &impl Phone, config: &Path, udid: &str) {
    // One that can't be opened is in use, or doesn't answer: it stays for the next time.
    if relay::left(config, udid) {
        let _ = Relay::open(phone, config, udid, WAITS).await;
    }
}

/// Returns once the program is asked to end: Ctrl-C, its window closed, or the system's signal.
pub async fn interrupted() {
    let interrupt = tokio::signal::ctrl_c();
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};
        if let (Ok(mut a), Ok(mut b), Ok(mut c)) = (ctrl_break(), ctrl_close(), ctrl_shutdown()) {
            tokio::select! {
                _ = interrupt => {}
                _ = a.recv() => {}
                _ = b.recv() => {}
                _ = c.recv() => {}
            }
            return;
        }
        let _ = tokio::signal::ctrl_c().await;
    }
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let (end, hang) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::hangup()),
        );
        if let (Ok(mut end), Ok(mut hang)) = (end, hang) {
            tokio::select! {
                _ = interrupt => {}
                _ = end.recv() => {}
                _ = hang.recv() => {}
            }
            return;
        }
        let _ = tokio::signal::ctrl_c().await;
    }
}

impl<'a, P: Phone, H: Person> WatchApps<'a, P, H> {
    /// The watch paired with the iPhone `iphone`, reached through `phone`. Fails when there is
    /// none, and when there are several: a forward can't say which one it is for.
    pub async fn open(
        phone: &'a P,
        config: &'a Path,
        iphone: &str,
        person: &'a H,
        waits: Waits,
    ) -> Result<Self> {
        let relay = Relay::open(phone, config, iphone, waits).await?;
        let mut watches = relay
            .watches()
            .await
            .map_err(|error| explain(error, true))?;
        let udid = match watches.len() {
            1 => watches.remove(0),
            0 => bail!("No Apple Watch is paired with this iPhone."),
            several => bail!(
                "{several} Apple Watches are paired with this iPhone, and compote can't tell which one it would reach. Keep only one paired."
            ),
        };
        // It names a folder.
        if udid.is_empty() || !udid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            bail!("the iPhone gives a watch no usable UDID");
        }
        Ok(WatchApps {
            config,
            person,
            relay,
            udid,
            shown: false,
        })
    }

    /// Installs the signed watch app at `app`, replacing the installed version. The first time,
    /// asks the person, then the watch, to trust compote.
    ///
    /// To call right after its iOS app is installed, never before. When the iPhone updates an
    /// app whose watch app is on the watch, it acts there by itself: it installs its own copy,
    /// or finds the watch app untrusted for a moment and removes it. compote can't prevent
    /// either: it waits for the end of that, then installs.
    ///
    /// `former`: the build that compote knows it put there last. The same one is only looked
    /// for.
    pub async fn install(&mut self, app: &Path, former: Option<u64>) -> Result<Installed> {
        let app = App::read(app)?;
        let work = Work::new(&app.bundle_id, self.relay.waits);
        let phone = self.relay.phone;
        tokio::select! {
            done = self.install_after(&work, &app, former) => done,
            never = work.follow(phone) => match never {},
        }
    }

    async fn install_after(
        &mut self,
        work: &Work<'_>,
        app: &App,
        former: Option<u64>,
    ) -> Result<Installed> {
        let waits = self.relay.waits;
        let end = Instant::now() + waits.busy;
        let build = app.build();
        let mut said = false;
        self.wait(end, &mut said, || work.is_over()).await?;
        // Without the app, or without an answer, the install below says what is wrong.
        if former == Some(build) {
            match self.has(&app.bundle_id).await {
                Ok(true) => return Ok(Installed { build, kept: true }),
                Err(error) if error.is::<Interrupted>() => return Err(error),
                _ => {}
            }
        }
        let done = loop {
            let start = Instant::now();
            let done = self.install_once(app).await;
            let Some(obstacle) = done.as_ref().err().and_then(in_the_way) else {
                break done;
            };
            self.shown = true;
            if Instant::now() >= end {
                break done.map_err(|error| match error.is::<Removed>() {
                    true => error,
                    false => error.context(format!(
                        "The iPhone is still installing or removing the app on the Apple Watch, after {} minutes. Try again in a few minutes",
                        waits.busy.as_secs() / 60
                    )),
                });
            }
            match obstacle {
                Obstacle::Removed => self.person.say(
                    "The app is gone from the Apple Watch: the iPhone can remove it when its own app is updated. Installing it again...",
                ),
                Obstacle::Held => {
                    self.say_busy(&mut said);
                    let refused = Instant::now();
                    self.wait(end, &mut said, || work.is_worth_a_try(start, refused))
                        .await?;
                }
            }
        };
        match done {
            Err(error) if error.is::<DeveloperModeOff>() => {
                self.offer_to_reveal().await?;
                Err(error)
            }
            Err(error) if error.is::<Interrupted>() => {
                Err(error.context("The watch may still finish installing the app"))
            }
            Err(error) => Err(error),
            Ok(()) => Ok(Installed { build, kept: false }),
        }
    }

    /// Waits until `ready`, or `end`. A wait that lasts is explained, once.
    async fn wait(&self, end: Instant, said: &mut bool, ready: impl Fn() -> bool) -> Result<()> {
        let start = Instant::now();
        let looks = async {
            while !ready() && Instant::now() < end {
                if start.elapsed() >= self.relay.waits.wordless {
                    self.say_busy(said);
                }
                sleep(LOOK).await;
            }
            Ok(())
        };
        self.or_interrupted(looks).await
    }

    fn say_busy(&self, said: &mut bool) {
        if !std::mem::replace(said, true) {
            self.person.say(&format!(
                "The iPhone is installing or removing the app on the Apple Watch too. compote waits for it to end: a few seconds most often, up to {} minutes when the watch doesn't answer it. Nothing is broken.",
                self.relay.waits.busy.as_secs() / 60
            ));
        }
    }

    async fn install_once(&mut self, app: &App) -> Result<()> {
        if let Some(record) = Record::load(self.config, &self.udid)? {
            let done = self
                .visit(async |watch| watch.install(&record, app).await)
                .await;
            match done {
                Err(error) if refusal(&error) == Some(UNTRUSTED) => {}
                done => return done,
            }
        }
        let record = self.pair().await?;
        self.visit(async |watch| watch.install(&record, app).await)
            .await
    }

    /// Whether the watch has the app `bundle_id`. Asks the person nothing.
    pub async fn has(&mut self, bundle_id: &str) -> Result<bool> {
        const AGAIN: &str = "Install the app once more, to be asked to trust it again";
        let record = Record::load(self.config, &self.udid)?
            .context("The Apple Watch doesn't trust compote")
            .context(AGAIN)?;
        self.visit(async |watch| {
            let mut wire = watch.trusted(&record).await?;
            watch.has(&mut wire, &record, bundle_id).await
        })
        .await
        .map_err(|error| match refusal(&error) {
            Some(UNTRUSTED) => error.context(AGAIN),
            _ => error,
        })
    }

    /// Removes the app `bundle_id` from the watch. False when the watch doesn't have it.
    pub async fn uninstall(&mut self, bundle_id: &str) -> Result<bool> {
        let record = Record::load(self.config, &self.udid)?.context(
            "The Apple Watch doesn't trust compote: it installed nothing there. Remove the app on the watch.",
        )?;
        self.visit(async |watch| watch.uninstall(&record, bundle_id).await)
            .await
            .map_err(|error| match refusal(&error) {
                Some(UNTRUSTED) => error.context("Remove the app on the watch"),
                _ => error,
            })
    }

    /// Makes the watch forget compote, checks that it did, then deletes the record here. False
    /// when there is no record.
    pub async fn forget(&mut self) -> Result<bool> {
        let Some(record) = Record::load(self.config, &self.udid)? else {
            return Ok(false);
        };
        self.visit(async |watch| watch.unpair(&record).await)
            .await?;
        record.delete()?;
        Ok(true)
    }

    async fn pair(&mut self) -> Result<Record> {
        self.or_interrupted(self.person.trust()).await?;
        // Before the watch is reached: it takes a while.
        let key = tokio::task::spawn_blocking(record::new_key).await??;
        let (config, udid) = (self.config, self.udid.clone());
        self.visit(async |watch| watch.pair(config, &udid, &key).await)
            .await
    }

    async fn offer_to_reveal(&mut self) -> Result<()> {
        if !self.or_interrupted(self.person.reveal()).await? {
            return Ok(());
        }
        let Some(record) = Record::load(self.config, &self.udid)? else {
            return Ok(());
        };
        match self.visit(async |watch| watch.reveal(&record).await).await {
            Ok(()) => self
                .person
                .say("The Apple Watch now shows the Developer Mode setting."),
            Err(error) => self.person.say(&format!(
                "warning: the Developer Mode setting could not be shown: {error:#}"
            )),
        }
        Ok(())
    }

    async fn or_interrupted<T>(&self, question: impl Future<Output = Result<T>>) -> Result<T> {
        tokio::select! {
            answer = question => answer,
            () = self.person.interrupted() => Err(Interrupted.into()),
        }
    }

    /// Does `work` on the watch. However it ends, an interruption included, every forward is
    /// stopped before this returns.
    async fn visit<T>(
        &mut self,
        work: impl AsyncFnOnce(&mut Visit<'_, 'a, P, H>) -> Result<T>,
    ) -> Result<T> {
        let mut visit = Visit {
            relay: &mut self.relay,
            person: self.person,
            show: !self.shown,
        };
        let done = tokio::select! {
            done = work(&mut visit) => done,
            () = self.person.interrupted() => Err(Interrupted.into()),
        };
        let closed = self.relay.close().await;
        let gone = closed.as_ref().is_err_and(|error| error.is::<Broken>());
        let done = done.map_err(|error| explain(error, gone));
        // Said once: an iPhone that is gone is the error itself.
        if let Err(error) = closed
            && !done.as_ref().is_err_and(|error| error.is::<Broken>())
        {
            self.person.say(&format!(
                "warning: the iPhone didn't confirm that its connection to the watch is over: {error:#}. compote ends it the next time it reaches the iPhone; unplugging it does too."
            ));
        }
        done
    }
}

/// What the iPhone does itself with the app on the watch, and which ends.
enum Obstacle {
    /// It removed the app that compote had installed.
    Removed,
    /// Its own work holds the app.
    Held,
}

fn in_the_way(error: &Error) -> Option<Obstacle> {
    if error.is::<Removed>() {
        return Some(Obstacle::Removed);
    }
    // 48: another program's install holds the app. 24: it was uninstalled meanwhile.
    let detail = &error.downcast_ref::<Refused>()?.detail;
    let held = ["48", "24"]
        .iter()
        .any(|code| detail.contains(&format!("IXErrorDomain Code={code} ")));
    held.then_some(Obstacle::Held)
}

/// `error` led by what it means for the person. `gone`: the iPhone doesn't answer either.
fn explain(error: Error, gone: bool) -> Error {
    let meaning = match (error.downcast_ref::<Broken>(), refusal(&error)) {
        (Some(_), _) if gone => {
            "The iPhone no longer answers. Check its cable or its Wi-Fi, unlock it, and try again"
        }
        (Some(Broken::Silent(_)), _) => UNLOCK,
        (Some(Broken::Closed(_)), _) => {
            "The connection to the Apple Watch was cut. Keep the watch unlocked and near the iPhone, and try again"
        }
        (_, Some(UNTRUSTED)) => "The Apple Watch no longer trusts compote",
        (_, Some("PasswordProtected")) => "The Apple Watch is locked. Unlock it, and try again",
        (_, Some("UserDeniedPairing")) => {
            "The Apple Watch was told not to trust compote. Try again, and accept on the watch"
        }
        (_, Some("PairingDialogResponsePending")) => {
            "Nobody answered on the Apple Watch. Try again, and accept on the watch"
        }
        _ => return error,
    };
    error.context(meaning)
}

/// The watch, while its ports are forwarded.
struct Visit<'v, 'a, P, H> {
    relay: &'v mut Relay<'a, P>,
    person: &'a H,
    /// Whether to show the progress of sending the app.
    show: bool,
}

// MARK: - Lockdown

fn lockdown_request(request: &str) -> Dictionary {
    dict([("Label", "compote".into()), ("Request", request.into())])
}

async fn value(wire: &mut Wire, domain: Option<&str>, key: &str) -> Result<Value> {
    let mut request = lockdown_request("GetValue");
    if let Some(domain) = domain {
        request.insert("Domain".into(), domain.into());
    }
    request.insert("Key".into(), key.into());
    wire.ask(&format!("reading {key}"), &request)
        .await?
        .remove("Value")
        .with_context(|| format!("the watch's answer holds no {key}"))
}

async fn start_session(wire: &mut Wire, record: &Record) -> Result<Dictionary> {
    let mut request = lockdown_request("StartSession");
    request.extend(record.only(&["HostID", "SystemBUID"]));
    wire.ask("opening a session", &request).await
}

fn is(answer: &Dictionary, status: &str) -> bool {
    answer.get("Status").and_then(|s| s.as_string()) == Some(status)
}

impl<P: Phone, H: Person> Visit<'_, '_, P, H> {
    /// The watch's lockdown, with no session.
    async fn lockdown(&mut self) -> Result<Wire> {
        let stream = self.relay.forward(LOCKDOWN_PORT).await?;
        Ok(Wire::new(stream, self.relay.waits.read))
    }

    /// The watch's lockdown, in a session of `record`.
    async fn trusted(&mut self, record: &Record) -> Result<Wire> {
        let mut wire = self.lockdown().await?;
        let answer = start_session(&mut wire, record).await?;
        if !is_true(&answer, "EnableSessionSSL") {
            bail!("the watch offers a session without encryption");
        }
        wire.stream = self.tls(wire.stream, record).await?;
        Ok(wire)
    }

    async fn tls(&self, stream: Stream, record: &Record) -> Result<Stream> {
        let keys = record.keys()?;
        within(self.relay.waits.read, secure(stream, &keys))
            .await
            .context("encrypting the connection to the watch")
    }

    /// Starts the watch's service `name` and connects to it.
    async fn service(&mut self, lockdown: &mut Wire, record: &Record, name: &str) -> Result<Wire> {
        let mut request = lockdown_request("StartService");
        request.insert("Service".into(), name.into());
        let answer = lockdown.ask(&format!("starting {name}"), &request).await?;
        let mut stream = self.relay.forward(port(&answer, "Port")?).await?;
        if is_true(&answer, "EnableServiceSSL") {
            stream = self.tls(stream, record).await?;
        }
        Ok(Wire::new(stream, self.relay.waits.read))
    }

    /// Whether the watch has `bundle_id`. Asks for that app alone.
    async fn has(&mut self, lockdown: &mut Wire, record: &Record, bundle_id: &str) -> Result<bool> {
        let mut installer = self.service(lockdown, record, INSTALLER).await?;
        let options = dict([
            ("BundleIDs", Value::Array(vec![bundle_id.into()])),
            (
                "ReturnAttributes",
                Value::Array(vec!["CFBundleIdentifier".into()]),
            ),
        ]);
        let request = dict([
            ("Command", "Lookup".into()),
            ("ClientOptions", Value::Dictionary(options)),
        ]);
        let answer = installer.ask("looking the app up", &request).await?;
        Ok(answer
            .get("LookupResult")
            .and_then(|apps| apps.as_dictionary())
            .context("the watch's answer holds no LookupResult")?
            .contains_key(bundle_id))
    }

    // MARK: - What is done there

    /// Asks the watch to trust a new identity made with `key`, and waits for the person's
    /// answer on it.
    async fn pair(&mut self, config: &Path, udid: &str, key: &record::Key) -> Result<Record> {
        let mut wire = self.lockdown().await?;
        if value(&mut wire, None, "UniqueDeviceID").await?.as_string() != Some(udid) {
            bail!("the watch that answers is not the one paired with the iPhone");
        }
        let device_key = value(&mut wire, None, "DevicePublicKey").await?;
        let wifi = value(&mut wire, None, "WiFiAddress").await?;
        let mut record = Record::new(
            config,
            udid,
            key,
            device_key
                .as_data()
                .context("DevicePublicKey is not bytes")?,
            wifi.as_string().context("WiFiAddress is not a text")?,
        )?;
        // Before the watch hears of it: whatever happens next, `forget` has what it needs.
        record.save()?;

        // No private key: libimobiledevice and go-ios send none, and idevice does.
        let mut sent = record.only(&[
            "DeviceCertificate",
            "HostCertificate",
            "HostID",
            "RootCertificate",
            "WiFiMACAddress",
            "SystemBUID",
        ]);
        sent.insert("DevicePublicKey".into(), device_key);
        let options = dict([("ExtendedPairingErrors", true.into())]);
        let mut request = lockdown_request("Pair");
        request.extend(dict([
            ("HostName", "compote".into()),
            ("PairRecord", Value::Dictionary(sent)),
            ("ProtocolVersion", "2".into()),
            ("PairingOptions", Value::Dictionary(options)),
        ]));
        // While the prompt is up the watch answers at once that it is: the same request on the
        // same connection is how lockdown is asked whether the person has answered.
        let end = Instant::now() + self.relay.waits.person;
        let mut said = false;
        let answer = loop {
            match wire.ask("asking for trust", &request).await {
                Err(error)
                    if refusal(&error) == Some("PairingDialogResponsePending")
                        && Instant::now() < end =>
                {
                    if !said {
                        self.person
                            .say("Accept on the Apple Watch: it asks whether to trust compote...");
                        said = true;
                    }
                    sleep(self.relay.waits.prompt).await;
                }
                answer => break answer?,
            }
        };
        if let Some(bag) = answer.get("EscrowBag") {
            record.set("EscrowBag", bag.clone());
            record.save()?;
        }
        self.person.say("The Apple Watch trusts compote.");
        Ok(record)
    }

    /// Fails unless the watch says that it doesn't know the record any more.
    async fn unpair(&mut self, record: &Record) -> Result<()> {
        const KEPT: &str =
            "The Apple Watch may still trust compote, so compote keeps its record: try again";
        let mut wire = self.lockdown().await?;
        let sent = record.only(&[
            "DeviceCertificate",
            "HostCertificate",
            "HostID",
            "RootCertificate",
            "SystemBUID",
        ]);
        let mut request = lockdown_request("Unpair");
        request.extend(dict([
            ("PairRecord", Value::Dictionary(sent)),
            ("ProtocolVersion", "2".into()),
        ]));
        // A refusal doesn't settle it: the question below does.
        match wire.ask("asking the watch to forget", &request).await {
            Err(error) if refusal(&error).is_none() => return Err(error.context(KEPT)),
            _ => {}
        }
        match start_session(&mut wire, record).await {
            Err(error) if refusal(&error) == Some(UNTRUSTED) => Ok(()),
            Err(error) => Err(error.context(KEPT)),
            Ok(_) => Err(anyhow!("{KEPT}")),
        }
    }

    async fn reveal(&mut self, record: &Record) -> Result<()> {
        let mut wire = self.trusted(record).await?;
        let mut amfi = self.service(&mut wire, record, AMFI).await?;
        // 0 shows the setting. The other actions turn it on: compote has no code for them.
        let request = dict([("action", 0.into())]);
        let answer = amfi.ask("showing the setting", &request).await?;
        if !is_true(&answer, "success") {
            bail!("the watch doesn't say that it shows it");
        }
        Ok(())
    }

    async fn install(&mut self, record: &Record, app: &App) -> Result<()> {
        let settled = Instant::now() + self.relay.waits.removal;
        let mut wire = self.trusted(record).await?;
        let domain = Some("com.apple.security.mac.amfi");
        let mode = value(&mut wire, domain, "DeveloperModeStatus").await?;
        if mode.as_boolean() != Some(true) {
            return Err(DeveloperModeOff.into());
        }
        let mut conduit = self.service(&mut wire, record, CONDUIT).await?;
        conduit.wait = self.relay.waits.slow;
        let done = async {
            self.send(&mut conduit, app).await?;
            while !install_ended(&mut conduit).await? {}
            anyhow::Ok(())
        }
        .await;
        done.map_err(|error| match error.is::<Broken>() {
            true => error.context("The watch may still finish installing the app"),
            false => error,
        })?;
        // Not at once: the iPhone's removal of the former version may still come.
        sleep_until(settled).await;
        if !self.has(&mut wire, record, &app.bundle_id).await? {
            return Err(Removed.into());
        }
        Ok(())
    }

    async fn send(&mut self, conduit: &mut Wire, app: &App) -> Result<()> {
        let stream = app.stream()?;
        let mut sent = 0;
        let work = async {
            conduit.send(&app.request()).await?;
            for part in stream.chunks(PART) {
                conduit.write(part).await?;
                sent += part.len();
                if self.show {
                    self.person.progress((sent * 100 / stream.len()) as u64);
                }
            }
            anyhow::Ok(())
        };
        if let Err(error) = work.await {
            // The watch may have said why before it stopped listening.
            conduit.wait = Duration::from_secs(2);
            loop {
                match install_ended(conduit).await {
                    Err(told) if refusal(&told).is_some() => return Err(told),
                    Ok(false) => {}
                    _ => return Err(error.context("sending the app")),
                }
            }
        }
        Ok(())
    }

    async fn uninstall(&mut self, record: &Record, bundle_id: &str) -> Result<bool> {
        let mut wire = self.trusted(record).await?;
        if !self.has(&mut wire, record, bundle_id).await? {
            return Ok(false);
        }
        let mut installer = self.service(&mut wire, record, INSTALLER).await?;
        installer.wait = self.relay.waits.slow;
        let request = dict([
            ("Command", "Uninstall".into()),
            ("ApplicationIdentifier", bundle_id.into()),
        ]);
        let mut answer = installer.ask("removing the app", &request).await?;
        while !is(&answer, "Complete") {
            answer = installer.answer("removing the app").await?;
        }
        if self.has(&mut wire, record, bundle_id).await? {
            bail!("The Apple Watch says that it removed the app, but still lists it.");
        }
        Ok(true)
    }
}

/// Reads one message of an install: whether it is the last.
async fn install_ended(conduit: &mut Wire) -> Result<bool> {
    let answer = conduit.answer("installing on the watch").await?;
    let progress = answer.get("InstallProgressDict");
    if let Some(progress) = progress.and_then(|p| p.as_dictionary()) {
        refuse_errors("installing on the watch", progress)?;
    }
    Ok(is(&answer, "DataComplete"))
}
