//! The saved login, in the file the Swift implementation writes: `<config>/data/XTLAuthToken`,
//! the JSON Swift's `Codable` makes of `AuthToken.xcode(...)`.
//!
//! Swift encodes the enum as `{"xcode": {"_0": {...}}}` and `Date` as seconds since
//! 2001-01-01 (`deferredToDate`). Both implementations read each other's file; a login made
//! with a different Anisette provider is refused by `anisetteProviderID`, as in Swift.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// Seconds between 1970-01-01 and 2001-01-01, Foundation's reference date.
const REFERENCE_DATE_OFFSET: f64 = 978_307_200.0;

/// The provider ID this implementation's Anisette is saved under. The Rust provisioning
/// state is kept apart from the Swift one, so a token made by one is not valid for the other.
pub const ANISETTE_PROVIDER_ID: &str = "local-rust";

pub const STORAGE_KEY: &str = "XTLAuthToken";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XcodeToken {
    #[serde(rename = "appleID")]
    pub apple_id: String,
    pub adsid: String,
    pub token: String,
    /// Seconds since 2001-01-01, as Swift's `Date` encodes.
    pub expiry: f64,
    #[serde(rename = "teamID")]
    pub team_id: String,
    #[serde(rename = "anisetteProviderID", skip_serializing_if = "Option::is_none")]
    pub anisette_provider_id: Option<String>,
}

impl XcodeToken {
    /// `expiry_ms` is milliseconds since 1970, as GrandSlam returns it.
    pub fn new(apple_id: &str, adsid: &str, token: &str, expiry_ms: u64, team_id: &str) -> Self {
        Self {
            apple_id: apple_id.to_owned(),
            adsid: adsid.to_owned(),
            token: token.to_owned(),
            expiry: expiry_ms as f64 / 1000.0 - REFERENCE_DATE_OFFSET,
            team_id: team_id.to_owned(),
            anisette_provider_id: Some(ANISETTE_PROVIDER_ID.to_owned()),
        }
    }

    /// Seconds since 1970.
    pub fn expiry_unix(&self) -> f64 {
        self.expiry + REFERENCE_DATE_OFFSET
    }

    pub fn is_expired(&self) -> bool {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        self.expiry_unix() <= now
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Unlabeled<T> {
    #[serde(rename = "_0")]
    pub value: T,
}

/// Swift's `AuthToken`. App Store Connect keys are read so that a saved one is reported,
/// not used: this implementation signs in with an Apple ID only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthToken {
    Xcode(Unlabeled<XcodeToken>),
    AppStoreConnect(Unlabeled<serde_json::Value>),
}

pub fn path(config: &Path) -> PathBuf {
    config.join("data").join(STORAGE_KEY)
}

pub enum Loaded {
    None,
    Xcode(XcodeToken),
    OtherProvider(XcodeToken),
    AppStoreConnect,
}

pub fn load(config: &Path) -> Result<Loaded> {
    let path = path(config);
    let data = match std::fs::read(&path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Loaded::None),
        Err(e) => return Err(e).with_context(|| format!("Could not read {}", path.display())),
    };
    let token: AuthToken = serde_json::from_slice(&data)
        .with_context(|| format!("Could not decode the saved login in {}", path.display()))?;
    Ok(match token {
        AuthToken::Xcode(Unlabeled { value }) => {
            if value.anisette_provider_id.as_deref() == Some(ANISETTE_PROVIDER_ID) {
                Loaded::Xcode(value)
            } else {
                Loaded::OtherProvider(value)
            }
        }
        AuthToken::AppStoreConnect(_) => Loaded::AppStoreConnect,
    })
}

/// The saved Apple ID login, or an error saying how to make one.
pub fn saved(config: &Path) -> Result<XcodeToken> {
    match load(config)? {
        Loaded::Xcode(token) => Ok(token),
        Loaded::None => bail!("Please log in with `compote auth` before running this command."),
        Loaded::OtherProvider(_) => bail!(
            "Your saved login was made by another compote (another Anisette identity). \
             Please log in again with `compote auth login`."
        ),
        Loaded::AppStoreConnect => bail!(
            "Your saved login is an App Store Connect key, which this compote does not use yet. \
             Log in with your Apple ID: `compote auth login`."
        ),
    }
}

pub fn save(config: &Path, token: &XcodeToken) -> Result<()> {
    let path = path(config);
    let data = serde_json::to_vec(&AuthToken::Xcode(Unlabeled {
        value: token.clone(),
    }))?;
    crate::paths::write_private(&path, &data)
}

/// An App Store Connect API key, saved as Swift's `AuthToken.appStoreConnect`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AscKey {
    pub id: String,
    #[serde(rename = "issuerID")]
    pub issuer_id: String,
    pub pem: String,
}

pub fn save_app_store_connect(config: &Path, key: &AscKey) -> Result<()> {
    let data = serde_json::to_vec(&AuthToken::AppStoreConnect(Unlabeled {
        value: serde_json::to_value(key)?,
    }))?;
    crate::paths::write_private(&path(config), &data)
}

/// Removes the saved login; `false` when there was none.
pub fn clear(config: &Path) -> Result<bool> {
    let path = path(config);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("Could not remove {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Swift's JSONEncoder writes for `AuthToken.xcode(...)`.
    const SWIFT_JSON: &str = r#"{"xcode":{"_0":{"appleID":"a@b.c","adsid":"000123-05-abc","token":"tok","expiry":788918400,"teamID":"3F3S2CJARV","anisetteProviderID":"local-rust"}}}"#;

    #[test]
    fn reads_the_swift_encoding() {
        let token: AuthToken = serde_json::from_str(SWIFT_JSON).unwrap();
        let AuthToken::Xcode(Unlabeled { value }) = token else {
            panic!("not xcode")
        };
        assert_eq!(value.team_id, "3F3S2CJARV");
        // 2026-01-01T00:00:00Z
        assert_eq!(value.expiry_unix(), 1_767_225_600.0);
    }

    #[test]
    fn round_trips_and_checks_the_provider() {
        let dir = tempfile::tempdir().unwrap();
        let token = XcodeToken::new("a@b.c", "ad", "tok", 1_767_225_600_000, "TEAM");
        assert_eq!(token.expiry, 788_918_400.0);
        save(dir.path(), &token).unwrap();
        let written = std::fs::read_to_string(path(dir.path())).unwrap();
        assert!(written.starts_with(r#"{"xcode":{"_0":{"#), "{written}");
        assert!(matches!(load(dir.path()).unwrap(), Loaded::Xcode(t) if t == token));

        let swift = SWIFT_JSON.replace("local-rust", "omnisette");
        std::fs::write(path(dir.path()), swift).unwrap();
        assert!(matches!(
            load(dir.path()).unwrap(),
            Loaded::OtherProvider(_)
        ));
        assert!(saved(dir.path()).is_err());

        assert!(clear(dir.path()).unwrap());
        assert!(matches!(load(dir.path()).unwrap(), Loaded::None));
        assert!(!clear(dir.path()).unwrap());
    }

    #[test]
    fn saves_an_app_store_connect_key_as_swift() {
        let dir = tempfile::tempdir().unwrap();
        let key = AscKey {
            id: "KEY".into(),
            issuer_id: "ISSUER".into(),
            pem: "PEM".into(),
        };
        save_app_store_connect(dir.path(), &key).unwrap();
        assert_eq!(
            std::fs::read_to_string(path(dir.path())).unwrap(),
            r#"{"appStoreConnect":{"_0":{"id":"KEY","issuerID":"ISSUER","pem":"PEM"}}}"#
        );
        assert!(matches!(load(dir.path()).unwrap(), Loaded::AppStoreConnect));
        assert!(clear(dir.path()).unwrap());
        assert!(!clear(dir.path()).unwrap());
    }
}
