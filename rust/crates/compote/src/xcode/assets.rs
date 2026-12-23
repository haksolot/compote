//! Asset catalogs. Compiling them is not ported yet: this tells an empty one, as Xcode's
//! templates have, from one whose content would be missing from the app.

use std::path::Path;

use anyhow::{Context, Result};
use serde_json::Value;

/// What the catalog's first set with content is, `None` when no set has any.
pub fn first_content(directory: &Path) -> Result<Option<String>> {
    let mut entries = std::fs::read_dir(directory)
        .with_context(|| format!("Could not read {}", directory.display()))?
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !path.is_dir() || name.starts_with('.') {
            continue;
        }
        // A folder without an extension groups sets.
        if !name.contains('.') {
            if let Some(found) = first_content(&path)? {
                return Ok(Some(found));
            }
            continue;
        }
        let contents = path.join("Contents.json");
        if !contents.is_file() {
            return Ok(Some(name));
        }
        let json: Value = serde_json::from_slice(&std::fs::read(&contents)?)
            .with_context(|| format!("Could not read {}", contents.display()))?;
        let empty_image = |item: &Value| item.get("filename").is_none();
        let empty_color = |item: &Value| item.get("color").is_none();
        let all = |key: &str, empty: &dyn Fn(&Value) -> bool| {
            json[key]
                .as_array()
                .is_none_or(|items| items.iter().all(empty))
        };
        let known = name.ends_with(".appiconset")
            || name.ends_with(".imageset")
            || name.ends_with(".colorset");
        if !known || !all("images", &empty_image) || !all("colors", &empty_color) {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_the_template_catalog_from_one_with_content() {
        let dir = tempfile::tempdir().unwrap();
        let write = |set: &str, json: &str| {
            let set = dir.path().join(set);
            std::fs::create_dir_all(&set).unwrap();
            std::fs::write(set.join("Contents.json"), json).unwrap();
        };
        std::fs::write(dir.path().join("Contents.json"), "{}").unwrap();
        write(
            "AppIcon.appiconset",
            r#"{"images":[{"idiom":"universal","size":"1024x1024"}]}"#,
        );
        write(
            "AccentColor.colorset",
            r#"{"colors":[{"idiom":"universal"}]}"#,
        );
        assert_eq!(first_content(dir.path()).unwrap(), None);
        write(
            "Group/Brand.colorset",
            r#"{"colors":[{"color":{"components":{"red":"1"}},"idiom":"universal"}]}"#,
        );
        assert_eq!(
            first_content(dir.path()).unwrap().as_deref(),
            Some("Brand.colorset")
        );
    }
}
