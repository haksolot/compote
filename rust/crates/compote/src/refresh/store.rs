//! What compote installed and where, for `compote refresh`: `installs.json` in compote's
//! config directory, and a copy of each app under `installed/`.
//!
//! The app is copied, not pointed at: the next build rewrites `compote/<App>.app` in place, a
//! clean deletes it, and an unattended refresh must put back the app that is on the device,
//! never a build that nobody installed. The copy is the signed app, entitlements included.

use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// An app on a device. The device and the identifier name it: iOS has one app of each.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    pub udid: String,
    /// The device's name.
    pub device: String,
    /// What the app is signed under, which is another app's App ID when it was reused.
    pub identifier: String,
    /// The app's own bundle ID.
    pub app: String,
    pub executable: Option<String>,
    pub team: String,
    /// The app first, then its extensions.
    pub bundles: Vec<SignedBundle>,
    /// The UDIDs of the Apple Watches its watch app is signed for.
    #[serde(default)]
    pub watches: Vec<String>,
    /// Whether the App IDs were made for another app.
    pub reused: bool,
    /// When the first of its profiles ends, in seconds since 1970.
    pub ends: i64,
    /// The copy, relative to the config directory. None when it could not be made.
    pub copy: Option<PathBuf>,
    /// Its watch app, once compote put it on the Apple Watch itself (a free account's).
    #[serde(default)]
    pub on_watch: Option<OnWatch>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OnWatch {
    /// When the copy on the watch ends, as `ends`.
    pub ends: i64,
    /// The iOS app was installed since, and this one not yet: if it isn't on the watch, the
    /// iPhone may be what removed it.
    pub owed: bool,
}

impl Installed {
    /// The bundle of its watch app.
    pub fn watch_app(&self) -> Option<&SignedBundle> {
        self.bundles.iter().find(|bundle| {
            let name = bundle.path.strip_prefix("Watch/");
            name.is_some_and(|name| !name.contains('/'))
        })
    }

    /// Whether it has what `on_watch` is about.
    fn owes(&self, former: Option<OnWatch>) -> Option<OnWatch> {
        let former = former.filter(|_| self.watch_app().is_some())?;
        Some(OnWatch {
            owed: true,
            ..former
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignedBundle {
    /// Relative to the app, `""` for the app itself.
    pub path: String,
    pub identifier: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    apps: Vec<Installed>,
}

pub struct Store {
    config: PathBuf,
}

impl Store {
    pub fn new(config: &Path) -> Self {
        Self {
            config: config.to_owned(),
        }
    }

    fn path(&self) -> PathBuf {
        self.config.join("installs.json")
    }

    /// Every app compote remembers installing.
    pub fn all(&self) -> Result<Vec<Installed>> {
        let path = self.path();
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(error).with_context(|| format!("Could not read {}", path.display()));
            }
        };
        let saved: Saved = serde_json::from_slice(&data).with_context(|| {
            format!(
                "{} is damaged: delete it, then install your apps again to have them refreshed",
                path.display()
            )
        })?;
        Ok(saved.apps)
    }

    pub fn get(&self, udid: &str, identifier: &str) -> Result<Option<Installed>> {
        let mut apps = self.all()?.into_iter();
        Ok(apps.find(|a| a.udid == udid && a.identifier == identifier))
    }

    /// The copy of the app, when there is one.
    pub fn copy(&self, app: &Installed) -> Option<PathBuf> {
        let copy = self.config.join(app.copy.as_ref()?);
        copy.is_dir().then_some(copy)
    }

    /// Remembers that the signed app at `source` is on the device now, in place of what was
    /// there under the same identifier.
    pub fn remember(&self, mut app: Installed, source: &Path) -> Result<()> {
        let _lock = self.lock()?;
        let mut apps = self.all()?;
        let former = apps.iter().find(|a| same(a, &app));
        app.on_watch = app.owes(former.and_then(|a| a.on_watch));
        apps.retain(|a| !same(a, &app));
        let folder = folder(&app);
        let copied = self.replace_copy(&folder, source);
        app.copy = copied.as_ref().ok().cloned();
        apps.push(app);
        self.save(apps)?;
        copied.map(|_| ())
    }

    /// Notes that `app`, on the device, is signed until `ends`.
    pub fn refreshed(&self, app: &mut Installed, ends: i64) -> Result<()> {
        self.update(app, |app| {
            app.ends = ends;
            app.on_watch = app.owes(app.on_watch);
        })
    }

    /// Notes what the watch has of `app`.
    pub fn on_watch(&self, app: &mut Installed, on_watch: Option<OnWatch>) -> Result<()> {
        self.update(app, |app| app.on_watch = on_watch)
    }

    /// As `on_watch`, for the app that `app` names, just installed.
    pub fn watch_done(&self, app: &Installed, on_watch: Option<OnWatch>) -> Result<()> {
        match self.get(&app.udid, &app.identifier)? {
            Some(mut app) => self.on_watch(&mut app, on_watch),
            None => Ok(()),
        }
    }

    /// Changes `app` here and in the file, unless it was installed again since it was read.
    fn update(&self, app: &mut Installed, change: impl FnOnce(&mut Installed)) -> Result<()> {
        let _lock = self.lock()?;
        let mut apps = self.all()?;
        let found = apps.iter_mut().find(|a| *a == app);
        change(app);
        if let Some(found) = found {
            found.clone_from(app);
        }
        self.save(apps)
    }

    /// Forgets an app that is no longer on the device, and its copy.
    pub fn forget(&self, udid: &str, identifier: &str) -> Result<()> {
        let mut apps = self.all()?;
        let is = |a: &Installed| a.udid == udid && a.identifier == identifier;
        if !apps.iter().any(is) {
            return Ok(());
        }
        let _lock = self.lock()?;
        apps = self.all()?;
        for app in apps.iter().filter(|a| is(a)) {
            remove(&self.config.join(folder(app)))?;
        }
        apps.retain(|a| !is(a));
        self.save(apps)
    }

    fn save(&self, apps: Vec<Installed>) -> Result<()> {
        crate::paths::write_private(&self.path(), &serde_json::to_vec_pretty(&Saved { apps })?)
    }

    /// Held while the file is read and written again: a refresh may run while the user installs.
    fn lock(&self) -> Result<File> {
        let file = lock_file(&self.config, "installs.lock")?;
        file.lock().context("Could not lock installs.lock")?;
        Ok(file)
    }

    /// Copies `source` in `folder`. A copy that fails leaves none: the former one is no longer
    /// what is on the device.
    fn replace_copy(&self, folder: &Path, source: &Path) -> Result<PathBuf> {
        let target = self.config.join(folder);
        let name = source.file_name().context("The app has no file name")?;
        remove(&target)?;
        let copied = crate::sdk::extract::copy_tree(source, &target.join(name));
        if let Err(error) = copied {
            let _ = remove(&target);
            return Err(error.context("Could not keep a copy of the app"));
        }
        Ok(folder.join(name))
    }
}

fn same(a: &Installed, b: &Installed) -> bool {
    a.udid == b.udid && a.identifier == b.identifier
}

/// Where the copy of `app` goes: a short name, as Windows limits paths, without the UDID.
fn folder(app: &Installed) -> PathBuf {
    let digest = Sha256::digest(format!("{}/{}", app.udid, app.identifier));
    let name: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    Path::new("installed").join(name)
}

fn remove(directory: &Path) -> Result<()> {
    match std::fs::remove_dir_all(directory) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("Could not remove {}", directory.display()))
        }
        _ => Ok(()),
    }
}

pub fn lock_file(config: &Path, name: &str) -> Result<File> {
    std::fs::create_dir_all(config)
        .with_context(|| format!("Could not create {}", config.display()))?;
    let path = config.join(name);
    File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("Could not open {}", path.display()))
}
