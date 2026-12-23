//! Which paths of Xcode.app the SDK keeps: those of the Swift implementation's slim SDK
//! (`SDKEntry.wanted` and `SDKBuilder.isWanted`), plus the watchOS SDK and the version files
//! `compote sdk status` and the build read.

/// How much of Xcode an SDK keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    /// Only what this version of compote builds with.
    Slim,
    /// The whole of Contents/Developer, so that a later version of compote, which may need more
    /// of it, can update the SDK in place.
    Full,
}

/// A level of the tree of wanted paths: an empty `names` matches any name, and an entry
/// without children keeps everything below it.
struct Entry {
    names: Vec<&'static str>,
    children: Vec<Entry>,
}

impl Entry {
    fn matches(&self, path: &[&str]) -> bool {
        let Some((first, rest)) = path.split_first() else {
            return true;
        };
        if !self.names.is_empty() && !self.names.contains(first) {
            return false;
        }
        self.children.is_empty() || self.children.iter().any(|child| child.matches(rest))
    }
}

/// `E("a/b/c", children)`: a chain of single names ending in `children`.
fn e(path: &'static str, children: Vec<Entry>) -> Entry {
    let mut parts = path.split('/').rev();
    let last = Entry {
        names: vec![parts.next().unwrap()],
        children,
    };
    parts.fold(last, |child, name| Entry {
        names: vec![name],
        children: vec![child],
    })
}

fn leaf(path: &'static str) -> Entry {
    e(path, Vec::new())
}

const SWIFT_LIB: [&str; 7] = [
    "Contents",
    "Developer",
    "Toolchains",
    "XcodeDefault.xctoolchain",
    "usr",
    "lib",
    "swift",
];

/// The Swift implementation's `expectedXcodeChildren`.
fn full_tree() -> Vec<Entry> {
    vec![
        leaf("Contents/Developer"),
        leaf("Contents/Info.plist"),
        leaf("Contents/version.plist"),
    ]
}

fn slim_tree() -> Vec<Entry> {
    let platform = |name: &'static str| {
        e(
            name,
            vec![
                leaf("Info.plist"),
                // Not kept by the Swift implementation; the build reads its ProductBuildVersion.
                leaf("version.plist"),
                e(
                    "Developer",
                    vec![
                        leaf("SDKs"),
                        e(
                            "Library",
                            vec![leaf("Frameworks"), leaf("PrivateFrameworks")],
                        ),
                        leaf("usr/lib"),
                    ],
                ),
            ],
        )
    };
    vec![
        e(
            "Contents/Developer",
            vec![
                e(
                    "Toolchains/XcodeDefault.xctoolchain/usr/lib",
                    vec![leaf("swift"), leaf("swift_static"), leaf("clang")],
                ),
                e(
                    "Platforms",
                    vec![
                        platform("iPhoneOS.platform"),
                        platform("MacOSX.platform"),
                        platform("iPhoneSimulator.platform"),
                        // Watch apps, which the Swift implementation does not build: what a
                        // build reads. The rest is for tests and for Xcode itself.
                        e(
                            "WatchOS.platform",
                            vec![
                                leaf("Info.plist"),
                                leaf("version.plist"),
                                leaf("Developer/SDKs"),
                            ],
                        ),
                    ],
                ),
            ],
        ),
        // Xcode's version, for `compote sdk status`.
        leaf("Contents/Info.plist"),
        leaf("Contents/version.plist"),
    ]
}

/// The path inside Xcode.app of an archive name (`./Xcode.app/Contents/...`), as components.
pub fn app_components(name: &str) -> Vec<&str> {
    let mut components: Vec<&str> = name.split('/').filter(|c| !c.is_empty()).collect();
    if components.first() == Some(&".") {
        components.remove(0);
    }
    if components.first().is_some_and(|c| c.ends_with(".app")) {
        components.remove(0);
    }
    components
}

/// Whether the SDK keeps this path, given as components inside Xcode.app.
pub struct Filter {
    flavor: Flavor,
    tree: Vec<Entry>,
}

impl Filter {
    pub fn new(flavor: Flavor) -> Self {
        let tree = match flavor {
            Flavor::Slim => slim_tree(),
            Flavor::Full => full_tree(),
        };
        Self { flavor, tree }
    }

    pub fn wants(&self, components: &[&str]) -> bool {
        if !self.tree.iter().any(|entry| entry.matches(components)) {
            return false;
        }
        // swift/<platform>/prebuilt-modules: modules Apple's compiler built from the SDK's
        // .swiftinterface files, which another compiler does not load. The Swift
        // implementation means to drop them too but tests the component after (index 9),
        // which no path of Xcode 27.3 has, so it keeps them: 1.29 GB in 9 platforms.
        if self.flavor == Flavor::Slim
            && components.len() > 8
            && components[8] == "prebuilt-modules"
            && components.starts_with(&SWIFT_LIB)
        {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wants(path: &str) -> bool {
        Filter::new(Flavor::Slim).wants(&app_components(path))
    }

    #[test]
    fn strips_the_app_prefix() {
        assert_eq!(
            app_components("./Xcode.app/Contents/Developer"),
            ["Contents", "Developer"]
        );
        assert_eq!(app_components("./Xcode-beta.app/Contents"), ["Contents"]);
        assert!(app_components(".").is_empty());
        assert!(app_components("./Xcode.app").is_empty());
    }

    #[test]
    fn keeps_what_the_swift_slim_sdk_keeps() {
        for path in [
            "./Xcode.app",
            "./Xcode.app/Contents",
            "./Xcode.app/Contents/Developer",
            "./Xcode.app/Contents/Developer/Platforms",
            "./Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform",
            "./Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/Info.plist",
            "./Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS.sdk/SDKSettings.plist",
            "./Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS27.3.sdk",
            "./Xcode.app/Contents/Developer/Platforms/MacOSX.platform/Developer/Library/Frameworks/XCTest.framework/XCTest",
            "./Xcode.app/Contents/Developer/Platforms/iPhoneSimulator.platform/Developer/Library/PrivateFrameworks/XCTestCore.framework",
            "./Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/Developer/usr/lib/libXCTestSwiftSupport.dylib",
            "./Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/iphoneos/libswiftCore.dylib",
            "./Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift_static/iphoneos/libswiftCore.a",
            "./Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/clang/17/lib/darwin/libclang_rt.ios.a",
            // Kept by compote only.
            "./Xcode.app/Contents/Developer/Platforms/WatchOS.platform",
            "./Xcode.app/Contents/Developer/Platforms/WatchOS.platform/Info.plist",
            "./Xcode.app/Contents/Developer/Platforms/WatchOS.platform/version.plist",
            "./Xcode.app/Contents/Developer/Platforms/WatchOS.platform/Developer/SDKs/WatchOS.sdk/SDKSettings.plist",
            "./Xcode.app/Contents/Developer/Platforms/WatchOS.platform/Developer/SDKs/WatchOS27.3.sdk",
            "./Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/watchos/libswiftCompatibility56.a",
            "./Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/clang/21/lib/darwin/libclang_rt.watchos.a",
            "./Xcode.app/Contents/Info.plist",
            "./Xcode.app/Contents/version.plist",
            "./Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/version.plist",
        ] {
            assert!(wants(path), "{path}");
        }
    }

    #[test]
    fn a_full_sdk_keeps_developer() {
        let full = Filter::new(Flavor::Full);
        for (path, kept) in [
            ("./Xcode.app/Contents", true),
            ("./Xcode.app/Contents/version.plist", true),
            ("./Xcode.app/Contents/Developer/usr/bin/xcodebuild", true),
            (
                "./Xcode.app/Contents/Developer/Platforms/WatchOS.platform/Info.plist",
                true,
            ),
            ("./Xcode.app/Contents/MacOS/Xcode", false),
            ("./Xcode.app/Contents/Frameworks", false),
        ] {
            assert_eq!(full.wants(&app_components(path)), kept, "{path}");
        }
    }

    #[test]
    fn drops_the_rest() {
        for path in [
            "./Xcode.app/Contents/Applications/Simulator.app",
            "./Xcode.app/Contents/MacOS/Xcode",
            "./Xcode.app/Contents/Frameworks/IDEKit.framework",
            "./Xcode.app/Contents/Developer/usr/bin/xcodebuild",
            "./Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/swift-frontend",
            "./Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/libLTO.dylib",
            "./Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/macosx/prebuilt-modules/27.3/Foundation.swiftmodule",
            // What tests of watch apps would need, and Xcode's own tools: 170 MB.
            "./Xcode.app/Contents/Developer/Platforms/WatchOS.platform/Developer/Library/Frameworks/XCTest.framework",
            "./Xcode.app/Contents/Developer/Platforms/WatchOS.platform/Developer/usr/lib/libXCTestSwiftSupport.dylib",
            "./Xcode.app/Contents/Developer/Platforms/WatchOS.platform/System/AssetRuntime",
            "./Xcode.app/Contents/Developer/Platforms/WatchSimulator.platform/Info.plist",
            "./Xcode.app/Contents/Developer/Platforms/AppleTVOS.platform/Info.plist",
            "./Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/Developer/Library/Xcode/Templates",
            "./Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/Developer/usr/bin/tool",
            "./Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/Library/Developer",
            "./Xcode.app/Contents/Resources/Xcode.icns",
        ] {
            assert!(!wants(path), "{path}");
        }
    }
}
