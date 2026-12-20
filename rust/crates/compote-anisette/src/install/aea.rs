//! Apple Encrypted Archive reader, symmetric profile, for public restore images
//! (swift-anisette's `AEAFile`). Authentication covers every header and segment
//! before its plaintext is used.
//!
//! The archive key is wrapped with HPKE (P-256, HKDF-SHA256, AES-256-GCM) to a
//! private key Apple publishes at the `com.apple.wkms.fcs-key-url` the archive's
//! metadata names; `com.apple.wkms.fcs-response` holds the wrapped key.

use std::collections::HashMap;
use std::sync::Arc;

use aes::cipher::{KeyIvInit, StreamCipher};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use crate::bytes::{slice, u32_at, u64_at};
use crate::error::{Error, Result, bail, require};

use super::codec::lzfse_decoded;
use super::file::{AssetFile, DataCache};
use super::http::HttpClient;

type Aes256Ctr = ctr::Ctr128BE<aes::Aes256>;

#[derive(Debug, Clone)]
struct Segment {
    offset: u64,
    compressed: usize,
    size: usize,
    checksum: Vec<u8>,
    mac: Vec<u8>,
    cluster: u32,
    index: u32,
}

pub(crate) struct AeaFile {
    source: AssetFile,
    pub size: u64,
    segment_size: usize,
    main_key: Vec<u8>,
    segments: Vec<Segment>,
    cache: DataCache,
}

/// Where the archive key comes from: Apple's key service in production, a fixed key in tests.
pub(crate) trait KeySource {
    fn key(&self, metadata: &HashMap<String, Vec<u8>>) -> Result<Vec<u8>>;
}

impl KeySource for HttpClient {
    fn key(&self, metadata: &HashMap<String, Vec<u8>>) -> Result<Vec<u8>> {
        let invalid = || Error::new("Invalid Apple FCS metadata");
        let url = metadata
            .get("com.apple.wkms.fcs-key-url")
            .and_then(|u| std::str::from_utf8(u).ok())
            .ok_or_else(invalid)?;
        require(is_key_service(url), "Invalid Apple FCS metadata")?;
        let response = metadata
            .get("com.apple.wkms.fcs-response")
            .ok_or_else(invalid)?;
        let pem = self.fetch(url, None)?;
        require(pem.len() <= 64 << 10, "Apple FCS key exceeds limit")?;
        unwrap_key(&pem, response)
    }
}

/// Only Apple's public key service, over HTTPS on its default port, with no credentials.
fn is_key_service(url: &str) -> bool {
    [
        "https://wkms-public.apple.com/",
        "https://wkms-public.apple.com:443/",
    ]
    .iter()
    .any(|prefix| url.starts_with(prefix))
}

/// Opens the HPKE-wrapped archive key with Apple's published private key.
fn unwrap_key(pem: &[u8], response: &[u8]) -> Result<Vec<u8>> {
    use hpke::Deserializable;
    type Kem = hpke::kem::DhP256HkdfSha256;
    let pem = std::str::from_utf8(pem).map_err(|_| Error::new("Invalid Apple FCS key"))?;
    let secret = {
        use p256::pkcs8::DecodePrivateKey;
        p256::SecretKey::from_sec1_pem(pem)
            .or_else(|_| p256::SecretKey::from_pkcs8_pem(pem))
            .map_err(|_| Error::new("Invalid Apple FCS key"))?
    };
    let wrapped: HashMap<String, String> = serde_json::from_slice(response)
        .map_err(|_| Error::new("Invalid Apple FCS wrapped key"))?;
    let field = |name: &str| {
        wrapped
            .get(name)
            .and_then(|v| STANDARD.decode(v).ok())
            .ok_or_else(|| Error::new("Invalid Apple FCS wrapped key"))
    };
    let (enc, ciphertext) = (field("enc-request")?, field("wrapped-key")?);
    let private = <Kem as hpke::Kem>::PrivateKey::from_bytes(&secret.to_bytes())
        .map_err(|_| Error::new("Invalid Apple FCS key"))?;
    let encapsulated = <Kem as hpke::Kem>::EncappedKey::from_bytes(&enc)
        .map_err(|_| Error::new("Invalid Apple FCS wrapped key"))?;
    let key = hpke::single_shot_open::<hpke::aead::AesGcm256, hpke::kdf::HkdfSha256, Kem>(
        &hpke::OpModeR::Base,
        &private,
        &encapsulated,
        b"",
        &ciphertext,
        b"",
    )
    .map_err(|_| Error::new("Cannot unwrap the Apple FCS key"))?;
    require(key.len() == 32, "Invalid Apple FCS symmetric key size")?;
    Ok(key)
}

impl AeaFile {
    pub fn open(source: AssetFile, keys: &dyn KeySource) -> Result<Arc<Self>> {
        let header = source.read(0, 12)?;
        let profile = u32_at(&header, 4)?;
        let auth_size = u32_at(&header, 8)? as usize;
        require(
            &header[..4] == b"AEA1" && profile & 0xff_ffff == 1 && auth_size <= 1 << 20,
            "Unsupported AEA header",
        )?;
        let auth = source.read(12, auth_size)?;
        let key = keys.key(&metadata(&auth)?)?;
        let salt = source.read(12 + auth_size as u64, 32)?;
        let main_key = derive(
            &key,
            &salt,
            &[b"AEA_AMK", &profile.to_le_bytes()[..]].concat(),
            key.len(),
        );
        let root_offset = 44 + auth_size as u64;
        let encrypted = source.read(root_offset, 112)?;
        let root_key = derive(&main_key, b"", b"AEA_RHEK", 80);
        let root_data = &encrypted[32..80];
        let cluster_mac = &encrypted[80..112];
        authenticate(
            &root_key,
            root_data,
            &[cluster_mac, &auth[..]].concat(),
            &encrypted[..32],
        )?;
        let root = decrypt(root_data, &root_key);
        let size = u64_at(&root, 0)?;
        let segment_size = u32_at(&root, 16)? as usize;
        let cluster_count = u32_at(&root, 20)? as usize;
        require(
            u64_at(&root, 8)? == source.size && size > 0 && size <= 64 << 30,
            "AEA image size does not match pinned archive",
        )?;
        require(
            segment_size > 0
                && segment_size <= 16 << 20
                && cluster_count > 0
                && cluster_count <= 16384
                && root[24] == 0x65
                && root[25] == 2,
            "Unsupported AEA segment encoding",
        )?;
        let segments = index(
            &source,
            root_offset + 112,
            size,
            segment_size,
            cluster_count,
            &main_key,
            cluster_mac,
        )?;
        Ok(Arc::new(Self {
            source,
            size,
            segment_size,
            main_key,
            segments,
            cache: DataCache::new(64 << 20),
        }))
    }

    /// The decrypted image, decoding only the segments a read touches.
    pub fn file(self: &Arc<Self>) -> AssetFile {
        let this = self.clone();
        AssetFile::new(self.size, move |offset, count| this.read(offset, count))
    }

    fn read(&self, offset: u64, count: usize) -> Result<Vec<u8>> {
        let segment_size = self.segment_size as u64;
        let first = (offset / segment_size) as usize;
        let last = ((offset + count as u64 - 1) / segment_size) as usize;
        let decoded = self.decode_range(first, last)?;
        let mut result = Vec::with_capacity(count);
        let mut position = offset;
        while result.len() < count {
            let index = (position / segment_size) as usize;
            let bytes = &decoded[index - first];
            let inside = (position % segment_size) as usize;
            let length = (count - result.len()).min(bytes.len().saturating_sub(inside));
            require(length > 0, "Incomplete AEA segment")?;
            result.extend_from_slice(&bytes[inside..inside + length]);
            position += length as u64;
        }
        Ok(result)
    }

    /// Decodes segments `first..=last`, up to six at a time.
    fn decode_range(&self, first: usize, last: usize) -> Result<Vec<Arc<Vec<u8>>>> {
        const CONCURRENCY: usize = 6;
        let indices: Vec<usize> = (first..=last).collect();
        let mut decoded = Vec::with_capacity(indices.len());
        for chunk in indices.chunks(CONCURRENCY) {
            if chunk.len() == 1 {
                decoded.push(self.decode(chunk[0])?);
                continue;
            }
            let results: Vec<Result<Arc<Vec<u8>>>> = std::thread::scope(|scope| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|&index| scope.spawn(move || self.decode(index)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().unwrap_or_else(|_| bail_panic()))
                    .collect()
            });
            for result in results {
                decoded.push(result?);
            }
        }
        Ok(decoded)
    }

    fn decode(&self, index: usize) -> Result<Arc<Vec<u8>>> {
        if let Some(data) = self.cache.get(index as u64) {
            return Ok(data);
        }
        let segment = self
            .segments
            .get(index)
            .ok_or_else(|| Error::new("Missing AEA segment"))?;
        let cluster_key = derive(
            &self.main_key,
            b"",
            &[b"AEA_CK", &segment.cluster.to_le_bytes()[..]].concat(),
            self.main_key.len(),
        );
        let key = derive(
            &cluster_key,
            b"",
            &[b"AEA_SK", &segment.index.to_le_bytes()[..]].concat(),
            80,
        );
        let encrypted = self.source.read(segment.offset, segment.compressed)?;
        authenticate(&key, &encrypted, b"", &segment.mac)?;
        let compressed = decrypt(&encrypted, &key);
        let data = if segment.compressed == segment.size {
            compressed
        } else {
            lzfse_decoded(&compressed, segment.size, false)?
        };
        require(
            Sha256::digest(&data)[..] == segment.checksum[..],
            "AEA segment checksum mismatch",
        )?;
        let data = Arc::new(data);
        self.cache.insert(index as u64, data.clone());
        Ok(data)
    }
}

fn bail_panic() -> Result<Arc<Vec<u8>>> {
    bail!("AEA segment decoder panicked")
}

/// The authenticated metadata: `u32` record length, then `key\0value`.
pub(crate) fn metadata(data: &[u8]) -> Result<HashMap<String, Vec<u8>>> {
    let mut offset = 0;
    let mut result = HashMap::new();
    while offset < data.len() {
        let length = u32_at(data, offset)? as usize;
        require(
            length >= 5 && length <= data.len() - offset,
            "Invalid AEA metadata length",
        )?;
        let record = slice(data, offset + 4, length - 4)?;
        let end = record
            .iter()
            .position(|&b| b == 0)
            .filter(|&end| end > 0)
            .ok_or_else(|| Error::new("Invalid AEA metadata key"))?;
        let name = String::from_utf8_lossy(&record[..end]).into_owned();
        require(!result.contains_key(&name), "Duplicate AEA metadata key")?;
        result.insert(name, record[end + 1..].to_vec());
        offset += length;
    }
    Ok(result)
}

fn index(
    source: &AssetFile,
    root_offset: u64,
    size: u64,
    segment_size: usize,
    cluster_count: usize,
    key: &[u8],
    mac: &[u8],
) -> Result<Vec<Segment>> {
    let mut offset = root_offset;
    let mut output = 0u64;
    let mut expected_mac = mac.to_vec();
    let mut cluster = 0u32;
    let mut segments = vec![];
    let expected_count = size.div_ceil(segment_size as u64);
    require(expected_count <= 1 << 20, "AEA segment count exceeds limit")?;
    while output < size {
        let header = source.read(offset, cluster_count * 72 + 32)?;
        let cluster_key = derive(
            key,
            b"",
            &[b"AEA_CK", &cluster.to_le_bytes()[..]].concat(),
            key.len(),
        );
        let header_key = derive(&cluster_key, b"", b"AEA_CHEK", 80);
        let encrypted_size = cluster_count * 40;
        let encrypted = &header[..encrypted_size];
        let next_mac = &header[encrypted_size..encrypted_size + 32];
        let macs = &header[encrypted_size + 32..];
        authenticate(
            &header_key,
            encrypted,
            &[next_mac, macs].concat(),
            &expected_mac,
        )?;
        let plain = decrypt(encrypted, &header_key);
        offset += header.len() as u64;
        for index in 0..cluster_count {
            let length = u32_at(&plain, index * 40)? as usize;
            let compressed = u32_at(&plain, index * 40 + 4)? as usize;
            if length == 0 {
                require(compressed == 0 && output == size, "Missing AEA segment")?;
                continue;
            }
            require(output < size, "AEA segment exceeds declared output")?;
            require(
                length as u64 == (segment_size as u64).min(size - output)
                    && compressed > 0
                    && compressed <= segment_size
                    && offset <= source.size
                    && compressed as u64 <= source.size - offset,
                "Invalid AEA segment layout",
            )?;
            segments.push(Segment {
                offset,
                compressed,
                size: length,
                checksum: slice(&plain, index * 40 + 8, 32)?.to_vec(),
                mac: slice(macs, index * 32, 32)?.to_vec(),
                cluster,
                index: index as u32,
            });
            offset += compressed as u64;
            output += length as u64;
        }
        expected_mac = next_mac.to_vec();
        cluster += 1;
    }
    require(
        segments.len() as u64 == expected_count && offset <= source.size,
        "Incomplete AEA index",
    )?;
    Ok(segments)
}

pub(crate) fn derive(key: &[u8], salt: &[u8], info: &[u8], size: usize) -> Vec<u8> {
    let mut output = vec![0; size];
    Hkdf::<Sha256>::new(Some(salt), key)
        .expand(info, &mut output)
        .expect("HKDF output within 255 blocks");
    output
}

/// HMAC-SHA256 under the first 32 key bytes of `salt ‖ data ‖ u64le(salt.len())`.
pub(crate) fn authenticate(key: &[u8], data: &[u8], salt: &[u8], expected: &[u8]) -> Result<()> {
    let mut mac = Hmac::<Sha256>::new_from_slice(&key[..32]).expect("HMAC takes any key size");
    mac.update(salt);
    mac.update(data);
    mac.update(&(salt.len() as u64).to_le_bytes());
    mac.verify_slice(expected)
        .map_err(|_| Error::new("AEA authentication failed"))
}

/// AES-256-CTR with the key at bytes 32..64 and the counter block at 64..80.
pub(crate) fn decrypt(data: &[u8], key: &[u8]) -> Vec<u8> {
    let mut output = data.to_vec();
    Aes256Ctr::new(key[32..64].into(), key[64..80].into()).apply_keystream(&mut output);
    output
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) struct FixedKey(pub Vec<u8>);

    impl KeySource for FixedKey {
        fn key(&self, metadata: &HashMap<String, Vec<u8>>) -> Result<Vec<u8>> {
            assert_eq!(metadata["name"], b"value");
            Ok(self.0.clone())
        }
    }

    fn sign(key: &[u8], data: &[u8], salt: &[u8]) -> Vec<u8> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&key[..32]).unwrap();
        mac.update(salt);
        mac.update(data);
        mac.update(&(salt.len() as u64).to_le_bytes());
        mac.finalize().into_bytes().to_vec()
    }

    /// Builds an AEA1 symmetric archive of `plain`, `segment_size` bytes a segment,
    /// `cluster_count` segments a cluster; segments that shrink are stored LZFSE.
    pub(crate) fn archive(
        key: &[u8],
        plain: &[u8],
        segment_size: usize,
        cluster_count: usize,
    ) -> Vec<u8> {
        let profile = 1u32;
        let mut auth = vec![];
        let record = b"name\0value";
        auth.extend_from_slice(&(record.len() as u32 + 4).to_le_bytes());
        auth.extend_from_slice(record);
        let salt = [7u8; 32];
        let main_key = derive(
            key,
            &salt,
            &[b"AEA_AMK", &profile.to_le_bytes()[..]].concat(),
            32,
        );

        // Clusters, built back to front: each header's MAC is carried by the previous one.
        let chunks: Vec<&[u8]> = plain.chunks(segment_size).collect();
        let clusters: Vec<&[&[u8]]> = chunks.chunks(cluster_count).collect();
        let mut encoded: Vec<Vec<u8>> = vec![];
        let mut next_mac = vec![0u8; 32];
        for (number, segments) in clusters.iter().enumerate().rev() {
            let cluster_key = derive(
                &main_key,
                b"",
                &[b"AEA_CK", &(number as u32).to_le_bytes()[..]].concat(),
                32,
            );
            let header_key = derive(&cluster_key, b"", b"AEA_CHEK", 80);
            let mut headers = vec![0u8; cluster_count * 40];
            let mut macs = vec![0u8; cluster_count * 32];
            let mut bodies = vec![];
            for (index, segment) in segments.iter().enumerate() {
                let mut packed = vec![];
                lzfse_rust::encode_bytes(segment, &mut packed).unwrap();
                let stored = if packed.len() < segment.len() {
                    packed
                } else {
                    segment.to_vec()
                };
                let key = derive(
                    &cluster_key,
                    b"",
                    &[b"AEA_SK", &(index as u32).to_le_bytes()[..]].concat(),
                    80,
                );
                let encrypted = decrypt(&stored, &key);
                macs[index * 32..index * 32 + 32].copy_from_slice(&sign(&key, &encrypted, b""));
                headers[index * 40..index * 40 + 4]
                    .copy_from_slice(&(segment.len() as u32).to_le_bytes());
                headers[index * 40 + 4..index * 40 + 8]
                    .copy_from_slice(&(stored.len() as u32).to_le_bytes());
                headers[index * 40 + 8..index * 40 + 40].copy_from_slice(&Sha256::digest(segment));
                bodies.extend_from_slice(&encrypted);
            }
            let encrypted = decrypt(&headers, &header_key);
            let this_mac = sign(
                &header_key,
                &encrypted,
                &[&next_mac[..], &macs[..]].concat(),
            );
            let mut block = encrypted;
            block.extend_from_slice(&next_mac);
            block.extend_from_slice(&macs);
            block.extend_from_slice(&bodies);
            encoded.insert(0, block);
            next_mac = this_mac;
        }
        let first_cluster_mac = next_mac;
        let body: usize = encoded.iter().map(Vec::len).sum();
        let total = 12 + auth.len() + 32 + 112 + body;

        let mut root = vec![0u8; 48];
        root[..8].copy_from_slice(&(plain.len() as u64).to_le_bytes());
        root[8..16].copy_from_slice(&(total as u64).to_le_bytes());
        root[16..20].copy_from_slice(&(segment_size as u32).to_le_bytes());
        root[20..24].copy_from_slice(&(cluster_count as u32).to_le_bytes());
        root[24] = 0x65;
        root[25] = 2;
        let root_key = derive(&main_key, b"", b"AEA_RHEK", 80);
        let root_encrypted = decrypt(&root, &root_key);
        let root_mac = sign(
            &root_key,
            &root_encrypted,
            &[&first_cluster_mac[..], &auth[..]].concat(),
        );

        let mut out = b"AEA1".to_vec();
        out.extend_from_slice(&profile.to_le_bytes());
        out.extend_from_slice(&(auth.len() as u32).to_le_bytes());
        out.extend_from_slice(&auth);
        out.extend_from_slice(&salt);
        out.extend_from_slice(&root_mac);
        out.extend_from_slice(&root_encrypted);
        out.extend_from_slice(&first_cluster_mac);
        for block in encoded {
            out.extend_from_slice(&block);
        }
        assert_eq!(out.len(), total);
        out
    }

    #[test]
    fn decrypts_and_authenticates_segments_across_clusters() {
        let key = vec![3u8; 32];
        let plain: Vec<u8> = (0..10_000u32).map(|i| (i / 7 % 256) as u8).collect();
        let data = archive(&key, &plain, 1024, 3);
        let aea = AeaFile::open(AssetFile::memory(data), &FixedKey(key)).unwrap();
        assert_eq!(aea.size, plain.len() as u64);
        let file = aea.file();
        assert_eq!(file.read(0, plain.len()).unwrap(), plain);
        assert_eq!(file.read(1000, 5000).unwrap(), &plain[1000..6000]);
        assert_eq!(file.read(9999, 1).unwrap(), &plain[9999..]);
    }

    #[test]
    fn refuses_a_wrong_key_or_a_tampered_segment() {
        let key = vec![3u8; 32];
        let plain = vec![42u8; 5000];
        let data = archive(&key, &plain, 1024, 2);
        let error = AeaFile::open(AssetFile::memory(data.clone()), &FixedKey(vec![4u8; 32]))
            .err()
            .unwrap();
        assert!(error.to_string().contains("authentication"), "{error}");
        let mut tampered = data;
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        let aea = AeaFile::open(AssetFile::memory(tampered), &FixedKey(key)).unwrap();
        let error = aea.file().read(4999, 1).unwrap_err();
        assert!(error.to_string().contains("authentication"), "{error}");
    }

    #[test]
    fn parses_metadata_records() {
        let mut data = vec![];
        for record in [&b"a\0one"[..], b"bb\0"] {
            data.extend_from_slice(&(record.len() as u32 + 4).to_le_bytes());
            data.extend_from_slice(record);
        }
        let parsed = metadata(&data).unwrap();
        assert_eq!(parsed["a"], b"one");
        assert_eq!(parsed["bb"], b"");
        assert!(metadata(&[4, 0, 0, 0]).is_err());
        assert!(metadata(&[6, 0, 0, 0, 0, 1]).is_err());
        let mut duplicate = data[..9].to_vec();
        duplicate.extend_from_slice(&data[..9]);
        assert!(metadata(&duplicate).is_err());
    }

    #[test]
    fn only_apples_key_service_is_trusted() {
        assert!(is_key_service(
            "https://wkms-public.apple.com/fcs-keys/key/abc"
        ));
        assert!(!is_key_service("http://wkms-public.apple.com/x"));
        assert!(!is_key_service("https://wkms-public.apple.com.evil.com/x"));
        assert!(!is_key_service("https://user@wkms-public.apple.com/x"));
    }

    /// Deterministic bytes for the sender's ephemeral key; tests only.
    struct CountingRng(u64);

    impl hpke::rand_core::RngCore for CountingRng {
        fn next_u32(&mut self) -> u32 {
            self.next_u64() as u32
        }
        fn next_u64(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0
        }
        fn fill_bytes(&mut self, dest: &mut [u8]) {
            for byte in dest {
                *byte = (self.next_u64() >> 33) as u8;
            }
        }
    }

    impl hpke::rand_core::CryptoRng for CountingRng {}

    #[test]
    fn unwraps_an_hpke_wrapped_key() {
        use hpke::{Kem as _, Serializable};
        type Kem = hpke::kem::DhP256HkdfSha256;
        let mut rng = CountingRng(1);
        let (private, public) = Kem::derive_keypair(b"a test key pair, not Apple's key");
        let secret = p256::SecretKey::from_slice(&private.to_bytes()).unwrap();
        let pem = secret.to_sec1_pem(p256::pkcs8::LineEnding::LF).unwrap();
        let symmetric = [9u8; 32];
        let (enc, ciphertext) =
            hpke::single_shot_seal::<hpke::aead::AesGcm256, hpke::kdf::HkdfSha256, Kem, _>(
                &hpke::OpModeS::Base,
                &public,
                b"",
                &symmetric,
                b"",
                &mut rng,
            )
            .unwrap();
        let response = serde_json::json!({
            "enc-request": STANDARD.encode(enc.to_bytes()),
            "wrapped-key": STANDARD.encode(&ciphertext),
        })
        .to_string();
        assert_eq!(
            unwrap_key(pem.as_bytes(), response.as_bytes()).unwrap(),
            symmetric
        );
        let mut bad = ciphertext.clone();
        bad[0] ^= 1;
        let response = serde_json::json!({
            "enc-request": STANDARD.encode(enc.to_bytes()),
            "wrapped-key": STANDARD.encode(&bad),
        })
        .to_string();
        assert!(unwrap_key(pem.as_bytes(), response.as_bytes()).is_err());
    }
}
