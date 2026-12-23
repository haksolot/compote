//! The App IDs the user chose for their apps, in `app-ids.json` of compote's config directory:
//! an account's App IDs mean nothing to others, so they stay out of the project, where they
//! could be committed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// The App ID of each bundle of an app, by bundle ID.
type Names = BTreeMap<String, String>;

#[derive(Default)]
pub struct Choices {
    path: PathBuf,
    saved: Saved,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// By team, then by the app's bundle ID.
    remembered: BTreeMap<String, BTreeMap<String, Names>>,
    /// Identifiers that an app was signed under in place of its own.
    reused: BTreeSet<String>,
    /// By device, then by identifier among `reused`: the bundle ID of the app that compote
    /// last installed under it.
    installed: BTreeMap<String, BTreeMap<String, String>>,
}

impl Choices {
    pub fn load(config: &Path) -> Result<Self> {
        let path = config.join("app-ids.json");
        let saved = match std::fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data).with_context(|| {
                format!(
                    "{} is damaged: delete it to forget the App IDs you chose",
                    path.display()
                )
            })?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(error) => {
                return Err(error).with_context(|| format!("Could not read {}", path.display()));
            }
        };
        Ok(Self { path, saved })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn save(&self) -> Result<()> {
        crate::paths::write_private(&self.path, &serde_json::to_vec_pretty(&self.saved)?)
    }

    /// The App IDs chosen for the app `bundle`.
    pub fn remembered(&self, team: &str, bundle: &str) -> Option<&Names> {
        self.saved.remembered.get(team)?.get(bundle)
    }

    pub fn remember(&mut self, team: &str, bundle: &str, names: Names) -> Result<()> {
        let team = self.saved.remembered.entry(team.to_owned()).or_default();
        team.insert(bundle.to_owned(), names);
        self.save()
    }

    /// Back to the app's own App IDs. `false` when nothing was remembered.
    pub fn forget(&mut self, bundle: &str) -> Result<bool> {
        let mut found = false;
        for apps in self.saved.remembered.values_mut() {
            found |= apps.remove(bundle).is_some();
        }
        if found {
            self.save()?;
        }
        Ok(found)
    }

    /// Notes that an app is signed under `identifier`, made for another.
    pub fn reuse(&mut self, identifier: &str) -> Result<()> {
        match self.saved.reused.insert(identifier.to_owned()) {
            true => self.save(),
            false => Ok(()),
        }
    }

    pub fn reused(&self, identifier: &str) -> bool {
        self.saved.reused.contains(identifier)
    }

    /// Notes that the app `bundle` is on the device under `identifier`, if that one is reused:
    /// the others only ever hold their own app.
    pub fn installed(&mut self, udid: &str, identifier: &str, bundle: &str) -> Result<()> {
        if !self.reused(identifier) || self.occupant(udid, identifier) == Some(bundle) {
            return Ok(());
        }
        let device = self.saved.installed.entry(udid.to_owned()).or_default();
        device.insert(identifier.to_owned(), bundle.to_owned());
        self.save()
    }

    /// The app that compote last installed on the device under `identifier`.
    pub fn occupant(&self, udid: &str, identifier: &str) -> Option<&str> {
        let device = self.saved.installed.get(udid)?;
        device.get(identifier).map(String::as_str)
    }

    /// Every remembered app, with the App ID of each of its bundles.
    pub fn all(&self) -> impl Iterator<Item = (&String, &Names)> {
        self.saved.remembered.values().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_is_kept_until_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let mut choices = Choices::load(dir.path()).unwrap();
        assert!(!choices.forget("dev.a").unwrap());
        assert!(!choices.path().exists());
        let names = Names::from([("dev.a".to_owned(), "XTL-T.old".to_owned())]);
        choices.remember("T", "dev.a", names.clone()).unwrap();

        let mut again = Choices::load(dir.path()).unwrap();
        assert_eq!(again.remembered("T", "dev.a"), Some(&names));
        assert_eq!(again.remembered("OTHER", "dev.a"), None);
        assert_eq!(again.all().count(), 1);
        assert!(again.forget("dev.a").unwrap());
        let empty = Choices::load(dir.path()).unwrap();
        assert_eq!(empty.remembered("T", "dev.a"), None);

        std::fs::write(choices.path(), "{").unwrap();
        let error = Choices::load(dir.path()).err().unwrap();
        assert!(format!("{error:#}").contains("is damaged"));
    }
}
