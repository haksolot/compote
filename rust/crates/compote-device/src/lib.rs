//! Device services for compote, as a library: the `compote-device` helper and the Rust
//! `compote` binary both reach devices through it (ADR-b2de).
//!
//! Human-readable messages go to stderr. Functions that the helper reports as `@compote`
//! events take an `on_event` callback with the event's JSON, which the helper prints and
//! compote ignores or turns into its own messages.

mod afc;
pub mod apps;
pub mod bundle;
pub mod capture;
pub mod consent;
pub mod container;
pub mod ddi;
pub mod debug;
pub mod device_error;
pub mod devices;
pub mod discovery;
pub mod info;
pub mod install;
pub mod mirror;
pub mod photos;
pub mod power;
pub mod store;
pub mod text;
pub mod timing;
pub mod usb;
mod usb_stall;
pub mod watch_app;
pub mod watches;
pub mod wifi;

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use idevice::{
    IdeviceService, RsdService,
    core_device::{AppServiceClient, OpenStdioSocketClient},
    core_device_proxy::CoreDeviceProxy,
    crashreportcopymobile::{CrashReportCopyMobileClient, flush_reports},
    installation_proxy::InstallationProxyClient,
    lockdown::LockdownClient,
    mobile_image_mounter::ImageMounter,
    provider::{IdeviceProvider, RsdProvider},
    remote_pairing::{
        RemotePairingClient, RpPairingFile, RpPairingSocket, connect_tls_psk_tunnel_native,
    },
    rsd::RsdHandshake,
    syslog_relay::SyslogRelayClient,
    tcp::{adapter::Adapter, handle::AdapterHandle},
};
use tokio::io::AsyncWriteExt;

use consent::{Act, Consent};
use usb::UsbProvider;

pub use idevice;

/// Receives the JSON of each `@compote` event a function reports.
pub type OnEvent = fn(serde_json::Value);

/// Ignores events.
pub fn no_events(_: serde_json::Value) {}

/// The stack of the thread device futures run on. Launch and mirror futures are large:
/// they overflowed the 1 MiB main-thread stack Windows gives, where Linux gives 8 MiB.
pub const MAIN_STACK_SIZE: usize = 16 << 20;

/// How long work still under way may hold up the end of the program. A read of stdin never
/// ends by itself: without this, a mirror that lost its link waited for a line of input.
const LAST_WORK: std::time::Duration = std::time::Duration::from_millis(500);

/// Runs the future `make` returns on a multi-threaded runtime, on a thread with a stack of
/// MAIN_STACK_SIZE, and returns its output.
pub fn block_on<F, T>(make: impl FnOnce() -> F + Send + 'static) -> T
where
    F: std::future::Future<Output = T>,
    T: Send + 'static,
{
    let thread = std::thread::Builder::new()
        .name("main".into())
        .stack_size(MAIN_STACK_SIZE)
        .spawn(|| {
            let runtime = tokio::runtime::Runtime::new().expect("can't start the async runtime");
            let output = runtime.block_on(make());
            runtime.shutdown_timeout(LAST_WORK);
            output
        })
        .expect("can't start the main thread");
    match thread.join() {
        Ok(output) => output,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// `error` as one line: CoreDevice errors print a whole NSError dictionary, so only the
/// outermost context and iOS's reason are kept when iOS gave one.
pub fn describe_error(error: &anyhow::Error) -> String {
    let full = format!("{error:#}");
    match device_error::readable_reason(&full) {
        Some(reason) => format!("{error}: {reason}"),
        None => full,
    }
}

// MARK: - Reaching a device

/// A device and the way to reach it: over USB, or through the CoreDevice tunnel
/// opened over Wi-Fi. Cloning it shares the Wi-Fi tunnel, so that two services can be used
/// at once (the app's console and its logs).
#[derive(Clone)]
pub enum Link {
    Usb(UsbProvider),
    Wifi {
        handle: AdapterHandle,
        handshake: RsdHandshake,
    },
}

impl Link {
    /// `udid` on USB, or the only device on USB.
    pub async fn usb(config: &Path, udid: Option<&str>) -> Result<Self> {
        Ok(Link::Usb(usb_provider(config, udid).await?))
    }

    /// The paired device `udid` (or the only paired one) over Wi-Fi, at `host` if given.
    pub async fn wifi(config: &Path, udid: Option<&str>, host: Option<SocketAddr>) -> Result<Self> {
        let target = wifi_target(config, udid, host).await?;
        let (handle, handshake) = remote_tunnel(target).await?;
        Ok(Link::Wifi { handle, handshake })
    }

    /// The device's name.
    pub async fn name(&mut self) -> Result<String> {
        match self {
            Link::Usb(provider) => {
                let mut lockdown = lockdown_session(provider).await?;
                device_name(&mut lockdown).await
            }
            Link::Wifi { handle, handshake } => {
                let mut lockdown = LockdownClient::connect_rsd(handle, handshake).await?;
                device_name(&mut lockdown).await
            }
        }
    }

    /// The user apps installed on the device, sorted by bundle ID.
    pub async fn apps(&mut self) -> Result<Vec<apps::App>> {
        let mut proxy = match self {
            Link::Usb(provider) => InstallationProxyClient::connect(provider).await?,
            Link::Wifi { handle, handshake } => {
                InstallationProxyClient::connect_rsd(handle, handshake).await?
            }
        };
        installed_apps(&mut proxy).await
    }

    /// The Apple Watches paired with the device: none with an iPad.
    pub async fn watches(&mut self) -> Result<Vec<watches::Watch>> {
        let model = match self {
            Link::Usb(provider) => {
                let mut lockdown = lockdown_session(provider).await?;
                lockdown.get_value(Some("ProductType"), None).await?
            }
            Link::Wifi { handle, handshake } => {
                let mut lockdown = LockdownClient::connect_rsd(handle, handshake).await?;
                lockdown.get_value(Some("ProductType"), None).await?
            }
        };
        if !model.as_string().is_some_and(|m| m.starts_with("iPhone")) {
            return Ok(Vec::new());
        }
        match self {
            Link::Usb(provider) => watches::paired(provider).await,
            Link::Wifi { handle, handshake } => watches::paired_rsd(handle, handshake).await,
        }
    }

    /// Uninstalls the app `bundle_id`, with its data.
    pub async fn uninstall(&mut self, bundle_id: &str) -> Result<()> {
        let mut proxy = match self {
            Link::Usb(provider) => InstallationProxyClient::connect(provider).await?,
            Link::Wifi { handle, handshake } => {
                InstallationProxyClient::connect_rsd(handle, handshake).await?
            }
        };
        proxy
            .uninstall(bundle_id, None)
            .await
            .with_context(|| format!("uninstalling {bundle_id}"))
    }

    /// A connection to the device's system log relay.
    pub async fn syslog(&mut self) -> Result<SyslogRelayClient> {
        Ok(match self {
            Link::Usb(provider) => SyslogRelayClient::connect(provider).await?,
            Link::Wifi { handle, handshake } => {
                SyslogRelayClient::connect_rsd(handle, handshake).await?
            }
        })
    }

    /// The `.ips` crash reports of `process` (all if `None`), newest first.
    pub async fn crashes(&mut self, process: Option<&str>) -> Result<Vec<String>> {
        match self {
            Link::Usb(provider) => list_crashes(provider, process).await,
            Link::Wifi { handle, handshake } => {
                flush_reports_rsd(handle, handshake).await?;
                let mut client =
                    CrashReportCopyMobileClient::connect_rsd(handle, handshake).await?;
                Ok(select_reports(client.ls(None).await?, process))
            }
        }
    }

    /// Copies the reports `names` into `out` and returns their paths.
    pub async fn pull_crashes(&mut self, names: &[String], out: &Path) -> Result<Vec<PathBuf>> {
        let mut client = match self {
            Link::Usb(provider) => CrashReportCopyMobileClient::connect(provider).await?,
            Link::Wifi { handle, handshake } => {
                CrashReportCopyMobileClient::connect_rsd(handle, handshake).await?
            }
        };
        let mut paths = Vec::new();
        pull_reports(&mut client, names, out, |path| paths.push(path.to_owned())).await?;
        Ok(paths)
    }

    /// Installs the signed `.app` or `.ipa` at `path`, replacing the installed version (which
    /// iOS stops if it runs). `on_progress` receives installation_proxy's percentage.
    pub async fn install(&mut self, path: &Path, on_progress: fn(u64)) -> Result<()> {
        let progress = move |(percent, ()): (u64, ())| async move { on_progress(percent) };
        match self {
            Link::Usb(provider) => install::install(provider, path, progress).await,
            Link::Wifi { handle, handshake } => {
                install::install_rsd(handle, handshake, path, progress).await
            }
        }
    }

    /// Mounts the developer disk image (from `ddi`, else the pinned one) unless it is mounted.
    /// Asks first on a device compote has never worked with.
    pub async fn ensure_ddi(
        &mut self,
        ddi: Option<&Path>,
        consent: &Consent,
        on_event: OnEvent,
    ) -> Result<()> {
        match self {
            Link::Usb(provider) => ensure_ddi(provider, ddi, consent, on_event).await,
            Link::Wifi { handle, handshake } => {
                ensure_ddi_rsd(handle, handshake, ddi, consent, on_event).await
            }
        }
    }

    /// Asks what `ensure_ddi` would, for a command that changes the device before it mounts.
    pub async fn ask_to_mount(&mut self, consent: &Consent) -> Result<()> {
        match self {
            Link::Usb(provider) => {
                if !consent.given() && !ddi_mounted(provider).await? {
                    ask(provider, consent, Act::Mount).await?;
                }
            }
            Link::Wifi { handle, handshake } => {
                if !consent.given() && !ddi_mounted_rsd(handle, handshake).await? {
                    ask_rsd(handle, handshake, consent, Act::Mount).await?;
                }
            }
        }
        Ok(())
    }

    /// Launches `bundle_id` (the disk image must be mounted). Unless `detach`, forwards its
    /// standard output and error to ours until it exits or Ctrl-C is pressed.
    pub async fn launch(
        &mut self,
        bundle_id: &str,
        args: &[String],
        detach: bool,
        on_event: OnEvent,
    ) -> Result<Launched> {
        match self {
            Link::Usb(provider) => launch(provider, bundle_id, args, detach, on_event).await,
            Link::Wifi { handle, handshake } => {
                launch_through(
                    handle.clone(),
                    handshake.clone(),
                    bundle_id,
                    args,
                    detach,
                    on_event,
                )
                .await
            }
        }
    }
}

pub async fn lockdown_session(provider: &dyn IdeviceProvider) -> Result<LockdownClient> {
    let mut lockdown = LockdownClient::connect(provider).await?;
    lockdown
        .start_session(&provider.get_pairing_file().await?)
        .await?;
    Ok(lockdown)
}

/// `udid` on USB, or the only device on USB, paired: asks to trust this computer if needed.
pub async fn usb_provider(config: &Path, udid: Option<&str>) -> Result<UsbProvider> {
    Ok(usb_device(config, udid).await?.provider)
}

/// The device of [`usb_provider`], with its UDID.
pub async fn usb_device(config: &Path, udid: Option<&str>) -> Result<usb::Attached> {
    let devices = usb::attached(config).await?;
    let device = match udid {
        Some(udid) => devices
            .into_iter()
            .find(|d| d.udid == udid)
            .ok_or_else(|| missing(&format!("device {udid} is not connected"), Some(udid)))?,
        None => {
            let mut devices = devices.into_iter();
            let first = devices
                .next()
                .ok_or_else(|| missing("no device connected", None))?;
            if devices.any(|d| d.udid != first.udid) {
                bail!("several devices are connected; pass --udid");
            }
            first
        }
    };
    device.provider.ensure_paired().await?;
    mirror::leftover::end_over_usb(config, &device.udid, &device.provider).await;
    watch_app::end_leftovers(&Link::Usb(device.provider.clone()), config, &device.udid).await;
    Ok(device)
}

/// usbmuxd lists no such device: say so, and why when the iPhone is on USB all the same.
fn missing(message: &str, udid: Option<&str>) -> anyhow::Error {
    missing_in(Path::new("/sys/bus/usb/devices"), message, udid)
}

fn missing_in(sysfs_devices: &Path, message: &str, udid: Option<&str>) -> anyhow::Error {
    let on_usb = usb_stall::usb_iphones(sysfs_devices);
    match usb_stall::explain_missing(udid, &on_usb) {
        Some(why) => anyhow!("{message}: {why}"),
        None => anyhow!("{message}"),
    }
}

pub async fn installed_apps(proxy: &mut InstallationProxyClient) -> Result<Vec<apps::App>> {
    let lookup = proxy
        .get_apps(Some("User"), None)
        .await
        .context("listing installed apps")?;
    Ok(apps::from_lookup(&lookup))
}

pub async fn device_name(lockdown: &mut LockdownClient) -> Result<String> {
    let value = lockdown.get_value(Some("DeviceName"), None).await?;
    Ok(value
        .as_string()
        .context("the device didn't give its name")?
        .to_string())
}

// MARK: - Developer disk image

/// Image type of the personalized developer disk image used since iOS 17.
const PERSONALIZED: &str = "Personalized";

/// Asks the user about the device on USB, by its name, unless `consent` is given.
pub async fn ask(provider: &dyn IdeviceProvider, consent: &Consent, act: Act) -> Result<()> {
    if consent.given() {
        return Ok(());
    }
    let name = async { device_name(&mut lockdown_session(provider).await?).await };
    // A device that doesn't say its name is asked about all the same.
    let name = name.await.unwrap_or_default();
    consent.ask(act, &name, false).await
}

/// [`ask`], through the CoreDevice tunnel opened over Wi-Fi.
pub async fn ask_rsd(
    handle: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
    consent: &Consent,
    act: Act,
) -> Result<()> {
    if consent.given() {
        return Ok(());
    }
    let name = async {
        let mut lockdown = LockdownClient::connect_rsd(handle, handshake).await?;
        device_name(&mut lockdown).await
    };
    let name = name.await.unwrap_or_default();
    consent.ask(act, &name, true).await
}

pub async fn ddi_mounted(provider: &dyn IdeviceProvider) -> Result<bool> {
    let mut mounter = ImageMounter::connect(provider).await?;
    Ok(mounter.lookup_image(PERSONALIZED).await.is_ok())
}

/// Mounts the developer disk image unless it is mounted, after asking if `consent` isn't given.
pub async fn ensure_ddi(
    provider: &dyn IdeviceProvider,
    ddi: Option<&Path>,
    consent: &Consent,
    on_event: OnEvent,
) -> Result<()> {
    // Even when there is nothing to mount: it remembers a device named with --udid.
    let given = consent.given();
    if ddi_mounted(provider).await? {
        return Ok(());
    }
    if !given {
        ask(provider, consent, Act::Mount).await?;
    }
    let (manifest, image, trust_cache) = read_ddi(ddi).await?;
    let chip_id = unique_chip_id(provider).await?;

    eprintln!("Mounting the developer disk image (Apple personalizes it for this device)...");
    let mut mounter = ImageMounter::connect(provider).await?;
    mounter
        .mount_personalized(provider, image, trust_cache, &manifest, None, chip_id)
        .await
        .context("mounting the developer disk image")?;
    on_event(serde_json::json!({ "event": "ddi-mounted" }));
    Ok(())
}

async fn unique_chip_id(provider: &dyn IdeviceProvider) -> Result<u64> {
    let mut lockdown = LockdownClient::connect(provider).await?;
    lockdown
        .start_session(&provider.get_pairing_file().await?)
        .await?;
    let value = lockdown.get_value(Some("UniqueChipID"), None).await?;
    value
        .as_unsigned_integer()
        .ok_or_else(|| anyhow!("unexpected UniqueChipID: {value:?}"))
}

pub async fn ddi_mounted_rsd(
    handle: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
) -> Result<bool> {
    let mut mounter = ImageMounter::connect_rsd(handle, handshake).await?;
    Ok(mounter.lookup_image(PERSONALIZED).await.is_ok())
}

/// [`ensure_ddi`], through the CoreDevice tunnel.
pub async fn ensure_ddi_rsd(
    handle: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
    ddi: Option<&Path>,
    consent: &Consent,
    on_event: OnEvent,
) -> Result<()> {
    let given = consent.given();
    if ddi_mounted_rsd(handle, handshake).await? {
        return Ok(());
    }
    if !given {
        ask_rsd(handle, handshake, consent, Act::Mount).await?;
    }
    let (manifest, image, trust_cache) = read_ddi(ddi).await?;
    let mut lockdown = LockdownClient::connect_rsd(handle, handshake).await?;
    let value = lockdown.get_value(Some("UniqueChipID"), None).await?;
    let chip_id = value
        .as_unsigned_integer()
        .ok_or_else(|| anyhow!("unexpected UniqueChipID: {value:?}"))?;

    eprintln!("Mounting the developer disk image (Apple personalizes it for this device)...");
    let mut mounter = ImageMounter::connect_rsd(handle, handshake).await?;
    mounter
        .mount_personalized_rsd(
            handle,
            handshake,
            image,
            trust_cache,
            &manifest,
            None,
            chip_id,
        )
        .await
        .context("mounting the developer disk image")?;
    on_event(serde_json::json!({ "event": "ddi-mounted" }));
    Ok(())
}

/// The build manifest, image and trust cache of the developer disk image in `ddi`, or of the
/// pinned one in compote's cache, downloaded first if needed.
async fn read_ddi(ddi: Option<&Path>) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let ddi = match ddi {
        Some(ddi) => ddi.to_owned(),
        None => tokio::task::spawn_blocking(ddi::ensure).await??,
    };
    let read = |name: &str| {
        let path = ddi.join(name);
        std::fs::read(&path).with_context(|| format!("reading {}", path.display()))
    };
    Ok((
        read("BuildManifest.plist")?,
        read("Image.dmg")?,
        read("Image.dmg.trustcache")?,
    ))
}

// MARK: - Launch

/// A launched app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Launched {
    pub pid: u32,
    pub end: LaunchEnd,
}

/// Where following a launched app stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchEnd {
    /// Launched detached: its output was not followed.
    Started,
    /// Its output stream closed: the app exited.
    Exited,
    /// Ctrl-C: no longer followed, the app keeps running.
    Detached,
}

pub async fn launch(
    provider: &dyn IdeviceProvider,
    bundle_id: &str,
    args: &[String],
    detach: bool,
    on_event: OnEvent,
) -> Result<Launched> {
    let (handle, handshake) = usb_tunnel(provider).await?;
    launch_through(handle, handshake, bundle_id, args, detach, on_event).await
}

/// Opens the CoreDevice tunnel through lockdown, for the services USB only offers there.
pub async fn usb_tunnel(provider: &dyn IdeviceProvider) -> Result<(AdapterHandle, RsdHandshake)> {
    let proxy = CoreDeviceProxy::connect(provider)
        .await
        .context("can't open a CoreDevice tunnel (needs iOS 17.4 or later)")?;
    let rsd_port = proxy.tunnel_info().server_rsd_port;
    let adapter = proxy.create_software_tunnel()?;
    let mut handle = adapter.to_async_handle();
    let rsd = handle.connect_to_service_port(rsd_port).await?;
    let handshake = RsdHandshake::new(rsd).await?;
    Ok((handle, handshake))
}

pub async fn launch_through(
    mut handle: AdapterHandle,
    mut handshake: RsdHandshake,
    bundle_id: &str,
    args: &[String],
    detach: bool,
    on_event: OnEvent,
) -> Result<Launched> {
    // Same order as Xcode: the app service first, then the stdio socket.
    let mut apps = AppServiceClient::connect_rsd(&mut handle, &mut handshake)
        .await
        .context("can't reach the app service; is the developer disk image mounted?")?;

    let mut stdio = if detach {
        None
    } else {
        Some(OpenStdioSocketClient::connect_rsd(&mut handle, &mut handshake).await?)
    };
    let stdio_uuid = match stdio.as_mut() {
        Some(stdio) => Some(
            stdio
                .read_uuid()
                .await
                .context("opening the app's console")?,
        ),
        None => None,
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let response = apps
        .launch_application(bundle_id, &args, true, false, None, None, stdio_uuid)
        .await
        .with_context(|| format!("launching {bundle_id}"))?;
    let pid = response.pid;
    on_event(serde_json::json!({ "event": "launched", "pid": pid }));

    let Some(mut stdio) = stdio else {
        return Ok(Launched {
            pid,
            end: LaunchEnd::Started,
        });
    };
    let mut stdout = tokio::io::stdout();
    let end = tokio::select! {
        result = forward(&mut stdio.inner, &mut stdout) => {
            // The stream closes when the app exits.
            let _ = result;
            on_event(serde_json::json!({ "event": "exited", "pid": pid }));
            LaunchEnd::Exited
        }
        _ = tokio::signal::ctrl_c() => {
            stdout.flush().await?;
            on_event(serde_json::json!({ "event": "detached", "pid": pid }));
            LaunchEnd::Detached
        }
    };
    Ok(Launched { pid, end })
}

/// Copies the app's output as it arrives, flushing each chunk so it shows up at once.
async fn forward(
    from: &mut (impl tokio::io::AsyncRead + Unpin + ?Sized),
    to: &mut (impl tokio::io::AsyncWrite + Unpin),
) -> std::io::Result<()> {
    use tokio::io::AsyncReadExt;
    let mut buffer = [0u8; 8192];
    loop {
        let read = from.read(&mut buffer).await?;
        if read == 0 {
            return Ok(());
        }
        to.write_all(&buffer[..read]).await?;
        to.flush().await?;
    }
}

// MARK: - Remote Pairing (network)

/// Name this computer gives itself when pairing.
pub const HOST_NAME: &str = "compote";

pub struct RemoteTarget {
    pub udid: String,
    pub addr: SocketAddr,
    pub pairing: RpPairingFile,
    /// Config directory in which to remember `addr` once the device answers.
    pub remember: Option<PathBuf>,
}

/// The port iOS's Remote Pairing service has listened on in every test so far.
const REMOTE_PAIRING_PORT: u16 = 49152;

/// `ADDRESS:PORT`, `[IPv6]:PORT`, or an address alone on REMOTE_PAIRING_PORT.
pub fn parse_host(value: &str) -> Result<SocketAddr, String> {
    if let Ok(addr) = value.parse::<SocketAddr>() {
        return Ok(addr);
    }
    value
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .map(|ip| SocketAddr::new(ip, REMOTE_PAIRING_PORT))
        .map_err(|_| format!("'{value}' is not an IP address, with or without a port"))
}

/// How long to look for a device on the network before giving up.
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a device gets to answer at its last address before compote looks for it over mDNS.
const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);

/// The paired device to reach over Wi-Fi: `udid`, or the only paired device; at `host`,
/// at its last address, or wherever it advertises itself on the local network.
pub async fn wifi_target(
    config: &Path,
    udid: Option<&str>,
    host: Option<SocketAddr>,
) -> Result<RemoteTarget> {
    let paired = store::paired_devices(config);
    let udid = match udid {
        Some(udid) => udid.to_string(),
        None => match paired.as_slice() {
            [only] => only.clone(),
            [] => bail!("no device is paired for Wi-Fi; plug one in and run compote wifi enable"),
            _ => bail!("several devices are paired for Wi-Fi; pass --udid"),
        },
    };
    let record = store::remote_pairing_path(config, &udid).with_context(|| {
        format!("{udid} is not paired for Wi-Fi; plug it in and run compote wifi enable")
    })?;
    let addr = match host {
        Some(addr) => addr,
        None => {
            let device: Vec<_> = discovery::load_paired(config)
                .into_iter()
                .filter(|d| d.udid == udid)
                .collect();
            let found = locate(config, device, DISCOVERY_TIMEOUT).await?;
            found.first().map(|(_, addr)| *addr).with_context(|| {
                format!("{udid} wasn't found on the local network; check that it is unlocked and on the same Wi-Fi")
            })?
        }
    };
    let pairing = RpPairingFile::read_from_file(&record)
        .await
        .with_context(|| format!("reading {}", record.display()))?;
    Ok(RemoteTarget {
        udid,
        addr,
        pairing,
        remember: Some(config.to_path_buf()),
    })
}

/// Where each of `devices` can be reached: its last address if it still answers there,
/// else the address it advertises over mDNS, looked for up to `timeout`.
async fn locate(
    config: &Path,
    devices: Vec<discovery::PairedDevice>,
    timeout: Duration,
) -> Result<Vec<(String, SocketAddr)>> {
    let mut located = Vec::new();
    let mut missing = Vec::new();
    for device in devices {
        match store::last_address(config, &device.udid) {
            Some(addr) if answers(addr).await => located.push((device.udid, addr)),
            _ => missing.push(device),
        }
    }
    if !missing.is_empty() {
        let wanted = missing.clone();
        let adverts = discovery::browse(timeout, move |seen| {
            let found = discovery::match_adverts(&wanted, seen);
            wanted
                .iter()
                .all(|d| found.iter().any(|f| f.udid == d.udid && f.host.is_ipv4()))
        })
        .await?;
        for found in discovery::match_adverts(&missing, &adverts) {
            located.push((found.udid, SocketAddr::new(found.host, found.port)));
        }
    }
    Ok(located)
}

/// Whether something accepts connections at `addr` within PROBE_TIMEOUT.
async fn answers(addr: SocketAddr) -> bool {
    matches!(
        tokio::time::timeout(PROBE_TIMEOUT, tokio::net::TcpStream::connect(addr)).await,
        Ok(Ok(_))
    )
}

/// The devices on USB and, unless on USB too, the paired devices reachable over Wi-Fi.
/// A device that can't be reached is left out rather than failing the whole list.
/// With `host`, Wi-Fi devices are only looked for there.
pub async fn list_devices(
    config: &Path,
    transport: devices::Transport,
    timeout: Duration,
    udid: Option<&str>,
    host: Option<SocketAddr>,
) -> Vec<devices::Device> {
    let mut usb: Vec<(String, String)> = Vec::new();
    if transport.usb()
        && let Ok(attached) = usb::attached(config).await
    {
        for device in attached {
            let name = async {
                let mut lockdown = match lockdown_session(&device.provider).await {
                    Ok(lockdown) => lockdown,
                    // The name needs no trust.
                    Err(_) => LockdownClient::connect(&device.provider).await?,
                };
                device_name(&mut lockdown).await
            };
            // Not trusted yet: still list it, compote will say what to do when it connects.
            let name = name.await.unwrap_or_else(|_| device.udid.clone());
            usb.push((device.udid, name));
        }
    }
    let mut wifi = Vec::new();
    if transport.wifi() {
        let paired: Vec<_> = discovery::load_paired(config)
            .into_iter()
            .filter(|d| !usb.iter().any(|(u, _)| *u == d.udid))
            .filter(|d| udid.is_none_or(|u| u == d.udid))
            .collect();
        let located = match host {
            // Whichever paired device verifies its record there is the one at `host`.
            Some(host) => paired.into_iter().map(|d| (d.udid, host)).collect(),
            None if paired.is_empty() => Vec::new(),
            None => locate(config, paired, timeout).await.unwrap_or_default(),
        };
        for (udid, addr) in located {
            let Some(record) = store::remote_pairing_path(config, &udid) else {
                continue;
            };
            let Ok(pairing) = RpPairingFile::read_from_file(&record).await else {
                continue;
            };
            let target = RemoteTarget {
                udid: udid.clone(),
                addr,
                pairing,
                remember: Some(config.to_path_buf()),
            };
            let name = async {
                let (mut handle, mut handshake) = remote_tunnel(target).await?;
                let mut lockdown = LockdownClient::connect_rsd(&mut handle, &mut handshake).await?;
                device_name(&mut lockdown).await
            };
            if let Ok(name) = name.await {
                wifi.push((udid, name, addr));
            }
        }
    }
    devices::merge(usb, wifi)
}

/// compote's config directory, where device records are kept: $XDG_CONFIG_HOME/compote or
/// ~/.config/compote (%APPDATA%\compote on Windows).
pub fn default_config_dir() -> Result<PathBuf> {
    let env: std::collections::HashMap<String, String> = std::env::vars().collect();
    let home = std::env::home_dir().context("can't find the home directory")?;
    Ok(store::config_dir(&env, &home))
}

/// A connection that sends what it is given at once. By default a small packet waits until
/// the one before is acknowledged: a touch would wait for the answer to the last control
/// report, a trip over Wi-Fi at least (TASK-4ad9).
async fn connect_tcp(addr: SocketAddr) -> std::io::Result<tokio::net::TcpStream> {
    let stream = tokio::net::TcpStream::connect(addr).await?;
    stream.set_nodelay(true)?;
    Ok(stream)
}

/// Opens the CoreDevice tunnel over the network: verify the Remote Pairing record,
/// ask the device for a tunnel listener, then TLS-PSK and a userspace TCP stack.
pub async fn remote_tunnel(mut remote: RemoteTarget) -> Result<(AdapterHandle, RsdHandshake)> {
    let stream = connect_tcp(remote.addr)
        .await
        .with_context(|| format!("connecting to {}", remote.addr))?;
    let mut client = RemotePairingClient::new(RpPairingSocket::new(stream), HOST_NAME);
    client
        .connect(&mut remote.pairing, async || String::new())
        .await
        .context(
            "verifying the Remote Pairing record (pair again over USB with compote wifi enable)",
        )?;
    if let Some(config) = &remote.remember
        && let Err(error) = store::save_last_address(config, &remote.udid, remote.addr)
    {
        eprintln!("warning: can't remember the device's address: {error:#}");
    }
    let port = client
        .create_tcp_listener()
        .await
        .context("asking the device for a tunnel")?;
    let tunnel_stream = connect_tcp(SocketAddr::new(remote.addr.ip(), port)).await?;
    let tunnel = connect_tls_psk_tunnel_native(tunnel_stream, client.encryption_key())
        .await
        .context("opening the encrypted tunnel")?;
    let client_ip: std::net::IpAddr = tunnel.info.client_address.parse()?;
    let server_ip: std::net::IpAddr = tunnel.info.server_address.parse()?;
    let rsd_port = tunnel.info.server_rsd_port;
    let adapter = Adapter::new(Box::new(tunnel.into_inner()), client_ip, server_ip);
    let mut handle = adapter.to_async_handle();
    let rsd = handle.connect_to_service_port(rsd_port).await?;
    let mut handshake = RsdHandshake::new(rsd).await?;
    if let Some(config) = &remote.remember {
        mirror::leftover::end(config, &remote.udid, &mut handle, &mut handshake).await;
    }
    Ok((handle, handshake))
}

// MARK: - Crash reports

pub async fn list_crashes(
    provider: &dyn IdeviceProvider,
    process: Option<&str>,
) -> Result<Vec<String>> {
    // Moves new reports to the folder the copy service can read.
    flush_reports(provider)
        .await
        .context("flushing crash reports")?;
    let mut client = CrashReportCopyMobileClient::connect(provider).await?;
    Ok(select_reports(client.ls(None).await?, process))
}

/// The `.ips` reports of `process` (all if `None`), newest first.
pub fn select_reports(names: Vec<String>, process: Option<&str>) -> Vec<String> {
    let mut reports: Vec<String> = names
        .into_iter()
        .filter(|name| name.ends_with(".ips"))
        .filter(|name| process.is_none_or(|p| name.starts_with(&format!("{p}-"))))
        .collect();
    // Names end with the date, e.g. Hello-2026-12-18-204306.ips: sort newest first.
    reports.sort_by(|a, b| report_date(b).cmp(report_date(a)));
    reports
}

/// Moves new crash reports to the folder the copy service reads, through the tunnel.
/// The shim answers "ping" once it is done, as crashreportmover does over lockdown.
pub async fn flush_reports_rsd(handle: &mut AdapterHandle, handshake: &RsdHandshake) -> Result<()> {
    let service = handshake
        .services
        .get("com.apple.crashreportmover.shim.remote")
        .context("the device offers no crash report mover over the network")?;
    let stream = handle.connect_to_service_port(service.port).await?;
    let mut mover = idevice::Idevice::new(Box::new(stream), "compote-device");
    mover.rsd_checkin().await?;
    let answer = mover.read_raw(4).await.context("flushing crash reports")?;
    if answer != b"ping" {
        bail!("unexpected answer from the crash report mover: {answer:02X?}");
    }
    Ok(())
}

/// Copies the reports `names` into `out`, calling `pulled` with each file's path once written.
pub async fn pull_reports(
    client: &mut CrashReportCopyMobileClient,
    names: &[String],
    out: &Path,
    mut pulled: impl FnMut(&Path),
) -> Result<()> {
    std::fs::create_dir_all(out)?;
    for name in names {
        let data = client
            .pull(name.clone())
            .await
            .with_context(|| format!("pulling {name}"))?;
        let file = out.join(Path::new(name).file_name().context("invalid report name")?);
        std::fs::write(&file, data)?;
        pulled(&file);
    }
    Ok(())
}

fn report_date(name: &str) -> &str {
    let stem = name.trim_end_matches(".ips");
    stem.len()
        .checked_sub(17)
        .map_or(stem, |start| &stem[start..])
}

#[cfg(test)]
mod tests {
    use super::{parse_host, report_date, select_reports};

    #[test]
    fn a_read_that_never_ends_does_not_hold_up_the_end() {
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let start = std::time::Instant::now();
        let output = super::block_on(move || async {
            // As tokio reads stdin; ends by itself after a while so that a failure is told.
            tokio::task::spawn_blocking(move || {
                wait.recv_timeout(std::time::Duration::from_secs(20))
            });
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            42
        });
        assert_eq!(output, 42);
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        drop(release);
    }

    #[test]
    fn selects_the_process_reports_newest_first() {
        let names = vec![
            "Hello-2026-12-18-204306.ips".to_string(),
            "Hello-2026-12-18-215702.ips".to_string(),
            "HelloWorld-2026-12-19-000000.ips".to_string(),
            "Hello-2026-12-19-001000.synced".to_string(),
            "Other-2026-12-19-010000.ips".to_string(),
        ];
        assert_eq!(
            select_reports(names.clone(), Some("Hello")),
            ["Hello-2026-12-18-215702.ips", "Hello-2026-12-18-204306.ips"]
        );
        assert_eq!(select_reports(names, None).len(), 4);
    }

    #[test]
    fn extracts_report_date() {
        assert_eq!(
            report_date("Hello-2026-12-18-204306.ips"),
            "2026-12-18-204306"
        );
        assert_eq!(
            report_date("my-app-2026-01-02-030405.ips"),
            "2026-01-02-030405"
        );
        assert!(
            report_date("Hello-2026-12-18-204306.ips") > report_date("Hello-2026-12-17-235959.ips")
        );
    }

    #[test]
    fn host_port_defaults_to_remote_pairing() {
        assert_eq!(
            parse_host("192.168.1.18"),
            Ok("192.168.1.18:49152".parse().unwrap())
        );
        assert_eq!(
            parse_host("fe80::1"),
            Ok("[fe80::1]:49152".parse().unwrap())
        );
        assert_eq!(
            parse_host("[fe80::1]"),
            Ok("[fe80::1]:49152".parse().unwrap())
        );
        assert_eq!(
            parse_host("[fe80::1]:6000"),
            Ok("[fe80::1]:6000".parse().unwrap())
        );
        assert!(parse_host("iphone.local").is_err());
    }

    /// TASK-2d6b: usbmuxd lists nothing while the iPhone sits on USB (config 4: PTP,
    /// usbmux, NCM), as after 'RX transfer stalled'. The error must say so, not just
    /// "no device connected".
    // A fake sysfs tree needs ':' in directory names, which Windows forbids.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_device_usbmuxd_dropped_is_named_with_the_stall() {
        use std::fs;
        let root = tempfile::tempdir().unwrap();
        let device = root.path().join("1-3");
        for (i, (class, sub, proto)) in [("06", "01", "01"), ("ff", "fe", "02"), ("ff", "fd", "01")]
            .into_iter()
            .enumerate()
        {
            let interface = device.join(format!("1-3:4.{i}"));
            fs::create_dir_all(&interface).unwrap();
            fs::write(interface.join("bInterfaceClass"), format!("{class}\n")).unwrap();
            fs::write(interface.join("bInterfaceSubClass"), format!("{sub}\n")).unwrap();
            fs::write(interface.join("bInterfaceProtocol"), format!("{proto}\n")).unwrap();
        }
        fs::write(device.join("idVendor"), "05ac\n").unwrap();
        fs::write(device.join("serial"), "00008030001A2B3C4D5E802E\n").unwrap();

        let message = super::missing_in(root.path(), "no device connected", None).to_string();
        assert!(message.starts_with("no device connected: "), "{message}");
        assert!(message.contains("usbmuxd doesn't list it"), "{message}");
        assert!(message.contains("RX transfer stalled"), "{message}");

        let empty = tempfile::tempdir().unwrap();
        assert_eq!(
            super::missing_in(empty.path(), "no device connected", None).to_string(),
            "no device connected"
        );
    }
}

#[cfg(test)]
mod connect_tests {
    #[tokio::test]
    async fn a_small_packet_doesnt_wait_for_the_one_before() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        assert!(super::connect_tcp(addr).await.unwrap().nodelay().unwrap());
    }
}
