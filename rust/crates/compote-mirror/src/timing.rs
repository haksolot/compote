//! Where the time between a touch and its picture goes, from compote-device's
//! `mirror-timing` events (microseconds of the wall clock we share).

use std::time::Instant;

use serde_json::Value;

use crate::probe::{Sample, table};

/// The rate of the device's RTP clock when its reports can't tell (measured in TASK-1d2a).
const RTP_RATE: f64 = 24_000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Line {
    read: u64,
    sent: u64,
    usb: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Picture {
    number: usize,
    rtp: u32,
    first: u64,
    last: u64,
    written: u64,
    packets: usize,
    bytes: usize,
}

/// The device's wall clock at an RTP time, and when its report came.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Report {
    clock: u64,
    rtp: u32,
    arrived: u64,
}

/// What was heard during a session.
#[derive(Debug, Default)]
pub struct Timing {
    lines: Vec<Line>,
    pictures: Vec<Picture>,
    reports: Vec<Report>,
    /// When we read pieces of video, with the number of the first picture begun in each.
    received: Vec<(Instant, usize)>,
    begun: usize,
}

impl Timing {
    /// Takes one `mirror-timing` event.
    pub fn event(&mut self, event: &Value) {
        let number = |key: &str| event.get(key)?.as_u64();
        let line = || {
            // Only the touches down are timed.
            let input: Value = serde_json::from_str(event.get("input")?.as_str()?).ok()?;
            (input["touch"] == "down").then_some(())?;
            Some(Line {
                read: number("read")?,
                sent: number("sent")?,
                usb: number("usb"),
            })
        };
        let picture = || {
            Some(Picture {
                number: number("picture")? as usize,
                rtp: number("rtp")? as u32,
                first: number("first")?,
                last: number("last")?,
                written: number("written")?,
                packets: number("packets")? as usize,
                bytes: number("bytes")? as usize,
            })
        };
        let report = || {
            Some(Report {
                clock: number("clock")?,
                rtp: number("rtp")? as u32,
                arrived: number("arrived")?,
            })
        };
        self.lines.extend(line());
        self.pictures.extend(picture());
        self.reports.extend(report());
    }

    /// `count` pictures began in what was read `at`.
    pub fn received(&mut self, count: usize, at: Instant) {
        if count > 0 {
            self.received.push((at, self.begun));
            self.begun += count;
        }
    }

    /// When the device captured what has this RTP time, on our clock. Its reports pair its
    /// two clocks; the one that seems to have come fastest is taken to have come at once, so
    /// this is late by the time of the way back, a millisecond or less over USB.
    fn captured(&self, rtp: u32) -> Option<f64> {
        let (first, last) = (self.reports.first()?, self.reports.last()?);
        let ahead = |to: u32, from: u32| f64::from(to.wrapping_sub(from) as i32);
        let seconds = last.clock.saturating_sub(first.clock) as f64 / 1e6;
        let measured = ahead(last.rtp, first.rtp) / seconds;
        let rate = if seconds >= 5.0 && measured > 1000.0 {
            measured
        } else {
            RTP_RATE
        };
        let behind = self
            .reports
            .iter()
            .map(|r| r.arrived as i64 - r.clock as i64)
            .min()?;
        let nearest = self
            .reports
            .iter()
            .min_by_key(|r| (rtp.wrapping_sub(r.rtp) as i32).unsigned_abs())?;
        let device = nearest.clock as f64 + ahead(rtp, nearest.rtp) / rate * 1e6;
        Some(device + behind as f64)
    }

    /// The picture that began to arrive then.
    fn picture(&self, received: Instant) -> Option<&Picture> {
        let (_, number) = self.received.iter().find(|(at, _)| *at == received)?;
        self.pictures.iter().find(|p| p.number == *number)
    }

    /// The way from the touch to its picture, stage by stage; empty when compote-device
    /// told nothing.
    pub fn report(&self, samples: &[Sample]) -> String {
        const STAGES: [&str; 8] = [
            "line sent to read",
            "read to report sent",
            "report to capture (iOS)",
            "capture to first packet",
            "first to last packet",
            "last packet to stdout",
            "stdout to received",
            "first sign to this picture",
        ];
        let mut stages = vec![Vec::new(); STAGES.len()];
        let (mut bytes, mut packets) = (Vec::new(), Vec::new());
        for sample in samples {
            let wall = |at: Instant| {
                let before = sample.presented.saturating_duration_since(at);
                sample.wall as f64 - before.as_secs_f64() * 1e6
            };
            let Some((received, picture)) =
                sample.received.and_then(|at| Some((at, self.picture(at)?)))
            else {
                continue;
            };
            let sent = wall(sample.sent);
            // The nearest: the clock is read twice, and may be set right in between.
            let apart = |line: &&Line| (line.read as i64).abs_diff(sent as i64);
            let nearest = self.lines.iter().min_by_key(apart);
            let Some(line) = nearest.filter(|line| apart(line) < 500_000) else {
                continue;
            };
            let gone = line.usb.unwrap_or(line.sent);
            let mut add = |stage: usize, from: f64, to: f64| {
                stages[stage].push((to - from) / 1000.0);
            };
            add(0, sent, line.read as f64);
            add(1, line.read as f64, gone as f64);
            if let Some(captured) = self.captured(picture.rtp) {
                add(2, gone as f64, captured);
                add(3, captured, picture.first as f64);
            }
            add(4, picture.first as f64, picture.last as f64);
            add(5, picture.last as f64, picture.written as f64);
            add(6, picture.written as f64, wall(received));
            if let Some(sign) = sample.sign {
                add(7, wall(sign), wall(received));
            }
            bytes.push(picture.bytes);
            packets.push(picture.packets);
        }
        if bytes.is_empty() {
            return String::new();
        }
        let rows: Vec<(&str, Vec<f64>)> = STAGES.into_iter().zip(stages).collect();
        let mut out = format!("Input to picture received, {} touches:\n", bytes.len());
        out += &table(&rows);
        let median = |values: &mut Vec<usize>| {
            values.sort_unstable();
            values[values.len() / 2]
        };
        out += &format!(
            "Its picture: {} bytes in {} packets (medians). Reports of the device's clock: {}.\n",
            median(&mut bytes),
            median(&mut packets),
            self.reports.len()
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn each_stage_of_a_touch_is_told() {
        let start = Instant::now();
        let at = |us: u64| start + Duration::from_micros(us);
        // Our wall clock says 1 s at `start`; the device's is 5 s ahead.
        let wall = |us: u64| 1_000_000 + us;
        let mut timing = Timing::default();
        for (seconds, way) in [(0, 9_000), (1, 500), (10, 3_000)] {
            let clock = wall(seconds * 1_000_000) + 5_000_000;
            let rtp = (u64::from(u32::MAX) - 999 + 24_000 * seconds) & 0xffff_ffff;
            let arrived = clock - 5_000_000 + way;
            timing.event(&json!({"clock": clock, "rtp": rtp, "arrived": arrived}));
        }
        timing.event(
            &json!({"input": r#"{"touch":"up","at":[1,2]}"#, "read": wall(2_000_100),
            "sent": wall(2_000_200), "usb": null}),
        );
        timing.event(
            &json!({"input": r#"{"touch":"down","at":[1,2]}"#, "read": wall(2_001_000),
            "sent": wall(2_001_500), "usb": wall(2_002_000)}),
        );
        // The next touch.
        timing.event(
            &json!({"input": r#"{"touch":"down","at":[1,2]}"#, "read": wall(3_001_000),
            "sent": wall(3_001_500), "usb": wall(3_002_000)}),
        );
        // Captured 2.08 s after the start.
        let rtp = (u64::from(u32::MAX) - 999 + 49_920) & 0xffff_ffff;
        timing.event(&json!({"picture": 3, "rtp": rtp, "first": wall(2_100_500),
            "last": wall(2_104_500), "written": wall(2_105_000), "packets": 4, "bytes": 4000}));
        timing.received(3, at(2_000_000));
        timing.received(1, at(2_105_500));
        let sample = Sample {
            sent: at(2_000_000),
            sign: Some(at(2_089_500)),
            received: Some(at(2_105_500)),
            decoded: at(2_120_000),
            presented: at(2_122_000),
            wall: wall(2_122_000),
        };
        let report = timing.report(&[sample]);
        let medians: Vec<f64> = report
            .lines()
            .filter(|l| l.starts_with("  ") && !l.contains("median"))
            .map(|l| l[28..].split_whitespace().next().unwrap().parse().unwrap())
            .collect();
        // The fastest report took 0.5 ms, which counts as the capture's.
        assert_eq!(
            medians,
            [1.0, 1.0, 78.5, 20.0, 4.0, 0.5, 0.5, 16.0],
            "{report}"
        );
        assert!(report.contains("4000 bytes in 4 packets"), "{report}");
    }

    #[test]
    fn a_line_read_before_it_was_sent_is_still_that_touch() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut timing = Timing::default();
        for read in [990_000u64, 2_000_000] {
            timing.event(
                &json!({"input": r#"{"touch":"down"}"#, "read": read, "sent": read,
                "usb": null}),
            );
        }
        timing.event(
            &json!({"picture": 0, "rtp": 1, "first": 1_050_000, "last": 1_050_000,
            "written": 1_050_000, "packets": 1, "bytes": 1}),
        );
        timing.received(1, at(50));
        let sample = Sample {
            sent: at(0),
            sign: None,
            received: Some(at(50)),
            decoded: at(60),
            presented: at(60),
            wall: 1_060_000,
        };
        let report = timing.report(&[sample]);
        assert!(
            report.contains("  line sent to read           -10.0"),
            "{report}"
        );
    }

    #[test]
    fn nothing_is_said_when_nothing_was_told() {
        assert_eq!(Timing::default().report(&[]), "");
    }
}
