//! Writes `Assets.car`, the catalog CoreUI reads on iOS.
//!
//! Ported from AssetKit (MIT, see LICENSE.AssetKit). What it did not have, the sizes of app
//! icons, their tinted variant, render flags, slices and trees of several pages, follows what
//! the catalogs inside Xcode 27.3 look like.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail};

use super::bom::{Bom, Put};
use super::catalog::Appearance;
use super::image::{Bitmap, Jpeg};

/// Kinds of asset, with CoreUI's number for the "part" that holds each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Icon = 220,
    Image = 181,
    Color = 217,
}

/// The sizes an app icon has.
const PART_ICON_SIZES: u16 = 218;
/// The drawing an image was rendered from, kept for other sizes.
const PART_VECTOR: u16 = 42;

/// One variant of an asset.
pub struct Rendition {
    pub kind: Kind,
    /// What code calls the asset.
    pub name: String,
    pub idiom: u16,
    pub scale: u16,
    pub appearance: Appearance,
    pub wide_gamut: bool,
    part: u16,
    icon_index: u16,
    csi: Vec<u8>,
}

/// How an image takes the tint color: the flags of a rendition say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Render {
    Original = 0,
    Template = 0x08,
    Automatic = 0x10,
}

/// Where a bitmap comes from, for its flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Pixels,
    /// A drawing, that is not in the catalog.
    Drawing,
    /// A drawing kept in the catalog.
    KeptDrawing,
}

/// The parts of an image that keep their size when it is stretched, in pixels, and the size of
/// the part between them that is repeated or stretched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slices {
    pub top: u32,
    pub left: u32,
    pub bottom: u32,
    pub right: u32,
    pub center_width: u32,
    pub center_height: u32,
}

/// What a rendition is looked up with, apart from what it holds.
#[derive(Debug, Clone)]
pub struct Slot<'a> {
    pub name: &'a str,
    pub idiom: u16,
    pub scale: u16,
    pub appearance: Appearance,
    /// The file it comes from.
    pub file: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Color {
    /// The number of the color space, and its components with alpha last.
    Components(u32, Vec<f64>),
    /// A color of the system's, `systemBlueColor`.
    System(String),
}

impl Rendition {
    fn new(kind: Kind, slot: &Slot, csi: Vec<u8>) -> Self {
        Self {
            kind,
            name: slot.name.to_owned(),
            idiom: slot.idiom,
            scale: slot.scale,
            appearance: slot.appearance,
            wide_gamut: false,
            part: kind as u16,
            icon_index: 0,
            csi,
        }
    }

    pub fn image(
        slot: &Slot,
        bitmap: &Bitmap,
        render: Render,
        source: Source,
        slices: Option<Slices>,
    ) -> Result<Self> {
        let flags = render as u32
            | match source {
                Source::Pixels => 0,
                Source::Drawing => 0x4,
                Source::KeptDrawing => 0x104,
            };
        Ok(Self::new(
            Kind::Image,
            slot,
            bitmap_csi(slot, bitmap, flags, slices)?,
        ))
    }

    /// An app icon of one size: `index` is CoreUI's number for the size.
    pub fn icon(slot: &Slot, bitmap: &Bitmap, index: u16) -> Result<Self> {
        let mut out = Self::new(Kind::Icon, slot, bitmap_csi(slot, bitmap, 0, None)?);
        out.icon_index = index;
        Ok(out)
    }

    /// The sizes in points an app icon has for a device, each with the index its images have.
    ///
    /// The device is in the key alone. CoreUI reads an index of 32 bits, puts it in a key of 16
    /// and aborts when it does not fit: on iOS that is `iconservicesagent`, with every icon.
    pub fn icon_sizes(slot: &Slot, sizes: &[(u32, u16)]) -> Self {
        let mut body = b"SISM".to_vec();
        body.le32(1);
        body.le32(sizes.len() as u32);
        for (size, index) in sizes {
            body.le32(*size);
            body.le32(*size);
            body.le32(u32::from(*index));
        }
        let mut tlv = Vec::new();
        entry(&mut tlv, 1004, &[0, 0]);
        entry(&mut tlv, 1006, &[1]);
        let mut out = Self::new(
            Kind::Icon,
            slot,
            csi(
                &Header {
                    layout: 1010,
                    ..Header::default()
                },
                slot.name,
                &tlv,
                &body,
            ),
        );
        out.part = PART_ICON_SIZES;
        out
    }

    /// A JPEG file, which CoreUI decodes.
    pub fn jpeg(
        slot: &Slot,
        info: &Jpeg,
        data: &[u8],
        render: Render,
        slices: Option<Slices>,
    ) -> Self {
        let tlv = image_tlv(info.width, info.height, slices, info.orientation);
        let header = Header {
            flags: render as u32,
            scale: u32::from(slot.scale) * 100,
            format: *b"GEPJ",
            layout: 12,
            ..Header::default()
        };
        Self::new(
            Kind::Image,
            slot,
            csi(&header, slot.file, &tlv, &envelope(0, data)),
        )
    }

    /// The SVG file an image is drawn from.
    pub fn drawing(slot: &Slot, data: &[u8]) -> Result<Self> {
        let mut tlv = Vec::new();
        entry(&mut tlv, 1004, &[0, 1f32.to_bits()]);
        entry(&mut tlv, 1006, &[1]);
        let header = Header {
            flags: 0x4,
            format: *b" GVS",
            layout: 9,
            ..Header::default()
        };
        let body = envelope(1, &compress(data)?);
        let mut out = Self::new(Kind::Image, slot, csi(&header, slot.file, &tlv, &body));
        out.part = PART_VECTOR;
        Ok(out)
    }

    pub fn color(slot: &Slot, color: &Color, wide_gamut: bool) -> Self {
        let mut body = b"RLOC".to_vec();
        body.le32(1);
        let mut components = |space: u32, values: &[f64]| {
            body.le32(space);
            body.le32(values.len() as u32);
            for value in values {
                body.extend(value.to_le_bytes());
            }
        };
        match color {
            Color::Components(space, values) => components(*space, values),
            Color::System(name) => {
                // What shows if iOS does not know the name: black, or white in the dark.
                let dark = matches!(
                    slot.appearance,
                    Appearance::Dark | Appearance::HighContrastDark
                );
                let level = f64::from(u8::from(dark));
                components(0x101, &[level, level, level, 1.0]);
                body.extend(b"RLOC");
                body.le32(1);
                body.le32(name.len() as u32);
                body.extend(name.as_bytes());
            }
        }
        let mut tlv = Vec::new();
        entry(&mut tlv, 1004, &[0, 0]);
        entry(&mut tlv, 1006, &[1]);
        let header = Header {
            layout: 1009,
            ..Header::default()
        };
        let mut out = Self::new(Kind::Color, slot, csi(&header, slot.name, &tlv, &body));
        out.wide_gamut = wide_gamut;
        out
    }

    fn attribute(&self, attribute: Attribute, identifier: u16) -> u16 {
        match attribute {
            Attribute::Appearance => appearance(self.appearance).0,
            Attribute::Localization | Attribute::Subtype => 0,
            Attribute::Scale => self.scale,
            Attribute::Idiom => self.idiom,
            Attribute::Dimension2 => self.icon_index,
            Attribute::DisplayGamut => u16::from(self.wide_gamut),
            Attribute::Identifier => identifier,
            Attribute::Element => ELEMENT,
            Attribute::Part => self.part,
        }
    }
}

// MARK: The record of a rendition

#[derive(Default)]
struct Header {
    flags: u32,
    width: u32,
    height: u32,
    scale: u32,
    /// Four characters, the last one first.
    format: [u8; 4],
    color_space: u32,
    layout: u16,
}

fn csi(header: &Header, name: &str, tlv: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = b"ISTC".to_vec();
    out.le32(1);
    out.le32(header.flags);
    out.le32(header.width);
    out.le32(header.height);
    out.le32(header.scale);
    out.extend(header.format);
    out.le32(header.color_space);
    out.le32(0);
    out.le16(header.layout);
    out.le16(0);
    out.padded(name, 128);
    out.le32(tlv.len() as u32);
    out.le32(1);
    out.le32(0);
    out.le32(body.len() as u32);
    out.extend(tlv);
    out.extend(body);
    out
}

fn entry(out: &mut Vec<u8>, kind: u32, values: &[u32]) {
    out.le32(kind);
    out.le32(values.len() as u32 * 4);
    for value in values {
        out.le32(*value);
    }
}

fn image_tlv(width: u32, height: u32, slices: Option<Slices>, orientation: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rectangles = vec![1, 0, 0, width, height];
    if let Some(s) = slices {
        // Nine, the top row first; the origin is at the bottom left.
        rectangles = vec![9];
        let rows = [
            (height - s.top, s.top),
            (height - s.top - s.center_height, s.center_height),
            (0, s.bottom),
        ];
        let columns = [
            (0, s.left),
            (s.left, s.center_width),
            (width - s.right, s.right),
        ];
        for (y, h) in rows {
            for (x, w) in columns {
                rectangles.extend([x, y, w, h]);
            }
        }
    }
    entry(&mut out, 1001, &rectangles);
    entry(&mut out, 1003, &[1, 0, 0, 0, 0, width, height]);
    entry(&mut out, 1004, &[0, 1f32.to_bits()]);
    entry(&mut out, 1006, &[orientation]);
    out
}

fn bitmap_csi(slot: &Slot, bitmap: &Bitmap, flags: u32, slices: Option<Slices>) -> Result<Vec<u8>> {
    let (width, height) = (bitmap.width, bitmap.height);
    // App Store Connect wants rows of a multiple of 32 bytes.
    let row = (width as usize * 4).next_multiple_of(32);
    let mut tlv = image_tlv(width, height, slices, 1);
    entry(&mut tlv, 1007, &[row as u32]);

    let opaque = bitmap.bgra.chunks_exact(4).all(|p| p[3] == 255);
    let mut body = b"MLEC".to_vec();
    // As actool does: a small bitmap whole, others in three parts, and one for the rows left.
    let in_parts = height >= 64;
    let rows = if in_parts { height / 3 } else { height } as usize;
    // iOS draws what is transparent in a bitmap said to be opaque in black.
    body.le32(u32::from(in_parts) | if opaque { 2 } else { 0 });
    // LZFSE.
    body.le32(4);
    if in_parts {
        body.le32((height as usize).div_ceil(rows) as u32);
    }
    for part in bitmap.bgra.chunks(rows * width as usize * 4) {
        let mut padded = Vec::with_capacity(rows * row);
        for line in part.chunks_exact(width as usize * 4) {
            padded.extend(line);
            padded.resize(padded.len().next_multiple_of(row), 0);
        }
        let packed = compress(&padded)?;
        if in_parts {
            body.extend(b"KCBC");
            body.zeros(8);
            body.le32((padded.len() / row) as u32);
        }
        body.le32(packed.len() as u32);
        body.extend(packed);
    }
    let header = Header {
        flags,
        width,
        height,
        scale: u32::from(slot.scale) * 100,
        format: *b"BGRA",
        color_space: 1,
        layout: 12,
    };
    Ok(csi(&header, slot.file, &tlv, &body))
}

fn compress(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    lzfse_rust::encode_bytes(data, &mut out).context("Could not compress an image")?;
    Ok(out)
}

fn envelope(flags: u32, data: &[u8]) -> Vec<u8> {
    let mut out = b"DWAR".to_vec();
    out.le32(flags);
    out.le32(data.len() as u32);
    out.extend(data);
    out
}

// MARK: Keys

/// What a key is made of, with the numbers of CoreUI 970.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attribute {
    Element = 1,
    Part = 2,
    Appearance = 7,
    /// The size of an app icon.
    Dimension2 = 9,
    Scale = 12,
    Localization = 13,
    Idiom = 15,
    Subtype = 16,
    Identifier = 17,
    DisplayGamut = 24,
}

const ELEMENT: u16 = 85;

/// In the order of the numbers in a key.
const KEY_FORMAT: [Attribute; 10] = [
    Attribute::Appearance,
    Attribute::Localization,
    Attribute::Scale,
    Attribute::Idiom,
    Attribute::Subtype,
    Attribute::Dimension2,
    Attribute::DisplayGamut,
    Attribute::Identifier,
    Attribute::Element,
    Attribute::Part,
];

/// CoreUI's number and name of an appearance on iOS.
fn appearance(appearance: Appearance) -> (u16, &'static str) {
    match appearance {
        Appearance::Any => (0, "UIAppearanceAny"),
        Appearance::Dark => (1, "UIAppearanceDark"),
        Appearance::HighContrastAny => (2, "UIAppearanceHighContrastAny"),
        Appearance::HighContrastDark => (3, "UIAppearanceHighContrastDark"),
        Appearance::Light => (4, "UIAppearanceLight"),
        Appearance::HighContrastLight => (5, "UIAppearanceHighContrastLight"),
        Appearance::Tinted => (10, "ISAppearanceTintable"),
    }
}

/// A number of its own for each name: a hash of it, or the next one that is free.
fn identifiers<'a>(names: impl Iterator<Item = &'a str>) -> Result<BTreeMap<&'a str, u16>> {
    let mut used = BTreeSet::new();
    let mut out = BTreeMap::new();
    for name in names {
        if used.len() >= usize::from(u16::MAX) - 1 {
            bail!("an asset catalog can't have more than 65534 assets");
        }
        let mut crc = flate2::Crc::new();
        crc.update(name.as_bytes());
        let mut number = crc.sum() as u16;
        while number == 0 || !used.insert(number) {
            number = number.wrapping_add(1);
        }
        out.insert(name, number);
    }
    Ok(out)
}

const TOOL: &str = "compote asset catalog compiler, after AssetKit";

pub fn write(renditions: Vec<Rendition>, deployment_target: &str) -> Result<Vec<u8>> {
    // The assets by name: an image and a color of one name share an entry.
    let mut assets: BTreeMap<&str, Vec<&Rendition>> = BTreeMap::new();
    for rendition in &renditions {
        assets.entry(&rendition.name).or_default().push(rendition);
    }
    let identifiers = identifiers(assets.keys().copied())?;
    let format: Vec<Attribute> = KEY_FORMAT
        .into_iter()
        .filter(|a| {
            !matches!(a, Attribute::Dimension2 | Attribute::DisplayGamut)
                || renditions.iter().any(|r| r.attribute(*a, 0) != 0)
        })
        .collect();

    // The order of the blocks is Apple's, and iOS depends on it.
    let mut bom = Bom::new();
    let mut header = b"RATC".to_vec();
    header.le32(970);
    header.le32(17);
    header.le32(0);
    header.le32(renditions.len() as u32);
    header.padded("@(#)PROGRAM:CoreUI  PROJECT:CoreUI-970.1", 128);
    header.padded(TOOL, 256);
    header.zeros(16);
    header.le32(0);
    header.le32(2);
    header.le32(1);
    header.le32(2);
    bom.block("CARHEADER", header);

    let mut keys = BTreeSet::new();
    let mut entries = Vec::new();
    for rendition in &renditions {
        let mut key = Vec::new();
        for attribute in &format {
            key.le16(rendition.attribute(*attribute, identifiers[rendition.name.as_str()]));
        }
        if !keys.insert(key.clone()) {
            bail!(
                "'{}' has two variants for the same device, scale and appearance: remove one",
                rendition.name
            );
        }
        entries.push((key, rendition.csi.clone()));
    }
    bom.tree("RENDITIONS", entries)?;

    let mut facets = Vec::new();
    for (name, variants) in &assets {
        let kind = variants
            .iter()
            .map(|r| r.kind)
            .min()
            .context("no variant")?;
        let mut value = Vec::new();
        value.le32(0);
        value.le16(3);
        for (attribute, number) in [
            (Attribute::Element, ELEMENT),
            (Attribute::Part, kind as u16),
            (Attribute::Identifier, identifiers[name]),
        ] {
            value.le16(attribute as u16);
            value.le16(number);
        }
        facets.push((name.as_bytes().to_vec(), value));
    }
    bom.tree("FACETKEYS", facets)?;

    let used: BTreeSet<Appearance> = renditions
        .iter()
        .map(|r| r.appearance)
        .chain([Appearance::Any])
        .collect();
    let appearances = used.into_iter().map(|a| {
        let (number, name) = appearance(a);
        (name.as_bytes().to_vec(), number.to_le_bytes().to_vec())
    });
    bom.tree("APPEARANCEKEYS", appearances.collect())?;

    let mut block = b"tmfk".to_vec();
    block.le32(0);
    block.le32(format.len() as u32);
    for attribute in &format {
        block.le32(*attribute as u32);
    }
    bom.block("KEYFORMAT", block);

    let mut metadata = b"META".to_vec();
    metadata.zeros(252);
    for text in [deployment_target, "ios", TOOL] {
        metadata.zeros(4);
        metadata.padded(text, 252);
    }
    metadata.zeros(4);
    bom.block("EXTENDED_METADATA", metadata);

    // Which values each asset has: iOS does not look for the others.
    let mut masks = Vec::new();
    for (name, variants) in &assets {
        let mut value = Vec::new();
        value.le32(1);
        value.le32(0);
        value.le32(4 * (format.len() as u32 + 1));
        value.le32(format.len() as u32);
        for attribute in &format {
            value.le32(match attribute {
                Attribute::Appearance
                | Attribute::Identifier
                | Attribute::Element
                | Attribute::Part => u32::MAX,
                _ => variants
                    .iter()
                    .fold(0, |mask, r| mask | 1 << r.attribute(*attribute, 0)),
            });
        }
        masks.push((u32::from(identifiers[name]), value));
    }
    bom.number_tree("BITMAPKEYS", masks)?;
    bom.finish()
}
