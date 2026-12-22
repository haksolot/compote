//! `capture network` and `capture bluetooth`. The Swift compote doesn't have it.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use compote_device::apps::App;
use compote_device::capture::{Counts, End, Limits, Source, Watched, create_file, record};

use super::{
    ConnectionArgs, Target, choose, connect, executable, find, info::only, photos::size, present,
    run,
};

#[derive(Subcommand)]
pub enum CaptureCommand {
    /// Record the packets of a device's network interfaces
    ///
    /// Records what goes through Wi-Fi, cellular and VPNs until Ctrl-C, --duration or --count,
    /// in a pcapng file that Wireshark opens. The comment of each packet names its process.
    ///
    /// What apps encrypt, such as HTTPS, stays encrypted. The device has to be plugged in: iOS
    /// 27 refuses a capture over Wi-Fi.
    ///
    /// To watch live: compote capture network - | wireshark -k -i -
    Network(NetworkArgs),
    /// Record a device's Bluetooth packets
    ///
    /// Records what iOS and the Bluetooth controller say to each other (HCI) until Ctrl-C,
    /// --duration or --count, in a pcapng file that Wireshark opens.
    ///
    /// iOS gives nothing until Apple's Bluetooth logging profile is installed on the device:
    /// https://developer.apple.com/feedback-assistant/profiles-and-logs/?name=bluetooth
    ///
    /// The file can hold the keys of paired devices, the names and addresses of those nearby,
    /// contacts, and what is typed on a Bluetooth keyboard. Don't give it to anyone you
    /// wouldn't give these to. Remove the profile when you are done.
    ///
    /// To watch live: compote capture bluetooth - | wireshark -k -i -
    Bluetooth(BluetoothArgs),
}

/// How long the device may give no Bluetooth packet before compote says what it may lack.
const SILENCE: Duration = Duration::from_secs(5);

/// A quiet device gives nothing either, so this is no certainty.
const NO_BLUETOOTH: &str = "\
No Bluetooth packet so far. iOS gives them only with Apple's Bluetooth logging profile installed:
  1. On the device, open https://developer.apple.com/feedback-assistant/profiles-and-logs/?name=bluetooth
     in Safari, and download the profile \"Bluetooth for iOS/iPadOS\". Apple asks you to sign in.
  2. Install it in Settings > General > VPN & Device Management. If still nothing comes, restart the device.
If it was installed before, check that it is still there. Remove it from the same place when you are done.
If it is installed, use Bluetooth on the device: a quiet one gives nothing either.";

/// Where a capture goes and when it stops, whatever it records.
#[derive(Args)]
struct OutputArgs {
    /// File to create, such as capture.pcapng, or - for the standard output.
    file: PathBuf,
    /// Stop after this long: 30s, 5m or 1h.
    #[arg(long, value_name = "time", value_parser = duration)]
    duration: Option<Duration>,
    /// Stop after this many packets.
    #[arg(long, value_name = "packets", value_parser = clap::value_parser!(u64).range(1..))]
    count: Option<u64>,
}

#[derive(Args)]
pub struct NetworkArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    #[command(flatten)]
    output: OutputArgs,
    /// Only the packets of this app (its bundle ID or executable name), or of the process with
    /// this name.
    #[arg(long)]
    app: Option<String>,
}

#[derive(Args)]
pub struct BluetoothArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    #[command(flatten)]
    output: OutputArgs,
}

pub fn capture(command: CaptureCommand) -> Result<()> {
    match command {
        CaptureCommand::Network(args) => network(args),
        CaptureCommand::Bluetooth(args) => bluetooth(args),
    }
}

fn network(args: NetworkArgs) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    args.output.validate()?;
    run(move || async move {
        let device = args.output.device(&args.connection, &config).await?;
        let mut link = connect(&device, &config).await?;
        let process = match &args.app {
            Some(app) => Some(process(app, &link.apps().await?)?),
            None => None,
        };
        let what = match &process {
            Some(process) => format!("the packets of {process}"),
            None => "the packets".to_owned(),
        };
        let mut packets = link.network_packets(process).await?;
        if device.wifi {
            eprintln!(
                "Over Wi-Fi, the capture includes compote's own connection to the device. Use the cable to leave it out."
            );
        }
        args.output.record(&mut packets, &what, &device).await
    })
}

fn bluetooth(args: BluetoothArgs) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    args.output.validate()?;
    run(move || async move {
        let device = args.output.device(&args.connection, &config).await?;
        let mut link = connect(&device, &config).await?;
        let packets = link.bluetooth_packets().await.inspect_err(|_| {
            // Over Wi-Fi, the error says to use the cable first.
            if !device.wifi {
                eprintln!("{NO_BLUETOOTH}");
            }
        })?;
        let mut packets = Watched::new(packets, SILENCE, || eprintln!("{NO_BLUETOOTH}"));
        let what = "the Bluetooth packets";
        let recorded = args.output.record(&mut packets, what, &device).await;
        packets.finish();
        recorded
    })
}

/// The name of the process `app` designates: an installed app's executable, else itself.
/// Apple's apps are not in the list of installed apps.
fn process(app: &str, installed: &[App]) -> Result<String> {
    match find(app, installed) {
        Some(app) => executable(app),
        None => {
            eprintln!("No installed app matches '{app}': looking for a process of that name.");
            Ok(app.to_owned())
        }
    }
}

impl OutputArgs {
    fn is_stdout(&self) -> bool {
        self.file == Path::new("-")
    }

    /// Refuses what can't work before a device is looked for.
    fn validate(&self) -> Result<()> {
        if self.is_stdout() && std::io::stdout().is_terminal() {
            bail!(
                "A capture can't be shown in a terminal. Give a file, or send it to Wireshark: | wireshark -k -i -"
            );
        }
        Ok(())
    }

    /// The device to capture. Nothing but the capture goes to the standard output when it is
    /// sent there, a question included.
    async fn device(&self, connection: &ConnectionArgs, config: &Path) -> Result<Target> {
        let devices = present(connection, config).await?;
        if self.is_stdout() {
            only(devices)
        } else {
            choose(devices)
        }
    }

    /// Records `source`, `what` of `device`, to the file or the standard output.
    async fn record(&self, source: &mut impl Source, what: &str, device: &Target) -> Result<()> {
        let (out, name): (Box<dyn Write>, _) = if self.is_stdout() {
            (Box::new(std::io::stdout()), "the standard output".into())
        } else {
            (
                Box::new(create_file(&self.file)?),
                self.file.display().to_string(),
            )
        };
        eprintln!(
            "Capturing {what} of {} to {name}. Press Ctrl-C to stop.",
            device.name
        );
        let limits = Limits {
            duration: self.duration,
            count: self.count,
        };
        let stop = async {
            // Without a handler, Ctrl-C ends compote: the file is valid all the same.
            if tokio::signal::ctrl_c().await.is_err() {
                std::future::pending().await
            }
        };
        let mut progress = Progress::new();
        let recorded = record(source, out, limits, stop, |counts| progress.show(counts)).await;
        progress.clear();
        let (counts, end) = recorded?;
        eprintln!("{}", summary(&counts, &name));
        match end {
            End::Stopped | End::ReaderGone => Ok(()),
            End::Lost(error) => Err(error.context(
                "The device stopped sending packets. What was captured before is complete",
            )),
        }
    }
}

/// The number of packets so far, on a terminal.
struct Progress {
    shown: Option<Instant>,
    terminal: bool,
}

impl Progress {
    const EVERY: Duration = Duration::from_millis(250);

    fn new() -> Self {
        Self {
            shown: None,
            terminal: std::io::stderr().is_terminal(),
        }
    }

    fn show(&mut self, counts: &Counts) {
        if self.terminal && self.shown.is_none_or(|at| at.elapsed() >= Self::EVERY) {
            eprint!("\r{} ", packets(counts.written));
            self.shown = Some(Instant::now());
        }
    }

    fn clear(&self) {
        if self.shown.is_some() {
            eprint!("\r\x1b[K");
        }
    }
}

fn packets(count: u64) -> String {
    match count {
        1 => "1 packet".to_owned(),
        count => format!("{count} packets"),
    }
}

fn summary(counts: &Counts, name: &str) -> String {
    let mut summary = format!(
        "Captured {} ({}) to {name}.",
        packets(counts.written),
        size(counts.bytes)
    );
    if counts.filtered > 0 {
        summary += &format!(" Left out, from other processes: {}.", counts.filtered);
    }
    if counts.unreadable > 0 {
        summary += &format!(" Not understood, left out: {}.", counts.unreadable);
    }
    summary
}

/// `30s`, `5m`, `1h`, or a number of seconds.
fn duration(text: &str) -> Result<Duration, String> {
    let (number, unit) = match text.char_indices().last() {
        Some((at, 's')) => (&text[..at], 1),
        Some((at, 'm')) => (&text[..at], 60),
        Some((at, 'h')) => (&text[..at], 3600),
        _ => (text, 1),
    };
    number
        .parse::<u32>()
        .ok()
        .filter(|number| *number > 0)
        .map(|number| Duration::from_secs(u64::from(number) * unit))
        .ok_or_else(|| "expected a time such as 30s, 5m or 1h".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        command: CaptureCommand,
    }

    fn parse(args: &[&str]) -> Result<NetworkArgs, clap::Error> {
        let cli = Cli::try_parse_from([&["t", "network"], args].concat())?;
        match cli.command {
            CaptureCommand::Network(args) => Ok(args),
            CaptureCommand::Bluetooth(_) => unreachable!(),
        }
    }

    #[test]
    fn bluetooth_takes_the_same_options_but_app() {
        let parse = |args: &[&str]| Cli::try_parse_from([&["t", "bluetooth"], args].concat());
        let cli = parse(&["a.pcapng", "--duration", "30s", "--count", "10", "--usb"]).unwrap();
        let CaptureCommand::Bluetooth(args) = cli.command else {
            panic!("another command");
        };
        assert_eq!(args.output.file, PathBuf::from("a.pcapng"));
        assert_eq!(args.output.duration, Some(Duration::from_secs(30)));
        assert_eq!(args.output.count, Some(10));
        assert!(parse(&["a.pcapng", "--app", "Hello"]).is_err());
    }

    #[test]
    fn a_silent_device_is_told_about_the_profile() {
        for part in [
            "Bluetooth logging profile",
            "https://developer.apple.com/feedback-assistant/profiles-and-logs/?name=bluetooth",
            "VPN & Device Management",
            "check that it is still there",
            "Remove it",
            "a quiet one gives nothing either",
        ] {
            assert!(NO_BLUETOOTH.contains(part), "{part}");
        }
    }

    #[test]
    fn takes_a_file_the_limits_and_the_device_options() {
        let args = parse(&[
            "a.pcapng",
            "--duration",
            "5m",
            "--count",
            "10",
            "--app",
            "com.example.Hello",
            "-u",
            "A",
            "--usb",
        ])
        .unwrap();
        assert_eq!(args.output.file, PathBuf::from("a.pcapng"));
        assert!(!args.output.is_stdout());
        assert_eq!(args.output.duration, Some(Duration::from_secs(300)));
        assert_eq!(args.output.count, Some(10));
        assert_eq!(args.app.as_deref(), Some("com.example.Hello"));
        assert!(parse(&["-"]).unwrap().output.is_stdout());
        assert!(parse(&[]).is_err());
        assert!(parse(&["a", "--count", "0"]).is_err());
    }

    #[test]
    fn durations_have_a_unit_or_are_seconds() {
        for (text, seconds) in [("30", 30), ("30s", 30), ("5m", 300), ("2h", 7200)] {
            assert_eq!(duration(text), Ok(Duration::from_secs(seconds)));
        }
        for text in ["", "s", "0", "-1", "1.5m", "5 m", "5min", "é"] {
            assert!(duration(text).is_err(), "{text}");
        }
    }

    #[test]
    fn an_app_is_its_executable_and_anything_else_a_process() {
        let installed = [App {
            bundle_id: "XTL-ABCDE12345.com.example.Hello".into(),
            executable: Some("Hello".into()),
        }];
        assert_eq!(process("com.example.Hello", &installed).unwrap(), "Hello");
        assert_eq!(process("MobileSafari", &installed).unwrap(), "MobileSafari");
    }

    #[test]
    fn the_end_gives_counts() {
        let mut counts = Counts {
            written: 1,
            bytes: 1500,
            ..Counts::default()
        };
        assert_eq!(
            summary(&counts, "a.pcapng"),
            "Captured 1 packet (1.5 kB) to a.pcapng."
        );
        counts.written = 2;
        counts.filtered = 7;
        counts.unreadable = 3;
        assert_eq!(
            summary(&counts, "a.pcapng"),
            "Captured 2 packets (1.5 kB) to a.pcapng. Left out, from other processes: 7. Not understood, left out: 3."
        );
    }
}
