//! Decodes the images of a catalog: PNG, JPEG as far as its header, and SVG.

use anyhow::{Result, bail, ensure};
use resvg::{tiny_skia, usvg};

/// Larger files are refused before they are read.
pub const LARGEST_FILE: u64 = 256 << 20;
/// No screen shows more, and a small file can claim to be huge.
const MOST_PIXELS: u64 = 64 << 20;
const LONGEST_SIDE: u32 = 16384;

/// Pixels as CoreUI stores them: 8-bit sRGB blue, green, red, alpha, premultiplied.
#[derive(Debug, Clone, PartialEq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

fn check_size(width: u32, height: u32) -> Result<()> {
    ensure!(
        width > 0 && height > 0,
        "the image is {width} x {height} pixels"
    );
    ensure!(
        width <= LONGEST_SIDE
            && height <= LONGEST_SIDE
            && u64::from(width) * u64::from(height) <= MOST_PIXELS,
        "the image is {width} x {height} pixels, which is more than compote reads: make it smaller"
    );
    Ok(())
}

fn premultiply(value: u8, alpha: u8) -> u8 {
    ((u16::from(value) * u16::from(alpha) + 127) / 255) as u8
}

pub fn png(data: &[u8]) -> Result<Bitmap> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_limits(png::Limits {
        bytes: MOST_PIXELS as usize * 8,
    });
    let mut reader = decoder.read_info()?;
    let info = reader.info();
    let (width, height) = (info.width, info.height);
    check_size(width, height)?;
    let display_p3 = info
        .icc_profile
        .as_deref()
        .is_some_and(|profile| info.srgb.is_none() && names_display_p3(profile))
        // Primaries of P3, sRGB's curve.
        || info
            .coding_independent_code_points
            .is_some_and(|c| (c.color_primaries, c.transfer_function) == (12, 13));
    let Some(size) = reader.output_buffer_size() else {
        bail!("the image is too large");
    };
    let mut pixels = vec![0; size];
    let frame = reader.next_frame(&mut pixels)?;
    let count = width as usize * height as usize;
    let mut bgra = Vec::with_capacity(count * 4);
    let to_srgb = display_p3.then(DisplayP3::new);
    let mut push = |mut r: u8, mut g: u8, mut b: u8, a: u8| {
        if let Some(convert) = &to_srgb {
            [r, g, b] = convert.to_srgb([r, g, b]);
        }
        bgra.extend([premultiply(b, a), premultiply(g, a), premultiply(r, a), a]);
    };
    let pixels = &pixels[..frame.buffer_size()];
    match frame.color_type {
        png::ColorType::Grayscale => pixels.iter().for_each(|&v| push(v, v, v, 255)),
        png::ColorType::GrayscaleAlpha => pixels
            .chunks_exact(2)
            .for_each(|p| push(p[0], p[0], p[0], p[1])),
        png::ColorType::Rgb => pixels
            .chunks_exact(3)
            .for_each(|p| push(p[0], p[1], p[2], 255)),
        png::ColorType::Rgba => pixels
            .chunks_exact(4)
            .for_each(|p| push(p[0], p[1], p[2], p[3])),
        png::ColorType::Indexed => bail!("the palette of the image was not expanded"),
    }
    ensure!(bgra.len() == count * 4, "the image is cut short");
    Ok(Bitmap {
        width,
        height,
        bgra,
    })
}

/// The description of Apple's profile, as ASCII in old profiles and UTF-16 in new ones.
fn names_display_p3(profile: &[u8]) -> bool {
    let wide: Vec<u8> = "Display P3".bytes().flat_map(|b| [0, b]).collect();
    let has = |needle: &[u8]| profile.windows(needle.len()).any(|w| w == needle);
    has(b"Display P3") || has(&wide)
}

/// Colors of Display P3 as sRGB has them, the ones it lacks being the nearest it has.
struct DisplayP3 {
    linear: Vec<f32>,
    encoded: Vec<u8>,
}

impl DisplayP3 {
    const STEPS: f32 = 8191.0;

    fn new() -> Self {
        let linear = |v: u32| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let encoded = |step: u32| {
            let v = step as f32 / Self::STEPS;
            let v = if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            (v * 255.0).round() as u8
        };
        Self {
            linear: (0..256).map(linear).collect(),
            encoded: (0..=Self::STEPS as u32).map(encoded).collect(),
        }
    }

    fn to_srgb(&self, rgb: [u8; 3]) -> [u8; 3] {
        const MATRIX: [[f32; 3]; 3] = [
            [1.224_940_2, -0.224_940_2, 0.0],
            [-0.042_056_9, 1.042_056_9, 0.0],
            [-0.019_637_6, -0.078_636_1, 1.098_273_6],
        ];
        let from = rgb.map(|v| self.linear[usize::from(v)]);
        MATRIX.map(|row| {
            let v: f32 = row.iter().zip(from).map(|(a, b)| a * b).sum();
            self.encoded[(v.clamp(0.0, 1.0) * Self::STEPS).round() as usize]
        })
    }
}

/// Writes opaque or transparent pixels as a PNG.
pub fn write_png(bitmap: &Bitmap) -> Result<Vec<u8>> {
    let straight = |value: u8, alpha: u8| match alpha {
        0 => 0,
        a => ((u32::from(value) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8,
    };
    let rgba: Vec<u8> = bitmap
        .bgra
        .chunks_exact(4)
        .flat_map(|p| {
            let a = p[3];
            [straight(p[2], a), straight(p[1], a), straight(p[0], a), a]
        })
        .collect();
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, bitmap.width, bitmap.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&rgba)?;
    writer.finish()?;
    Ok(out)
}

/// Shrinks a square image, each pixel the average of those it covers.
pub fn shrink(source: &Bitmap, side: u32) -> Bitmap {
    // Rows then columns, turning the image over each time.
    let across = shrink_rows(&source.bgra, source.width as usize, side as usize);
    let bgra = shrink_rows(&across, source.height as usize, side as usize);
    Bitmap {
        width: side,
        height: side,
        bgra: bgra.iter().map(|v| v.round() as u8).collect(),
    }
}

/// Averages rows of `from` pixels into `to`; gives the result transposed.
fn shrink_rows<T: Copy + Into<f32>>(pixels: &[T], from: usize, to: usize) -> Vec<f32> {
    let rows = pixels.len() / (from * 4);
    let mut out = vec![0f32; rows * to * 4];
    let ratio = from as f64 / to as f64;
    for column in 0..to {
        let start = column as f64 * ratio;
        let end = start + ratio;
        let first = start as usize;
        let last = (end.next_down() as usize).min(from - 1);
        let weights: Vec<f32> = (first..=last)
            .map(|at| ((end.min((at + 1) as f64) - start.max(at as f64)) / ratio) as f32)
            .collect();
        for (row, line) in pixels.chunks_exact(from * 4).enumerate() {
            let at = (column * rows + row) * 4;
            let target = &mut out[at..at + 4];
            for (pixel, weight) in line[first * 4..].chunks_exact(4).zip(&weights) {
                for (sum, value) in target.iter_mut().zip(pixel) {
                    *sum += (*value).into() * weight;
                }
            }
        }
    }
    out
}

/// What CoreUI wants to know of a JPEG, which it decodes itself.
#[derive(Debug, PartialEq)]
pub struct Jpeg {
    pub width: u32,
    pub height: u32,
    /// Exif's, from 1 to 8: how to turn the pixels to show them.
    pub orientation: u32,
}

pub fn jpeg(data: &[u8]) -> Result<Jpeg> {
    ensure!(data.starts_with(&[0xFF, 0xD8]), "it is not a JPEG file");
    let mut at = 2;
    let mut orientation = 1;
    loop {
        // Other bytes between segments are skipped, as decoders do.
        while data.get(at).is_some_and(|b| *b != 0xFF) {
            at += 1;
        }
        while data.get(at) == Some(&0xFF) {
            at += 1;
        }
        let Some(marker) = data.get(at) else {
            bail!("the JPEG file is cut short");
        };
        at += 1;
        // These have no content.
        if matches!(marker, 0x00 | 0x01 | 0xD0..=0xD8) {
            continue;
        }
        let segment = data
            .get(at..at + 2)
            .map(|l| usize::from(u16::from_be_bytes([l[0], l[1]])))
            .filter(|length| *length >= 2)
            .and_then(|length| data.get(at + 2..at + length));
        let (Some(segment), false) = (segment, matches!(marker, 0xD9 | 0xDA)) else {
            bail!("the JPEG file is damaged: it says no size before its pixels");
        };
        match marker {
            0xC0..=0xC2 => {
                ensure!(segment.len() >= 6, "the JPEG file is damaged");
                let number =
                    |at: usize| u32::from(u16::from_be_bytes([segment[at], segment[at + 1]]));
                let (height, width) = (number(1), number(3));
                check_size(width, height)?;
                return Ok(Jpeg {
                    width,
                    height,
                    orientation,
                });
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                bail!(
                    "this kind of JPEG is not shown by iOS: save it as a baseline or progressive one"
                )
            }
            0xE1 => {
                if let Some(found) = segment.strip_prefix(b"Exif\0\0").and_then(exif_orientation) {
                    orientation = found;
                }
            }
            _ => {}
        }
        at += segment.len() + 2;
    }
}

fn exif_orientation(tiff: &[u8]) -> Option<u32> {
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let b: [u8; 2] = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let long = |at: usize| {
        let b: [u8; 4] = tiff.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let directory = long(4)? as usize;
    (0..usize::from(short(directory)?))
        .map(|n| directory + 2 + n * 12)
        .find(|at| short(*at) == Some(0x0112))
        .and_then(|at| short(at + 8))
        .map(u32::from)
        .filter(|o| (1..=8).contains(o))
}

/// Groups in groups: each is a call in a call, and can be a layer of its own.
const DEEPEST_SVG: u32 = 128;

/// Runs what goes as deep as the drawing does with enough stack for the deepest.
fn with_stack<T: Send>(body: impl FnOnce() -> T + Send) -> Result<T> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn_scoped(scope, body)?;
        thread
            .join()
            .map_err(|_| anyhow::anyhow!("the drawing could not be read"))
    })
}

/// An SVG image, which has a size of its own and is drawn at each scale.
pub struct Svg {
    tree: usvg::Tree,
    pub width: u32,
    pub height: u32,
}

pub fn svg(data: &[u8]) -> Result<Svg> {
    let text = std::str::from_utf8(data)?;
    // Without fonts, text would be left out of the image without a word.
    for (tag, what) in [
        (
            "<text",
            "text: convert it to outlines in the drawing program",
        ),
        (
            "<image",
            "an image: use a PNG instead, or draw it as shapes",
        ),
        (
            "<foreignObject",
            "HTML, which is not drawn: convert it to shapes",
        ),
    ] {
        ensure!(!text.contains(tag), "the SVG holds {what}");
    }
    let resolvers = usvg::Resolvers {
        // An SVG opens no other file.
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let options = usvg::Options {
        max_depth: DEEPEST_SVG,
        ..usvg::Options::default()
    };
    let tree = with_stack(|| usvg::Tree::from_str(text, &options, &resolvers))??;
    let side = |length: f32| (length.round() as u32).max(1);
    let (width, height) = (side(tree.size().width()), side(tree.size().height()));
    check_size(width.saturating_mul(3), height.saturating_mul(3))?;
    Ok(Svg {
        tree,
        width,
        height,
    })
}

impl Svg {
    pub fn draw(&self, scale: u32) -> Result<Bitmap> {
        let (width, height) = (self.width * scale, self.height * scale);
        let Some(mut pixels) = tiny_skia::Pixmap::new(width, height) else {
            bail!("the image is too large");
        };
        let transform = tiny_skia::Transform::from_scale(
            width as f32 / self.tree.size().width(),
            height as f32 / self.tree.size().height(),
        );
        with_stack(|| resvg::render(&self.tree, transform, &mut pixels.as_mut()))?;
        let mut bgra = pixels.take();
        for pixel in bgra.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Ok(Bitmap {
            width,
            height,
            bgra,
        })
    }
}
