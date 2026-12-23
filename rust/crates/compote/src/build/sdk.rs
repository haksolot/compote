//! The Darwin SDK installed by `compote sdk install`, and the Swift SDK generated from it.
//!
//! The Swift implementation hands the SDK to Swift Build; this implementation drives SwiftPM
//! instead, through a Swift SDK bundle (`swift-sdk.json`, `toolset.json`) written next to the
//! build. Its settings are those of `BuildCoordinator.makeBuildRequest` on Linux.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::json;

/// Values Swift Build uses for the Xcode version when it runs without Xcode, as it does on
/// Linux: they are what the Swift implementation writes in DTXcode and DTXcodeBuild.
pub const XCODE_VERSION_ACTUAL: &str = "10989";
pub const XCODE_PRODUCT_BUILD_VERSION: &str = "99T999";
/// Swift Build's default GCC_VERSION, written in DTCompiler.
pub const GCC_VERSION: &str = "com.apple.compilers.llvm.clang.1_0";

/// `$XDG_CONFIG_HOME/compote` when `XDG_CONFIG_HOME` is absolute, else `~/.config/compote`,
/// as in the Swift implementation's `PersistentDirectoryProvider`; `%APPDATA%\compote` on
/// Windows, as compote-device resolves it.
pub fn persistent_directory() -> Result<PathBuf> {
    if cfg!(windows)
        && let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty())
    {
        return Ok(PathBuf::from(appdata).join("compote"));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        let xdg = PathBuf::from(xdg);
        if xdg.is_absolute() {
            return Ok(xdg.join("compote"));
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .context("Neither HOME nor USERPROFILE is set")?;
    Ok(PathBuf::from(home).join(".config").join("compote"))
}

/// Where the Darwin SDK is installed. An install or an update cut short in the middle of its
/// swap is undone first, so that the former SDK stays usable.
pub fn installed_bundle() -> Result<PathBuf> {
    let bundle = persistent_directory()?.join(crate::sdk::BUNDLE);
    crate::sdk::swap::recover(&bundle);
    crate::sdk::swap::recover(&bundle.join("toolset"));
    Ok(bundle)
}

/// A platform of the Darwin SDK that compote builds for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Ios,
    Watch,
}

impl Platform {
    /// The name of its directories: `iPhoneOS.platform`, `iPhoneOS.sdk`.
    fn directory(self) -> &'static str {
        match self {
            Self::Ios => "iPhoneOS",
            Self::Watch => "WatchOS",
        }
    }

    /// Its key in the `SupportedTargets` of SDKSettings.plist.
    fn target(self) -> &'static str {
        match self {
            Self::Ios => "iphoneos",
            Self::Watch => "watchos",
        }
    }

    pub fn deployment_target_setting(self) -> &'static str {
        match self {
            Self::Ios => "IPHONEOS_DEPLOYMENT_TARGET",
            Self::Watch => "WATCHOS_DEPLOYMENT_TARGET",
        }
    }

    fn device_families(self) -> Vec<i64> {
        match self {
            Self::Ios => vec![1, 2],
            Self::Watch => vec![4],
        }
    }
}

/// The triples a watch app is built for: watches before Series 9 run arm64_32 alone, and arm64
/// is what the later ones run since watchOS 26.
pub const WATCH_TRIPLES: [&str; 2] = ["arm64_32-apple-watchos", "arm64-apple-watchos"];

/// What to do when the installed SDK has no watchOS.
pub const ADD_WATCHOS: &str =
    "To add it, install the SDK again: `compote sdk install <path to Xcode.xip>`.";

/// One platform of the installed Darwin SDK: iPhoneOS, or WatchOS from [`DarwinSdk::watch`].
#[derive(Debug, Clone)]
pub struct DarwinSdk {
    pub platform: Platform,
    pub bundle: PathBuf,
    pub developer_dir: PathBuf,
    pub sdk_dir: PathBuf,
    /// `iphoneos27.3`
    pub canonical_name: String,
    pub sdk_build: String,
    pub platform_build: String,
    /// The platform's `AdditionalInfo`: Info.plist keys added to every bundle.
    pub additional_info: plist::Dictionary,
    /// Device families the SDK supports (1 = iPhone, 2 = iPad, 4 = Apple Watch).
    pub device_families: Vec<i64>,
    /// `27.3`
    pub version: Option<String>,
    /// The lowest system version the SDK builds for.
    pub minimum_deployment_target: Option<String>,
}

fn read_dict(path: &Path) -> Result<plist::Dictionary> {
    plist::Value::from_file(path)
        .with_context(|| format!("Could not read {}", path.display()))?
        .into_dictionary()
        .with_context(|| format!("{} is not a dictionary", path.display()))
}

fn string_at(dict: &plist::Dictionary, key: &str, path: &Path) -> Result<String> {
    dict.get(key)
        .and_then(|v| v.as_string())
        .map(str::to_owned)
        .with_context(|| format!("{} has no {key}", path.display()))
}

fn platform_dir(developer_dir: &Path, platform: Platform) -> PathBuf {
    developer_dir.join(format!("Platforms/{}.platform", platform.directory()))
}

impl DarwinSdk {
    pub fn installed() -> Result<Self> {
        let bundle = installed_bundle()?;
        if !bundle.is_dir() {
            bail!(
                "Darwin SDK not installed (looked in {}). Run `compote sdk install` first.",
                bundle.display()
            );
        }
        Self::load(bundle)
    }

    pub fn load(bundle: PathBuf) -> Result<Self> {
        Self::load_platform(bundle, Platform::Ios)
    }

    /// The watchOS SDK beside this one; `None` when it was installed by a compote that left
    /// watchOS out.
    pub fn watch(&self) -> Result<Option<Self>> {
        if !platform_dir(&self.developer_dir, Platform::Watch).is_dir() {
            return Ok(None);
        }
        Self::load_platform(self.bundle.clone(), Platform::Watch).map(Some)
    }

    /// The watchOS SDK, for a project with a watch app.
    pub fn required_watch(&self) -> Result<Self> {
        self.watch()?.with_context(|| {
            format!(
                "compote.yml has a watch app, and the installed SDK has no watchOS. {ADD_WATCHOS}"
            )
        })
    }

    fn load_platform(bundle: PathBuf, platform: Platform) -> Result<Self> {
        let developer_dir = bundle.join("Xcode.app/Contents/Developer");
        let platform_dir = platform_dir(&developer_dir, platform);
        let sdk_dir = platform_dir.join(format!("Developer/SDKs/{}.sdk", platform.directory()));

        let settings_path = sdk_dir.join("SDKSettings.plist");
        let settings = read_dict(&settings_path)?;
        let canonical_name = string_at(&settings, "CanonicalName", &settings_path)?;
        let target = settings
            .get("SupportedTargets")
            .and_then(|t| t.as_dictionary())
            .and_then(|t| t.get(platform.target()))
            .and_then(|t| t.as_dictionary());
        let minimum_deployment_target = target
            .and_then(|t| t.get("MinimumDeploymentTarget"))
            .and_then(|v| v.as_string())
            .map(str::to_owned);
        let device_families = target
            .and_then(|t| t.get("DeviceFamilies"))
            .and_then(|f| f.as_array())
            .map(|families| {
                families
                    .iter()
                    .filter_map(|f| {
                        f.as_dictionary()?
                            .get("Identifier")?
                            .as_string()?
                            .parse()
                            .ok()
                    })
                    .collect()
            })
            .unwrap_or_else(|| platform.device_families());
        let version = settings
            .get("Version")
            .and_then(|v| v.as_string())
            .map(str::to_owned);

        let version_path = sdk_dir.join("System/Library/CoreServices/SystemVersion.plist");
        let sdk_build = string_at(
            &read_dict(&version_path)?,
            "ProductBuildVersion",
            &version_path,
        )?;
        let platform_version_path = platform_dir.join("version.plist");
        let platform_build = read_dict(&platform_version_path)
            .ok()
            .and_then(|d| d.get("ProductBuildVersion")?.as_string().map(str::to_owned))
            .unwrap_or_else(|| sdk_build.clone());

        let platform_info_path = platform_dir.join("Info.plist");
        let additional_info = read_dict(&platform_info_path)?
            .get("AdditionalInfo")
            .and_then(|v| v.as_dictionary())
            .cloned()
            .unwrap_or_default();

        Ok(Self {
            platform,
            bundle,
            developer_dir,
            sdk_dir,
            canonical_name,
            sdk_build,
            platform_build,
            additional_info,
            device_families,
            version,
            minimum_deployment_target,
        })
    }

    pub fn toolset_bin(&self) -> PathBuf {
        self.bundle.join("toolset/bin")
    }

    pub fn swift_resources(&self) -> PathBuf {
        self.developer_dir
            .join("Toolchains/XcodeDefault.xctoolchain/usr/lib/swift")
    }

    /// `swiftc` flags every compilation with this SDK needs.
    pub fn swift_flags(&self) -> Vec<String> {
        let bin = self.toolset_bin();
        let exe = std::env::consts::EXE_SUFFIX;
        let path = |p: &Path| p.to_string_lossy().into_owned();
        let mut options: Vec<String> = vec![
            // Cross-import overlays are on by default in Apple Swift, off in OSS Swift.
            "-Xfrontend".into(),
            "-enable-cross-import-overlays".into(),
        ];
        // OpenAppleMacrosServer reimplements Apple's proprietary macros (sdk/macros.rs): without
        // it, @State, #Preview and the other Apple macros do not expand.
        let macros = bin.join(format!("OpenAppleMacrosServer{exe}"));
        if macros.is_file() {
            options.push("-external-plugin-path".into());
            options.push(format!(
                "{}#{}",
                path(&self.bundle.join("toolset/plugins")),
                path(&macros)
            ));
        }
        options
    }

    /// Writes a Swift SDK bundle for `triple` under `directory`, returning the directory to pass
    /// to `swift build --swift-sdks-path`. It also declares [`WATCH_TRIPLES`] when the watchOS
    /// SDK is installed. Rewritten only when its contents change, so that
    /// SwiftPM's incremental state survives. SwiftPM makes static libraries with `archiver`,
    /// which it calls as `ar`: a build that makes none can do without.
    pub fn write_swift_sdk(
        &self,
        directory: &Path,
        triple: &str,
        archiver: Option<&Path>,
    ) -> Result<PathBuf> {
        let bundle = directory.join("darwin.artifactbundle");
        std::fs::create_dir_all(&bundle)?;
        let path = |p: &Path| p.to_string_lossy().into_owned();

        let info = json!({
            "schemaVersion": "1.0",
            "artifacts": {
                "darwin": { "type": "swiftSDK", "version": "1", "variants": [{ "path": "." }] }
            }
        });
        let target = |sdk: &Self, toolset: &str| {
            json!({
                "sdkRootPath": path(&sdk.sdk_dir),
                "swiftResourcesPath": path(&sdk.swift_resources()),
                "includeSearchPaths": [],
                "librarySearchPaths": [],
                "toolsetPaths": [toolset]
            })
        };
        let mut triples = serde_json::Map::new();
        triples.insert(triple.to_owned(), target(self, "toolset.json"));
        let mut files = vec![("toolset.json", self.toolset(archiver))];
        // One that can't be read stops the build of a watch app, not that of the others.
        if let Ok(Some(watch)) = self.watch() {
            for triple in WATCH_TRIPLES {
                triples.insert(triple.to_owned(), target(&watch, "toolset-watchos.json"));
            }
            files.push(("toolset-watchos.json", watch.toolset(archiver)));
        }
        files.push(("info.json", info));
        files.push((
            "swift-sdk.json",
            json!({ "schemaVersion": "4.0", "targetTriples": triples }),
        ));
        for (name, value) in files {
            write_if_changed(
                &bundle.join(name),
                serde_json::to_string_pretty(&value)?.as_bytes(),
            )?;
        }
        Ok(directory.to_owned())
    }

    /// The tools and flags SwiftPM builds with for this platform.
    fn toolset(&self, archiver: Option<&Path>) -> serde_json::Value {
        let path = |p: &Path| p.to_string_lossy().into_owned();
        let bin = self.toolset_bin();
        let exe = std::env::consts::EXE_SUFFIX;
        let mut options = self.swift_flags();
        options.extend([
            // Link with the SDK's ld64.lld, as Swift Build's ALTERNATE_LINKER_PATH does.
            "-use-ld=lld".into(),
            "-Xclang-linker".into(),
            format!("--ld-path={}", path(&bin.join(format!("ld64.lld{exe}")))),
            // With swiftc as the linker driver, clang only reads the SDK version
            // (LC_BUILD_VERSION.sdk) from -isysroot, not --sysroot.
            "-Xclang-linker".into(),
            "-isysroot".into(),
            "-Xclang-linker".into(),
            path(&self.sdk_dir),
        ]);
        json!({
            "schemaVersion": "1.0",
            "rootPath": path(&bin),
            "swiftCompiler": { "extraCLIOptions": options },
            "librarian": { "path": archiver.map_or_else(|| "llvm-lib".to_owned(), path) }
        })
    }
}

pub fn write_if_changed(path: &Path, contents: &[u8]) -> Result<()> {
    if std::fs::read(path).ok().as_deref() == Some(contents) {
        return Ok(());
    }
    std::fs::write(path, contents).with_context(|| format!("Could not write {}", path.display()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal Darwin SDK layout with the metadata files the build reads.
    pub fn fake_sdk(root: &Path) -> DarwinSdk {
        let bundle = root.join("darwin.xtoolsdk");
        let platform = bundle.join("Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform");
        let sdk = platform.join("Developer/SDKs/iPhoneOS.sdk");
        std::fs::create_dir_all(sdk.join("System/Library/CoreServices")).unwrap();
        let write = |path: PathBuf, value: plist::Value| value.to_file_xml(path).unwrap();
        let mut family = plist::Dictionary::new();
        family.insert("Identifier".into(), "1".into());
        let mut pad = plist::Dictionary::new();
        pad.insert("Identifier".into(), "2".into());
        let mut iphoneos = plist::Dictionary::new();
        iphoneos.insert(
            "DeviceFamilies".into(),
            plist::Value::Array(vec![family.into(), pad.into()]),
        );
        let mut targets = plist::Dictionary::new();
        targets.insert("iphoneos".into(), iphoneos.into());
        let mut settings = plist::Dictionary::new();
        settings.insert("CanonicalName".into(), "iphoneos27.3".into());
        settings.insert("SupportedTargets".into(), targets.into());
        write(sdk.join("SDKSettings.plist"), settings.into());
        let mut version = plist::Dictionary::new();
        version.insert("ProductBuildVersion".into(), "24C60".into());
        write(
            sdk.join("System/Library/CoreServices/SystemVersion.plist"),
            version.clone().into(),
        );
        write(platform.join("version.plist"), version.into());
        let mut additional = plist::Dictionary::new();
        for (k, v) in [
            ("DTXcodeBuild", "$(XCODE_PRODUCT_BUILD_VERSION)"),
            ("DTPlatformVersion", "27.3"),
            ("DTCompiler", "$(GCC_VERSION)"),
            ("DTSDKName", "$(SDK_NAME)"),
            ("BuildMachineOSBuild", "$(MAC_OS_X_PRODUCT_BUILD_VERSION)"),
            ("DTPlatformName", "iphoneos"),
            ("DTXcode", "$(XCODE_VERSION_ACTUAL)"),
            ("DTPlatformBuild", "$(PLATFORM_PRODUCT_BUILD_VERSION)"),
            ("DTSDKBuild", "$(SDK_PRODUCT_BUILD_VERSION)"),
            ("MinimumOSVersion", "$($(DEPLOYMENT_TARGET_SETTING_NAME))"),
        ] {
            additional.insert(k.into(), v.into());
        }
        additional.insert(
            "CFBundleSupportedPlatforms".into(),
            plist::Value::Array(vec!["iPhoneOS".into()]),
        );
        let mut info = plist::Dictionary::new();
        info.insert("AdditionalInfo".into(), additional.into());
        write(platform.join("Info.plist"), info.into());
        DarwinSdk::load(bundle).unwrap()
    }

    /// Adds watchOS to a [`fake_sdk`], with the values of Xcode 27.3.
    pub fn add_fake_watch(sdk: &DarwinSdk) -> DarwinSdk {
        let platform = sdk.developer_dir.join("Platforms/WatchOS.platform");
        let root = platform.join("Developer/SDKs/WatchOS.sdk");
        std::fs::create_dir_all(root.join("System/Library/CoreServices")).unwrap();
        let write = |path: PathBuf, xml: &str| {
            std::fs::write(path, format!("<plist version=\"1.0\">{xml}</plist>")).unwrap();
        };
        write(
            root.join("SDKSettings.plist"),
            "<dict><key>CanonicalName</key><string>watchos27.3</string>
            <key>Version</key><string>27.3</string>
            <key>SupportedTargets</key><dict><key>watchos</key><dict>
            <key>MinimumDeploymentTarget</key><string>9.0</string>
            <key>DeviceFamilies</key><array><dict><key>Identifier</key><string>4</string></dict></array>
            </dict></dict></dict>",
        );
        write(
            root.join("System/Library/CoreServices/SystemVersion.plist"),
            "<dict><key>ProductBuildVersion</key><string>24S70</string></dict>",
        );
        write(
            platform.join("Info.plist"),
            "<dict><key>AdditionalInfo</key><dict>
            <key>CFBundleSupportedPlatforms</key><array><string>WatchOS</string></array>
            <key>DTPlatformName</key><string>watchos</string>
            <key>DTSDKName</key><string>$(SDK_NAME)</string>
            <key>MinimumOSVersion</key><string>$($(DEPLOYMENT_TARGET_SETTING_NAME))</string>
            </dict></dict>",
        );
        sdk.watch().unwrap().unwrap()
    }

    #[test]
    fn finds_the_watchos_sdk_beside_the_ios_one() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = fake_sdk(dir.path());
        assert!(sdk.watch().unwrap().is_none());
        let error = sdk.required_watch().unwrap_err().to_string();
        assert!(error.contains("compote sdk install"), "{error}");
        let watch = add_fake_watch(&sdk);
        assert_eq!(watch.canonical_name, "watchos27.3");
        assert_eq!(watch.version.as_deref(), Some("27.3"));
        assert_eq!(watch.sdk_build, "24S70");
        assert_eq!(watch.device_families, vec![4]);
        assert_eq!(watch.minimum_deployment_target.as_deref(), Some("9.0"));
        assert!(watch.sdk_dir.ends_with("WatchOS.sdk"));
        std::fs::remove_file(watch.sdk_dir.join("SDKSettings.plist")).unwrap();
        assert!(sdk.watch().is_err());
    }

    #[test]
    fn the_swift_sdk_declares_the_watch_targets() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = fake_sdk(dir.path());
        let out = dir.path().join("sdks");
        let bundle = out.join("darwin.artifactbundle");
        let read = |name: &str| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(bundle.join(name)).unwrap()).unwrap()
        };
        let declared = || -> Vec<String> {
            let sdk = read("swift-sdk.json");
            let triples = sdk["targetTriples"].as_object().unwrap();
            triples.keys().cloned().collect()
        };
        sdk.write_swift_sdk(&out, "arm64-apple-ios", None).unwrap();
        assert_eq!(declared(), ["arm64-apple-ios"]);

        let watch = add_fake_watch(&sdk);
        sdk.write_swift_sdk(&out, "arm64-apple-ios", None).unwrap();
        let mut triples = declared();
        triples.sort();
        assert_eq!(
            triples,
            [
                "arm64-apple-ios",
                "arm64-apple-watchos",
                "arm64_32-apple-watchos"
            ]
        );
        let targets = &read("swift-sdk.json")["targetTriples"];
        let ends_with = |value: &serde_json::Value, end: &str| {
            assert!(value.as_str().unwrap().ends_with(end), "{value}");
        };
        ends_with(&targets["arm64-apple-ios"]["sdkRootPath"], "iPhoneOS.sdk");
        for triple in ["arm64_32-apple-watchos", "arm64-apple-watchos"] {
            ends_with(&targets[triple]["sdkRootPath"], "WatchOS.sdk");
            // Its own -isysroot, which gives the binary's SDK version.
            let toolset = targets[triple]["toolsetPaths"][0].as_str().unwrap();
            let options = read(toolset)["swiftCompiler"]["extraCLIOptions"].clone();
            let sysroot = watch.sdk_dir.to_string_lossy().into_owned();
            assert!(options.as_array().unwrap().contains(&sysroot.into()));
        }

        // A watchOS SDK that can't be read is no concern of an iOS app.
        std::fs::remove_file(watch.sdk_dir.join("SDKSettings.plist")).unwrap();
        sdk.write_swift_sdk(&out, "arm64-apple-ios", None).unwrap();
        assert_eq!(declared(), ["arm64-apple-ios"]);
    }

    #[test]
    fn loads_sdk_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = fake_sdk(dir.path());
        assert_eq!(sdk.canonical_name, "iphoneos27.3");
        assert_eq!(sdk.sdk_build, "24C60");
        assert_eq!(sdk.device_families, vec![1, 2]);
        assert!(sdk.additional_info.contains_key("DTSDKName"));
    }

    #[test]
    fn writes_swift_sdk_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = fake_sdk(dir.path());
        let out = sdk
            .write_swift_sdk(&dir.path().join("sdks"), "arm64-apple-ios", None)
            .unwrap();
        let bundle = out.join("darwin.artifactbundle");
        let swift_sdk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(bundle.join("swift-sdk.json")).unwrap()).unwrap();
        let triple = &swift_sdk["targetTriples"]["arm64-apple-ios"];
        assert!(
            triple["sdkRootPath"]
                .as_str()
                .unwrap()
                .ends_with("iPhoneOS.sdk")
        );
        let toolset = std::fs::read_to_string(bundle.join("toolset.json")).unwrap();
        assert!(toolset.contains(&format!("ld64.lld{}", std::env::consts::EXE_SUFFIX)));
        assert!(toolset.contains("-isysroot"));
        // No OpenAppleMacrosServer in the toolset: no plugin path.
        assert!(!toolset.contains("-external-plugin-path"));

        let bin = sdk.toolset_bin();
        std::fs::create_dir_all(&bin).unwrap();
        let server = format!("OpenAppleMacrosServer{}", std::env::consts::EXE_SUFFIX);
        std::fs::write(bin.join(&server), b"").unwrap();
        sdk.write_swift_sdk(&dir.path().join("sdks"), "arm64-apple-ios", None)
            .unwrap();
        let toolset = std::fs::read_to_string(bundle.join("toolset.json")).unwrap();
        assert!(toolset.contains("-external-plugin-path"));
        assert!(toolset.contains(&server));
    }
}
