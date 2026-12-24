//! The App IDs compote made before that the app could be signed under instead of new ones.
//!
//! compote tells its own App IDs by two marks it gives them: the identifier
//! `XTL-<team>.<bundle>` and the name `XTool <bundle>`. One without the other is taken for the
//! user's, and never offered.

use std::time::SystemTime;

use compote_device::apps::App;
use isideload::dev::developer_session::{AppId, ListAppIdsResponse};
use plist::{Dictionary, Value};

use super::{Bundle, Request, find, limits, short};
use crate::auth;

/// Whether compote made this App ID.
pub fn made_by_compote(id: &AppId, team: &str) -> bool {
    // Apple's names have no punctuation, and Swift's compote sent spaces where Rust's sends none.
    let plain =
        |name: &str| -> String { name.chars().filter(char::is_ascii_alphanumeric).collect() };
    id.identifier
        .strip_prefix(&auth::registered_identifier("", team))
        .is_some_and(|bundle| {
            !bundle.is_empty()
                && !bundle.contains('*')
                && plain(&id.name) == plain(&auth::app_id_name(bundle))
        })
}

pub fn expired(id: &AppId) -> bool {
    id.expiration_date
        .is_some_and(|date| SystemTime::from(date) <= SystemTime::now())
}

/// Whether an app on the device other than `except` has this App ID, or may have it for an
/// extension: the device lists apps only, and an extension's identifier starts with its app's.
fn used(identifier: &str, installed: &[App], except: &str) -> bool {
    installed.iter().any(|app| {
        let app = app.bundle_id.as_str();
        app != except
            && identifier
                .strip_prefix(app)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    })
}

/// The identifiers of the app, its extensions and its watch app when the app takes `base`. iOS wants those of
/// the extensions to start with the app's: each takes its usual one under `base`, or, when the
/// account lacks it, another that compote made under `base`.
pub fn assign(base: &str, account: &ListAppIdsResponse, request: &Request<'_>) -> Vec<String> {
    let own = request.own();
    let within = format!("{}.", own[0]);
    let mut names = vec![base.to_owned()];
    names.extend(own[1..].iter().map(|own| {
        let last = own.rsplit('.').next().unwrap_or_default();
        format!("{base}.{}", own.strip_prefix(&within).unwrap_or(last))
    }));
    for i in 1..names.len() {
        if find(account, &names[i]).is_some() {
            continue;
        }
        let other = account.app_ids.iter().find(|id| {
            id.identifier.starts_with(&format!("{base}."))
                && !names.contains(&id.identifier)
                && made_by_compote(id, request.team)
                && !expired(id)
                && !used(
                    &id.identifier,
                    request.installed().unwrap_or_default(),
                    base,
                )
        });
        if let Some(id) = other {
            names[i].clone_from(&id.identifier);
        }
    }
    names
}

/// An App ID that can take the app, and the identifiers of all its bundles then.
pub struct Offer {
    pub names: Vec<String>,
}

/// What can be offered, and how many App IDs can't and why.
#[derive(Default)]
pub struct Offers {
    pub offers: Vec<Offer>,
    /// Not made by compote, as far as it can tell.
    pub theirs: usize,
    /// Used by an app on the device.
    pub used: usize,
    /// Without App IDs under them for the extensions.
    pub incomplete: usize,
}

pub fn offers(account: &ListAppIdsResponse, request: &Request<'_>) -> Offers {
    let own = request.own();
    let mut found = Offers::default();
    for id in account.app_ids.iter().filter(|id| !expired(id)) {
        let app_s_own = id.identifier == own[0];
        if !made_by_compote(id, request.team) {
            found.theirs += 1;
        } else if own[1..].contains(&id.identifier) {
            // The usual one of an extension of this very app.
        } else if !app_s_own && used(&id.identifier, request.installed().unwrap_or_default(), "") {
            found.used += 1;
        } else {
            let names = assign(&id.identifier, account, request);
            if names.iter().all(|name| find(account, name).is_some()) {
                found.offers.push(Offer { names });
            } else {
                found.incomplete += 1;
            }
        }
    }
    found.offers.sort_by(|a, b| a.names.cmp(&b.names));
    found
}

impl Offers {
    /// The numbered list, with what each would change for the app.
    pub fn describe(&self, account: &ListAppIdsResponse, request: &Request<'_>) -> String {
        let mut lines = Vec::new();
        for (index, offer) in self.offers.iter().enumerate() {
            let app = find(account, &offer.names[0]);
            let expiry = app
                .and_then(|id| id.expiration_date)
                .map_or_else(String::new, |date| {
                    format!(" (expires {})", limits::day(date.into()))
                });
            lines.push(format!(
                "  [{}] {}{expiry}",
                index + 1,
                short(&offer.names[0])
            ));
            for (bundle, name) in request.bundles.iter().zip(&offer.names).skip(1) {
                let kind = match bundle.path.strip_prefix("Watch/") {
                    Some(app) if app.ends_with(".app") => "watch app",
                    _ => "extension",
                };
                lines.push(format!(
                    "      its {kind} {} as {}",
                    short(&bundle.original),
                    short(name)
                ));
            }
            for (bundle, name) in request.bundles.iter().zip(&offer.names) {
                if let Some(id) = find(account, name) {
                    lines.extend(capabilities(id, bundle).map(|text| format!("      {text}")));
                }
            }
        }
        let mut left_out = Vec::new();
        for (count, why) in [
            (self.used, "used by apps on this device"),
            (
                self.incomplete,
                "with no App IDs under them for this app's extensions or watch app",
            ),
            (
                self.theirs,
                "that compote can't tell it made, so taken for yours",
            ),
        ] {
            if count > 0 {
                left_out.push(format!("{count} {why}"));
            }
        }
        if !left_out.is_empty() {
            lines.push(format!("  Not offered: {}.", left_out.join("; ")));
        }
        if request.installed().is_none() {
            lines.push(
                "  No device was looked at: one of these may belong to an app on yours.".into(),
            );
        }
        lines.join("\n")
    }
}

/// Entitlements every development profile grants: no capability of the App ID.
const BASE: [&str; 4] = [
    "application-identifier",
    "com.apple.developer.team-identifier",
    "get-task-allow",
    "keychain-access-groups",
];

/// Apple's codes of an App ID's capabilities, for the entitlements that need them.
const FEATURES: [(&str, &str); 15] = [
    ("com.apple.security.application-groups", "APG3427HIY"),
    ("aps-environment", "push"),
    ("com.apple.developer.associated-domains", "SKC3T5S89Y"),
    ("com.apple.developer.game-center", "gameCenter"),
    ("com.apple.developer.healthkit", "HK421J6T7P"),
    ("com.apple.developer.homekit", "homeKit"),
    ("com.apple.developer.icloud-services", "iCloud"),
    ("com.apple.developer.in-app-payments", "OM633U5T5G"),
    (
        "com.apple.developer.networking.HotspotConfiguration",
        "HSC639VEI8",
    ),
    ("com.apple.developer.networking.multipath", "MP49FN762P"),
    (
        "com.apple.developer.networking.networkextension",
        "NWEXT04537",
    ),
    ("com.apple.developer.networking.vpn.api", "V66P55NK2I"),
    (
        "com.apple.developer.nfc.readersession.formats",
        "NFCTRMAY17",
    ),
    ("com.apple.developer.siri", "SI015DKUHP"),
    (
        "com.apple.external-accessory.wireless-configuration",
        "WC421J6T7P",
    ),
];

/// Says which capabilities that `bundle` asks for this App ID lacks, or may lack.
fn capabilities(id: &AppId, bundle: &Bundle) -> Option<String> {
    let (mut lacks, mut unknown) = (Vec::new(), Vec::new());
    for key in bundle
        .entitlements
        .keys()
        .filter(|k| !BASE.contains(&k.as_str()))
    {
        let feature = FEATURES
            .iter()
            .find(|(entitlement, _)| entitlement == key)
            .and_then(|(_, code)| id.features.get(code));
        match feature {
            Some(value) if enabled(value) => {}
            Some(_) => lacks.push(key.as_str()),
            None => unknown.push(key.as_str()),
        }
    }
    let mut text = Vec::new();
    if !lacks.is_empty() {
        text.push(format!("lacks {}", lacks.join(", ")));
    }
    if !unknown.is_empty() {
        text.push(format!(
            "Apple's list doesn't say if it has {}",
            unknown.join(", ")
        ));
    }
    (!text.is_empty()).then(|| format!("{}: {}", short(&id.identifier), text.join("; ")))
}

fn enabled(value: &Value) -> bool {
    match value {
        Value::Boolean(on) => *on,
        Value::Integer(n) => n.as_signed() != Some(0),
        Value::String(text) => !matches!(text.to_lowercase().as_str(), "" | "off" | "false" | "0"),
        _ => true,
    }
}

/// The entitlements to sign a bundle with under an App ID made for another app: of what its
/// profile grants, only what the bundle asks for. Gives them with those the profile lacks.
pub fn fit(granted: Dictionary, wanted: &Dictionary) -> (Dictionary, Vec<String>) {
    let mut kept = Dictionary::new();
    let mut lacks = Vec::new();
    for (key, value) in &granted {
        if BASE.contains(&key.as_str()) {
            kept.insert(key.clone(), value.clone());
        }
    }
    for (key, value) in wanted.iter().filter(|(k, _)| !BASE.contains(&k.as_str())) {
        match granted.get(key) {
            Some(grant) if covers(grant, value) => {
                kept.insert(key.clone(), value.clone());
            }
            _ => lacks.push(key.clone()),
        }
    }
    (kept, lacks)
}

/// Whether a profile that grants `grant` lets an app be signed with `value`.
fn covers(grant: &Value, value: &Value) -> bool {
    let matches = |grant: &Value, value: &Value| match (grant.as_string(), value.as_string()) {
        (Some(grant), Some(value)) => match grant.strip_suffix('*') {
            Some(prefix) => value.starts_with(prefix),
            None => grant == value,
        },
        _ => grant == value,
    };
    match (grant, value) {
        (Value::Array(grants), Value::Array(values)) => values
            .iter()
            .all(|value| grants.iter().any(|grant| matches(grant, value))),
        (Value::Array(grants), value) => grants.iter().any(|grant| matches(grant, value)),
        _ => matches(grant, value),
    }
}
