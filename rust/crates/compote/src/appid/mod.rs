//! The App IDs an app is signed under, one per bundle (the app and each of its extensions).
//!
//! A free Apple account may make 10 App IDs in 7 days and have 3 apps on a device. The whole
//! need of the app is worked out before the first App ID is registered, so that an app with an
//! extension doesn't use up the last one and then fail.

pub mod limits;
#[cfg(test)]
mod tests;

use std::fmt;
use std::io::{IsTerminal, Write};
use std::path::Path;

use anyhow::Result;
use compote_device::apps::App;
use isideload::dev::developer_session::{AppId, ListAppIdsResponse};

use crate::auth;

/// What compote asks Apple about App IDs. A fake answers in the tests.
pub trait Apple {
    async fn list(&mut self) -> Result<ListAppIdsResponse>;
    async fn add(&mut self, name: &str, identifier: &str) -> Result<Added>;
}

/// Apple's answer to a new App ID.
pub enum Added {
    Made(AppId),
    /// Error 9120: no more App IDs for now.
    LimitReached,
}

/// Whoever runs compote, when there is a terminal to ask on.
pub trait Person {
    fn present(&self) -> bool;
    fn say(&mut self, text: &str);
    fn ask(&mut self, question: &str) -> Result<String>;
}

pub struct Terminal;

impl Person for Terminal {
    fn present(&self) -> bool {
        // The questions are on stderr: with either one redirected, nobody would see or answer.
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
    }

    fn say(&mut self, text: &str) {
        eprintln!("{text}");
    }

    fn ask(&mut self, question: &str) -> Result<String> {
        eprint!("{question}");
        std::io::stderr().flush()?;
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        Ok(line.trim().to_owned())
    }
}

/// compote stopped for the user to decide: trying again by itself would not help.
#[derive(Debug)]
pub struct Refused(pub String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// One bundle of the app that needs an App ID.
#[derive(Debug, Clone)]
pub struct Bundle {
    /// Path relative to the app, `""` for the app itself.
    pub path: String,
    /// The bundle ID in its Info.plist.
    pub original: String,
}

/// The bundles of `app` that need an App ID, the app first.
pub fn bundles(app: &Path) -> Result<Vec<Bundle>> {
    let mut paths = vec![String::new()];
    paths.extend(compote_sign::nested_bundles(app)?);
    paths
        .into_iter()
        // Frameworks are signed with the app's identity and need no App ID.
        .filter(|path| !path.ends_with(".framework"))
        .map(|path| {
            let dir = if path.is_empty() {
                app.to_owned()
            } else {
                app.join(&path)
            };
            Ok(Bundle {
                original: crate::devsign::bundle_id(&dir)?,
                path,
            })
        })
        .collect()
}

/// The device the app is signed for.
pub struct Destination {
    pub udid: String,
    pub name: String,
    /// The apps on it, when compote has reached it.
    pub installed: Option<Vec<App>>,
}

/// An identifier as users know it, without compote's `XTL-<team>.`: messages end up in issues,
/// where the team ID has no place.
pub fn short(identifier: &str) -> &str {
    match identifier.strip_prefix("XTL-") {
        Some(rest) => rest.split_once('.').map_or(rest, |(_, bundle)| bundle),
        None => identifier,
    }
}

/// What is being signed, and for whom.
pub struct Request<'a> {
    pub team: &'a str,
    /// The app first.
    pub bundles: &'a [Bundle],
    pub destination: Option<&'a Destination>,
}

impl Request<'_> {
    fn installed(&self) -> Option<&[App]> {
        self.destination.and_then(|d| d.installed.as_deref())
    }

    /// The App IDs of the app's own bundle IDs.
    fn own(&self) -> Vec<String> {
        self.bundles
            .iter()
            .map(|b| auth::registered_identifier(&b.original, self.team))
            .collect()
    }
}

fn find<'a>(account: &'a ListAppIdsResponse, identifier: &str) -> Option<&'a AppId> {
    account
        .app_ids
        .iter()
        .find(|id| id.identifier == identifier)
}

fn missing(account: &ListAppIdsResponse, names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|name| find(account, name).is_none())
        .cloned()
        .collect()
}

/// The App ID of each bundle, in their order, registered if needed.
pub async fn place(
    apple: &mut impl Apple,
    person: &mut impl Person,
    request: &Request<'_>,
) -> Result<Vec<AppId>> {
    let mut account = apple.list().await?;
    let names = request.own();
    if let Some(limit) = register(apple, person, request, &mut account, &names).await? {
        return Err(Refused(limit).into());
    }
    Ok(resolved(&account, &names))
}

fn resolved(account: &ListAppIdsResponse, names: &[String]) -> Vec<AppId> {
    names
        .iter()
        .map(|name| find(account, name).expect("registered above").clone())
        .collect()
}

/// Registers those of `names` the account lacks. Gives what to tell the user when the account's
/// limit leaves no room for all of them; none is registered when Apple's count says so already.
async fn register(
    apple: &mut impl Apple,
    person: &mut impl Person,
    request: &Request<'_>,
    account: &mut ListAppIdsResponse,
    names: &[String],
) -> Result<Option<String>> {
    let missing = missing(account, names);
    if let Some(full) = limits::device_full(account, request, &names[0]) {
        // With nothing to register, the device's own refusal costs nothing.
        if missing.is_empty() {
            person.say(&full);
        } else {
            confirm_full(person, &full, missing.len())?;
        }
    }
    if limits::short_of(account, missing.len()) {
        return Ok(Some(limits::app_ids(account, &missing, 0)));
    }
    for (made, identifier) in missing.iter().enumerate() {
        match apple
            .add(&auth::app_id_name(short(identifier)), identifier)
            .await?
        {
            Added::Made(mut id) => {
                // Found again by the identifier asked for.
                id.identifier.clone_from(identifier);
                account.app_ids.push(id);
                account.available_quantity = account.available_quantity.map(|n| n - 1);
            }
            Added::LimitReached => {
                return Ok(Some(limits::app_ids(account, &missing[made..], made)));
            }
        }
    }
    Ok(None)
}

/// The device would refuse the app: asks before App IDs are spent on it.
fn confirm_full(person: &mut impl Person, full: &str, new: usize) -> Result<()> {
    let cost = format!("Signing this app would also use {new} of the account's new App IDs.");
    if !person.present() {
        return Err(Refused(format!("{full}\n{cost} Nothing was registered.")).into());
    }
    let answer = person.ask(&format!("{full}\n{cost} Go on anyway? [y/N] "))?;
    if !yes(&answer) {
        return Err(Refused("Not confirmed: nothing was registered.".into()).into());
    }
    Ok(())
}

fn yes(answer: &str) -> bool {
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}
