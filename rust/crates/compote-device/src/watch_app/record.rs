//! compote's own identity for one watch, with its other credentials: a file in the watch's
//! folder that only the user can read. It is never given to usbmuxd, and the iPhone's record
//! is never read for it.

use std::{
    fs,
    path::{Path, PathBuf},
    str::FromStr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow};
use idevice::pairing_file::PairingFile;
use plist::{Dictionary, Value};
use rsa::{
    RsaPrivateKey, RsaPublicKey,
    pkcs1::DecodeRsaPublicKey,
    pkcs1v15::SigningKey,
    pkcs8::{EncodePrivateKey, LineEnding, SubjectPublicKeyInfo},
    sha2::Sha256,
};
use x509_cert::{
    builder::{Builder, CertificateBuilder, Profile},
    der::{EncodePem, asn1::GeneralizedTime},
    name::Name,
    serial_number::SerialNumber,
    time::{Time, Validity},
};

use crate::store;

pub type Key = RsaPrivateKey;

/// Holds a private key: it has no Debug, so that it can't end up in a message.
pub struct Record {
    config: PathBuf,
    udid: String,
    fields: Dictionary,
}

pub fn new_key() -> Result<Key> {
    Ok(RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 2048)?)
}

impl Record {
    /// The record of the watch `udid`, if compote has one.
    pub fn load(config: &Path, udid: &str) -> Result<Option<Self>> {
        let path = store::watch_pairing_path(config, udid);
        if !path.is_file() {
            return Ok(None);
        }
        let fields =
            plist::from_file(&path).with_context(|| format!("reading {}", path.display()))?;
        Ok(Some(Record {
            config: config.to_owned(),
            udid: udid.to_owned(),
            fields,
        }))
    }

    /// A new identity made with `key` for the watch `udid`, not saved yet.
    pub fn new(
        config: &Path,
        udid: &str,
        key: &Key,
        device_key: &[u8],
        wifi: &str,
    ) -> Result<Self> {
        let device = RsaPublicKey::from_pkcs1_pem(std::str::from_utf8(device_key)?)
            .context("the watch's DevicePublicKey")?;
        let host = certificate(key, &RsaPublicKey::from(key), Name::default())?;
        let private = key.to_pkcs8_pem(LineEnding::LF)?.as_bytes().to_vec();
        let device_name = Name::from_str("CN=Device").map_err(|e| anyhow!("a name: {e}"))?;
        let id = || uuid::Uuid::new_v4().to_string().to_uppercase();
        let fields = [
            ("UDID", Value::from(udid)),
            ("HostID", id().into()),
            ("SystemBUID", id().into()),
            ("WiFiMACAddress", wifi.into()),
            (
                "DeviceCertificate",
                Value::Data(certificate(key, &device, device_name)?),
            ),
            ("HostCertificate", Value::Data(host.clone())),
            ("RootCertificate", Value::Data(host)),
            ("HostPrivateKey", Value::Data(private.clone())),
            ("RootPrivateKey", Value::Data(private)),
        ];
        Ok(Record {
            config: config.to_owned(),
            udid: udid.to_owned(),
            fields: fields
                .into_iter()
                .map(|(key, value)| (key.to_string(), value))
                .collect(),
        })
    }

    /// The fields `keys`, for a request.
    pub fn only(&self, keys: &[&str]) -> Dictionary {
        keys.iter()
            .filter_map(|key| Some((key.to_string(), self.fields.get(key)?.clone())))
            .collect()
    }

    pub fn set(&mut self, key: &str, value: Value) {
        self.fields.insert(key.to_string(), value);
    }

    pub fn keys(&self) -> Result<PairingFile> {
        let mut bytes = Vec::new();
        plist::to_writer_xml(&mut bytes, &self.fields)?;
        Ok(PairingFile::from_bytes(&bytes)?)
    }

    pub fn save(&self) -> Result<()> {
        let mut bytes = Vec::new();
        plist::to_writer_xml(&mut bytes, &self.fields)?;
        store::save_watch_pairing(&self.config, &self.udid, &bytes).map(drop)
    }

    pub fn delete(&self) -> Result<()> {
        let path = store::watch_pairing_path(&self.config, &self.udid);
        fs::remove_file(&path).with_context(|| format!("deleting {}", path.display()))
    }
}

/// The certificate lockdown expects for `public`, signed by `key`: idevice 0.1.68's `make_cert`
/// (`ca.rs`, MIT, (c) Jackson Coxson), which it keeps to itself, with the same dates.
fn certificate(key: &RsaPrivateKey, public: &RsaPublicKey, name: Name) -> Result<Vec<u8>> {
    let error = |e: &dyn std::fmt::Display| anyhow!("making a certificate: {e}");
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let lifetime = Duration::from_secs(365 * 9 * 12 * 31 * 24 * 60 * 60);
    let date = |at| GeneralizedTime::from_unix_duration(at).map(Time::GeneralTime);
    let validity = Validity {
        not_before: date(now).map_err(|e| error(&e))?,
        not_after: date(now + lifetime).map_err(|e| error(&e))?,
    };
    let signer = SigningKey::<Sha256>::new(key.clone());
    let certificate = CertificateBuilder::new(
        Profile::Root,
        SerialNumber::new(&[1]).map_err(|e| error(&e))?,
        validity,
        name,
        SubjectPublicKeyInfo::from_key(public.clone()).map_err(|e| error(&e))?,
        &signer,
    )
    .and_then(|builder| builder.build())
    .map_err(|e| error(&e))?;
    Ok(certificate
        .to_pem(LineEnding::LF)
        .map_err(|e| error(&e))?
        .into_bytes())
}
