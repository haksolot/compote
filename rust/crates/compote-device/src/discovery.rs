//! Finds paired devices on the local network: each iPhone advertises `_remotepairing._tcp`
//! with an `identifier` and an `authTag` that only a holder of its Remote Pairing record
//! (its `alt_irk`) can recognize. The advertised MAC address is random, so it can't be used.

use std::{net::IpAddr, path::PathBuf};

use idevice::remote_pairing::PeerDevice;

/// A `_remotepairing._tcp` service seen on the network.
#[derive(Debug, Clone, PartialEq)]
pub struct Advert {
    pub identifier: String,
    pub auth_tag: String,
    pub addresses: Vec<IpAddr>,
    pub port: u16,
}

/// A paired device, as stored by `wifi-enable`.
#[derive(Debug, Clone)]
pub struct PairedDevice {
    pub udid: String,
    pub record: PathBuf,
    pub alt_irk: Vec<u8>,
}

/// A paired device found on the network.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Found {
    pub udid: String,
    pub host: IpAddr,
    pub port: u16,
    pub record: PathBuf,
}

/// The adverts that belong to a paired device, one per device.
pub fn match_adverts(paired: &[PairedDevice], adverts: &[Advert]) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    for advert in adverts {
        let Some(device) = paired.iter().find(|d| {
            PeerDevice::validate_auth_tag(&d.alt_irk, &advert.identifier, &advert.auth_tag)
        }) else {
            continue;
        };
        // IPv4 needs no interface scope, so it's the simplest to connect to.
        let Some(host) = advert
            .addresses
            .iter()
            .min_by_key(|a| !a.is_ipv4())
            .copied()
        else {
            continue;
        };
        let candidate = Found {
            udid: device.udid.clone(),
            host,
            port: advert.port,
            record: device.record.clone(),
        };
        match found.iter_mut().find(|f| f.udid == device.udid) {
            Some(existing) if !existing.host.is_ipv4() && host.is_ipv4() => *existing = candidate,
            Some(_) => {}
            None => found.push(candidate),
        }
    }
    found
}

/// The paired devices whose record has the key needed to recognize them on the network.
pub fn load_paired(config: &std::path::Path) -> Vec<PairedDevice> {
    crate::store::paired_devices(config)
        .into_iter()
        .filter_map(|udid| {
            let record = crate::store::remote_pairing_path(config, &udid)?;
            let bytes = std::fs::read(&record).ok()?;
            let alt_irk = idevice::remote_pairing::RpPairingFile::from_bytes(&bytes)
                .ok()?
                .alt_irk?;
            Some(PairedDevice {
                udid,
                record,
                alt_irk,
            })
        })
        .collect()
}

pub const SERVICE_TYPE: &str = "_remotepairing._tcp.local.";

/// Listens for `_remotepairing._tcp` adverts for up to `timeout`, or until `done` says
/// what has been seen is enough.
pub async fn browse(
    timeout: std::time::Duration,
    done: impl Fn(&[Advert]) -> bool + Send + 'static,
) -> anyhow::Result<Vec<Advert>> {
    use mdns_sd::{ServiceDaemon, ServiceEvent};
    tokio::task::spawn_blocking(move || {
        let daemon = ServiceDaemon::new()?;
        let events = daemon.browse(SERVICE_TYPE)?;
        let deadline = std::time::Instant::now() + timeout;
        let mut adverts: Vec<Advert> = Vec::new();
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            let Ok(event) = events.recv_timeout(left) else {
                break;
            };
            if let ServiceEvent::ServiceResolved(service) = event {
                let (Some(identifier), Some(auth_tag)) = (
                    service.get_property_val_str("identifier"),
                    service.get_property_val_str("authTag"),
                ) else {
                    continue;
                };
                adverts.push(Advert {
                    identifier: identifier.to_string(),
                    auth_tag: auth_tag.to_string(),
                    addresses: service
                        .get_addresses()
                        .iter()
                        .map(|a| a.to_ip_addr())
                        .collect(),
                    port: service.get_port(),
                });
                if done(&adverts) {
                    break;
                }
            }
        }
        let _ = daemon.shutdown();
        Ok(adverts)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use idevice::remote_pairing::compute_auth_tag;

    const IRK_A: [u8; 16] = [1; 16];
    const IRK_B: [u8; 16] = [2; 16];

    fn device(udid: &str, irk: [u8; 16]) -> PairedDevice {
        PairedDevice {
            udid: udid.into(),
            record: PathBuf::from(format!("/c/{udid}")),
            alt_irk: irk.to_vec(),
        }
    }

    /// The advert a device with this key would publish.
    fn advert(irk: [u8; 16], identifier: &str, addresses: &[&str]) -> Advert {
        let tag =
            base64::engine::general_purpose::STANDARD.encode(compute_auth_tag(&irk, identifier));
        Advert {
            identifier: identifier.into(),
            auth_tag: tag,
            addresses: addresses.iter().map(|a| a.parse().unwrap()).collect(),
            port: 49152,
        }
    }

    #[test]
    fn matches_a_device_by_its_auth_tag() {
        let found = match_adverts(
            &[device("AAAA", IRK_A), device("BBBB", IRK_B)],
            &[advert(
                IRK_B,
                "FE8D50CF-5684-47AF-BDD2-4D2BE42E8B02",
                &["192.168.1.18"],
            )],
        );
        assert_eq!(
            found,
            vec![Found {
                udid: "BBBB".into(),
                host: "192.168.1.18".parse().unwrap(),
                port: 49152,
                record: PathBuf::from("/c/BBBB"),
            }]
        );
    }

    #[test]
    fn ignores_devices_that_are_not_paired() {
        let stranger = advert(
            [9; 16],
            "11111111-2222-3333-4444-555555555555",
            &["192.168.1.20"],
        );
        assert!(match_adverts(&[device("AAAA", IRK_A)], &[stranger]).is_empty());
    }

    #[test]
    fn ignores_a_tag_copied_to_another_identifier() {
        let mut copied = advert(
            IRK_A,
            "FE8D50CF-5684-47AF-BDD2-4D2BE42E8B02",
            &["192.168.1.18"],
        );
        copied.identifier = "11111111-2222-3333-4444-555555555555".into();
        assert!(match_adverts(&[device("AAAA", IRK_A)], &[copied]).is_empty());
    }

    #[test]
    fn ignores_malformed_tags_and_keys() {
        let mut garbage = advert(IRK_A, "ID", &["192.168.1.18"]);
        garbage.auth_tag = "not base64!".into();
        assert!(match_adverts(&[device("AAAA", IRK_A)], &[garbage]).is_empty());
        let short_key = PairedDevice {
            alt_irk: vec![1; 4],
            ..device("AAAA", IRK_A)
        };
        assert!(match_adverts(&[short_key], &[advert(IRK_A, "ID", &["192.168.1.18"])]).is_empty());
    }

    #[test]
    fn prefers_ipv4_and_lists_each_device_once() {
        // The same service shows up once per interface and address family.
        let v6 = advert(IRK_A, "ID", &["fe80::1"]);
        let v4 = advert(IRK_A, "ID", &["fe80::1", "192.168.1.18"]);
        let found = match_adverts(&[device("AAAA", IRK_A)], &[v6, v4]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].host, "192.168.1.18".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn skips_adverts_without_an_address() {
        let found = match_adverts(&[device("AAAA", IRK_A)], &[advert(IRK_A, "ID", &[])]);
        assert!(found.is_empty());
    }
}
