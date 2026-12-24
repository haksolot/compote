//! Signs a built app for one device with the saved Apple ID: registers the device, gets the
//! development certificate, registers an App ID per bundle, and signs with their profiles.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use anyhow::{Context, Result, anyhow, bail};
use compote_device::text::printable;
use compote_sign::{BundleSigning, Identity};

use crate::appid::{
    self, Bundle, Destination, Private, Terminal, cli::AppIdArgs, limits, offer, store::Choices,
};
use crate::auth::{self, Developer};
use crate::refresh::store::{Installed, OnWatch, SignedBundle, Store};
use compote_device::watches::Watch;

/// The bundle ID of the bundle at `dir`, as its Info.plist has it.
pub fn bundle_id(dir: &Path) -> Result<String> {
    info_string(dir, "CFBundleIdentifier")
}

/// When a provisioning profile ends, in seconds since 1970.
pub fn profile_end(profile: &[u8]) -> Result<i64> {
    end_in(&compote_sign::decode_profile(profile)?)
}

fn end_in(profile: &plist::Dictionary) -> Result<i64> {
    let date = profile
        .get("ExpirationDate")
        .and_then(|date| date.as_date())
        .context("The provisioning profile has no ExpirationDate")?;
    Ok(crate::refresh::seconds(date.into()))
}

/// Whether `app` does nothing but carry a watch-only app: iOS does not open it.
pub fn is_watch_container(app: &Path) -> bool {
    let info = plist::Value::from_file(app.join("Info.plist")).ok();
    let info = info.as_ref().and_then(|info| info.as_dictionary());
    info.and_then(|info| info.get("ITSWatchOnlyContainer"))
        .and_then(|value| value.as_boolean())
        == Some(true)
}

/// Checks that the watches may open what is signed with `profile`: otherwise the app would
/// only be refused once on its way to them.
fn check_watches(profile: &plist::Dictionary, watches: &[Watch], bundle: &str) -> Result<()> {
    let Some(devices) = profile.get("ProvisionedDevices").and_then(|d| d.as_array()) else {
        return Ok(());
    };
    let listed = |watch: &Watch| {
        let mut udids = devices.iter().filter_map(|d| d.as_string());
        udids.any(|udid| udid.eq_ignore_ascii_case(&watch.udid))
    };
    match watches.iter().find(|watch| !listed(watch)) {
        None => Ok(()),
        Some(watch) => bail!(
            "Apple's profile for {} is not for the Apple Watch {}, which would refuse the app. Nothing was signed.",
            appid::short(bundle),
            printable(appid::watch_name(watch))
        ),
    }
}

fn info_string(dir: &Path, key: &str) -> Result<String> {
    let info = dir.join("Info.plist");
    plist::Value::from_file(&info)
        .with_context(|| format!("Could not read {}", info.display()))?
        .as_dictionary()
        .and_then(|d| d.get(key))
        .and_then(|v| v.as_string())
        .map(str::to_owned)
        .with_context(|| format!("{} has no {key}", info.display()))
}

/// Signs `app` in place for the device. Each bundle gets its own App ID and is signed with its
/// profile's entitlements, as a development build is. Capabilities beyond what a team profile
/// grants (app groups, iCloud...) are not registered yet.
pub fn sign(app: &Path, destination: Destination, args: &AppIdArgs) -> Result<Signer> {
    let signer = prepare(app, Some(destination), args)?;
    signer.sign(app)?;
    Ok(signer)
}

/// Signs `app` in place for the devices the team has already registered, registering none,
/// as the Swift implementation's `dev build --sign` (`signInPlace` with no target device).
pub fn sign_for_team(app: &Path, args: &AppIdArgs) -> Result<()> {
    prepare(app, None, args)?.sign(app)
}

/// What signing an app for one device needs from Apple: the development certificate and a
/// profile per bundle. Getting them takes a few requests; `compote dev --watch` gets them
/// once and signs each rebuild with them.
pub struct Signer {
    certificate_der: Vec<u8>,
    private_key_pem: Vec<u8>,
    /// The bundles' paths and original bundle IDs, to tell whether a rebuild still matches.
    bundles: Vec<(String, String)>,
    plan: BTreeMap<String, BundleSigning>,
    team: String,
    destination: Option<Destination>,
    private: Private,
    choices: Mutex<Choices>,
    /// Whether the App IDs were made for another app.
    reused: bool,
    /// Whether the account looks like a free one.
    free: bool,
    /// The date of every signature, so that a watch app that a rebuild leaves as it was stays
    /// the same for the iPhone, which otherwise sends it to the watch again.
    time: SystemTime,
    config: PathBuf,
}

/// Registers the device, when given, and gets the certificate and profiles to sign `app` with.
pub fn prepare(app: &Path, destination: Option<Destination>, args: &AppIdArgs) -> Result<Signer> {
    let bundles = appid::bundles(app)?;
    if let Some(device) = &destination
        && device.watches.is_none()
        && appid::has_watch(&bundles)
    {
        bail!(
            "{} has an Apple Watch app: give the UDID of the watch too, with --watch-udid.",
            app.display()
        );
    }
    let config = crate::paths::config_directory()?;
    let token = auth::token::saved(&config)?;
    let mut choices = Choices::load(&config)?;
    let udids = destination.as_ref().map(Destination::udids);
    let private = Private::new(&token, &udids.unwrap_or_default());
    let runtime = auth::runtime()?;
    let prepared = runtime.block_on(async {
        let mut developer = Developer::restore(&config, &token).await?;
        let team = developer.team.team_id.clone();
        let request = appid::Request {
            team: &team,
            bundles: &bundles,
            destination: destination.as_ref(),
            args,
        };
        appid::register_devices(&mut developer, &mut Terminal, &choices, &request).await?;
        // Before the certificate, which may ask to revoke another.
        let placement = appid::place(&mut developer, &mut Terminal, &mut choices, &request).await?;
        eprintln!("Fetching the development certificate...");
        let identity = developer.certificate(confirm_revocation).await?;
        let mut plan = BTreeMap::new();
        for (bundle, app_id) in bundles.iter().zip(&placement.ids) {
            eprintln!(
                "Provisioning {} as {}...",
                bundle.original,
                appid::short(&app_id.identifier)
            );
            let profile = developer.profile(app_id).await?;
            if let Some(device) = destination.as_ref().filter(|_| bundle.for_watch()) {
                let content = compote_sign::decode_profile(&profile)?;
                check_watches(&content, device.watches(), &app_id.identifier)?;
            }
            let mut entitlements = compote_sign::profile_entitlements(&profile)?;
            if placement.reused {
                let (kept, lacks) = offer::fit(entitlements, &bundle.entitlements);
                entitlements = kept;
                if !lacks.is_empty() {
                    eprintln!(
                        "warning: this App ID doesn't allow {}: what needs it in {} will not work.",
                        lacks.join(", "),
                        bundle.original
                    );
                }
            }
            plan.insert(
                bundle.path.clone(),
                BundleSigning {
                    bundle_id: Some(app_id.identifier.clone()),
                    profile: Some(profile),
                    entitlements: Some(entitlements),
                },
            );
        }
        anyhow::Ok((identity, plan, team, placement))
    });
    let (identity, plan, team, placement) = prepared.map_err(|error| private.hide(error))?;
    Ok(Signer {
        certificate_der: identity.certificate_der,
        private_key_pem: identity.private_key_pem,
        bundles: pairs(bundles),
        plan,
        team,
        destination,
        private,
        choices: Mutex::new(choices),
        reused: placement.reused,
        free: placement.free,
        time: SystemTime::now(),
        config,
    })
}

/// The path in the app of the bundle that compote puts on the watch itself, if it does.
fn straight<'a>(
    free: bool,
    watches: &[Watch],
    mut bundles: impl Iterator<Item = &'a str>,
) -> Option<&'a str> {
    let watch_app = |path: &&str| {
        let name = path.strip_prefix("Watch/");
        name.is_some_and(|name| !name.contains('/'))
    };
    match free && !watches.is_empty() {
        true => bundles.find(watch_app),
        false => None,
    }
}

fn pairs(bundles: Vec<Bundle>) -> Vec<(String, String)> {
    bundles.into_iter().map(|b| (b.path, b.original)).collect()
}

impl Signer {
    /// Whether `app`, freshly built, has the bundles this signer was prepared for.
    pub fn covers(&self, app: &Path) -> Result<bool> {
        Ok(pairs(appid::bundles(app)?) == self.bundles)
    }

    /// What to say of a failed install: the limit of apps of a free account, when it is that.
    pub fn explain_install(&self, error: anyhow::Error) -> anyhow::Error {
        let installed = self
            .destination
            .as_ref()
            .and_then(|d| d.installed.as_deref());
        match limits::explain_install(&format!("{error:#}"), installed, &self.team) {
            Some(text) => anyhow!(text),
            None => self.private.hide(error),
        }
    }

    /// The watch app that compote puts on the watch itself once `app` is installed: the
    /// bundle, and the watch's name. None for a paid account, whose watch app the iPhone
    /// transfers, and when no watch is paired.
    pub fn for_watch(&self, app: &Path) -> Option<(PathBuf, &str)> {
        let watches = self.destination.as_ref()?.watches();
        let bundles = self.bundles.iter().map(|(path, _)| path.as_str());
        let bundle = straight(self.free, watches, bundles)?;
        Some((app.join(bundle), appid::watch_name(&watches[0])))
    }

    /// `error` without what names the team or the devices.
    pub fn hide(&self, error: anyhow::Error) -> anyhow::Error {
        match error.is::<compote_device::consent::NotAllowed>() {
            true => error,
            false => self.private.hide(error),
        }
    }

    /// Once the app is installed, says how the iPhone gets its watch app to the watch, when
    /// compote doesn't.
    pub fn say_watch(&self) {
        if self.free {
            return;
        }
        let watches = self.destination.as_ref().map(Destination::watches);
        for watch in watches.unwrap_or_default() {
            eprintln!(
                "The iPhone now sends the watch app to {} by itself, once it trusts the developer (Settings > General > VPN & Device Management). The Watch app of the iPhone shows it.",
                printable(appid::watch_name(watch))
            );
        }
    }

    /// Remembers that `app`, signed, is on the device now: to know it again when it is updated,
    /// and to refresh it before its profile ends.
    pub fn installed(&self, app: &Path) {
        self.remember_occupant();
        let remembered = self.record(app).and_then(|record| {
            let store = Store::new(&self.config);
            store.remember(record.clone(), app)?;
            match self.for_watch(app) {
                Some(_) => Ok(()),
                // The iPhone sends it, or no watch is paired any more.
                None => store.watch_done(&record, None),
            }
        });
        if let Err(error) = remembered {
            eprintln!("warning: compote refresh won't be able to refresh this app: {error:#}");
        }
    }

    /// Remembers that compote put the watch app of `app` on the watch, to refresh it there too.
    pub fn installed_on_watch(&self, app: &Path) {
        let remembered = self.record(app).and_then(|record| {
            let ends = record.ends;
            let renewed = OnWatch { ends, owed: false };
            Store::new(&self.config).watch_done(&record, Some(renewed))
        });
        if let Err(error) = remembered {
            eprintln!(
                "warning: compote refresh won't be able to refresh this app on the Apple Watch: {error:#}"
            );
        }
    }

    fn record(&self, app: &Path) -> Result<Installed> {
        let device = self.destination.as_ref().context("signed for no device")?;
        let mut ends = i64::MAX;
        let mut bundles = Vec::new();
        for (path, _) in &self.bundles {
            let signing = self.plan.get(path).context("a bundle was not signed")?;
            let profile = signing
                .profile
                .as_deref()
                .context("signed with no profile")?;
            ends = ends.min(profile_end(profile)?);
            bundles.push(SignedBundle {
                path: path.clone(),
                identifier: signing
                    .bundle_id
                    .clone()
                    .context("signed under no App ID")?,
            });
        }
        Ok(Installed {
            udid: device.udid.clone(),
            device: device.name.clone(),
            identifier: bundles[0].identifier.clone(),
            app: appid::short(&self.bundles[0].1).to_owned(),
            executable: info_string(app, "CFBundleExecutable").ok(),
            team: self.team.clone(),
            bundles,
            watches: device.watches().iter().map(|w| w.udid.clone()).collect(),
            reused: self.reused,
            ends,
            copy: None,
            on_watch: None,
        })
    }

    fn remember_occupant(&self) {
        let identifier = self.plan.get("").and_then(|b| b.bundle_id.as_deref());
        let (Some(device), Some(identifier)) = (&self.destination, identifier) else {
            return;
        };
        let app = appid::short(&self.bundles[0].1);
        let mut choices = self.choices.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(error) = choices.installed(&device.udid, identifier, app) {
            eprintln!("warning: can't remember which app this is on the device: {error:#}");
        }
    }

    /// Signs `app` in place, rewriting its bundle IDs to the registered ones.
    pub fn sign(&self, app: &Path) -> Result<()> {
        let identity =
            compote_sign::SigningIdentity::new(&self.certificate_der, &self.private_key_pem)?
                .at(self.time);
        eprintln!("Signing {}...", app.display());
        compote_sign::sign_app(app, &Identity::Certificate(Box::new(identity)), &self.plan)?;
        Ok(())
    }
}

/// At the team's certificate limit: lists the certificates and asks which to revoke.
async fn confirm_revocation(
    certificates: Vec<isideload::dev::developer_session::DevelopmentCertificate>,
) -> Result<Option<Vec<String>>, rootcause::Report> {
    eprintln!(
        "Your team has reached its limit of development certificates. Revoking one stops the apps \
         signed with it from launching until they are signed again."
    );
    for (index, certificate) in certificates.iter().enumerate() {
        eprintln!(
            "  [{}] {} (machine: {}, serial {})",
            index + 1,
            certificate.name.as_deref().unwrap_or("?"),
            certificate.machine_name.as_deref().unwrap_or("?"),
            certificate.serial_number.as_deref().unwrap_or("?"),
        );
    }
    eprint!("Number of the certificate to revoke (empty to cancel): ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let Ok(choice) = line.trim().parse::<usize>() else {
        return Ok(None);
    };
    Ok(certificates
        .get(choice.wrapping_sub(1))
        .and_then(|c| c.serial_number.clone())
        .map(|serial| vec![serial]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_free_account_with_a_watch_goes_straight_to_it() {
        let watch = compote_device::watches::from_values("W", &Default::default());
        let watch = std::slice::from_ref(&watch);
        let bundles = [
            "",
            "PlugIns/A.appex",
            "Watch/B.app/PlugIns/C.appex",
            "Watch/B.app",
        ];
        let way = |free, watches, bundles: &[&'static str]| {
            straight(free, watches, bundles.iter().copied())
        };
        assert_eq!(way(true, watch, &bundles), Some("Watch/B.app"));
        assert_eq!(way(false, watch, &bundles), None);
        assert_eq!(way(true, &[], &bundles), None);
        assert_eq!(way(true, watch, &bundles[..2]), None);
    }

    #[test]
    fn a_profile_must_be_for_the_watch() {
        let watch = |udid: &str| Watch {
            udid: udid.into(),
            name: Some("My Watch".into()),
            model: None,
            version: None,
        };
        let paired = [watch("00008030-001A2B3C4D5E802E")];
        let profile = |udids: &[&str]| {
            let udids = udids.iter().map(|udid| (*udid).into()).collect();
            let devices = plist::Value::Array(udids);
            plist::Dictionary::from_iter([("ProvisionedDevices".to_owned(), devices)])
        };
        let check = |profile: &plist::Dictionary| {
            check_watches(profile, &paired, "XTL-TEAMID1234.com.a.app.watchkitapp")
        };
        check(&profile(&["phone", "00008030-001a2b3c4d5e802e"])).unwrap();
        // A profile without a list is for any device.
        check(&plist::Dictionary::new()).unwrap();
        let error = check(&profile(&["phone"])).unwrap_err().to_string();
        assert!(
            error.contains("My Watch") && error.contains(" com.a.app.watchkitapp "),
            "{error}"
        );
    }

    /// Refused before a login is looked for.
    #[test]
    fn the_watch_must_be_known() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("App.app");
        for (path, id) in [("", "com.a.app"), ("Watch/W.app", "com.a.app.watchkitapp")] {
            let bundle = app.join(path);
            std::fs::create_dir_all(&bundle).unwrap();
            let info = plist::Dictionary::from_iter([
                ("CFBundleIdentifier".to_owned(), plist::Value::from(id)),
                ("ITSWatchOnlyContainer".to_owned(), path.is_empty().into()),
            ]);
            plist::Value::Dictionary(info)
                .to_file_xml(bundle.join("Info.plist"))
                .unwrap();
        }
        let phone = Destination {
            udid: "00008030-001A2B3C4D5E802E".into(),
            name: "iPhone".into(),
            installed: None,
            watches: None,
        };
        let error = prepare(&app, Some(phone), &AppIdArgs::default())
            .err()
            .unwrap();
        assert!(error.to_string().contains("--watch-udid"), "{error}");
        assert!(is_watch_container(&app));
        assert!(!is_watch_container(&app.join("Watch/W.app")));
    }

    #[test]
    fn the_end_of_a_profile_is_read() {
        let day = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        let date = plist::Value::Date(day.into());
        let profile = plist::Dictionary::from_iter([("ExpirationDate".to_owned(), date)]);
        assert_eq!(end_in(&profile).unwrap(), 1_800_000_000);
        assert!(end_in(&plist::Dictionary::new()).is_err());
        assert!(profile_end(b"not a profile").is_err());
    }
}
