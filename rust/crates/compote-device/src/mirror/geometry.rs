//! The displayed size of the video, and the mapping from its pixels to HID coordinates.

use super::{events::Orientation, input::Point};

/// The picture a viewer shows: the coded frame cropped to the size the device negotiated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    pub width: u32,
    pub height: u32,
}

impl Geometry {
    /// The picture to show for a coded size: cropped to the size the device negotiated
    /// (the coded picture has padding rows), turned with the picture when it is landscape.
    pub fn displayed(coded: (u32, u32), negotiated: (u32, u32)) -> Geometry {
        let (cw, ch) = coded;
        let (mut nw, mut nh) = negotiated;
        if nw == 0 || nh == 0 {
            return Geometry {
                width: cw,
                height: ch,
            };
        }
        if (cw > ch) != (nw > nh) {
            std::mem::swap(&mut nw, &mut nh);
        }
        Geometry {
            width: cw.min(nw),
            height: ch.min(nh),
        }
    }

    /// The same picture as the panel holds it, in portrait, with where a point of this one
    /// is in it. The touchscreen's axes are the panel's, whichever way the app is: they
    /// differ from the video's only if the device turned the video itself, which makes it
    /// a landscape one (never seen yet, TASK-b133). `landscape-right` has the bottom of
    /// the panel on the right, as in UIKit.
    pub fn on_panel(self, orientation: Orientation, point: Point) -> (Geometry, Point) {
        let (w, h) = (self.width as f64, self.height as f64);
        let turned = match orientation {
            Orientation::LandscapeRight => Point {
                x: h - point.y,
                y: point.x,
            },
            Orientation::LandscapeLeft => Point {
                x: point.y,
                y: w - point.x,
            },
            Orientation::Portrait | Orientation::PortraitUpsideDown => return (self, point),
        };
        if self.width <= self.height {
            return (self, point);
        }
        let panel = Geometry {
            width: self.height,
            height: self.width,
        };
        (panel, turned)
    }

    /// The touchscreen's coordinates for a point of the video frame: 0..=65535 on each
    /// axis over the whole screen, origin top left. Points outside the frame are
    /// clamped to its edge.
    pub fn to_hid(self, point: Point) -> (u16, u16) {
        let scale = |v: f64, size: u32| {
            (v / size.max(1) as f64 * 65535.0)
                .round()
                .clamp(0.0, 65535.0) as u16
        };
        (scale(point.x, self.width), scale(point.y, self.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: Geometry = Geometry {
        width: 1184,
        height: 2560,
    };

    fn hid(x: f64, y: f64) -> (u16, u16) {
        PHONE.to_hid(Point { x, y })
    }

    #[test]
    fn crops_the_padding_rows() {
        assert_eq!(Geometry::displayed((1184, 2576), (1184, 2560)), PHONE);
    }

    #[test]
    fn crops_a_landscape_picture_with_the_size_turned() {
        assert_eq!(
            Geometry::displayed((2576, 1184), (1184, 2560)),
            Geometry {
                width: 2560,
                height: 1184
            }
        );
    }

    #[test]
    fn keeps_a_coded_size_smaller_than_the_negotiated_one() {
        assert_eq!(
            Geometry::displayed((800, 1600), (1184, 2560)),
            Geometry {
                width: 800,
                height: 1600
            }
        );
    }

    #[test]
    fn uses_the_coded_size_when_nothing_was_negotiated() {
        assert_eq!(
            Geometry::displayed((1184, 2576), (0, 0)),
            Geometry {
                width: 1184,
                height: 2576
            }
        );
    }

    #[test]
    fn a_video_of_the_panel_is_touched_as_it_is_in_the_four_orientations() {
        let at = Point { x: 100.0, y: 30.0 };
        for orientation in [
            Orientation::Portrait,
            Orientation::LandscapeLeft,
            Orientation::LandscapeRight,
            Orientation::PortraitUpsideDown,
        ] {
            assert_eq!(PHONE.on_panel(orientation, at), (PHONE, at));
        }
    }

    #[test]
    fn a_video_the_device_turned_is_touched_on_the_panel() {
        let turned = Geometry {
            width: 2560,
            height: 1184,
        };
        let at = Point { x: 100.0, y: 30.0 };
        assert_eq!(
            turned.on_panel(Orientation::LandscapeRight, at),
            (
                PHONE,
                Point {
                    x: 1154.0,
                    y: 100.0
                }
            )
        );
        assert_eq!(
            turned.on_panel(Orientation::LandscapeLeft, at),
            (PHONE, Point { x: 30.0, y: 2460.0 })
        );
        // The orientation is not known yet, or late: the picture's own axes.
        assert_eq!(turned.on_panel(Orientation::Portrait, at), (turned, at));
    }

    #[test]
    fn corners_map_to_the_ends_of_the_range() {
        assert_eq!(hid(0.0, 0.0), (0, 0));
        assert_eq!(hid(1184.0, 2560.0), (65535, 65535));
        assert_eq!(hid(1184.0, 0.0), (65535, 0));
    }

    #[test]
    fn the_centre_maps_to_the_middle() {
        assert_eq!(hid(592.0, 1280.0), (32768, 32768));
    }

    #[test]
    fn an_icon_measured_in_task_ba08() {
        // The Kickstarter icon tapped in TASK-ba08 at video pixel (496, 934).
        assert_eq!(hid(496.0, 934.0), (27454, 23910));
    }

    #[test]
    fn points_beyond_the_frame_are_clamped() {
        // The 16 padding rows below 2560 in the coded picture.
        assert_eq!(hid(100.0, 2570.0).1, 65535);
        assert_eq!(hid(5000.0, 10.0).0, 65535);
    }
}
