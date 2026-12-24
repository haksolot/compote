//! Apple ID login and the developer services a development build needs: register the
//! device, get a development certificate, register App IDs and download their profiles.
//!
//! GrandSlam and the Xcode developer API (QH65B2) come from isideload; the Anisette headers
//! from compote-anisette, on this machine (see [`anisette_server`]).

pub mod anisette_server;
mod identity;
pub mod token;

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, anyhow, bail};
use compote_anisette::{Anisette, SystemInfo};
use isideload::SideloadError;
use isideload::anisette::remote_v3::RemoteV3AnisetteProvider;
use isideload::anisette::{AnisetteClientInfo, AnisetteDataGenerator};
use isideload::auth::apple_account::{
    AppToken, AppleAccount, TwoFactorCallbackParams, TwoFactorCallbackResponse,
};
use isideload::auth::grandslam::GrandSlam;
use isideload::dev::developer_session::{
    AppId, AppIdsApi, DeveloperDeviceType, DeveloperSession, DeveloperTeam, DevelopmentCertificate,
    DevicesApi, ListAppIdsResponse, TeamsApi,
};
use isideload::sideload::builder::MaxCertsBehavior;
use isideload::sideload::cert_identity::CertificateIdentity;
use isideload::util::storage::SideloadingStorage;
use rootcause::Report;

use self::identity::Identity;
use crate::appid::{self, Added, Apple, limits::APP_ID_LIMIT};

pub use token::XcodeToken;

/// The machine name development certificates are created under, and found again by.
pub const MACHINE_NAME: &str = "compote";

/// Turns an isideload report into an anyhow error, keeping its whole chain.
fn report(error: Report) -> anyhow::Error {
    match login_refused(&error) {
        true => LoginRefused(error.to_string()).into(),
        false => anyhow!("{error}"),
    }
}

/// Apple no longer takes the saved login: only logging in again helps.
#[derive(Debug)]
pub struct LoginRefused(String);

impl std::fmt::Display for LoginRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoginRefused {}

/// Apple's code for "Your session has expired. Please log in."
const SESSION_EXPIRED: i64 = 1100;

fn login_refused(error: &Report) -> bool {
    error.iter_reports().any(|node| {
        let refused = match node.downcast_current_context::<SideloadError>() {
            Some(SideloadError::DeveloperError(code, _)) => *code == SESSION_EXPIRED,
            Some(SideloadError::AuthWithMessage(..)) => true,
            _ => false,
        };
        let status = node
            .downcast_current_context::<reqwest::Error>()
            .and_then(|error| error.status());
        refused || status == Some(reqwest::StatusCode::UNAUTHORIZED)
    })
}

/// isideload's storage, as files under `<config>/isideload`: the Anisette provisioning
/// state and the development certificate's private key (one per Apple ID).
pub struct FileStorage {
    root: PathBuf,
}

impl FileStorage {
    pub fn new(config: &Path) -> Self {
        Self {
            root: config.join("isideload"),
        }
    }

    fn path(&self, key: &str) -> PathBuf {
        key.split('/')
            .filter(|part| !part.is_empty() && *part != "." && *part != "..")
            .fold(self.root.clone(), |path, part| path.join(part))
    }
}

impl SideloadingStorage for FileStorage {
    fn store(&self, key: &str, value: &str) -> Result<(), Report> {
        self.store_data(key, value.as_bytes())
    }

    fn retrieve(&self, key: &str) -> Result<Option<String>, Report> {
        Ok(self
            .retrieve_data(key)?
            .map(|data| String::from_utf8_lossy(&data).into_owned()))
    }

    fn delete(&self, key: &str) -> Result<bool, Report> {
        match std::fs::remove_file(self.path(key)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(Report::new_sendsync(e).into_dynamic()),
        }
    }

    fn store_data(&self, key: &str, value: &[u8]) -> Result<(), Report> {
        crate::paths::write_private(&self.path(key), value).map_err(|e| {
            Report::new_sendsync(std::io::Error::other(format!("{e:#}"))).into_dynamic()
        })
    }

    fn retrieve_data(&self, key: &str) -> Result<Option<Vec<u8>>, Report> {
        match std::fs::read(self.path(key)) {
            Ok(data) => Ok(Some(data)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Report::new_sendsync(e).into_dynamic()),
        }
    }
}

/// Local Anisette for one identity, served to isideload.
struct LocalAnisette {
    system: SystemInfo,
    client_info: AnisetteClientInfo,
    url: String,
}

impl LocalAnisette {
    fn start(identity: &Identity) -> Result<Self> {
        // First, so that nothing is downloaded or asked for when it can't be used.
        compote_anisette::check_program()?;
        // Every login and every developer service needs these headers: no test goes further.
        compote_anisette::not_in_a_test()?;
        let anisette = match Anisette::load() {
            Ok(anisette) => anisette,
            Err(_) => {
                // First use: fetch the Apple assets, about 215 MB read from Apple's restore
                // image, each checked against its pinned SHA-256 before it is written.
                let directory = compote_anisette::default_anisette_directory()
                    .context("Cannot locate compote's cache directory")?;
                let directory = Anisette::assets_directory(&directory);
                eprintln!(
                    "Downloading the Apple files local Anisette runs (about 215 MB, once) into {}...",
                    directory.display()
                );
                let report = compote_anisette::install_assets(&directory)
                    .context("Could not download the Apple files local Anisette needs")?;
                eprintln!(
                    "Installed {} files ({:.0} MB downloaded).",
                    report.installed.len(),
                    report.downloaded as f64 / 1e6
                );
                Anisette::load().context("Could not load local Anisette")?
            }
        };
        let anisette = anisette.with_model(&identity.model());
        let system = anisette.system().clone();
        let client_info = AnisetteClientInfo {
            client_info: system.client_info(),
            user_agent: system.akd_user_agent(),
        };
        let url = anisette_server::start(anisette)?;
        Ok(Self {
            system,
            client_info,
            url,
        })
    }

    fn provider(&self, identity: &Identity) -> Result<RemoteV3AnisetteProvider> {
        Ok(
            RemoteV3AnisetteProvider::new(
                &self.url,
                Box::new(identity.storage()?),
                "0".to_string(),
            )
            .map_err(report)?
            .set_client_info_override(Some(self.client_info.clone())),
        )
    }
}

/// The Anisette headers this machine sends Apple, as Swift's `ds anisette` prints them: the
/// one-time password and machine ID of the provisioned identity (provisioned first if needed),
/// with the device headers compote-anisette describes the Mac with.
pub async fn anisette_headers(config: &Path) -> Result<BTreeMap<String, String>> {
    let identity = Identity::saved(config);
    let anisette = LocalAnisette::start(&identity)?;
    let grandslam = Arc::new(
        GrandSlam::new(anisette.client_info.clone(), false, None)
            .await
            .map_err(report)?,
    );
    let mut generator = AnisetteDataGenerator::new(Arc::new(tokio::sync::RwLock::new(
        anisette.provider(&identity)?,
    )));
    let data = generator
        .get_anisette_data(grandslam)
        .await
        .map_err(report)?;
    let mut headers: BTreeMap<String, String> = data.get_headers().into_iter().collect();
    headers.insert("X-Apple-I-MD-RINFO".into(), data.routing_info.clone());
    let identifier = headers
        .get("X-Mme-Device-Id")
        .and_then(|id| parse_uuid(id))
        .context("The Anisette data has no device ID")?;
    merge_device_headers(
        &mut headers,
        compote_anisette::device_headers(identifier, &anisette.system),
    );
    Ok(headers)
}

/// Adds the device headers Swift's `AnisetteData.dictionary` has to the Anisette ones: those
/// already there (`X-Mme-Device-Id`, as isideload formats it) stay, and the serial number,
/// which Swift does not list, is left out.
fn merge_device_headers(headers: &mut BTreeMap<String, String>, device: compote_anisette::Headers) {
    for (key, value) in device {
        if key != "X-Apple-I-SRL-NO" && !headers.keys().any(|k| k.eq_ignore_ascii_case(&key)) {
            headers.insert(key, value);
        }
    }
}

fn parse_uuid(text: &str) -> Option<[u8; 16]> {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    let mut bytes = [0u8; 16];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(bytes)
}

/// Forgets the "pseudo-device" compote presents to Apple: the Anisette provisioning state, so
/// the next login provisions a new device and asks for two-factor authentication again, as
/// Swift's `auth logout --reset-2fa`. `false` when there was none.
pub fn forget_device(config: &Path) -> Result<bool> {
    Identity::saved(config).forget()
}

pub fn runtime() -> Result<tokio::runtime::Runtime> {
    // isideload's reqwest is built without a rustls provider of its own.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    Ok(tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?)
}

/// Whether a failed login is worth retrying: Apple's login service intermittently answers
/// 502, 503 or 504, as the Swift implementation's retry handles.
fn is_transient(error: &str) -> bool {
    [
        "502 Bad Gateway",
        "503 Service Unavailable",
        "504 Gateway Timeout",
    ]
    .iter()
    .any(|status| error.contains(status))
}

/// Apple's code for "This action could not be completed due to possible environment mismatch."
const ENVIRONMENT_MISMATCH: i64 = -29004;

const MISMATCH_HELP: &str = "Apple refused the login (-29004, \"possible environment \
mismatch\"). This is not about your password. Since December 2026 Apple refuses many of the \
device identities that tools like compote make up. Wait a few minutes, then run \
`compote auth login` again. A login that was saved before is kept.";

/// How many identities one login may show Apple. It refuses about half of the new ones.
const IDENTITIES: usize = 6;

/// Whether Apple refused the identity alone: at the first request, before anything made from
/// the password is sent. Later, a new identity would only ask for another two-factor code.
fn identity_refused(error: &Report, challenged: bool) -> bool {
    !challenged
        && mismatch(error)
        && error
            .to_string()
            .contains("GrandSlam error during initial login request")
}

fn mismatch(error: &Report) -> bool {
    error.iter_reports().any(|node| {
        matches!(
            node.downcast_current_context::<SideloadError>(),
            Some(SideloadError::AuthWithMessage(ENVIRONMENT_MISMATCH, _))
        )
    })
}

/// Logs in with a password and, when asked, a two-factor code; returns the token to save.
///
/// `two_factor` answers Apple's two-factor challenge. A transient server error before the
/// challenge is retried, up to 5 attempts; after it, retrying would send a new code, so it
/// is reported instead. An identity that Apple refuses is replaced, [`IDENTITIES`] in all.
pub async fn login<F, Fut>(
    config: &Path,
    apple_id: &str,
    password: &str,
    two_factor: F,
    choose_team: impl Fn(&[DeveloperTeam]) -> Result<usize>,
) -> Result<(XcodeToken, DeveloperTeam)>
where
    F: Fn(TwoFactorCallbackParams) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<TwoFactorCallbackResponse, Report>> + Send + 'static,
{
    let mut identity = Identity::saved(config);
    if !identity.exists() {
        identity = Identity::new(config)?;
    }
    let mut anisette = LocalAnisette::start(&identity)?;
    let mut identities = 1;
    let mut attempt = 0;
    let mut account = loop {
        attempt += 1;
        let challenged = Arc::new(AtomicBool::new(false));
        let callback = {
            let challenged = challenged.clone();
            let two_factor = two_factor.clone();
            move |params| {
                challenged.store(true, Ordering::SeqCst);
                two_factor(params)
            }
        };
        let mut account = AppleAccount::builder(apple_id)
            .anisette_provider(anisette.provider(&identity)?)
            .build()
            .await
            .map_err(report)?;
        match account.login(password, callback).await {
            Ok(()) => break account,
            Err(error) => {
                let text = format!("{error}");
                if attempt < 5 && !challenged.load(Ordering::SeqCst) && is_transient(&text) {
                    eprintln!("Apple's login service is unavailable, retrying ({attempt}/5)...");
                    tokio::time::sleep(std::time::Duration::from_secs(attempt * 2)).await;
                    continue;
                }
                if identities < IDENTITIES
                    && identity_refused(&error, challenged.load(Ordering::SeqCst))
                {
                    identities += 1;
                    eprintln!(
                        "Apple refused compote's device identity, trying a new one ({identities}/{IDENTITIES})..."
                    );
                    identity = Identity::new(config)?;
                    anisette = LocalAnisette::start(&identity)?;
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    continue;
                }
                return Err(match mismatch(&error) {
                    true => anyhow!(MISMATCH_HELP),
                    false => anyhow!("{text}"),
                });
            }
        }
    };
    let app_token: AppToken = account.get_app_token("xcode.auth").await.map_err(report)?;
    let adsid = account
        .spd
        .as_ref()
        .and_then(|spd| spd.get("adsid"))
        .and_then(|v| v.as_string())
        .context("Apple's login response has no adsid")?
        .to_owned();
    let mut session = DeveloperSession::from_account(&mut account)
        .await
        .map_err(report)?;
    let teams = session.list_teams().await.map_err(report)?;
    if teams.is_empty() {
        bail!(
            "This Apple ID has no developer team. Sign in once at https://developer.apple.com to accept the agreement."
        );
    }
    let team = teams[choose_team(&teams)?].clone();
    let token = XcodeToken::new(
        apple_id,
        &adsid,
        &app_token.token,
        app_token.expiry,
        &team.team_id,
    );
    identity.keep(config)?;
    Ok((token, team))
}

/// A developer session restored from a saved token, without the password.
pub struct Developer {
    pub session: DeveloperSession,
    pub team: DeveloperTeam,
    pub apple_id: String,
    config: PathBuf,
}

impl Developer {
    pub async fn restore(config: &Path, token: &XcodeToken) -> Result<Self> {
        if token.is_expired() {
            bail!("Your login has expired. Log in again with `compote auth login`.");
        }
        let identity = Identity::saved(config);
        let anisette = LocalAnisette::start(&identity)?;
        let grandslam = Arc::new(
            GrandSlam::new(anisette.client_info.clone(), false, None)
                .await
                .map_err(report)?,
        );
        let generator = AnisetteDataGenerator::new(Arc::new(tokio::sync::RwLock::new(
            anisette.provider(&identity)?,
        )));
        let app_token = AppToken {
            token: token.token.clone(),
            duration: 0,
            expiry: (token.expiry_unix() * 1000.0) as u64,
        };
        let mut session =
            DeveloperSession::new(app_token, token.adsid.clone(), grandslam, generator);
        let teams = session.list_teams().await.map_err(report)?;
        let team = teams
            .into_iter()
            .find(|t| t.team_id == token.team_id)
            .ok_or_else(|| LoginRefused(
                "The team saved with your login is no longer available. Log in again with `compote auth login`.".into(),
            ))?;
        Ok(Self {
            session,
            team,
            apple_id: token.apple_id.clone(),
            config: config.to_owned(),
        })
    }

    /// The development certificate and its key: the one this machine made before if Apple
    /// still has it, else a new one. At the team's certificate limit, `revoke` picks which
    /// certificates to revoke (their serial numbers), or `None` to stop.
    pub async fn certificate<R, Fut>(&mut self, revoke: R) -> Result<SigningIdentity>
    where
        R: Fn(Vec<DevelopmentCertificate>) -> Fut + Send + Sync,
        Fut: Future<Output = Result<Option<Vec<String>>, Report>> + Send,
    {
        let storage = FileStorage::new(&self.config);
        let identity = CertificateIdentity::retrieve(
            MACHINE_NAME,
            &self.apple_id,
            &mut self.session,
            &self.team,
            &storage,
            &MaxCertsBehavior::Prompt(revoke),
        )
        .await
        .map_err(report)?;
        SigningIdentity::from_isideload(&identity)
    }

    /// Downloads the development profile of `app_id`.
    pub async fn profile(&mut self, app_id: &AppId) -> Result<Vec<u8>> {
        let profile = self
            .session
            .download_team_provisioning_profile(&self.team, app_id, DeveloperDeviceType::Ios)
            .await
            .map_err(report)?;
        Ok(profile.encoded_profile.as_ref().to_vec())
    }
}

/// Everything is asked for iOS, for a watch too: Apple took a watch as a device of the iOS
/// platform, and signs watch apps with iOS profiles (TASK-2cfa).
impl Apple for Developer {
    async fn devices(&mut self) -> Result<Vec<String>> {
        let devices = self
            .session
            .list_devices(&self.team, DeveloperDeviceType::Ios)
            .await
            .map_err(report)?;
        Ok(devices.into_iter().map(|d| d.device_number).collect())
    }

    async fn register(&mut self, udid: &str, name: &str) -> Result<()> {
        self.session
            .ensure_device_registered(&self.team, name, udid, DeveloperDeviceType::Ios)
            .await
            .map_err(report)
    }

    async fn list(&mut self) -> Result<ListAppIdsResponse> {
        self.session
            .list_app_ids(&self.team, DeveloperDeviceType::Ios)
            .await
            .map_err(report)
    }

    async fn add(&mut self, name: &str, identifier: &str) -> Result<Added> {
        let added = self
            .session
            .add_app_id(&self.team, name, identifier, DeveloperDeviceType::Ios)
            .await;
        match added {
            Ok(id) => Ok(Added::Made(id)),
            Err(error) if developer_error(&error) == Some(APP_ID_LIMIT) => Ok(Added::LimitReached),
            Err(error) => Err(report(error).context(format!(
                "Could not register the App ID {}",
                appid::short(identifier)
            ))),
        }
    }
}

/// The code of Apple's developer services in `error`, if they are what refused.
fn developer_error(error: &Report) -> Option<i64> {
    error.iter_reports().find_map(
        |node| match node.downcast_current_context::<SideloadError>() {
            Some(SideloadError::DeveloperError(code, _)) => Some(*code),
            _ => None,
        },
    )
}

/// A development certificate and its private key, as compote-sign takes them.
pub struct SigningIdentity {
    pub certificate_der: Vec<u8>,
    pub private_key_pem: Vec<u8>,
}

impl SigningIdentity {
    fn from_isideload(identity: &CertificateIdentity) -> Result<Self> {
        use rsa::pkcs8::EncodePrivateKey;
        use x509_cert::der::Encode;
        Ok(Self {
            certificate_der: identity.certificate.to_der()?,
            private_key_pem: identity
                .private_key
                .to_pkcs8_pem(rsa::pkcs8::LineEnding::LF)?
                .as_bytes()
                .to_vec(),
        })
    }
}

/// The App ID compote registers for `bundle_id`, as the Swift implementation's
/// `ProvisioningIdentifiers.registeredIdentifier`: `XTL-<team>.<bundle>`, an existing
/// `XTL-` prefix replaced rather than stacked.
pub fn registered_identifier(bundle_id: &str, team_id: &str) -> String {
    let sanitized = match bundle_id.strip_prefix("XTL-") {
        Some(rest) => rest.split_once('.').map_or("", |(_, b)| b),
        None => bundle_id,
    };
    let prefix = team_id.split('-').next().unwrap_or(team_id).to_uppercase();
    format!("XTL-{prefix}.{sanitized}")
}

/// The App ID's display name, as Swift names it: `XTool <bundle with spaces>`.
pub fn app_id_name(bundle_id: &str) -> String {
    format!("XTool {}", bundle_id.replace('.', " "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registered_identifier_matches_swift() {
        assert_eq!(
            registered_identifier("dev.haksolot.Hello", "TEAMID1234"),
            "XTL-TEAMID1234.dev.haksolot.Hello"
        );
        assert_eq!(
            registered_identifier("XTL-TEAMID1234.dev.haksolot.Hello", "TEAMID1234"),
            "XTL-TEAMID1234.dev.haksolot.Hello"
        );
    }

    #[test]
    fn an_environment_mismatch_is_told_from_a_wrong_password() {
        use rootcause::prelude::ResultExt;
        let error_at = |stage: &'static str, code, message: &str| {
            let refused = SideloadError::AuthWithMessage(code, message.into());
            let result: Result<(), Report> = Err(Report::new_sendsync(refused).into_dynamic());
            let error = result
                .context(stage)
                .context("Failed to log in to Apple ID");
            error.unwrap_err().into_dynamic()
        };
        let first = "GrandSlam error during initial login request";
        let error = |code, message: &str| error_at(first, code, message);
        assert!(mismatch(&error(-29004, "possible environment mismatch")));
        assert!(!mismatch(&error(-20101, "incorrect password (-29004)")));

        // Only the first request's refusal is worth a new identity, and not once a code is asked.
        assert!(identity_refused(&error(-29004, "mismatch"), false));
        assert!(!identity_refused(&error(-29004, "mismatch"), true));
        assert!(!identity_refused(
            &error(-20101, "incorrect password"),
            false
        ));
        let proof = error_at(
            "GrandSlam error during proof login request",
            -29004,
            "mismatch",
        );
        assert!(mismatch(&proof) && !identity_refused(&proof, false));
    }

    #[test]
    fn apple_s_code_is_found_under_the_context_isideload_adds() {
        use rootcause::prelude::ResultExt;
        let refused = SideloadError::DeveloperError(9120, "Your maximum App ID limit".into());
        let result: Result<(), Report> = Err(Report::new_sendsync(refused).into_dynamic());
        let error = result
            .context("Failed to add developer app ID")
            .unwrap_err();
        assert_eq!(developer_error(&error.into_dynamic()), Some(APP_ID_LIMIT));
        let other = Report::new_sendsync(std::io::Error::other("9120")).into_dynamic();
        assert_eq!(developer_error(&other), None);
    }

    #[test]
    fn a_refused_login_is_told_from_other_errors() {
        use rootcause::prelude::ResultExt;
        let error = |error: SideloadError| {
            let result: Result<(), Report> = Err(Report::new_sendsync(error).into_dynamic());
            let error = result
                .context("Failed to list developer teams")
                .unwrap_err();
            report(error.into_dynamic()).context("more")
        };
        let expired = SideloadError::DeveloperError(1100, "Your session has expired.".into());
        assert!(error(expired).is::<LoginRefused>());
        let limit = SideloadError::DeveloperError(APP_ID_LIMIT, "limit".into());
        assert!(!error(limit).is::<LoginRefused>());
        let network = Report::new_sendsync(std::io::Error::other("no route")).into_dynamic();
        assert!(!report(network).is::<LoginRefused>());
    }

    #[test]
    fn transient_errors() {
        assert!(is_transient(
            "HTTP status server error (503 Service Unavailable) for url"
        ));
        assert!(!is_transient("-20101 Incorrect password"));
    }

    #[test]
    fn forgetting_the_device_removes_the_anisette_state_only() {
        let dir = tempfile::tempdir().unwrap();
        let storage = FileStorage::new(dir.path());
        let key = isideload::anisette::remote_v3::ANISETTE_STATE_KEY;
        storage.store_data(key, b"state").unwrap();
        storage.store_data("other", b"keep").unwrap();
        assert!(forget_device(dir.path()).unwrap());
        assert!(storage.retrieve_data(key).unwrap().is_none());
        assert!(storage.retrieve_data("other").unwrap().is_some());
        assert!(!forget_device(dir.path()).unwrap());
    }

    #[test]
    fn anisette_headers_are_swift_s_nine() {
        let mut headers = BTreeMap::from([
            ("X-Apple-I-MD".to_owned(), "otp".to_owned()),
            ("X-Apple-I-MD-M".to_owned(), "m".to_owned()),
            ("X-Apple-I-MD-RINFO".to_owned(), "1".to_owned()),
            ("X-Mme-Device-Id".to_owned(), "kept".to_owned()),
        ]);
        merge_device_headers(
            &mut headers,
            compote_anisette::device_headers([0; 16], SystemInfo::current()),
        );
        assert_eq!(
            headers.keys().collect::<Vec<_>>(),
            [
                "X-Apple-I-Client-Time",
                "X-Apple-I-MD",
                "X-Apple-I-MD-LU",
                "X-Apple-I-MD-M",
                "X-Apple-I-MD-RINFO",
                "X-Apple-I-TimeZone",
                "X-Apple-Locale",
                "X-MMe-Client-Info",
                "X-Mme-Device-Id",
            ]
        );
        assert_eq!(headers["X-Mme-Device-Id"], "kept");
    }

    #[test]
    fn parses_device_ids() {
        assert_eq!(
            parse_uuid("12345678-9abc-def0-0102-030405060708"),
            Some([
                0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 1, 2, 3, 4, 5, 6, 7, 8
            ])
        );
        assert_eq!(parse_uuid("1234"), None);
    }

    #[test]
    fn file_storage_keeps_keys_inside_its_root() {
        let dir = tempfile::tempdir().unwrap();
        let storage = FileStorage::new(dir.path());
        storage.store_data("abc/key", b"secret").unwrap();
        assert_eq!(
            storage.retrieve_data("abc/key").unwrap().unwrap(),
            b"secret"
        );
        assert!(storage.path("../../x").starts_with(dir.path()));
        assert!(storage.delete("abc/key").unwrap());
        assert!(storage.retrieve_data("abc/key").unwrap().is_none());
    }
}
