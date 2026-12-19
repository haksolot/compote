//! Signs an .app in place with compote-sign, for trying a signature by hand
//! before the compote CLI uses the crate.
//!
//! ```text
//! cargo run -p compote-sign --example sign -- <App.app> \
//!     --cert <certificate.der> --key <key.pem> \
//!     [--profile <app.mobileprovision>] \
//!     [--bundle <PlugIns/Ext.appex>=<ext.mobileprovision>]... \
//!     [--identity-plist <team plist>]
//! ```
//!
//! Each bundle is signed with the entitlements its profile grants, and gets the
//! bundle identifier the profile's `application-identifier` names. Without a
//! certificate the signature is ad-hoc. `--identity-plist` reads the
//! certificate and key from the binary plist the Swift implementation saves
//! per team (`certificate` and `privateKey.data`).

use std::{collections::BTreeMap, path::PathBuf, process::ExitCode};

use compote_sign::{BundleSigning, Identity, SigningIdentity, profile_entitlements, sign_app};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn bundle_for(profile: Vec<u8>) -> Result<BundleSigning, Box<dyn std::error::Error>> {
    let mut entitlements = profile_entitlements(&profile)?;
    let app_id = entitlements
        .get("application-identifier")
        .and_then(|v| v.as_string())
        .map(str::to_owned);
    let bundle_id = app_id
        .as_deref()
        .and_then(|id| id.split_once('.'))
        .map(|(_, id)| id.to_owned())
        .filter(|id| !id.contains('*'));
    // A profile grants `TEAM.*` keychain groups; sign with the app's own
    // group, as the Swift implementation and Xcode do.
    if let (Some(app_id), Some(groups)) = (
        app_id,
        entitlements
            .get_mut("keychain-access-groups")
            .and_then(|v| v.as_array_mut()),
    ) {
        for group in groups.iter_mut() {
            if group.as_string().is_some_and(|g| g.ends_with('*')) {
                *group = app_id.clone().into();
            }
        }
    }
    Ok(BundleSigning {
        bundle_id,
        profile: Some(profile),
        entitlements: Some(entitlements),
    })
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut app = None;
    let (mut cert, mut key, mut identity_plist) = (None, None, None);
    let mut bundles = BTreeMap::new();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--cert" => cert = Some(PathBuf::from(value()?)),
            "--key" => key = Some(PathBuf::from(value()?)),
            "--identity-plist" => identity_plist = Some(PathBuf::from(value()?)),
            "--profile" => {
                bundles.insert(String::new(), bundle_for(std::fs::read(value()?)?)?);
            }
            "--bundle" => {
                let value = value()?;
                let (path, profile) = value
                    .split_once('=')
                    .ok_or("--bundle takes <relative path>=<profile>")?;
                bundles.insert(path.to_owned(), bundle_for(std::fs::read(profile)?)?);
            }
            _ if !arg.starts_with('-') && app.is_none() => app = Some(PathBuf::from(arg)),
            _ => return Err(format!("unexpected argument {arg}").into()),
        }
    }
    let app = app.ok_or("usage: sign <App.app> [--cert C --key K | --identity-plist P] [--profile P] [--bundle PATH=P]...")?;

    let identity = match (cert, key, identity_plist) {
        (Some(cert), Some(key), None) => Identity::Certificate(Box::new(SigningIdentity::new(
            &std::fs::read(cert)?,
            &std::fs::read(key)?,
        )?)),
        (None, None, Some(path)) => {
            let dict = plist::Value::from_file(path)?
                .into_dictionary()
                .ok_or("identity plist is not a dictionary")?;
            let cert = dict
                .get("certificate")
                .and_then(|v| v.as_data())
                .ok_or("identity plist has no certificate")?;
            let key = dict
                .get("privateKey")
                .and_then(|v| v.as_dictionary())
                .and_then(|d| d.get("data"))
                .and_then(|v| v.as_data())
                .ok_or("identity plist has no privateKey.data")?;
            Identity::Certificate(Box::new(SigningIdentity::new(cert, key)?))
        }
        (None, None, None) => Identity::AdHoc,
        _ => return Err("give --cert and --key together, or --identity-plist alone".into()),
    };

    sign_app(&app, &identity, &bundles)?;
    println!("signed {}", app.display());
    Ok(())
}
