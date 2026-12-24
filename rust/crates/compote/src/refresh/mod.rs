//! `compote refresh`: signs again and reinstalls the apps compote installed whose profile ends
//! soon, from the copy kept when they were installed (see [`store`]). A free account's profiles
//! last 7 days, after which iOS no longer opens the app.
//!
//! It is made to run unattended: it asks nothing, never logs in, registers no App ID, and
//! connects to no device other than those it installed an app on. The device is read before
//! Apple is called, so that an absent device or a removed app costs no request.

mod live;
pub mod store;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use clap::Args;
use compote_device::{apps::App, text::printable, watch_app::Interrupted};
use compote_sign::BundleSigning;
use isideload::dev::developer_session::AppId;

use crate::appid::{self, Private, limits, offer, short};
use crate::auth;
use store::{Installed, OnWatch, Store};

#[derive(Args)]
pub struct RefreshArgs {
    /// Only these apps, by bundle ID or executable name. All of them by default.
    apps: Vec<String>,
    /// Refresh the apps whose signature ends within this many days
    #[arg(long, value_name = "days", default_value_t = 1)]
    within: u32,
    /// Say what would be done: reads the devices, changes nothing on them, doesn't call Apple
    #[arg(long)]
    dry_run: bool,
}

/// How a run ended, which its exit code says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// Every app that was due is refreshed, or none was.
    Done,
    /// An app that was due could not be refreshed.
    Incomplete,
    /// The saved login no longer works.
    LogIn,
}

impl From<Outcome> for ExitCode {
    fn from(outcome: Outcome) -> Self {
        match outcome {
            Outcome::Done => ExitCode::SUCCESS,
            Outcome::Incomplete => ExitCode::FAILURE,
            // 2 is clap's, for wrong options.
            Outcome::LogIn => ExitCode::from(3),
        }
    }
}

/// Why Apple's side of a refresh stopped.
enum Stop {
    /// Only the user can go on, by logging in.
    LogIn(String),
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for Stop {
    fn from(error: anyhow::Error) -> Self {
        Stop::Failed(error)
    }
}

/// A provisioning profile, freshly downloaded.
struct Profile {
    data: Vec<u8>,
    ends: i64,
    /// The devices it is for. None when it is for any.
    devices: Option<Vec<String>>,
    entitlements: plist::Dictionary,
}

/// What a refresh needs from Apple. A fake answers in the tests.
trait Apple {
    /// The team of the saved login, from this computer's files only.
    fn team(&mut self) -> Result<String, Stop>;
    /// Opens the session and gets the certificate, once a run. Gives the account's App IDs.
    fn open(&mut self) -> Result<Vec<AppId>, Stop>;
    fn profile(&mut self, id: &AppId) -> Result<Profile, Stop>;
    /// Signs `app` in place with the certificate.
    fn sign(&mut self, app: &Path, plan: &BTreeMap<String, BundleSigning>) -> Result<()>;
}

/// The devices, reached by UDID, one at a time.
trait Devices {
    fn apps(&mut self, udid: &str) -> Result<Vec<App>>;
    /// Installs over the app that is there, which keeps its data.
    fn install(&mut self, udid: &str, app: &Path) -> Result<()>;
    /// Whether the Apple Watch paired with the iPhone `udid` has the app `identifier`.
    fn watch_has(&mut self, udid: &str, identifier: &str) -> Result<bool>;
    /// Installs the watch app at `app` on the watch paired with the iPhone `udid`.
    fn install_on_watch(&mut self, udid: &str, app: &Path) -> Result<()>;
}

/// What of an app is due.
#[derive(Clone, Copy)]
struct Due {
    device: bool,
    /// The copy that compote put on the Apple Watch. With the device's, always: the iPhone may
    /// remove it from the watch when its own app is updated.
    watch: bool,
}

impl Due {
    fn of(app: &Installed, limit: i64) -> Self {
        let device = app.ends <= limit;
        let watch = app
            .on_watch
            .is_some_and(|w| device || w.owed || w.ends <= limit);
        Due { device, watch }
    }
}

pub fn run(args: RefreshArgs) -> Result<ExitCode> {
    let config = crate::paths::config_directory()?;
    let store = Store::new(&config);
    let lock = store::lock_file(&config, "refresh.lock")?;
    if lock.try_lock().is_err() {
        bail!("Another compote refresh is running.");
    }
    let outcome = Refresh {
        args: &args,
        now: seconds(SystemTime::now()),
        store: &store,
        apple: live::Account::new(&config),
        devices: live::Phones::new()?,
        out: std::io::stdout(),
    }
    .run()?;
    Ok(outcome.into())
}

struct Refresh<'a, A, D, W> {
    args: &'a RefreshArgs,
    now: i64,
    store: &'a Store,
    apple: A,
    devices: D,
    out: W,
}

impl<A: Apple, D: Devices, W: Write> Refresh<'_, A, D, W> {
    fn run(&mut self) -> Result<Outcome> {
        let all = self.store.all()?;
        let mut apps = chosen(&all, &self.args.apps)?;
        if apps.is_empty() {
            writeln!(
                self.out,
                "compote remembers no app it installed. Apps installed by an older compote are \
                 not known: install them once more."
            )?;
            return Ok(Outcome::Done);
        }
        // The device's apps together, as each device is reached once.
        apps.sort_by(|a, b| (&a.device, &a.udid, a.ends).cmp(&(&b.device, &b.udid, b.ends)));
        for app in &apps {
            let ends = limits::day(time(app.ends));
            let verb = if app.ends <= self.now {
                "ended"
            } else {
                "ends"
            };
            writeln!(self.out, "{}: {verb} {ends}", name(app))?;
            if let Some(watch) = app.on_watch.filter(|w| w.ends != app.ends) {
                writeln!(
                    self.out,
                    "{}: its copy on the Apple Watch ends {}",
                    name(app),
                    limits::day(time(watch.ends))
                )?;
            }
        }
        let limit = self.now + i64::from(self.args.within) * 86_400;
        apps.retain(|app| {
            let due = Due::of(app, limit);
            due.device || due.watch
        });
        if apps.is_empty() {
            writeln!(self.out, "Nothing to refresh.")?;
            return Ok(Outcome::Done);
        }

        let team = match self.apple.team() {
            Ok(team) => team,
            Err(stop) => return self.stopped(stop),
        };
        let mut account = None;
        let mut complete = true;
        for apps in apps.chunk_by_mut(|a, b| a.udid == b.udid) {
            let udid = &apps[0].udid.clone();
            let device = printable(&apps[0].device);
            let on_device = match self.devices.apps(udid) {
                Ok(on_device) => on_device,
                Err(error) if error.is::<Interrupted>() => return Err(error),
                Err(error) => {
                    let error = private(&apps[0]).hide(error);
                    writeln!(
                        self.out,
                        "{device}: not reached, left for next time: {error:#}"
                    )?;
                    complete = false;
                    continue;
                }
            };
            self.say_unknown(&all, &apps[0], &team, &on_device)?;
            for app in apps {
                if let Some(why) = gone(app, &on_device) {
                    writeln!(self.out, "{}: {why}. It is not put back.", name(app))?;
                    if !self.args.dry_run {
                        self.store.forget(udid, &app.identifier)?;
                    }
                    continue;
                }
                if let Err(error) = self.ready(app, &team) {
                    writeln!(self.out, "{}: not refreshed: {error:#}", name(app))?;
                    complete = false;
                    continue;
                }
                let mut due = Due::of(app, limit);
                if self.args.dry_run {
                    let what = match (due.device, due.watch) {
                        (true, true) => {
                            "would be signed again and reinstalled, on the Apple Watch too"
                        }
                        (true, false) => "would be signed again and reinstalled",
                        _ => "would be signed again and reinstalled on the Apple Watch only",
                    };
                    writeln!(self.out, "{}: {what}", name(app))?;
                    continue;
                }
                if due.watch {
                    match self.on_watch(app) {
                        Ok(there) => due.watch = there,
                        Err(error) if error.is::<Interrupted>() => return Err(error),
                        // Tried again once the device is done: the watch may wake up.
                        Err(_) if due.device => {}
                        Err(error) => {
                            self.say_watch(app, error)?;
                            complete = false;
                            continue;
                        }
                    }
                    if !due.device && !due.watch {
                        continue;
                    }
                }
                if account.is_none() {
                    account = Some(match self.apple.open() {
                        Ok(ids) => ids,
                        // The other apps would fail the same way: Apple isn't asked again.
                        Err(stop) => return self.stopped(stop),
                    });
                }
                match self.refresh(app, due, account.as_deref().unwrap_or_default()) {
                    Ok(watch) => {
                        if let Err(error) = watch {
                            self.say_watch(app, error)?;
                            complete = false;
                        }
                    }
                    Err(Stop::Failed(error)) if error.is::<Interrupted>() => return Err(error),
                    Err(Stop::Failed(error)) => {
                        let error = private(app).hide(error);
                        writeln!(self.out, "{}: not refreshed: {error:#}", name(app))?;
                        complete = false;
                    }
                    Err(stop) => return self.stopped(stop),
                }
            }
        }
        if self.args.dry_run {
            writeln!(self.out, "Nothing was changed.")?;
        }
        Ok(match complete {
            true => Outcome::Done,
            false => Outcome::Incomplete,
        })
    }

    /// Whether to renew the watch app: not when it was removed on the watch.
    fn on_watch(&mut self, app: &mut Installed) -> Result<bool> {
        let bundle = app.watch_app().context("it has no watch app")?;
        if app.on_watch.is_some_and(|w| w.owed)
            || self.devices.watch_has(&app.udid, &bundle.identifier)?
        {
            return Ok(true);
        }
        writeln!(
            self.out,
            "{}: removed from the Apple Watch. It is not put back there.",
            name(app)
        )?;
        self.store.on_watch(app, None)?;
        Ok(false)
    }

    fn say_watch(&mut self, app: &Installed, error: anyhow::Error) -> Result<()> {
        let error = private(app).hide(error);
        writeln!(
            self.out,
            "{}: not refreshed on the Apple Watch, left for next time: {error:#}",
            name(app)
        )?;
        Ok(())
    }

    fn stopped(&mut self, stop: Stop) -> Result<Outcome> {
        match stop {
            Stop::LogIn(why) => {
                writeln!(
                    self.out,
                    "Stopped: {why}\nLog in with `compote auth login --force`, then run compote refresh again."
                )?;
                Ok(Outcome::LogIn)
            }
            Stop::Failed(error) => {
                writeln!(self.out, "Stopped, left for next time: {error:#}")?;
                Ok(Outcome::Incomplete)
            }
        }
    }

    /// Names the apps of the device that compote signed and has no copy of.
    fn say_unknown(
        &mut self,
        all: &[Installed],
        on: &Installed,
        team: &str,
        on_device: &[App],
    ) -> Result<()> {
        let prefix = auth::registered_identifier("", team);
        for app in on_device {
            let id = &app.bundle_id;
            let known = |a: &Installed| a.udid == on.udid && a.identifier == *id;
            if id.starts_with(&prefix) && !all.iter().any(known) {
                writeln!(
                    self.out,
                    "{} on {}: not known here (installed by an older compote, or from another \
                     computer). Install it once more from here to have it refreshed.",
                    short(id),
                    printable(&on.device)
                )?;
            }
        }
        Ok(())
    }

    /// Whether the app can be signed again from what this computer has.
    fn ready(&self, app: &Installed, team: &str) -> Result<()> {
        if app.team != team {
            bail!("it was signed with another Apple account than the one logged in");
        }
        let copy = self.store.copy(app).context(
            "the copy compote kept of it is gone. Install it once more, with compote dev or compote install",
        )?;
        let bundles = appid::bundles(&copy).unwrap_or_default();
        let same = bundles.len() == app.bundles.len()
            && bundles
                .iter()
                .zip(&app.bundles)
                .all(|(a, b)| a.path == b.path && a.original == b.identifier);
        if !same {
            bail!(
                "the copy compote kept of it was changed. Install it once more, with compote dev or compote install"
            );
        }
        Ok(())
    }

    /// Signs a copy of the app under the same App IDs and installs what is due of it. Gives how
    /// it went on the watch, once the device has it.
    fn refresh(
        &mut self,
        app: &mut Installed,
        due: Due,
        account: &[AppId],
    ) -> Result<Result<()>, Stop> {
        let kept = self.store.copy(app).context("the copy is gone")?;
        // Every App ID first: a missing one must not cost the requests for the others.
        let ids: Vec<&AppId> = app
            .bundles
            .iter()
            .map(|bundle| {
                account
                    .iter()
                    .find(|id| id.identifier == bundle.identifier)
                    .ok_or_else(|| {
                        anyhow!(
                            "the account no longer has the App ID {}, and a refresh registers none. \
                             Install the app once more to register it",
                            short(&bundle.identifier)
                        )
                    })
            })
            .collect::<Result<_>>()?;
        let wanted = appid::bundles(&kept)?;
        let mut plan = BTreeMap::new();
        let mut ends = i64::MAX;
        for ((bundle, id), wanted) in app.bundles.iter().zip(ids).zip(&wanted) {
            let profile = self.apple.profile(id)?;
            let for_device = |devices: &Vec<String>| devices.contains(&app.udid);
            if !profile.devices.as_ref().is_none_or(for_device) {
                return Err(anyhow!(
                    "Apple's profile is no longer for this device. Install the app once more to register it"
                )
                .into());
            }
            let for_watches = |devices: &Vec<String>| {
                let listed = |udid: &String| devices.iter().any(|d| d.eq_ignore_ascii_case(udid));
                !bundle.path.starts_with("Watch/") || app.watches.iter().all(listed)
            };
            if !profile.devices.as_ref().is_none_or(for_watches) {
                return Err(anyhow!(
                    "Apple's profile is no longer for its Apple Watch. Install the app once more to register it"
                )
                .into());
            }
            ends = ends.min(profile.ends);
            let entitlements = match app.reused {
                true => offer::fit(profile.entitlements, &wanted.entitlements).0,
                false => profile.entitlements,
            };
            plan.insert(
                bundle.path.clone(),
                BundleSigning {
                    bundle_id: Some(bundle.identifier.clone()),
                    profile: Some(profile.data),
                    entitlements: Some(entitlements),
                },
            );
        }
        let former = match (due.device, app.on_watch) {
            (false, Some(watch)) if watch.owed => i64::MIN,
            (false, Some(watch)) => watch.ends,
            _ => app.ends,
        };
        if ends <= former {
            return Err(anyhow!(
                "Apple gave a profile that ends {}, no later than the one it has: nothing was installed",
                limits::day(time(ends))
            )
            .into());
        }

        let staging = tempfile::tempdir().context("Could not create a temporary directory")?;
        let signed = staging.path().join(kept.file_name().unwrap_or_default());
        crate::sdk::extract::copy_tree(&kept, &signed)?;
        self.apple.sign(&signed, &plan)?;
        if self.store.get(&app.udid, &app.identifier)?.as_ref() != Some(&*app) {
            return Err(anyhow!("it was installed again meanwhile, and left as it is").into());
        }
        const NOT_NOTED: &str = "it was reinstalled, but its new end was not noted";
        let day = limits::day(time(ends));
        if due.device {
            self.devices.install(&app.udid, &signed)?;
            self.store.refreshed(app, ends).context(NOT_NOTED)?;
            writeln!(self.out, "{}: refreshed, ends {day}", name(app))
                .map_err(anyhow::Error::from)?;
        }
        let bundle = app.watch_app().filter(|_| due.watch);
        let Some(watch_app) = bundle.map(|bundle| signed.join(&bundle.path)) else {
            return Ok(Ok(()));
        };
        if let Err(error) = self.devices.install_on_watch(&app.udid, &watch_app) {
            return match error.is::<Interrupted>() {
                true => Err(error.into()),
                false => Ok(Err(error)),
            };
        }
        let renewed = OnWatch { ends, owed: false };
        self.store.on_watch(app, Some(renewed)).context(NOT_NOTED)?;
        writeln!(
            self.out,
            "{}: refreshed on the Apple Watch, ends {day}",
            name(app)
        )
        .map_err(anyhow::Error::from)?;
        Ok(Ok(()))
    }
}

/// The apps `names` designate, all of them without any.
fn chosen(all: &[Installed], names: &[String]) -> Result<Vec<Installed>> {
    let is = |app: &Installed, name: &String| {
        *name == app.app
            || *name == app.identifier
            || name == short(&app.identifier)
            || Some(name) == app.executable.as_ref()
    };
    if let Some(name) = names.iter().find(|n| !all.iter().any(|app| is(app, n))) {
        bail!(
            "compote remembers no app {name} that it installed. compote refresh --dry-run lists them."
        );
    }
    Ok(all
        .iter()
        .filter(|app| names.is_empty() || names.iter().any(|name| is(app, name)))
        .cloned()
        .collect())
}

/// Why the app compote installed is no longer on the device, if it isn't.
fn gone(app: &Installed, on_device: &[App]) -> Option<String> {
    let Some(there) = on_device.iter().find(|a| a.bundle_id == app.identifier) else {
        return Some("removed from the device".into());
    };
    match (&there.executable, &app.executable) {
        (Some(there), Some(ours)) if there != ours => {
            Some(format!("another app, {there}, took its place"))
        }
        _ => None,
    }
}

fn name(app: &Installed) -> String {
    let under = match short(&app.identifier) {
        id if id == app.app => String::new(),
        id => format!(" (as {id})"),
    };
    format!("{}{under} on {}", app.app, printable(&app.device))
}

fn private(app: &Installed) -> Private {
    let watches = app.watches.iter().map(String::as_str);
    let udids: Vec<&str> = std::iter::once(app.udid.as_str()).chain(watches).collect();
    Private::of(&app.team, "", &udids)
}

pub fn seconds(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

fn time(seconds: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds.max(0) as u64)
}
