//! Reads `.xcassets` directories. What they hold is not trusted: a name or a value that makes
//! no sense is an error that gives its path.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::build::guard;

pub struct Catalog {
    pub icons: Vec<Set>,
    pub colors: Vec<Set>,
    pub images: Vec<Set>,
}

/// An `.appiconset`, a `.colorset` or an `.imageset`.
#[derive(Debug, Clone)]
pub struct Set {
    /// What code looks it up with, namespaces included: `Icons/Star`.
    pub name: String,
    pub directory: PathBuf,
    /// Its Contents.json.
    pub contents: Value,
}

/// Bigger ones are not written by any tool.
const LARGEST_JSON: u64 = 16 << 20;
const DEEPEST: usize = 32;

/// Sets compote does not compile: what they are, and what to do.
const UNSUPPORTED: &[(&str, &str)] = &[
    (
        "dataset",
        "data sets are not compiled: add the file to the app's resources and read it with Bundle",
    ),
    (
        "symbolset",
        "custom symbols are not compiled: use an image set with an SVG and 'Render As: Template Image'",
    ),
    (
        "launchimage",
        "launch images are for iOS 13 and older: remove it, and use the UILaunchScreen key of Info.plist",
    ),
    (
        "spriteatlas",
        "sprite atlases are not compiled: use image sets, or add the images as files",
    ),
    (
        "arresourcegroup",
        "AR resources are not compiled: make the reference images in code",
    ),
    (
        "brandassets",
        "brand assets are for tvOS: remove them from the iOS target",
    ),
    (
        "solidimagestack",
        "image stacks are for visionOS: remove them from the iOS target",
    ),
    (
        "imagestack",
        "image stacks are for tvOS: remove them from the iOS target",
    ),
    (
        "complicationset",
        "complications are for watchOS: remove them from the iOS target",
    ),
    (
        "iconset",
        "icon sets are for macOS: use an app icon set for iOS",
    ),
];

/// Xcode's name for a kind of set that code can't look up in the way of the others.
fn is_set(extension: &str) -> bool {
    matches!(extension, "appiconset" | "colorset" | "imageset")
}

impl Catalog {
    pub fn load(directory: &Path) -> Result<Self> {
        let mut catalog = Self {
            icons: Vec::new(),
            colors: Vec::new(),
            images: Vec::new(),
        };
        catalog.walk(directory, "", 0)?;
        Ok(catalog)
    }

    fn walk(&mut self, directory: &Path, namespace: &str, depth: usize) -> Result<()> {
        if depth > DEEPEST {
            bail!(
                "{}: the folders of an asset catalog are more than {DEEPEST} deep",
                directory.display()
            );
        }
        let mut entries = std::fs::read_dir(directory)
            .with_context(|| format!("Could not read {}", directory.display()))?
            .collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Ok(file_name) = entry.file_name().into_string() else {
                bail!("{}: the name is not Unicode", path.display());
            };
            if file_name.starts_with('.') {
                continue;
            }
            let (stem, extension) = file_name.rsplit_once('.').unwrap_or((&file_name, ""));
            if let Some((_, why)) = UNSUPPORTED.iter().find(|(e, _)| *e == extension) {
                bail!("{}: {why}.", path.display());
            }
            if !is_set(extension) {
                self.folder(&path, &file_name, namespace, depth)?;
                continue;
            }
            let name = format!("{namespace}{stem}");
            if stem.is_empty() || name.len() > 1024 || name.chars().any(char::is_control) {
                bail!("{}: this set can't have this name", path.display());
            }
            let set = Set {
                name,
                contents: read_json(&path)?
                    .with_context(|| format!("{} has no Contents.json", path.display()))?,
                directory: path,
            };
            match extension {
                "appiconset" if namespace.is_empty() => self.icons.push(set),
                "appiconset" => bail!(
                    "{}: an app icon can't be in a folder that provides a namespace",
                    set.directory.display()
                ),
                "colorset" => self.colors.push(set),
                _ => self.images.push(set),
            }
        }
        Ok(())
    }

    /// A folder that groups sets.
    fn folder(&mut self, path: &Path, name: &str, namespace: &str, depth: usize) -> Result<()> {
        let contents = read_json(path)?.unwrap_or(Value::Null);
        // Any other content makes it a kind of set.
        if let Some(object) = contents.as_object()
            && let Some(key) = object.keys().find(|k| *k != "info" && *k != "properties")
        {
            bail!(
                "{}: compote does not know this kind of set (it has '{key}'): it compiles app icons, colors and images.",
                path.display()
            );
        }
        let own = format!("{namespace}{name}/");
        let provides = contents["properties"]["provides-namespace"].as_bool() == Some(true);
        self.walk(path, if provides { &own } else { namespace }, depth + 1)
    }
}

/// The Contents.json of a directory, if it has one.
fn read_json(directory: &Path) -> Result<Option<Value>> {
    let path = directory.join("Contents.json");
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = read(&path, LARGEST_JSON)?;
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let value: Value = serde_json::from_slice(text)
        .with_context(|| format!("{} is not valid JSON", path.display()))?;
    if !value.is_object() {
        bail!("{} is not a JSON object", path.display());
    }
    Ok(Some(value))
}

pub fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let data =
        std::fs::metadata(path).with_context(|| format!("Could not read {}", path.display()))?;
    if !data.is_file() {
        bail!("{} is not a file", path.display());
    }
    if data.len() > limit {
        bail!(
            "{} is too large: {} MB, and compote reads {} at most",
            path.display(),
            data.len() >> 20,
            limit >> 20
        );
    }
    std::fs::read(path).with_context(|| format!("Could not read {}", path.display()))
}

impl Set {
    /// The items of `images` or `colors`.
    pub fn entries(&self, key: &str) -> Result<&[Value]> {
        match &self.contents[key] {
            Value::Null => Ok(&[]),
            Value::Array(items) if items.iter().all(Value::is_object) => Ok(items),
            _ => bail!("{}: '{key}' is not a list of objects", self.file()),
        }
    }

    /// The path of its Contents.json, for messages.
    pub fn file(&self) -> String {
        self.directory.join("Contents.json").display().to_string()
    }

    /// The file an entry names, `None` for a slot nothing was dropped in.
    pub fn image_file(&self, entry: &Value) -> Result<Option<PathBuf>> {
        let Some(name) = self.text(entry, "filename")? else {
            return Ok(None);
        };
        if name.is_empty() {
            return Ok(None);
        }
        guard::plain_name(&format!("{}: a filename", self.file()), name)?;
        let path = self.directory.join(name);
        if !path.is_file() {
            bail!("{} names {name}, which is not beside it", self.file());
        }
        Ok(Some(path))
    }

    /// A value that must be a string if it is there.
    pub fn text<'a>(&self, entry: &'a Value, key: &str) -> Result<Option<&'a str>> {
        match &entry[key] {
            Value::Null => Ok(None),
            Value::String(text) => Ok(Some(text)),
            other => bail!("{}: '{key}' is {other}, not a string", self.file()),
        }
    }

    /// The number CoreUI has for the device of an entry; `None` for one that is not of iOS.
    pub fn idiom(&self, entry: &Value) -> Result<Option<u16>> {
        Ok(Some(
            match self.text(entry, "idiom")?.unwrap_or("universal") {
                "universal" => idiom::UNIVERSAL,
                "iphone" => idiom::IPHONE,
                "ipad" => idiom::IPAD,
                "car" => idiom::CAR,
                "ios-marketing" => idiom::MARKETING,
                "mac" | "tv" | "watch" | "watch-marketing" | "vision" | "reality" => {
                    return Ok(None);
                }
                other => bail!("{}: unknown idiom '{other}'", self.file()),
            },
        ))
    }

    pub fn appearance(&self, entry: &Value) -> Result<Appearance> {
        let mut luminosity = "";
        let mut high = false;
        for item in entry["appearances"].as_array().into_iter().flatten() {
            let get = |key: &str| item[key].as_str().unwrap_or_default();
            match (get("appearance"), get("value")) {
                ("luminosity", value @ ("light" | "dark" | "tinted")) => luminosity = value,
                ("contrast", "high") => high = true,
                (kind, value) => {
                    bail!("{}: unknown appearance '{kind}: {value}'", self.file())
                }
            }
        }
        Ok(match (luminosity, high) {
            ("", false) => Appearance::Any,
            ("dark", false) => Appearance::Dark,
            ("", true) => Appearance::HighContrastAny,
            ("dark", true) => Appearance::HighContrastDark,
            ("light", false) => Appearance::Light,
            ("light", true) => Appearance::HighContrastLight,
            _ => Appearance::Tinted,
        })
    }

    /// Whether the entry is for screens with the Display P3 gamut only.
    pub fn wide_gamut(&self, entry: &Value) -> Result<bool> {
        match self.text(entry, "display-gamut")? {
            None | Some("sRGB") => Ok(false),
            Some("display-P3") => Ok(true),
            Some(other) => bail!("{}: unknown display-gamut '{other}'", self.file()),
        }
    }
}

pub mod idiom {
    pub const UNIVERSAL: u16 = 0;
    pub const IPHONE: u16 = 1;
    pub const IPAD: u16 = 2;
    pub const CAR: u16 = 4;
    pub const MARKETING: u16 = 6;
}

/// Variants of an asset, with CoreUI's numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Appearance {
    Any = 0,
    Dark = 1,
    HighContrastAny = 2,
    HighContrastDark = 3,
    Light = 4,
    HighContrastLight = 5,
    /// App icons only.
    Tinted = 6,
}
