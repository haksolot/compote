//! Puts a decoded frame in the window's buffer.

use crate::geometry::{Rect, Size};

/// Paints `pixels` (`size`) into `rect` of a `window`-sized buffer, black around it. The
/// frame is normally `rect`'s size already; if not (the decoder is being restarted for a
/// new size), it is scaled to the nearest pixel meanwhile.
pub fn blit(pixels: &[u32], size: Size, rect: Rect, window: Size, out: &mut [u32]) {
    let (ww, fw) = (window.w as usize, size.w as usize);
    if out.len() < ww * window.h as usize
        || pixels.len() < fw * size.h as usize
        || rect.x + rect.w > window.w
        || rect.y + rect.h > window.h
    {
        return;
    }
    out.fill(0);
    let (x0, y0, w, h) = (
        rect.x as usize,
        rect.y as usize,
        rect.w as usize,
        rect.h as usize,
    );
    let columns: Vec<usize> = (0..w).map(|x| x * fw / w).collect();
    for y in 0..h {
        let source = &pixels[(y * size.h as usize / h) * fw..][..fw];
        let row = &mut out[(y0 + y) * ww + x0..][..w];
        if fw == w {
            row.copy_from_slice(source);
        } else {
            for (dst, &x) in row.iter_mut().zip(&columns) {
                *dst = source[x];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_a_frame_of_the_right_size_with_black_around() {
        let frame = [1, 2, 3, 4];
        let mut out = [9u32; 12];
        blit(
            &frame,
            Size { w: 2, h: 2 },
            Rect {
                x: 1,
                y: 1,
                w: 2,
                h: 2,
            },
            Size { w: 4, h: 3 },
            &mut out,
        );
        assert_eq!(out, [0, 0, 0, 0, 0, 1, 2, 0, 0, 3, 4, 0]);
    }

    #[test]
    fn scales_a_frame_of_another_size_to_the_nearest_pixel() {
        let frame = [1, 2, 3, 4];
        let mut out = [9u32; 16];
        blit(
            &frame,
            Size { w: 2, h: 2 },
            Rect {
                x: 0,
                y: 0,
                w: 4,
                h: 4,
            },
            Size { w: 4, h: 4 },
            &mut out,
        );
        assert_eq!(out, [1, 1, 2, 2, 1, 1, 2, 2, 3, 3, 4, 4, 3, 3, 4, 4]);
    }

    #[test]
    fn a_short_buffer_or_frame_is_left_alone() {
        let mut out = [9u32; 3];
        blit(
            &[1, 2, 3, 4],
            Size { w: 2, h: 2 },
            Rect {
                x: 0,
                y: 0,
                w: 2,
                h: 2,
            },
            Size { w: 2, h: 2 },
            &mut out,
        );
        assert_eq!(out, [9, 9, 9]);
        let mut out = [9u32; 4];
        blit(
            &[1],
            Size { w: 2, h: 2 },
            Rect {
                x: 0,
                y: 0,
                w: 2,
                h: 2,
            },
            Size { w: 2, h: 2 },
            &mut out,
        );
        assert_eq!(out, [9, 9, 9, 9]);
    }
}
