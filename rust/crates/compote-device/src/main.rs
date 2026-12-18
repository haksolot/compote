//! `compote-device`: device services that need iOS 17+ CoreDevice, for compote.
//!
//! The Swift implementation of compote calls this helper. Human-readable messages go to
//! stderr; lines starting with `@compote ` on stderr are JSON events for the caller.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use idevice::{
    IdeviceService, RsdService,
    core_device::{AppServiceClient, OpenStdioSocketClient},
    core_device_proxy::CoreDeviceProxy,
    crashreportcopymobile::{CrashReportCopyMobileClient, flush_reports},
    lockdown::LockdownClient,
    mobile_image_mounter::ImageMounter,
    provider::{IdeviceProvider, RsdProvider},
    rsd::RsdHandshake,
    usbmuxd::{UsbmuxdAddr, UsbmuxdConnection},
};
use tokio::io::AsyncWriteExt;

#[derive(Parser)]
#[command(name = "compote-device", version, about = "Device services for compote")]
struct Cli {
    /// UDID of the device. Defaults to the only connected device.
    #[arg(long, global = true)]
    udid: Option<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show whether the developer disk image is mounted.
    DdiStatus,
    /// Mount the personalized developer disk image if it isn't mounted.
    DdiMount {
        /// Folder with BuildManifest.plist, Image.dmg and Image.dmg.trustcache.
        #[arg(long)]
        ddi: PathBuf,
    },
    /// Launch an installed app and stream its standard output and error.
    Launch {
        bundle_id: String,
        /// Mount the developer disk image from this folder if needed.
        #[arg(long)]
        ddi: Option<PathBuf>,
        /// Return once the app has started instead of streaming its output.
        #[arg(long)]
        detach: bool,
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
    /// Copy crash reports from the device.
    PullCrash {
        /// Report names, as listed by `crashes`.
        #[arg(required = true)]
        names: Vec<String>,
        #[arg(long, default_value = ".")]
        out: PathBuf,
    },
}

#[tokio::main]
async fn main() {
    // RUST_LOG=debug shows what idevice does, to diagnose a device that doesn't answer.
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    if let Err(error) = run(cli).await {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let provider = provider(cli.udid.as_deref()).await?;
    match cli.command {
        Command::DdiStatus => {
            let mounted = ddi_mounted(&provider).await?;
            println!("{}", if mounted { "mounted" } else { "not mounted" });
        }
        Command::DdiMount { ddi } => ensure_ddi(&provider, Some(&ddi)).await?,
        Command::Launch { bundle_id, ddi, detach, args } => {
            ensure_ddi(&provider, ddi.as_deref()).await?;
            launch(&provider, &bundle_id, &args, detach).await?;
        }
        Command::Crashes { process } => {
            let reports = list_crashes(&provider, process.as_deref()).await?;
            println!("{}", serde_json::to_string(&reports)?);
        }
        Command::PullCrash { names, out } => {
            let mut client = CrashReportCopyMobileClient::connect(&provider).await?;
            std::fs::create_dir_all(&out)?;
            for name in names {
                let data = client.pull(name.clone()).await.with_context(|| format!("pulling {name}"))?;
                let file = out.join(Path::new(&name).file_name().context("invalid report name")?);
                std::fs::write(&file, data)?;
                println!("{}", file.display());
            }
        }
    }
    Ok(())
}

async fn provider(udid: Option<&str>) -> Result<impl IdeviceProvider> {
    let mut usbmuxd = UsbmuxdConnection::default()
        .await
        .context("can't connect to usbmuxd; is it running?")?;
    let devices = usbmuxd.get_devices().await?;
    let device = match udid {
        Some(udid) => devices
            .into_iter()
            .find(|d| d.udid == udid)
            .ok_or_else(|| anyhow!("device {udid} is not connected"))?,
        None => {
            let mut devices = devices.into_iter();
            let first = devices.next().ok_or_else(|| anyhow!("no device connected"))?;
            if devices.any(|d| d.udid != first.udid) {
                bail!("several devices are connected; pass --udid");
            }
            first
        }
    };
    Ok(device.to_provider(UsbmuxdAddr::default(), "compote-device"))
}

fn event(json: serde_json::Value) {
    eprintln!("@compote {json}");
}

// MARK: - Developer disk image

/// Image type of the personalized developer disk image used since iOS 17.
const PERSONALIZED: &str = "Personalized";

async fn ddi_mounted(provider: &impl IdeviceProvider) -> Result<bool> {
    let mut mounter = ImageMounter::connect(provider).await?;
    Ok(mounter.lookup_image(PERSONALIZED).await.is_ok())
}

async fn ensure_ddi(provider: &impl IdeviceProvider, ddi: Option<&Path>) -> Result<()> {
    if ddi_mounted(provider).await? {
        return Ok(());
    }
    let Some(ddi) = ddi else {
        bail!("the developer disk image is not mounted on the device");
    };
    let read = |name: &str| {
        let path = ddi.join(name);
        std::fs::read(&path).with_context(|| format!("reading {}", path.display()))
    };
    let manifest = read("BuildManifest.plist")?;
    let image = read("Image.dmg")?;
    let trust_cache = read("Image.dmg.trustcache")?;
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

async fn unique_chip_id(provider: &impl IdeviceProvider) -> Result<u64> {
    let mut lockdown = LockdownClient::connect(provider).await?;
    lockdown.start_session(&provider.get_pairing_file().await?).await?;
    let value = lockdown.get_value(Some("UniqueChipID"), None).await?;
    value
        .as_unsigned_integer()
        .ok_or_else(|| anyhow!("unexpected UniqueChipID: {value:?}"))
}

// MARK: - Launch

async fn launch(provider: &impl IdeviceProvider, bundle_id: &str, args: &[String], detach: bool) -> Result<()> {
    let proxy = CoreDeviceProxy::connect(provider)
        .await
        .context("can't open a CoreDevice tunnel (needs iOS 17.4 or later)")?;
    let rsd_port = proxy.tunnel_info().server_rsd_port;
    let adapter = proxy.create_software_tunnel()?;
    let mut handle = adapter.to_async_handle();
    let rsd = handle.connect_to_service_port(rsd_port).await?;
    let mut handshake = RsdHandshake::new(rsd).await?;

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
        Some(stdio) => Some(stdio.read_uuid().await.context("opening the app's console")?),
        None => None,
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let response = apps
        .launch_application(bundle_id, &args, true, false, None, None, stdio_uuid)
        .await
        .with_context(|| format!("launching {bundle_id}"))?;
    event(serde_json::json!({ "event": "launched", "pid": response.pid }));

    let Some(mut stdio) = stdio else { return Ok(()) };
    let mut stdout = tokio::io::stdout();
    tokio::select! {
        result = tokio::io::copy(&mut stdio.inner, &mut stdout) => {
            // The stream closes when the app exits.
            let _ = result;
            stdout.flush().await?;
            event(serde_json::json!({ "event": "exited", "pid": response.pid }));
        }
        _ = tokio::signal::ctrl_c() => {
            stdout.flush().await?;
            event(serde_json::json!({ "event": "detached", "pid": response.pid }));
        }
    }
    Ok(())
}

// MARK: - Crash reports

async fn list_crashes(provider: &impl IdeviceProvider, process: Option<&str>) -> Result<Vec<String>> {
    // Moves new reports to the folder the copy service can read.
    flush_reports(provider).await.context("flushing crash reports")?;
    let mut client = CrashReportCopyMobileClient::connect(provider).await?;
    let mut reports: Vec<String> = client
        .ls(None)
        .await?
        .into_iter()
        .filter(|name| name.ends_with(".ips"))
        .filter(|name| process.is_none_or(|p| name.starts_with(&format!("{p}-"))))
        .collect();
    // Names end with the date, e.g. Hello-2026-12-18-204306.ips: sort newest first.
    reports.sort_by(|a, b| report_date(b).cmp(report_date(a)));
    Ok(reports)
}

fn report_date(name: &str) -> &str {
    let stem = name.trim_end_matches(".ips");
    stem.len().checked_sub(17).map_or(stem, |start| &stem[start..])
}

#[cfg(test)]
mod tests {
    use super::report_date;

    #[test]
    fn extracts_report_date() {
        assert_eq!(report_date("Hello-2026-12-18-204306.ips"), "2026-12-18-204306");
        assert_eq!(report_date("my-app-2026-01-02-030405.ips"), "2026-01-02-030405");
        assert!(report_date("Hello-2026-12-18-204306.ips") > report_date("Hello-2026-12-17-235959.ips"));
    }
}
