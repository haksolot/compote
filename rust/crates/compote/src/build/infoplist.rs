//! Info.plist of an app or app extension.
//!
//! The Swift implementation writes compote.yml's keys over the file at `infoPath`, derives build
//! settings from the result (`ProjectProduct.infoPlistConfiguration`), and lets Swift Build's
//! Info.plist processor complete it (`InfoPlistProcessorTaskAction`). This module does both
//! steps in the same order, so that the generated Info.plist has the same keys and values.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use plist::{Dictionary, Value};

use super::sdk::{self, DarwinSdk};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleKind {
    App,
    Extension,
    /// The Apple Watch app in the `Watch` directory of the iOS app.
    Watch,
}

impl BundleKind {
    pub fn package_type(self) -> &'static str {
        match self {
            BundleKind::App | BundleKind::Watch => "APPL",
            BundleKind::Extension => "XPC!",
        }
    }
}

/// What a bundle's Info.plist is generated from.
pub struct InfoInput<'a> {
    pub kind: BundleKind,
    /// The library product's name: PRODUCT_NAME.
    pub product: &'a str,
    pub bundle_id: &'a str,
    /// The file at `infoPath`, if any.
    pub base: Option<Dictionary>,
    /// compote.yml's `info` and `displayName`, applied over `base`.
    pub extra: Dictionary,
    /// Keys compote generates for this bundle; those of `base` and `extra` win.
    pub generated: Dictionary,
    /// File name of the icon, if any, for CFBundleIconFile.
    pub icon_file: Option<&'a str>,
    /// iOS deployment target, e.g. `17.0`.
    pub deployment_target: &'a str,
    /// Architecture the binary is built for.
    pub arch: &'a str,
}

pub struct InfoOutput {
    pub plist: Dictionary,
    /// CFBundleExecutable: the name of the bundle's executable.
    pub executable: String,
}

/// Swift Build's `cleanupRequiredArchitectures`: architectures removed from
/// UIRequiredDeviceCapabilities unless they are the one built.
const ARCHITECTURES: &[&str] = &[
    "armv6", "armv7", "armv7f", "armv7s", "armv7k", "arm64", "arm64e", "arm64_32",
];

/// Keys whose empty string values Swift Build removes.
const ELIDED_WHEN_EMPTY: &[&str] = &[
    "CFBundleDevelopmentRegion",
    "CFBundleExecutable",
    "CFBundleGetInfoString",
    "CFBundleIconFile",
    "CFBundleIdentifier",
    "CFBundleName",
    "CFBundlePackageType",
    "CFBundleResourceSpecification",
    "CFBundleShortVersionString",
    "CFBundleSignature",
    "CFBundleTypeIconFile",
    "CFBundleTypeRole",
    "CFBundleVersion",
    "NSDocumentClass",
    "NSHelpFile",
    "NSHumanReadableCopyright",
    "NSMainNibFile",
    "NSPrincipalClass",
    "NSStickerSharingLevel",
    "BuildMachineOSBuild",
    "DTSwiftPlaygroundsBuild",
    "DTSwiftPlaygroundsVersion",
    "DTXcode",
    "DTXcodeBuild",
];

/// A build setting derived from an Info.plist value: the value, or `fallback`, with references
/// to the setting itself replaced by `fallback` (`ProjectProduct.plistSetting`).
pub fn plist_setting(plist: &Dictionary, key: &str, setting: &str, fallback: &str) -> String {
    plist
        .get(key)
        .and_then(Value::as_string)
        .unwrap_or(fallback)
        .replace(&format!("$({setting})"), fallback)
        .replace(&format!("${{{setting}}}"), fallback)
}

pub fn generate(input: InfoInput<'_>, sdk: &DarwinSdk) -> Result<InfoOutput> {
    let is_app = input.kind == BundleKind::App;

    // ProjectProduct.infoPlistConfiguration: the plist compote hands to Swift Build...
    let mut plist = input.base.unwrap_or_default();
    for (k, v) in input.extra {
        plist.insert(k, v);
    }
    if let Some(icon) = input.icon_file {
        let stem = std::path::Path::new(icon)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(icon);
        plist.insert("CFBundleIconFile".into(), Value::String(stem.to_owned()));
    }
    for (key, value) in input.generated {
        if !plist.contains_key(&key) {
            plist.insert(key, value);
        }
    }

    // ...and the build settings derived from it.
    let mut settings: BTreeMap<&str, String> = BTreeMap::new();
    settings.insert("PRODUCT_NAME", input.product.to_owned());
    settings.insert(
        "PRODUCT_BUNDLE_IDENTIFIER",
        plist_setting(
            &plist,
            "CFBundleIdentifier",
            "PRODUCT_BUNDLE_IDENTIFIER",
            input.bundle_id,
        ),
    );
    settings.insert(
        "CURRENT_PROJECT_VERSION",
        plist_setting(&plist, "CFBundleVersion", "CURRENT_PROJECT_VERSION", "1"),
    );
    settings.insert(
        "MARKETING_VERSION",
        plist_setting(
            &plist,
            "CFBundleShortVersionString",
            "MARKETING_VERSION",
            "1.0.0",
        ),
    );
    let families: Vec<i64> = match plist.remove("UIDeviceFamily") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| v.as_signed_integer())
            .collect::<Option<Vec<_>>>()
            .unwrap_or_else(|| sdk.device_families.clone()),
        _ => sdk.device_families.clone(),
    };
    settings.insert(
        "EXECUTABLE_NAME",
        if plist.contains_key("CFBundleExecutable") {
            plist_setting(
                &plist,
                "CFBundleExecutable",
                "EXECUTABLE_NAME",
                input.product,
            )
        } else {
            input.product.to_owned()
        },
    );
    settings.insert(
        "DEVELOPMENT_LANGUAGE",
        if plist.contains_key("CFBundleDevelopmentRegion") {
            plist_setting(
                &plist,
                "CFBundleDevelopmentRegion",
                "DEVELOPMENT_LANGUAGE",
                "en",
            )
        } else {
            "en".to_owned()
        },
    );
    settings.insert(
        "PRODUCT_BUNDLE_PACKAGE_TYPE",
        input.kind.package_type().to_owned(),
    );
    settings.insert("PRODUCT_MODULE_NAME", c99_identifier(input.product));
    // Settings the platform's AdditionalInfo refers to.
    settings.insert(
        "XCODE_PRODUCT_BUILD_VERSION",
        sdk::XCODE_PRODUCT_BUILD_VERSION.to_owned(),
    );
    settings.insert("XCODE_VERSION_ACTUAL", sdk::XCODE_VERSION_ACTUAL.to_owned());
    settings.insert("GCC_VERSION", sdk::GCC_VERSION.to_owned());
    settings.insert("SDK_NAME", sdk.canonical_name.clone());
    settings.insert("PLATFORM_PRODUCT_BUILD_VERSION", sdk.platform_build.clone());
    settings.insert("SDK_PRODUCT_BUILD_VERSION", sdk.sdk_build.clone());
    let deployment_target = sdk.platform.deployment_target_setting();
    settings.insert(
        "DEPLOYMENT_TARGET_SETTING_NAME",
        deployment_target.to_owned(),
    );
    settings.insert(deployment_target, input.deployment_target.to_owned());

    let generate_launch_screen = is_app && !plist.contains_key("UILaunchScreen");
    let default_orientations = is_app && !plist.contains_key("UISupportedInterfaceOrientations");
    let default_ipad_orientations =
        is_app && !plist.contains_key("UISupportedInterfaceOrientations~ipad");

    // Swift Build: required device capabilities.
    // Not for a watch app, whose two architectures no watch has both.
    if input.kind != BundleKind::Watch {
        set_required_device_capabilities(&mut plist, input.arch)?;
    }

    // Swift Build: the platform's AdditionalInfo, for keys not already present.
    for (k, v) in &sdk.additional_info {
        if !plist.contains_key(k) {
            plist.insert(k.clone(), v.clone());
        }
    }

    // Swift Build: generated Info.plist content (GENERATE_INFOPLIST_FILE), merged over the plist.
    let mut defaults = Dictionary::new();
    let s = |v: &str| Value::String(v.to_owned());
    defaults.insert("CFBundleName".into(), s(&settings["PRODUCT_NAME"]));
    defaults.insert("CFBundleExecutable".into(), s(&settings["EXECUTABLE_NAME"]));
    defaults.insert(
        "CFBundleVersion".into(),
        s(&settings["CURRENT_PROJECT_VERSION"]),
    );
    defaults.insert(
        "CFBundleDevelopmentRegion".into(),
        s(&settings["DEVELOPMENT_LANGUAGE"]),
    );
    defaults.insert(
        "CFBundleIdentifier".into(),
        s(&settings["PRODUCT_BUNDLE_IDENTIFIER"]),
    );
    defaults.insert(
        "CFBundlePackageType".into(),
        s(&settings["PRODUCT_BUNDLE_PACKAGE_TYPE"]),
    );
    defaults.insert(
        "CFBundleShortVersionString".into(),
        s(&settings["MARKETING_VERSION"]),
    );
    defaults.insert("CFBundleInfoDictionaryVersion".into(), s("6.0"));
    if is_app {
        defaults.insert("LSRequiresIPhoneOS".into(), Value::Boolean(true));
    }
    if generate_launch_screen {
        defaults.insert(
            "UILaunchScreen".into(),
            Value::Dictionary(Dictionary::new()),
        );
    }
    if default_orientations {
        defaults.insert(
            "UISupportedInterfaceOrientations".into(),
            Value::Array(vec![s("UIInterfaceOrientationPortrait")]),
        );
    }
    if default_ipad_orientations {
        defaults.insert(
            "UISupportedInterfaceOrientations~ipad".into(),
            Value::Array(
                [
                    "UIInterfaceOrientationPortrait",
                    "UIInterfaceOrientationPortraitUpsideDown",
                    "UIInterfaceOrientationLandscapeLeft",
                    "UIInterfaceOrientationLandscapeRight",
                ]
                .iter()
                .map(|o| s(o))
                .collect(),
            ),
        );
    }
    merge_additional_content(&mut plist, defaults)?;

    // Swift Build: build settings expanded in values.
    let lookup = |name: &str| settings.get(name).cloned();
    let mut plist = match evaluate_value(Value::Dictionary(plist), &lookup) {
        Value::Dictionary(d) => d,
        _ => unreachable!(),
    };

    elide_empty_strings(&mut plist);

    // Swift Build: UIDeviceFamily from TARGETED_DEVICE_FAMILY.
    let mut effective: Vec<i64> = families
        .into_iter()
        .filter(|f| sdk.device_families.contains(f))
        .collect();
    effective.sort_unstable();
    effective.dedup();
    if !effective.is_empty() {
        plist.insert(
            "UIDeviceFamily".into(),
            Value::Array(
                effective
                    .into_iter()
                    .map(|f| Value::Integer(f.into()))
                    .collect(),
            ),
        );
    }

    let executable = plist
        .get("CFBundleExecutable")
        .and_then(Value::as_string)
        .unwrap_or(input.product)
        .to_owned();
    Ok(InfoOutput { plist, executable })
}

/// The PkgInfo file of an app: package type and signature, `????` when absent.
pub fn pkg_info(plist: &Dictionary) -> Vec<u8> {
    let code = |key: &str| -> Vec<u8> {
        match plist.get(key).and_then(Value::as_string) {
            Some(v) if v.len() == 4 && v.is_ascii() => v.as_bytes().to_vec(),
            _ => b"????".to_vec(),
        }
    };
    [code("CFBundlePackageType"), code("CFBundleSignature")].concat()
}

pub fn set_required_device_capabilities(plist: &mut Dictionary, arch: &str) -> Result<()> {
    let keep = |a: &str| !ARCHITECTURES.contains(&a) || a == arch;
    let value = match plist.remove("UIRequiredDeviceCapabilities") {
        None => Value::Array(vec![Value::String(arch.to_owned())]),
        Some(Value::Array(mut items)) => {
            let item = Value::String(arch.to_owned());
            if !items.contains(&item) {
                items.push(item);
            }
            items.retain(|v| v.as_string().is_none_or(keep));
            Value::Array(items)
        }
        Some(Value::Dictionary(mut dict)) => {
            dict.insert(arch.to_owned(), Value::Boolean(true));
            for a in ARCHITECTURES {
                if *a != arch {
                    dict.remove(a);
                }
            }
            Value::Dictionary(dict)
        }
        Some(_) => bail!("'UIRequiredDeviceCapabilities' must be an array or dictionary"),
    };
    plist.insert("UIRequiredDeviceCapabilities".into(), value);
    Ok(())
}

fn is_scalar(v: &Value) -> bool {
    !matches!(v, Value::Array(_) | Value::Dictionary(_))
}

/// Swift Build's `addAdditionalContent`: scalars are replaced, arrays are unioned and
/// dictionaries are merged one level deep.
pub fn merge_additional_content(plist: &mut Dictionary, additional: Dictionary) -> Result<()> {
    for (key, new) in additional {
        let merged = match (plist.remove(&key), new) {
            (None, new) => new,
            (Some(old), new) if is_scalar(&old) && is_scalar(&new) => new,
            (Some(Value::Array(mut old)), Value::Array(new)) => {
                for item in new {
                    if !old.contains(&item) {
                        old.push(item);
                    }
                }
                Value::Array(old)
            }
            (Some(Value::Dictionary(mut old)), Value::Dictionary(new)) => {
                for (k, v) in new {
                    old.insert(k, v);
                }
                Value::Dictionary(old)
            }
            (Some(_), _) => bail!(
                "Info.plist: tried to merge a value for key '{key}' onto a value of another type"
            ),
        };
        plist.insert(key, merged);
    }
    Ok(())
}

pub fn elide_empty_strings(dict: &mut Dictionary) {
    for key in ELIDED_WHEN_EMPTY {
        if dict.get(key).and_then(Value::as_string) == Some("") {
            dict.remove(key);
        }
    }
    for (_, value) in dict.iter_mut() {
        if let Value::Dictionary(inner) = value {
            elide_empty_strings(inner);
        }
    }
}

fn evaluate_value(value: Value, lookup: &dyn Fn(&str) -> Option<String>) -> Value {
    match value {
        Value::String(s) => Value::String(evaluate(&s, lookup, 0)),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|v| evaluate_value(v, lookup))
                .collect(),
        ),
        Value::Dictionary(dict) => {
            let mut out = Dictionary::new();
            for (k, v) in dict {
                out.insert(k, evaluate_value(v, lookup));
            }
            Value::Dictionary(out)
        }
        other => other,
    }
}

/// Expands `$(NAME)`, `${NAME}` and `$(NAME:modifier)` references, nested ones included.
/// Unknown settings expand to the empty string, as in Swift Build.
pub fn evaluate(input: &str, lookup: &dyn Fn(&str) -> Option<String>, depth: usize) -> String {
    if depth > 16 || !input.contains('$') {
        return input.to_owned();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() && (chars[i + 1] == '(' || chars[i + 1] == '{') {
            let close = if chars[i + 1] == '(' { ')' } else { '}' };
            let open = chars[i + 1];
            let mut level = 1;
            let mut j = i + 2;
            while j < chars.len() {
                if chars[j] == open {
                    level += 1;
                } else if chars[j] == close {
                    level -= 1;
                    if level == 0 {
                        break;
                    }
                }
                j += 1;
            }
            if j >= chars.len() {
                out.extend(&chars[i..]);
                break;
            }
            let inner: String = chars[i + 2..j].iter().collect();
            let inner = evaluate(&inner, lookup, depth + 1);
            let (name, modifiers) = match inner.split_once(':') {
                Some((n, m)) => (n.to_owned(), m.split(',').map(str::to_owned).collect()),
                None => (inner.clone(), Vec::new()),
            };
            let mut value = lookup(&name)
                .map(|v| evaluate(&v, lookup, depth + 1))
                .unwrap_or_default();
            for modifier in modifiers {
                value = match modifier.as_str() {
                    "rfc1034identifier" => rfc1034_identifier(&value),
                    "c99extidentifier" | "identifier" => c99_identifier(&value),
                    "lower" => value.to_lowercase(),
                    "upper" => value.to_uppercase(),
                    _ => value,
                };
            }
            out.push_str(&value);
            i = j + 1;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

pub fn rfc1034_identifier(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

pub fn c99_identifier(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::sdk::tests::fake_sdk;

    fn input<'a>(kind: BundleKind, product: &'a str, bundle_id: &'a str) -> InfoInput<'a> {
        InfoInput {
            kind,
            product,
            bundle_id,
            base: None,
            extra: Dictionary::new(),
            generated: Dictionary::new(),
            icon_file: None,
            deployment_target: "17.0",
            arch: "arm64",
        }
    }

    fn strings(v: &[&str]) -> Value {
        Value::Array(v.iter().map(|s| Value::String((*s).into())).collect())
    }

    /// The Info.plist the Swift implementation writes for the `app` template (compote 0.x,
    /// Darwin SDK iphoneos27.3, read from DemoApp.app/Info.plist).
    #[test]
    fn app_template_matches_swift_output() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = fake_sdk(dir.path());
        let mut i = input(BundleKind::App, "DemoApp", "com.example.demoapp");
        i.extra
            .insert("CFBundleDisplayName".into(), "DemoApp".into());
        let out = generate(i, &sdk).unwrap();
        let mut expected = Dictionary::new();
        let s = |v: &str| Value::String(v.into());
        for (k, v) in [
            ("CFBundleDevelopmentRegion", "en"),
            ("CFBundleDisplayName", "DemoApp"),
            ("CFBundleExecutable", "DemoApp"),
            ("CFBundleIdentifier", "com.example.demoapp"),
            ("CFBundleInfoDictionaryVersion", "6.0"),
            ("CFBundleName", "DemoApp"),
            ("CFBundlePackageType", "APPL"),
            ("CFBundleShortVersionString", "1.0.0"),
            ("CFBundleVersion", "1"),
            ("DTCompiler", "com.apple.compilers.llvm.clang.1_0"),
            ("DTPlatformBuild", "24C60"),
            ("DTPlatformName", "iphoneos"),
            ("DTPlatformVersion", "27.3"),
            ("DTSDKBuild", "24C60"),
            ("DTSDKName", "iphoneos27.3"),
            ("DTXcode", "10989"),
            ("DTXcodeBuild", "99T999"),
            ("MinimumOSVersion", "17.0"),
        ] {
            expected.insert(k.into(), s(v));
        }
        expected.insert("CFBundleSupportedPlatforms".into(), strings(&["iPhoneOS"]));
        expected.insert("LSRequiresIPhoneOS".into(), Value::Boolean(true));
        expected.insert(
            "UIDeviceFamily".into(),
            Value::Array(vec![1.into(), 2.into()]),
        );
        expected.insert(
            "UILaunchScreen".into(),
            Value::Dictionary(Dictionary::new()),
        );
        expected.insert("UIRequiredDeviceCapabilities".into(), strings(&["arm64"]));
        expected.insert(
            "UISupportedInterfaceOrientations".into(),
            strings(&["UIInterfaceOrientationPortrait"]),
        );
        expected.insert(
            "UISupportedInterfaceOrientations~ipad".into(),
            strings(&[
                "UIInterfaceOrientationPortrait",
                "UIInterfaceOrientationPortraitUpsideDown",
                "UIInterfaceOrientationLandscapeLeft",
                "UIInterfaceOrientationLandscapeRight",
            ]),
        );
        assert_eq!(out.plist, expected);
        assert_eq!(out.executable, "DemoApp");
        assert_eq!(pkg_info(&out.plist), b"APPL????");
    }

    #[test]
    fn extension_gets_no_app_keys() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = fake_sdk(dir.path());
        let mut base = Dictionary::new();
        let mut ext = Dictionary::new();
        ext.insert(
            "NSExtensionPointIdentifier".into(),
            "com.apple.widgetkit-extension".into(),
        );
        base.insert("NSExtension".into(), ext.into());
        let mut i = input(
            BundleKind::Extension,
            "DemoWidgetWidget",
            "com.example.demowidget.DemoWidgetWidget",
        );
        i.base = Some(base);
        let out = generate(i, &sdk).unwrap();
        assert_eq!(
            out.plist["CFBundlePackageType"],
            Value::String("XPC!".into())
        );
        for key in [
            "LSRequiresIPhoneOS",
            "UILaunchScreen",
            "UISupportedInterfaceOrientations",
            "CFBundleDisplayName",
        ] {
            assert!(!out.plist.contains_key(key), "{key}");
        }
        assert!(out.plist.contains_key("NSExtension"));
        assert_eq!(
            out.plist["UIRequiredDeviceCapabilities"],
            strings(&["arm64"])
        );
    }

    #[test]
    fn user_keys_and_build_setting_references() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = fake_sdk(dir.path());
        let mut base = Dictionary::new();
        base.insert(
            "CFBundleIdentifier".into(),
            "$(PRODUCT_BUNDLE_IDENTIFIER)".into(),
        );
        base.insert("CFBundleShortVersionString".into(), "2.3".into());
        base.insert("CFBundleName".into(), "Ignored".into());
        base.insert("Module".into(), "$(PRODUCT_MODULE_NAME).Thing".into());
        base.insert("UIDeviceFamily".into(), Value::Array(vec![1.into()]));
        base.insert(
            "UISupportedInterfaceOrientations".into(),
            strings(&["UIInterfaceOrientationLandscapeLeft"]),
        );
        base.insert(
            "UIRequiredDeviceCapabilities".into(),
            strings(&["armv7", "metal"]),
        );
        let mut i = input(BundleKind::App, "My-App", "com.example.my");
        i.base = Some(base);
        i.icon_file = Some("Icon.png");
        let out = generate(i, &sdk).unwrap();
        let p = &out.plist;
        assert_eq!(
            p["CFBundleIdentifier"],
            Value::String("com.example.my".into())
        );
        assert_eq!(p["CFBundleShortVersionString"], Value::String("2.3".into()));
        // Swift Build replaces the name with PRODUCT_NAME.
        assert_eq!(p["CFBundleName"], Value::String("My-App".into()));
        assert_eq!(p["Module"], Value::String("My_App.Thing".into()));
        assert_eq!(p["UIDeviceFamily"], Value::Array(vec![1.into()]));
        assert_eq!(
            p["UISupportedInterfaceOrientations"],
            strings(&["UIInterfaceOrientationLandscapeLeft"])
        );
        assert_eq!(
            p["UIRequiredDeviceCapabilities"],
            strings(&["metal", "arm64"])
        );
        assert_eq!(p["CFBundleIconFile"], Value::String("Icon".into()));
    }

    #[test]
    fn evaluates_nested_references() {
        let lookup = |n: &str| match n {
            "A" => Some("B".to_owned()),
            "B" => Some("value".to_owned()),
            "NAME" => Some("My App".to_owned()),
            _ => None,
        };
        assert_eq!(evaluate("$($(A))", &lookup, 0), "value");
        assert_eq!(evaluate("x${B}y", &lookup, 0), "xvaluey");
        assert_eq!(evaluate("$(MISSING)z", &lookup, 0), "z");
        assert_eq!(evaluate("$(NAME:rfc1034identifier)", &lookup, 0), "My-App");
        assert_eq!(evaluate("cost $5", &lookup, 0), "cost $5");
    }
}
