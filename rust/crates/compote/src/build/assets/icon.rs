//! App icons: the renditions iOS shows, the PNG files beside them, and their Info.plist keys.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail};
use plist::{Dictionary, Value};

use super::car::{Rendition, Slot};
use super::catalog::{Appearance, Set, idiom, read};
use super::image::{self, Bitmap};

/// A size in tenths of a point: 83.5 is one of them.
type Tenths = u32;

/// What Xcode makes of an image of 1024 pixels.
const GENERATED: &[(u16, Tenths, &[u16])] = &[
    (idiom::IPHONE, 200, &[2, 3]),
    (idiom::IPHONE, 290, &[2, 3]),
    (idiom::IPHONE, 400, &[2, 3]),
    (idiom::IPHONE, 600, &[2, 3]),
    (idiom::IPAD, 200, &[1, 2]),
    (idiom::IPAD, 290, &[1, 2]),
    (idiom::IPAD, 400, &[1, 2]),
    (idiom::IPAD, 760, &[1, 2]),
    (idiom::IPAD, 835, &[2]),
];
const STORE: Tenths = 10240;
/// The devices of an icon given as one image of 1024 pixels, and the number of that size, the
/// only one such an icon has.
const DEVICES: [u16; 2] = [idiom::IPHONE, idiom::IPAD];
const WHOLE: u16 = 1;

/// CoreUI's number for a size; `None` for one no iOS that compote builds for shows.
fn index(size: Tenths) -> Option<u16> {
    Some(match size {
        200 => 1,
        290 => 2,
        400 => 3,
        600 => 4,
        760 => 5,
        835 => 6,
        STORE => 8,
        _ => return None,
    })
}

/// The sizes the home screen takes as files, when it does not read the catalog.
const HOME: [(u16, Tenths); 3] = [(idiom::IPHONE, 600), (idiom::IPAD, 760), (idiom::IPAD, 835)];

pub struct Icon {
    pub renditions: Vec<Rendition>,
    /// Name and content of the files that go beside Assets.car.
    pub files: Vec<(String, Vec<u8>)>,
    name: String,
    phone: Vec<String>,
    pad: Vec<String>,
}

/// An image of the set, with where it is shown.
struct Source {
    file: String,
    bitmap: Bitmap,
}

type Key = (u16, Tenths, u16, Appearance);

/// `None` for a set no image was dropped in, as in Xcode's templates.
pub fn compile(set: &Set) -> Result<Option<Icon>> {
    // One image of 1024 pixels for each appearance, or one image for each size.
    let mut masters: BTreeMap<Appearance, Source> = BTreeMap::new();
    let mut sizes: BTreeMap<Key, Source> = BTreeMap::new();
    let mut other_sizes = false;
    for entry in set.entries("images")? {
        let Some(path) = set.image_file(entry)? else {
            continue;
        };
        if set.text(entry, "platform")?.is_some_and(|p| p != "ios") {
            continue;
        }
        let Some(device) = set.idiom(entry)? else {
            continue;
        };
        let appearance = set.appearance(entry)?;
        if !matches!(
            appearance,
            Appearance::Any | Appearance::Dark | Appearance::Tinted
        ) {
            bail!(
                "{}: an app icon has dark and tinted variants only",
                set.file()
            );
        }
        let size = size(set, set.text(entry, "size")?)?;
        let bitmap = square(&path)?;
        let source = Source {
            file: file_name(&path),
            bitmap,
        };
        let taken = if size == STORE {
            masters.insert(appearance, source).is_some()
        } else if index(size).is_some() {
            let scale = scale(set, set.text(entry, "scale")?)?.unwrap_or(1);
            if device == idiom::UNIVERSAL {
                // Xcode's "All Sizes": the devices that show the size.
                let copies: Vec<u16> = GENERATED
                    .iter()
                    .filter(|(_, s, scales)| *s == size && scales.contains(&scale))
                    .map(|(d, _, _)| *d)
                    .collect();
                copies.into_iter().any(|device| {
                    let source = Source {
                        file: source.file.clone(),
                        bitmap: source.bitmap.clone(),
                    };
                    sizes
                        .insert((device, size, scale, appearance), source)
                        .is_some()
                })
            } else {
                sizes
                    .insert((device, size, scale, appearance), source)
                    .is_some()
            }
        } else {
            other_sizes = true;
            false
        };
        if taken {
            bail!(
                "{} has two images for the same size, device and appearance: remove one",
                set.file()
            );
        }
    }
    if masters.is_empty() && sizes.is_empty() {
        if other_sizes {
            bail!(
                "{} has no size of icon that iOS shows: add an image of 1024 x 1024 pixels",
                set.file()
            );
        }
        return Ok(None);
    }

    let mut icon = Icon {
        renditions: Vec::new(),
        files: Vec::new(),
        name: set.name.clone(),
        phone: Vec::new(),
        pad: Vec::new(),
    };
    let mut found: BTreeSet<(u16, Tenths)> = BTreeSet::new();
    for ((device, size, scale, appearance), source) in &sizes {
        let side = (size * u32::from(*scale)).div_ceil(10);
        let bitmap = &source.bitmap;
        let resized;
        let bitmap = if bitmap.width == side {
            bitmap
        } else {
            println!(
                "warning: {}: {} has {} pixels a side and its size wants {side}: it is resized.",
                set.file(),
                source.file,
                bitmap.width
            );
            resized = image::shrink(bitmap, side);
            &resized
        };
        icon.add(*device, *size, *scale, *appearance, &source.file, bitmap)?;
        found.insert((*device, *size));
    }
    // One image for all sizes, as actool writes it: whole, for each device, and iOS makes the
    // others. Cut in sizes, iOS 27 shows no icon on a dark home screen.
    if sizes.is_empty() {
        for (appearance, master) in &masters {
            let side = STORE / 10;
            let resized;
            let whole = if master.bitmap.width == side {
                &master.bitmap
            } else {
                resized = image::shrink(&master.bitmap, side);
                &resized
            };
            for device in DEVICES {
                let slot = Slot {
                    name: &set.name,
                    idiom: device,
                    scale: 1,
                    appearance: *appearance,
                    file: &master.file,
                };
                icon.renditions.push(Rendition::icon(&slot, whole, WHOLE)?);
            }
            if *appearance != Appearance::Any {
                continue;
            }
            for (device, size, scales) in GENERATED {
                for scale in *scales {
                    if HOME.contains(&(*device, *size)) {
                        let side = (size * u32::from(*scale)).div_ceil(10);
                        let bitmap = image::shrink(&master.bitmap, side);
                        icon.file(*device, *size, *scale, &bitmap)?;
                    }
                }
            }
        }
        for device in DEVICES {
            let slot = Slot {
                name: &set.name,
                idiom: device,
                scale: 1,
                appearance: Appearance::Any,
                file: &set.name,
            };
            icon.renditions
                .push(Rendition::icon_sizes(&slot, &[(STORE / 10, WHOLE)]));
        }
        return Ok(Some(icon));
    }
    for (appearance, master) in &masters {
        let mut drawn: BTreeMap<u32, Bitmap> = BTreeMap::new();
        for (device, size, scales) in GENERATED {
            for scale in *scales {
                if sizes.contains_key(&(*device, *size, *scale, *appearance)) {
                    continue;
                }
                // With a list of sizes, the large image is for the store only.
                if sizes.keys().any(|k| k.3 == *appearance) {
                    continue;
                }
                let side = (size * u32::from(*scale)).div_ceil(10);
                let bitmap = drawn
                    .entry(side)
                    .or_insert_with(|| image::shrink(&master.bitmap, side));
                icon.add(*device, *size, *scale, *appearance, &master.file, bitmap)?;
                found.insert((*device, *size));
            }
        }
        let side = STORE / 10;
        let store = if master.bitmap.width == side {
            master.bitmap.clone()
        } else {
            image::shrink(&master.bitmap, side)
        };
        icon.add(
            idiom::MARKETING,
            STORE,
            1,
            *appearance,
            &master.file,
            &store,
        )?;
        found.insert((idiom::MARKETING, STORE));
    }

    // The sizes there are for each device, at any scale: CoreUI asks for them at the scale 1.
    let mut groups: BTreeMap<u16, Vec<(u32, u16)>> = BTreeMap::new();
    for (device, size) in found {
        let number = index(size).context("an icon size without a number")?;
        groups.entry(device).or_default().push((size / 10, number));
    }
    for (device, sizes) in groups {
        let slot = Slot {
            name: &icon.name,
            idiom: device,
            scale: 1,
            appearance: Appearance::Any,
            file: &icon.name,
        };
        icon.renditions.push(Rendition::icon_sizes(&slot, &sizes));
    }
    Ok(Some(icon))
}

impl Icon {
    fn add(
        &mut self,
        device: u16,
        size: Tenths,
        scale: u16,
        appearance: Appearance,
        file: &str,
        bitmap: &Bitmap,
    ) -> Result<()> {
        let slot = Slot {
            name: &self.name,
            idiom: device,
            scale,
            appearance,
            file,
        };
        let number = index(size).context("an icon size without a number")?;
        self.renditions
            .push(Rendition::icon(&slot, bitmap, number)?);
        if appearance != Appearance::Any || !HOME.contains(&(device, size)) {
            return Ok(());
        }
        self.file(device, size, scale, bitmap)
    }

    /// Adds a file beside Assets.car, for what does not read the catalog.
    fn file(&mut self, device: u16, size: Tenths, scale: u16, bitmap: &Bitmap) -> Result<()> {
        let points = points(size);
        let name = format!("{}{points}x{points}", self.name);
        let (names, suffix) = if device == idiom::IPAD {
            (&mut self.pad, "~ipad")
        } else {
            (&mut self.phone, "")
        };
        let at = if scale == 1 {
            String::new()
        } else {
            format!("@{scale}x")
        };
        self.files
            .push((format!("{name}{at}{suffix}.png"), image::write_png(bitmap)?));
        if !names.contains(&name) {
            names.push(name);
        }
        Ok(())
    }
}

/// The keys of the main icon and of the ones the app can change to.
pub fn info(primary: Option<&Icon>, alternates: &[Icon]) -> Dictionary {
    let entry = |icon: &Icon, files: Vec<&String>| {
        let mut out = Dictionary::new();
        if !files.is_empty() {
            let files = files.into_iter().map(|f| Value::String(f.clone()));
            out.insert("CFBundleIconFiles".into(), Value::Array(files.collect()));
        }
        out.insert("CFBundleIconName".into(), icon.name.clone().into());
        Value::Dictionary(out)
    };
    let mut out = Dictionary::new();
    // The iPad falls back on the iPhone's.
    for (key, pad) in [("CFBundleIcons", false), ("CFBundleIcons~ipad", true)] {
        let files = |icon: &'_ Icon| -> Vec<String> {
            let mut files = icon.phone.clone();
            if pad {
                files.extend(icon.pad.iter().cloned());
            }
            files
        };
        let mut icons = Dictionary::new();
        if let Some(icon) = primary {
            icons.insert(
                "CFBundlePrimaryIcon".into(),
                entry(icon, files(icon).iter().collect()),
            );
        }
        if !alternates.is_empty() {
            let mut others = Dictionary::new();
            for icon in alternates {
                // By name alone, as actool does.
                others.insert(icon.name.clone(), entry(icon, Vec::new()));
            }
            icons.insert("CFBundleAlternateIcons".into(), Value::Dictionary(others));
        }
        if !icons.is_empty() {
            out.insert(key.into(), Value::Dictionary(icons));
        }
    }
    if let Some(icon) = primary {
        out.insert("CFBundleIconName".into(), icon.name.clone().into());
    }
    out
}

fn points(size: Tenths) -> String {
    match size % 10 {
        0 => (size / 10).to_string(),
        tenth => format!("{}.{tenth}", size / 10),
    }
}

/// "60x60" or "83.5x83.5".
fn size(set: &Set, text: Option<&str>) -> Result<Tenths> {
    let parse = |text: &str| {
        let (width, height) = text.split_once('x')?;
        let value: f64 = width.parse().ok()?;
        (width == height && (1.0..=1024.0).contains(&value)).then(|| (value * 10.0).round() as u32)
    };
    let text = text.unwrap_or("1024x1024");
    parse(text).with_context(|| format!("{}: '{text}' is not a size of app icon", set.file()))
}

/// "2x" as 2.
pub fn scale(set: &Set, text: Option<&str>) -> Result<Option<u16>> {
    Ok(match text {
        None => None,
        Some("1x") => Some(1),
        Some("2x") => Some(2),
        Some("3x") => Some(3),
        Some(other) => bail!("{}: unknown scale '{other}'", set.file()),
    })
}

pub fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn square(path: &std::path::Path) -> Result<Bitmap> {
    let bitmap = image::png(&read(path, image::LARGEST_FILE)?).with_context(|| {
        format!(
            "Could not read {}: an app icon is a PNG image",
            path.display()
        )
    })?;
    if bitmap.width != bitmap.height {
        bail!(
            "{} is {} x {} pixels: an app icon is square",
            path.display(),
            bitmap.width,
            bitmap.height
        );
    }
    Ok(bitmap)
}
