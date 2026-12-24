//! What Apple allows a free account, and how compote says it.

use std::time::SystemTime;

use compote_device::apps::App;
use isideload::dev::developer_session::ListAppIdsResponse;

use super::{Request, short};

/// Apple's code for "Your maximum App ID limit has been reached".
pub const APP_ID_LIMIT: i64 = 9120;
/// Apps a free account may have on a device.
const FREE_APPS: usize = 3;
/// App IDs a free account may make in 7 days.
const FREE_APP_IDS: u64 = 10;

/// How the watch app of a free account gets on the watch: watchOS 10.6.2 refused one that came
/// through the iPhone (TASK-2cfa) and took it from its developer service (TASK-9edf).
pub const FREE_WATCH_APPS: &str = "This account looks like a free one. watchOS refuses its watch apps when they come through the iPhone, so compote dev and compote install put them on the watch themselves: the first time, the watch asks whether to trust compote.";

/// Whether the account is a free one: only its count of App IDs tells.
pub fn free(account: &ListAppIdsResponse) -> bool {
    account.max_quantity.is_some_and(|max| max <= FREE_APP_IDS)
}

/// Whether Apple's count says there is room for some of the `needed` new App IDs and not for
/// all. With no room at all, or no count, Apple's answer to the first one tells, and registers
/// nothing if it is a refusal.
pub fn short_of(account: &ListAppIdsResponse, needed: usize) -> bool {
    match (account.max_quantity, account.available_quantity) {
        (Some(_), Some(left)) if left > 0 => (left as u64) < needed as u64,
        _ => false,
    }
}

/// Says that the account can't make the App IDs `missing`, `made` others having just been made.
pub fn app_ids(account: &ListAppIdsResponse, missing: &[String], made: usize) -> String {
    let names: Vec<&str> = missing.iter().map(|id| short(id)).collect();
    let mut text = match account.available_quantity {
        Some(left) if left > 0 && account.max_quantity.is_some() => format!(
            "Apple lets this account make only {left} more App ID{} for now, and this app needs {} new ones: {}. None was registered.",
            plural(left as usize),
            missing.len(),
            names.join(", ")
        ),
        _ => format!(
            "Apple refuses a new App ID (error {APP_ID_LIMIT}): the account is at its limit, {FREE_APP_IDS} in 7 days for a free one. This app still needs {}: {}.",
            missing.len(),
            names.join(", ")
        ),
    };
    if made > 0 {
        text.push_str(&format!(
            " {made} other{} of this app had just been registered and will be used next time.",
            plural(made)
        ));
    }
    let left = account.available_quantity.unwrap_or(0).max(0) as usize;
    match next(account, missing.len().saturating_sub(left)) {
        Some(date) => text.push_str(&format!(
            "\nBy the expiry dates Apple gives, there should be room again from {date}."
        )),
        None => text.push_str("\nApple doesn't say when there will be room again."),
    }
    text
}

/// When `count` of the App IDs will have expired, as Apple dates them.
fn next(account: &ListAppIdsResponse, count: usize) -> Option<String> {
    let mut dates: Vec<SystemTime> = account
        .app_ids
        .iter()
        .filter_map(|id| id.expiration_date.map(SystemTime::from))
        .filter(|date| *date > SystemTime::now())
        .collect();
    dates.sort();
    dates.get(count.max(1) - 1).map(|date| day(*date))
}

/// A date in local time.
pub fn day(date: SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(date)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

pub fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// The apps compote signed for `team` that are on the device, `except` one.
fn signed_here<'a>(installed: &'a [App], team: &str, except: &str) -> Vec<&'a str> {
    let prefix = crate::auth::registered_identifier("", team);
    installed
        .iter()
        .map(|app| app.bundle_id.as_str())
        .filter(|id| id.starts_with(&prefix) && *id != except)
        .collect()
}

/// Says that the device already has the apps a free account may have on it, when installing
/// `target` would add one. A watch app doesn't count.
pub fn device_full(
    account: &ListAppIdsResponse,
    request: &Request<'_>,
    target: &str,
) -> Option<String> {
    let installed = request.installed()?;
    if !free(account) || installed.iter().any(|app| app.bundle_id == target) {
        return None;
    }
    let ours = signed_here(installed, request.team, target);
    (ours.len() >= FREE_APPS).then(|| too_many_apps(&ours))
}

fn too_many_apps(ours: &[&str]) -> String {
    let mut text = format!(
        "A free Apple account may have {FREE_APPS} apps on a device, and iOS refuses one more. Extensions don't count, apps signed by other tools do."
    );
    if ours.is_empty() {
        text.push_str(" Delete one from the device first.");
        return text;
    }
    text.push_str("\nSigned by compote on this device; removing one deletes its data:");
    for id in ours {
        text.push_str(&format!("\n  compote uninstall {}", short(id)));
    }
    text
}

/// What to say instead of the device's `error` when it refuses an app past the limit.
pub fn explain_install(error: &str, installed: Option<&[App]>, team: &str) -> Option<String> {
    let error = error.to_lowercase();
    let refused = [
        "0xe8008021",
        "maximum number of apps for free",
        "maximum number of installed apps using a free",
    ];
    refused
        .iter()
        .any(|text| error.contains(text))
        .then(|| too_many_apps(&signed_here(installed.unwrap_or_default(), team, "")))
}
