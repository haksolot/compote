//! What to do with the video when ffmpeg may be late: feed it, or set it aside up to the
//! next key picture. Late frames are not shown (TASK-4ad9), but the picture never freezes
//! for want of a key picture either (TASK-471e).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Pictures an ffmpeg may hold until others follow, without being late: 3 at most seen,
/// depending on its version and options.
const HELD: usize = 3;
/// How long a picture ffmpeg has no reason to hold may wait before the video is late.
const LATE: Duration = Duration::from_millis(50);
/// Fed nothing more, ffmpeg catches up; a picture it dropped never comes out, hence this
/// limit, counted since the last picture that did.
const CATCH_UP: Duration = Duration::from_millis(200);
/// A device ignores a request that comes soon after a key picture (an iPhone, within
/// about half a second): how long to wait before asking again.
pub const ASK_AGAIN: Duration = Duration::from_millis(400);
/// How long the video is set aside for want of a key picture. Then ffmpeg is given all of
/// it and catches up, which shows late frames for a moment. It can't start again without
/// a key picture on what comes next: it refuses pictures whose references it hasn't seen.
const LIMIT: Duration = Duration::from_secs(1);

/// The pictures fed and not yet decoded.
#[derive(Debug, Clone, Copy)]
pub struct Waiting {
    pub count: usize,
    pub late: bool,
}

impl Waiting {
    /// `arrivals` is when each began to arrive, oldest first. A picture can be held only
    /// while fewer than HELD follow it: the oldest is late when it is still there LATE
    /// after that many did. So neither a steady backlog of HELD pictures nor a still
    /// screen counts as lateness.
    pub fn new(arrivals: &VecDeque<Instant>, now: Instant) -> Self {
        Waiting {
            count: arrivals.len(),
            late: arrivals
                .get(HELD)
                .is_some_and(|&followed| now.saturating_duration_since(followed) > LATE),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feed {
    /// What was set aside, if anything, then what arrived.
    All,
    /// From the key picture that arrived on; what was set aside is dropped.
    FromKey,
    /// Nothing: what arrived is set aside.
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub feed: Feed,
    /// Ask the device for a key picture.
    pub ask: bool,
    /// The pictures still waiting are lost: forget them.
    pub forget: bool,
}

#[derive(Debug, Default)]
enum State {
    #[default]
    Feeding,
    /// Late: fed nothing until ffmpeg has caught up. `left` pictures wait since `since`.
    Draining { since: Instant, left: usize },
    /// Fed nothing until the key picture asked for comes.
    Waiting {
        since: Instant,
        asked: Instant,
        lost: bool,
    },
    /// The key picture didn't come: fed everything, late until ffmpeg has caught up.
    CatchingUp { asked: Instant },
}

#[derive(Debug, Default)]
pub struct Gate {
    state: State,
}

impl Gate {
    /// Video arrived, in which a key picture begins (`key`) or not, or time passed
    /// (`arrived` false). To be called even when no video arrives: the screen may have
    /// stopped on a picture that was set aside.
    pub fn step(&mut self, now: Instant, waiting: Waiting, arrived: bool, key: bool) -> Step {
        let mut step = Step {
            feed: Feed::Nothing,
            ask: false,
            forget: false,
        };
        if let State::Feeding = self.state
            && arrived
            && waiting.late
            && !key
        {
            self.state = State::Draining {
                since: now,
                left: waiting.count,
            };
        }
        if let State::Draining { since, left } = &mut self.state {
            if waiting.count < *left {
                (*since, *left) = (now, waiting.count);
            }
            let lost = waiting.count > HELD;
            if lost && now < *since + CATCH_UP {
                return step;
            }
            step.ask = !key;
            self.state = State::Waiting {
                since: now,
                asked: now,
                lost,
            };
        }
        if let State::Waiting { asked, .. } | State::CatchingUp { asked } = &mut self.state
            && !key
            && now >= *asked + ASK_AGAIN
        {
            *asked = now;
            step.ask = true;
        }
        match self.state {
            State::Waiting { lost, .. } if key => {
                step.feed = Feed::FromKey;
                step.forget = lost;
                self.state = State::Feeding;
            }
            State::Waiting { since, asked, lost } if now >= since + LIMIT => {
                step.feed = Feed::All;
                step.forget = lost;
                self.state = State::CatchingUp { asked };
            }
            State::Waiting { .. } | State::Draining { .. } => {}
            State::CatchingUp { .. } => {
                step.feed = Feed::All;
                if key || !waiting.late {
                    step.ask = false;
                    self.state = State::Feeding;
                }
            }
            State::Feeding => step.feed = Feed::All,
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// 60 pictures a second through a Gate and a made-up decoder, for `seconds`.
    struct Sim {
        /// Pictures the decoder always holds.
        held: usize,
        /// When (ms) the decoder stops, and starts again.
        stall: (u64, u64),
        /// Whether the device answers its nth request (from 0).
        answers: fn(usize) -> bool,
        /// When (ms) the screen stops moving.
        still: u64,
        /// Pictures arrive two by two, late by up to 40 ms.
        jitter: bool,
    }

    #[derive(Debug, Default)]
    struct Seen {
        sent: usize,
        shown: Vec<(u64, usize)>,
        asked: Vec<u64>,
        /// The longest time without a picture shown, once started.
        longest_gap: u64,
    }

    impl Default for Sim {
        fn default() -> Self {
            Sim {
                held: 0,
                stall: (0, 0),
                answers: |_| true,
                still: u64::MAX,
                jitter: false,
            }
        }
    }

    impl Sim {
        fn run(&self, seconds: u64) -> Seen {
            let start = Instant::now();
            let mut gate = Gate::default();
            let mut seen = Seen::default();
            let mut arrivals: VecDeque<Instant> = VecDeque::new();
            let mut ids: VecDeque<usize> = VecDeque::new();
            // A new key picture 20 ms after a request the device answers, moving or not.
            let mut key_at: Option<u64> = None;
            let mut late_by = 0;
            let mut aside: Vec<(Instant, usize)> = Vec::new();
            for t in 0..seconds * 1000 {
                let now = start + ms(t);
                // It decodes a picture in 5 ms, when it isn't stalled.
                let stalled = (self.stall.0..self.stall.1).contains(&t);
                if t % 5 == 0 && !stalled && arrivals.len() > self.held {
                    arrivals.pop_front();
                    let last = seen.shown.last().map_or(t, |(at, _)| *at);
                    seen.longest_gap = seen.longest_gap.max(t - last);
                    seen.shown.extend(ids.pop_front().map(|id| (t, id)));
                }
                let mut asked = false;
                let key = key_at.is_some_and(|at| t >= at);
                let due = t % 50 == 0 || t % 50 == 17 || t % 50 == 34;
                late_by += usize::from(due && t < self.still);
                let burst = self.jitter && (t % 1000) < 40;
                if key || (late_by > 0 && !burst) {
                    for _ in 0..late_by.max(1) {
                        let waiting = Waiting::new(&arrivals, now);
                        let step = gate.step(now, waiting, true, key);
                        asked |= step.ask;
                        if step.forget {
                            arrivals.clear();
                            ids.clear();
                        }
                        if step.feed == Feed::FromKey {
                            aside.clear();
                        }
                        aside.push((now, seen.sent));
                        if step.feed != Feed::Nothing {
                            for (at, id) in aside.drain(..) {
                                arrivals.push_back(at);
                                ids.push_back(id);
                            }
                        }
                        seen.sent += 1;
                    }
                    late_by = 0;
                    if key {
                        key_at = None;
                    }
                }
                if t % 100 == 0 {
                    let step = gate.step(now, Waiting::new(&arrivals, now), false, false);
                    asked |= step.ask;
                    if step.feed == Feed::All {
                        for (at, id) in aside.drain(..) {
                            arrivals.push_back(at);
                            ids.push_back(id);
                        }
                    }
                }
                if asked {
                    if (self.answers)(seen.asked.len()) {
                        key_at = Some(t + 20);
                    }
                    seen.asked.push(t);
                }
            }
            seen
        }
    }

    #[test]
    fn a_decoder_that_always_holds_pictures_is_not_late() {
        for held in 0..=3 {
            for jitter in [false, true] {
                let seen = Sim {
                    held,
                    jitter,
                    ..Sim::default()
                }
                .run(10);
                assert_eq!(seen.asked, [0u64; 0], "held {held}, jitter {jitter}");
                assert_eq!(seen.sent, 600);
                assert_eq!(seen.shown.len(), 600 - held, "held {held}");
            }
        }
    }

    #[test]
    fn a_late_decoder_starts_again_at_a_key_picture() {
        let seen = Sim {
            stall: (2000, 3000),
            ..Sim::default()
        }
        .run(5);
        // One second without a picture: it gives up on those it fed, and tries again.
        assert!((1..=3).contains(&seen.asked.len()), "{:?}", seen.asked);
        // Nothing is late any more once the key picture is there.
        let shown = seen.shown.iter().filter(|(t, _)| *t > 3300).count();
        assert!(shown >= 100, "{shown}");
        assert!(seen.longest_gap <= 1020, "{}", seen.longest_gap);
    }

    #[test]
    fn a_request_the_device_ignores_is_made_again() {
        let seen = Sim {
            stall: (2000, 2200),
            answers: |n| n > 1,
            ..Sim::default()
        }
        .run(5);
        assert_eq!(seen.asked.len(), 3, "{:?}", seen.asked);
        for pair in seen.asked.windows(2) {
            assert!((400..=500).contains(&(pair[1] - pair[0])), "{pair:?}");
        }
        assert!(seen.longest_gap < 1200, "{}", seen.longest_gap);
    }

    #[test]
    fn the_video_goes_on_when_the_device_never_answers() {
        let seen = Sim {
            stall: (2000, 2200),
            answers: |_| false,
            ..Sim::default()
        }
        .run(10);
        assert!(seen.asked.len() >= 3, "{:?}", seen.asked);
        assert!(seen.longest_gap < 1300, "{}", seen.longest_gap);
        // Nothing was lost, and it has caught up: each picture is shown as it comes.
        let shown = seen.shown.iter().filter(|(t, _)| *t >= 5000).count();
        assert!((299..=301).contains(&shown), "{shown}");
        assert_eq!(seen.shown.last().map(|(_, id)| *id), Some(seen.sent - 1));
    }

    #[test]
    fn a_screen_that_stops_on_a_picture_set_aside_is_shown() {
        // It stops while the video is set aside: no video arrives any more.
        for answers in [|n| n > 0, |_| false] {
            let seen = Sim {
                stall: (2000, 2200),
                still: 2210,
                answers,
                ..Sim::default()
            }
            .run(5);
            assert!(seen.asked.len() >= 2, "{:?}", seen.asked);
            assert_eq!(seen.shown.last().map(|(_, id)| *id), Some(seen.sent - 1));
        }
    }

    #[test]
    fn a_still_screen_is_not_lateness() {
        let start = Instant::now();
        let held: VecDeque<Instant> = [0, 17, 33].map(|t| start + ms(t)).into();
        assert!(!Waiting::new(&held, start + ms(5000)).late);
        // The next picture, 5 s later: ffmpeg has only just been given what it waits for.
        let mut next = held.clone();
        next.push_back(start + ms(5000));
        assert!(!Waiting::new(&next, start + ms(5010)).late);
        assert!(Waiting::new(&next, start + ms(5051)).late);
    }
}
