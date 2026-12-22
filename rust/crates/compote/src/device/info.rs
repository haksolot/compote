//! `info`. The Swift compote doesn't have it.

use anyhow::{Result, bail};
use clap::Args;
use compote_device::info::{BatteryState, Info};
use serde::Serialize;

use super::{ConnectionArgs, Target, choose, connect, photos::size, present, run};

#[derive(Args)]
pub struct InfoArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    /// Print JSON, for scripts.
    #[arg(long)]
    json: bool,
}

/// What `--json` prints.
#[derive(Serialize)]
struct Report<'a> {
    udid: &'a str,
    /// `usb` or `wifi`, as in compote-device's lists.
    connection: &'static str,
    #[serde(flatten)]
    info: &'a Info,
}

pub fn info(args: InfoArgs) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    run(move || async move {
        let devices = present(&args.connection, &config).await?;
        let device = if args.json {
            only(devices)?
        } else {
            choose(devices)?
        };
        let info = connect(&device, &config).await?.info().await?;
        if args.json {
            println!("{}", json(&device, &info)?);
        } else {
            println!("{}", text(&device, &info));
        }
        Ok(())
    })
}

/// The only device: a question would end up in the output of --json, or of a capture.
pub(super) fn only(mut devices: Vec<Target>) -> Result<Target> {
    if devices.len() == 1 {
        return Ok(devices.remove(0));
    }
    let list: Vec<String> = devices
        .iter()
        .map(|d| format!("  {}", d.describe()))
        .collect();
    bail!(
        "Several devices are reachable. Pass --udid with one of them:\n{}",
        list.join("\n")
    )
}

fn json(device: &Target, info: &Info) -> Result<String> {
    Ok(serde_json::to_string_pretty(&Report {
        udid: &device.udid,
        connection: if device.wifi { "wifi" } else { "usb" },
        info,
    })?)
}

fn text(device: &Target, info: &Info) -> String {
    let lines = [
        ("Name", info.name.clone()),
        ("Model", info.model.clone()),
        ("iOS", info.ios_version.clone()),
        ("Battery", battery(info)),
        ("Storage", storage(info)),
        ("Wi-Fi address", info.wifi_address.clone()),
        ("UDID", Some(device.udid.clone())),
    ];
    lines
        .into_iter()
        .filter_map(|(label, value)| {
            // A name can't move the cursor or add lines.
            let value = value?.replace(char::is_control, "?");
            Some(format!("{:<15}{value}", format!("{label}:")))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn battery(info: &Info) -> Option<String> {
    let level = info.battery_level.map(|level| format!("{level}%"));
    let state = info.battery_state.map(|state| {
        match state {
            BatteryState::Charging => "charging",
            BatteryState::Full => "fully charged",
            BatteryState::NotCharging => "not charging",
            BatteryState::Unplugged => "not plugged in",
        }
        .to_owned()
    });
    joined([level, state])
}

fn storage(info: &Info) -> Option<String> {
    let part = |bytes: Option<u64>, what| bytes.map(|bytes| format!("{} {what}", size(bytes)));
    joined([
        part(info.storage_used_bytes, "used"),
        part(info.storage_free_bytes, "free"),
        part(info.storage_total_bytes, "in total"),
    ])
}

/// The parts there are, or `None` without any.
fn joined<const N: usize>(parts: [Option<String>; N]) -> Option<String> {
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    const UDID: &str = "00008030-001A2B3C4D5E802E";

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        args: InfoArgs,
    }

    fn device(wifi: bool) -> Target {
        Target {
            udid: UDID.into(),
            name: "iPhone".into(),
            wifi,
            named: false,
        }
    }

    fn complete() -> Info {
        Info {
            name: Some("iPhone".into()),
            model: Some("iPhone16,1".into()),
            ios_version: Some("27.3".into()),
            battery_level: Some(82),
            battery_state: Some(BatteryState::Charging),
            storage_used_bytes: Some(101_300_000_000),
            storage_free_bytes: Some(26_700_000_000),
            storage_total_bytes: Some(128_000_000_000),
            wifi_address: Some("02:00:00:00:00:01".into()),
        }
    }

    #[test]
    fn takes_the_device_options_and_json() {
        for options in [
            &["--udid", "A", "--usb"][..],
            &["-u", "A", "--network", "--json"],
            &["--all"],
            &["--host", "192.168.1.18"],
        ] {
            let args = [&["t"], options].concat();
            let cli = Cli::try_parse_from(&args).unwrap();
            assert_eq!(cli.args.json, options.contains(&"--json"));
        }
        assert!(Cli::try_parse_from(["t", "--usb", "--network"]).is_err());
    }

    #[test]
    fn text_shows_every_value() {
        assert_eq!(
            text(&device(false), &complete()),
            "\
Name:          iPhone
Model:         iPhone16,1
iOS:           27.3
Battery:       82%, charging
Storage:       101.3 GB used, 26.7 GB free, 128.0 GB in total
Wi-Fi address: 02:00:00:00:00:01
UDID:          00008030-001A2B3C4D5E802E"
        );
    }

    #[test]
    fn text_leaves_out_what_is_missing() {
        let info = Info {
            name: Some("My\niPhone".into()),
            battery_level: Some(82),
            storage_free_bytes: Some(26_700_000_000),
            ..Info::default()
        };
        assert_eq!(
            text(&device(false), &info),
            "\
Name:          My?iPhone
Battery:       82%
Storage:       26.7 GB free
UDID:          00008030-001A2B3C4D5E802E"
        );
    }

    #[test]
    fn json_gives_every_value() {
        let json: serde_json::Value =
            serde_json::from_str(&json(&device(true), &complete()).unwrap()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "udid": UDID,
                "connection": "wifi",
                "name": "iPhone",
                "model": "iPhone16,1",
                "iosVersion": "27.3",
                "batteryLevel": 82,
                "batteryState": "charging",
                "storageUsedBytes": 101_300_000_000_u64,
                "storageFreeBytes": 26_700_000_000_u64,
                "storageTotalBytes": 128_000_000_000_u64,
                "wifiAddress": "02:00:00:00:00:01",
            })
        );
    }

    #[test]
    fn json_leaves_out_what_is_missing() {
        let info = Info {
            battery_state: Some(BatteryState::NotCharging),
            ..Info::default()
        };
        let json: serde_json::Value =
            serde_json::from_str(&json(&device(false), &info).unwrap()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "udid": UDID,
                "connection": "usb",
                "batteryState": "not-charging",
            })
        );
    }

    #[test]
    fn json_needs_a_single_device() {
        assert_eq!(only(vec![device(false)]).unwrap(), device(false));
        let error = only(vec![device(false), device(true)]).unwrap_err();
        assert!(error.to_string().contains("--udid"), "{error}");
        assert!(error.to_string().contains(UDID), "{error}");
    }
}
