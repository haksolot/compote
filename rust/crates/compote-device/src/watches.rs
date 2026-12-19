//! The Apple Watches paired with an iPhone, as `watches` lists them, read through the
//! iPhone's companion proxy service.

use std::collections::HashMap;

/// The registry keys `watches` reads for each watch. Each read needs a connection of its
/// own: the service drops the connection after one GetValueFromRegistry.
pub const KEYS: [&str; 3] = [NAME, MODEL, VERSION];

const NAME: &str = "DeviceName";
const MODEL: &str = "ProductType";
const VERSION: &str = "ProductVersion";

/// One paired watch. A value the watch didn't give is left out.
#[derive(Debug, PartialEq, serde::Serialize)]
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

    const UDID: &str = "00008006-001C685622A1002E";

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
            "{\"udid\":\"00008006-001C685622A1002E\",\"name\":\"Apple\u{a0}Watch de Sean\",\
             \"model\":\"Watch4,1\",\"version\":\"10.6.2\"}"
        );
        let bare = serde_json::to_string(&from_values(UDID, &HashMap::new())).unwrap();
        assert_eq!(bare, r#"{"udid":"00008006-001C685622A1002E"}"#);
    }

    #[test]
    fn prints_one_line_per_watch() {
        assert_eq!(
            line(&from_values(UDID, &real())),
            "Apple\u{a0}Watch de Sean  Watch4,1  watchOS 10.6.2  00008006-001C685622A1002E"
        );
        assert_eq!(
            line(&from_values(UDID, &HashMap::new())),
            "?  ?  watchOS ?  00008006-001C685622A1002E"
        );
    }
}
