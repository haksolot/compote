//! `devices`, `launch`, `logs` and `crashes`: the device commands, through the
//! compote_device library (ADR-b2de), with the options and output of the Swift ones
//! (DevicesCommand, LaunchCommand, AppRunner, LogsCommand, CrashesCommand,
//! ConnectionOptions in swift/Sources/XToolSupport).

pub mod capture;
pub mod crash;
pub mod debug;
pub mod fetch;
pub mod info;
pub mod manage;
pub mod photos;
pub mod power;
pub mod syslog;
pub mod watch;

use std::io::{BufRead, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use clap::Args;
use compote_device::{
    LaunchEnd, Link, consent::Consent, devices::Device, no_events, text::printable,
};

use compote_device::watches::Watch;

use crate::doctor::Style;

// MARK: - Options

/// Which connections to look for a device on (`--usb`, `--network`, `--all`).
#[derive(Args, Clone, Copy, Debug, Default)]
#[group(multiple = false)]
pub struct TransportArgs {
    /// Only use a device plugged in with a cable.
    #[arg(long)]
    usb: bool,
    /// Only use a device over Wi-Fi (paired with compote wifi enable).
    #[arg(long)]
    network: bool,
    /// Use a device on USB, else a device paired for Wi-Fi on the same network.
    #[arg(long)]
    all: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Usb,
    Network,
    All,
}

impl TransportArgs {
    pub fn transport(self) -> Transport {
        if self.usb {
            Transport::Usb
        } else if self.network {
            Transport::Network
        } else {
            Transport::All
        }
    }
}

impl Transport {
    fn library(self) -> compote_device::devices::Transport {
        match self {
            Transport::Usb => compote_device::devices::Transport::Usb,
            Transport::Network => compote_device::devices::Transport::Wifi,
            Transport::All => compote_device::devices::Transport::Any,
        }
    }

    /// What to tell the user while no device is found.
    pub fn waiting_message(self) -> &'static str {
        match self {
            Transport::Usb => "Waiting for a device to be plugged in...",
            Transport::Network => {
                "Waiting for a device paired for Wi-Fi to appear on the network (unlock it, and check it is on the same Wi-Fi)..."
            }
            Transport::All => {
                "Waiting for a device: plug one in, or unlock one paired for Wi-Fi on the same network..."
            }
        }
    }
}

/// The device a command runs on: `-u/--udid`, the transport, and `--host`.
#[derive(Args, Clone, Debug)]
pub struct ConnectionArgs {
    #[arg(short, long)]
    udid: Option<String>,
    #[command(flatten)]
    transport: TransportArgs,
    /// Reach the device over Wi-Fi at this address, e.g. 192.168.1.18 or 192.168.1.18:49152, instead of looking for it with mDNS. It is remembered for the next commands.
    #[arg(long, value_name = "address", value_parser = compote_device::parse_host)]
    host: Option<SocketAddr>,
}

impl ConnectionArgs {
    fn validate(&self) -> Result<()> {
        if self.host.is_some() && self.transport.usb {
            bail!("--host is for Wi-Fi; it can't be used with --usb");
        }
        Ok(())
    }

    /// Where to look for the device: an address given means Wi-Fi.
    fn transport(&self) -> Transport {
        match self.host {
            Some(_) => Transport::Network,
            None => self.transport.transport(),
        }
    }
}

/// The device a command runs on, and how compote reaches it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub udid: String,
    pub name: String,
    /// Through the Remote Pairing tunnel over the network, rather than USB.
    pub wifi: bool,
    /// The user gave its UDID.
    pub named: bool,
}

impl Target {
    fn from(device: &Device, named: bool) -> Self {
        Self {
            udid: device.udid.clone(),
            name: device.name.clone(),
            wifi: device.connection == "wifi",
            named,
        }
    }

    /// The user's agreement to work with this device, asked for before it is changed.
    pub fn consent(&self, config: &Path) -> Consent {
        Consent::new(config, &self.udid, self.named)
    }

    pub fn describe(&self) -> String {
        format!(
            "{} ({}, udid: {})",
            printable(&self.name),
            if self.wifi { "Wi-Fi" } else { "USB" },
            self.udid
        )
    }
}

/// The Apple Watches paired with the device, for an app with a watch app only.
pub async fn watches(link: &mut Link, watch_app: bool) -> Result<Option<Vec<Watch>>> {
    if !watch_app {
        return Ok(None);
    }
    let watches = link.watches().await;
    let watches =
        watches.context("Could not tell which Apple Watches are paired with the device")?;
    Ok(Some(watches))
}

/// How long `devices` looks for Wi-Fi devices over mDNS, as compote-device's default.
const MDNS_TIMEOUT: Duration = Duration::from_millis(3000);
const RETRY_DELAY: Duration = Duration::from_secs(1);

/// The devices `udid` designates: all of them without one.
pub fn matching(devices: Vec<Device>, udid: Option<&str>) -> Vec<Device> {
    match udid {
        Some(udid) => devices.into_iter().filter(|d| d.udid == udid).collect(),
        None => devices,
    }
}

/// The devices `connection` designates that answer now.
async fn reachable(connection: &ConnectionArgs, config: &Path) -> Vec<Target> {
    let listed = compote_device::list_devices(
        config,
        connection.transport().library(),
        MDNS_TIMEOUT,
        None,
        connection.host,
    )
    .await;
    matching(listed, connection.udid.as_deref())
        .iter()
        .map(|device| Target::from(device, connection.udid.is_some()))
        .collect()
}

/// The device to use, over USB or Wi-Fi. Waits until one is reachable, and asks which one
/// when several are.
pub async fn target(connection: &ConnectionArgs, config: &Path) -> Result<Target> {
    connection.validate()?;
    let mut waiting = false;
    loop {
        let devices = reachable(connection, config).await;
        if !devices.is_empty() {
            return choose(devices);
        }
        if !waiting {
            println!("{}", connection.transport().waiting_message());
            waiting = true;
        }
        tokio::time::sleep(RETRY_DELAY).await;
    }
}

/// How long to look for the device. An address that drops packets would otherwise hold the
/// command for as long as the system retries the connection.
const LOOK_TIMEOUT: Duration = Duration::from_secs(20);

/// The devices `connection` designates that answer now, at least one. Unlike `target`, doesn't
/// wait: a device plugged in an hour later should not go down, and a script should not hang.
async fn present(connection: &ConnectionArgs, config: &Path) -> Result<Vec<Target>> {
    connection.validate()?;
    let devices = tokio::time::timeout(LOOK_TIMEOUT, reachable(connection, config))
        .await
        .unwrap_or_default();
    if devices.is_empty() {
        bail!("{}", unreachable(connection));
    }
    Ok(devices)
}

fn unreachable(connection: &ConnectionArgs) -> String {
    let device = match &connection.udid {
        Some(udid) => format!("Device {udid}"),
        None => "No device".to_owned(),
    };
    let not = if connection.udid.is_some() {
        " not"
    } else {
        ""
    };
    if let Some(host) = connection.host {
        return format!(
            "{device} was{not} reached at {host}. Check the address, that the device is on and unlocked, and that it is paired (compote wifi status)."
        );
    }
    match connection.transport() {
        Transport::Usb => {
            format!("{device} was{not} found on USB. Plug it in, and check that it is on.")
        }
        Transport::Network => format!(
            "{device} was{not} found over Wi-Fi. Check that it is on, unlocked, on the same network, and paired (compote wifi status)."
        ),
        Transport::All => format!(
            "{device} was{not} found on USB or over Wi-Fi. Plug it in, or unlock it on the same network if it is paired for Wi-Fi (compote wifi status)."
        ),
    }
}

fn choose(mut devices: Vec<Target>) -> Result<Target> {
    if devices.len() == 1 {
        return Ok(devices.remove(0));
    }
    println!("Choose device");
    for (index, device) in devices.iter().enumerate() {
        println!("{index}: {}", device.describe());
    }
    let stdin = std::io::stdin();
    loop {
        print!("Choice (0-{}): ", devices.len() - 1);
        std::io::stdout().flush()?;
        let mut line = String::new();
        if stdin.lock().read_line(&mut line)? == 0 {
            bail!("Input ended before a response was received.");
        }
        if let Ok(choice) = line.trim().parse::<usize>()
            && choice < devices.len()
        {
            return Ok(devices.swap_remove(choice));
        }
    }
}

pub async fn connect(target: &Target, config: &Path) -> Result<Link> {
    if target.wifi {
        Link::wifi(config, Some(&target.udid), None).await
    } else {
        Link::usb(config, Some(&target.udid)).await
    }
}

/// Runs the device command `command` makes on its own runtime, with the device library's
/// errors on one line.
pub fn run<T, F>(command: impl FnOnce() -> F + Send + 'static) -> Result<T>
where
    T: Send + 'static,
    F: std::future::Future<Output = Result<T>>,
{
    compote_device::block_on(command)
        .map_err(|error| anyhow!(compote_device::describe_error(&error)))
}

// MARK: - Installed apps

/// Prefix compote adds to bundle IDs when registering them (`ProvisioningIdentifiers.idPrefix` in XKit).
const SIGNING_PREFIX: &str = "XTL-";

/// Matches a bundle ID exactly, a bundle ID with compote's `XTL-<team>.` prefix, or an executable name.
pub fn find<'a>(
    query: &str,
    apps: &'a [compote_device::apps::App],
) -> Option<&'a compote_device::apps::App> {
    let suffix = format!(".{query}");
    apps.iter()
        .find(|a| a.bundle_id == query)
        .or_else(|| {
            apps.iter()
                .find(|a| a.bundle_id.starts_with(SIGNING_PREFIX) && a.bundle_id.ends_with(&suffix))
        })
        .or_else(|| apps.iter().find(|a| a.executable.as_deref() == Some(query)))
}

/// The app matching `query`, or an error listing the installed apps.
pub fn select<'a>(
    query: &str,
    apps: &'a [compote_device::apps::App],
) -> Result<&'a compote_device::apps::App> {
    if let Some(app) = find(query, apps) {
        return Ok(app);
    }
    let mut installed: Vec<&str> = apps.iter().map(|a| a.bundle_id.as_str()).collect();
    installed.sort();
    let installed = if installed.is_empty() {
        "  (none)".to_owned()
    } else {
        installed
            .iter()
            .map(|id| format!("  {id}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    bail!("No installed app matches '{query}'. Installed apps:\n{installed}")
}

fn executable(app: &compote_device::apps::App) -> Result<String> {
    app.executable
        .clone()
        .with_context(|| format!("{} has no executable.", app.bundle_id))
}

/// The app a command acts on: the one given, or the one in compote.yml in `directory`.
pub fn project_app(
    app: Option<String>,
    environment: Option<&str>,
    command: &str,
    directory: &Path,
) -> Result<String> {
    if let Some(app) = app {
        return Ok(app);
    }
    let Some(path) = ["compote.yml", "xtool.yml"]
        .iter()
        .map(|name| directory.join(name))
        .find(|path| path.is_file())
    else {
        bail!(
            "No app given and no compote.yml here. Pass a bundle ID: `compote {command} com.you.App`."
        );
    };
    let yaml = std::fs::read_to_string(&path)
        .with_context(|| format!("Could not read {}", path.display()))?;
    let (config, _) =
        crate::build::config::Config::parse(&yaml)?.resolving_environment(environment)?;
    match config.id_specifier() {
        Some(crate::build::config::IdSpecifier::BundleId(id)) => Ok(id),
        _ => bail!(
            "compote.yml has no bundleID. Pass the app's bundle ID: `compote {command} com.you.App`."
        ),
    }
}

// MARK: - devices

#[derive(Args)]
pub struct DevicesArgs {
    #[command(flatten)]
    transport: TransportArgs,
    /// If no devices are found at first, wait until at least one is connected.
    #[arg(long, overrides_with = "no_wait")]
    wait: bool,
    #[arg(long = "no-wait", overrides_with = "wait", hide_short_help = true)]
    no_wait: bool,
}

pub fn describe(devices: &[Device]) -> String {
    devices
        .iter()
        .map(|device| {
            let connection = match (device.connection, device.host) {
                ("wifi", Some(host)) => format!("Wi-Fi {host}"),
                ("wifi", None) => "Wi-Fi".to_owned(),
                _ => "USB".to_owned(),
            };
            format!("{} [{connection}]: {}", device.name, device.udid)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn devices(args: DevicesArgs) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    let transport = args.transport.transport();
    let wait = args.wait || !args.no_wait;
    run(move || async move {
        let mut waiting = false;
        loop {
            let devices = compote_device::list_devices(
                &config,
                transport.library(),
                MDNS_TIMEOUT,
                None,
                None,
            )
            .await;
            if !devices.is_empty() || !wait {
                println!("{}", describe(&devices));
                return Ok(());
            }
            if !waiting {
                waiting = true;
                println!("{}", transport.waiting_message());
            }
            tokio::time::sleep(RETRY_DELAY).await;
        }
    })
}

// MARK: - launch

#[derive(Args)]
pub struct LaunchArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    /// Bundle ID or executable name of the app
    app: String,
    /// Follow the app's output, logs and crash report until it exits
    #[arg(long)]
    console: bool,
    /// Arguments to pass to the app, after --
    #[arg(last = true, value_name = "arg")]
    args: Vec<String>,
}

/// Returns false when the app crashed under `--console`.
pub fn launch(args: LaunchArgs) -> Result<bool> {
    let config = compote_device::default_config_dir()?;
    run(move || async move {
        let device = target(&args.connection, &config).await?;
        let mut link = connect(&device, &config).await?;
        let apps = link.apps().await?;
        let app = select(&args.app, &apps)?;

        if args.console {
            let runner = AppRunner {
                bundle_id: app.bundle_id.clone(),
                crash_directory: PathBuf::from("."),
                arguments: args.args,
                show_framework_logs: false,
                watching: false,
                consent: device.consent(&config),
            };
            return runner.run(&mut link, &apps).await;
        }

        link.ensure_ddi(None, &device.consent(&config), no_events)
            .await?;
        let launched = link
            .launch(&app.bundle_id, &args.args, true, no_events)
            .await?;
        println!(
            "Launched {} (pid {}).",
            app.executable.as_deref().unwrap_or(&app.bundle_id),
            launched.pid
        );
        Ok(true)
    })
}

/// Launches an installed app with its console attached, like Xcode's Run: the app's
/// standard output and error, its log messages, and its crash report if it crashes.
pub struct AppRunner {
    pub bundle_id: String,
    /// Where to save crash reports.
    pub crash_directory: PathBuf,
    pub arguments: Vec<String>,
    pub show_framework_logs: bool,
    /// Under `compote dev --watch`, where Ctrl-C stops watching rather than following.
    pub watching: bool,
    pub consent: Consent,
}

/// How following an app stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    /// Ctrl-C: the app keeps running.
    Detached,
    /// The app exited by itself.
    Exited,
    /// The app crashed; its report was shown.
    Crashed,
}

impl AppRunner {
    /// Returns false when the app crashed.
    pub async fn run(&self, link: &mut Link, apps: &[compote_device::apps::App]) -> Result<bool> {
        Ok(self.follow(link, apps).await? != RunEnd::Crashed)
    }

    /// Launches the app and follows it until it exits or Ctrl-C is pressed.
    pub async fn follow(
        &self,
        link: &mut Link,
        apps: &[compote_device::apps::App],
    ) -> Result<RunEnd> {
        let process = executable(select(&self.bundle_id, apps)?)?;
        // Reports already on the device, so that only a new one is shown afterwards.
        let previous = link.crashes(Some(&process)).await.unwrap_or_default();
        link.ensure_ddi(None, &self.consent, no_events).await?;

        if self.watching {
            eprintln!(
                "Launching {process}. Watching for changes; press Ctrl-C to stop (the app keeps running)."
            );
        } else {
            eprintln!(
                "Launching {process}. Press Ctrl-C to stop following it; the app keeps running."
            );
        }
        let logs = follow_logs(link.clone(), process.clone(), self.show_framework_logs);
        let launch = link.launch(&self.bundle_id, &self.arguments, false, no_events);
        // The logs run until the launch ends; they stop with it, even after an error.
        let launched = tokio::select! {
            launched = launch => launched?,
            _ = async { let _ = logs.await; std::future::pending::<()>().await } => unreachable!(),
        };
        if launched.end != LaunchEnd::Exited {
            return Ok(RunEnd::Detached);
        }

        eprintln!("{process} exited.");
        let Some((summary, path)) = self.new_crash_report(link, &process, &previous).await? else {
            return Ok(RunEnd::Exited);
        };
        println!();
        println!("{summary}");
        println!();
        eprintln!("Full report: {}", path.display());
        Ok(RunEnd::Crashed)
    }

    /// iOS writes the report a moment after the process dies: wait a few seconds for it.
    async fn new_crash_report(
        &self,
        link: &mut Link,
        process: &str,
        previous: &[String],
    ) -> Result<Option<(String, PathBuf)>> {
        for attempt in 0..6 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            let reports = link.crashes(Some(process)).await?;
            let Some(name) = reports.into_iter().find(|r| !previous.contains(r)) else {
                continue;
            };
            let directory = std::path::absolute(&self.crash_directory)?;
            let paths = link.pull_crashes(&[name], &directory).await?;
            let Some(path) = paths.into_iter().next() else {
                return Ok(None);
            };
            let contents = std::fs::read_to_string(&path)?;
            let summary = crash::CrashReport::parse(&contents)
                .map(|r| r.summary(Some(process)))
                .unwrap_or_else(|_| format!("{process} crashed."));
            return Ok(Some((summary, path)));
        }
        Ok(None)
    }
}

/// Prints the log lines of `process` until the relay stops.
async fn follow_logs(mut link: Link, process: String, include_frameworks: bool) -> Result<()> {
    let mut relay = link.syslog().await?;
    let mut filter = syslog::Filter::new(Some(process), None, include_frameworks);
    let mut splitter = syslog::LineSplitter::default();
    let style = Style::current();
    loop {
        let record = relay.next().await?;
        print_records(&mut splitter, &mut filter, style, &record);
    }
}

/// Splits one relay record into lines and prints those the filter keeps.
fn print_records(
    splitter: &mut syslog::LineSplitter,
    filter: &mut syslog::Filter,
    style: Style,
    record: &str,
) {
    let mut bytes = record.as_bytes().to_vec();
    bytes.push(b'\n');
    for line in splitter.feed(&bytes) {
        if let Some(entry) = filter.accept(&line) {
            println!("{}", syslog::format(&entry, style));
        }
    }
}

// MARK: - logs

#[derive(Args)]
pub struct LogsArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    /// Bundle ID or executable name of the app. Defaults to the app in compote.yml.
    app: Option<String>,
    /// Show the logs of every process instead of a single app.
    #[arg(long)]
    all_processes: bool,
    /// Only show lines containing this text (case-insensitive).
    #[arg(long = "match", value_name = "match")]
    matching: Option<String>,
    /// Environment from compote.yml whose app to follow.
    #[arg(long = "env")]
    environment: Option<String>,
    /// Also show messages logged by system frameworks inside the app, such as UIKit.
    #[arg(long)]
    frameworks: bool,
}

pub fn logs(args: LogsArgs) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    let query = if args.all_processes {
        None
    } else {
        Some(project_app(
            args.app.clone(),
            args.environment.as_deref(),
            "logs",
            Path::new("."),
        )?)
    };
    run(move || async move {
        let device = target(&args.connection, &config).await?;
        let mut link = connect(&device, &config).await?;
        let process = match &query {
            Some(query) => {
                let apps = link.apps().await?;
                let process = executable(select(query, &apps)?)?;
                eprintln!(
                    "Streaming logs of {process} on {}. Press Ctrl-C to stop.",
                    device.name
                );
                Some(process)
            }
            None => {
                eprintln!(
                    "Streaming all logs of {}. Press Ctrl-C to stop.",
                    device.name
                );
                None
            }
        };
        let include_frameworks = args.frameworks || process.is_none();
        let mut filter = syslog::Filter::new(process, args.matching, include_frameworks);
        let mut splitter = syslog::LineSplitter::default();
        let style = Style::current();
        let mut relay = link.syslog().await?;
        loop {
            tokio::select! {
                record = relay.next() => {
                    let record = record.context("the device stopped sending logs")?;
                    print_records(&mut splitter, &mut filter, style, &record);
                }
                _ = tokio::signal::ctrl_c() => return Ok(()),
            }
        }
    })
}

// MARK: - crashes

#[derive(Args)]
pub struct CrashesArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    /// Bundle ID or executable name of the app. Defaults to the app in compote.yml.
    app: Option<String>,
    /// Environment from compote.yml whose app to use.
    #[arg(long = "env")]
    environment: Option<String>,
    /// Number of reports to list.
    #[arg(long, default_value_t = 10)]
    limit: usize,
    /// Folder to copy the latest report to.
    #[arg(long, default_value = ".")]
    out: PathBuf,
}

pub fn crashes(args: CrashesArgs) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    let query = project_app(
        args.app.clone(),
        args.environment.as_deref(),
        "crashes",
        Path::new("."),
    )?;
    run(move || async move {
        let device = target(&args.connection, &config).await?;
        let mut link = connect(&device, &config).await?;
        let apps = link.apps().await?;
        let process = executable(select(&query, &apps)?)?;

        let reports = link.crashes(Some(&process)).await?;
        let Some(latest) = reports.first() else {
            println!("No crash reports for {process} on {}.", device.name);
            return Ok(());
        };
        println!("Crash reports for {process}, newest first:");
        for name in reports.iter().take(args.limit) {
            println!("  {name}");
        }
        if reports.len() > args.limit {
            println!("  … {} more", reports.len() - args.limit);
        }

        let out = std::path::absolute(&args.out)?;
        let paths = link
            .pull_crashes(std::slice::from_ref(latest), &out)
            .await?;
        let Some(path) = paths.first() else {
            return Ok(());
        };
        let contents = std::fs::read_to_string(path)?;
        println!();
        if let Ok(report) = crash::CrashReport::parse(&contents) {
            println!("{}", report.summary(Some(&process)));
            println!();
        }
        println!("Full report: {}", path.display());
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use compote_device::apps::App;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        connection: ConnectionArgs,
    }

    #[derive(Parser)]
    struct DevicesCli {
        #[command(flatten)]
        args: DevicesArgs,
    }

    fn device(udid: &str, name: &str, host: Option<&str>) -> Device {
        Device {
            udid: udid.into(),
            name: name.into(),
            connection: if host.is_some() { "wifi" } else { "usb" },
            host: host.map(|h| h.parse().unwrap()),
        }
    }

    #[test]
    fn devices_lists_the_transport() {
        let devices = vec![
            device("A", "iPhone", None),
            device("B", "iPad", Some("192.168.1.18:49152")),
        ];
        assert_eq!(
            describe(&devices),
            "iPhone [USB]: A\niPad [Wi-Fi 192.168.1.18:49152]: B"
        );
        let names: Vec<_> = matching(devices, Some("B"))
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(names, ["iPad"]);
    }

    #[test]
    fn target_describes_its_transport() {
        let target = Target::from(&device("AAAA", "iPhone", Some("192.168.1.18:49152")), false);
        assert_eq!(
            target,
            Target {
                udid: "AAAA".into(),
                name: "iPhone".into(),
                wifi: true,
                named: false
            }
        );
        assert_eq!(target.describe(), "iPhone (Wi-Fi, udid: AAAA)");
    }

    #[test]
    fn host_cant_be_used_with_usb() {
        let cli = Cli::try_parse_from(["t", "--usb", "--host", "192.168.1.18"]).unwrap();
        assert_eq!(
            cli.connection.validate().unwrap_err().to_string(),
            "--host is for Wi-Fi; it can't be used with --usb"
        );
        let cli = Cli::try_parse_from(["t", "--host", "192.168.1.18"]).unwrap();
        assert!(cli.connection.validate().is_ok());
        assert_eq!(
            cli.connection.host,
            Some("192.168.1.18:49152".parse().unwrap())
        );
    }

    #[test]
    fn transports_are_exclusive_and_default_to_all() {
        assert!(Cli::try_parse_from(["t", "--usb", "--network"]).is_err());
        let parse = |args: &[&str]| {
            Cli::try_parse_from(args)
                .unwrap()
                .connection
                .transport
                .transport()
        };
        assert_eq!(parse(&["t"]), Transport::All);
        assert_eq!(parse(&["t", "--usb"]), Transport::Usb);
        assert_eq!(parse(&["t", "--network"]), Transport::Network);
        assert_eq!(parse(&["t", "-u", "X", "--all"]), Transport::All);
    }

    #[test]
    fn devices_waits_unless_told_not_to() {
        let wait = |args: &[&str]| !DevicesCli::try_parse_from(args).unwrap().args.no_wait;
        assert!(wait(&["t"]));
        assert!(!wait(&["t", "--no-wait"]));
        assert!(wait(&["t", "--no-wait", "--wait"]));
        assert!(!wait(&["t", "--wait", "--no-wait"]));
    }

    fn app(bundle_id: &str, executable: &str) -> App {
        App {
            bundle_id: bundle_id.into(),
            executable: Some(executable.into()),
        }
    }

    #[test]
    fn finds_apps_by_bundle_id_prefixed_id_or_executable() {
        let apps = [
            app("com.apple.Maps", "Maps"),
            app("XTL-3F3S2CJA.dev.you.Hello", "Hello"),
        ];
        let executable = |q: &str| find(q, &apps).and_then(|a| a.executable.clone());
        assert_eq!(executable("com.apple.Maps").as_deref(), Some("Maps"));
        assert_eq!(executable("dev.you.Hello").as_deref(), Some("Hello"));
        assert_eq!(
            find("Hello", &apps).unwrap().bundle_id,
            "XTL-3F3S2CJA.dev.you.Hello"
        );
        assert_eq!(find("Maps", &apps).unwrap().bundle_id, "com.apple.Maps");
        assert!(find("you.Hello.Other", &apps).is_none());
    }

    #[test]
    fn select_lists_installed_apps_when_nothing_matches() {
        let apps = [app("b.two", "Two"), app("a.one", "One")];
        assert_eq!(select("Two", &apps).unwrap().bundle_id, "b.two");
        assert_eq!(
            select("Missing", &apps).unwrap_err().to_string(),
            "No installed app matches 'Missing'. Installed apps:\n  a.one\n  b.two"
        );
        assert_eq!(
            select("Missing", &[]).unwrap_err().to_string(),
            "No installed app matches 'Missing'. Installed apps:\n  (none)"
        );
    }

    #[test]
    fn project_app_comes_from_the_argument_or_compote_yml() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            project_app(Some("a.b".into()), None, "logs", dir.path()).unwrap(),
            "a.b"
        );
        assert_eq!(
            project_app(None, None, "logs", dir.path())
                .unwrap_err()
                .to_string(),
            "No app given and no compote.yml here. Pass a bundle ID: `compote logs com.you.App`."
        );
        std::fs::write(
            dir.path().join("compote.yml"),
            "version: 1\nbundleID: dev.you.Hello\nenvironments:\n  dev:\n    bundleIDSuffix: .dev\n",
        )
        .unwrap();
        assert_eq!(
            project_app(None, None, "logs", dir.path()).unwrap(),
            "dev.you.Hello"
        );
        assert_eq!(
            project_app(None, Some("dev"), "crashes", dir.path()).unwrap(),
            "dev.you.Hello.dev"
        );
        std::fs::write(
            dir.path().join("compote.yml"),
            "version: 1\norgID: dev.you\n",
        )
        .unwrap();
        assert_eq!(
            project_app(None, None, "crashes", dir.path())
                .unwrap_err()
                .to_string(),
            "compote.yml has no bundleID. Pass the app's bundle ID: `compote crashes com.you.App`."
        );
    }

    #[test]
    fn records_split_into_lines_keep_continuations() {
        let mut splitter = syslog::LineSplitter::default();
        let mut filter = syslog::Filter::new(Some("Hello".into()), None, true);
        let style = Style { enabled: false };
        // Smoke test: a multi-line record is split, and its lines filtered in order.
        let mut kept = Vec::new();
        let mut bytes = b"Dec 18 20:25:06 iPhone Hello[1] <Notice>: one\ntwo".to_vec();
        bytes.push(b'\n');
        for line in splitter.feed(&bytes) {
            if let Some(entry) = filter.accept(&line) {
                kept.push(syslog::format(&entry, style));
            }
        }
        assert_eq!(kept, ["20:25:06 Hello[1] notice one", "    two"]);
    }

    #[test]
    fn an_unreachable_device_is_named_with_where_it_was_looked_for() {
        for (args, start) in [
            (&["--usb"][..], "No device was found on USB."),
            (&["-u", "A", "--usb"], "Device A was not found on USB."),
            (&["--network"], "No device was found over Wi-Fi."),
            (&["-u", "A"], "Device A was not found on USB or over Wi-Fi."),
            (
                &["--host", "192.168.1.18"],
                "No device was reached at 192.168.1.18:49152.",
            ),
        ] {
            let message = unreachable(
                &Cli::try_parse_from([&["t"], args].concat())
                    .unwrap()
                    .connection,
            );
            assert!(message.starts_with(start), "{message}");
        }
    }
}
