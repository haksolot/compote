//! The Apple Watches paired with an iPhone, as `watches` lists them, read through the
//! iPhone's companion proxy service.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, Result};
use idevice::{
    IdeviceService, RsdService, companion_proxy::CompanionProxy, provider::IdeviceProvider,
    rsd::RsdHandshake, tcp::handle::AdapterHandle,
};

/// How long one registry read may take: some keys never get an answer.
const VALUE_TIMEOUT: Duration = Duration::from_secs(10);

/// The registry keys `watches` reads for each watch. Each read needs a connection of its
/// own: the service drops the connection after one GetValueFromRegistry.
const KEYS: [&str; 3] = [NAME, MODEL, VERSION];

const NAME: &str = "DeviceName";
const MODEL: &str = "ProductType";
const VERSION: &str = "ProductVersion";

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
            let mut values = HashMap::new();
            for key in KEYS {
                let mut proxy = $connect
                    .await
                    .context("connecting to the companion proxy")?;
                match tokio::time::timeout(VALUE_TIMEOUT, proxy.get_value(udid.clone(), key)).await
                {
                    Ok(Ok(value)) => {
                        values.insert(key.to_string(), value);
                    }
                    Ok(Err(error)) => {
                        eprintln!("warning: can't read {key} of an Apple Watch: {error}");
                    }
                    Err(_) => eprintln!("warning: no answer for {key} of an Apple Watch"),
                }
            }
            list.push(from_values(&udid, &values));
        }
        Ok(list)
    }};
}

/// The watches paired with the iPhone on USB.
pub async fn paired(provider: &dyn IdeviceProvider) -> Result<Vec<Watch>> {
    read_watches!(CompanionProxy::connect(provider))
}

/// [`paired`], through the CoreDevice tunnel opened over Wi-Fi.
pub async fn paired_rsd(
    handle: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
) -> Result<Vec<Watch>> {
    read_watches!(CompanionProxy::connect_rsd(handle, handshake))
}

/// One paired watch. A value the watch didn't give is left out.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Watch {
    pub udid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Product type, such as `Watch4,1`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// watchOS version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// The watch `udid`, from the registry values read for it (key to value).
pub fn from_values(udid: &str, values: &HashMap<String, plist::Value>) -> Watch {
    let string = |key: &str| {
        values
            .get(key)
            .and_then(|v| v.as_string())
            .map(str::to_string)
    };
    Watch {
        udid: udid.to_string(),
        name: string(NAME),
        model: string(MODEL),
        version: string(VERSION),
    }
}

/// One line for people: name, model, watchOS version and UDID.
pub fn line(watch: &Watch) -> String {
    let or_unknown = |value: &Option<String>| value.clone().unwrap_or_else(|| "?".into());
    format!(
        "{}  {}  watchOS {}  {}",
        or_unknown(&watch.name),
        or_unknown(&watch.model),
        or_unknown(&watch.version),
        watch.udid
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const UDID: &str = "00008030-001A2B3C4D5E802E";

    fn values(pairs: &[(&str, plist::Value)]) -> HashMap<String, plist::Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    /// The values a Watch4,1 on watchOS 10.6.2 returned through an iPhone on iOS 27.3.
    fn real() -> HashMap<String, plist::Value> {
        values(&[
            (NAME, "Apple\u{a0}Watch de Sean".into()),
            (MODEL, "Watch4,1".into()),
            (VERSION, "10.6.2".into()),
        ])
    }

    #[test]
    fn reads_name_model_and_version() {
        let watch = from_values(UDID, &real());
        assert_eq!(
            watch,
            Watch {
                udid: UDID.into(),
                name: Some("Apple\u{a0}Watch de Sean".into()),
                model: Some("Watch4,1".into()),
                version: Some("10.6.2".into()),
            }
        );
    }

    #[test]
    fn leaves_out_missing_and_non_string_values() {
        let watch = from_values(
            UDID,
            &values(&[(MODEL, "Watch4,1".into()), (VERSION, 10.into())]),
        );
        assert_eq!(watch.name, None);
        assert_eq!(watch.model.as_deref(), Some("Watch4,1"));
        assert_eq!(watch.version, None);
    }

    #[test]
    fn serializes_for_the_event() {
        let json = serde_json::to_string(&from_values(UDID, &real())).unwrap();
        assert_eq!(
            json,
            "{\"udid\":\"00008030-001A2B3C4D5E802E\",\"name\":\"Apple\u{a0}Watch de Sean\",\
             \"model\":\"Watch4,1\",\"version\":\"10.6.2\"}"
        );
        let bare = serde_json::to_string(&from_values(UDID, &HashMap::new())).unwrap();
        assert_eq!(bare, r#"{"udid":"00008030-001A2B3C4D5E802E"}"#);
    }

    #[test]
    fn prints_one_line_per_watch() {
        assert_eq!(
            line(&from_values(UDID, &real())),
            "Apple\u{a0}Watch de Sean  Watch4,1  watchOS 10.6.2  00008030-001A2B3C4D5E802E"
        );
        assert_eq!(
            line(&from_values(UDID, &HashMap::new())),
            "?  ?  watchOS ?  00008030-001A2B3C4D5E802E"
        );
    }
}
