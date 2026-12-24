//! The real devices and Apple account of `compote refresh`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use compote_device::{Link, apps::App, watch_app};
use compote_sign::{BundleSigning, Identity};
use isideload::dev::developer_session::AppId;
use tokio::runtime::Runtime;

use super::{Apple, Devices, Profile, Stop};
use crate::appid::{Apple as _, Private};
use crate::auth::{self, Developer, LoginRefused, SigningIdentity, XcodeToken};
use crate::device;

/// Time to find a device, on USB then over Wi-Fi, and read its apps.
const LOOK_TIMEOUT: Duration = Duration::from_secs(40);
/// Time to install an app: an unattended run must end, even when the device stops answering.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(15 * 60);

pub struct Phones {
    config: PathBuf,
}

impl Phones {
    pub fn new() -> Result<Self> {
        Ok(Self {
            config: compote_device::default_config_dir()?,
        })
    }
}

/// Connects to this very device. Listing the devices would open each one that is plugged in.
async fn reach(config: &Path, udid: &str) -> Result<Link> {
    let usb = match Link::usb(config, Some(udid)).await {
        Ok(link) => return Ok(link),
        Err(error) => error,
    };
    match Link::wifi(config, Some(udid), None).await {
        Ok(link) => Ok(link),
        Err(wifi) => bail!("USB: {usb:#}. Wi-Fi: {wifi:#}"),
    }
}

/// `work`, unless the command is asked to end. Once the watch was used, on Linux and macOS,
/// Ctrl-C no longer ends the program by itself.
async fn or_interrupted<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::select! {
        done = work => done,
        () = watch_app::interrupted() => Err(watch_app::Interrupted.into()),
    }
}

impl Devices for Phones {
    fn apps(&mut self, udid: &str) -> Result<Vec<App>> {
        let (config, udid) = (self.config.clone(), udid.to_owned());
        device::run(move || async move {
            let look = async { reach(&config, &udid).await?.apps().await };
            tokio::time::timeout(LOOK_TIMEOUT, or_interrupted(look))
                .await
                .context("it did not answer in time")?
        })
    }

    fn install(&mut self, udid: &str, app: &Path) -> Result<()> {
        let (config, udid, app) = (self.config.clone(), udid.to_owned(), app.to_owned());
        device::run(move || async move {
            let install = async { reach(&config, &udid).await?.install(&app, |_| {}).await };
            tokio::time::timeout(INSTALL_TIMEOUT, or_interrupted(install))
                .await
                .context("the device stopped answering during the install")?
        })
        .context("installing it failed (the device must be unlocked)")
    }

    fn watch_has(&mut self, udid: &str, identifier: &str) -> Result<bool> {
        let (config, udid, identifier) =
            (self.config.clone(), udid.to_owned(), identifier.to_owned());
        device::run(move || async move {
            let link = or_interrupted(reach(&config, &udid)).await?;
            device::watch::has(&link, &config, &udid, &identifier).await
        })
    }

    fn install_on_watch(&mut self, udid: &str, app: &Path) -> Result<()> {
        let (config, udid, app) = (self.config.clone(), udid.to_owned(), app.to_owned());
        device::run(move || async move {
            let link = or_interrupted(reach(&config, &udid)).await?;
            // Past it, the ports left open are closed the next time.
            tokio::time::timeout(
                INSTALL_TIMEOUT,
                device::watch::renew(&link, &config, &udid, &app),
            )
            .await
            .context("the Apple Watch did not finish in time")?
        })
    }
}

pub struct Account {
    config: PathBuf,
    token: Option<XcodeToken>,
    session: Option<Session>,
}

struct Session {
    developer: Developer,
    identity: SigningIdentity,
    /// Last, as the developer's connections live on it.
    runtime: Runtime,
}

impl Account {
    pub fn new(config: &Path) -> Self {
        Self {
            config: config.to_owned(),
            token: None,
            session: None,
        }
    }

    fn stop(&self, error: anyhow::Error) -> Stop {
        let refused = error.is::<LoginRefused>();
        let error = match &self.token {
            Some(token) => Private::new(token, &[]).hide(error),
            None => error,
        };
        match refused {
            true => Stop::LogIn(format!("Apple no longer takes the saved login: {error:#}")),
            false => Stop::Failed(error),
        }
    }
}

impl Apple for Account {
    fn team(&mut self) -> Result<String, Stop> {
        let token = auth::token::saved(&self.config).map_err(|e| Stop::LogIn(format!("{e:#}")))?;
        if token.is_expired() {
            return Err(Stop::LogIn("your login has expired.".into()));
        }
        let team = token.team_id.clone();
        self.token = Some(token);
        Ok(team)
    }

    fn open(&mut self) -> Result<Vec<AppId>, Stop> {
        let token = self.token.clone().context("no login was read")?;
        let runtime = auth::runtime()?;
        let opened = runtime.block_on(async {
            let mut developer = Developer::restore(&self.config, &token).await?;
            let ids = developer.list().await?.app_ids;
            // Before the profiles, which name the certificate. Nobody is there to choose one to
            // revoke at the account's limit.
            let identity = developer.certificate(async |_| Ok(None)).await.context(
                "could not get the development certificate. If the account has too many, compote install asks which to revoke",
            )?;
            anyhow::Ok((developer, identity, ids))
        });
        let (developer, identity, ids) = opened.map_err(|error| self.stop(error))?;
        self.session = Some(Session {
            developer,
            identity,
            runtime,
        });
        Ok(ids)
    }

    fn profile(&mut self, id: &AppId) -> Result<Profile, Stop> {
        let session = self.session.as_mut().context("the session is not open")?;
        let downloaded = session.runtime.block_on(session.developer.profile(id));
        let data = downloaded.map_err(|error| self.stop(error))?;
        Ok(read(data)?)
    }

    fn sign(&mut self, app: &Path, plan: &BTreeMap<String, BundleSigning>) -> Result<()> {
        let session = self.session.as_ref().context("the session is not open")?;
        let identity = compote_sign::SigningIdentity::new(
            &session.identity.certificate_der,
            &session.identity.private_key_pem,
        )?;
        compote_sign::sign_app(app, &Identity::Certificate(Box::new(identity)), plan)?;
        Ok(())
    }
}

fn read(data: Vec<u8>) -> Result<Profile> {
    let content = compote_sign::decode_profile(&data)?;
    let devices = content.get("ProvisionedDevices").and_then(|d| d.as_array());
    Ok(Profile {
        ends: crate::devsign::profile_end(&data)?,
        devices: devices.map(|devices| {
            let udids = devices.iter().filter_map(|d| d.as_string());
            udids.map(str::to_owned).collect()
        }),
        entitlements: compote_sign::profile_entitlements(&data)
            .map_err(|error| anyhow!("{error}"))?,
        data,
    })
}
