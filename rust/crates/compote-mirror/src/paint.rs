//! Puts a decoded frame in the window's buffer.

use crate::geometry::{Rect, Size};
use crate::turn::Turn;

/// Side of the squares a quarter turn goes by: read down whole columns instead, a large
/// frame would miss the cache at each pixel.
const TILE: usize = 32;

/// Paints `pixels` (`size`), turned by `turn`, into `rect` of a `window`-sized buffer, black
/// around it. The turned frame is normally `rect`'s size already; if not (the decoder is
/// being restarted for a new size), it is scaled to the nearest pixel meanwhile.
pub fn blit(pixels: &[u32], size: Size, turn: Turn, rect: Rect, window: Size, out: &mut [u32]) {
    let (ww, fw, fh) = (window.w as usize, size.w as usize, size.h as usize);
    if out.len() < ww * window.h as usize
        || pixels.len() < fw * fh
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
    // The frame's column or row for each of the `shown` columns or rows of the window.
    let along = |shown: usize, frame: usize, back: bool| -> Vec<usize> {
        (0..shown)
            .map(|i| i * frame / shown)
            .map(|i| if back { frame - 1 - i } else { i })
            .collect()
    };
    match turn {
        Turn::None | Turn::Half => {
            let half = turn == Turn::Half;
            let columns = along(w, fw, half);
            for (y, from) in along(h, fh, half).into_iter().enumerate() {
                let source = &pixels[from * fw..][..fw];
                let row = &mut out[(y0 + y) * ww + x0..][..w];
                if fw == w && !half {
                    row.copy_from_slice(source);
                } else {
                    for (dst, &x) in row.iter_mut().zip(&columns) {
                        *dst = source[x];
                    }
                }
            }
        }
        Turn::Left | Turn::Right => {
            // Across the window go the frame's rows, down it its columns.
            let mut rows = along(w, fh, turn == Turn::Right);
            rows.iter_mut().for_each(|row| *row *= fw);
            let columns = along(h, fw, turn == Turn::Left);
            for top in (0..h).step_by(TILE) {
                for left in (0..w).step_by(TILE) {
                    let rows = &rows[left..w.min(left + TILE)];
                    for y in top..h.min(top + TILE) {
                        let column = columns[y];
                        let line = &mut out[(y0 + y) * ww + x0 + left..][..rows.len()];
                        for (dst, &row) in line.iter_mut().zip(rows) {
                            *dst = pixels[row + column];
                        }
                    }
                }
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
            Turn::None,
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
            Turn::None,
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
            Turn::None,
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
            Turn::None,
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

    /// A 2x3 picture: 1 2 / 3 4 / 5 6.
    const TALL: ([u32; 6], Size) = ([1, 2, 3, 4, 5, 6], Size { w: 2, h: 3 });

    fn turned(turn: Turn, rect: Rect, window: Size) -> Vec<u32> {
        let mut out = vec![9u32; (window.w * window.h) as usize];
        blit(&TALL.0, TALL.1, turn, rect, window, &mut out);
        out
    }

    #[test]
    fn turns_the_picture_with_black_around() {
        let rect = Rect {
            x: 1,
            y: 1,
            w: 3,
            h: 2,
        };
        let window = Size { w: 5, h: 4 };
        #[rustfmt::skip]
        assert_eq!(turned(Turn::Left, rect, window), [
            0, 0, 0, 0, 0,
            0, 2, 4, 6, 0,
            0, 1, 3, 5, 0,
            0, 0, 0, 0, 0,
        ]);
        #[rustfmt::skip]
        assert_eq!(turned(Turn::Right, rect, window), [
            0, 0, 0, 0, 0,
            0, 5, 3, 1, 0,
            0, 6, 4, 2, 0,
            0, 0, 0, 0, 0,
        ]);
        let rect = Rect {
            x: 0,
            y: 0,
            w: 2,
            h: 3,
        };
        let window = Size { w: 2, h: 3 };
        assert_eq!(turned(Turn::Half, rect, window), [6, 5, 4, 3, 2, 1]);
    }

    #[test]
    fn turns_and_scales_a_frame_of_another_size() {
        let rect = Rect {
            x: 0,
            y: 0,
            w: 6,
            h: 2,
        };
        assert_eq!(
            turned(Turn::Left, rect, Size { w: 6, h: 2 }),
            [2, 2, 4, 4, 6, 6, 1, 1, 3, 3, 5, 5]
        );
    }

    /// Every pixel of a picture larger than a tile lands where `Turn::to_video` says.
    #[test]
    fn the_picture_and_the_points_turn_alike() {
        let size = Size { w: 70, h: 150 };
        let pixels: Vec<u32> = (0..70 * 150).collect();
        for turn in [Turn::None, Turn::Left, Turn::Right, Turn::Half] {
            let shown = turn.size(size);
            let rect = Rect {
                x: 0,
                y: 0,
                w: shown.w,
                h: shown.h,
            };
            let mut out = vec![0; pixels.len()];
            blit(&pixels, size, turn, rect, shown, &mut out);
            for y in 0..shown.h {
                for x in 0..shown.w {
                    let at = turn.to_video(size, (x as f64 + 0.5, y as f64 + 0.5));
                    let source = at.1 as u32 * size.w + at.0 as u32;
                    assert_eq!(out[(y * shown.w + x) as usize], source, "{turn:?} {x},{y}");
                }
            }
        }
    }

    /// `cargo test --release -p compote-mirror -- --ignored --nocapture what_a_turn_costs`
    #[test]
    #[ignore = "a measurement"]
    fn what_a_turn_costs() {
        for size in [Size { w: 592, h: 1280 }, Size { w: 1184, h: 2560 }] {
            let pixels = vec![0x00123456u32; (size.w * size.h) as usize];
            let mut out = vec![0u32; pixels.len()];
            for turn in [Turn::None, Turn::Left, Turn::Right, Turn::Half] {
                let shown = turn.size(size);
                let rect = Rect {
                    x: 0,
                    y: 0,
                    w: shown.w,
                    h: shown.h,
                };
                let mut ms: Vec<f64> = (0..200)
                    .map(|_| {
                        let start = std::time::Instant::now();
                        blit(&pixels, size, turn, rect, shown, &mut out);
                        std::hint::black_box(&mut out);
                        start.elapsed().as_secs_f64() * 1000.0
                    })
                    .collect();
                ms.sort_by(f64::total_cmp);
                eprintln!(
                    "{}x{} {turn:?}: median {:.2} ms, p90 {:.2} ms",
                    size.w, size.h, ms[100], ms[180]
                );
            }
        }
    }
}
