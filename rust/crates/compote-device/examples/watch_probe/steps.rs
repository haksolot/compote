//! The steps of the trial, one per sub-command. None goes on to the next.

use std::{future::Future, path::PathBuf, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use plist::{Dictionary, Value};
use rsa::RsaPrivateKey;
use tokio::time::{sleep, timeout};

use crate::{
    conduit::App,
    record::Record,
    relay::{Phone, Relay, secure},
    wire::{Stream, Wire, dict, refusal, refuse_errors},
};

const LOCKDOWN_PORT: u16 = 62078;
const CONDUIT: &str = "com.apple.streaming_zip_conduit";
const INSTALLER: &str = "com.apple.mobile.installation_proxy";
const AMFI: &str = "com.apple.amfi.lockdown";
/// The computer's name, as the watch's prompt may show it.
const HOST_NAME: &str = "compote";

pub enum Step {
    Query,
    /// The key is made before the clock starts: that takes a while.
    Pair {
        directory: PathBuf,
        key: Option<Box<RsaPrivateKey>>,
    },
    Unpair {
        directory: PathBuf,
    },
    Session {
        directory: PathBuf,
        bundle_id: String,
    },
    Reveal {
        directory: PathBuf,
    },
    Install {
        directory: PathBuf,
        app: App,
    },
    Uninstall {
        directory: PathBuf,
        bundle_id: String,
    },
}

impl Step {
    /// What may be true on the watch when the step is cut short.
    fn if_cut(&self) -> &'static str {
        match self {
            Step::Query | Step::Session { .. } => "nothing was written on the watch",
            Step::Pair { .. } => {
                "the watch may have taken the record, or still show its prompt: the file is kept, \
                 and `unpair` removes both"
            }
            Step::Unpair { .. } => "the watch may still take the record: the file is kept",
            Step::Reveal { .. } => "the watch may show the Developer Mode setting",
            Step::Install { .. } => {
                "the watch may still install the app: `session` tells, `uninstall` removes it"
            }
            Step::Uninstall { .. } => "the watch may still remove the app: `session` tells",
        }
    }
}

/// Performs `step` once, within its time. However it ends, `interrupt` included, every forward
/// is stopped before this returns.
pub async fn run<P: Phone>(
    relay: &mut Relay<P>,
    step: &Step,
    interrupt: impl Future<Output = ()>,
) -> Result<()> {
    let limit = match step {
        Step::Pair { .. } | Step::Install { .. } => relay.waits.long_step,
        _ => relay.waits.step,
    };
    let done = tokio::select! {
        done = timeout(limit, perform(relay, step)) => {
            done.unwrap_or_else(|_| Err(cut(step, &format!("time-out: over {limit:?}"))))
        }
        () = interrupt => Err(cut(step, "interrupted")),
    };
    let closed = relay.close().await;
    match (done, closed) {
        (Err(done), Err(closed)) => Err(anyhow!("{done:#}; and {closed:#}")),
        (done, closed) => done.and(closed),
    }
}

fn cut(step: &Step, why: &str) -> anyhow::Error {
    anyhow!("{why}; {}", step.if_cut())
}

async fn perform<P: Phone>(relay: &mut Relay<P>, step: &Step) -> Result<()> {
    match step {
        Step::Query => query(relay).await,
        Step::Pair { directory, key } => pair(relay, directory, key.as_deref()).await,
        Step::Unpair { directory } => unpair(relay, directory).await,
        Step::Session {
            directory,
            bundle_id,
        } => session(relay, directory, bundle_id).await,
        Step::Reveal { directory } => reveal(relay, directory).await,
        Step::Install { directory, app } => install(relay, directory, app).await,
        Step::Uninstall {
            directory,
            bundle_id,
        } => uninstall(relay, directory, bundle_id).await,
    }
}

// MARK: - Lockdown

fn lockdown_request(request: &str) -> Dictionary {
    dict([
        ("Label", "compote-probe".into()),
        ("Request", request.into()),
    ])
}

/// The watch's lockdown, with no pairing.
async fn lockdown<P: Phone>(relay: &mut Relay<P>) -> Result<Wire> {
    let stream = relay.forward(LOCKDOWN_PORT).await?;
    Ok(Wire::new(stream, relay.waits.read))
}

async fn value<P>(
    relay: &Relay<P>,
    wire: &mut Wire,
    domain: Option<&str>,
    key: &str,
) -> Result<Value> {
    let mut request = lockdown_request("GetValue");
    if let Some(domain) = domain {
        request.insert("Domain".into(), domain.into());
    }
    request.insert("Key".into(), key.into());
    wire.ask(&relay.out, &format!("GetValue {key}"), &request)
        .await?
        .remove("Value")
        .with_context(|| format!("the watch's answer holds no {key}"))
}

async fn start_session<P>(
    relay: &Relay<P>,
    wire: &mut Wire,
    record: &Record,
) -> Result<Dictionary> {
    let mut request = lockdown_request("StartSession");
    request.extend(record.only(&["HostID", "SystemBUID"]));
    wire.ask(&relay.out, "StartSession", &request).await
}

/// The watch's lockdown, in a session of the probe's record.
async fn trusted<P: Phone>(relay: &mut Relay<P>, record: &Record) -> Result<Wire> {
    record.check_watch(&relay.only_watch().await?)?;
    let mut wire = lockdown(relay).await?;
    let answer = start_session(relay, &mut wire, record).await?;
    if answer
        .get("EnableSessionSSL")
        .and_then(|tls| tls.as_boolean())
        != Some(true)
    {
        bail!("the watch offers a session without TLS");
    }
    wire.stream = tls(relay, wire.stream, record).await?;
    relay.out.say("   TLS session open");
    Ok(wire)
}

async fn tls<P>(relay: &Relay<P>, stream: Stream, record: &Record) -> Result<Stream> {
    timeout(relay.waits.read, secure(stream, &record.keys()?))
        .await
        .map_err(|_| anyhow!("time-out: TLS with the watch"))?
        .context("TLS with the watch")
}

/// Starts the watch's service `name` and connects to it.
async fn service<P: Phone>(
    relay: &mut Relay<P>,
    lockdown: &mut Wire,
    record: &Record,
    name: &str,
) -> Result<Wire> {
    let mut request = lockdown_request("StartService");
    request.insert("Service".into(), name.into());
    let answer = lockdown
        .ask(&relay.out, &format!("StartService {name}"), &request)
        .await?;
    let port = answer
        .get("Port")
        .and_then(|port| port.as_unsigned_integer())
        .and_then(|port| u16::try_from(port).ok())
        .context("the watch's answer holds no port")?;
    let mut stream = relay.forward(port).await?;
    if answer
        .get("EnableServiceSSL")
        .and_then(|tls| tls.as_boolean())
        == Some(true)
    {
        stream = tls(relay, stream, record).await?;
    }
    relay.out.say(&format!("   connected to {name}"));
    Ok(Wire::new(stream, relay.waits.read))
}

async fn developer_mode<P>(relay: &Relay<P>, lockdown: &mut Wire) -> Result<bool> {
    let domain = Some("com.apple.security.mac.amfi");
    value(relay, lockdown, domain, "DeveloperModeStatus")
        .await?
        .as_boolean()
        .context("DeveloperModeStatus is not a yes or a no")
}

/// Whether the watch has `bundle_id`. Asks for that app alone.
async fn installed<P: Phone>(
    relay: &mut Relay<P>,
    lockdown: &mut Wire,
    record: &Record,
    bundle_id: &str,
) -> Result<bool> {
    let mut installer = service(relay, lockdown, record, INSTALLER).await?;
    let attributes = ["CFBundleIdentifier", "CFBundleVersion"]
        .map(Value::from)
        .to_vec();
    let options = dict([
        ("BundleIDs", Value::Array(vec![bundle_id.into()])),
        ("ReturnAttributes", Value::Array(attributes)),
    ]);
    let request = dict([
        ("Command", "Lookup".into()),
        ("ClientOptions", Value::Dictionary(options)),
    ]);
    let answer = installer
        .ask(&relay.out, &format!("Lookup {bundle_id}"), &request)
        .await?;
    let found = answer
        .get("LookupResult")
        .and_then(|apps| apps.as_dictionary())
        .context("the watch's answer holds no LookupResult")?
        .contains_key(bundle_id);
    let not = if found { "" } else { "not " };
    relay.out.say(&format!("   {bundle_id} is {not}installed"));
    Ok(found)
}

// MARK: - Steps

async fn query<P: Phone>(relay: &mut Relay<P>) -> Result<()> {
    relay.only_watch().await?;
    let mut wire = lockdown(relay).await?;
    wire.ask(&relay.out, "QueryType", &lockdown_request("QueryType"))
        .await?;
    for key in ["ProductType", "ProductVersion"] {
        value(relay, &mut wire, None, key).await?;
    }
    Ok(())
}

async fn pair<P: Phone>(
    relay: &mut Relay<P>,
    directory: &std::path::Path,
    key: Option<&RsaPrivateKey>,
) -> Result<()> {
    let udid = relay.only_watch().await?;
    let mut wire = lockdown(relay).await?;
    if value(relay, &mut wire, None, "UniqueDeviceID")
        .await?
        .as_string()
        != Some(&udid)
    {
        bail!("the forwarded port is not the paired watch's");
    }
    let device_key = value(relay, &mut wire, None, "DevicePublicKey").await?;
    let mut record = if Record::exists(directory) {
        let record = Record::load(directory)?;
        record.check_watch(&udid)?;
        relay
            .out
            .say("   asking again with the identity already in the directory");
        record
    } else {
        let wifi = value(relay, &mut wire, None, "WiFiAddress").await?;
        Record::new(
            directory,
            &udid,
            key.context("no key for a new identity")?,
            device_key
                .as_data()
                .context("DevicePublicKey is not bytes")?,
            wifi.as_string().context("WiFiAddress is not a text")?,
        )?
    };
    // Before the watch hears of it: whatever happens next, `unpair` has what it needs.
    record.save()?;

    // The fields idevice sends, with which isideload paired watches.
    let mut sent = record.only(&[
        "DeviceCertificate",
        "HostCertificate",
        "HostID",
        "RootCertificate",
        "RootPrivateKey",
        "WiFiMACAddress",
        "SystemBUID",
    ]);
    sent.insert("DevicePublicKey".into(), device_key);
    let mut request = lockdown_request("Pair");
    request.extend(dict([
        ("HostName", HOST_NAME.into()),
        ("PairRecord", Value::Dictionary(sent)),
        ("ProtocolVersion", "2".into()),
        (
            "PairingOptions",
            Value::Dictionary(dict([("ExtendedPairingErrors", true.into())])),
        ),
    ]));
    // While the prompt is up the watch answers at once that it is: the same request on the
    // same connection is how lockdown is asked whether the person has answered.
    let answer = loop {
        match wire.ask(&relay.out, "Pair", &request).await {
            Err(error) if refusal(&error) == Some("PairingDialogResponsePending") => {
                relay
                    .out
                    .say("   waiting for the answer to the prompt on the watch");
                sleep(relay.waits.prompt).await;
            }
            answer => {
                break answer.context(
                    "the record file is kept: `unpair` asks the watch about it and deletes it",
                )?;
            }
        }
    };
    if let Some(bag) = answer.get("EscrowBag") {
        record.set("EscrowBag", bag.clone());
        record.save()?;
    }
    let path = record.path().display();
    relay
        .out
        .say(&format!("   the watch trusts the identity in {path}"));
    Ok(())
}

async fn unpair<P: Phone>(relay: &mut Relay<P>, directory: &std::path::Path) -> Result<()> {
    let record = Record::load(directory)?;
    record.check_watch(&relay.only_watch().await?)?;
    let mut wire = lockdown(relay).await?;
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
    let kept = "the watch may still take the record: the file is kept";
    // A refusal doesn't settle it: the question below does.
    match wire.ask(&relay.out, "Unpair", &request).await {
        Err(error) if refusal(&error).is_none() => return Err(error.context(kept)),
        _ => {}
    }
    match start_session(relay, &mut wire, &record).await {
        Err(error) if refusal(&error) == Some("InvalidHostID") => {
            record.delete()?;
            relay
                .out
                .say("   the watch no longer takes the record; its file is deleted");
            Ok(())
        }
        Err(error) => Err(error.context(kept)),
        Ok(_) => bail!("the watch still takes the record: the file is kept"),
    }
}

async fn session<P: Phone>(
    relay: &mut Relay<P>,
    directory: &std::path::Path,
    bundle_id: &str,
) -> Result<()> {
    let record = Record::load(directory)?;
    let mut wire = trusted(relay, &record).await?;
    let mut refused = Vec::new();
    // A refusal is an answer too: the other questions are still asked.
    let mut note = |result: Result<()>| match result {
        Err(error) if refusal(&error).is_some() => {
            refused.push(format!("{error:#}"));
            Ok(())
        }
        result => result,
    };
    note(developer_mode(relay, &mut wire).await.map(drop))?;
    note(
        installed(relay, &mut wire, &record, bundle_id)
            .await
            .map(drop),
    )?;
    note(service(relay, &mut wire, &record, CONDUIT).await.map(drop))?;
    if !refused.is_empty() {
        bail!("{}", refused.join("; "));
    }
    relay.out.say("   nothing was sent to the installer");
    Ok(())
}

async fn reveal<P: Phone>(relay: &mut Relay<P>, directory: &std::path::Path) -> Result<()> {
    let record = Record::load(directory)?;
    let mut wire = trusted(relay, &record).await?;
    let mut amfi = service(relay, &mut wire, &record, AMFI).await?;
    // 0 shows the setting. The probe knows no other action.
    let answer = amfi
        .ask(&relay.out, "action 0", &dict([("action", 0.into())]))
        .await?;
    if answer.get("success").and_then(|yes| yes.as_boolean()) != Some(true) {
        bail!("the watch doesn't say that it shows the setting");
    }
    relay
        .out
        .say("   the watch shows Developer Mode in Settings, Privacy & Security");
    Ok(())
}

async fn install<P: Phone>(
    relay: &mut Relay<P>,
    directory: &std::path::Path,
    app: &App,
) -> Result<()> {
    let record = Record::load(directory)?;
    let mut wire = trusted(relay, &record).await?;
    if !developer_mode(relay, &mut wire).await? {
        bail!("Developer Mode is off on the watch: nothing was sent");
    }
    let mut conduit = service(relay, &mut wire, &record, CONDUIT).await?;
    relay.out.say(&format!(
        "-> InitTransfer {}, {} files, {} bytes",
        app.bundle_id,
        app.count(),
        app.size()
    ));
    let sent = async {
        conduit.send(&app.request()).await?;
        for piece in app.pieces()? {
            conduit.write(&piece).await?;
        }
        anyhow::Ok(())
    }
    .await;
    if let Err(error) = sent {
        // The watch may have said why before it stopped listening.
        conduit.wait = conduit.wait.min(Duration::from_secs(2));
        while conduit.answer_to_install(relay).await?.is_ok() {}
        return Err(error.context("sending the app"));
    }
    relay.out.say("   all sent, waiting for the watch");
    conduit.wait = relay.waits.slow_read;
    loop {
        if conduit.answer_to_install(relay).await?? {
            break;
        }
    }
    if !installed(relay, &mut wire, &record, &app.bundle_id).await? {
        bail!("the watch says it installed the app, but doesn't list it");
    }
    Ok(())
}

impl Wire {
    /// One message of an install: whether it is the last. The outer error is a refusal, the
    /// inner one a connection that says nothing more.
    async fn answer_to_install<P>(&mut self, relay: &Relay<P>) -> Result<Result<bool>> {
        let answer = match self.answer(&relay.out, "the install").await {
            Err(error) if refusal(&error).is_none() => return Ok(Err(error)),
            answer => answer?,
        };
        if let Some(progress) = answer
            .get("InstallProgressDict")
            .and_then(|p| p.as_dictionary())
        {
            refuse_errors("the install", progress)?;
        }
        Ok(Ok(is(&answer, "DataComplete")))
    }
}

fn is(answer: &Dictionary, status: &str) -> bool {
    answer.get("Status").and_then(|s| s.as_string()) == Some(status)
}

async fn uninstall<P: Phone>(
    relay: &mut Relay<P>,
    directory: &std::path::Path,
    bundle_id: &str,
) -> Result<()> {
    let record = Record::load(directory)?;
    let mut wire = trusted(relay, &record).await?;
    let mut installer = service(relay, &mut wire, &record, INSTALLER).await?;
    let request = dict([
        ("Command", "Uninstall".into()),
        ("ApplicationIdentifier", bundle_id.into()),
    ]);
    let name = format!("Uninstall {bundle_id}");
    let mut answer = installer.ask(&relay.out, &name, &request).await?;
    while !is(&answer, "Complete") {
        answer = installer.answer(&relay.out, &name).await?;
    }
    if installed(relay, &mut wire, &record, bundle_id).await? {
        bail!("the watch says it removed the app, but still lists it");
    }
    Ok(())
}
