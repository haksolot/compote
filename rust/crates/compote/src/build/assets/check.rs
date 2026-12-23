//! Reads an `Assets.car` back before it leaves compote, and refuses one that breaks a rule
//! every catalog of Apple's keeps.
//!
//! iOS reads the catalogs of apps in its own processes, and CoreUI answers a value it does not
//! expect with `abort()`: an index of icon size over 16 bits stopped `iconservicesagent` in a
//! loop, which took every icon of the phone. The rules here were read in 25 catalogs of iOS apps
//! made by `actool` and, for the limits, in the CoreUI of Xcode 27.3. They say nothing of what
//! an image looks like.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail, ensure};

/// In the order CoreUI finds them.
const VARIABLES: [&str; 7] = [
    "CARHEADER",
    "RENDITIONS",
    "FACETKEYS",
    "APPEARANCEKEYS",
    "KEYFORMAT",
    "EXTENDED_METADATA",
    "BITMAPKEYS",
];

const ELEMENT: u32 = 1;
const PART: u32 = 2;
const APPEARANCE: u32 = 7;
const ICON_INDEX: u32 = 9;
const SCALE: u32 = 12;
const LOCALIZATION: u32 = 13;
const IDIOM: u32 = 15;
const SUBTYPE: u32 = 16;
const IDENTIFIER: u32 = 17;
const REQUIRED: [u32; 8] = [
    APPEARANCE,
    LOCALIZATION,
    SCALE,
    IDIOM,
    SUBTYPE,
    IDENTIFIER,
    ELEMENT,
    PART,
];
/// CoreUI aborts on a key of 22 attributes; no catalog of Apple's has more than 21.
const MOST_ATTRIBUTES: usize = 21;

const PART_ICON: u16 = 220;
const PART_ICON_SIZES: u16 = 218;

fn bytes(data: &[u8], at: usize, length: usize) -> Result<&[u8]> {
    at.checked_add(length)
        .and_then(|end| data.get(at..end))
        .with_context(|| format!("{length} bytes at {at} are past the end"))
}

fn be16(data: &[u8], at: usize) -> Result<usize> {
    let raw = bytes(data, at, 2)?;
    Ok(usize::from(u16::from_be_bytes([raw[0], raw[1]])))
}

fn be32(data: &[u8], at: usize) -> Result<usize> {
    let raw = bytes(data, at, 4)?;
    Ok(u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize)
}

fn le16(data: &[u8], at: usize) -> Result<u16> {
    let raw = bytes(data, at, 2)?;
    Ok(u16::from_le_bytes([raw[0], raw[1]]))
}

fn le32(data: &[u8], at: usize) -> Result<u32> {
    let raw = bytes(data, at, 4)?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn numbers(data: &[u8]) -> Result<Vec<u32>> {
    ensure!(data.len().is_multiple_of(4), "a list of numbers is cut");
    (0..data.len() / 4).map(|n| le32(data, n * 4)).collect()
}

/// The container.
struct Store<'a> {
    blocks: Vec<&'a [u8]>,
    variables: BTreeMap<&'a str, usize>,
}

impl<'a> Store<'a> {
    fn read(data: &'a [u8]) -> Result<Self> {
        ensure!(bytes(data, 0, 8)? == b"BOMStore", "it is not a BOM store");
        ensure!(be32(data, 8)? == 1, "the version of the store is not 1");
        let index = bytes(data, be32(data, 16)?, be32(data, 20)?)?;
        let names = bytes(data, be32(data, 24)?, be32(data, 28)?)?;

        let count = be32(index, 0)?;
        ensure!(count <= index.len() / 8, "the index of blocks is cut");
        let mut blocks = Vec::with_capacity(count);
        let mut places = Vec::new();
        for n in 0..count {
            let (at, length) = (be32(index, 4 + n * 8)?, be32(index, 8 + n * 8)?);
            blocks.push(bytes(data, at, length).with_context(|| format!("block {n}"))?);
            if length > 0 {
                ensure!(at.is_multiple_of(16), "block {n} is not aligned");
                places.push((at, at + length));
            }
        }
        ensure!(
            be32(data, 12)? == places.len(),
            "the header does not have the number of blocks"
        );
        places.push((be32(data, 16)?, be32(data, 16)? + index.len()));
        places.push((be32(data, 24)?, be32(data, 24)? + names.len()));
        places.sort_unstable();
        ensure!(
            places.windows(2).all(|pair| pair[0].1 <= pair[1].0),
            "two blocks overlap"
        );
        // The free blocks: their number, then places, two of them when there is none.
        let free = 4 + count * 8;
        let places = index.len().saturating_sub(free + 4) / 8;
        ensure!(
            places >= 2 && be32(index, free)? <= places,
            "the list of free blocks is not there"
        );

        let mut variables = BTreeMap::new();
        let mut order = Vec::new();
        let mut at = 4;
        for _ in 0..be32(names, 0)? {
            let block = be32(names, at)?;
            let length = usize::from(bytes(names, at + 4, 1)?[0]);
            let name = std::str::from_utf8(bytes(names, at + 5, length)?)?;
            at += 5 + length;
            variables.insert(name, block);
            order.push(name);
        }
        ensure!(order == VARIABLES, "its parts are {}", order.join(", "));
        Ok(Self { blocks, variables })
    }

    fn block(&self, number: usize) -> Result<&'a [u8]> {
        let block = self.blocks.get(number).copied().unwrap_or_default();
        ensure!(!block.is_empty(), "there is no block {number}");
        Ok(block)
    }

    fn named(&self, name: &str) -> Result<&'a [u8]> {
        self.block(*self.variables.get(name).context("it is not there")?)
    }

    /// The entries of a tree. `size` is that of its pages; the keys are blocks, or numbers.
    fn tree(&self, name: &str, size: usize, inline: bool) -> Result<Vec<(Vec<u8>, &'a [u8])>> {
        let header = self.named(name)?;
        ensure!(
            header.len() == 29
                && &header[..4] == b"tree"
                && be32(header, 4)? == 1
                && be32(header, 12)? == size
                && header[20] == u8::from(inline),
            "its header is wrong"
        );
        // The leaves from the root, then through their links: they are the same.
        let mut leaves = Vec::new();
        self.leaves(be32(header, 8)?, size, 0, &mut leaves)?;
        let mut out: Vec<(Vec<u8>, &[u8])> = Vec::new();
        for (n, number) in leaves.iter().enumerate() {
            let page = self.block(*number)?;
            let next = leaves.get(n + 1).copied().unwrap_or(0);
            let previous = if n == 0 { 0 } else { leaves[n - 1] };
            ensure!(
                (be32(page, 4)?, be32(page, 8)?) == (next, previous),
                "its pages are not linked"
            );
            for entry in 0..be16(page, 2)? {
                let key = be32(page, 12 + entry * 8 + 4)?;
                let value = self.block(be32(page, 12 + entry * 8)?)?;
                let key = if inline {
                    (key as u32).to_be_bytes().to_vec()
                } else {
                    self.block(key)?.to_vec()
                };
                out.push((key, value));
            }
        }
        ensure!(be32(header, 16)? == out.len(), "its count is wrong");
        ensure!(
            out.windows(2).all(|pair| pair[0].0 < pair[1].0),
            "its keys are not in order, or one is there twice"
        );
        Ok(out)
    }

    fn leaves(&self, number: usize, size: usize, depth: u8, out: &mut Vec<usize>) -> Result<()> {
        ensure!(depth < 8, "it has too many levels");
        let page = self.block(number)?;
        let count = be16(page, 2)?;
        // CoreUI reads the whole page.
        ensure!(
            page.len() >= size && 16 + count * 8 <= size,
            "a page has the wrong size"
        );
        if be16(page, 0)? == 1 {
            out.push(number);
            return Ok(());
        }
        for child in 0..=count {
            self.leaves(be32(page, 12 + child * 8)?, size, depth + 1, out)?;
        }
        Ok(())
    }
}

/// A rendition: its key, and what it holds.
struct Rendition<'a> {
    key: BTreeMap<u32, u16>,
    name: String,
    flags: u32,
    width: u32,
    height: u32,
    scale: u32,
    format: [u8; 4],
    color_space: u32,
    layout: u16,
    entries: BTreeMap<u32, &'a [u8]>,
    body: &'a [u8],
}

impl<'a> Rendition<'a> {
    fn read(key: BTreeMap<u32, u16>, data: &'a [u8]) -> Result<Self> {
        ensure!(
            bytes(data, 0, 4)? == b"ISTC" && le32(data, 4)? == 1,
            "its header is wrong"
        );
        let name = bytes(data, 40, 128)?;
        let end = name.iter().position(|b| *b == 0).context("its name")?;
        let entries_length = le32(data, 168)? as usize;
        ensure!(
            (le32(data, 172)?, le32(data, 176)?) == (1, 0),
            "it does not have one content"
        );
        let mut entries = BTreeMap::new();
        let list = bytes(data, 184, entries_length)?;
        let mut at = 0;
        while at < list.len() {
            let (kind, length) = (le32(list, at)?, le32(list, at + 4)? as usize);
            entries.insert(kind, bytes(list, at + 8, length)?);
            at += 8 + length;
        }
        let body = bytes(data, 184 + entries_length, le32(data, 180)? as usize)?;
        ensure!(
            184 + entries_length + body.len() == data.len(),
            "its length is wrong"
        );
        Ok(Self {
            key,
            name: String::from_utf8_lossy(&name[..end]).into_owned(),
            flags: le32(data, 8)?,
            width: le32(data, 12)?,
            height: le32(data, 16)?,
            scale: le32(data, 20)?,
            format: bytes(data, 24, 4)?.try_into()?,
            color_space: le32(data, 28)?,
            layout: le16(data, 36)?,
            entries,
            body,
        })
    }

    fn get(&self, attribute: u32) -> u16 {
        self.key.get(&attribute).copied().unwrap_or(0)
    }

    /// The asset and the device it is for.
    fn family(&self) -> (u16, u16, u16) {
        (self.get(IDENTIFIER), self.get(IDIOM), self.get(SUBTYPE))
    }

    fn entry(&self, kind: u32) -> Result<Vec<u32>> {
        numbers(self.entries.get(&kind).copied().unwrap_or_default())
    }

    fn no_picture(&self) -> bool {
        (self.width, self.height, self.color_space) == (0, 0, 0)
    }

    /// Whether what it holds is what its layout says; false for a layout compote never writes.
    fn check(&self) -> Result<bool> {
        if self.get(ELEMENT) != 85 || self.get(SUBTYPE) != 0 {
            return Ok(false);
        }
        match (self.layout, &self.format, self.get(PART)) {
            (1010, [0, 0, 0, 0], PART_ICON_SIZES) => {
                self.icon_sizes()?;
            }
            (1009, [0, 0, 0, 0], 217) => self.color()?,
            // Apple has other compressions, and says which in the third number.
            (12, b"BGRA", 181 | PART_ICON) if bytes(self.body, 8, 4)? == [4, 0, 0, 0] => {
                self.bitmap()?;
            }
            (12, b"GEPJ", 181) => {
                let file = self.envelope(0)?;
                ensure!(file.starts_with(&[0xFF, 0xD8]), "it is not a JPEG");
                self.picture()?;
            }
            (9, b" GVS", 42) if bytes(self.body, 4, 4)? == [1, 0, 0, 0] => {
                ensure!(self.no_picture() && self.scale == 0, "it has a size");
                ensure!(self.get(SCALE) == 1, "its scale is not 1");
                ensure!(self.envelope(1)?.starts_with(b"bvx"), "it is not LZFSE");
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The index of each size.
    fn icon_sizes(&self) -> Result<BTreeSet<u16>> {
        ensure!(self.no_picture() && self.scale == 0, "it has a size");
        ensure!(
            (
                self.get(SCALE),
                self.get(APPEARANCE),
                self.get(ICON_INDEX),
                self.get(LOCALIZATION)
            ) == (1, 0, 0, 0),
            "the sizes of an icon are for one scale or appearance"
        );
        ensure!(self.body.starts_with(b"SISM"), "it has no sizes");
        let body = numbers(self.body)?;
        let count = *body.get(2).context("it is cut")? as usize;
        ensure!(
            body[1] == 1 && count > 0 && body.len() == 3 + count * 3,
            "its count is wrong"
        );
        let mut out = BTreeSet::new();
        for size in body[3..].chunks_exact(3) {
            ensure!((1..=1024).contains(&size[0]) && size[0] == size[1], "size");
            // CoreUI aborts on more than 16 bits.
            let index = u16::try_from(size[2]).with_context(|| {
                format!(
                    "the index of a size of icon is {:#x}, over 16 bits",
                    size[2]
                )
            })?;
            ensure!(out.last() < Some(&index), "its indexes are not in order");
            out.insert(index);
        }
        Ok(out)
    }

    fn color(&self) -> Result<()> {
        ensure!(self.no_picture() && self.scale == 0, "it has a size");
        ensure!(
            self.body.starts_with(b"RLOC") && le32(self.body, 4)? == 1,
            "it is not a color"
        );
        let space = le32(self.body, 8)?;
        let count = match space {
            1 | 3 | 4 | 5 | 0x101 => 4,
            2 | 6 => 2,
            other => bail!("its color space is {other:#x}"),
        };
        ensure!(le32(self.body, 12)? == count, "its components");
        let values = bytes(self.body, 16, count as usize * 8)?;
        ensure!(
            values
                .as_chunks::<8>()
                .0
                .iter()
                .all(|v| f64::from_le_bytes(*v).is_finite()),
            "a component is not a number"
        );
        let rest = &self.body[16 + values.len()..];
        if space == 0x101 {
            ensure!(
                rest.starts_with(b"RLOC")
                    && le32(rest, 4)? == 1
                    && le32(rest, 8)? as usize == rest.len() - 12,
                "the name of a system color"
            );
        } else {
            ensure!(rest.is_empty(), "it is too long");
        }
        Ok(())
    }

    fn envelope(&self, compressed: u32) -> Result<&'a [u8]> {
        ensure!(
            self.body.starts_with(b"DWAR")
                && le32(self.body, 4)? == compressed
                && le32(self.body, 8)? as usize == self.body.len() - 12,
            "its envelope is wrong"
        );
        Ok(&self.body[12..])
    }

    /// The size of a picture, which is in its entries, and that its slices are in it.
    fn picture(&self) -> Result<(u32, u32)> {
        ensure!(
            self.scale == u32::from(self.get(SCALE)) * 100,
            "its scale is not that of its key"
        );
        let [1, 0, 0, 0, 0, width, height] = self.entry(1003)?[..] else {
            bail!("its metrics are wrong");
        };
        ensure!(width > 0 && height > 0, "it is empty");
        let slices = self.entry(1001)?;
        let (count, slices) = slices.split_first().context("it has no slice")?;
        ensure!(
            matches!(count, 1 | 9) && slices.len() == *count as usize * 4,
            "its slices are wrong"
        );
        for slice in slices.chunks_exact(4) {
            let inside = |at: u32, length: u32, side: u32| {
                at.checked_add(length).is_some_and(|end| end <= side)
            };
            ensure!(
                inside(slice[0], slice[2], width) && inside(slice[1], slice[3], height),
                "a slice is out of the picture"
            );
        }
        ensure!(self.entry(1006)?.len() == 1, "it has no orientation");
        Ok((width, height))
    }

    fn bitmap(&self) -> Result<()> {
        let (width, height) = self.picture()?;
        ensure!(
            (width, height, self.color_space) == (self.width, self.height, 1),
            "its size is not that of its header"
        );
        let [row] = self.entry(1007)?[..] else {
            bail!("it has no length of row");
        };
        ensure!(
            row.is_multiple_of(32) && row / 4 >= width && row / 4 - width < 8,
            "its rows are of {row} bytes"
        );
        ensure!(self.body.starts_with(b"MLEC"), "it is not a bitmap");
        // Bit 0 says it is in parts, bit 1 that it is opaque.
        let flags = le32(self.body, 4)?;
        ensure!(flags <= 3, "its flags are {flags}");
        let count = le32(self.body, 12)?;
        if flags & 1 == 0 {
            let whole = &self.body[16..];
            ensure!(
                count as usize == whole.len() && whole.starts_with(b"bvx"),
                "its length is wrong"
            );
            return Ok(());
        }
        let (mut at, mut rows, mut first) = (16, 0, None);
        for _ in 0..count {
            ensure!(bytes(self.body, at, 4)? == b"KCBC", "a part is wrong");
            let (lines, length) = (le32(self.body, at + 12)?, le32(self.body, at + 16)?);
            ensure!(
                lines > 0 && lines <= *first.get_or_insert(lines),
                "a part has {lines} rows"
            );
            ensure!(
                bytes(self.body, at + 20, length as usize)?.starts_with(b"bvx"),
                "a part is not LZFSE"
            );
            at += 20 + length as usize;
            rows += u64::from(lines);
        }
        ensure!(
            count > 1 && at == self.body.len() && rows == u64::from(height),
            "its parts are not the picture"
        );
        Ok(())
    }
}

/// Refuses a catalog that could stop a process of iOS.
pub fn check(data: &[u8]) -> Result<()> {
    let foreign = read(data)?;
    ensure!(
        foreign.is_empty(),
        "compote does not write renditions such as {}",
        foreign[0]
    );
    Ok(())
}

/// Checks the rules, and gives the renditions of kinds compote never writes: Apple's catalogs
/// have some.
pub(super) fn read(data: &[u8]) -> Result<Vec<String>> {
    let store = Store::read(data)?;

    let format = store.named("KEYFORMAT")?;
    ensure!(
        format.starts_with(b"tmfk\0\0\0\0"),
        "KEYFORMAT: its header is wrong"
    );
    let format = numbers(&format[8..])?;
    let (count, format) = format.split_first().context("KEYFORMAT is empty")?;
    let attributes: BTreeSet<u32> = format.iter().copied().collect();
    ensure!(
        *count as usize == format.len()
            && format.len() == attributes.len()
            && format.len() <= MOST_ATTRIBUTES
            && REQUIRED.iter().all(|a| attributes.contains(a)),
        "KEYFORMAT: its attributes are {format:?}"
    );

    let tree = |name: &str, size, inline| {
        store
            .tree(name, size, inline)
            .with_context(|| name.to_owned())
    };
    let mut renditions = Vec::new();
    for (key, value) in tree("RENDITIONS", 4096, false)? {
        ensure!(
            key.len() == format.len() * 2,
            "RENDITIONS: the length of a key is not that of KEYFORMAT"
        );
        let key = format
            .iter()
            .enumerate()
            .map(|(n, attribute)| Ok((*attribute, le16(&key, n * 2)?)))
            .collect::<Result<_>>()?;
        renditions.push(Rendition::read(key, value).context("a rendition")?);
    }

    let header = store.named("CARHEADER")?;
    ensure!(
        header.len() == 436
            && header.starts_with(b"RATC")
            && le32(header, 8)? == 17
            && numbers(&header[424..])? == [2, 1, 2],
        "CARHEADER is wrong"
    );
    ensure!(
        le32(header, 16)? as usize == renditions.len(),
        "CARHEADER: the number of renditions is wrong"
    );
    let metadata = store.named("EXTENDED_METADATA")?;
    ensure!(
        metadata.len() == 1028 && metadata.starts_with(b"META"),
        "EXTENDED_METADATA is wrong"
    );

    let mut appearances = BTreeSet::new();
    for (_, value) in tree("APPEARANCEKEYS", 4096, false)? {
        ensure!(value.len() == 2, "APPEARANCEKEYS: a number is wrong");
        appearances.insert(le16(value, 0)?);
    }

    let mut foreign = Vec::new();
    let mut shown: BTreeMap<_, BTreeSet<u16>> = BTreeMap::new();
    let mut listed = BTreeMap::new();
    let mut assets: BTreeMap<u16, Vec<&Rendition>> = BTreeMap::new();
    for rendition in &renditions {
        let what = || format!("the rendition '{}' {:?}", rendition.name, rendition.key);
        ensure!(
            appearances.contains(&rendition.get(APPEARANCE)),
            "{}: its appearance has no name",
            what()
        );
        if !rendition.check().with_context(what)? {
            foreign.push(format!(
                "{} (layout {}, flags {:#x})",
                what(),
                rendition.layout,
                rendition.flags
            ));
        }
        match rendition.get(PART) {
            PART_ICON => {
                let sizes = shown.entry(rendition.family()).or_default();
                sizes.insert(rendition.get(ICON_INDEX));
            }
            PART_ICON_SIZES => {
                let sizes = rendition.icon_sizes().with_context(what)?;
                listed.insert(rendition.family(), sizes);
            }
            _ => {}
        }
        let asset = assets.entry(rendition.get(IDENTIFIER)).or_default();
        asset.push(rendition);
    }
    // CoreUI takes a size from the list, then the picture with its index.
    ensure!(
        shown == listed,
        "the sizes listed for the icons are {listed:?}, and there are {shown:?}"
    );

    let mut named = BTreeSet::new();
    for (name, value) in tree("FACETKEYS", 4096, false)? {
        let name = String::from_utf8_lossy(&name).into_owned();
        let count = usize::from(le16(value, 4).context("FACETKEYS")?);
        ensure!(
            value.len() == 6 + count * 4 && count >= 3 && value[..4] == [0; 4],
            "FACETKEYS: '{name}' is wrong"
        );
        let facet: BTreeMap<u16, u16> = (0..count)
            .map(|n| Ok((le16(value, 6 + n * 4)?, le16(value, 8 + n * 4)?)))
            .collect::<Result<_>>()?;
        let of = |attribute: u32| facet.get(&(attribute as u16)).copied().unwrap_or(0);
        ensure!(
            of(ELEMENT) == 85 && of(PART) != 0 && named.insert(of(IDENTIFIER)),
            "FACETKEYS: '{name}' is {facet:?}"
        );
    }

    let mut masked = BTreeSet::new();
    for (key, value) in tree("BITMAPKEYS", 1024, true)? {
        let identifier = u16::try_from(be32(&key, 0)?).context("BITMAPKEYS: a number")?;
        let value = numbers(value)?;
        let size = 4 * (format.len() as u32 + 1);
        ensure!(
            value.len() == 4 + format.len() && value[..4] == [1, 0, size, format.len() as u32],
            "BITMAPKEYS: {identifier} is wrong"
        );
        let variants = assets.get(&identifier).map_or(&[][..], Vec::as_slice);
        for (attribute, mask) in format.iter().zip(&value[4..]) {
            // A subtype is a kind of screen, with a bit that is not its number.
            if *attribute == SUBTYPE && variants.iter().any(|r| r.get(SUBTYPE) != 0) {
                continue;
            }
            // All bits, or one for each value there is, which is then less than 32.
            let exact = variants.iter().try_fold(0u32, |mask, r| {
                Some(mask | 1u32.checked_shl(r.get(*attribute).into())?)
            });
            ensure!(
                *mask == u32::MAX || Some(*mask) == exact,
                "BITMAPKEYS: {mask:#x} for the attribute {attribute} of {identifier}"
            );
        }
        masked.insert(identifier);
    }
    let present: BTreeSet<u16> = assets.keys().copied().collect();
    if foreign.is_empty() {
        ensure!(
            named == present && masked == present,
            "an asset has a name and no content, or content and no name"
        );
    }
    Ok(foreign)
}
