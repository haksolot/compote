//! The `@compote` events `mirror-stream` writes on stderr (SPEC-2677).

use serde_json::{Value, json};

use super::geometry::Geometry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Portrait,
    LandscapeLeft,
    LandscapeRight,
    PortraitUpsideDown,
}

impl Orientation {
    pub fn as_str(self) -> &'static str {
        match self {
            Orientation::Portrait => "portrait",
            Orientation::LandscapeLeft => "landscape-left",
            Orientation::LandscapeRight => "landscape-right",
            Orientation::PortraitUpsideDown => "portrait-upside-down",
        }
    }
}

/// Decides, keyframe after keyframe, which geometry event is due.
#[derive(Debug, Default)]
pub struct Announcer {
    last: Option<(Geometry, Orientation)>,
}

impl Announcer {
    /// Called once a keyframe has been written to stdout: `mirror-started` the first
    /// time, `mirror-geometry` when the size or orientation changed, else nothing.
    pub fn on_keyframe(&mut self, geometry: Geometry, orientation: Orientation) -> Option<Value> {
        let event = match self.last {
            None => "mirror-started",
            Some(last) if last == (geometry, orientation) => return None,
            Some(_) => "mirror-geometry",
        };
        self.last = Some((geometry, orientation));
        Some(json!({
            "event": event,
            "width": geometry.width,
            "height": geometry.height,
            "orientation": orientation.as_str(),
        }))
    }

    /// Called when the interface turned: the same picture, which needs no keyframe to be
    /// announced with its new orientation. Nothing before the mirror has started.
    pub fn on_orientation(&mut self, orientation: Orientation) -> Option<Value> {
        let (geometry, _) = self.last?;
        self.on_keyframe(geometry, orientation)
    }

    /// The geometry announced last, if any.
    pub fn current(&self) -> Option<(Geometry, Orientation)> {
        self.last
    }
}

pub fn stopped(reason: &str) -> Value {
    json!({"event": "mirror-stopped", "reason": reason})
}

pub fn input_error(line: &str, reason: &str) -> Value {
    json!({"event": "mirror-input-error", "line": line, "reason": reason})
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORTRAIT: Geometry = Geometry {
        width: 1184,
        height: 2560,
    };
    const LANDSCAPE: Geometry = Geometry {
        width: 2560,
        height: 1184,
    };

    #[test]
    fn the_first_keyframe_starts_the_mirror() {
        let mut a = Announcer::default();
        assert_eq!(
            a.on_keyframe(PORTRAIT, Orientation::Portrait),
            Some(
                json!({"event":"mirror-started","width":1184,"height":2560,"orientation":"portrait"})
            )
        );
    }

    #[test]
    fn an_unchanged_keyframe_says_nothing() {
        let mut a = Announcer::default();
        a.on_keyframe(PORTRAIT, Orientation::Portrait);
        assert_eq!(a.on_keyframe(PORTRAIT, Orientation::Portrait), None);
    }

    #[test]
    fn a_new_size_or_orientation_is_announced() {
        let mut a = Announcer::default();
        a.on_keyframe(PORTRAIT, Orientation::Portrait);
        assert_eq!(
            a.on_keyframe(LANDSCAPE, Orientation::LandscapeLeft),
            Some(
                json!({"event":"mirror-geometry","width":2560,"height":1184,"orientation":"landscape-left"})
            )
        );
        assert_eq!(
            a.on_keyframe(LANDSCAPE, Orientation::LandscapeRight),
            Some(
                json!({"event":"mirror-geometry","width":2560,"height":1184,"orientation":"landscape-right"})
            )
        );
        assert_eq!(
            a.on_keyframe(PORTRAIT, Orientation::PortraitUpsideDown),
            Some(
                json!({"event":"mirror-geometry","width":1184,"height":2560,"orientation":"portrait-upside-down"})
            )
        );
        assert_eq!(
            a.current(),
            Some((PORTRAIT, Orientation::PortraitUpsideDown))
        );
    }

    #[test]
    fn a_turn_is_announced_without_a_keyframe() {
        let mut a = Announcer::default();
        assert_eq!(a.on_orientation(Orientation::LandscapeRight), None);
        a.on_keyframe(PORTRAIT, Orientation::Portrait);
        assert_eq!(a.on_orientation(Orientation::Portrait), None);
        assert_eq!(
            a.on_orientation(Orientation::LandscapeRight),
            Some(
                json!({"event":"mirror-geometry","width":1184,"height":2560,"orientation":"landscape-right"})
            )
        );
        assert_eq!(a.on_keyframe(PORTRAIT, Orientation::LandscapeRight), None);
        assert_eq!(a.current(), Some((PORTRAIT, Orientation::LandscapeRight)));
    }

    #[test]
    fn stop_and_input_error_events() {
        assert_eq!(
            stopped("end of input"),
            json!({"event":"mirror-stopped","reason":"end of input"})
        );
        assert_eq!(
            input_error("{\"tap\":1}", "\"tap\" must be [x, y]"),
            json!({"event":"mirror-input-error","line":"{\"tap\":1}","reason":"\"tap\" must be [x, y]"})
        );
    }
}
