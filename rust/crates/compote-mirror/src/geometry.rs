//! Where the picture sits in the window, and window points in video pixels.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub w: u32,
    pub h: u32,
}

/// The picture's place in the window, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// The largest rectangle with the video's aspect ratio that fits the window, centred.
pub fn fit(video: Size, window: Size) -> Option<Rect> {
    if video.w == 0 || video.h == 0 || window.w == 0 || window.h == 0 {
        return None;
    }
    let scale = (window.w as f64 / video.w as f64).min(window.h as f64 / video.h as f64);
    let w = ((video.w as f64 * scale).round() as u32).clamp(1, window.w);
    let h = ((video.h as f64 * scale).round() as u32).clamp(1, window.h);
    Some(Rect {
        x: (window.w - w) / 2,
        y: (window.h - h) / 2,
        w,
        h,
    })
}

/// A window point in video pixels, if it falls on the picture.
pub fn to_video(rect: Rect, video: Size, point: (f64, f64)) -> Option<(f64, f64)> {
    let (x, y) = (point.0 - rect.x as f64, point.1 - rect.y as f64);
    let inside = (0.0..rect.w as f64).contains(&x) && (0.0..rect.h as f64).contains(&y);
    inside.then(|| scaled(rect, video, (x, y)))
}

/// A window point in video pixels, brought back onto the picture's edge if outside it.
pub fn to_video_clamped(rect: Rect, video: Size, point: (f64, f64)) -> (f64, f64) {
    let x = (point.0 - rect.x as f64).clamp(0.0, rect.w as f64);
    let y = (point.1 - rect.y as f64).clamp(0.0, rect.h as f64);
    scaled(rect, video, (x, y))
}

fn scaled(rect: Rect, video: Size, (x, y): (f64, f64)) -> (f64, f64) {
    (
        x * video.w as f64 / rect.w as f64,
        y * video.h as f64 / rect.h as f64,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORTRAIT: Size = Size { w: 1184, h: 2560 };
    const LANDSCAPE: Size = Size { w: 2560, h: 1184 };
    const HALF: Rect = Rect {
        x: 0,
        y: 0,
        w: 592,
        h: 1280,
    };

    #[test]
    fn an_exact_fit() {
        assert_eq!(fit(PORTRAIT, Size { w: 592, h: 1280 }), Some(HALF));
    }

    #[test]
    fn a_window_a_little_too_tall_centres_vertically() {
        assert_eq!(
            fit(PORTRAIT, Size { w: 600, h: 1300 }),
            Some(Rect {
                x: 0,
                y: 1,
                w: 600,
                h: 1297
            })
        );
    }

    #[test]
    fn a_wide_window_centres_horizontally() {
        assert_eq!(
            fit(PORTRAIT, Size { w: 1000, h: 1280 }),
            Some(Rect {
                x: 204,
                y: 0,
                w: 592,
                h: 1280
            })
        );
    }

    #[test]
    fn landscape_in_a_portrait_window() {
        assert_eq!(
            fit(LANDSCAPE, Size { w: 600, h: 1300 }),
            Some(Rect {
                x: 0,
                y: 511,
                w: 600,
                h: 278
            })
        );
    }

    #[test]
    fn nothing_fits_an_empty_window_or_video() {
        assert_eq!(fit(PORTRAIT, Size { w: 0, h: 800 }), None);
        assert_eq!(fit(Size { w: 0, h: 0 }, Size { w: 600, h: 800 }), None);
    }

    #[test]
    fn window_points_in_video_pixels() {
        assert_eq!(
            to_video(HALF, PORTRAIT, (296.0, 640.0)),
            Some((592.0, 1280.0))
        );
        assert_eq!(to_video(HALF, PORTRAIT, (0.0, 0.0)), Some((0.0, 0.0)));
        let centred = Rect {
            x: 204,
            y: 0,
            w: 592,
            h: 1280,
        };
        assert_eq!(
            to_video(centred, PORTRAIT, (254.0, 10.0)),
            Some((100.0, 20.0))
        );
    }

    #[test]
    fn points_off_the_picture() {
        let centred = Rect {
            x: 204,
            y: 0,
            w: 592,
            h: 1280,
        };
        assert_eq!(to_video(centred, PORTRAIT, (100.0, 10.0)), None);
        assert_eq!(to_video(HALF, PORTRAIT, (592.0, 10.0)), None);
        assert_eq!(to_video(HALF, PORTRAIT, (10.0, -1.0)), None);
    }

    #[test]
    fn clamped_onto_the_edge() {
        let centred = Rect {
            x: 204,
            y: 0,
            w: 592,
            h: 1280,
        };
        assert_eq!(
            to_video_clamped(centred, PORTRAIT, (100.0, 640.0)),
            (0.0, 1280.0)
        );
        assert_eq!(
            to_video_clamped(centred, PORTRAIT, (900.0, 2000.0)),
            (1184.0, 2560.0)
        );
        assert_eq!(
            to_video_clamped(centred, PORTRAIT, (254.0, 10.0)),
            (100.0, 20.0)
        );
    }
}
