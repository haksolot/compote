//! A persistent Anisette identity, provisioned with Apple's GrandSlam service.
//!
//! The only server contacted is Apple's (`gsa.apple.com` and the provisioning URLs
//! its lookup returns); no credential is involved in provisioning.

use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::headers::{Headers, device_headers};
use crate::{Anisette, platform_random};

const LOOKUP_URL: &str = "https://gsa.apple.com/grandslam/GsService2/lookup";

/// A virtual Mac identity: keep it, and persist it after every OTP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    /// The identity's UUID; `X-Mme-Device-Id` is made from it.
    #[serde(with = "uuid_text")]
    pub identifier: [u8; 16],
    /// `X-Apple-I-MD-RINFO`, as Apple returned it at provisioning.
    pub routing_info: u64,
    /// ADI's state (`adi.pb`), updated by every OTP.
    #[serde(with = "base64_text")]
    pub provisioning_state: Vec<u8>,
}

mod uuid_text {
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _};

    pub fn serialize<S: Serializer>(value: &[u8; 16], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&crate::format_uuid(*value))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 16], D::Error> {
        let text = String::deserialize(deserializer)?;
        crate::apple::parse_uuid(&text).ok_or_else(|| D::Error::custom("invalid UUID"))
    }
}

mod base64_text {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _};

    pub fn serialize<S: Serializer>(value: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(value))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        STANDARD
            .decode(String::deserialize(deserializer)?)
            .map_err(D::Error::custom)
    }
}

pub(crate) fn parse_uuid(text: &str) -> Option<[u8; 16]> {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    let mut bytes = [0u8; 16];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

impl Identity {
    /// Provisions a new identity with Apple.
    pub fn provision(anisette: &Anisette) -> Result<Identity> {
        let identifier: [u8; 16] = platform_random(16)?.try_into().unwrap();
        Self::provision_with(anisette, identifier)
    }

    /// Provisions `identifier` with Apple, replacing any earlier state.
    pub fn provision_with(anisette: &Anisette, identifier: [u8; 16]) -> Result<Identity> {
        let apple = AppleClient::new(anisette, identifier)?;
        let lookup = apple.request(LOOKUP_URL, None)?;
        let urls = lookup
            .get("urls")
            .and_then(plist::Value::as_dictionary)
            .ok_or_else(|| missing("urls"))?;
        let url = |name: &str| {
            urls.get(name)
                .and_then(plist::Value::as_string)
                .map(str::to_string)
                .ok_or_else(|| missing(name))
        };
        let (start_url, finish_url) = (url("midStartProvisioning")?, url("midFinishProvisioning")?);
        let start = apple.request(&start_url, Some(plist::Dictionary::new()))?;
        let spim = base64_field(&start, "spim")?;
        let mut routing_info = 0;
        let provisioning_state = anisette.provision(identifier, &spim, |cpim| {
            let mut body = plist::Dictionary::new();
            body.insert("cpim".into(), STANDARD.encode(cpim).into());
            let finish = apple.request(&finish_url, Some(body))?;
            routing_info = string_field(&finish, "X-Apple-I-MD-RINFO")?
                .parse()
                .map_err(|_| {
                    Error::new("Apple's provisioning reply has an invalid X-Apple-I-MD-RINFO")
                })?;
            Ok((base64_field(&finish, "ptm")?, base64_field(&finish, "tk")?))
        })?;
        Ok(Identity {
            identifier,
            routing_info,
            provisioning_state,
        })
    }

    /// Fresh Anisette headers. Updates the provisioning state: save the identity after.
    pub fn headers(&mut self, anisette: &Anisette) -> Result<Headers> {
        let otp = anisette
            .open(self.identifier, &self.provisioning_state)?
            .request_otp()?;
        self.provisioning_state = otp.provisioning_state.clone();
        Ok(otp.headers(self.identifier, self.routing_info))
    }

    pub fn load(path: &Path) -> Result<Identity> {
        let text = fs::read(path)
            .map_err(|e| Error::new(format!("Cannot read {}: {e}", path.display())))?;
        serde_json::from_slice(&text)
            .map_err(|e| Error::new(format!("Invalid identity in {}: {e}", path.display())))
    }

    /// Writes the identity readable by its owner only.
    pub fn save(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_vec_pretty(self).expect("an identity serializes");
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| Error::new(format!("Cannot create {}: {e}", parent.display())))?;
        }
        let temporary = path.with_extension("tmp");
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let write = || -> std::io::Result<()> {
            use std::io::Write;
            let mut file = options.open(&temporary)?;
            file.write_all(&text)?;
            file.sync_all()?;
            fs::rename(&temporary, path)
        };
        write().map_err(|e| Error::new(format!("Cannot write {}: {e}", path.display())))
    }
}

fn missing(name: &str) -> Error {
    Error::new(format!("Apple's reply has no valid {name}"))
}

fn string_field(dictionary: &plist::Dictionary, name: &str) -> Result<String> {
    dictionary
        .get(name)
        .and_then(plist::Value::as_string)
        .map(str::to_string)
        .ok_or_else(|| missing(name))
}

fn base64_field(dictionary: &plist::Dictionary, name: &str) -> Result<Vec<u8>> {
    STANDARD
        .decode(string_field(dictionary, name)?)
        .map_err(|_| missing(name))
}

/// HTTPS to Apple, trusting the public roots and Apple's own.
struct AppleClient {
    agent: ureq::Agent,
    user_agent: String,
    headers: Headers,
}

impl AppleClient {
    fn new(anisette: &Anisette, identifier: [u8; 16]) -> Result<Self> {
        crate::not_in_a_test()?;
        let mut roots: Vec<ureq::tls::Certificate<'static>> =
            webpki_root_certs::TLS_SERVER_ROOT_CERTS
                .iter()
                .map(|der| ureq::tls::Certificate::from_der(der.as_ref()).to_owned())
                .collect();
        for pem in ureq::tls::parse_pem(include_bytes!("apple-roots.pem")) {
            if let Ok(ureq::tls::PemItem::Certificate(certificate)) = pem {
                roots.push(certificate.to_owned());
            }
        }
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::Specific(Arc::new(roots)))
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(Duration::from_secs(60)))
            .http_status_as_error(false)
            .build()
            .new_agent();
        let system = anisette.system();
        Ok(Self {
            agent,
            user_agent: system.akd_user_agent(),
            headers: device_headers(identifier, system),
        })
    }

    /// GET when `body` is `None`; otherwise POST `{Header: {}, Request: body}` and
    /// return the reply's `Response`.
    fn request(&self, url: &str, body: Option<plist::Dictionary>) -> Result<plist::Dictionary> {
        let failed = |e: ureq::Error| Error::new(format!("{url}: {e}"));
        let mut response = match &body {
            None => {
                let mut request = self.agent.get(url).header("User-Agent", &self.user_agent);
                for (name, value) in &self.headers {
                    request = request.header(name, value);
                }
                request.call().map_err(failed)?
            }
            Some(body) => {
                let mut envelope = plist::Dictionary::new();
                envelope.insert("Header".into(), plist::Dictionary::new().into());
                envelope.insert("Request".into(), body.clone().into());
                let mut bytes = vec![];
                plist::Value::Dictionary(envelope)
                    .to_writer_xml(&mut bytes)
                    .map_err(|e| Error::new(format!("Cannot encode a plist: {e}")))?;
                let mut request = self
                    .agent
                    .post(url)
                    .header("User-Agent", &self.user_agent)
                    .header("Content-Type", "text/x-xml-plist");
                for (name, value) in &self.headers {
                    request = request.header(name, value);
                }
                request.send(&bytes[..]).map_err(failed)?
            }
        };
        let status = response.status().as_u16();
        let mut data = vec![];
        response
            .body_mut()
            .as_reader()
            .take(4 << 20)
            .read_to_end(&mut data)
            .map_err(|e| Error::new(format!("{url}: {e}")))?;
        if status != 200 {
            return Err(Error::new(format!("{url} returned HTTP {status}")));
        }
        let value: plist::Value = plist::from_bytes(&data)
            .map_err(|e| Error::new(format!("{url} returned an invalid plist: {e}")))?;
        let dictionary = value
            .into_dictionary()
            .ok_or_else(|| Error::new(format!("{url} returned no dictionary")))?;
        if body.is_none() {
            return Ok(dictionary);
        }
        let response = dictionary
            .get("Response")
            .and_then(plist::Value::as_dictionary)
            .cloned()
            .ok_or_else(|| missing("Response"))?;
        if let Some(status) = response.get("Status").and_then(plist::Value::as_dictionary) {
            let code = status
                .get("ec")
                .and_then(plist::Value::as_signed_integer)
                .unwrap_or(0);
            if code != 0 {
                let message = status
                    .get("em")
                    .and_then(plist::Value::as_string)
                    .unwrap_or("");
                return Err(Error::new(format!(
                    "{url}: Apple returned error {code} {message}"
                )));
            }
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format_uuid;

    #[test]
    fn identities_round_trip_through_json() {
        let identity = Identity {
            identifier: [0xab; 16],
            routing_info: 17_106_176,
            provisioning_state: vec![1, 2, 3],
        };
        let text = serde_json::to_string(&identity).unwrap();
        assert!(
            text.contains("ABABABAB-ABAB-ABAB-ABAB-ABABABABABAB"),
            "{text}"
        );
        assert!(text.contains("AQID"), "{text}");
        assert_eq!(serde_json::from_str::<Identity>(&text).unwrap(), identity);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("identity.json");
        identity.save(&path).unwrap();
        assert_eq!(Identity::load(&path).unwrap(), identity);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(parse_uuid(&format_uuid([0x5a; 16])), Some([0x5a; 16]));
        assert_eq!(parse_uuid("nope"), None);
    }

    #[test]
    fn apple_roots_parse() {
        let count = ureq::tls::parse_pem(include_bytes!("apple-roots.pem"))
            .filter(|item| matches!(item, Ok(ureq::tls::PemItem::Certificate(_))))
            .count();
        assert_eq!(count, 3);
    }
}
