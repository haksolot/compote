//! AWDL, the Wi-Fi link that AirDrop runs over, on any radio that carries 802.11 frames.
//!
//! [`Link`] finds the peers, elects a master with them, follows its schedule, and carries IPv6
//! packets in the slots it shares with each. It asks two things of its caller: a [`Radio`],
//! which only sends and receives frames, and the time. It stays on one channel, for a card that
//! switched while it is connected can lock up (the log of TASK-c9c0).
//!
//! AWDL has no authentication. Anyone near can join, send packets in any name, and become the
//! master by claiming the best metric: such a node moves everyone's slots, which stops traffic
//! until 5 s after it falls silent. What this module bounds is the rest: 32 peers, a queue of 64
//! packets for each, 16 packets in an aggregate, and a frame that is malformed is counted and
//! dropped. While made-up peers hold every place, a new one cannot join.
//!
//! The layouts come from owly's specification (MIT, <https://github.com/t4t5/owly>,
//! `docs/SPEC.md`). Those that a real iPhone (iOS 26) uses in owly's captures were checked
//! against them (`tests/captures`); what was not is marked "Unverified".

mod beacon;
mod election;
pub(crate) mod frame;
mod link;
mod schedule;

pub use frame::MacAddr;
pub use link::{Config, Event, Link, Radio, SendError};

/// The frame is malformed: what is wrong with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("malformed frame: {0}")]
pub(crate) struct Malformed(&'static str);

/// Reads little by little from the front of a frame.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], Malformed> {
        let (value, rest) = self.0.split_at_checked(n).ok_or(Malformed("cut short"))?;
        self.0 = rest;
        Ok(value)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Malformed> {
        let (value, rest) = self.0.split_first_chunk().ok_or(Malformed("cut short"))?;
        self.0 = rest;
        Ok(*value)
    }

    fn u8(&mut self) -> Result<u8, Malformed> {
        self.array().map(|[value]| value)
    }

    fn u16(&mut self) -> Result<u16, Malformed> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32, Malformed> {
        self.array().map(u32::from_le_bytes)
    }

    fn mac(&mut self) -> Result<MacAddr, Malformed> {
        self.array().map(MacAddr)
    }
}
