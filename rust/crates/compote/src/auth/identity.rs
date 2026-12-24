//! The "pseudo-device" compote is for Apple: the Anisette identity in `<config>/isideload`,
//! and the Mac model it was made for, which it keeps for as long as it is used. Apple refuses
//! some models (-29004): a login never goes on with an identity of another model than today's.

use std::path::{Path, PathBuf};

use anyhow::Result;
use compote_anisette::{FORMER_MODEL, MODEL};
use isideload::anisette::remote_v3::ANISETTE_STATE_KEY as STATE;

use super::FileStorage;
use crate::paths::write_private;

/// The file beside the state that names its Mac model. The first identities have none.
const MODEL_FILE: &str = "ani_model";

pub struct Identity {
    directory: PathBuf,
}

impl Identity {
    /// The one the saved login was made with.
    pub fn saved(config: &Path) -> Self {
        Self {
            directory: config.join("isideload"),
        }
    }

    /// A new one for a login, beside the saved one until [`Identity::keep`].
    pub fn new(config: &Path) -> Result<Self> {
        let identity = Self {
            directory: config.join("isideload").join("login"),
        };
        identity.forget()?;
        Ok(identity)
    }

    fn exists(&self) -> bool {
        self.directory.join(STATE).is_file()
    }

    pub fn model(&self) -> String {
        match std::fs::read_to_string(self.directory.join(MODEL_FILE)) {
            Ok(model) => model.trim().to_owned(),
            Err(_) if self.exists() => FORMER_MODEL.to_owned(),
            Err(_) => MODEL.to_owned(),
        }
    }

    /// Whether a login can go on with it, without a two-factor code.
    pub fn fits_a_login(&self) -> bool {
        self.exists() && self.model() == MODEL
    }

    /// Where isideload keeps it. The model is written first: a state alone is of the former one.
    pub fn storage(&self) -> Result<FileStorage> {
        if !self.exists() {
            write_private(&self.directory.join(MODEL_FILE), MODEL.as_bytes())?;
        }
        Ok(FileStorage {
            root: self.directory.clone(),
        })
    }

    /// Makes this identity the saved one.
    pub fn keep(&self, config: &Path) -> Result<()> {
        let saved = Self::saved(config);
        if saved.directory == self.directory {
            return Ok(());
        }
        let state = std::fs::read(self.directory.join(STATE))?;
        saved.forget()?;
        write_private(&saved.directory.join(MODEL_FILE), self.model().as_bytes())?;
        write_private(&saved.directory.join(STATE), &state)?;
        self.forget()?;
        Ok(())
    }

    /// `false` when there was none.
    pub fn forget(&self) -> Result<bool> {
        let existed = self.exists();
        for name in [STATE, MODEL_FILE] {
            match std::fs::remove_file(self.directory.join(name)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(existed)
    }
}

#[cfg(test)]
mod tests {
    use isideload::util::storage::SideloadingStorage;

    use super::*;

    fn provision(identity: &Identity, state: &[u8]) {
        let storage = identity.storage().unwrap();
        storage.store_data(STATE, state).unwrap();
    }

    #[test]
    fn an_identity_keeps_the_model_it_was_made_for() {
        let dir = tempfile::tempdir().unwrap();
        let saved = Identity::saved(dir.path());
        assert_eq!(saved.model(), MODEL);
        assert!(!saved.fits_a_login());

        // One of a compote that wrote no model.
        write_private(&saved.directory.join(STATE), b"former").unwrap();
        assert_eq!(saved.model(), FORMER_MODEL);
        assert!(!saved.fits_a_login());
        saved.storage().unwrap();
        assert_eq!(saved.model(), FORMER_MODEL);

        assert!(saved.forget().unwrap());
        assert!(!saved.forget().unwrap());
        provision(&saved, b"new");
        assert_eq!(saved.model(), MODEL);
        assert!(saved.fits_a_login());
    }

    #[test]
    fn a_login_replaces_the_saved_identity_only_once_it_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let saved = Identity::saved(dir.path());
        write_private(&saved.directory.join(STATE), b"former").unwrap();
        let read = || std::fs::read(saved.directory.join(STATE)).unwrap();

        provision(&Identity::new(dir.path()).unwrap(), b"refused");
        assert_eq!(
            (read(), saved.model()),
            (b"former".to_vec(), FORMER_MODEL.into())
        );

        // The refused one is not used again.
        let new = Identity::new(dir.path()).unwrap();
        assert!(!new.exists());
        provision(&new, b"accepted");
        new.keep(dir.path()).unwrap();
        assert_eq!(
            (read(), saved.model()),
            (b"accepted".to_vec(), MODEL.into())
        );
        assert!(!new.exists());
        saved.keep(dir.path()).unwrap();
        assert_eq!(read(), b"accepted");
    }
}
