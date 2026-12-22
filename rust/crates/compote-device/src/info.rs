//! What a device says about itself: identity, battery and storage, read from lockdown on USB
//! and from its trusted RSD service in the tunnel over Wi-Fi. Neither needs the developer
//! disk image.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use idevice::{IdeviceError, RsdService, lockdown::LockdownClient};

use crate::{Link, lockdown_session};

/// How long the device gets to answer everything.
const TIMEOUT: Duration = Duration::from_secs(30);

const BATTERY: &str = "com.apple.mobile.battery";
const STORAGE: &str = "com.apple.disk_usage";

/// A value the device didn't give is `None`, and left out of the JSON.
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Product type, such as `iPhone16,1`: lockdown is not known to give the name it is sold
    /// under.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ios_version: Option<String>,
    /// Percentage.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery_level: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery_state: Option<BatteryState>,
    /// Everything that isn't free, the system included.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_used_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_free_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_total_bytes: Option<u64>,
    /// The MAC address of the device's Wi-Fi interface.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wifi_address: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum BatteryState {
    Charging,
    Full,
    NotCharging,
    /// Known not to be plugged in.
    Unplugged,
}

impl BatteryState {
    fn from(charging: Option<bool>, full: Option<bool>, plugged: Option<bool>) -> Option<Self> {
        match (charging, full, plugged) {
            (_, _, Some(false)) => Some(Self::Unplugged),
            (_, Some(true), Some(true)) => Some(Self::Full),
            (Some(true), _, _) => Some(Self::Charging),
            (Some(false), _, _) => Some(Self::NotCharging),
            (None, _, _) => None,
        }
    }
}

impl Link {
    /// The device's identity, battery and storage.
    pub async fn info(&mut self) -> Result<Info> {
        let work = async {
            let mut lockdown = self.lockdown().await?;
            read(&mut lockdown).await
        };
        tokio::time::timeout(TIMEOUT, work)
            .await
            .unwrap_or_else(|_| {
                Err(anyhow!(
                    "the device didn't answer within {} seconds",
                    TIMEOUT.as_secs()
                ))
            })
            .context("reading the device's information")
    }

    /// Seconds between the device's local time and UTC, daylight saving included: positive to
    /// the east. None if the device doesn't say.
    pub(crate) async fn utc_offset(&mut self) -> Option<i64> {
        let work = async {
            let mut lockdown = self.lockdown().await?;
            read_utc_offset(&mut lockdown).await
        };
        match tokio::time::timeout(TIMEOUT, work).await {
            Ok(Ok(offset)) => offset,
            Ok(Err(error)) => {
                tracing::debug!("the device's time zone: {error:#}");
                None
            }
            Err(_) => None,
        }
    }

    async fn lockdown(&mut self) -> Result<LockdownClient> {
        Ok(match self {
            Link::Usb(provider) => lockdown_session(provider).await?,
            Link::Wifi { handle, handshake } => {
                LockdownClient::connect_rsd(handle, handshake).await?
            }
        })
    }
}

/// Time zones go from 12 hours behind UTC to 14 ahead: anything else is not an offset.
pub(crate) fn is_utc_offset(seconds: i64) -> bool {
    (-12 * 3600..=14 * 3600).contains(&seconds)
}

async fn read_utc_offset(lockdown: &mut LockdownClient) -> Result<Option<i64>> {
    let value = value(lockdown, "TimeZoneOffsetFromUTC", None).await?;
    let seconds = value.and_then(|v| v.as_signed_integer().or(v.as_real().map(|v| v as i64)));
    Ok(seconds.filter(|seconds| is_utc_offset(*seconds)))
}

/// Asks for each value by name: a whole domain would bring the serial number and more.
async fn read(lockdown: &mut LockdownClient) -> Result<Info> {
    let name = string(lockdown, "DeviceName").await?;
    let model = string(lockdown, "ProductType").await?;
    let ios_version = string(lockdown, "ProductVersion").await?;
    let wifi_address = string(lockdown, "WiFiAddress").await?;

    let battery_level = number(lockdown, "BatteryCurrentCapacity", BATTERY).await?;
    let battery_state = BatteryState::from(
        boolean(lockdown, "BatteryIsCharging", BATTERY).await?,
        boolean(lockdown, "FullyCharged", BATTERY).await?,
        boolean(lockdown, "ExternalConnected", BATTERY).await?,
    );

    let storage_total_bytes = number(lockdown, "TotalDiskCapacity", STORAGE).await?;
    let storage_free_bytes = number(lockdown, "TotalDataAvailable", STORAGE).await?;
    let storage_used_bytes = storage_total_bytes
        .zip(storage_free_bytes)
        .and_then(|(total, free)| total.checked_sub(free));

    let info = Info {
        name,
        model,
        ios_version,
        battery_level,
        battery_state,
        storage_used_bytes,
        storage_free_bytes,
        storage_total_bytes,
        wifi_address,
    };
    if info == Info::default() {
        bail!("the device gave none of the values asked for");
    }
    Ok(info)
}

/// One value, or `None` if the device answered without giving it. A connection that broke is
/// an error: the values after it would look missing too.
async fn value(
    lockdown: &mut LockdownClient,
    key: &str,
    domain: Option<&str>,
) -> Result<Option<plist::Value>> {
    match lockdown.get_value(Some(key), domain).await {
        Ok(value) => Ok(Some(value)),
        Err(error @ (IdeviceError::Socket(_) | IdeviceError::NoEstablishedConnection)) => {
            Err(error).with_context(|| format!("the connection broke while reading {key}"))
        }
        Err(error) => {
            tracing::debug!("{key} not given: {error}");
            Ok(None)
        }
    }
}

async fn string(lockdown: &mut LockdownClient, key: &str) -> Result<Option<String>> {
    let value = value(lockdown, key, None).await?;
    Ok(value.and_then(|v| v.into_string()))
}

async fn number(lockdown: &mut LockdownClient, key: &str, domain: &str) -> Result<Option<u64>> {
    let value = value(lockdown, key, Some(domain)).await?;
    Ok(value.and_then(|v| v.as_unsigned_integer()))
}

async fn boolean(lockdown: &mut LockdownClient, key: &str, domain: &str) -> Result<Option<bool>> {
    let value = value(lockdown, key, Some(domain)).await?;
    Ok(value.and_then(|v| v.as_boolean()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    type Values = Vec<(&'static str, plist::Value)>;

    fn complete() -> Values {
        vec![
            ("DeviceName", "iPhone".into()),
            ("ProductType", "iPhone16,1".into()),
            ("ProductVersion", "27.3".into()),
            ("WiFiAddress", "02:00:00:00:00:01".into()),
            ("BatteryCurrentCapacity", 82.into()),
            ("BatteryIsCharging", true.into()),
            ("FullyCharged", false.into()),
            ("ExternalConnected", true.into()),
            ("TotalDiskCapacity", 128_000_000_000_u64.into()),
            ("TotalDataAvailable", 26_700_000_000_u64.into()),
        ]
    }

    /// Reads from a lockdown that gives `values`, refuses the others, and hangs up after
    /// `answers`. Returns what was read, and the domain and key of each request.
    async fn read_from(values: Values, answers: usize) -> (Result<Info>, Vec<(String, String)>) {
        let (mut lockdown, serve) = device(values, answers);
        let info = read(&mut lockdown).await;
        drop(lockdown);
        (info, serve.await.unwrap())
    }

    /// That lockdown, and the requests it got once it is dropped.
    fn device(
        values: Values,
        answers: usize,
    ) -> (
        LockdownClient,
        tokio::task::JoinHandle<Vec<(String, String)>>,
    ) {
        let (ours, mut device) = tokio::io::duplex(4096);
        let lockdown = LockdownClient::new(idevice::Idevice::new(Box::new(ours), "test"));
        let serve = tokio::spawn(async move {
            let mut asked = Vec::new();
            while asked.len() < answers {
                let Ok(length) = device.read_u32().await else {
                    break;
                };
                let mut body = vec![0; length as usize];
                device.read_exact(&mut body).await.unwrap();
                let request: plist::Dictionary = plist::from_bytes(&body).unwrap();
                assert_eq!(request["Request"].as_string(), Some("GetValue"));
                let text = |key: &str| {
                    let value = request.get(key).and_then(|v| v.as_string());
                    value.unwrap_or_default().to_owned()
                };
                let key = text("Key");
                let mut answer = plist::Dictionary::new();
                match values.iter().find(|(name, _)| *name == key) {
                    Some((_, value)) => answer.insert("Value".into(), value.clone()),
                    None => answer.insert("Error".into(), "MissingValue".into()),
                };
                asked.push((text("Domain"), key));
                let mut body = Vec::new();
                plist::to_writer_xml(&mut body, &answer).unwrap();
                device.write_u32(body.len() as u32).await.unwrap();
                device.write_all(&body).await.unwrap();
            }
            asked
        });
        (lockdown, serve)
    }

    #[tokio::test]
    async fn the_utc_offset_is_in_seconds() {
        for (value, offset) in [
            (Some(3600.into()), Some(3600)),
            (Some(plist::Value::Real(3600.0)), Some(3600)),
            (Some((-12600).into()), Some(-12600)),
            (Some(plist::Value::Real(19800.0)), Some(19800)),
            (Some(0.into()), Some(0)),
            (Some(1_800_000_000.into()), None),
            (Some("3600".into()), None),
            (None, None),
        ] {
            let values = value.iter().map(|v| ("TimeZoneOffsetFromUTC", v.clone()));
            let (mut lockdown, _) = device(values.collect(), usize::MAX);
            let read = read_utc_offset(&mut lockdown).await.unwrap();
            assert_eq!(read, offset, "{value:?}");
        }
    }

    #[tokio::test]
    async fn reads_every_value() {
        let (info, _) = read_from(complete(), usize::MAX).await;
        assert_eq!(
            info.unwrap(),
            Info {
                name: Some("iPhone".into()),
                model: Some("iPhone16,1".into()),
                ios_version: Some("27.3".into()),
                battery_level: Some(82),
                battery_state: Some(BatteryState::Charging),
                storage_used_bytes: Some(101_300_000_000),
                storage_free_bytes: Some(26_700_000_000),
                storage_total_bytes: Some(128_000_000_000),
                wifi_address: Some("02:00:00:00:00:01".into()),
            }
        );
    }

    /// No serial number, IMEI or phone number is asked for, by name or with a whole domain.
    #[tokio::test]
    async fn asks_only_for_these_values() {
        let (_, asked) = read_from(complete(), usize::MAX).await;
        let asked: Vec<_> = asked
            .iter()
            .map(|(d, k)| (d.as_str(), k.as_str()))
            .collect();
        assert_eq!(
            asked,
            [
                ("", "DeviceName"),
                ("", "ProductType"),
                ("", "ProductVersion"),
                ("", "WiFiAddress"),
                (BATTERY, "BatteryCurrentCapacity"),
                (BATTERY, "BatteryIsCharging"),
                (BATTERY, "FullyCharged"),
                (BATTERY, "ExternalConnected"),
                (STORAGE, "TotalDiskCapacity"),
                (STORAGE, "TotalDataAvailable"),
            ]
        );
    }

    #[tokio::test]
    async fn any_refused_value_is_left_out() {
        for (index, (missing, _)) in complete().into_iter().enumerate() {
            let mut values = complete();
            values.remove(index);
            let (info, asked) = read_from(values, usize::MAX).await;
            assert!(info.is_ok(), "{missing}: {info:?}");
            assert_eq!(asked.len(), complete().len(), "{missing}");
        }
        let (info, _) = read_from(vec![("DeviceName", "iPhone".into())], usize::MAX).await;
        let expected = Info {
            name: Some("iPhone".into()),
            ..Info::default()
        };
        assert_eq!(info.unwrap(), expected);
    }

    #[tokio::test]
    async fn a_value_of_another_type_is_left_out() {
        let mut values = complete();
        values[4].1 = "82".into();
        let (info, _) = read_from(values, usize::MAX).await;
        assert_eq!(info.unwrap().battery_level, None);
    }

    #[tokio::test]
    async fn a_device_that_gives_nothing_or_hangs_up_is_an_error() {
        let (info, _) = read_from(Vec::new(), usize::MAX).await;
        assert!(info.is_err());
        let (info, _) = read_from(complete(), 5).await;
        let error = format!("{:#}", info.unwrap_err());
        assert!(error.contains("connection broke"), "{error}");
    }

    #[test]
    fn battery_states() {
        use BatteryState::*;
        for (charging, full, plugged, state) in [
            (Some(true), Some(false), Some(true), Some(Charging)),
            (Some(false), Some(true), Some(true), Some(Full)),
            (Some(false), Some(false), Some(true), Some(NotCharging)),
            // Still at 100 % just after it was unplugged.
            (Some(false), Some(true), Some(false), Some(Unplugged)),
            (Some(true), None, None, Some(Charging)),
            (Some(false), None, None, Some(NotCharging)),
            (None, None, None, None),
        ] {
            assert_eq!(BatteryState::from(charging, full, plugged), state);
        }
    }
}
