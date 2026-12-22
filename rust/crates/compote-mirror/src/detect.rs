//! Whether a decoded frame shows a change near a point, for the latency probe.

use crate::geometry::Size;

/// The region looked at: this fraction of the frame's width and height on each side.
const REACH: f64 = 0.15;
/// A pixel has changed when one of its channels moved by more than this.
const PIXEL: u32 = 40;
/// The same for the first sign of a change, which may come in gradually: above what the
/// encoder still refines on a still screen.
const FAINT: u32 = 12;
/// The region has changed when this share of its pixels has (and at least `MIN_PIXELS`).
const SHARE: f64 = 0.002;
const MIN_PIXELS: usize = 12;

/// Whether `frame` differs from `base` (both `size`, 0RGB words) around `at`, a point in
/// the frame's pixels. Frames of another size never compare as changed.
pub fn changed(base: &[u32], frame: &[u32], size: Size, at: (f64, f64)) -> bool {
    moved(base, frame, size, at, PIXEL)
}

/// Whether it begins to, however faintly.
pub fn stirred(base: &[u32], frame: &[u32], size: Size, at: (f64, f64)) -> bool {
    moved(base, frame, size, at, FAINT)
}

fn moved(base: &[u32], frame: &[u32], size: Size, at: (f64, f64), by: u32) -> bool {
    let (w, h) = (size.w as usize, size.h as usize);
    if base.len() != w * h || frame.len() != w * h || w == 0 || h == 0 {
        return false;
    }
    let span = |centre: f64, length: usize| {
        let reach = REACH * length as f64;
        let low = (centre - reach).max(0.0) as usize;
        let high = ((centre + reach).max(0.0) as usize + 1).min(length);
        low..high.max(low)
    };
    let (xs, ys) = (span(at.0, w), span(at.1, h));
    let area = xs.len() * ys.len();
    let differ = |a: u32, b: u32| {
        (0..3).any(|c| ((a >> (8 * c)) & 0xff).abs_diff((b >> (8 * c)) & 0xff) > by)
    };
    let count = ys
        .flat_map(|y| xs.clone().map(move |x| y * w + x))
        .filter(|&i| differ(base[i], frame[i]))
        .count();
    count >= MIN_PIXELS && count as f64 >= SHARE * area as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size { w: 100, h: 200 };

    fn grey() -> Vec<u32> {
        vec![0x00808080; 100 * 200]
    }

    fn with_block(x0: usize, y0: usize, side: usize, colour: u32) -> Vec<u32> {
        let mut f = grey();
        for y in y0..y0 + side {
            for x in x0..x0 + side {
                f[y * 100 + x] = colour;
            }
        }
        f
    }

    #[test]
    fn the_same_frame_hasnt_changed() {
        assert!(!changed(&grey(), &grey(), SIZE, (50.0, 100.0)));
    }

    #[test]
    fn a_button_lighting_up_under_the_point_is_a_change() {
        let lit = with_block(45, 95, 10, 0x00c0c0c0);
        assert!(changed(&grey(), &lit, SIZE, (50.0, 100.0)));
    }

    #[test]
    fn a_change_far_from_the_point_is_ignored() {
        // The clock in the status bar, say.
        let clock = with_block(0, 0, 10, 0x00ffffff);
        assert!(!changed(&grey(), &clock, SIZE, (50.0, 100.0)));
    }

    #[test]
    fn faint_noise_and_a_few_pixels_are_not_a_change() {
        let noise: Vec<u32> = grey()
            .iter()
            .enumerate()
            .map(|(i, p)| if i % 3 == 0 { p + 0x00101010 } else { *p })
            .collect();
        assert!(!changed(&grey(), &noise, SIZE, (50.0, 100.0)));
        let speck = with_block(50, 100, 3, 0x00ffffff);
        assert!(!changed(&grey(), &speck, SIZE, (50.0, 100.0)));
    }

    #[test]
    fn frames_of_another_size_dont_compare() {
        assert!(!changed(&grey(), &[0u32; 10], SIZE, (50.0, 100.0)));
    }
}
