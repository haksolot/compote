//! The App IDs an app is signed under, one per bundle (the app, each of its extensions and its watch app).
//!
//! A free Apple account may make 10 App IDs in 7 days and have 3 apps on a device. The whole
//! need of the app is worked out before the first App ID is registered, so that an app with an
//! extension doesn't use up the last one and then fail.

pub mod cli;
pub mod limits;
pub mod offer;
pub mod store;
#[cfg(test)]
pub mod tests;

use std::fmt;
use std::io::{IsTerminal, Write};
use std::path::Path;

use anyhow::Result;
use compote_device::{apps::App, text::printable, watches::Watch};
use isideload::dev::developer_session::{AppId, ListAppIdsResponse};

use crate::auth;
use cli::{AppIdArgs, OWN};
use store::Choices;

/// What compote asks Apple about App IDs. A fake answers in the tests.
pub trait Apple {
    async fn list(&mut self) -> Result<ListAppIdsResponse>;
    async fn add(&mut self, name: &str, identifier: &str) -> Result<Added>;
    /// The UDIDs of the team's registered devices.
    async fn devices(&mut self) -> Result<Vec<String>>;
    /// Registers a device, if it is not already.
    async fn register(&mut self, udid: &str, name: &str) -> Result<()>;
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
    /// What it is signed with when built: what the project asks for.
    pub entitlements: plist::Dictionary,
}

impl Bundle {
    /// Whether it goes on the watch: the watch app, or an extension in it.
    pub fn for_watch(&self) -> bool {
        self.path.starts_with("Watch/")
    }
}

/// Whether one of the bundles is for the watch.
pub fn has_watch(bundles: &[Bundle]) -> bool {
    bundles.iter().any(Bundle::for_watch)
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
                // An app that isn't signed, or not readably, asks for none.
                entitlements: compote_sign::read_entitlements(&dir)
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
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
    /// The Apple Watches its watch app is for, those paired with the device. `None` when they
    /// are not known: looked for only when the app has a watch app.
    pub watches: Option<Vec<Watch>>,
}

impl Destination {
    pub fn watches(&self) -> &[Watch] {
        self.watches.as_deref().unwrap_or_default()
    }

    /// The UDIDs of the device and its watches.
    pub fn udids(&self) -> Vec<&str> {
        let watches = self.watches().iter().map(|watch| watch.udid.as_str());
        std::iter::once(self.udid.as_str()).chain(watches).collect()
    }
}

/// The name a watch is shown and registered under.
pub fn watch_name(watch: &Watch) -> &str {
    watch.name.as_deref().unwrap_or("Apple Watch")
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
    pub args: &'a AppIdArgs,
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

/// Registers the devices the app is signed for. With a watch app, says first all that signing
/// would register: a watch app takes an App ID of its own, and a watch a place among the
/// account's devices.
pub async fn register_devices(
    apple: &mut impl Apple,
    person: &mut impl Person,
    choices: &Choices,
    request: &Request<'_>,
) -> Result<()> {
    if has_watch(request.bundles) {
        let account = apple.list().await?;
        let devices = apple.devices().await?;
        let names = match request.args.app_id.as_deref() {
            None => usual(&account, choices, request),
            Some(OWN) => request.own(),
            Some(wanted) => named(wanted, &account, request)?,
        };
        let mut lines = watch_lines(&account, &devices, request);
        lines.extend(app_id_lines(&account, &names));
        lines.push(quota(&account));
        person.say(&lines.join("\n"));
    }
    let Some(device) = request.destination else {
        return Ok(());
    };
    person.say(&format!("Registering the device {}...", device.name));
    apple.register(&device.udid, &device.name).await?;
    for watch in device.watches() {
        let name = watch_name(watch);
        person.say(&format!(
            "Registering the Apple Watch {}...",
            printable(name)
        ));
        apple.register(&watch.udid, name).await?;
    }
    Ok(())
}

/// What a watch app needs of the account beside its App ID, with the devices it has.
pub fn watch_lines(
    account: &ListAppIdsResponse,
    devices: &[String],
    request: &Request<'_>,
) -> Vec<String> {
    let mut lines =
        vec!["This app has an Apple Watch app. Signing it needs, in your account:".into()];
    let state = |udid: &str| match devices.iter().any(|d| d.eq_ignore_ascii_case(udid)) {
        true => "registered already",
        false => "would be registered",
    };
    match request.destination {
        Some(device) => {
            lines.push(format!(
                "  the device {}: {}",
                printable(&device.name),
                state(&device.udid)
            ));
            for watch in device.watches() {
                lines.push(format!(
                    "  the Apple Watch {}: {}",
                    printable(watch_name(watch)),
                    state(&watch.udid)
                ));
            }
            if device.watches().is_empty() {
                lines.push(
                    "  no Apple Watch: none is paired with this device, so the watch app will go nowhere".into(),
                );
            }
        }
        None => lines.push(
            "  the device and its Apple Watch: only those registered already will take the app"
                .into(),
        ),
    }
    if limits::free(account) {
        lines.push(limits::FREE_WATCH_APPS.into());
    }
    lines
}

/// The App IDs `names`, and which would be new.
fn app_id_lines(account: &ListAppIdsResponse, names: &[String]) -> Vec<String> {
    let state = |name: &String| match find(account, name) {
        Some(_) => "registered already",
        None => "would be new",
    };
    names
        .iter()
        .map(|name| format!("  {}: {}", short(name), state(name)))
        .collect()
}

/// How many App IDs the account has, and how many more it can make.
fn quota(account: &ListAppIdsResponse) -> String {
    match (account.available_quantity, account.max_quantity) {
        (Some(left), Some(max)) => format!(
            "The account has {} App IDs. By Apple's count it can make {} more, of {max}.",
            account.app_ids.len(),
            left.max(0)
        ),
        _ => format!(
            "The account has {} App IDs. Apple doesn't say how many more it can make.",
            account.app_ids.len()
        ),
    }
}

/// The App IDs an app is signed under.
#[derive(Debug)]
pub struct Placement {
    /// In the order of the bundles.
    pub ids: Vec<AppId>,
    /// Whether they were made for another app.
    pub reused: bool,
    /// Whether the account looks like a free one.
    pub free: bool,
}

/// The App ID of each bundle, registered if needed. When the account can't make those it
/// lacks, the user may choose one that compote made before; compote never chooses.
pub async fn place(
    apple: &mut impl Apple,
    person: &mut impl Person,
    choices: &mut Choices,
    request: &Request<'_>,
) -> Result<Placement> {
    let mut account = apple.list().await?;
    let own = request.own();
    let chosen = match request.args.app_id.as_deref() {
        None | Some(OWN) => None,
        Some(wanted) => Some(named(wanted, &account, request)?),
    };
    let app = short(&own[0]);
    let mut names = match &chosen {
        Some(names) => names.clone(),
        None if request.args.app_id.is_some() => own.clone(),
        None => usual(&account, choices, request),
    };
    if chosen.is_some() && names != own && request.installed().is_none() {
        person.say(&format!(
            "compote hasn't looked at a device. {OTHER_DEVICES}"
        ));
    }
    if chosen.is_none() && names != own {
        person.say(&format!(
            "Signing {app} under the App ID {}, as you chose (compote app-id forget {app} undoes it).",
            short(&names[0])
        ));
    }
    let mut remember = request.args.remember_app_id;
    confirm_replacing(person, choices, request, &names[0])?;
    if let Some(limit) = register(apple, person, request, &mut account, &names).await? {
        if chosen.is_some() {
            return Err(Refused(format!(
                "{limit}\n{} has no App ID under it for each extension and watch app of this app. See {PLAN}.",
                short(&names[0])
            ))
            .into());
        }
        names = choose(person, &account, request, &limit)?;
        let answer = person.ask(&format!(
            "Use {} for {app} this once, or each time you sign it with this account? [once/always] (once) ",
            short(&names[0])
        ))?;
        remember = matches!(answer.to_lowercase().as_str(), "a" | "always");
    }
    if remember && names == own {
        choices.forget(app)?;
    } else if remember {
        let by_bundle = request
            .bundles
            .iter()
            .map(|b| short(&b.original).to_owned());
        choices.remember(
            request.team,
            app,
            by_bundle.zip(names.iter().cloned()).collect(),
        )?;
        person.say(&format!(
            "Remembered in {}, outside the project. compote app-id forget {app} undoes it.",
            choices.path().display()
        ));
    }
    let reused = names != own;
    if names[0] != own[0] {
        choices.reuse(&names[0])?;
    }
    Ok(Placement {
        ids: resolved(&account, &names),
        reused,
        free: limits::free(&account),
    })
}

/// Asks before the app takes the place of another one on the device. Updating the app that is
/// there needs no question: compote knows it as its own bundle ID, or as the last one it
/// installed there under an App ID it reused.
fn confirm_replacing(
    person: &mut impl Person,
    choices: &Choices,
    request: &Request<'_>,
    identifier: &str,
) -> Result<()> {
    let own = &request.own()[0];
    let app = short(own);
    let Some(device) = request.destination else {
        return Ok(());
    };
    let there = request
        .installed()
        .and_then(|apps| apps.iter().find(|a| a.bundle_id == identifier));
    let Some(there) = there else {
        return Ok(());
    };
    let occupant = choices.occupant(&device.udid, identifier);
    if occupant == Some(app)
        || (occupant.is_none() && identifier == own && !choices.reused(identifier))
    {
        return Ok(());
    }
    let who = match (occupant, &there.executable) {
        (Some(occupant), _) => format!("compote installed {occupant} there"),
        (None, Some(executable)) => format!("its executable is {executable}"),
        (None, None) => "compote doesn't know which".into(),
    };
    let text = format!(
        "An app is on the device under the App ID {} already ({who}). Installing {app} replaces it and destroys its data. {OTHER_DEVICES}",
        short(identifier)
    );
    if request.args.replace_app {
        person.say(&text);
        return Ok(());
    }
    if !person.present() {
        return Err(Refused(format!(
            "{text}\nThere is no terminal to ask on: pass --replace-app if that is what you want."
        ))
        .into());
    }
    match yes(&person.ask(&format!("{text}\nReplace it? [y/N] "))?) {
        true => Ok(()),
        false => {
            Err(Refused("Not confirmed: the app on the device was left as it is.".into()).into())
        }
    }
}

/// What errors must not show, as they get pasted in issues, and what stands for it.
pub struct Private(Vec<(String, &'static str)>);

impl Private {
    pub fn new(token: &auth::XcodeToken, udids: &[&str]) -> Self {
        Self::of(&token.team_id, &token.apple_id, udids)
    }

    pub fn of(team: &str, apple_id: &str, udids: &[&str]) -> Self {
        let mut hidden = vec![
            (auth::registered_identifier("", team), ""),
            (team.to_owned(), "<team>"),
            (apple_id.to_owned(), "<Apple ID>"),
        ];
        hidden.extend(udids.iter().map(|udid| ((*udid).to_owned(), "<udid>")));
        hidden.retain(|(secret, _)| !secret.is_empty());
        Self(hidden)
    }

    /// `error` without them. One that has none is left as it is, for whoever looks at its type.
    pub fn hide(&self, error: anyhow::Error) -> anyhow::Error {
        let full = format!("{error:#}");
        let mut text = full.clone();
        for (secret, stands) in &self.0 {
            text = text.replace(secret, stands);
        }
        match text == full {
            true => error,
            false => anyhow::anyhow!(text),
        }
    }
}

const PLAN: &str = "compote app-id plan <app>";

const OTHER_DEVICES: &str = "Other devices may still have an app under that App ID: installing this one there would replace it, with its data.";

/// The identifiers an app is signed under when nothing else is asked: those the user chose for
/// it, else its own.
fn usual(account: &ListAppIdsResponse, choices: &Choices, request: &Request<'_>) -> Vec<String> {
    let own = request.own();
    let Some(chosen) = choices.remembered(request.team, short(&own[0])) else {
        return own;
    };
    let Some(base) = chosen.get(short(&own[0])) else {
        return own;
    };
    let assigned = offer::assign(base, account, request);
    let bundles = request.bundles.iter().zip(assigned);
    bundles
        .map(|(bundle, name)| chosen.get(short(&bundle.original)).cloned().unwrap_or(name))
        .collect()
}

/// The identifiers under the App ID given with `--app-id`.
fn named(wanted: &str, account: &ListAppIdsResponse, request: &Request<'_>) -> Result<Vec<String>> {
    let base = auth::registered_identifier(wanted, request.team);
    let usable = find(account, &base)
        .is_some_and(|id| offer::made_by_compote(id, request.team) && !offer::expired(id));
    if !usable && base != request.own()[0] {
        return Err(Refused(format!(
            "This account has no App ID {} that compote made and that can still be used. {PLAN} lists them.",
            short(wanted)
        ))
        .into());
    }
    Ok(offer::assign(&base, account, request))
}

/// Has the user choose among the App IDs compote made, after saying why with `limit`.
fn choose(
    person: &mut impl Person,
    account: &ListAppIdsResponse,
    request: &Request<'_>,
    limit: &str,
) -> Result<Vec<String>> {
    let found = offer::offers(account, request);
    let list = found.describe(account, request);
    if found.offers.is_empty() {
        return Err(Refused(format!(
            "{limit}\ncompote made no App ID before that this app could use instead.\n{list}"
        ))
        .into());
    }
    let text = format!(
        "{limit}\nThe app can be signed under an App ID that compote made before for another app. The project keeps its own bundle ID.\n{list}\n{OTHER_DEVICES}"
    );
    if !person.present() {
        return Err(Refused(format!(
            "{text}\nThere is no terminal to choose on: pass --app-id <App ID>, one of the list."
        ))
        .into());
    }
    let answer = person.ask(&format!(
        "{text}\nNumber of the App ID to use (empty to cancel): "
    ))?;
    answer
        .parse::<usize>()
        .ok()
        .and_then(|number| found.offers.get(number.checked_sub(1)?))
        .map(|offer| offer.names.clone())
        .ok_or_else(|| Refused("No App ID was chosen: nothing was signed.".into()).into())
}

/// What signing the app would do, from what Apple and the device say. Changes nothing.
pub fn plan(account: &ListAppIdsResponse, choices: &Choices, request: &Request<'_>) -> String {
    let own = usual(account, choices, request);
    let missing = missing(account, &own);
    let mut lines = vec![format!(
        "This app needs {} App ID{}:",
        own.len(),
        limits::plural(own.len())
    )];
    if own != request.own() {
        lines[0].push_str(" You chose them; compote app-id forget goes back to its own.");
    }
    lines.extend(app_id_lines(account, &own));
    lines.push(quota(account));
    if let Some(full) = limits::device_full(account, request, &own[0]) {
        lines.push(full);
    }
    let left = account
        .available_quantity
        .filter(|_| account.max_quantity.is_some());
    lines.push(match left {
        _ if missing.is_empty() => "Signing it would register nothing.".into(),
        Some(left) if left < missing.len() as i64 => format!(
            "Signing it would stop at the limit, with: {}",
            limits::app_ids(account, &missing, 0)
        ),
        Some(_) => format!("Signing it would register {}.", missing.len()),
        None => format!(
            "Signing it would try to register {}; only Apple's answer then says if there is room.",
            missing.len()
        ),
    });
    let found = offer::offers(account, request);
    lines.push(match found.offers.len() {
        0 => "compote made no App ID before that it could offer instead.".into(),
        _ => "App IDs that compote made and could offer instead, with --app-id <App ID>:".into(),
    });
    lines.push(found.describe(account, request));
    lines.push("Nothing was changed.".into());
    lines.retain(|line| !line.is_empty());
    lines.join("\n")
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
