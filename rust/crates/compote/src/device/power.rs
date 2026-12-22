//! `reboot` and `shutdown`. The Swift compote has neither.

use std::io::IsTerminal;

use anyhow::{Result, bail};
use clap::Args;
use compote_device::power::PowerAction;

use super::{ConnectionArgs, Target, choose, connect, present, run};

#[derive(Args)]
pub struct RebootArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
}

#[derive(Args)]
pub struct ShutdownArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    /// Don't ask for confirmation.
    #[arg(short, long)]
    yes: bool,
}

pub fn reboot(args: RebootArgs) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    run(move || async move {
        let device = choose(present(&args.connection, &config).await?)?;
        let mut link = connect(&device, &config).await?;
        link.power(PowerAction::Restart).await?;
        println!("Restarting {}.", device.describe());
        Ok(())
    })
}

pub fn shutdown(args: ShutdownArgs) -> Result<()> {
    // Before a device is looked for: nobody could answer.
    let ask = must_ask(args.yes, std::io::stdin().is_terminal())?;
    let config = compote_device::default_config_dir()?;
    run(move || async move {
        let device = choose(present(&args.connection, &config).await?)?;
        if ask && !accepted(&crate::prompt(&question(&device))?) {
            bail!("Not confirmed: {} was left on.", device.name);
        }
        let mut link = connect(&device, &config).await?;
        link.power(PowerAction::Shutdown).await?;
        println!("Shutting down {}.", device.describe());
        Ok(())
    })
}

/// Whether to ask before shutting down; an error when nobody can answer.
fn must_ask(yes: bool, terminal: bool) -> Result<bool> {
    match (yes, terminal) {
        (true, _) => Ok(false),
        (false, true) => Ok(true),
        (false, false) => bail!(
            "compote shutdown asks for confirmation, and there is no terminal to ask on. Pass --yes to shut the device down without asking."
        ),
    }
}

fn question(device: &Target) -> String {
    format!(
        "Shut down {}? compote can't switch it on again. [y/N] ",
        device.describe()
    )
}

fn accepted(answer: &str) -> bool {
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Reboot {
        #[command(flatten)]
        args: RebootArgs,
    }

    #[derive(Parser)]
    struct Shutdown {
        #[command(flatten)]
        args: ShutdownArgs,
    }

    #[test]
    fn both_take_the_device_options_of_launch() {
        for options in [
            &["--udid", "A", "--usb"][..],
            &["-u", "A", "--network"],
            &["--all"],
            &["--host", "192.168.1.18"],
        ] {
            let args = [&["t"], options].concat();
            assert!(Reboot::try_parse_from(&args).is_ok(), "{options:?}");
            assert!(Shutdown::try_parse_from(&args).is_ok(), "{options:?}");
        }
        assert!(Reboot::try_parse_from(["t", "--usb", "--network"]).is_err());
        assert!(Shutdown::try_parse_from(["t", "--usb", "--network"]).is_err());
    }

    #[test]
    fn only_shutdown_takes_yes() {
        let yes = |args: &[&str]| Shutdown::try_parse_from(args).unwrap().args.yes;
        assert!(!yes(&["t"]));
        assert!(yes(&["t", "--yes"]));
        assert!(yes(&["t", "-y"]));
        assert!(Reboot::try_parse_from(["t", "--yes"]).is_err());
    }

    #[test]
    fn shutdown_asks_unless_yes_and_refuses_without_a_terminal() {
        assert!(must_ask(false, true).unwrap());
        assert!(!must_ask(true, true).unwrap());
        assert!(!must_ask(true, false).unwrap());
        let refusal = must_ask(false, false).unwrap_err().to_string();
        assert!(refusal.contains("--yes"), "{refusal}");
    }

    #[test]
    fn only_yes_confirms() {
        for answer in ["y", "Y\n", "yes\r\n", " YES "] {
            assert!(accepted(answer), "{answer:?}");
        }
        for answer in ["", "\n", "n", "no", "yep"] {
            assert!(!accepted(answer), "{answer:?}");
        }
    }

    #[test]
    fn the_question_names_the_device() {
        let device = Target {
            udid: "A".into(),
            name: "iPhone".into(),
            wifi: true,
            named: false,
        };
        assert_eq!(
            question(&device),
            "Shut down iPhone (Wi-Fi, udid: A)? compote can't switch it on again. [y/N] "
        );
    }
}
