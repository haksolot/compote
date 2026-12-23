//! The Info.plist of an Xcode target, from its file and its build settings.
//!
//! Same order as Swift Build's Info.plist processor, which `build::infoplist` follows for
//! SwiftPM apps: the platform's keys, generated keys, expansion, then the clean-up.

use anyhow::{Context, Result};
use plist::{Dictionary, Value};

use super::settings::{Settings, is_yes};
use crate::build::infoplist::{
    elide_empty_strings, merge_additional_content, set_required_device_capabilities,
};
use crate::build::sdk::DarwinSdk;

/// `INFOPLIST_KEY_*` settings that are not strings: from CoreBuildSystem.xcspec of
/// swiftlang/swift-build (Apache-2.0).
const BOOLEANS: &[&str] = &[
    "GCSupportsControllerUserInteraction",
    "GCSupportsGameMode",
    "ITSAppUsesNonExemptEncryption",
    "LSBackgroundOnly",
    "LSSupportsOpeningDocumentsInPlace",
    "LSUIElement",
    "MetalCaptureEnabled",
    "NSSupportsLiveActivities",
    "NSSupportsLiveActivitiesFrequentUpdates",
    "NSViewGestureRecognizerIsExclusive",
    "UIApplicationSupportsIndirectInputEvents",
    "UIRequiresFullScreen",
    "UIStatusBarHidden",
    "UISupportsDocumentBrowser",
    "WKRunsIndependentlyOfCompanionApp",
    "WKWatchOnly",
];
const LISTS: &[&str] = &[
    "UIRequiredDeviceCapabilities",
    "UISupportedInterfaceOrientations",
    "UISupportedInterfaceOrientations_iPad",
    "UISupportedInterfaceOrientations_iPhone",
    "WKSupportsLiveActivityLaunchAttributeTypes",
];
const PREFIX: &str = "INFOPLIST_KEY_";

fn generated(settings: &Settings, is_app: bool) -> Dictionary {
    let mut out = Dictionary::new();
    for (key, setting) in [
        ("CFBundleDevelopmentRegion", "DEVELOPMENT_LANGUAGE"),
        ("CFBundleExecutable", "EXECUTABLE_NAME"),
        ("CFBundleIdentifier", "PRODUCT_BUNDLE_IDENTIFIER"),
        ("CFBundleName", "PRODUCT_NAME"),
        ("CFBundlePackageType", "PRODUCT_BUNDLE_PACKAGE_TYPE"),
        ("CFBundleShortVersionString", "MARKETING_VERSION"),
        ("CFBundleVersion", "CURRENT_PROJECT_VERSION"),
    ] {
        // An empty setting leaves what the file has.
        let value = settings.string(setting);
        if !value.is_empty() {
            out.insert(key.into(), Value::String(value));
        }
    }
    out.insert("CFBundleInfoDictionaryVersion".into(), "6.0".into());
    if is_app {
        out.insert("LSRequiresIPhoneOS".into(), Value::Boolean(true));
    }
    for name in settings.assigned().filter(|n| n.starts_with(PREFIX)) {
        let key = &name[PREFIX.len()..];
        match key {
            "UILaunchScreen_Generation" => {
                if is_app && settings.bool(name) {
                    out.insert("UILaunchScreen".into(), Dictionary::new().into());
                }
            }
            "UIApplicationSceneManifest_Generation" => {
                if is_app && settings.bool(name) {
                    let mut manifest = Dictionary::new();
                    manifest.insert("UIApplicationSupportsMultipleScenes".into(), true.into());
                    manifest.insert("UISceneConfigurations".into(), Dictionary::new().into());
                    out.insert("UIApplicationSceneManifest".into(), manifest.into());
                }
            }
            _ if LISTS.contains(&key) => {
                let items = settings.list(name);
                if !items.is_empty() {
                    out.insert(
                        plist_key(key),
                        Value::Array(items.into_iter().map(Value::String).collect()),
                    );
                }
            }
            _ => {
                let value = settings.string(name);
                if value.is_empty() {
                    continue;
                }
                let value = if BOOLEANS.contains(&key) {
                    Value::Boolean(is_yes(&value))
                } else {
                    Value::String(value)
                };
                out.insert(key.to_owned(), value);
            }
        }
    }
    out
}

/// The Info.plist key of `UISupportedInterfaceOrientations_iPad`: `...~ipad`.
fn plist_key(name: &str) -> String {
    match name.split_once('_') {
        Some((key, device)) => format!("{key}~{}", device.to_lowercase()),
        None => name.to_owned(),
    }
}

pub fn expand(value: Value, settings: &Settings) -> Value {
    match value {
        Value::String(s) => Value::String(settings.expand(&s)),
        Value::Array(items) => {
            Value::Array(items.into_iter().map(|v| expand(v, settings)).collect())
        }
        Value::Dictionary(dict) => Value::Dictionary(
            dict.into_iter()
                .map(|(k, v)| (k, expand(v, settings)))
                .collect(),
        ),
        other => other,
    }
}

/// The finished Info.plist of a target whose bundle needs one.
pub fn generate(settings: &Settings, sdk: &DarwinSdk, is_app: bool) -> Result<Dictionary> {
    let file = settings.string("INFOPLIST_FILE");
    let mut plist = if file.is_empty() {
        Dictionary::new()
    } else {
        let path = std::path::Path::new(&settings.string("SRCROOT")).join(&file);
        Value::from_file(&path)
            .with_context(|| format!("Could not read {} (INFOPLIST_FILE)", path.display()))?
            .into_dictionary()
            .with_context(|| format!("{} is not a dictionary", path.display()))?
    };
    set_required_device_capabilities(&mut plist, &settings.string("CURRENT_ARCH"))?;
    for (key, value) in &sdk.additional_info {
        if !plist.contains_key(key) {
            plist.insert(key.clone(), value.clone());
        }
    }
    if settings.bool("GENERATE_INFOPLIST_FILE") {
        merge_additional_content(&mut plist, generated(settings, is_app))?;
    }
    let Value::Dictionary(mut plist) = expand(Value::Dictionary(plist), settings) else {
        unreachable!("a dictionary expands to a dictionary");
    };
    elide_empty_strings(&mut plist);
    // Xcode leaves these out when nothing sets them. Apps of Swift packages have defaults too.
    for (key, value) in [
        ("CFBundleShortVersionString", "1.0"),
        ("CFBundleVersion", "1"),
    ] {
        if !plist.contains_key(key) {
            plist.insert(key.into(), value.into());
        }
    }
    let mut families: Vec<i64> = settings
        .string("TARGETED_DEVICE_FAMILY")
        .split(',')
        .filter_map(|f| f.trim().parse().ok())
        .filter(|f| sdk.device_families.contains(f))
        .collect();
    families.sort_unstable();
    families.dedup();
    if !families.is_empty() {
        plist.insert(
            "UIDeviceFamily".into(),
            Value::Array(families.into_iter().map(Value::from).collect()),
        );
    }
    Ok(plist)
}
