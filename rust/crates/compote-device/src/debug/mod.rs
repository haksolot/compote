//! An app under Apple's debugger, for lldb (TASK-3d44): the app is launched suspended, or found
//! running, debugserver attaches to it, and [`Proxy`] carries debugserver's connection to a
//! port of this computer for the lldb compote starts.
//!
//! debugserver is a service of the CoreDevice tunnel, so this is the same over USB and Wi-Fi.
//! compote attaches before lldb connects: what goes wrong is then said by compote, and lldb
//! finds the app stopped, as with a debugserver started on a process.

mod memory;
mod packets;
mod peer;
mod proxy;
mod stdio;

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use idevice::{
    ReadWrite, RsdService,
    core_device::{AppServiceClient, OpenStdioSocketClient},
    debug_proxy::DebugProxyClient,
    mobile_image_mounter::ImageMounter,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::{Link, consent::Consent, no_events, usb_tunnel};

pub use proxy::Proxy;
pub use stdio::take_stdio;

const ANSWER: Duration = Duration::from_secs(30);

/// Which process to debug.
#[derive(Debug, Clone, Copy)]
pub enum Process<'a> {
    /// A new one, stopped before its first instruction. One already running is closed.
    Launch(&'a [String]),
    /// The one that runs.
    Running,
}

/// An app debugserver is attached to, stopped.
#[derive(Debug)]
pub struct Debugged {
    pub pid: u32,
    /// debugserver, over the GDB remote protocol, with acknowledgments still on.
    server: Box<dyn ReadWrite>,
    /// The app's standard output and error, when compote launched it.
    output: Option<Box<dyn ReadWrite>>,
}

impl Debugged {
    /// The process `pid`, stopped, that `server` is attached to.
    pub fn new(pid: u32, server: Box<dyn ReadWrite>, output: Option<Box<dyn ReadWrite>>) -> Self {
        Self {
            pid,
            server,
            output,
        }
    }
}

impl Link {
    /// Attaches debugserver to `process` of the installed app `bundle_id`.
    pub async fn debug(
        &mut self,
        bundle_id: &str,
        process: Process<'_>,
        consent: &Consent,
    ) -> Result<Debugged> {
        let info = self.app_info(bundle_id).await?;
        debuggable(bundle_id, &info)?;
        self.need_developer_mode().await?;
        self.ensure_ddi(None, consent, no_events).await?;

        let (mut handle, mut handshake) = match self {
            Link::Usb(provider) => usb_tunnel(provider).await?,
            Link::Wifi { handle, handshake } => (handle.clone(), handshake.clone()),
        };
        let mut apps = AppServiceClient::connect_rsd(&mut handle, &mut handshake)
            .await
            .context("can't reach the app service; is the developer disk image mounted?")?;

        let (pid, output) = match process {
            Process::Launch(arguments) => {
                let mut stdio =
                    OpenStdioSocketClient::connect_rsd(&mut handle, &mut handshake).await?;
                let uuid = stdio
                    .read_uuid()
                    .await
                    .context("opening the app's console")?;
                let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
                let launched = apps
                    .launch_application(bundle_id, &arguments, true, true, None, None, Some(uuid))
                    .await
                    .map_err(|error| launch_error(bundle_id, error.into()))?;
                (launched.pid, Some(stdio.inner))
            }
            Process::Running => {
                let bundle = info
                    .get("Path")
                    .and_then(|p| p.as_string())
                    .with_context(|| format!("the device didn't say where {bundle_id} is"))?;
                let executable = info.get("CFBundleExecutable").and_then(|e| e.as_string());
                let processes = apps.list_processes().await.context("listing processes")?;
                let running = processes.iter().filter_map(|process| {
                    Some((
                        process.pid,
                        process.executable_url.as_ref()?.relative.as_str(),
                    ))
                });
                let pid = find_process(running, bundle, executable.unwrap_or_default());
                (
                    pid.with_context(|| {
                        format!("{bundle_id} isn't running: open it, or let compote launch it")
                    })?,
                    None,
                )
            }
        };

        let attached = async {
            let mut server = DebugProxyClient::connect_rsd(&mut handle, &mut handshake)
                .await
                .context("can't reach the debugger service; is the developer disk image mounted?")?
                .into_inner();
            attach(&mut server, pid).await?;
            anyhow::Ok(server)
        };
        match attached.await {
            Ok(server) => Ok(Debugged {
                pid,
                server,
                output,
            }),
            Err(error) => {
                // Left suspended, the app would show a frozen screen until iOS stops it.
                if matches!(process, Process::Launch(_)) {
                    const SIGKILL: u32 = 9;
                    let _ = apps.send_signal(pid, SIGKILL).await;
                }
                Err(error)
            }
        }
    }

    async fn need_developer_mode(&mut self) -> Result<()> {
        use idevice::IdeviceService;
        let mut mounter = match self {
            Link::Usb(provider) => ImageMounter::connect(provider).await?,
            Link::Wifi { handle, handshake } => {
                ImageMounter::connect_rsd(handle, handshake).await?
            }
        };
        // A device that can't say so is tried all the same.
        if matches!(mounter.query_developer_mode_status().await, Ok(false)) {
            bail!(
                "Developer Mode is off: turn it on in Settings > Privacy & Security > Developer Mode, then restart the device"
            );
        }
        Ok(())
    }
}

/// Fails for an app iOS lets no debugger attach to.
fn debuggable(bundle_id: &str, info: &plist::Dictionary) -> Result<()> {
    let Some(entitlements) = info.get("Entitlements").and_then(|e| e.as_dictionary()) else {
        // Not said: attaching will tell.
        return Ok(());
    };
    let allowed = entitlements
        .get("get-task-allow")
        .and_then(|v| v.as_boolean());
    if allowed != Some(true) {
        bail!(
            "{bundle_id} isn't signed for development, so iOS lets no debugger attach to it. Install it with compote dev or compote install"
        );
    }
    Ok(())
}

fn launch_error(bundle_id: &str, error: anyhow::Error) -> anyhow::Error {
    if format!("{error:#}").contains("String(\"Locked\")") {
        return anyhow!("the device is locked: unlock it, then try again");
    }
    error.context(format!("launching {bundle_id}"))
}

/// The process whose executable is `executable` in the directory `bundle`.
fn find_process<'a>(
    mut processes: impl Iterator<Item = (u32, &'a str)>,
    bundle: &str,
    executable: &str,
) -> Option<u32> {
    // One service says /private/var, another /var, and one gives a URL.
    fn plain(path: &str) -> &str {
        let path = path.strip_prefix("file://").unwrap_or(path);
        path.strip_prefix("/private").unwrap_or(path)
    }
    let wanted = format!("{}/{executable}", plain(bundle.trim_end_matches('/')));
    let encoded = wanted.replace(' ', "%20");
    processes
        .find(|(_, path)| [wanted.as_str(), encoded.as_str()].contains(&plain(path)))
        .map(|(pid, _)| pid)
}

async fn attach(server: &mut (impl ReadWrite + ?Sized), pid: u32) -> Result<()> {
    // Errors with a text; an older debugserver gives numbers only.
    ask(server, "QEnableErrorStrings").await?;
    let stopped = ask(server, &format!("vAttach;{pid:x}")).await?;
    if !stopped.starts_with(['T', 'S']) {
        bail!(
            "iOS didn't let the debugger attach to the app: {}",
            crate::bundle::readable(&stopped)
        );
    }
    Ok(())
}

/// Sends `packet` with acknowledgments on, as before lldb turns them off, and gives the answer.
async fn ask(server: &mut (impl ReadWrite + ?Sized), packet: &str) -> Result<String> {
    let exchange = async {
        server
            .write_all(&packets::packet(packet.as_bytes()))
            .await?;
        server.flush().await?;
        let mut splitter = packets::Splitter::default();
        loop {
            let byte = [server.read_u8().await?];
            for piece in splitter.feed(&byte) {
                if let Some(answer) = packets::payload(&piece) {
                    let answer = String::from_utf8_lossy(answer).into_owned();
                    server.write_all(b"+").await?;
                    server.flush().await?;
                    return anyhow::Ok(answer);
                }
            }
        }
    };
    tokio::time::timeout(ANSWER, exchange)
        .await
        .map_err(|_| anyhow!("no answer in {} s", ANSWER.as_secs()))
        .flatten()
        .with_context(|| format!("asking the debugger for {packet}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(entitlements: Option<Option<bool>>) -> plist::Dictionary {
        let mut info = plist::Dictionary::new();
        if let Some(allowed) = entitlements {
            let mut dictionary = plist::Dictionary::new();
            if let Some(allowed) = allowed {
                dictionary.insert("get-task-allow".into(), allowed.into());
            }
            info.insert("Entitlements".into(), dictionary.into());
        }
        info
    }

    #[test]
    fn only_an_app_signed_for_development_can_be_debugged() {
        assert!(debuggable("a.b", &info(Some(Some(true)))).is_ok());
        assert!(debuggable("a.b", &info(None)).is_ok());
        for entitlements in [Some(Some(false)), Some(None)] {
            let error = debuggable("a.b", &info(entitlements)).unwrap_err();
            assert!(error.to_string().contains("signed for development"));
        }
    }

    #[test]
    fn a_locked_device_is_said_so() {
        let locked =
            r#"device returned an error: Dictionary({"BSErrorCodeDescription": String("Locked")})"#;
        let error = launch_error("a.b", anyhow!("{locked}"));
        assert!(error.to_string().starts_with("the device is locked"));
        let error = launch_error("a.b", anyhow!("no such app"));
        assert_eq!(format!("{error:#}"), "launching a.b: no such app");
    }

    #[test]
    fn finds_the_process_of_the_app_and_not_its_extension() {
        let bundle = "/private/var/containers/Bundle/Application/X/My App.app";
        let processes = [
            (1, "/usr/libexec/backboardd"),
            (
                2,
                "file:///private/var/containers/Bundle/Application/X/My%20App.app/PlugIns/W.appex/W",
            ),
            (
                3,
                "file:///private/var/containers/Bundle/Application/X/My%20App.app/My%20App",
            ),
        ];
        let find = |bundle| find_process(processes.into_iter(), bundle, "My App");
        assert_eq!(find(bundle), Some(3));
        assert_eq!(
            find("/var/containers/Bundle/Application/X/My App.app/"),
            Some(3)
        );
        assert_eq!(
            find("/var/containers/Bundle/Application/Y/My App.app"),
            None
        );
    }

    #[tokio::test]
    async fn attaches_with_acknowledgments_and_tells_a_refusal() {
        for (answer, refused) in [
            ("T11thread:a1;", None),
            ("E96;6e6f7420616c6c6f776564", Some("not allowed (E96)")),
        ] {
            let (mut ours, mut theirs) = tokio::io::duplex(1 << 12);
            let server = tokio::spawn(async move {
                let mut seen = Vec::new();
                for answer in ["OK", answer] {
                    let mut packet = Vec::new();
                    while !packet.ends_with(b"#") {
                        packet.push(theirs.read_u8().await.unwrap());
                    }
                    theirs.read_exact(&mut [0; 2]).await.unwrap();
                    theirs.write_all(b"+").await.unwrap();
                    let answer = packets::packet(answer.as_bytes());
                    theirs.write_all(&answer).await.unwrap();
                    assert_eq!(theirs.read_u8().await.unwrap(), b'+');
                    seen.push(String::from_utf8(packet).unwrap());
                }
                seen
            });
            let attached = attach(&mut ours, 500).await;
            assert_eq!(
                server.await.unwrap(),
                ["$QEnableErrorStrings#", "$vAttach;1f4#"]
            );
            match refused {
                None => attached.unwrap(),
                Some(why) => {
                    let error = attached.unwrap_err().to_string();
                    assert!(error.contains(why), "{error}");
                }
            }
        }
    }
}
