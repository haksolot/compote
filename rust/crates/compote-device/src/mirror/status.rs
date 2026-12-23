//! What the device says of the mirror under way, to time how long one outlives its viewer
//! (`mirror-status`, hidden, TASK-b590).

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use idevice::{
    RsdService, core_device::DisplayServiceClient, rsd::RsdHandshake, tcp::handle::AdapterHandle,
};

/// The stream configurations anywhere in the device's answer: one for each stream it runs.
fn streams(answer: &plist::Value) -> Vec<&plist::Dictionary> {
    match answer {
        plist::Value::Dictionary(dict) => dict
            .iter()
            .flat_map(|(key, value)| match value.as_dictionary() {
                Some(config) if key == "streamConfig" => vec![config],
                _ => streams(value),
            })
            .collect(),
        plist::Value::Array(values) => values.iter().flat_map(streams).collect(),
        _ => Vec::new(),
    }
}

/// The names in the answer, nested, without the values: they hold addresses.
fn names(answer: &plist::Value) -> String {
    match answer {
        plist::Value::Dictionary(dict) => {
            let mut names: Vec<String> = dict
                .iter()
                .map(|(key, value)| format!("{key}{}", names(value)))
                .collect();
            names.sort();
            format!("{{{}}}", names.join(" "))
        }
        plist::Value::Array(values) => {
            let values: Vec<String> = values.iter().map(names).collect();
            format!("[{}]", values.join(" "))
        }
        _ => String::new(),
    }
}

/// One line on the streams of the answer, with how long each waits for a silent receiver.
fn describe(answer: &plist::Value) -> String {
    let streams = streams(answer);
    let timeouts: Vec<String> = streams
        .iter()
        .map(|config| match config.get("RTCPTimeoutInterval") {
            Some(plist::Value::Integer(n)) => n.to_string(),
            Some(plist::Value::Real(n)) => n.to_string(),
            _ => "?".into(),
        })
        .collect();
    format!(
        "{} stream(s), RTCPTimeoutInterval [{}], answer {}",
        streams.len(),
        timeouts.join(" "),
        names(answer)
    )
}

/// Asks once a second for `duration`, and prints the answer when it changes.
pub async fn watch(
    handle: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
    duration: Duration,
) -> Result<()> {
    let mut display = DisplayServiceClient::connect_rsd(handle, handshake)
        .await
        .context("connecting to the display service; is the developer disk image mounted?")?;
    let start = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut last = String::new();
    while start.elapsed() < duration {
        tick.tick().await;
        let answer = display
            .get_media_stream_server_status()
            .await
            .context("asking for the state of the mirror")?;
        let line = describe(&answer);
        if line != last {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            println!("{now} +{:.0} s: {line}", start.elapsed().as_secs_f64());
            last = line;
        }
    }
    println!("+{:.0} s: end of the watch", start.elapsed().as_secs_f64());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(entries: &[(&str, plist::Value)]) -> plist::Value {
        plist::Value::Dictionary(
            entries
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        )
    }

    #[test]
    fn streams_are_counted_wherever_they_are_and_no_address_is_told() {
        let config = dict(&[
            ("RTCPTimeoutInterval", plist::Value::Integer(20.into())),
            ("Address", plist::Value::String("fd00::1".into())),
        ]);
        let one = dict(&[("streamConfig", config)]);
        let answer = dict(&[("list", plist::Value::Array(vec![one.clone(), one]))]);
        let line = describe(&answer);
        assert!(line.starts_with("2 stream(s), RTCPTimeoutInterval [20 20], "));
        assert!(!line.contains("fd00"), "{line}");
        assert!(describe(&dict(&[])).starts_with("0 stream(s)"));
    }
}
