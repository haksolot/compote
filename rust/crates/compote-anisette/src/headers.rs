//! The device and Anisette headers Apple's authentication services expect.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use crate::Otp;
use crate::assets::sha256_hex;
use crate::profile::SystemInfo;

/// Header name to value.
pub type Headers = BTreeMap<String, String>;

/// `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`, upper case.
pub fn format_uuid(identifier: [u8; 16]) -> String {
    let hex: String = identifier.iter().map(|b| format!("{b:02X}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// `YYYY-MM-DDTHH:MM:SSZ` for a time after the epoch.
pub(crate) fn iso8601(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The common Apple device headers sent with provisioning and authentication requests.
pub fn device_headers(identifier: [u8; 16], system: &SystemInfo) -> Headers {
    device_headers_at(identifier, system, SystemTime::now())
}

pub(crate) fn device_headers_at(
    identifier: [u8; 16],
    system: &SystemInfo,
    time: SystemTime,
) -> Headers {
    [
        ("X-Apple-I-MD-LU", sha256_hex(&identifier)),
        ("X-Mme-Device-Id", format_uuid(identifier).to_lowercase()),
        ("X-MMe-Client-Info", system.client_info()),
        ("X-Apple-I-SRL-NO", "0".to_string()),
        ("X-Apple-I-Client-Time", iso8601(time)),
        ("X-Apple-Locale", "en_US".to_string()),
        ("X-Apple-I-TimeZone", "UTC".to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

pub(crate) fn otp_headers(
    otp: &Otp,
    identifier: [u8; 16],
    routing_info: u64,
    system: &SystemInfo,
) -> Headers {
    let mut headers = device_headers(identifier, system);
    headers.insert("X-Apple-I-MD".into(), STANDARD.encode(&otp.password));
    headers.insert("X-Apple-I-MD-M".into(), STANDARD.encode(&otp.machine_id));
    headers.insert("X-Apple-I-MD-RINFO".into(), routing_info.to_string());
    headers
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn formats_times_and_uuids() {
        assert_eq!(iso8601(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(
            iso8601(UNIX_EPOCH + Duration::from_secs(1_798_243_200 + 3723)),
            "2026-12-26T01:02:03Z"
        );
        assert_eq!(
            iso8601(UNIX_EPOCH + Duration::from_secs(951_782_400)),
            "2000-02-29T00:00:00Z"
        );
        let id = [
            0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 1, 2, 3, 4, 5, 6, 7, 8,
        ];
        assert_eq!(format_uuid(id), "12345678-9ABC-DEF0-0102-030405060708");
    }

    #[test]
    fn device_headers_describe_the_pinned_mac() {
        let system = SystemInfo::current();
        let headers = device_headers_at([0; 16], system, UNIX_EPOCH);
        assert_eq!(
            headers["X-MMe-Client-Info"],
            "<MacBookPro17,1> <Mac OS X;27.2.1;26B131> <com.apple.AuthKit/1 (com.apple.akd/1.0)>"
        );
        assert_eq!(
            system.akd_user_agent(),
            "akd/1.0 CFNetwork/3896.200.61 Darwin/27.2.0"
        );
        assert_eq!(headers["X-Apple-I-MD-LU"], sha256_hex(&[0; 16]));
        assert_eq!(
            headers["X-Mme-Device-Id"],
            "00000000-0000-0000-0000-000000000000"
        );
    }
}
