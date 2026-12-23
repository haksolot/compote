//! Which Wi-Fi cards compote takes: those that AirDrop was seen to work on, and no other.

use std::{fs, path::Path};

use super::nl80211::{Abilities, Interface, Kind};

/// A kernel driver, and one of its cards or all of them.
pub struct Card {
    pub driver: &'static str,
    /// The PCI or USB numbers, as `8086:a0f0`.
    pub id: Option<&'static str>,
}

/// The cards that compote exchanged files with an iPhone on, and gave back each time.
///
/// Empty: none was tried yet (TASK-66fc). Add one only after such a trial, with its kernel in
/// the message of the commit. No option takes a card that is not here.
pub const TESTED: &[Card] = &[];

/// The kernel's simulated card (`mac80211_hwsim`), which the tests alone ask for.
const SIMULATED: &str = "mac80211_hwsim";

/// What users of owly saw on their cards, which is not a trial of compote's. Shown when such a
/// card is refused.
const REPORTED: &[(Card, &str)] = &[
    (
        Card {
            driver: "iwlwifi",
            id: Some("8086:095a"),
        },
        "its firmware fails at the start of each ad-hoc cell",
    ),
    (
        Card {
            driver: "iwlwifi",
            id: Some("8086:24fb"),
        },
        "its firmware fails at the start of each ad-hoc cell",
    ),
    (
        Card {
            driver: "iwlwifi",
            id: None,
        },
        "on some Intel cards the kernel panicked about one start in four \
         (https://github.com/t4t5/owly/issues/123)",
    ),
    (
        Card {
            driver: "ath11k_pci",
            id: None,
        },
        "it cannot listen beside its Wi-Fi",
    ),
    (
        Card {
            driver: "ath12k_wifi7_pci",
            id: None,
        },
        "it does not hear the iPhone",
    ),
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hardware {
    pub driver: String,
    pub id: Option<String>,
}

impl Hardware {
    /// Of the interface of this name, from `/sys`.
    pub fn of(name: &str) -> Hardware {
        let device = Path::new("/sys/class/net").join(name).join("device");
        let driver = fs::read_link(device.join("driver")).ok();
        let driver = driver.as_deref().and_then(Path::file_name);
        let pair = |at: &Path, first, second| {
            let read = |file| fs::read_to_string(at.join(file)).ok();
            let (first, second): (String, String) = (read(first)?, read(second)?);
            let number = |s: &str| s.trim().trim_start_matches("0x").to_owned();
            Some(format!("{}:{}", number(&first), number(&second)))
        };
        // Of USB, the interface is a part of the device that has the numbers.
        let id = pair(&device, "vendor", "device")
            .or_else(|| pair(&device.join(".."), "idVendor", "idProduct"));
        Hardware {
            driver: driver.map_or("no driver".into(), |d| d.to_string_lossy().into_owned()),
            id,
        }
    }

    fn is(&self, card: &Card) -> bool {
        self.driver == card.driver && card.id.is_none_or(|id| self.id.as_deref() == Some(id))
    }
}

/// A card with a Wi-Fi station on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub station: Interface,
    pub hardware: Hardware,
    pub abilities: Abilities,
    /// Another of its interfaces that is on a channel.
    pub busy: Option<String>,
}

impl Candidate {
    /// Why compote does not take it. `simulated` asks for the kernel's simulated card, and for
    /// it only.
    fn refusal(&self, tested: &[Card], simulated: bool) -> Option<String> {
        let is_simulated = self.hardware.driver == SIMULATED;
        if simulated && !is_simulated {
            return Some("only a simulated card was asked for".into());
        }
        if !simulated && is_simulated {
            return Some("it is simulated, for tests only".into());
        }
        if !simulated && !tested.iter().any(|c| self.hardware.is(c)) {
            let known = REPORTED.iter().find(|(card, _)| self.hardware.is(card));
            let known = known.map_or(String::new(), |(_, what)| {
                format!("; users of owly report that {what}")
            });
            return Some(format!("AirDrop was never tried on this card{known}"));
        }
        if let Some(name) = &self.busy {
            return Some(format!("its interface {name} is in use too"));
        }
        let Abilities {
            cell,
            monitor,
            channel,
        } = self.abilities;
        let reason = match (cell, monitor, channel) {
            (false, ..) => "it has no ad-hoc mode, which acknowledges the iPhone's frames",
            (_, false, _) => "it has no monitor mode, which hears the iPhone's frames",
            (.., false) => "it may not send on channel 6",
            _ => return None,
        };
        Some(reason.into())
    }
}

/// Every card that has a station, among the interfaces of this computer.
pub fn candidates(
    interfaces: &[Interface],
    hardware: impl Fn(&str) -> Hardware,
    mut abilities: impl FnMut(u32) -> Abilities,
) -> Vec<Candidate> {
    let stations = interfaces.iter().filter(|i| i.kind == Kind::Station);
    stations
        .map(|station| {
            let others = interfaces.iter().filter(|i| i.index != station.index);
            let mut busy = others.filter(|i| i.wiphy == station.wiphy && i.frequency.is_some());
            Candidate {
                hardware: hardware(&station.name),
                abilities: abilities(station.wiphy),
                busy: busy.next().map(|i| i.name.clone()),
                station: station.clone(),
            }
        })
        .collect()
}

/// The first card that can be taken, or why none can, a line for each.
pub fn choose(
    candidates: Vec<Candidate>,
    tested: &[Card],
    simulated: bool,
) -> Result<Candidate, String> {
    let mut reasons = Vec::new();
    for candidate in candidates {
        let Some(reason) = candidate.refusal(tested, simulated) else {
            return Ok(candidate);
        };
        let Hardware { driver, id } = &candidate.hardware;
        let id = id.as_ref().map_or(String::new(), |id| format!(", {id}"));
        let name = &candidate.station.name;
        reasons.push(format!("{name} ({driver}{id}): {reason}"));
    }
    if reasons.is_empty() {
        return Err("this computer has no Wi-Fi card that is on".into());
    }
    Err(reasons.join("\n"))
}
