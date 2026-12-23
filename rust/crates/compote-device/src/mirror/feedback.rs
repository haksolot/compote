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

/// When to tell the device that we are still there, and at which of its ports: it ends a
/// stream whose receiver is silent for `tuning::GIVE_UP`. Any packet of the stream gives the
/// port, since RTCP shares it: with its screen off the device sends no picture, only reports.
pub struct Liveness {
    port: Option<u16>,
    every: Every,
}

impl Liveness {
    /// How often: twenty of them fit in the time the device waits.
    pub const PERIOD: Duration = Duration::from_secs(1);

    pub fn new(tick: Duration, now: Instant) -> Self {
        Liveness {
            port: None,
            every: Every::new(Self::PERIOD, tick, now),
        }
    }

    /// The device sent something from `port`.
    pub fn heard(&mut self, port: u16) {
        self.port = Some(port);
    }

    /// Where to send a report, if one is due.
    pub fn due(&mut self, now: Instant) -> Option<u16> {
        self.port.filter(|_| self.every.due(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_minutes_of_nothing_new_on_screen_never_look_silent() {
        let start = Instant::now();
        let tick = Duration::from_millis(50);
        let mut liveness = Liveness::new(tick, start);
        // Before the device sent anything, there is nowhere to send to.
        assert_eq!(liveness.due(start + Duration::from_secs(1)), None);
        // One sender report, then nothing at all.
        liveness.heard(54094);
        let (mut last, mut longest) = (start, Duration::ZERO);
        for n in 1..=5 * 60 * 20 {
            let now = start + tick * n;
            if let Some(port) = liveness.due(now) {
                assert_eq!(port, 54094);
                longest = longest.max(now - last);
                last = now;
            }
        }
        assert!(start + Duration::from_secs(300) - last <= Liveness::PERIOD);
        let give_up = Duration::from_secs(super::super::tuning::GIVE_UP);
        assert!(longest * 10 < give_up, "{longest:?} between two reports");
    }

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
