//! Comparing the device's clock with this computer's, the way NTP does.
//!
//! The computer notes when it asks (t0), the device when it received (t1) and answered (t2),
//! the computer when the answer came (t3). The device's clock is ahead by
//! ((t1 - t0) + (t2 - t3)) / 2, wrong by at most half the round trip, when all the delay is on
//! one side. The answer with the shortest round trip is the best one.

use std::{collections::VecDeque, time::Instant};

/// How many answers are kept: 10 s at one every 500 ms. Older ones would suffer from the
/// clocks' drift, about 0.02 ms per second.
const KEPT: usize = 20;

/// This computer's monotonic clock, in nanoseconds since `new`.
#[derive(Debug, Clone, Copy)]
pub struct Local(Instant);

impl Local {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self(Instant::now())
    }

    pub fn now(self) -> u64 {
        self.0.elapsed().as_nanos() as u64
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    /// How far the device's clock is ahead of ours.
    pub offset: i64,
    pub round_trip: u64,
}

#[derive(Debug, Default)]
pub struct Offset(VecDeque<Sample>);

impl Offset {
    pub fn add(&mut self, t0: u64, t1: u64, t2: u64, t3: u64) {
        let [a, b, c, d] = [t0, t1, t2, t3].map(i128::from);
        let round_trip = (d - a) - (c - b);
        if round_trip < 0 {
            return;
        }
        if self.0.len() == KEPT {
            self.0.pop_front();
        }
        self.0.push_back(Sample {
            offset: (((b - a) + (c - d)) / 2) as i64,
            round_trip: round_trip as u64,
        });
    }

    pub fn best(&self) -> Option<Sample> {
        self.0.iter().min_by_key(|s| s.round_trip).copied()
    }

    /// The device's time `device` on this computer's clock. Negative before `Local::new`.
    pub fn to_local(&self, device: u64) -> Option<i64> {
        Some((i128::from(device) - i128::from(self.best()?.offset)) as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shortest_round_trip_wins() {
        let mut offset = Offset::default();
        // The device is 1000 ahead. First 10 each way, then 10 one way and 90 back.
        offset.add(0, 1010, 1015, 25);
        offset.add(100, 1110, 1110, 200);
        assert_eq!(
            offset.best(),
            Some(Sample {
                offset: 1000,
                round_trip: 20
            })
        );
        assert_eq!(offset.to_local(1500), Some(500));
    }

    #[test]
    fn old_answers_are_forgotten() {
        let mut offset = Offset::default();
        offset.add(0, 0, 0, 1);
        for i in 0..KEPT as u64 {
            offset.add(i, i + 505, i + 505, i + 10);
        }
        assert_eq!(offset.best().unwrap().offset, 500);
    }
}
