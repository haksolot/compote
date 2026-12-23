//! Signs a built app for one device with the saved Apple ID: registers the device, gets the
//! development certificate, registers an App ID per bundle, and signs with their profiles.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow};
use compote_sign::{BundleSigning, Identity};

use crate::appid::{
    self, Bundle, Destination, Private, Terminal, cli::AppIdArgs, limits, offer, store::Choices,
};
use crate::auth::{self, Developer};
use crate::refresh::store::{Installed, SignedBundle, Store};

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
    config: PathBuf,
}

/// Registers the device, when given, and gets the certificate and profiles to sign `app` with.
pub fn prepare(app: &Path, destination: Option<Destination>, args: &AppIdArgs) -> Result<Signer> {
    let config = crate::paths::config_directory()?;
    let token = auth::token::saved(&config)?;
    let bundles = appid::bundles(app)?;
    let mut choices = Choices::load(&config)?;
    let private = Private::new(&token, destination.as_ref().map(|d| d.udid.as_str()));
    let runtime = auth::runtime()?;
    let prepared = runtime.block_on(async {
        let mut developer = Developer::restore(&config, &token).await?;
        let team = developer.team.team_id.clone();
        if let Some(device) = &destination {
            eprintln!("Registering the device {}...", device.name);
            developer
                .register_device(&device.udid, &device.name)
                .await?;
        }
        let request = appid::Request {
            team: &team,
            bundles: &bundles,
            destination: destination.as_ref(),
            args,
        };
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
        anyhow::Ok((identity, plan, team, placement.reused))
    });
    let (identity, plan, team, reused) = prepared.map_err(|error| private.hide(error))?;
    Ok(Signer {
        certificate_der: identity.certificate_der,
        private_key_pem: identity.private_key_pem,
        bundles: pairs(bundles),
        plan,
        team,
        destination,
        private,
        choices: Mutex::new(choices),
        reused,
        config,
    })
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

    /// Remembers that `app`, signed, is on the device now: to know it again when it is updated,
    /// and to refresh it before its profile ends.
    pub fn installed(&self, app: &Path) {
        self.remember_occupant();
        let remembered = self
            .record(app)
            .and_then(|record| Store::new(&self.config).remember(record, app));
        if let Err(error) = remembered {
            eprintln!("warning: compote refresh won't be able to refresh this app: {error:#}");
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
            reused: self.reused,
            ends,
            copy: None,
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
            compote_sign::SigningIdentity::new(&self.certificate_der, &self.private_key_pem)?;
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
    fn the_end_of_a_profile_is_read() {
        let day = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        let date = plist::Value::Date(day.into());
        let profile = plist::Dictionary::from_iter([("ExpirationDate".to_owned(), date)]);
        assert_eq!(end_in(&profile).unwrap(), 1_800_000_000);
        assert!(end_in(&plist::Dictionary::new()).is_err());
        assert!(profile_end(b"not a profile").is_err());
    }
}
