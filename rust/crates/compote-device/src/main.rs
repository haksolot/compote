//! `compote-device`: device services that need iOS 17+ CoreDevice, for compote.
//!
//! The Swift implementation of compote calls this helper. Human-readable messages go to
//! stderr; lines starting with `@compote ` on stderr are JSON events for the caller.

mod apps;
mod ddi;
mod device_error;
mod devices;
mod discovery;
mod mirror;
mod store;
mod usb_stall;
mod watches;

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use idevice::{
    IdeviceService, RsdService,
    companion_proxy::CompanionProxy,
    core_device::{AppServiceClient, OpenStdioSocketClient},
    core_device_proxy::CoreDeviceProxy,
    crashreportcopymobile::{CrashReportCopyMobileClient, flush_reports},
    installation_proxy::InstallationProxyClient,
    lockdown::LockdownClient,
    mobile_image_mounter::ImageMounter,
    provider::{IdeviceProvider, RsdProvider},
    remote_pairing::{
        RemotePairingClient, RemotePairingLockdownService, RpPairingFile, RpPairingSocket,
        connect_tls_psk_tunnel_native,
    },
    rsd::RsdHandshake,
    syslog_relay::SyslogRelayClient,
    tcp::{adapter::Adapter, handle::AdapterHandle},
    usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdConnection},
    utils::installation::{install_package_with_callback, install_package_with_callback_rsd},
};
use tokio::io::AsyncWriteExt;

#[derive(Parser)]
#[command(
    name = "compote-device",
    version,
    about = "Device services for compote"
)]
struct Cli {
    /// UDID of the device. Defaults to the only connected device.
    #[arg(long, global = true)]
    udid: Option<String>,

    /// compote's config directory, where device records are kept.
    /// Defaults to $XDG_CONFIG_HOME/compote or ~/.config/compote (%APPDATA%\compote on Windows).
    #[arg(long, global = true)]
    config_dir: Option<PathBuf>,

    /// Reach the device over Wi-Fi instead of USB. It must have been paired with
    /// `wifi-enable`; it is found on the local network unless --host is given.
    #[arg(long, global = true)]
    wifi: bool,

    /// With --wifi, the device's address, with its port (49152 if omitted), instead of
    /// looking for it on the network. Once the device answers there, it is remembered.
    #[arg(long, global = true, requires = "wifi", value_parser = parse_host)]
    host: Option<SocketAddr>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show the device's name, iOS version and Wi-Fi MAC address.
    Info,
    /// Pair the device for Wi-Fi (over USB): allow network connections and save a
    /// Remote Pairing record in the config directory. Running it again is harmless.
    WifiEnable,
    /// List paired devices and devices on USB, with their Wi-Fi state, as JSON.
    WifiStatus,
    /// List the paired devices found on the local network, as JSON.
    WifiDevices {
        /// How long to listen, in milliseconds.
        #[arg(long, default_value_t = 3000)]
        timeout_ms: u64,
    },
    /// List the devices that can be reached, as JSON: on USB, and paired devices on the
    /// local network (at their last address, else found over mDNS).
    Devices {
        #[arg(long, value_enum, default_value_t = devices::Transport::Any)]
        transport: devices::Transport,
        /// How long to look for Wi-Fi devices over mDNS, in milliseconds.
        #[arg(long, default_value_t = 3000)]
        timeout_ms: u64,
    },
    /// List the services the device offers through the CoreDevice tunnel.
    RsdServices,
    /// Print the device's name.
    Name,
    /// List the user apps installed on the device, as JSON.
    Apps,
    /// Stream the device's system log, one raw relay record per line, until stopped.
    Syslog,
    /// Install a signed .ipa or .app, replacing the installed version.
    Install { path: PathBuf },
    /// Show whether the developer disk image is mounted.
    DdiStatus,
    /// Mount the personalized developer disk image if it isn't mounted.
    DdiMount {
        /// Folder with BuildManifest.plist, Image.dmg and Image.dmg.trustcache. Defaults to
        /// the pinned image in compote's cache, downloaded and checked first if needed.
        #[arg(long)]
        ddi: Option<PathBuf>,
    },
    /// Launch an installed app and stream its standard output and error.
    Launch {
        bundle_id: String,
        /// Mount the developer disk image from this folder if needed. Defaults to the pinned
        /// image in compote's cache, downloaded and checked first if needed.
        #[arg(long)]
        ddi: Option<PathBuf>,
        /// Return once the app has started instead of streaming its output.
        #[arg(long)]
        detach: bool,
        /// Skip the developer disk image check (experiments).
        #[arg(long, hide = true)]
        no_ddi_check: bool,
        /// Arguments passed to the app.
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// List crash reports on the device, newest first, as JSON.
    Crashes {
        /// Only reports whose file name starts with this process name.
        #[arg(long)]
        process: Option<String>,
    },
    /// List the Apple Watches paired with the iPhone: name, model, watchOS version and
    /// UDID, one per line, and as a `watches` event.
    Watches,
    /// Mirror the screen: H.265 (Annex B) on stdout, input as JSON lines on stdin, events
    /// on stderr (SPEC-2677). Try `compote-device mirror-stream | ffplay -fflags nobuffer
    /// -flags low_delay -framedrop -probesize 32 -analyzeduration 0 -vf setpts=0 -f hevc -`
    /// (`setpts=0` keeps ffplay from playing the stream at an assumed 25 fps and lagging).
    MirrorStream {
        /// Mirror this Apple Watch through the iPhone instead (not supported yet).
        #[arg(long)]
        watch: Option<String>,
        /// Mount the developer disk image from this folder if needed.
        #[arg(long)]
        ddi: Option<PathBuf>,
        /// The device's hardware-keyboard layout for {"text"} lines: us or fr.
        /// Defaults to fr for a device in the fr_FR locale, us otherwise.
        #[arg(long, value_parser = parse_layout)]
        keyboard_layout: Option<mirror::keyboard::Layout>,
        /// Send keyboard input even when the device can't be seen unlocking.
        #[arg(long)]
        allow_keyboard: bool,
    },
    /// Copy crash reports from the device.
    PullCrash {
        /// Report names, as listed by `crashes`.
        #[arg(required = true)]
        names: Vec<String>,
        #[arg(long, default_value = ".")]
        out: PathBuf,
    },
}

/// The stack of the thread `async_main` runs on. Its futures (launch, mirror) are large:
/// they overflowed the 1 MiB main-thread stack Windows gives, where Linux gives 8 MiB.
const MAIN_STACK_SIZE: usize = 16 << 20;

fn main() {
    unblock_signals();
    // Spawned after unblock_signals, so it inherits the unblocked mask.
    let main = std::thread::Builder::new()
        .name("main".into())
        .stack_size(MAIN_STACK_SIZE)
        .spawn(|| {
            tokio::runtime::Runtime::new()
                .expect("can't start the async runtime")
                .block_on(async_main());
        })
        .expect("can't start the main thread");
    if let Err(panic) = main.join() {
        std::panic::resume_unwind(panic);
    }
}

/// compote (Swift) starts this helper with SIGINT and SIGTERM blocked, inherited from its
/// own threads; unblocked, Ctrl-C and `terminate()` reach the helper. Must run before the
/// runtime starts its threads, which inherit the mask.
fn unblock_signals() {
    #[cfg(unix)]
    // SAFETY: an empty set is a valid mask, and no other thread exists yet.
    unsafe {
        let mut empty: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut empty);
        libc::pthread_sigmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut());
    }
}

async fn async_main() {
    // RUST_LOG=debug shows what idevice does, to diagnose a device that doesn't answer.
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    if let Err(error) = run(cli).await {
        let full = format!("{error:#}");
        // CoreDevice errors print a whole NSError dictionary: keep the outermost context and iOS's reason.
        match device_error::readable_reason(&full) {
            Some(reason) => eprintln!("error: {error}: {reason}"),
            None => eprintln!("error: {full}"),
        }
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let config = match &cli.config_dir {
        Some(dir) => dir.clone(),
        None => default_config_dir()?,
    };
    match &cli.command {
        Command::WifiEnable => return wifi_enable(cli.udid.as_deref(), &config).await,
        Command::WifiStatus => return wifi_status(&config).await,
        Command::WifiDevices { timeout_ms } => {
            let paired = discovery::load_paired(&config);
            let adverts = if paired.is_empty() {
                Vec::new()
            } else {
                discovery::browse(Duration::from_millis(*timeout_ms), |_| false).await?
            };
            println!(
                "{}",
                serde_json::to_string(&discovery::match_adverts(&paired, &adverts))?
            );
            return Ok(());
        }
        Command::Devices {
            transport,
            timeout_ms,
        } => {
            let found = list_devices(
                &config,
                *transport,
                Duration::from_millis(*timeout_ms),
                cli.udid.as_deref(),
                cli.host,
            )
            .await;
            println!("{}", serde_json::to_string(&found)?);
            return Ok(());
        }
        _ => {}
    }
    if cli.wifi {
        let target = wifi_target(&config, cli.udid.as_deref(), cli.host).await?;
        let (handle, handshake) = remote_tunnel(target).await?;
        return run_wifi(cli.command, handle, handshake).await;
    }
    if let Command::RsdServices = &cli.command {
        bail!("rsd-services needs --wifi");
    }
    let provider = usbmuxd_provider(cli.udid.as_deref()).await?;
    let provider = &provider as &dyn IdeviceProvider;
    match cli.command {
        Command::Info => {
            let mut lockdown = lockdown_session(provider).await?;
            for key in ["DeviceName", "ProductVersion", "WiFiAddress"] {
                let value = lockdown.get_value(Some(key), None).await?;
                println!("{key}: {}", value.as_string().unwrap_or("?"));
            }
            let wifi = lockdown.get_value(Some(WIFI_KEY), Some(WIFI_DOMAIN)).await;
            println!("{WIFI_KEY}: {:?}", wifi.ok().and_then(|v| v.as_boolean()));
            // Read by `compote doctor`; absent before iOS 16, printed `?` then.
            let developer_mode = lockdown
                .get_value(
                    Some("DeveloperModeStatus"),
                    Some("com.apple.security.mac.amfi"),
                )
                .await
                .ok()
                .and_then(|v| v.as_boolean());
            println!(
                "DeveloperModeStatus: {}",
                developer_mode.map_or("?".to_owned(), |b| b.to_string())
            );
        }
        Command::Apps => {
            let mut proxy = InstallationProxyClient::connect(provider).await?;
            print_apps(&mut proxy).await?;
        }
        Command::Syslog => {
            let mut relay = SyslogRelayClient::connect(provider).await?;
            stream_syslog(&mut relay).await?;
        }
        Command::Name => {
            let mut lockdown = lockdown_session(provider).await?;
            println!("{}", device_name(&mut lockdown).await?);
        }
        Command::Install { path } => {
            event(serde_json::json!({ "event": "uploading" }));
            install_package_with_callback(provider, &path, None, report_install, ())
                .await
                .context("installing the app")?;
            event(serde_json::json!({ "event": "installed" }));
        }
        Command::WifiEnable
        | Command::WifiStatus
        | Command::WifiDevices { .. }
        | Command::Devices { .. }
        | Command::RsdServices => {
            unreachable!()
        }
        Command::DdiStatus => {
            let mounted = ddi_mounted(provider).await?;
            println!("{}", if mounted { "mounted" } else { "not mounted" });
        }
        Command::DdiMount { ddi } => ensure_ddi(provider, ddi.as_deref()).await?,
        Command::Launch {
            bundle_id,
            ddi,
            detach,
            no_ddi_check,
            args,
        } => {
            if !no_ddi_check {
                ensure_ddi(provider, ddi.as_deref()).await?;
            }
            launch(provider, &bundle_id, &args, detach).await?;
        }
        Command::Crashes { process } => {
            let reports = list_crashes(provider, process.as_deref()).await?;
            println!("{}", serde_json::to_string(&reports)?);
        }
        Command::Watches => {
            let list = read_watches!(CompanionProxy::connect(provider));
            print_watches(&list)?;
        }
        Command::MirrorStream {
            watch,
            ddi,
            keyboard_layout,
            allow_keyboard,
        } => {
            refuse_watch(watch.as_deref())?;
            let proxy = CoreDeviceProxy::connect(provider)
                .await
                .context("can't open a CoreDevice tunnel (needs iOS 17.4 or later)")?;
            let rsd_port = proxy.tunnel_info().server_rsd_port;
            let mut handle = proxy.create_software_tunnel()?.to_async_handle();
            let rsd = handle.connect_to_service_port(rsd_port).await?;
            let mut handshake = RsdHandshake::new(rsd).await?;
            ensure_ddi_rsd(&mut handle, &mut handshake, ddi.as_deref()).await?;
            let options = mirror::session::Options {
                layout: keyboard_layout,
                allow_keyboard,
            };
            mirror::session::run(&mut handle, &mut handshake, options).await?;
        }
        Command::PullCrash { names, out } => {
            let mut client = CrashReportCopyMobileClient::connect(provider).await?;
            pull_reports(&mut client, &names, &out).await?;
        }
    }
    Ok(())
}

const WIFI_DOMAIN: &str = "com.apple.mobile.wireless_lockdown";
const WIFI_KEY: &str = "EnableWifiConnections";

/// Runs `command` through the CoreDevice tunnel opened over Wi-Fi.
async fn run_wifi(
    command: Command,
    mut handle: AdapterHandle,
    mut handshake: RsdHandshake,
) -> Result<()> {
    match command {
        Command::RsdServices => {
            let mut names: Vec<_> = handshake.services.keys().cloned().collect();
            names.sort();
            println!("{}", names.join("\n"));
        }
        Command::Info => {
            let mut lockdown = LockdownClient::connect_rsd(&mut handle, &mut handshake).await?;
            for key in ["DeviceName", "ProductVersion", "WiFiAddress"] {
                let value = lockdown.get_value(Some(key), None).await?;
                println!("{key}: {}", value.as_string().unwrap_or("?"));
            }
        }
        Command::Name => {
            let mut lockdown = LockdownClient::connect_rsd(&mut handle, &mut handshake).await?;
            println!("{}", device_name(&mut lockdown).await?);
        }
        Command::Install { path } => {
            event(serde_json::json!({ "event": "uploading" }));
            install_package_with_callback_rsd(
                &mut handle,
                &mut handshake,
                &path,
                None,
                report_install,
                (),
            )
            .await
            .context("installing the app")?;
            event(serde_json::json!({ "event": "installed" }));
        }
        Command::Apps => {
            let mut proxy =
                InstallationProxyClient::connect_rsd(&mut handle, &mut handshake).await?;
            print_apps(&mut proxy).await?;
        }
        Command::Syslog => {
            let mut relay = SyslogRelayClient::connect_rsd(&mut handle, &mut handshake).await?;
            stream_syslog(&mut relay).await?;
        }
        Command::DdiStatus => {
            let mounted = ddi_mounted_rsd(&mut handle, &mut handshake).await?;
            println!("{}", if mounted { "mounted" } else { "not mounted" });
        }
        Command::DdiMount { ddi } => {
            ensure_ddi_rsd(&mut handle, &mut handshake, ddi.as_deref()).await?
        }
        Command::Launch {
            bundle_id,
            ddi,
            detach,
            no_ddi_check,
            args,
        } => {
            if !no_ddi_check {
                ensure_ddi_rsd(&mut handle, &mut handshake, ddi.as_deref()).await?;
            }
            launch_through(handle, handshake, &bundle_id, &args, detach).await?;
        }
        Command::Crashes { process } => {
            flush_reports_rsd(&mut handle, &handshake).await?;
            let mut client =
                CrashReportCopyMobileClient::connect_rsd(&mut handle, &mut handshake).await?;
            let names = client.ls(None).await?;
            println!(
                "{}",
                serde_json::to_string(&select_reports(names, process.as_deref()))?
            );
        }
        Command::PullCrash { names, out } => {
            let mut client =
                CrashReportCopyMobileClient::connect_rsd(&mut handle, &mut handshake).await?;
            pull_reports(&mut client, &names, &out).await?;
        }
        Command::Watches => {
            let list = read_watches!(CompanionProxy::connect_rsd(&mut handle, &mut handshake));
            print_watches(&list)?;
        }
        Command::MirrorStream {
            watch,
            ddi,
            keyboard_layout,
            allow_keyboard,
        } => {
            refuse_watch(watch.as_deref())?;
            ensure_ddi_rsd(&mut handle, &mut handshake, ddi.as_deref()).await?;
            let options = mirror::session::Options {
                layout: keyboard_layout,
                allow_keyboard,
            };
            mirror::session::run(&mut handle, &mut handshake, options).await?;
        }
        Command::WifiEnable => bail!("wifi-enable pairs over USB; run it without --wifi"),
        Command::WifiStatus | Command::WifiDevices { .. } | Command::Devices { .. } => {
            unreachable!()
        }
    }
    Ok(())
}

// MARK: - Mirror

fn parse_layout(value: &str) -> Result<mirror::keyboard::Layout, String> {
    mirror::keyboard::Layout::from_name(value)
        .ok_or_else(|| format!("unknown keyboard layout {value:?} (us, fr)"))
}

/// Watch mirroring goes through the iPhone and isn't written yet (TASK-25ae).
fn refuse_watch(watch: Option<&str>) -> Result<()> {
    if let Some(watch) = watch {
        bail!("mirroring an Apple Watch ({watch}) is not supported yet");
    }
    Ok(())
}

// MARK: - Paired watches

/// How long one registry read may take: some keys never get an answer.
const WATCH_VALUE_TIMEOUT: Duration = Duration::from_secs(10);

/// The watches paired with the iPhone. `$connect` opens a companion proxy connection; it
/// is evaluated once per request, since the service drops the connection after each value.
/// A macro rather than a function: the connection borrows the tunnel mutably.
macro_rules! read_watches {
    ($connect:expr) => {{
        let udids = $connect
            .await
            .context("connecting to the companion proxy")?
            .get_device_registry()
            .await
            .context("reading the paired watches")?;
        let mut list = Vec::new();
        for udid in udids {
            let mut values = std::collections::HashMap::new();
            for key in watches::KEYS {
                let mut proxy = $connect
                    .await
                    .context("connecting to the companion proxy")?;
                match tokio::time::timeout(WATCH_VALUE_TIMEOUT, proxy.get_value(udid.clone(), key))
                    .await
                {
                    Ok(Ok(value)) => {
                        values.insert(key.to_string(), value);
                    }
                    Ok(Err(error)) => eprintln!("warning: {udid}: can't read {key}: {error}"),
                    Err(_) => eprintln!("warning: {udid}: no answer for {key}"),
                }
            }
            list.push(watches::from_values(&udid, &values));
        }
        list
    }};
}
use read_watches;

fn print_watches(list: &[watches::Watch]) -> Result<()> {
    if list.is_empty() {
        eprintln!("No Apple Watch is paired with this iPhone.");
    }
    for watch in list {
        println!("{}", watches::line(watch));
    }
    event(serde_json::json!({ "event": "watches", "watches": list }));
    Ok(())
}

async fn lockdown_session(provider: &dyn IdeviceProvider) -> Result<LockdownClient> {
    let mut lockdown = LockdownClient::connect(provider).await?;
    lockdown
        .start_session(&provider.get_pairing_file().await?)
        .await?;
    Ok(lockdown)
}

async fn usbmuxd_provider(udid: Option<&str>) -> Result<impl IdeviceProvider> {
    let mut usbmuxd = UsbmuxdConnection::default()
        .await
        .context("can't connect to usbmuxd; is it running?")?;
    let devices = usbmuxd.get_devices().await?;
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
    Ok(device.to_provider(UsbmuxdAddr::default(), "compote-device"))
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

async fn print_apps(proxy: &mut InstallationProxyClient) -> Result<()> {
    let lookup = proxy
        .get_apps(Some("User"), None)
        .await
        .context("listing installed apps")?;
    println!("{}", serde_json::to_string(&apps::from_lookup(&lookup))?);
    Ok(())
}

/// Copies log records to stdout as they arrive, until Ctrl-C or the device goes away.
async fn stream_syslog(relay: &mut SyslogRelayClient) -> Result<()> {
    let mut stdout = tokio::io::stdout();
    loop {
        tokio::select! {
            record = relay.next() => {
                let record = record.context("the device stopped sending logs")?;
                stdout.write_all(record.as_bytes()).await?;
                stdout.write_all(b"\n").await?;
                stdout.flush().await?;
            }
            _ = tokio::signal::ctrl_c() => return Ok(()),
        }
    }
}

async fn device_name(lockdown: &mut LockdownClient) -> Result<String> {
    let value = lockdown.get_value(Some("DeviceName"), None).await?;
    Ok(value
        .as_string()
        .context("the device didn't give its name")?
        .to_string())
}

/// installation_proxy's progress, as events.
async fn report_install((percent, _): (u64, ())) {
    event(serde_json::json!({ "event": "install-progress", "percent": percent }));
}

fn event(json: serde_json::Value) {
    eprintln!("@compote {json}");
}

// MARK: - Developer disk image

/// Image type of the personalized developer disk image used since iOS 17.
const PERSONALIZED: &str = "Personalized";

async fn ddi_mounted(provider: &dyn IdeviceProvider) -> Result<bool> {
    let mut mounter = ImageMounter::connect(provider).await?;
    Ok(mounter.lookup_image(PERSONALIZED).await.is_ok())
}

async fn ensure_ddi(provider: &dyn IdeviceProvider, ddi: Option<&Path>) -> Result<()> {
    if ddi_mounted(provider).await? {
        return Ok(());
    }
    let (manifest, image, trust_cache) = read_ddi(ddi).await?;
    let chip_id = unique_chip_id(provider).await?;

    eprintln!("Mounting the developer disk image (Apple personalizes it for this device)...");
    let mut mounter = ImageMounter::connect(provider).await?;
    mounter
        .mount_personalized(provider, image, trust_cache, &manifest, None, chip_id)
        .await
        .context("mounting the developer disk image")?;
    event(serde_json::json!({ "event": "ddi-mounted" }));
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

async fn ddi_mounted_rsd(handle: &mut AdapterHandle, handshake: &mut RsdHandshake) -> Result<bool> {
    let mut mounter = ImageMounter::connect_rsd(handle, handshake).await?;
    Ok(mounter.lookup_image(PERSONALIZED).await.is_ok())
}

async fn ensure_ddi_rsd(
    handle: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
    ddi: Option<&Path>,
) -> Result<()> {
    if ddi_mounted_rsd(handle, handshake).await? {
        return Ok(());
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
    event(serde_json::json!({ "event": "ddi-mounted" }));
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

async fn launch(
    provider: &dyn IdeviceProvider,
    bundle_id: &str,
    args: &[String],
    detach: bool,
) -> Result<()> {
    let proxy = CoreDeviceProxy::connect(provider)
        .await
        .context("can't open a CoreDevice tunnel (needs iOS 17.4 or later)")?;
    let rsd_port = proxy.tunnel_info().server_rsd_port;
    let adapter = proxy.create_software_tunnel()?;
    let mut handle = adapter.to_async_handle();
    let rsd = handle.connect_to_service_port(rsd_port).await?;
    let handshake = RsdHandshake::new(rsd).await?;
    launch_through(handle, handshake, bundle_id, args, detach).await
}

async fn launch_through(
    mut handle: AdapterHandle,
    mut handshake: RsdHandshake,
    bundle_id: &str,
    args: &[String],
    detach: bool,
) -> Result<()> {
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
    event(serde_json::json!({ "event": "launched", "pid": response.pid }));

    let Some(mut stdio) = stdio else {
        return Ok(());
    };
    let mut stdout = tokio::io::stdout();
    tokio::select! {
        result = forward(&mut stdio.inner, &mut stdout) => {
            // The stream closes when the app exits.
            let _ = result;
            event(serde_json::json!({ "event": "exited", "pid": response.pid }));
        }
        _ = tokio::signal::ctrl_c() => {
            stdout.flush().await?;
            event(serde_json::json!({ "event": "detached", "pid": response.pid }));
        }
    }
    Ok(())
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
const HOST_NAME: &str = "compote";

struct RemoteTarget {
    addr: SocketAddr,
    pairing: RpPairingFile,
    /// Config directory and UDID under which to remember `addr` once the device answers.
    remember: Option<(PathBuf, String)>,
}

/// The port iOS's Remote Pairing service has listened on in every test so far.
const REMOTE_PAIRING_PORT: u16 = 49152;

/// `ADDRESS:PORT`, `[IPv6]:PORT`, or an address alone on REMOTE_PAIRING_PORT.
fn parse_host(value: &str) -> Result<SocketAddr, String> {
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
async fn wifi_target(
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
        addr,
        pairing,
        remember: Some((config.to_path_buf(), udid)),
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
async fn list_devices(
    config: &Path,
    transport: devices::Transport,
    timeout: Duration,
    udid: Option<&str>,
    host: Option<SocketAddr>,
) -> Vec<devices::Device> {
    let mut usb: Vec<(String, String)> = Vec::new();
    if transport.usb()
        && let Ok(mut usbmuxd) = UsbmuxdConnection::default().await
        && let Ok(attached) = usbmuxd.get_devices().await
    {
        for device in attached {
            if !matches!(device.connection_type, Connection::Usb)
                || usb.iter().any(|(u, _)| *u == device.udid)
            {
                continue;
            }
            let provider = device.to_provider(UsbmuxdAddr::default(), "compote-device");
            let name = async {
                let mut lockdown = lockdown_session(&provider).await?;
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
                addr,
                pairing,
                remember: Some((config.to_path_buf(), udid.clone())),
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

fn default_config_dir() -> Result<PathBuf> {
    let env: std::collections::HashMap<String, String> = std::env::vars().collect();
    let home = std::env::home_dir().context("can't find the home directory")?;
    Ok(store::config_dir(&env, &home))
}

async fn wifi_enable(udid: Option<&str>, config: &Path) -> Result<()> {
    let provider = usbmuxd_provider(udid)
        .await
        .context("plug the device in with a USB cable to pair it for Wi-Fi")?;
    let mut lockdown = lockdown_session(&provider).await?;
    let udid = lockdown
        .get_value(Some("UniqueDeviceID"), None)
        .await?
        .as_string()
        .context("the device didn't give its UDID")?
        .to_string();
    lockdown
        .set_value(WIFI_KEY, plist::Value::Boolean(true), Some(WIFI_DOMAIN))
        .await
        .context("enabling network connections")?;
    drop(lockdown);

    // Reuse the saved record: the device then only verifies it instead of pairing anew.
    let existing = match store::remote_pairing_path(config, &udid) {
        Some(path) => RpPairingFile::read_from_file(&path).await.ok(),
        None => None,
    };
    let mut record = existing.unwrap_or_else(|| RpPairingFile::generate(HOST_NAME));
    let service = RemotePairingLockdownService::connect(&provider)
        .await
        .context("can't reach the device's pairing service (needs iOS 17 or later)")?;
    let mut client = service.into_client(HOST_NAME)?;
    // Over USB the device trusts the cable: the code is fixed (as in idevice's tools).
    client
        .connect(&mut record, async || "000000".to_string())
        .await
        .context("pairing for Wi-Fi")?;
    let path = store::save_remote_pairing(config, &udid, &record.to_bytes())?;
    event(serde_json::json!({ "event": "wifi-enabled", "udid": udid, "record": path }));
    Ok(())
}

async fn wifi_status(config: &Path) -> Result<()> {
    let paired = store::paired_devices(config);
    let mut attached: Vec<(String, Option<bool>)> = Vec::new();
    // No usbmuxd (or no device) just means nothing is on USB.
    if let Ok(mut usbmuxd) = UsbmuxdConnection::default().await
        && let Ok(devices) = usbmuxd.get_devices().await
    {
        for device in devices {
            if attached.iter().any(|(udid, _)| *udid == device.udid) {
                continue;
            }
            let provider = device.to_provider(UsbmuxdAddr::default(), "compote-device");
            let setting = async {
                let mut lockdown = lockdown_session(&provider).await?;
                anyhow::Ok(
                    lockdown
                        .get_value(Some(WIFI_KEY), Some(WIFI_DOMAIN))
                        .await?
                        .as_boolean(),
                )
            };
            attached.push((device.udid.clone(), setting.await.ok().flatten()));
        }
    }
    println!(
        "{}",
        serde_json::to_string(&store::wifi_statuses(&paired, &attached))?
    );
    Ok(())
}

/// Opens the CoreDevice tunnel over the network: verify the Remote Pairing record,
/// ask the device for a tunnel listener, then TLS-PSK and a userspace TCP stack.
async fn remote_tunnel(mut remote: RemoteTarget) -> Result<(AdapterHandle, RsdHandshake)> {
    let stream = tokio::net::TcpStream::connect(remote.addr)
        .await
        .with_context(|| format!("connecting to {}", remote.addr))?;
    let mut client = RemotePairingClient::new(RpPairingSocket::new(stream), HOST_NAME);
    client
        .connect(&mut remote.pairing, async || String::new())
        .await
        .context(
            "verifying the Remote Pairing record (pair again over USB with compote wifi enable)",
        )?;
    if let Some((config, udid)) = &remote.remember
        && let Err(error) = store::save_last_address(config, udid, remote.addr)
    {
        eprintln!("warning: can't remember the device's address: {error:#}");
    }
    let port = client
        .create_tcp_listener()
        .await
        .context("asking the device for a tunnel")?;
    let tunnel_stream =
        tokio::net::TcpStream::connect(SocketAddr::new(remote.addr.ip(), port)).await?;
    let tunnel = connect_tls_psk_tunnel_native(tunnel_stream, client.encryption_key())
        .await
        .context("opening the encrypted tunnel")?;
    let client_ip: std::net::IpAddr = tunnel.info.client_address.parse()?;
    let server_ip: std::net::IpAddr = tunnel.info.server_address.parse()?;
    let rsd_port = tunnel.info.server_rsd_port;
    let adapter = Adapter::new(Box::new(tunnel.into_inner()), client_ip, server_ip);
    let mut handle = adapter.to_async_handle();
    let rsd = handle.connect_to_service_port(rsd_port).await?;
    let handshake = RsdHandshake::new(rsd).await?;
    Ok((handle, handshake))
}

// MARK: - Crash reports

async fn list_crashes(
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
fn select_reports(names: Vec<String>, process: Option<&str>) -> Vec<String> {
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
async fn flush_reports_rsd(handle: &mut AdapterHandle, handshake: &RsdHandshake) -> Result<()> {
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

/// Copies the reports `names` into `out` and prints their paths.
async fn pull_reports(
    client: &mut CrashReportCopyMobileClient,
    names: &[String],
    out: &Path,
) -> Result<()> {
    std::fs::create_dir_all(out)?;
    for name in names {
        let data = client
            .pull(name.clone())
            .await
            .with_context(|| format!("pulling {name}"))?;
        let file = out.join(Path::new(name).file_name().context("invalid report name")?);
        std::fs::write(&file, data)?;
        println!("{}", file.display());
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
    use super::{report_date, select_reports};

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
        fs::write(device.join("serial"), "000081300010393A366A001C\n").unwrap();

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
mod cli_tests {
    use super::*;

    #[test]
    fn host_requires_wifi() {
        assert!(
            Cli::try_parse_from([
                "compote-device",
                "--host",
                "192.168.1.18:49152",
                "rsd-services"
            ])
            .is_err()
        );
        let cli = Cli::try_parse_from([
            "compote-device",
            "--wifi",
            "--host",
            "192.168.1.18:49152",
            "rsd-services",
        ])
        .unwrap();
        assert_eq!(cli.host, Some("192.168.1.18:49152".parse().unwrap()));
    }

    #[test]
    fn host_port_defaults_to_remote_pairing() {
        let cli = Cli::try_parse_from([
            "compote-device",
            "--wifi",
            "--host",
            "192.168.1.18",
            "devices",
        ])
        .unwrap();
        assert_eq!(cli.host, Some("192.168.1.18:49152".parse().unwrap()));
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
}
