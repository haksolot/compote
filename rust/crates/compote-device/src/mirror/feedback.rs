//! When to send what the device expects at regular intervals.

use std::time::{Duration, Instant};

/// Something due every `period`, looked at on a timer that ticks irregularly.
pub struct Every {
    period: Duration,
    /// How much sooner than `period` still counts: half a tick.
    early: Duration,
    last: Instant,
}

impl Every {
    pub fn new(period: Duration, tick: Duration, now: Instant) -> Self {
        Every {
            period,
            early: tick / 2,
            last: now,
        }
    }

    /// Whether it is due; it is then taken as done. A tick a little early counts: waiting
    /// for the next one would send at half the rate. Windows' timers are 16 ms coarse, so
    /// that of two ticks 50 ms apart one is often seen 47 ms after the other.
    pub fn due(&mut self, now: Instant) -> bool {
        let due = now.saturating_duration_since(self.last) + self.early >= self.period;
        if due {
            self.last = now;
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(period: u64, ticks: &[u64]) -> Vec<u64> {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let mut every = Every::new(ms(period), ms(50), start);
        let mut due = |t: &u64| every.due(start + ms(*t));
        ticks.iter().copied().filter(|t| due(t)).collect()
    }

    #[test]
    fn a_tick_that_comes_early_is_not_skipped() {
        let ticks = [62, 109, 156, 203, 250, 312];
        assert_eq!(sent(50, &ticks), ticks);
    }

    #[test]
    fn a_longer_period_takes_its_ticks_only() {
        let ticks: Vec<u64> = (1..=40).map(|n| n * 50).collect();
        // Never sooner than half a tick before its time.
        assert_eq!(sent(1000, &ticks), [1000, 2000]);
    }
}
