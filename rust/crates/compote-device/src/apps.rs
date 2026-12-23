//! Installed apps, as `apps` prints them for compote: bundle ID and executable name,
//! with installation_proxy's own key names.

use std::collections::HashMap;

#[derive(Debug, PartialEq, serde::Serialize)]
pub struct App {
    #[serde(rename = "CFBundleIdentifier")]
    pub bundle_id: String,
    #[serde(rename = "CFBundleExecutable", skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
}

/// installation_proxy's Lookup result (bundle ID to info dictionary), sorted by bundle ID.
pub fn from_lookup(lookup: &HashMap<String, plist::Value>) -> Vec<App> {
    let mut apps: Vec<App> = lookup
        .iter()
        .map(|(bundle_id, info)| App {
            bundle_id: bundle_id.clone(),
            executable: info
                .as_dictionary()
                .and_then(|d| d.get("CFBundleExecutable"))
                .and_then(|v| v.as_string())
                .map(str::to_string),
        })
        .collect();
    apps.sort_by(|a, b| a.bundle_id.cmp(&b.bundle_id));
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(executable: Option<&str>) -> plist::Value {
        let mut dict = plist::Dictionary::new();
        if let Some(executable) = executable {
            dict.insert("CFBundleExecutable".into(), executable.into());
        }
        plist::Value::Dictionary(dict)
    }

    #[test]
    fn lists_bundle_ids_and_executables_sorted() {
        let lookup = HashMap::from([
            (
                "XTL-TEAMID1234.dev.haksolot.Hello".to_string(),
                info(Some("Hello")),
            ),
            (
                "XTL-TEAMID1234.dev.haksolot.Hello.dev".to_string(),
                info(Some("Hello")),
            ),
            ("com.example.NoExec".to_string(), info(None)),
        ]);
        let apps = from_lookup(&lookup);
        let ids: Vec<_> = apps.iter().map(|a| a.bundle_id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "XTL-TEAMID1234.dev.haksolot.Hello",
                "XTL-TEAMID1234.dev.haksolot.Hello.dev",
                "com.example.NoExec"
            ]
        );
        assert_eq!(apps[0].executable.as_deref(), Some("Hello"));
        assert_eq!(apps[2].executable, None);
    }

    #[test]
    fn serializes_with_installation_proxy_keys() {
        let app = App {
            bundle_id: "a.b".into(),
            executable: Some("B".into()),
        };
        assert_eq!(
            serde_json::to_string(&app).unwrap(),
            r#"{"CFBundleIdentifier":"a.b","CFBundleExecutable":"B"}"#
        );
        let bare = App {
            bundle_id: "a.b".into(),
            executable: None,
        };
        assert_eq!(
            serde_json::to_string(&bare).unwrap(),
            r#"{"CFBundleIdentifier":"a.b"}"#
        );
    }
}
