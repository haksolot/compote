//! Code signing for compote.
//!
//! Signs an `.app` and the bundles nested in it (app extensions, a watch app)
//! with a certificate, a provisioning profile per bundle and entitlements per
//! bundle, through the pure-Rust `apple-codesign` crate. It reproduces what the
//! Swift implementation does in `AutoSigner` and `RCodesignSigner`: rewrite each
//! bundle's identifier, embed its profile, then sign the whole tree recursively
//! with entitlements scoped by bundle-relative path.
//!
//! Nothing here touches the network: no timestamp server is configured and
//! notarization is compiled out (ADR-3c99). Everything is plain filesystem work,
//! so it behaves the same on Linux, Windows and macOS (ADR-594c).

use std::{
    collections::BTreeMap,
    fs,
    io::Cursor,
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

use apple_codesign::{
    MachFile, SettingsScope, SignatureReader, SigningSettings, UnifiedSigner,
    cryptography::InMemoryPrivateKey,
};
use x509_certificate::{CapturedX509Certificate, InMemorySigningKeyPair, Sign};
use zeroize::Zeroizing;

/// The file name a provisioning profile takes inside an iOS bundle.
pub const EMBEDDED_PROFILE: &str = "embedded.mobileprovision";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid signing certificate: {0}")]
    Certificate(String),
    #[error("invalid private key: {0}")]
    PrivateKey(String),
    #[error("the private key does not match the signing certificate")]
    KeyMismatch,
    #[error("invalid provisioning profile: {0}")]
    Profile(String),
    #[error("invalid entitlements: {0}")]
    Entitlements(String),
    #[error("bundle path must be a normalized path relative to the app: {0:?}")]
    BundlePath(String),
    #[error("no bundle at {0}")]
    MissingBundle(PathBuf),
    #[error("{path}: {message}")]
    InfoPlist { path: PathBuf, message: String },
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("apple-codesign: {0}")]
    Codesign(Box<apple_codesign::AppleCodesignError>),
}

impl From<apple_codesign::AppleCodesignError> for Error {
    fn from(e: apple_codesign::AppleCodesignError) -> Self {
        Self::Codesign(Box::new(e))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_owned(),
        source,
    }
}

/// Who signs: a development certificate and its key, or nobody (ad-hoc).
pub enum Identity {
    AdHoc,
    Certificate(Box<SigningIdentity>),
}

/// A certificate with its matching private key, checked against each other on
/// construction so a mismatched pair fails before any file is modified.
pub struct SigningIdentity {
    key: InMemorySigningKeyPair,
    certificate: CapturedX509Certificate,
    time: Option<SystemTime>,
}

impl SigningIdentity {
    /// `certificate` is DER (PEM is accepted too); `private_key_pem` is one
    /// unencrypted PKCS#8 (`PRIVATE KEY`) or PKCS#1 (`RSA PRIVATE KEY`) block.
    pub fn new(certificate: &[u8], private_key_pem: &[u8]) -> Result<Self> {
        let certificate = if certificate.starts_with(b"-----BEGIN") {
            CapturedX509Certificate::from_pem(certificate)
        } else {
            CapturedX509Certificate::from_der(certificate.to_vec())
        }
        .map_err(|e| Error::Certificate(e.to_string()))?;

        let mut blocks =
            pem::parse_many(private_key_pem).map_err(|e| Error::PrivateKey(e.to_string()))?;
        if blocks.len() != 1 {
            return Err(Error::PrivateKey(
                "the PEM must contain exactly one key".into(),
            ));
        }
        let block = blocks.remove(0);
        let tag = block.tag().to_owned();
        let der = Zeroizing::new(block.into_contents());
        let key = match tag.as_str() {
            "PRIVATE KEY" => InMemoryPrivateKey::from_pkcs8_der(&*der),
            "RSA PRIVATE KEY" => InMemoryPrivateKey::from_pkcs1_der(&*der),
            other => {
                return Err(Error::PrivateKey(format!(
                    "expected an unencrypted PKCS#8 or PKCS#1 key, found {other:?}"
                )));
            }
        }
        .map_err(|e| Error::PrivateKey(e.to_string()))?;
        let key =
            InMemorySigningKeyPair::try_from(key).map_err(|e| Error::PrivateKey(e.to_string()))?;
        if key.key_algorithm() != certificate.key_algorithm()
            || key.public_key_data() != certificate.public_key_data()
        {
            return Err(Error::KeyMismatch);
        }
        Ok(Self {
            key,
            certificate,
            time: None,
        })
    }

    /// Dates the signatures `time`, instead of when they are made: an app that did not change
    /// is then signed to the same bytes.
    pub fn at(mut self, time: SystemTime) -> Self {
        self.time = Some(time);
        self
    }

    pub fn certificate(&self) -> &CapturedX509Certificate {
        &self.certificate
    }
}

/// What to do to one bundle of the app before it is signed.
#[derive(Debug, Clone, Default)]
pub struct BundleSigning {
    /// New `CFBundleIdentifier`, written to the bundle's Info.plist, and wherever another
    /// listed bundle names this one: a watch app names its iPhone app.
    pub bundle_id: Option<String>,
    /// Raw provisioning profile, written as `embedded.mobileprovision`.
    pub profile: Option<Vec<u8>>,
    /// Entitlements to sign the bundle's executable with. `None` keeps
    /// apple-codesign's default, which carries over the existing signature's.
    pub entitlements: Option<plist::Dictionary>,
}

/// Signs `app` in place.
///
/// `bundles` is keyed by path relative to `app`: `""` for the app itself,
/// `"PlugIns/Widget.appex"` for an extension. Every bundle nested in the app is
/// signed, listed or not; listing one only adds a bundle identifier, a profile
/// or entitlements to it. Signing in place is not transactional: on failure the
/// bundle may be left partly modified, so sign a copy you can throw away.
pub fn sign_app(
    app: &Path,
    identity: &Identity,
    bundles: &BTreeMap<String, BundleSigning>,
) -> Result<()> {
    if !app.is_dir() {
        return Err(Error::MissingBundle(app.to_owned()));
    }
    // Validate everything first, so that a typo fails before a file changes.
    let mut scoped = Vec::new();
    for (path, bundle) in bundles {
        let scope = bundle_scope(path)?;
        let dir = if path.is_empty() {
            app.to_owned()
        } else {
            app.join(path)
        };
        if !dir.join("Info.plist").is_file() {
            return Err(Error::MissingBundle(dir));
        }
        let entitlements = bundle
            .entitlements
            .as_ref()
            .map(|e| {
                let mut xml = Vec::new();
                plist::Value::Dictionary(e.clone())
                    .to_writer_xml(&mut xml)
                    .map_err(|e| Error::Entitlements(e.to_string()))?;
                String::from_utf8(xml).map_err(|e| Error::Entitlements(e.to_string()))
            })
            .transpose()?;
        scoped.push((dir, scope, bundle, entitlements));
    }

    let mut settings = SigningSettings::default();
    if let Identity::Certificate(identity) = identity {
        settings.set_signing_key(&identity.key, identity.certificate.clone());
        settings.chain_apple_certificates();
        settings.set_team_id_from_signing_certificate();
        if let Some(time) = identity.time {
            settings.set_signing_time(time.into());
        }
    }
    for (_, scope, _, entitlements) in &scoped {
        if let Some(xml) = entitlements {
            settings.set_entitlements_xml(scope.clone(), xml)?;
        }
    }

    let mut renamed = BTreeMap::new();
    for (dir, _, bundle, _) in &scoped {
        if let Some(id) = &bundle.bundle_id
            && let Some(former) = InfoPlist::read(&dir.join("Info.plist"))?.identifier()
        {
            renamed.insert(former.to_owned(), id.as_str());
        }
    }
    for (dir, _, bundle, _) in &scoped {
        let mut info = InfoPlist::read(&dir.join("Info.plist"))?;
        if info.rename(bundle.bundle_id.as_deref(), &renamed) {
            info.write()?;
        }
        if let Some(profile) = &bundle.profile {
            let target = dir.join(EMBEDDED_PROFILE);
            fs::write(&target, profile).map_err(io(&target))?;
        }
    }

    // apple-codesign rewrites files in place; files copied out of a read-only
    // tree (an SDK, a package cache) would make it fail half way. Lift the
    // read-only flag for the duration and put it back afterwards.
    let readonly = make_writable(app)?;
    let signed = UnifiedSigner::new(settings).sign_path(app, app);
    for path in &readonly {
        set_readonly(path, true)?;
    }
    signed?;
    Ok(())
}

/// The relative paths of the bundles nested in `app` that are signed
/// separately (`.appex`, `.app`, `.framework`, `.xctest`), deepest first.
pub fn nested_bundles(app: &Path) -> Result<Vec<String>> {
    let mut found = Vec::new();
    walk(app, &mut |path, is_dir| {
        if !is_dir || path == app {
            return;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if matches!(ext, "appex" | "app" | "framework" | "xctest")
            && path.join("Info.plist").is_file()
            && let Ok(rel) = path.strip_prefix(app)
        {
            found.push(relative_string(rel));
        }
    })?;
    found.sort_by(|a, b| {
        b.matches('/')
            .count()
            .cmp(&a.matches('/').count())
            .then(a.cmp(b))
    });
    Ok(found)
}

/// The plist dictionary inside a provisioning profile (a CMS SignedData blob).
/// The CMS signature is not verified: the device does that at install.
pub fn decode_profile(profile: &[u8]) -> Result<plist::Dictionary> {
    let signed = cryptographic_message_syntax::SignedData::parse_ber(profile)
        .map_err(|e| Error::Profile(e.to_string()))?;
    let content = signed
        .signed_content()
        .ok_or_else(|| Error::Profile("the CMS envelope carries no content".into()))?;
    plist::Value::from_reader(Cursor::new(content))
        .map_err(|e| Error::Profile(e.to_string()))?
        .into_dictionary()
        .ok_or_else(|| Error::Profile("the content is not a plist dictionary".into()))
}

/// The `Entitlements` dictionary a provisioning profile grants. Signing with
/// these as they are is what a development build does.
pub fn profile_entitlements(profile: &[u8]) -> Result<plist::Dictionary> {
    decode_profile(profile)?
        .remove("Entitlements")
        .and_then(plist::Value::into_dictionary)
        .ok_or_else(|| Error::Profile("no Entitlements dictionary".into()))
}

/// The entitlements an executable, or a bundle's main executable, is signed
/// with; `None` when it is unsigned or signed without entitlements. The
/// signature's trust is not checked.
pub fn read_entitlements(path: &Path) -> Result<Option<plist::Dictionary>> {
    let data = match SignatureReader::from_path(path)? {
        SignatureReader::MachO(_, data) => data,
        SignatureReader::Bundle(bundle) => {
            let name = bundle
                .main_executable()
                .map_err(|e| Error::InfoPlist {
                    path: path.join("Info.plist"),
                    message: e.to_string(),
                })?
                .ok_or_else(|| Error::InfoPlist {
                    path: path.join("Info.plist"),
                    message: "no CFBundleExecutable".into(),
                })?;
            let executable = if bundle.shallow() {
                bundle.resolve_path(name)
            } else {
                bundle.resolve_path(Path::new("MacOS").join(name))
            };
            fs::read(&executable).map_err(io(&executable))?
        }
        _ => {
            return Err(Error::Entitlements(format!(
                "{} is neither a Mach-O file nor a bundle",
                path.display()
            )));
        }
    };
    let file = MachFile::parse(&data)?;
    let macho = file.nth_macho(0)?;
    let Some(signature) = macho.code_signature()? else {
        return Ok(None);
    };
    let value = if let Some(xml) = signature.entitlements()? {
        plist::Value::from_reader(Cursor::new(xml.as_str().as_bytes()))
            .map_err(|e| Error::Entitlements(e.to_string()))?
    } else if let Some(der) = signature.entitlements_der()? {
        der.parse_der()?
    } else {
        return Ok(None);
    };
    value
        .into_dictionary()
        .map(Some)
        .ok_or_else(|| Error::Entitlements("not a plist dictionary".into()))
}

fn bundle_scope(path: &str) -> Result<SettingsScope> {
    bundle_scope_with(path, std::path::MAIN_SEPARATOR_STR)
}

/// apple-codesign names a nested bundle by its path relative to the app as the
/// OS prints it (`PlugIns\Widget.appex` on Windows) and looks its settings up
/// under that string, so the scope must use the same separator.
fn bundle_scope_with(path: &str, separator: &str) -> Result<SettingsScope> {
    if path.is_empty() {
        return Ok(SettingsScope::Main);
    }
    let normalized = path
        .split('/')
        .all(|part| !part.is_empty() && part != "." && part != ".." && !part.contains('\\'))
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
    if !normalized {
        return Err(Error::BundlePath(path.to_owned()));
    }
    Ok(SettingsScope::Path(
        path.split('/').collect::<Vec<_>>().join(separator),
    ))
}

struct InfoPlist {
    path: PathBuf,
    dict: plist::Dictionary,
    binary: bool,
}

impl InfoPlist {
    fn read(path: &Path) -> Result<Self> {
        let bad = |message: String| Error::InfoPlist {
            path: path.to_owned(),
            message,
        };
        let data = fs::read(path).map_err(io(path))?;
        let dict = plist::Value::from_reader(Cursor::new(&data))
            .map_err(|e| bad(e.to_string()))?
            .into_dictionary()
            .ok_or_else(|| bad("not a plist dictionary".into()))?;
        Ok(Self {
            path: path.to_owned(),
            dict,
            binary: data.starts_with(b"bplist"),
        })
    }

    fn identifier(&self) -> Option<&str> {
        self.dict.get("CFBundleIdentifier")?.as_string()
    }

    /// Gives the bundle its new identifier, and the bundles it names theirs (`renamed`, from
    /// former to new). Says whether anything changed.
    fn rename(&mut self, id: Option<&str>, renamed: &BTreeMap<String, &str>) -> bool {
        let former = self.dict.clone();
        if let Some(id) = id {
            self.dict.insert("CFBundleIdentifier".into(), id.into());
        }
        let follow = |value: Option<&mut plist::Value>| {
            if let Some(value) = value
                && let Some(new) = value.as_string().and_then(|id| renamed.get(id))
            {
                *value = (*new).into();
            }
        };
        // The iPhone app of a watch app, and the watch app of an extension of the older kind.
        follow(self.dict.get_mut("WKCompanionAppBundleIdentifier"));
        let attributes = self
            .dict
            .get_mut("NSExtension")
            .and_then(plist::Value::as_dictionary_mut)
            .and_then(|extension| extension.get_mut("NSExtensionAttributes"))
            .and_then(plist::Value::as_dictionary_mut);
        follow(attributes.and_then(|a| a.get_mut("WKAppBundleIdentifier")));
        self.dict != former
    }

    fn write(self) -> Result<()> {
        let value = plist::Value::Dictionary(self.dict);
        let mut out = Vec::new();
        if self.binary {
            value.to_writer_binary(&mut out)
        } else {
            value.to_writer_xml(&mut out)
        }
        .map_err(|e| Error::InfoPlist {
            path: self.path.clone(),
            message: e.to_string(),
        })?;
        fs::write(&self.path, out).map_err(io(&self.path))
    }
}

fn make_writable(root: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    walk(root, &mut |path, is_dir| {
        if !is_dir {
            files.push(path.to_owned());
        }
    })?;
    let mut changed = Vec::new();
    for path in files {
        let readonly = fs::symlink_metadata(&path)
            .map_err(io(&path))?
            .permissions()
            .readonly();
        if readonly {
            set_readonly(&path, false)?;
            changed.push(path);
        }
    }
    Ok(changed)
}

fn set_readonly(path: &Path, readonly: bool) -> Result<()> {
    let mut permissions = fs::metadata(path).map_err(io(path))?.permissions();
    #[cfg(unix)]
    {
        // set_readonly(false) on Unix makes a file world-writable; only touch
        // the owner's write bit.
        use std::os::unix::fs::PermissionsExt;
        let mode = permissions.mode();
        permissions.set_mode(if readonly {
            mode & !0o222
        } else {
            mode | 0o200
        });
    }
    #[cfg(not(unix))]
    permissions.set_readonly(readonly);
    fs::set_permissions(path, permissions).map_err(io(path))
}

/// Visits every entry under `root`, `root` included, without following links.
fn walk(root: &Path, visit: &mut dyn FnMut(&Path, bool)) -> Result<()> {
    let is_dir = fs::symlink_metadata(root)
        .map_err(io(root))?
        .file_type()
        .is_dir();
    visit(root, is_dir);
    if is_dir {
        let mut entries = fs::read_dir(root)
            .map_err(io(root))?
            .map(|e| e.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(io(root))?;
        entries.sort();
        for entry in entries {
            walk(&entry, visit)?;
        }
    }
    Ok(())
}

fn relative_string(path: &Path) -> String {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_paths_must_be_normalized() {
        assert!(matches!(bundle_scope("").unwrap(), SettingsScope::Main));
        assert!(bundle_scope("PlugIns/Widget.appex").is_ok());
        assert!(bundle_scope("Watch/Watch.app/PlugIns/Ext.appex").is_ok());
        for bad in [
            "/abs",
            "../out",
            "PlugIns/../W.appex",
            "PlugIns//W.appex",
            "./W.appex",
            "W.appex/",
            "PlugIns\\W.appex",
        ] {
            assert!(bundle_scope(bad).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn nested_bundle_scope_uses_the_windows_separator() {
        assert_eq!(
            bundle_scope_with("PlugIns/Widget.appex", "\\").unwrap(),
            SettingsScope::Path("PlugIns\\Widget.appex".into())
        );
        assert_eq!(
            bundle_scope_with("Watch/Watch.app/PlugIns/Ext.appex", "\\").unwrap(),
            SettingsScope::Path("Watch\\Watch.app\\PlugIns\\Ext.appex".into())
        );
        assert_eq!(
            bundle_scope_with("PlugIns/Widget.appex", "/").unwrap(),
            SettingsScope::Path("PlugIns/Widget.appex".into())
        );
    }

    /// The name apple-bundles 0.21 gives a nested bundle, `DirectoryBundle::nested_bundles`:
    /// its path stripped of the app root, printed by the OS.
    #[test]
    fn nested_bundle_scope_matches_the_name_apple_codesign_builds() {
        let app = tempfile::tempdir().unwrap();
        for rel in ["PlugIns/Widget.appex", "Watch/Watch.app/PlugIns/Ext.appex"] {
            let dir = rel.split('/').fold(app.path().to_owned(), |p, c| p.join(c));
            fs::create_dir_all(&dir).unwrap();
            let name = dir
                .strip_prefix(app.path())
                .unwrap()
                .to_string_lossy()
                .into_owned();
            assert_eq!(
                bundle_scope(rel).unwrap(),
                SettingsScope::Path(name),
                "{rel}"
            );
        }
    }
}
