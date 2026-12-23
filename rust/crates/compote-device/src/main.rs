//! `compote-device`: device services that need iOS 17+ CoreDevice, for compote.
//!
//! The Swift implementation of compote calls this helper. Human-readable messages go to
//! stderr; lines starting with `@compote ` on stderr are JSON events for the caller.
//! The device code itself is the `compote_device` library, which the Rust compote uses too.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use compote_device::{
    apps, ask, ask_rsd, block_on,
    consent::{Act, Consent},
    ddi_mounted, ddi_mounted_rsd, default_config_dir, describe_error, device_name, devices,
    discovery, ensure_ddi, ensure_ddi_rsd, flush_reports_rsd, launch, launch_through, list_crashes,
    list_devices, lockdown_session, mirror, parse_host, pull_reports, remote_tunnel,
    select_reports,
    text::printable,
    usb_device, usb_tunnel, watches, wifi,
    wifi::{WIFI_DOMAIN, WIFI_KEY},
    wifi_target,
};
use idevice::{
    IdeviceService, RsdService,
    companion_proxy::CompanionProxy,
    core_device_proxy::CoreDeviceProxy,
    crashreportcopymobile::CrashReportCopyMobileClient,
    installation_proxy::InstallationProxyClient,
    lockdown::LockdownClient,
    provider::{IdeviceProvider, RsdProvider},
    rsd::RsdHandshake,
    syslog_relay::SyslogRelayClient,
    tcp::handle::AdapterHandle,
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
    /// Print the device `mirror-stream` would show, as JSON: its UDID, and its name made fit
    /// for a title. Asks first, on the terminal, about a device compote has never worked with:
    /// `mirror-stream` can't when a program holds its stdin and stderr.
    MirrorDevice,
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
        /// Print where the time goes, as `mirror-timing` events: for the latency probe.
        #[arg(long, hide = true)]
        timing: bool,
        /// Ask the device's encoder for something else, NAME=VALUE: bitrate, features,
        /// network, client, ack (on or off), control (ms, 0 for never), timeout and
        /// audio-timeout (seconds without a word from us before the device ends the stream).
        #[arg(long = "try", hide = true, value_name = "NAME=VALUE")]
        tries: Vec<mirror::tuning::Try>,
    },
    /// Say each second whether the device has a mirror under way, when that changes: to time
    /// how long one outlives its viewer. Start it before the viewer goes.
    #[command(hide = true)]
    MirrorStatus {
        #[arg(long, default_value_t = 90)]
        secs: u64,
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

fn main() {
    unblock_signals();
    // Spawned after unblock_signals, so it inherits the unblocked mask.
    block_on(async_main);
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
        // CoreDevice errors print a whole NSError dictionary: keep the outermost context and iOS's reason.
        eprintln!("error: {}", describe_error(&error));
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
        let udid = target.udid.clone();
        let consent = Consent::new(&config, &udid, cli.udid.is_some());
        let (handle, handshake) = remote_tunnel(target).await?;
        return run_wifi(cli.command, &config, &udid, consent, handle, handshake).await;
    }
    if let Command::RsdServices = &cli.command {
        bail!("rsd-services needs --wifi");
    }
    let device = usb_device(&config, cli.udid.as_deref()).await?;
    let consent = Consent::new(&config, &device.udid, cli.udid.is_some());
    let provider = &device.provider as &dyn IdeviceProvider;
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
            compote_device::install::install(provider, &path, report_install).await?;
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
        Command::DdiMount { ddi } => ensure_ddi(provider, ddi.as_deref(), &consent, event).await?,
        Command::Launch {
            bundle_id,
            ddi,
            detach,
            no_ddi_check,
            args,
        } => {
            if !no_ddi_check {
                ensure_ddi(provider, ddi.as_deref(), &consent, event).await?;
            }
            launch(provider, &bundle_id, &args, detach, event).await?;
        }
        Command::Crashes { process } => {
            let reports = list_crashes(provider, process.as_deref()).await?;
            println!("{}", serde_json::to_string(&reports)?);
        }
        Command::Watches => {
            let list = read_watches!(CompanionProxy::connect(provider));
            print_watches(&list)?;
        }
        Command::MirrorDevice => {
            ask(provider, &consent, Act::Mirror).await?;
            let mut lockdown = lockdown_session(provider).await?;
            print_mirror_device(&device.udid, &device_name(&mut lockdown).await?);
        }
        Command::MirrorStream {
            watch,
            ddi,
            keyboard_layout,
            allow_keyboard,
            timing,
            tries,
        } => {
            refuse_watch(watch.as_deref())?;
            if timing {
                compote_device::timing::start();
            }
            ask(provider, &consent, Act::Mirror).await?;
            let proxy = CoreDeviceProxy::connect(provider)
                .await
                .context("can't open a CoreDevice tunnel (needs iOS 17.4 or later)")?;
            let rsd_port = proxy.tunnel_info().server_rsd_port;
            let mut handle = proxy.create_software_tunnel()?.to_async_handle();
            let rsd = handle.connect_to_service_port(rsd_port).await?;
            let mut handshake = RsdHandshake::new(rsd).await?;
            ensure_ddi_rsd(&mut handle, &mut handshake, ddi.as_deref(), &consent, event).await?;
            let options = mirror::session::Options {
                layout: keyboard_layout,
                allow_keyboard,
                tuning: tries.into_iter().collect(),
                config: config.clone(),
                udid: device.udid.clone(),
            };
            mirror::session::run(&mut handle, &mut handshake, options).await?;
        }
        Command::MirrorStatus { secs } => {
            let (mut handle, mut handshake) = usb_tunnel(provider).await?;
            mirror::status::watch(&mut handle, &mut handshake, Duration::from_secs(secs)).await?;
        }
        Command::PullCrash { names, out } => {
            let mut client = CrashReportCopyMobileClient::connect(provider).await?;
            pull_reports(&mut client, &names, &out, |file| {
                println!("{}", file.display())
            })
            .await?;
        }
    }
    Ok(())
}

/// Runs `command` through the CoreDevice tunnel opened over Wi-Fi.
async fn run_wifi(
    command: Command,
    config: &Path,
    udid: &str,
    consent: Consent,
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
            compote_device::install::install_rsd(
                &mut handle,
                &mut handshake,
                &path,
                report_install,
            )
            .await?;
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
            ensure_ddi_rsd(&mut handle, &mut handshake, ddi.as_deref(), &consent, event).await?
        }
        Command::Launch {
            bundle_id,
            ddi,
            detach,
            no_ddi_check,
            args,
        } => {
            if !no_ddi_check {
                ensure_ddi_rsd(&mut handle, &mut handshake, ddi.as_deref(), &consent, event)
                    .await?;
            }
            launch_through(handle, handshake, &bundle_id, &args, detach, event).await?;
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
            pull_reports(&mut client, &names, &out, |file| {
                println!("{}", file.display())
            })
            .await?;
        }
        Command::Watches => {
            let list = read_watches!(CompanionProxy::connect_rsd(&mut handle, &mut handshake));
            print_watches(&list)?;
        }
        Command::MirrorDevice => {
            ask_rsd(&mut handle, &mut handshake, &consent, Act::Mirror).await?;
            let mut lockdown = LockdownClient::connect_rsd(&mut handle, &mut handshake).await?;
            print_mirror_device(udid, &device_name(&mut lockdown).await?);
        }
        Command::MirrorStream {
            watch,
            ddi,
            keyboard_layout,
            allow_keyboard,
            timing,
            tries,
        } => {
            refuse_watch(watch.as_deref())?;
            if timing {
                compote_device::timing::start();
            }
            ask_rsd(&mut handle, &mut handshake, &consent, Act::Mirror).await?;
            ensure_ddi_rsd(&mut handle, &mut handshake, ddi.as_deref(), &consent, event).await?;
            let options = mirror::session::Options {
                layout: keyboard_layout,
                allow_keyboard,
                tuning: tries.into_iter().collect(),
                config: config.to_owned(),
                udid: udid.to_owned(),
            };
            mirror::session::run(&mut handle, &mut handshake, options).await?;
        }
        Command::MirrorStatus { secs } => {
            mirror::status::watch(&mut handle, &mut handshake, Duration::from_secs(secs)).await?;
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

fn print_mirror_device(udid: &str, name: &str) {
    let name = printable(name);
    println!("{}", serde_json::json!({ "udid": udid, "name": name }));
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

async fn print_apps(proxy: &mut InstallationProxyClient) -> Result<()> {
    let apps: Vec<apps::App> = compote_device::installed_apps(proxy).await?;
    println!("{}", serde_json::to_string(&apps)?);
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

/// installation_proxy's progress, as events.
async fn report_install((percent, _): (u64, ())) {
    event(serde_json::json!({ "event": "install-progress", "percent": percent }));
}

fn event(json: serde_json::Value) {
    eprintln!("@compote {json}");
}

async fn wifi_enable(udid: Option<&str>, config: &Path) -> Result<()> {
    let (udid, path) = wifi::enable(udid, config).await?;
    event(serde_json::json!({ "event": "wifi-enabled", "udid": udid, "record": path }));
    Ok(())
}

async fn wifi_status(config: &Path) -> Result<()> {
    println!("{}", serde_json::to_string(&wifi::statuses(config).await)?);
    Ok(())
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
