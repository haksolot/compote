//! Compiles asset catalogs (`.xcassets`) for iOS, in place of Xcode's `actool`: the app icon,
//! colors and images.
//!
//! Used by SwiftPM apps (`build`) and Xcode projects (`xcode`). Anything a catalog holds that is
//! not compiled stops the build: an app that lacks an image is worse than no app.

mod bom;
mod car;
mod catalog;
mod check;
mod icon;
mod image;
mod symbol_names;
pub mod symbols;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use plist::{Dictionary, Value};
use serde_json::Value as Json;

use car::{Color, Kind, Render, Rendition, Slices, Slot, Source};
pub use catalog::Catalog;
use catalog::{Set, read};
use icon::{file_name, scale};

pub struct Options<'a> {
    /// The oldest iOS the app runs on.
    pub deployment_target: &'a str,
    pub icon: Option<&'a str>,
    pub alternate_icons: Vec<String>,
    /// The color sets named by Info.plist keys, when a catalog has them.
    pub colors: Vec<(&'static str, String)>,
}

/// What goes in the bundle.
#[derive(Default)]
pub struct Compiled {
    /// `None` when the catalogs are empty.
    car: Option<Vec<u8>>,
    files: Vec<(String, Vec<u8>)>,
    pub info: Dictionary,
}

impl Compiled {
    /// Writes Assets.car and the icon files; gives their paths.
    pub fn write(&self, bundle: &Path) -> Result<Vec<PathBuf>> {
        // On iOS 27.3 an Assets.car of ours, with an app icon, aborted iconservicesagent in a
        // loop as soon as it was sent to the iPhone: no app kept its icon, and the home screen
        // froze until the app was removed. The cause is fixed (`Rendition::icon_sizes`), but none
        // leaves compote before Apple's CoreUI has read one: scripts/check-assets-car.sh.
        if self.car.is_some() && !cfg!(test) {
            bail!(
                "compote can't compile asset catalogs for a device yet: the Assets.car it writes \
                 makes iOS's icon service crash, which freezes the home screen. Remove the icons, \
                 colors and images from the .xcassets, and give the icon with iconPath in \
                 compote.yml"
            );
        }
        let car = self.car.iter().map(|data| ("Assets.car", data));
        let files = self.files.iter().map(|(name, data)| (name.as_str(), data));
        let mut out = Vec::new();
        for (name, data) in car.chain(files) {
            let path = bundle.join(name);
            super::guard::inside(bundle, &path)?;
            std::fs::write(&path, data)
                .with_context(|| format!("Could not write {}", path.display()))?;
            out.push(path);
        }
        Ok(out)
    }

    /// Adds the keys of the catalogs to an Info.plist, inside the dictionaries it has.
    pub fn merge_info(&self, into: &mut Dictionary) {
        merge(into, &self.info);
    }
}

fn merge(into: &mut Dictionary, from: &Dictionary) {
    for (key, value) in from {
        match (into.get_mut(key), value) {
            (Some(Value::Dictionary(old)), Value::Dictionary(new)) => merge(old, new),
            _ => {
                into.insert(key.clone(), value.clone());
            }
        }
    }
}

/// The names of the app icons of all catalogs.
pub fn icon_names(catalogs: &[Catalog]) -> Vec<String> {
    let icons = catalogs.iter().flat_map(|c| &c.icons);
    icons.map(|s| s.name.clone()).collect()
}

pub fn has_color(catalogs: &[Catalog], name: &str) -> bool {
    catalogs
        .iter()
        .flat_map(|c| &c.colors)
        .any(|s| s.name == name)
}

pub fn compile(catalogs: &[Catalog], options: &Options) -> Result<Compiled> {
    let mut renditions = Vec::new();
    let mut files = Vec::new();

    let find_icon = |name: &str| -> Result<Option<icon::Icon>> {
        let mut sets = catalogs
            .iter()
            .flat_map(|c| &c.icons)
            .filter(|s| s.name == name);
        let Some(set) = sets.next() else {
            let names: Vec<&str> = catalogs
                .iter()
                .flat_map(|c| &c.icons)
                .map(|s| s.name.as_str())
                .collect();
            bail!(
                "No asset catalog has an app icon named '{name}' ({}).",
                if names.is_empty() {
                    "they have none".to_owned()
                } else {
                    format!("they have {}", names.join(", "))
                }
            );
        };
        if let Some(other) = sets.next() {
            bail!(
                "Two app icons are named '{name}': {} and {}. Rename or remove one.",
                set.directory.display(),
                other.directory.display()
            );
        }
        icon::compile(set)
    };
    let mut primary = options.icon.map(find_icon).transpose()?.flatten();
    let mut alternates = Vec::new();
    for name in &options.alternate_icons {
        if Some(name.as_str()) != options.icon {
            alternates.extend(find_icon(name)?);
        }
    }
    let mut info = icon::info(primary.as_ref(), &alternates);
    for icon in primary.iter_mut().chain(&mut alternates) {
        renditions.append(&mut icon.renditions);
        files.append(&mut icon.files);
    }

    for set in catalogs.iter().flat_map(|c| &c.colors) {
        color_set(set, &mut renditions)?;
    }
    for (key, name) in &options.colors {
        let set = catalogs
            .iter()
            .flat_map(|c| &c.colors)
            .find(|s| s.name == *name);
        if set.is_none() {
            println!("warning: No asset catalog has the color '{name}' of the build settings.");
        }
        if renditions
            .iter()
            .any(|r| r.kind == Kind::Color && r.name == *name)
        {
            info.insert((*key).into(), name.clone().into());
        }
    }
    for set in catalogs.iter().flat_map(|c| &c.images) {
        image_set(set, &mut renditions)?;
    }

    let car = if renditions.is_empty() {
        None
    } else {
        let car = car::write(renditions, options.deployment_target)?;
        check::check(&car).context(
            "The Assets.car compote made could stop a process of iOS, and was not written: \
             please report it",
        )?;
        Some(car)
    };
    Ok(Compiled { car, files, info })
}

/// Stops for a variant that would be shown on devices it is not for.
fn refuse_conditions(set: &Set, entry: &Json) -> Result<()> {
    for key in [
        "subtype",
        "screen-width",
        "width-class",
        "height-class",
        "memory",
        "graphics-feature-set",
        "language-direction",
        "locale",
    ] {
        if !entry[key].is_null() {
            bail!(
                "{}: variants by '{key}' are not compiled: keep one image or color for all, or choose between two sets in code",
                set.file()
            );
        }
    }
    Ok(())
}

// MARK: Colors

fn color_set(set: &Set, renditions: &mut Vec<Rendition>) -> Result<()> {
    for entry in set.entries("colors")? {
        if entry["color"].is_null() {
            continue;
        }
        let Some(idiom) = set.idiom(entry)? else {
            continue;
        };
        refuse_conditions(set, entry)?;
        let slot = Slot {
            name: &set.name,
            idiom,
            scale: 1,
            appearance: set.appearance(entry)?,
            file: &set.name,
        };
        let color = color(&entry["color"]).with_context(|| set.file())?;
        renditions.push(Rendition::color(&slot, &color, set.wide_gamut(entry)?));
    }
    Ok(())
}

fn color(json: &Json) -> Result<Color> {
    if let Some(name) = json["reference"].as_str() {
        if json["platform"]
            .as_str()
            .is_some_and(|p| p != "ios" && p != "universal")
        {
            bail!("the color '{name}' is not one of iOS");
        }
        if name.is_empty() || name.len() > 256 || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
            bail!("'{name}' is not a system color");
        }
        return Ok(Color::System(name.to_owned()));
    }
    let space = json["color-space"].as_str().unwrap_or("srgb");
    let (number, keys): (u32, &[&str]) = match space {
        "srgb" => (1, &["red", "green", "blue", "alpha"]),
        "gray-gamma-22" => (2, &["white", "alpha"]),
        "display-p3" => (3, &["red", "green", "blue", "alpha"]),
        "extended-srgb" => (4, &["red", "green", "blue", "alpha"]),
        "extended-linear-srgb" => (5, &["red", "green", "blue", "alpha"]),
        "extended-gray" => (6, &["white", "alpha"]),
        other => bail!("the color space '{other}' is not known"),
    };
    let values = keys.iter().map(|key| match &json["components"][key] {
        Json::Null if *key == "alpha" => Ok(1.0),
        Json::Null => bail!("the color has no '{key}'"),
        Json::String(text) => component(text),
        other => component(&other.to_string()),
    });
    Ok(Color::Components(number, values.collect::<Result<_>>()?))
}

/// Xcode writes "0.500", "128" or "0x80".
fn component(text: &str) -> Result<f64> {
    let text = text.trim();
    let hexadecimal = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"));
    let value = if let Some(digits) = hexadecimal {
        u8::from_str_radix(digits, 16)
            .ok()
            .map(|v| f64::from(v) / 255.0)
    } else if text.contains('.') {
        text.parse::<f32>().ok().map(f64::from)
    } else {
        text.parse::<i32>().ok().map(|v| f64::from(v) / 255.0)
    };
    value
        .filter(|v| v.is_finite())
        .with_context(|| format!("'{text}' is not a component of a color"))
}

// MARK: Images

fn image_set(set: &Set, renditions: &mut Vec<Rendition>) -> Result<()> {
    let properties = &set.contents["properties"];
    let render = match properties["template-rendering-intent"].as_str() {
        None => Render::Automatic,
        Some("template") => Render::Template,
        Some("original") => Render::Original,
        Some(other) => bail!(
            "{}: unknown template-rendering-intent '{other}'",
            set.file()
        ),
    };
    let keep = properties["preserves-vector-representation"].as_bool() == Some(true);

    let mut wide = Vec::new();
    let mut standard = std::collections::BTreeSet::new();
    for entry in set.entries("images")? {
        let Some(path) = set.image_file(entry)? else {
            continue;
        };
        let Some(idiom) = set.idiom(entry)? else {
            continue;
        };
        refuse_conditions(set, entry)?;
        let key = (
            idiom,
            scale(set, set.text(entry, "scale")?)?,
            set.appearance(entry)?,
        );
        if set.wide_gamut(entry)? {
            wide.push((key, entry, path));
        } else {
            standard.insert(key);
            add_image(set, entry, &path, key, render, keep, renditions)?;
        }
    }
    // Images are stored in sRGB: one for Display P3 is only of use where there is no other.
    for (key, entry, path) in wide {
        if !standard.contains(&key) {
            add_image(set, entry, &path, key, render, keep, renditions)?;
        }
    }
    Ok(())
}

fn add_image(
    set: &Set,
    entry: &Json,
    path: &Path,
    (idiom, scale, appearance): (u16, Option<u16>, catalog::Appearance),
    render: Render,
    keep: bool,
    renditions: &mut Vec<Rendition>,
) -> Result<()> {
    let data = read(path, image::LARGEST_FILE)?;
    let file = file_name(path);
    let slot = |scale: u16| Slot {
        name: &set.name,
        idiom,
        scale,
        appearance,
        file: &file,
    };
    let what = || path.display().to_string();
    let is_svg = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"));

    if data.starts_with(b"\x89PNG") {
        let bitmap = image::png(&data).with_context(what)?;
        let slices = slices(set, entry, bitmap.width, bitmap.height)?;
        let slot = slot(scale.unwrap_or(1));
        renditions.push(Rendition::image(
            &slot,
            &bitmap,
            render,
            Source::Pixels,
            slices,
        )?);
    } else if data.starts_with(&[0xFF, 0xD8]) {
        let info = image::jpeg(&data).with_context(what)?;
        let slices = slices(set, entry, info.width, info.height)?;
        let slot = slot(scale.unwrap_or(1));
        renditions.push(Rendition::jpeg(&slot, &info, &data, render, slices));
    } else if is_svg {
        if !entry["resizing"].is_null() {
            bail!(
                "{}: slices of an SVG are not compiled: use a PNG for each scale",
                set.file()
            );
        }
        let svg = image::svg(&data).with_context(what)?;
        let source = if keep {
            Source::KeptDrawing
        } else {
            Source::Drawing
        };
        // One for a scale is drawn at its own size, one for all at each scale.
        let scales = scale.map_or(vec![(1, 1), (2, 2), (3, 3)], |s| vec![(s, 1)]);
        for (scale, times) in scales {
            let bitmap = svg.draw(times).with_context(what)?;
            renditions.push(Rendition::image(
                &slot(scale),
                &bitmap,
                render,
                source,
                None,
            )?);
        }
        if keep && scale.is_none() {
            renditions.push(Rendition::drawing(&slot(1), &data)?);
        }
    } else if data.starts_with(b"%PDF") {
        bail!(
            "{}: PDF images are not compiled: export the drawing as SVG, or as PNG for each scale",
            path.display()
        );
    } else {
        bail!(
            "{}: this image is not a PNG, a JPEG or an SVG: convert it to PNG",
            path.display()
        );
    }
    Ok(())
}

/// The parts that are not stretched, from Xcode's "Slicing".
fn slices(set: &Set, entry: &Json, width: u32, height: u32) -> Result<Option<Slices>> {
    let resizing = &entry["resizing"];
    if resizing.is_null() {
        return Ok(None);
    }
    let number = |of: &Json, key: &str| -> Result<Option<u32>> {
        match &of[key] {
            Json::Null => Ok(None),
            value => value
                .as_f64()
                .filter(|v| (0.0..=65536.0).contains(v))
                .map(|v| Some(v.round() as u32))
                .with_context(|| format!("{}: '{key}' of the slices is {value}", set.file())),
        }
    };
    let caps = &resizing["cap-insets"];
    let inset = |key| Ok::<u32, anyhow::Error>(number(caps, key)?.unwrap_or(0));
    let (top, left, bottom, right) = (
        inset("top")?,
        inset("left")?,
        inset("bottom")?,
        inset("right")?,
    );
    let (across, down) = match resizing["mode"].as_str() {
        Some("9-part") => (true, true),
        Some("3-part-horizontal") => (true, false),
        Some("3-part-vertical") => (false, true),
        other => bail!(
            "{}: unknown slicing '{}'",
            set.file(),
            other.unwrap_or_default()
        ),
    };
    let (left, right) = if across { (left, right) } else { (0, 0) };
    let (top, bottom) = if down { (top, bottom) } else { (0, 0) };
    let middle = |whole: u32, caps: u32, given: Option<u32>| {
        let room = whole.checked_sub(caps).filter(|r| *r > 0);
        room.map(|room| given.filter(|g| *g > 0).unwrap_or(room).min(room))
            .with_context(|| format!("{}: the slices are larger than the image", set.file()))
    };
    let center = &resizing["center"];
    Ok(Some(Slices {
        top,
        left,
        bottom,
        right,
        center_width: middle(
            width,
            left + right,
            number(center, "width")?.filter(|_| across),
        )?,
        center_height: middle(
            height,
            top + bottom,
            number(center, "height")?.filter(|_| down),
        )?,
    }))
}
