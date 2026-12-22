//! Which names from the other device may become files here.

use crate::Error;

/// Longest path and longest component taken, in bytes.
const MAX_PATH: usize = 1024;
const MAX_COMPONENT: usize = 255;

/// Whose rules apply to a name. A parameter rather than a `cfg`, so that the Windows rules
/// are tested everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Other,
}

impl Platform {
    pub const HOST: Self = if cfg!(windows) {
        Self::Windows
    } else {
        Self::Other
    };

    /// The key under which two names are the same file. macOS also ignores case by default,
    /// but not on every volume: there, creating the second file fails instead.
    pub fn fold(self, path: &str) -> String {
        match self {
            Self::Other => path.to_owned(),
            Self::Windows => path.chars().flat_map(char::to_uppercase).collect(),
        }
    }
}

/// The components of `./a/b` or `a/b`: at least one, each a plain file name.
pub fn components(path: &str, platform: Platform) -> Result<Vec<String>, Error> {
    let relative = path.strip_prefix("./").unwrap_or(path);
    if path.len() > MAX_PATH || !relative.split('/').all(|c| is_safe(c, platform)) {
        return Err(Error::UnsafeName(path.to_owned()));
    }
    Ok(relative.split('/').map(str::to_owned).collect())
}

fn is_safe(name: &str, platform: Platform) -> bool {
    !matches!(name, "" | "." | "..")
        && name.len() <= MAX_COMPONENT
        && !name
            .chars()
            .any(|c| matches!(c, '/' | '\\') || c.is_control() || reorders_text(c))
        && (platform != Platform::Windows || is_kept_by_windows(name))
}

/// Characters that make a name display as another: `photo\u{202e}gpj.exe` shows as
/// `photoexe.jpg`.
fn reorders_text(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Whether Windows makes a file of exactly this name. `:` opens an alternate stream or
/// another drive, a device name opens the device whatever its extension, and a dot or a
/// space at the end is dropped.
fn is_kept_by_windows(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_uppercase();
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            let mut n = n.chars();
            matches!(n.next(), Some('0'..='9' | '¹' | '²' | '³')) && n.next().is_none()
        });
    !port
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !name.ends_with(['.', ' '])
        && !name.contains(['<', '>', ':', '"', '|', '?', '*'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn safe(path: &str, platform: Platform) -> bool {
        components(path, platform).is_ok()
    }

    #[test]
    fn refuses_what_leaves_the_directory_everywhere() {
        for platform in [Platform::Windows, Platform::Other] {
            for path in [
                "",
                ".",
                "./",
                "..",
                "../x",
                "./../x",
                "a/../../x",
                "a/..",
                "/etc/x",
                ".//x",
                "a//b",
                "a/",
                "a/./b",
                "a\\b",
                "..\\x",
                "a\nb",
                "a\0b",
                "photo\u{202e}gpj.exe",
            ] {
                assert!(!safe(path, platform), "{path:?} on {platform:?}");
            }
            assert!(!safe(&"n".repeat(256), platform));
            assert!(!safe(&"n/".repeat(600), platform));
            assert_eq!(components("./a/b.txt", platform).unwrap(), ["a", "b.txt"]);
            assert!(safe("...a", platform));
        }
    }

    #[test]
    fn refuses_on_windows_what_windows_would_open_as_something_else() {
        for name in [
            "CON",
            "nul.txt",
            "Com1.jpg",
            "LPT9",
            "COM¹",
            "aux .txt",
            "conin$",
            "a.txt:stream",
            "C:x",
            "a.",
            "a ",
            "a?b",
            "a*",
            "a|b",
            "a\"b",
            "<a>",
            "folder/NUL",
            "NUL/x",
        ] {
            assert!(!safe(name, Platform::Windows), "{name:?}");
            assert!(safe(name, Platform::Other), "{name:?}");
        }
        for name in [
            "IMG_0049.HEIC",
            "CONTRACT.pdf",
            "COM10",
            "a.b.c",
            ".hidden",
            "Été.txt",
        ] {
            assert!(safe(name, Platform::Windows), "{name:?}");
        }
    }
}
