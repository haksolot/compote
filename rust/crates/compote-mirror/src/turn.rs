//! The turn that puts the device's picture upright. The video is the panel's: with an app
//! in landscape it keeps its portrait shape and the picture lies on its side in it
//! (TASK-b133). Only here is it said which way each orientation turns.

use crate::geometry::Size;

/// How the video is turned to be shown.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    #[default]
    None,
    /// A quarter turn counter-clockwise: the video's top goes to the left.
    Left,
    /// A quarter turn clockwise: the video's top goes to the right.
    Right,
    Half,
}

impl Turn {
    /// The names are UIKit's interface orientations: `landscape-right` (3) has the home
    /// button, the bottom of the panel, on the right, `landscape-left` (4) on the left.
    /// A video already in landscape was turned by the device: it is shown as it comes.
    pub fn of(video: Size, orientation: &str) -> Turn {
        if video.w > video.h {
            return Turn::None;
        }
        match orientation {
            "landscape-right" => Turn::Left,
            "landscape-left" => Turn::Right,
            "portrait-upside-down" => Turn::Half,
            _ => Turn::None,
        }
    }

    /// A size once turned; the same call takes it back.
    pub fn size(self, size: Size) -> Size {
        match self {
            Turn::None | Turn::Half => size,
            Turn::Left | Turn::Right => Size {
                w: size.h,
                h: size.w,
            },
        }
    }

    /// The video's point shown at `at` of the upright picture.
    pub fn to_video(self, video: Size, (x, y): (f64, f64)) -> (f64, f64) {
        let (w, h) = (video.w as f64, video.h as f64);
        match self {
            Turn::None => (x, y),
            Turn::Left => (w - y, x),
            Turn::Right => (y, h - x),
            Turn::Half => (w - x, h - y),
        }
    }

    /// A move on the upright picture as a move in the video.
    pub fn vector(self, (dx, dy): (f64, f64)) -> (f64, f64) {
        match self {
            Turn::None => (dx, dy),
            Turn::Left => (-dy, dx),
            Turn::Right => (dy, -dx),
            Turn::Half => (-dx, -dy),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: Size = Size { w: 1184, h: 2560 };
    const TURNED: Size = Size { w: 2560, h: 1184 };

    #[test]
    fn the_panel_s_picture_is_turned_upright() {
        for (orientation, turn, shown) in [
            ("portrait", Turn::None, VIDEO),
            ("landscape-right", Turn::Left, TURNED),
            ("landscape-left", Turn::Right, TURNED),
            ("portrait-upside-down", Turn::Half, VIDEO),
            ("something-new", Turn::None, VIDEO),
        ] {
            assert_eq!(Turn::of(VIDEO, orientation), turn, "{orientation}");
            assert_eq!(turn.size(VIDEO), shown, "{orientation}");
            assert_eq!(turn.size(shown), VIDEO, "{orientation}");
        }
    }

    #[test]
    fn a_picture_the_device_turned_is_left_alone() {
        for orientation in [
            "portrait",
            "landscape-left",
            "landscape-right",
            "portrait-upside-down",
        ] {
            assert_eq!(Turn::of(TURNED, orientation), Turn::None, "{orientation}");
        }
    }

    #[test]
    fn points_of_the_upright_picture_in_the_video() {
        // The upright picture's top left corner, then a point 100 right and 30 down of it.
        for (turn, corner, inside) in [
            (Turn::None, (0.0, 0.0), (100.0, 30.0)),
            (Turn::Left, (1184.0, 0.0), (1154.0, 100.0)),
            (Turn::Right, (0.0, 2560.0), (30.0, 2460.0)),
            (Turn::Half, (1184.0, 2560.0), (1084.0, 2530.0)),
        ] {
            assert_eq!(turn.to_video(VIDEO, (0.0, 0.0)), corner, "{turn:?}");
            assert_eq!(turn.to_video(VIDEO, (100.0, 30.0)), inside, "{turn:?}");
        }
    }

    #[test]
    fn moves_on_the_upright_picture_in_the_video() {
        for (turn, down) in [
            (Turn::None, (0.0, 10.0)),
            (Turn::Left, (-10.0, 0.0)),
            (Turn::Right, (10.0, 0.0)),
            (Turn::Half, (0.0, -10.0)),
        ] {
            assert_eq!(turn.vector((0.0, 10.0)), down, "{turn:?}");
        }
    }
}
