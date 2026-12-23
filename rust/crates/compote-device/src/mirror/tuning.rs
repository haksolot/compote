//! What to ask of the device's encoder differently, to compare (`mirror-stream --try`,
//! hidden, TASK-4ad9). The names come from Apple's Device Hub, none is documented.

use std::{str::FromStr, time::Duration};

use idevice::core_device::negotiation::{SCREEN_HEVC_FLS, SCREEN_MAX_BITRATE};

#[derive(Debug, Clone, PartialEq)]
pub struct Tuning {
    /// The most bits a second offered; the device answers with it (`TXMaxBitrate`).
    pub bitrate: u64,
    /// The feature list of HEVC in the offer.
    pub features: String,
    /// `AVCMediaStreamNegotiatorAccessNetworkType`.
    pub network: i64,
    /// `clientSupportedFeatures`; Device Hub sends 140 for screen sharing (TASK-1d2a).
    pub client: u64,
    /// Acknowledge each picture.
    pub ack: bool,
    /// How often the receiver control report goes; never when `None`.
    pub control: Option<Duration>,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            bitrate: SCREEN_MAX_BITRATE,
            features: SCREEN_HEVC_FLS.into(),
            network: 1,
            client: 140,
            ack: true,
            control: Some(Duration::from_millis(50)),
        }
    }
}

/// One `NAME=VALUE`.
#[derive(Debug, Clone, PartialEq)]
pub enum Try {
    Bitrate(u64),
    Features(String),
    Network(i64),
    Client(u64),
    Ack(bool),
    Control(Option<Duration>),
}

impl FromStr for Try {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        fn number<T: FromStr>(value: &str) -> Result<T, String> {
            value
                .parse()
                .map_err(|_| format!("{value} is not a number"))
        }
        let (name, value) = text.split_once('=').ok_or("expected NAME=VALUE")?;
        Ok(match name {
            "bitrate" => Try::Bitrate(number(value)?),
            "features" => Try::Features(value.into()),
            "network" => Try::Network(number(value)?),
            "client" => Try::Client(number(value)?),
            "ack" => Try::Ack(match value {
                "on" => true,
                "off" => false,
                _ => return Err("ack is on or off".into()),
            }),
            "control" => Try::Control(match number(value)? {
                0 => None,
                ms => Some(Duration::from_millis(ms)),
            }),
            _ => {
                return Err(
                    "expected bitrate, features, network, client, ack or control (ms, 0 for never)"
                        .into(),
                );
            }
        })
    }
}

impl FromIterator<Try> for Tuning {
    fn from_iter<I: IntoIterator<Item = Try>>(tries: I) -> Self {
        let mut tuning = Tuning::default();
        for one in tries {
            match one {
                Try::Bitrate(value) => tuning.bitrate = value,
                Try::Features(value) => tuning.features = value,
                Try::Network(value) => tuning.network = value,
                Try::Client(value) => tuning.client = value,
                Try::Ack(value) => tuning.ack = value,
                Try::Control(value) => tuning.control = value,
            }
        }
        tuning
    }
}

/// What the device answered: the numbers and switches of its stream configuration, and the
/// names of the rest, which may hold addresses.
pub fn describe(config: &plist::Dictionary) -> String {
    let mut parts: Vec<String> = config
        .iter()
        .map(|(key, value)| match value {
            plist::Value::Integer(n) => format!("{key}={n}"),
            plist::Value::Real(n) => format!("{key}={n}"),
            plist::Value::Boolean(b) => format!("{key}={b}"),
            _ => format!("{key}=…"),
        })
        .collect();
    parts.sort();
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tuning(tries: &[&str]) -> Tuning {
        tries.iter().map(|t| t.parse::<Try>().unwrap()).collect()
    }

    #[test]
    fn nothing_tried_is_what_was_always_asked() {
        let tuning = tuning(&[]);
        assert_eq!(
            (tuning.bitrate, tuning.network, tuning.client),
            (6_000_000, 1, 140)
        );
        assert!(tuning.ack);
        assert_eq!(tuning.control, Some(Duration::from_millis(50)));
    }

    #[test]
    fn each_try_changes_one_thing() {
        let tuning = tuning(&[
            "bitrate=40000000",
            "features=FLS;MS:-1;",
            "ack=off",
            "control=0",
        ]);
        let expected = Tuning {
            bitrate: 40_000_000,
            features: "FLS;MS:-1;".into(),
            ack: false,
            control: None,
            ..Tuning::default()
        };
        assert_eq!(tuning, expected);
        assert!("speed=1".parse::<Try>().is_err());
        assert!("bitrate=lots".parse::<Try>().is_err());
    }

    #[test]
    fn the_answer_is_told_without_its_texts() {
        let mut config = plist::Dictionary::new();
        config.insert("Framerate".into(), plist::Value::Integer(60.into()));
        config.insert("Address".into(), plist::Value::String("fd00::1".into()));
        assert_eq!(describe(&config), "Address=… Framerate=60");
    }
}
