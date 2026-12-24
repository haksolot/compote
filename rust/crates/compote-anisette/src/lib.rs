//! Local Anisette: Apple's ADI code makes the `X-Apple-I-MD*` headers Apple requires on
//! authenticated requests. A port of swift-anisette.
//!
//! This crate downloads Apple's binaries from the pinned macOS restore image into compote's
//! cache (`<cache>/anisette/<build>`), verifies them against SHA-256 hashes before each use and
//! prepares them. `compote-adi`, a separate program, runs them (see [`check_program`]).
//!
//! ```no_run
//! # fn main() -> compote_anisette::Result<()> {
//! use compote_anisette::Anisette;
//! let anisette = Anisette::load()?;
//! let identifier = [7u8; 16];
//! // `state` is the provisioning state saved after provisioning the identity.
//! # let state = vec![];
//! let otp = anisette.open(identifier, &state)?.request_otp()?;
//! let headers = otp.headers(identifier, 17106176);
//! # Ok(()) }
//! ```

mod adi;
mod apple;
mod assets;
mod bytes;
mod error;
mod guard;
mod headers;
mod install;
mod macho;
mod profile;

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use adi::check_program;
pub use apple::Identity;
pub use assets::{
    cache_name, compote_cache_directory, default_anisette_directory, pinned_assets, read_assets,
    sha256_hex, verify,
};
pub use error::{Error, Result};
pub use guard::not_in_a_test;
pub use headers::{Headers, device_headers, format_uuid};
pub use install::{InstallReport, install_assets};
pub use profile::{FORMER_MODEL, MODEL, PinnedAsset, SystemInfo};

use compote_adi_protocol::{Reply, Request};

use adi::{Limits, Program};
use profile::Profile;

pub(crate) fn platform_random(count: usize) -> Result<Vec<u8>> {
    let mut data = vec![0; count];
    getrandom::fill(&mut data).map_err(|e| Error::new(format!("No system randomness: {e}")))?;
    Ok(data)
}

/// The verified Apple assets, prepared to run. Loading costs a few seconds:
/// keep it and open a [`Context`] per operation.
#[derive(Clone)]
pub struct Anisette {
    profile: Arc<Profile>,
}

impl Anisette {
    /// Loads the assets from compote's cache, `<cache>/anisette/<build>`.
    pub fn load() -> Result<Self> {
        let directory = default_anisette_directory()
            .ok_or_else(|| Error::new("Cannot locate compote's cache directory (no HOME)"))?;
        Self::load_from(&directory)
    }

    /// Loads the assets from `<anisette_directory>/<build>`.
    pub fn load_from(anisette_directory: &Path) -> Result<Self> {
        let directory = Self::assets_directory(anisette_directory);
        let assets = read_assets(&directory).map_err(|error| {
            Error::new(format!(
                "{error}. Local Anisette needs the Apple assets of build {} in {}; \
                 `compote_anisette::install_assets` downloads them from Apple's restore image \
                 (`cargo run -p compote-anisette --example install_assets`), as the Swift \
                 compote does on its first login",
                cache_name(),
                directory.display()
            ))
        })?;
        Ok(Self {
            profile: Arc::new(Profile::load(&assets)?),
        })
    }

    /// The same virtual Mac as another `model`: what Apple gave an identity goes with the model
    /// it was made for.
    pub fn with_model(self, model: &str) -> Self {
        let mut profile = Arc::unwrap_or_clone(self.profile);
        profile.system.model = model.to_owned();
        profile.mac.sysctls = profile.system.sysctls();
        Self {
            profile: Arc::new(profile),
        }
    }

    /// Where the pinned build's assets live under `anisette_directory`.
    pub fn assets_directory(anisette_directory: &Path) -> PathBuf {
        anisette_directory.join(cache_name())
    }

    /// The virtual Mac's versions, sent in `X-MMe-Client-Info` and `User-Agent`.
    pub fn system(&self) -> &SystemInfo {
        &self.profile.system
    }

    /// SHA-256 of each image as prepared for the guest, pinned by swift-anisette.
    #[doc(hidden)]
    pub fn prepared_image_hashes(&self) -> &'static std::collections::HashMap<String, String> {
        &profile::Configuration::get().build.prepared_image_hashes
    }

    /// SHA-256 of `name` as this crate prepared it for the guest.
    #[doc(hidden)]
    pub fn prepared_image_hash(&self, name: &str) -> Option<String> {
        self.profile
            .images
            .iter()
            .find(|i| i.name == name)
            .map(|i| sha256_hex(&i.data))
    }

    /// What compote-adi is told before it opens an identity.
    #[doc(hidden)]
    pub fn preparation(&self) -> impl Iterator<Item = Request<'_>> {
        std::iter::once(Request::Mac(Cow::Borrowed(&self.profile.mac))).chain(
            self.profile
                .images
                .iter()
                .map(|image| Request::Image(Cow::Borrowed(image))),
        )
    }

    /// Starts a virtual Mac for the identity `identifier`, restoring `provisioning_state`
    /// (empty for an identity not provisioned yet).
    pub fn open(&self, identifier: [u8; 16], provisioning_state: &[u8]) -> Result<Context> {
        self.open_in(&adi::locate()?, identifier, provisioning_state)
    }

    /// [`Anisette::open`] with another compote-adi than the one compote finds.
    #[doc(hidden)]
    pub fn open_in(
        &self,
        program: &Path,
        identifier: [u8; 16],
        provisioning_state: &[u8],
    ) -> Result<Context> {
        let mut program = Program::start(program, Limits::default())?;
        for request in self.preparation() {
            program.ask(&request)?;
        }
        program.ask(&Request::Open {
            identifier,
            state: provisioning_state.into(),
        })?;
        Ok(Context { program })
    }

    /// Provisions a new identity: `exchange` sends the client challenge (`cpim`) to Apple
    /// and returns its reply (`ptm`, `tk`). Returns the provisioning state to persist.
    pub fn provision(
        &self,
        identifier: [u8; 16],
        server_challenge: &[u8],
        exchange: impl FnOnce(&[u8]) -> Result<(Vec<u8>, Vec<u8>)>,
    ) -> Result<Vec<u8>> {
        self.open(identifier, &[])?
            .provision(server_challenge, exchange)
    }
}

/// A running virtual Mac, in a process of its own that ends with this value.
pub struct Context {
    program: Program,
}

impl Context {
    /// A new one-time password, and the provisioning state to persist before the next one.
    /// Fails with [`Error::is_not_provisioned`] for an identity not provisioned yet.
    pub fn request_otp(&mut self) -> Result<Otp> {
        match self.program.ask(&Request::Otp)? {
            Reply::Otp {
                machine_id,
                password,
                state,
            } => Ok(Otp {
                machine_id,
                password,
                provisioning_state: state,
            }),
            _ => Err(adi::unexpected()),
        }
    }

    #[doc(hidden)]
    pub fn provision(
        &mut self,
        server_challenge: &[u8],
        exchange: impl FnOnce(&[u8]) -> Result<(Vec<u8>, Vec<u8>)>,
    ) -> Result<Vec<u8>> {
        let start = Request::Start {
            challenge: server_challenge.into(),
        };
        let Reply::Started { session, answer } = self.program.ask(&start)? else {
            return Err(adi::unexpected());
        };
        let (ptm, tk) = exchange(&answer)?;
        let end = Request::End {
            session,
            ptm: ptm.into(),
            tk: tk.into(),
        };
        match self.program.ask(&end)? {
            Reply::Ended { state } => Ok(state),
            _ => Err(adi::unexpected()),
        }
    }
}

/// An Anisette one-time password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Otp {
    /// `X-Apple-I-MD-M`, before base64.
    pub machine_id: Vec<u8>,
    /// `X-Apple-I-MD`, before base64.
    pub password: Vec<u8>,
    /// The state to persist before the identity's next request.
    pub provisioning_state: Vec<u8>,
}

impl Otp {
    /// The Anisette headers sent with Apple authentication requests. `routing_info` is
    /// the `X-Apple-I-MD-RINFO` Apple returned when the identity was provisioned.
    pub fn headers(&self, identifier: [u8; 16], routing_info: u64) -> Headers {
        headers::otp_headers(self, identifier, routing_info, SystemInfo::current())
    }
}
