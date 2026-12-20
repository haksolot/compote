//! Signs a built app for one device with the saved Apple ID: registers the device, gets the
//! development certificate, registers an App ID per bundle, and signs with their profiles.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use compote_sign::{BundleSigning, Identity};

use crate::auth::{self, Developer};

/// One bundle of the app and the App ID it is signed under.
struct Bundle {
    /// Path relative to the app, `""` for the app itself.
    path: String,
    original_id: String,
    registered_id: String,
}

fn bundle_id(dir: &Path) -> Result<String> {
    let info = dir.join("Info.plist");
    plist::Value::from_file(&info)
        .with_context(|| format!("Could not read {}", info.display()))?
        .as_dictionary()
        .and_then(|d| d.get("CFBundleIdentifier"))
        .and_then(|v| v.as_string())
        .map(str::to_owned)
        .with_context(|| format!("{} has no CFBundleIdentifier", info.display()))
}

fn bundles(app: &Path, team_id: &str) -> Result<Vec<Bundle>> {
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
            let original_id = bundle_id(&dir)?;
            Ok(Bundle {
                registered_id: auth::registered_identifier(&original_id, team_id),
                path,
                original_id,
            })
        })
        .collect()
}

/// Signs `app` in place for the device `udid`. Each bundle gets its own App ID and is signed
/// with its profile's entitlements, as a development build is. Capabilities beyond what a
/// team profile grants (app groups, iCloud...) are not registered yet.
pub fn sign(app: &Path, udid: &str, device_name: &str) -> Result<()> {
    let config = crate::paths::config_directory()?;
    let token = auth::token::saved(&config)?;
    let runtime = auth::runtime()?;
    runtime.block_on(async {
        let mut developer = Developer::restore(&config, &token).await?;
        eprintln!("Registering the device {udid}...");
        developer.register_device(udid, device_name).await?;
        eprintln!("Fetching the development certificate...");
        let identity = developer.certificate(confirm_revocation).await?;
        let identity = compote_sign::SigningIdentity::new(
            &identity.certificate_der,
            &identity.private_key_pem,
        )?;
        let mut plan = BTreeMap::new();
        for bundle in bundles(app, &developer.team.team_id)? {
            eprintln!(
                "Provisioning {} as {}...",
                bundle.original_id, bundle.registered_id
            );
            let profile = developer
                .profile(
                    &bundle.registered_id,
                    &auth::app_id_name(&bundle.original_id),
                )
                .await?;
            let entitlements = compote_sign::profile_entitlements(&profile)?;
            plan.insert(
                bundle.path,
                BundleSigning {
                    bundle_id: Some(bundle.registered_id),
                    profile: Some(profile),
                    entitlements: Some(entitlements),
                },
            );
        }
        eprintln!("Signing {}...", app.display());
        compote_sign::sign_app(app, &Identity::Certificate(Box::new(identity)), &plan)?;
        Ok(())
    })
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
