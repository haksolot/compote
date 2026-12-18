//! The devices compote can reach, over USB and over Wi-Fi, as `devices` lists them.

use std::net::SocketAddr;

/// Which transports to look at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Transport {
    /// USB first; Wi-Fi for the paired devices that aren't plugged in.
    Any,
    Usb,
    Wifi,
}

impl Transport {
    pub fn usb(self) -> bool {
        self != Transport::Wifi
    }
    pub fn wifi(self) -> bool {
        self != Transport::Usb
    }
}

/// One reachable device.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Device {
    pub udid: String,
    pub name: String,
    /// `usb` or `wifi`.
    pub connection: &'static str,
    /// Over Wi-Fi, the address to pass back with --host.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<SocketAddr>,
}

/// USB devices, then Wi-Fi devices that aren't also on USB: a cable is faster and needs no pairing.
pub fn merge(usb: Vec<(String, String)>, wifi: Vec<(String, String, SocketAddr)>) -> Vec<Device> {
    let mut devices: Vec<Device> = usb
        .into_iter()
        .map(|(udid, name)| Device {
            udid,
            name,
            connection: "usb",
            host: None,
        })
        .collect();
    for (udid, name, host) in wifi {
        if !devices.iter().any(|d| d.udid == udid) {
            devices.push(Device {
                udid,
                name,
                connection: "wifi",
                host: Some(host),
            });
        }
    }
    devices
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr() -> SocketAddr {
        "192.168.1.18:49152".parse().unwrap()
    }

    #[test]
    fn prefers_usb_for_a_device_on_both() {
        let devices = merge(
            vec![("A".into(), "Phone".into())],
            vec![
                ("A".into(), "Phone".into(), addr()),
                ("B".into(), "Pad".into(), addr()),
            ],
        );
        assert_eq!(
            devices,
            vec![
                Device {
                    udid: "A".into(),
                    name: "Phone".into(),
                    connection: "usb",
                    host: None
                },
                Device {
                    udid: "B".into(),
                    name: "Pad".into(),
                    connection: "wifi",
                    host: Some(addr())
                },
            ]
        );
    }

    #[test]
    fn serializes_the_host_only_over_wifi() {
        let json = serde_json::to_string(&merge(
            vec![("A".into(), "Phone".into())],
            vec![("B".into(), "Pad".into(), addr())],
        ))
        .unwrap();
        assert_eq!(
            json,
            r#"[{"udid":"A","name":"Phone","connection":"usb"},{"udid":"B","name":"Pad","connection":"wifi","host":"192.168.1.18:49152"}]"#
        );
    }

    #[test]
    fn transports() {
        assert!(Transport::Any.usb() && Transport::Any.wifi());
        assert!(Transport::Usb.usb() && !Transport::Usb.wifi());
        assert!(!Transport::Wifi.usb() && Transport::Wifi.wifi());
    }
}
