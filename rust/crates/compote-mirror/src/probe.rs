//! `--latency-probe`: touches a point again and again and times, for each touch, how
//! long the change takes to reach the window, stage by stage.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::detect;
use crate::geometry::Size;

/// How long the picture must stay unchanged before the next touch.
pub const SETTLE: Duration = Duration::from_millis(700);
/// A touch that shows no change within this is a miss.
pub const TIMEOUT: Duration = Duration::from_secs(2);

/// One touch, timed: when the line was sent, when the picture showing the change began
/// to arrive from mirror-stream, when it was decoded and when it was presented.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub sent: Instant,
    /// When the first picture that differs at all began to arrive.
    pub sign: Option<Instant>,
    pub received: Option<Instant>,
    pub decoded: Instant,
    pub presented: Instant,
    /// The wall clock when it was presented, in microseconds.
    pub wall: u64,
}

/// What the window must do for the probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Send a `touch` line, `"down"` or `"up"`, at the probe's point.
    Touch(&'static str),
    /// Enough samples: print the report and stop.
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    pub median: f64,
    pub p90: f64,
    pub min: f64,
    pub max: f64,
}

/// Median, 90th percentile (nearest rank), min and max of some milliseconds.
pub fn summary(ms: &[f64]) -> Option<Summary> {
    let mut sorted = ms.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let (&min, &max) = (sorted.first()?, sorted.last()?);
    let median = if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    };
    let p90 = sorted[(0.9 * n as f64).ceil() as usize - 1];
    Some(Summary {
        median,
        p90,
        min,
        max,
    })
}

/// The probe's report: each stage's median, 90th percentile, min and max in ms.
pub fn report(samples: &[Sample], misses: usize) -> String {
    let ms = |from: Instant, to: Instant| to.saturating_duration_since(from).as_secs_f64() * 1000.0;
    let out = format!(
        "Latency over {} touches ({misses} missed), in ms:\n",
        samples.len()
    );
    let received: Vec<&Sample> = samples.iter().filter(|s| s.received.is_some()).collect();
    out + &table(&[
        (
            "click to screen",
            samples.iter().map(|s| ms(s.sent, s.presented)).collect(),
        ),
        (
            "input to picture received",
            received
                .iter()
                .filter_map(|s| Some(ms(s.sent, s.received?)))
                .collect(),
        ),
        (
            "received to decoded",
            received
                .iter()
                .filter_map(|s| Some(ms(s.received?, s.decoded)))
                .collect(),
        ),
        (
            "decoded to presented",
            samples.iter().map(|s| ms(s.decoded, s.presented)).collect(),
        ),
    ])
}

/// One line for each stage that has values, in ms: median, 90th percentile, min and max.
pub fn table(stages: &[(&str, Vec<f64>)]) -> String {
    let mut out = format!(
        "  {:26}{:>7}{:>7}{:>7}{:>7}\n",
        "", "median", "p90", "min", "max"
    );
    for (label, values) in stages {
        if let Some(s) = summary(values) {
            out += &format!(
                "  {label:26}{:>7.1}{:>7.1}{:>7.1}{:>7.1}\n",
                s.median, s.p90, s.min, s.max
            );
        }
    }
    out
}

fn wall() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_micros() as u64
}

enum State {
    Settling,
    Pressed {
        sent: Instant,
        sign: Option<Instant>,
        baseline: Vec<u32>,
        size: Size,
    },
}

pub struct Probe {
    /// The point, as a fraction of the picture's width and height.
    at: (f64, f64),
    wanted: usize,
    state: State,
    last: Option<(Vec<u32>, Size)>,
    last_change: Instant,
    pub samples: Vec<Sample>,
    pub misses: usize,
}

impl Probe {
    pub fn new(at: (f64, f64), wanted: usize, now: Instant) -> Self {
        Probe {
            at,
            wanted,
            state: State::Settling,
            last: None,
            last_change: now,
            samples: Vec::new(),
            misses: 0,
        }
    }

    /// The point touched, as a fraction of the picture's width and height.
    pub fn at(&self) -> (f64, f64) {
        self.at
    }

    fn point(&self, size: Size) -> (f64, f64) {
        (self.at.0 * size.w as f64, self.at.1 * size.h as f64)
    }

    /// A frame was presented.
    pub fn on_frame(
        &mut self,
        pixels: &[u32],
        size: Size,
        received: Option<Instant>,
        decoded: Instant,
        presented: Instant,
    ) -> Vec<Act> {
        let at = self.point(size);
        let mut acts = Vec::new();
        match &mut self.state {
            State::Settling => {
                if let Some((last, last_size)) = &self.last
                    && (*last_size != size || detect::changed(last, pixels, size, at))
                {
                    self.last_change = presented;
                }
            }
            State::Pressed {
                sent,
                sign,
                baseline,
                size: base_size,
            } => {
                let same = *base_size == size;
                if sign.is_none() && same && detect::stirred(baseline, pixels, size, at) {
                    *sign = received;
                }
                if same && detect::changed(baseline, pixels, size, at) {
                    self.samples.push(Sample {
                        sent: *sent,
                        sign: *sign,
                        received,
                        decoded,
                        presented,
                        wall: wall(),
                    });
                    self.state = State::Settling;
                    self.last_change = presented;
                    acts.push(Act::Touch("up"));
                    if self.samples.len() >= self.wanted {
                        acts.push(Act::Done);
                    }
                }
            }
        }
        self.last = Some((pixels.to_vec(), size));
        acts
    }

    /// Time passed.
    pub fn tick(&mut self, now: Instant) -> Vec<Act> {
        match &self.state {
            State::Settling => match &self.last {
                Some((last, size)) if now >= self.last_change + SETTLE => {
                    self.state = State::Pressed {
                        sent: now,
                        sign: None,
                        baseline: last.clone(),
                        size: *size,
                    };
                    vec![Act::Touch("down")]
                }
                _ => Vec::new(),
            },
            State::Pressed { sent, .. } if now >= *sent + TIMEOUT => {
                self.misses += 1;
                self.state = State::Settling;
                self.last_change = now;
                vec![Act::Touch("up")]
            }
            State::Pressed { .. } => Vec::new(),
        }
    }

    /// When `tick` should next be called.
    pub fn deadline(&self) -> Instant {
        match &self.state {
            State::Settling => self.last_change + SETTLE,
            State::Pressed { sent, .. } => *sent + TIMEOUT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size { w: 100, h: 200 };

    fn grey() -> Vec<u32> {
        vec![0x00808080; 100 * 200]
    }

    fn lit() -> Vec<u32> {
        let mut f = grey();
        for y in 95..105 {
            for x in 45..55 {
                f[y * 100 + x] = 0x00ffffff;
            }
        }
        f
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_report_breaks_the_latency_down() {
        let t = Instant::now();
        let sample = |r: u64, d: u64, p: u64| Sample {
            sent: t,
            received: Some(t + ms(r)),
            decoded: t + ms(d),
            presented: t + ms(p),
            sign: None,
            wall: 0,
        };
        let report = report(
            &[sample(20, 40, 45), sample(30, 52, 55), sample(25, 45, 48)],
            1,
        );
        let lines: Vec<&str> = report.lines().collect();
        assert_eq!(
            lines,
            [
                "Latency over 3 touches (1 missed), in ms:",
                "                             median    p90    min    max",
                "  click to screen              48.0   55.0   45.0   55.0",
                "  input to picture received    25.0   30.0   20.0   30.0",
                "  received to decoded          20.0   22.0   20.0   22.0",
                "  decoded to presented          3.0    5.0    3.0    5.0",
            ]
        );
    }

    #[test]
    fn summaries() {
        let s = summary(&[30.0, 10.0, 50.0, 20.0, 40.0]).unwrap();
        assert_eq!(
            s,
            Summary {
                median: 30.0,
                p90: 50.0,
                min: 10.0,
                max: 50.0
            }
        );
        let s = summary(&[1.0, 2.0, 3.0, 4.0]).unwrap();
        assert_eq!(s.median, 2.5);
        let ten: Vec<f64> = (1..=10).map(f64::from).collect();
        assert_eq!(summary(&ten).unwrap().p90, 9.0);
        assert_eq!(summary(&[]), None);
    }

    #[test]
    fn touches_once_the_picture_has_settled() {
        let t = Instant::now();
        let mut p = Probe::new((0.5, 0.5), 2, t);
        assert_eq!(p.on_frame(&grey(), SIZE, None, t, t), vec![]);
        assert_eq!(p.tick(t + ms(300)), vec![]);
        assert_eq!(p.deadline(), t + SETTLE);
        assert_eq!(p.tick(t + SETTLE), vec![Act::Touch("down")]);
    }

    #[test]
    fn a_changing_picture_puts_the_touch_off() {
        let t = Instant::now();
        let mut p = Probe::new((0.5, 0.5), 2, t);
        p.on_frame(&grey(), SIZE, None, t, t);
        p.on_frame(&lit(), SIZE, None, t + ms(500), t + ms(500));
        assert_eq!(p.tick(t + SETTLE), vec![]);
        assert_eq!(p.tick(t + ms(500) + SETTLE), vec![Act::Touch("down")]);
    }

    #[test]
    fn the_first_changed_frame_is_timed_and_the_finger_lifted() {
        let t = Instant::now();
        let mut p = Probe::new((0.5, 0.5), 2, t);
        p.on_frame(&grey(), SIZE, None, t, t);
        let sent = t + SETTLE;
        p.tick(sent);
        // A frame without the change, then the one with it.
        assert_eq!(
            p.on_frame(
                &grey(),
                SIZE,
                Some(sent + ms(10)),
                sent + ms(12),
                sent + ms(13)
            ),
            vec![]
        );
        // The key begins to light up: the first sign, not yet the change.
        let faint: Vec<u32> = std::iter::zip(grey(), lit())
            .map(|(a, b)| if a == b { a } else { 0x00989898 })
            .collect();
        let acts = p.on_frame(&faint, SIZE, Some(sent + ms(14)), sent, sent);
        assert_eq!(acts, vec![]);
        let acts = p.on_frame(
            &lit(),
            SIZE,
            Some(sent + ms(30)),
            sent + ms(50),
            sent + ms(52),
        );
        assert_eq!(acts, vec![Act::Touch("up")]);
        assert_eq!(
            p.samples,
            vec![Sample {
                sent,
                sign: Some(sent + ms(14)),
                received: Some(sent + ms(30)),
                decoded: sent + ms(50),
                presented: sent + ms(52),
                wall: p.samples[0].wall,
            }]
        );
    }

    #[test]
    fn done_after_the_samples_wanted() {
        let t = Instant::now();
        let mut p = Probe::new((0.5, 0.5), 1, t);
        p.on_frame(&grey(), SIZE, None, t, t);
        p.tick(t + SETTLE);
        let acts = p.on_frame(&lit(), SIZE, None, t + SETTLE + ms(40), t + SETTLE + ms(41));
        assert_eq!(acts, vec![Act::Touch("up"), Act::Done]);
    }

    #[test]
    fn no_change_in_time_is_a_miss() {
        let t = Instant::now();
        let mut p = Probe::new((0.5, 0.5), 2, t);
        p.on_frame(&grey(), SIZE, None, t, t);
        let sent = t + SETTLE;
        p.tick(sent);
        assert_eq!(p.deadline(), sent + TIMEOUT);
        assert_eq!(p.tick(sent + TIMEOUT), vec![Act::Touch("up")]);
        assert_eq!((p.misses, p.samples.len()), (1, 0));
        // And it settles again before the next touch.
        assert_eq!(p.tick(sent + TIMEOUT + ms(100)), vec![]);
        assert_eq!(p.tick(sent + TIMEOUT + SETTLE), vec![Act::Touch("down")]);
    }

    #[test]
    fn the_point_is_where_the_change_is_looked_for() {
        let t = Instant::now();
        // The lit block is at the centre; a probe at the top left doesn't see it.
        let mut p = Probe::new((0.1, 0.1), 1, t);
        p.on_frame(&grey(), SIZE, None, t, t);
        p.tick(t + SETTLE);
        assert_eq!(
            p.on_frame(&lit(), SIZE, None, t + SETTLE + ms(40), t + SETTLE + ms(41)),
            vec![]
        );
    }

    #[test]
    fn no_touch_before_any_frame() {
        let t = Instant::now();
        let mut p = Probe::new((0.5, 0.5), 1, t);
        assert_eq!(p.tick(t + SETTLE * 3), vec![]);
    }
}
