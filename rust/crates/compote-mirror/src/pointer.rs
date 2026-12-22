//! The mouse as a finger: SPEC-2677 `touch` lines from presses, moves, releases and the
//! wheel. Points are in video pixels (see `geometry`).

use std::time::{Duration, Instant};

use serde_json::Value;

use crate::geometry::Size;

/// How long the wheel may rest before the scrolling finger is lifted.
pub const SCROLL_IDLE: Duration = Duration::from_millis(150);

fn touch(phase: &str, at: (f64, f64)) -> Value {
    serde_json::json!({"touch": phase, "at": [at.0 as i64, at.1 as i64]})
}

/// Whole video pixels: the device takes no finer position from a mouse.
fn pixel(at: (f64, f64)) -> (f64, f64) {
    (at.0.round(), at.1.round())
}

/// The left button as a finger on the screen.
#[derive(Debug, Default)]
pub struct Pointer {
    /// Where the finger is, while it is down.
    down: Option<(f64, f64)>,
}

impl Pointer {
    /// The button went down; `at` is `None` off the picture, where it does nothing.
    pub fn press(&mut self, at: Option<(f64, f64)>) -> Option<Value> {
        let at = pixel(at?);
        self.down = Some(at);
        Some(touch("down", at))
    }

    /// The cursor moved to `at` (clamped onto the picture).
    pub fn moved(&mut self, at: (f64, f64)) -> Option<Value> {
        let at = pixel(at);
        let down = self.down.as_mut()?;
        if *down == at {
            return None;
        }
        *down = at;
        Some(touch("move", at))
    }

    /// The button went up at `at` (clamped onto the picture).
    pub fn release(&mut self, at: (f64, f64)) -> Option<Value> {
        self.down.take()?;
        Some(touch("up", pixel(at)))
    }

    /// The window lost the mouse (focus, cursor left with the button up elsewhere), or the
    /// picture turned under it.
    pub fn cancel(&mut self) -> Option<Value> {
        self.down.take().map(|at| touch("up", at))
    }

    pub fn is_down(&self) -> bool {
        self.down.is_some()
    }
}

/// The wheel as a finger dragging the screen.
#[derive(Debug, Default)]
pub struct Scroll {
    finger: Option<((f64, f64), Instant)>,
}

impl Scroll {
    /// The wheel moved the content `by` video pixels with the cursor at `cursor` (`None`
    /// off the picture) of a `video` of this size.
    pub fn wheel(
        &mut self,
        cursor: Option<(f64, f64)>,
        by: (f64, f64),
        video: Size,
        now: Instant,
    ) -> Vec<Value> {
        let mut lines = Vec::new();
        let at = match self.finger {
            Some((at, _)) => at,
            None => {
                let Some(cursor) = cursor else { return lines };
                let at = pixel(cursor);
                lines.push(touch("down", at));
                at
            }
        };
        let wanted = pixel((at.0 + by.0, at.1 + by.1));
        let to = (
            wanted.0.clamp(0.0, video.w as f64),
            wanted.1.clamp(0.0, video.h as f64),
        );
        lines.push(touch("move", to));
        if wanted == to {
            self.finger = Some((to, now));
        } else {
            lines.push(touch("up", to));
            self.finger = None;
        }
        lines
    }

    /// Lifts the finger once the wheel has rested for `SCROLL_IDLE`.
    pub fn idle(&mut self, now: Instant) -> Option<Value> {
        let (at, last) = self.finger?;
        if now < last + SCROLL_IDLE {
            return None;
        }
        self.finger = None;
        Some(touch("up", at))
    }

    /// Lifts the finger at once: the picture turned under it.
    pub fn cancel(&mut self) -> Option<Value> {
        self.finger.take().map(|(at, _)| touch("up", at))
    }

    /// When `idle` should next be called.
    pub fn deadline(&self) -> Option<Instant> {
        self.finger.map(|(_, last)| last + SCROLL_IDLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const VIDEO: Size = Size { w: 1184, h: 2560 };

    #[test]
    fn a_click_on_the_picture_is_a_touch_down_and_up() {
        let mut p = Pointer::default();
        assert_eq!(
            p.press(Some((592.4, 1280.6))),
            Some(json!({"touch": "down", "at": [592, 1281]}))
        );
        assert!(p.is_down());
        assert_eq!(
            p.release((592.4, 1280.6)),
            Some(json!({"touch": "up", "at": [592, 1281]}))
        );
        assert!(!p.is_down());
    }

    #[test]
    fn a_drag_sends_moves_but_not_twice_the_same_pixel() {
        let mut p = Pointer::default();
        p.press(Some((100.0, 100.0)));
        assert_eq!(
            p.moved((100.0, 150.0)),
            Some(json!({"touch": "move", "at": [100, 150]}))
        );
        assert_eq!(p.moved((100.2, 150.3)), None);
        assert_eq!(
            p.moved((100.0, 220.0)),
            Some(json!({"touch": "move", "at": [100, 220]}))
        );
    }

    #[test]
    fn nothing_happens_off_the_picture_or_without_a_press() {
        let mut p = Pointer::default();
        assert_eq!(p.press(None), None);
        assert_eq!(p.moved((10.0, 10.0)), None);
        assert_eq!(p.release((10.0, 10.0)), None);
        assert_eq!(p.cancel(), None);
    }

    #[test]
    fn losing_the_mouse_lifts_the_finger_where_it_was() {
        let mut p = Pointer::default();
        p.press(Some((10.0, 20.0)));
        p.moved((30.0, 40.0));
        assert_eq!(p.cancel(), Some(json!({"touch": "up", "at": [30, 40]})));
        assert!(!p.is_down());
    }

    #[test]
    fn the_wheel_puts_a_finger_down_and_drags_it() {
        let t = Instant::now();
        let mut s = Scroll::default();
        assert_eq!(
            s.wheel(Some((500.0, 1000.0)), (0.0, -120.0), VIDEO, t),
            vec![
                json!({"touch": "down", "at": [500, 1000]}),
                json!({"touch": "move", "at": [500, 880]})
            ]
        );
        assert_eq!(
            s.wheel(
                Some((900.0, 10.0)),
                (0.0, -120.0),
                VIDEO,
                t + Duration::from_millis(30)
            ),
            vec![json!({"touch": "move", "at": [500, 760]})]
        );
        assert_eq!(
            s.deadline(),
            Some(t + Duration::from_millis(30) + SCROLL_IDLE)
        );
    }

    #[test]
    fn the_finger_is_lifted_once_the_wheel_rests() {
        let t = Instant::now();
        let mut s = Scroll::default();
        s.wheel(Some((500.0, 1000.0)), (0.0, 100.0), VIDEO, t);
        assert_eq!(s.idle(t + Duration::from_millis(100)), None);
        assert_eq!(
            s.idle(t + SCROLL_IDLE),
            Some(json!({"touch": "up", "at": [500, 1100]}))
        );
        assert_eq!(s.deadline(), None);
        assert_eq!(s.idle(t + Duration::from_secs(1)), None);
    }

    #[test]
    fn reaching_the_edge_lifts_the_finger() {
        let t = Instant::now();
        let mut s = Scroll::default();
        assert_eq!(
            s.wheel(Some((500.0, 2500.0)), (0.0, 120.0), VIDEO, t),
            vec![
                json!({"touch": "down", "at": [500, 2500]}),
                json!({"touch": "move", "at": [500, 2560]}),
                json!({"touch": "up", "at": [500, 2560]}),
            ]
        );
        assert_eq!(s.deadline(), None);
    }

    #[test]
    fn the_wheel_off_the_picture_does_nothing() {
        let mut s = Scroll::default();
        assert_eq!(
            s.wheel(None, (0.0, 120.0), VIDEO, Instant::now()),
            Vec::<Value>::new()
        );
    }

    #[test]
    fn the_wheel_drags_across_a_video_lying_on_its_side() {
        let t = Instant::now();
        let mut s = Scroll::default();
        assert_eq!(
            s.wheel(Some((100.0, 1000.0)), (-60.0, 0.0), VIDEO, t),
            vec![
                json!({"touch": "down", "at": [100, 1000]}),
                json!({"touch": "move", "at": [40, 1000]})
            ]
        );
        assert_eq!(
            s.wheel(None, (-60.0, 0.0), VIDEO, t),
            vec![
                json!({"touch": "move", "at": [0, 1000]}),
                json!({"touch": "up", "at": [0, 1000]})
            ]
        );
    }

    #[test]
    fn a_turn_lifts_the_scrolling_finger_once() {
        let mut s = Scroll::default();
        s.wheel(Some((500.0, 1000.0)), (0.0, 100.0), VIDEO, Instant::now());
        assert_eq!(s.cancel(), Some(json!({"touch": "up", "at": [500, 1100]})));
        assert_eq!(s.cancel(), None);
    }
}
