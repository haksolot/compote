//! A throwaway probe of the paired Apple Watch, for the trial of TASK-9edf: each sub-command
//! performs one step of its plan through an iPhone on USB, prints each request and its answer,
//! and stops. `compote` can't reach it, and it goes once the trial is over.
//!
//!     cargo run -p compote-device --example watch_probe -- --udid <iPhone> query

mod conduit;
mod mask;
mod record;
mod relay;
mod steps;
#[cfg(test)]
mod tests;
mod wire;

use std::{path::PathBuf, process::ExitCode, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use compote_device::{store, usb};
use tokio::time::timeout;

use conduit::App;
use mask::Out;
use record::Record;
use relay::{Relay, UsbPhone, WAITS};
use steps::Step;

#[derive(Parser)]
struct Args {
    /// UDID of the iPhone, on USB. It must already trust this computer.
    #[arg(long)]
    udid: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Reads the watch's type and version, with no pairing.
    Query,
    /// Asks the watch to trust a new identity, kept in --record.
    Pair {
        /// Directory of the probe's own record: a private key, outside any repository.
        #[arg(long)]
        record: PathBuf,
        /// Writes a trust record on the watch.
        #[arg(long, required = true)]
        yes_write_trust_record: bool,
    },
    /// Asks the watch to forget the identity, checks, then deletes it here.
    Unpair {
        #[arg(long)]
        record: PathBuf,
    },
    /// Reads Developer Mode, looks one app up, opens and closes the installer.
    Session {
        #[arg(long)]
        record: PathBuf,
        /// The only app looked up.
        #[arg(long, value_parser = bundle_id)]
        bundle_id: String,
    },
    /// Shows the Developer Mode setting on the watch. The person turns it on.
    Reveal {
        #[arg(long)]
        record: PathBuf,
    },
    /// Installs one signed watch .app, once.
    Install {
        #[arg(long)]
        record: PathBuf,
        app: PathBuf,
    },
    /// Removes one app.
    Uninstall {
        #[arg(long)]
        record: PathBuf,
        #[arg(long, value_parser = bundle_id)]
        bundle_id: String,
    },
}

fn bundle_id(text: &str) -> Result<String, String> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    if text.contains('.') && text.chars().all(allowed) {
        Ok(text.to_string())
    } else {
        Err("not a whole bundle ID".to_string())
    }
}

fn step(command: Command) -> Result<Step> {
    Ok(match command {
        Command::Query => Step::Query,
        Command::Pair {
            record,
            yes_write_trust_record,
        } => {
            if !yes_write_trust_record {
                bail!("pair writes on the watch: pass --yes-write-trust-record");
            }
            record::refuse_repository(&record)?;
            let key = if Record::exists(&record) {
                None
            } else {
                println!("   making a key");
                Some(Box::new(record::new_key()?))
            };
            Step::Pair {
                directory: record,
                key,
            }
        }
        Command::Unpair { record } => Step::Unpair { directory: record },
        Command::Session { record, bundle_id } => Step::Session {
            directory: record,
            bundle_id,
        },
        Command::Reveal { record } => Step::Reveal { directory: record },
        Command::Install { record, app } => Step::Install {
            directory: record,
            app: App::read(&app)?,
        },
        Command::Uninstall { record, bundle_id } => Step::Uninstall {
            directory: record,
            bundle_id,
        },
    })
}

/// The iPhone `udid` on USB. Not through `compote_device::usb_provider`, which may ask to pair
/// it and end a mirror left open on it: the probe changes nothing on the iPhone.
async fn iphone(udid: &str) -> Result<UsbPhone> {
    let home = std::env::home_dir().context("no home directory")?;
    let config = store::config_dir(&std::env::vars().collect(), &home);
    let device = usb::attached(&config)
        .await?
        .into_iter()
        .find(|device| device.udid == udid)
        .context("the iPhone of --udid is not on USB")?;
    Ok(UsbPhone(device.provider))
}

/// Ctrl+C, or the request to end that the system has.
async fn interrupted() {
    #[cfg(windows)]
    let other = async {
        match tokio::signal::windows::ctrl_break() {
            Ok(mut signal) => signal.recv().await,
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(unix)]
    let other = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut signal) => signal.recv().await,
            Err(_) => std::future::pending().await,
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = other => {}
    }
}

async fn probe(args: Args, out: Out) -> (Out, Result<()>) {
    let prepared = async {
        let step = step(args.command)?;
        let phone = timeout(Duration::from_secs(10), iphone(&args.udid))
            .await
            .map_err(|_| anyhow!("time-out: listing the devices on USB"))??;
        anyhow::Ok((step, phone))
    }
    .await;
    let (step, phone) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => return (out, Err(error)),
    };
    let mut relay = Relay::new(phone, out, WAITS);
    let done = steps::run(&mut relay, &step, interrupted()).await;
    (relay.out, done)
}

fn main() -> ExitCode {
    let args = Args::parse();
    let (out, done) = compote_device::block_on(move || {
        let out = Out::default();
        out.hide(&args.udid);
        // Its last folder is often a person's name.
        if let Some(home) = std::env::home_dir() {
            out.hide(&home.display().to_string());
        }
        probe(args, out)
    });
    match done {
        Ok(()) => {
            out.say("done");
            ExitCode::SUCCESS
        }
        Err(error) => {
            out.say(&format!("FAILED: {error:#}"));
            ExitCode::FAILURE
        }
    }
}
