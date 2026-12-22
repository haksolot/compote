//! The election: each node says which master it follows, how good that master is and how many
//! hops away, and follows the peer that offers the best.

use super::MacAddr;

/// The longest way to a master. When a master vanishes, nodes that follow each other in a ring
/// keep its memory alive, one hop further each time: this is where it ends.
const MAX_HOPS: u32 = 10;

/// What a node says of its master.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claim {
    pub master: MacAddr,
    /// The node it takes the schedule from: the master, or one on the way to it.
    pub sync: MacAddr,
    pub hops: u32,
    pub metric: u32,
    /// An iPhone that is the master adds one about every 3 s.
    pub counter: u32,
}

impl Claim {
    pub fn own(address: MacAddr, metric: u32) -> Claim {
        Claim {
            master: address,
            sync: address,
            hops: 0,
            metric,
            counter: 0,
        }
    }
}

/// Follows the best of `peers`, or nobody.
///
/// The metric decides, then the counter, then the higher address of the master, so that every
/// node ranks two masters alike; for one master, the shortest way, then the higher address of
/// the peer. Unverified: all but the metric. In every capture we have, the iPhone has the best
/// metric by far.
pub fn elect(own: Claim, peers: impl Iterator<Item = (MacAddr, Claim)>) -> Claim {
    let us = own.master;
    peers
        .filter(|(peer, claim)| {
            // One that follows us offers only ourselves, and one whose claim contradicts itself
            // nothing.
            claim.hops < MAX_HOPS
                && claim.sync != us
                && claim.master != us
                && (claim.hops == 0) == (claim.master == *peer)
        })
        .map(|(peer, claim)| Claim {
            sync: peer,
            hops: claim.hops + 1,
            ..claim
        })
        .chain([own])
        .max_by_key(|c| {
            let hops = std::cmp::Reverse(c.hops);
            (c.metric, c.counter, c.master, hops, c.sync)
        })
        .unwrap_or(own)
}
