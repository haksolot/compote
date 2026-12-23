//! Compiler and linker flags of a target's build settings, as Swift Build's specifications
//! (Swift.xcspec, Clang.xcspec and Ld.xcspec of swiftlang/swift-build, Apache-2.0) map them.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use super::settings::Settings;
use crate::metal::compile::check_flags;

/// `SWIFT_UPCOMING_FEATURE_*`: the setting, the feature, whether Approachable Concurrency turns
/// it on, and whether Swift 6 has it already.
#[rustfmt::skip]
const FEATURES: &[(&str, &str, bool, bool)] = &[
    ("CONCISE_MAGIC_FILE", "ConciseMagicFile", false, true),
    ("FORWARD_TRAILING_CLOSURES", "ForwardTrailingClosures", false, true),
    ("DEPRECATE_APPLICATION_MAIN", "DeprecateApplicationMain", false, true),
    ("IMPORT_OBJC_FORWARD_DECLS", "ImportObjcForwardDeclarations", false, true),
    ("DISABLE_OUTWARD_ACTOR_ISOLATION", "DisableOutwardActorInference", true, true),
    ("ISOLATED_DEFAULT_VALUES", "IsolatedDefaultValues", false, true),
    ("GLOBAL_CONCURRENCY", "GlobalConcurrency", false, true),
    ("INFER_SENDABLE_FROM_CAPTURES", "InferSendableFromCaptures", true, true),
    ("IMPLICIT_OPEN_EXISTENTIALS", "ImplicitOpenExistentials", false, true),
    ("REGION_BASED_ISOLATION", "RegionBasedIsolation", false, true),
    ("DYNAMIC_ACTOR_ISOLATION", "DynamicActorIsolation", false, true),
    ("NONFROZEN_ENUM_EXHAUSTIVITY", "NonfrozenEnumExhaustivity", false, true),
    ("GLOBAL_ACTOR_ISOLATED_TYPES_USABILITY", "GlobalActorIsolatedTypesUsability", true, true),
    ("INTERNAL_IMPORTS_BY_DEFAULT", "InternalImportsByDefault", false, false),
    ("MEMBER_IMPORT_VISIBILITY", "MemberImportVisibility", false, false),
    ("EXISTENTIAL_ANY", "ExistentialAny", false, false),
    ("INFER_ISOLATED_CONFORMANCES", "InferIsolatedConformances", true, false),
    ("NONISOLATED_NONSENDING_BY_DEFAULT", "NonisolatedNonsendingByDefault", true, false),
];

/// `SWIFT_VERSION` as swiftc takes it: `5.0` is `5`, `4.2` stays.
fn swift_version(settings: &Settings) -> String {
    let version = settings.string("SWIFT_VERSION");
    match version.trim_end_matches(".0") {
        "" => "5".to_owned(),
        version => version.to_owned(),
    }
}

pub fn swift(settings: &Settings) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let version = swift_version(settings);
    out.extend(["-swift-version".into(), version.clone()]);
    out.push(settings.string("SWIFT_OPTIMIZATION_LEVEL"));
    if settings.string("SWIFT_COMPILATION_MODE") == "wholemodule"
        || settings.bool("SWIFT_WHOLE_MODULE_OPTIMIZATION")
    {
        out.push("-whole-module-optimization".into());
    } else {
        out.push("-incremental".into());
        out.push("-enable-batch-mode".into());
    }
    if settings.get("GCC_GENERATE_DEBUGGING_SYMBOLS").as_deref() != Some("NO") {
        out.push("-g".into());
    }
    if settings.bool("ENABLE_TESTABILITY") || settings.bool("SWIFT_ENABLE_TESTABILITY") {
        out.push("-enable-testing".into());
    }
    for name in settings.list("SWIFT_ACTIVE_COMPILATION_CONDITIONS") {
        out.push(format!("-D{name}"));
    }
    let six = version.starts_with('6');
    let approachable = settings.bool("SWIFT_APPROACHABLE_CONCURRENCY");
    for (setting, feature, by_approachable, in_six) in FEATURES {
        if *in_six && six {
            continue;
        }
        let on = match settings.get(&format!("SWIFT_UPCOMING_FEATURE_{setting}")) {
            Some(value) => super::settings::is_yes(&value),
            None => *by_approachable && approachable,
        };
        if on {
            out.extend(["-enable-upcoming-feature".into(), (*feature).into()]);
        }
    }
    let concurrency = settings.string("SWIFT_STRICT_CONCURRENCY");
    if !six && matches!(concurrency.as_str(), "targeted" | "complete") {
        out.push(format!("-strict-concurrency={concurrency}"));
    }
    if settings.string("SWIFT_DEFAULT_ACTOR_ISOLATION") == "MainActor" {
        out.push("-default-isolation=MainActor".into());
    }
    if settings.bool("SWIFT_STRICT_MEMORY_SAFETY") {
        out.push("-strict-memory-safety".into());
    }
    if settings.bool("SWIFT_ENABLE_BARE_SLASH_REGEX") && !six {
        out.push("-enable-bare-slash-regex".into());
    }
    match settings.string("SWIFT_OBJC_INTEROP_MODE").as_str() {
        "objcxx" => out.push("-cxx-interoperability-mode=default".into()),
        "" | "objc" => {}
        other => out.push(format!("-cxx-interoperability-mode={other}")),
    }
    if settings.bool("SWIFT_SUPPRESS_WARNINGS") {
        out.push("-suppress-warnings".into());
    } else if settings.bool("SWIFT_TREAT_WARNINGS_AS_ERRORS") {
        out.push("-warnings-as-errors".into());
    }
    if settings.bool("SWIFT_ENABLE_LIBRARY_EVOLUTION")
        || settings.bool("BUILD_LIBRARY_FOR_DISTRIBUTION")
    {
        out.push("-enable-library-evolution".into());
    }
    if settings.bool("APPLICATION_EXTENSION_API_ONLY") {
        out.push("-application-extension".into());
    }
    for path in paths(settings, "SWIFT_INCLUDE_PATHS") {
        out.extend(["-I".into(), path]);
    }
    for path in paths(settings, "FRAMEWORK_SEARCH_PATHS") {
        out.extend(["-F".into(), path]);
    }
    // What the bridging header and Objective-C modules are read with.
    for flag in header_paths(settings)
        .into_iter()
        .chain(definitions(settings))
    {
        out.extend(["-Xcc".into(), flag]);
    }
    let header = settings.string("SWIFT_OBJC_BRIDGING_HEADER");
    if !header.is_empty() {
        out.extend(["-import-objc-header".into(), from_root(settings, &header)]);
    }
    out.extend(settings.list("OTHER_SWIFT_FLAGS"));
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    C,
    ObjC,
    Cpp,
    ObjCpp,
    Assembly,
}

impl Language {
    pub fn of(file_type: &str) -> Option<Self> {
        Some(match file_type {
            "sourcecode.c.c" => Self::C,
            "sourcecode.c.objc" => Self::ObjC,
            "sourcecode.cpp.cpp" => Self::Cpp,
            "sourcecode.cpp.objcpp" => Self::ObjCpp,
            "sourcecode.asm" => Self::Assembly,
            _ => return None,
        })
    }

    pub fn is_cpp(self) -> bool {
        matches!(self, Self::Cpp | Self::ObjCpp)
    }

    fn name(self) -> &'static str {
        match self {
            Self::C => "c",
            Self::ObjC => "objective-c",
            Self::Cpp => "c++",
            Self::ObjCpp => "objective-c++",
            Self::Assembly => "assembler-with-cpp",
        }
    }
}

fn definitions(settings: &Settings) -> Vec<String> {
    settings
        .list("GCC_PREPROCESSOR_DEFINITIONS")
        .into_iter()
        .chain(settings.list("GCC_PREPROCESSOR_DEFINITIONS_NOT_USED_IN_PRECOMPS"))
        .map(|d| format!("-D{d}"))
        .collect()
}

pub fn clang(settings: &Settings, language: Language) -> Vec<String> {
    let mut out: Vec<String> = vec!["-x".into(), language.name().into()];
    let set = |name: &str| {
        let value = settings.string(name);
        (!value.is_empty() && value != "compiler-default").then_some(value)
    };
    let not_no = |name: &str| settings.get(name).as_deref() != Some("NO");
    out.push(format!("-O{}", settings.string("GCC_OPTIMIZATION_LEVEL")));
    if not_no("GCC_GENERATE_DEBUGGING_SYMBOLS") {
        out.push("-g".into());
    }
    out.extend(definitions(settings));
    out.extend(header_paths(settings));
    for path in paths(settings, "FRAMEWORK_SEARCH_PATHS") {
        out.push(format!("-F{path}"));
    }
    if language == Language::Assembly {
        out.extend(settings.list("OTHER_CFLAGS"));
        return out;
    }
    let standard = if language.is_cpp() {
        set("CLANG_CXX_LANGUAGE_STANDARD")
    } else {
        set("GCC_C_LANGUAGE_STANDARD")
    };
    if let Some(standard) = standard {
        // "c++0x" and "gnu++0x" are Xcode's names of the 2011 standard, which clang takes too.
        out.push(format!("-std={standard}"));
    }
    if settings.bool("CLANG_ENABLE_MODULES") {
        out.push("-fmodules".into());
        if language.is_cpp() {
            out.push("-fcxx-modules".into());
        }
    }
    if matches!(language, Language::ObjC | Language::ObjCpp) {
        if settings.bool("CLANG_ENABLE_OBJC_ARC") {
            out.push("-fobjc-arc".into());
        }
        if settings.bool("CLANG_ENABLE_OBJC_WEAK") {
            out.push("-fobjc-weak".into());
        }
        if settings.bool("ENABLE_STRICT_OBJC_MSGSEND") {
            out.push("-DOBJC_OLD_DISPATCH_PROTOTYPES=0".into());
        }
    }
    if settings.get("ENABLE_NS_ASSERTIONS").as_deref() == Some("NO") {
        out.push("-DNS_BLOCK_ASSERTIONS=1".into());
    }
    if settings.bool("GCC_NO_COMMON_BLOCKS") {
        out.push("-fno-common".into());
    }
    if settings.bool("GCC_SYMBOLS_PRIVATE_EXTERN") {
        out.push("-fvisibility=hidden".into());
    }
    if settings.bool("GCC_INLINES_ARE_PRIVATE_EXTERN") && language.is_cpp() {
        out.push("-fvisibility-inlines-hidden".into());
    }
    if language.is_cpp() {
        for (setting, flag) in [
            ("GCC_ENABLE_CPP_EXCEPTIONS", "-fno-exceptions"),
            ("GCC_ENABLE_CPP_RTTI", "-fno-rtti"),
        ] {
            if !not_no(setting) {
                out.push(flag.into());
            }
        }
    }
    if settings.bool("GCC_WARN_INHIBIT_ALL_WARNINGS") {
        out.push("-w".into());
    } else if settings.bool("GCC_TREAT_WARNINGS_AS_ERRORS") {
        out.push("-Werror".into());
    }
    if settings.bool("APPLICATION_EXTENSION_API_ONLY") {
        out.push("-fapplication-extension".into());
    }
    if let Some(header) = set("GCC_PREFIX_HEADER") {
        out.extend(["-include".into(), from_root(settings, &header)]);
    }
    let c = settings.list("OTHER_CFLAGS");
    match settings.get("OTHER_CPLUSPLUSFLAGS") {
        Some(_) if language.is_cpp() => out.extend(settings.list("OTHER_CPLUSPLUSFLAGS")),
        _ => out.extend(c),
    }
    out.extend(settings.list("WARNING_CFLAGS"));
    out
}

/// The flags of the link that come from the settings; its inputs are the caller's.
pub fn link(settings: &Settings) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for path in paths(settings, "LIBRARY_SEARCH_PATHS") {
        out.push(format!("-L{path}"));
    }
    for path in paths(settings, "FRAMEWORK_SEARCH_PATHS") {
        out.push(format!("-F{path}"));
    }
    for path in settings.list("LD_RUNPATH_SEARCH_PATHS") {
        out.extend(["-Xlinker".into(), "-rpath".into(), "-Xlinker".into(), path]);
    }
    if settings.get("DEAD_CODE_STRIPPING").as_deref() != Some("NO") {
        out.extend(["-Xlinker".into(), "-dead_strip".into()]);
    }
    if settings.bool("APPLICATION_EXTENSION_API_ONLY") {
        out.push("-fapplication-extension".into());
    }
    out.extend(settings.list("OTHER_LDFLAGS"));
    out
}

/// `-std=` of MTL_LANGUAGE_REVISION; none is the deployment target's.
fn metal_language(settings: &Settings) -> Result<Option<String>> {
    let revision = settings.string("MTL_LANGUAGE_REVISION");
    Ok(match revision.as_str() {
        "" | "UseDeploymentTarget" => None,
        "iOSMetal10" => Some("-std=ios-metal1.0".to_owned()),
        _ => {
            let digits = revision
                .strip_prefix("Metal")
                .unwrap_or_default()
                .as_bytes();
            let &[major, minor] = digits else {
                bail!("MTL_LANGUAGE_REVISION is '{revision}', which is not a version of Metal");
            };
            if !major.is_ascii_digit() || !minor.is_ascii_digit() {
                bail!("MTL_LANGUAGE_REVISION is '{revision}', which is not a version of Metal");
            }
            // Before 3.0 each platform had a language of its own.
            let dialect = if major < b'3' { "ios-" } else { "" };
            Some(format!(
                "-std={dialect}metal{}.{}",
                char::from(major),
                char::from(minor)
            ))
        }
    })
}

/// The Metal compiler's, as MetalCompiler.xcspec maps them.
pub fn metal(settings: &Settings) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    match settings.string("MTL_ENABLE_DEBUG_INFO").as_str() {
        "INCLUDE_SOURCE" => out.extend(["-gline-tables-only".into(), "-frecord-sources".into()]),
        value if super::settings::is_yes(value) => out.push("-gline-tables-only".into()),
        _ => {}
    }
    for path in paths(settings, "MTL_HEADER_SEARCH_PATHS") {
        out.push(format!("-I{path}"));
    }
    for definition in settings.list("MTL_PREPROCESSOR_DEFINITIONS") {
        out.push(format!("-D{definition}"));
    }
    if settings.bool("MTL_TREAT_WARNINGS_AS_ERRORS") {
        out.push("-Werror".into());
    }
    if settings.bool("MTL_IGNORE_WARNINGS") {
        out.push("-w".into());
    }
    let precise = settings.get("MTL_FAST_MATH").as_deref() == Some("NO");
    for (setting, flag, derived) in [
        ("MTL_MATH_MODE", "-fmetal-math-mode", ["fast", "safe"]),
        (
            "MTL_MATH_FP32_FUNCTIONS",
            "-fmetal-math-fp32-functions",
            ["fast", "precise"],
        ),
    ] {
        let value = settings.string(setting);
        match value.as_str() {
            "UseLanguageDefault" => {}
            "" => out.push(format!("{flag}={}", derived[usize::from(precise)])),
            "FAST" | "RELAXED" | "SAFE" | "PRECISE" => {
                out.push(format!("{flag}={}", value.to_lowercase()));
            }
            _ => bail!("{setting} is '{value}', which Xcode does not have"),
        }
    }
    match settings.string("MTL_ENABLE_MODULES").as_str() {
        "YES" => out.push("-fmodules=all".into()),
        "NO" => out.push("-fmodules=none".into()),
        _ => {}
    }
    out.extend(metal_language(settings)?);
    if settings.string("MTL_OPTIMIZATION_LEVEL") == "s" {
        out.push("-Os".into());
    }
    let own = settings.list("MTL_COMPILER_FLAGS");
    check_flags("MTL_COMPILER_FLAGS", &own)?;
    out.extend(own);
    Ok(out)
}

/// The Metal linker's, as MetalLinker.xcspec maps them.
pub fn metal_link(settings: &Settings) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    if settings.string("MTL_ENABLE_DEBUG_INFO") == "INCLUDE_SOURCE" {
        out.push("-frecord-sources".into());
    }
    out.extend(metal_language(settings)?);
    let own = settings.list("MTLLINKER_FLAGS");
    check_flags("MTLLINKER_FLAGS", &own)?;
    out.extend(own);
    Ok(out)
}

fn header_paths(settings: &Settings) -> Vec<String> {
    let mut out = Vec::new();
    for (setting, flag) in [
        ("USER_HEADER_SEARCH_PATHS", "-iquote"),
        ("HEADER_SEARCH_PATHS", "-I"),
        ("SYSTEM_HEADER_SEARCH_PATHS", "-isystem"),
    ] {
        for path in paths(settings, setting) {
            out.push(format!("{flag}{path}"));
        }
    }
    out
}

/// A search path setting, absolute, with the directories below for `dir/**`.
fn paths(settings: &Settings, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for item in settings.list(name) {
        match item.strip_suffix("/**") {
            Some(parent) => below(Path::new(&from_root(settings, parent)), 0, &mut out),
            None => out.push(from_root(settings, &item)),
        }
    }
    out
}

fn below(directory: &Path, depth: usize, out: &mut Vec<String>) {
    out.push(directory.to_string_lossy().into_owned());
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.is_dir() && !p.file_name().is_some_and(excluded))
        .collect();
    children.sort();
    for child in children {
        if depth < 32 {
            below(&child, depth + 1, out);
        }
    }
}

/// Directories Xcode leaves out of a recursive search path
/// (EXCLUDED_RECURSIVE_SEARCH_PATH_SUBDIRECTORIES).
fn excluded(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    name.starts_with('.')
        || [
            ".nib",
            ".lproj",
            ".framework",
            ".xcode",
            ".xcodeproj",
            ".pbproj",
            ".pbxproj",
        ]
        .iter()
        .any(|s| name.ends_with(s))
}

pub fn from_root(settings: &Settings, path: &str) -> String {
    let joined = Path::new(&settings.string("SRCROOT")).join(path);
    joined.to_string_lossy().into_owned()
}

/// Settings of the tools' families that this module, or the rest of the build, reads.
const READ: &[&str] = &[
    "APPLICATION_EXTENSION_API_ONLY",
    "BUILD_LIBRARY_FOR_DISTRIBUTION",
    "CLANG_CXX_LANGUAGE_STANDARD",
    "CLANG_ENABLE_MODULES",
    "CLANG_ENABLE_OBJC_ARC",
    "CLANG_ENABLE_OBJC_WEAK",
    "ENABLE_NS_ASSERTIONS",
    "ENABLE_STRICT_OBJC_MSGSEND",
    "ENABLE_TESTABILITY",
    "GCC_C_LANGUAGE_STANDARD",
    "GCC_ENABLE_CPP_EXCEPTIONS",
    "GCC_ENABLE_CPP_RTTI",
    "GCC_GENERATE_DEBUGGING_SYMBOLS",
    "GCC_INLINES_ARE_PRIVATE_EXTERN",
    "GCC_NO_COMMON_BLOCKS",
    "GCC_OPTIMIZATION_LEVEL",
    "GCC_PREFIX_HEADER",
    "GCC_PREPROCESSOR_DEFINITIONS",
    "GCC_PREPROCESSOR_DEFINITIONS_NOT_USED_IN_PRECOMPS",
    "GCC_SYMBOLS_PRIVATE_EXTERN",
    "GCC_TREAT_WARNINGS_AS_ERRORS",
    "LD_DYLIB_INSTALL_NAME",
    "LD_RUNPATH_SEARCH_PATHS",
    "MTL_COMPILER_FLAGS",
    "MTL_ENABLE_DEBUG_INFO",
    "MTL_ENABLE_INDEX_STORE",
    "MTL_ENABLE_MODULES",
    "MTL_FAST_MATH",
    "MTL_HEADER_SEARCH_PATHS",
    "MTL_IGNORE_WARNINGS",
    "MTL_LANGUAGE_REVISION",
    "MTL_MATH_FP32_FUNCTIONS",
    "MTL_MATH_MODE",
    "MTL_OPTIMIZATION_LEVEL",
    "MTL_PREPROCESSOR_DEFINITIONS",
    "MTL_TREAT_WARNINGS_AS_ERRORS",
    "SWIFT_ACTIVE_COMPILATION_CONDITIONS",
    "SWIFT_APPROACHABLE_CONCURRENCY",
    "SWIFT_COMPILATION_MODE",
    "SWIFT_DEFAULT_ACTOR_ISOLATION",
    "SWIFT_ENABLE_BARE_SLASH_REGEX",
    "SWIFT_ENABLE_LIBRARY_EVOLUTION",
    "SWIFT_ENABLE_TESTABILITY",
    "SWIFT_INCLUDE_PATHS",
    "SWIFT_OBJC_BRIDGING_HEADER",
    "SWIFT_OBJC_INTERFACE_HEADER_NAME",
    "SWIFT_OBJC_INTEROP_MODE",
    "SWIFT_OPTIMIZATION_LEVEL",
    "SWIFT_STRICT_CONCURRENCY",
    "SWIFT_STRICT_MEMORY_SAFETY",
    "SWIFT_SUPPRESS_WARNINGS",
    "SWIFT_TREAT_WARNINGS_AS_ERRORS",
    "SWIFT_VERSION",
    "SWIFT_WHOLE_MODULE_OPTIMIZATION",
    // No effect on what the app does: warnings aside, how fast or how strictly Xcode builds.
    "CLANG_CXX_LIBRARY",
    "CLANG_ENABLE_MODULE_VERIFIER",
    "CLANG_USE_OPTIMIZATION_PROFILE",
    "ENABLE_BITCODE",
    "ENABLE_DEBUG_DYLIB",
    "ENABLE_HARDENED_RUNTIME",
    "ENABLE_MODULE_VERIFIER",
    "ENABLE_ON_DEMAND_RESOURCES",
    "ENABLE_PREVIEWS",
    "ENABLE_USER_SCRIPT_SANDBOXING",
    "GCC_DYNAMIC_NO_PIC",
    "SWIFT_EMIT_LOC_STRINGS",
    "SWIFT_ENABLE_EXPLICIT_MODULES",
    "SWIFT_ENABLE_INCREMENTAL_COMPILATION",
    "SWIFT_INSTALL_OBJC_HEADER",
    "SWIFT_PRECOMPILE_BRIDGING_HEADER",
];

/// Settings of the compilers and the linker the project sets and compote gives no effect to.
pub fn ignored(settings: &Settings) -> Vec<String> {
    const FAMILIES: &[&str] = &[
        "CLANG_",
        "ENABLE_",
        "GCC_",
        "LD_",
        "LLVM_",
        "MTL_",
        "SWIFT_",
        "BUILD_LIBRARY_",
        "EXPORTED_",
        "UNEXPORTED_",
        "ORDER_FILE",
        "PRELINK_",
        "GENERATE_MASTER_",
        "MERGE",
    ];
    const HARMLESS: &[&str] = &[
        "CLANG_ANALYZER_",
        "CLANG_WARN_",
        "CLANG_STATIC_ANALYZER_",
        "CLANG_TIDY_",
        "GCC_WARN_",
        "ENABLE_APP_SANDBOX",
        "ENABLE_USER_SELECTED_FILES",
    ];
    let mut out: Vec<String> = settings
        .assigned()
        .filter(|name| FAMILIES.iter().any(|f| name.starts_with(f)))
        .filter(|name| !HARMLESS.iter().any(|f| name.starts_with(f)) && !READ.contains(name))
        .filter(|name| {
            let feature = name.strip_prefix("SWIFT_UPCOMING_FEATURE_");
            feature.is_none_or(|n| !FEATURES.iter().any(|(s, ..)| *s == n))
        })
        // Off is what compote does.
        .filter(|name| !matches!(settings.string(name).as_str(), "" | "NO"))
        .map(str::to_owned)
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::super::settings::Scope;
    use super::*;

    fn settings(assignments: &[(&str, &str)]) -> Settings {
        let mut s = Settings::new(Scope {
            sdk: "iphoneos27.3".into(),
            arch: "arm64".into(),
            configuration: "Debug".into(),
        });
        s.set("SRCROOT", "/p");
        s.set("SWIFT_OPTIMIZATION_LEVEL", "-O");
        s.set("GCC_OPTIMIZATION_LEVEL", "s");
        for (name, value) in assignments {
            s.assign(name, value);
        }
        s
    }

    fn has(flags: &[String], expected: &[&str]) -> bool {
        flags.windows(expected.len()).any(|w| w == expected)
    }

    #[test]
    fn swift_flags_follow_the_template_of_xcode_26() {
        let flags = swift(&settings(&[
            ("SWIFT_VERSION", "5.0"),
            ("SWIFT_OPTIMIZATION_LEVEL", "-Onone"),
            ("SWIFT_ACTIVE_COMPILATION_CONDITIONS", "DEBUG $(inherited)"),
            ("SWIFT_APPROACHABLE_CONCURRENCY", "YES"),
            ("SWIFT_UPCOMING_FEATURE_MEMBER_IMPORT_VISIBILITY", "YES"),
            ("SWIFT_DEFAULT_ACTOR_ISOLATION", "MainActor"),
        ]));
        assert!(has(&flags, &["-swift-version", "5"]), "{flags:?}");
        assert!(has(&flags, &["-Onone"]) && !has(&flags, &["-O"]));
        assert!(has(&flags, &["-DDEBUG"]));
        assert!(has(&flags, &["-default-isolation=MainActor"]));
        for feature in [
            "MemberImportVisibility",
            "InferIsolatedConformances",
            "DisableOutwardActorInference",
        ] {
            assert!(
                has(&flags, &["-enable-upcoming-feature", feature]),
                "{feature}"
            );
        }
        let six = swift(&settings(&[
            ("SWIFT_VERSION", "6.0"),
            ("SWIFT_APPROACHABLE_CONCURRENCY", "YES"),
        ]));
        assert!(has(&six, &["-swift-version", "6"]));
        assert!(!six.contains(&"DisableOutwardActorInference".to_owned()));
        assert!(six.contains(&"NonisolatedNonsendingByDefault".to_owned()));
    }

    #[test]
    fn clang_flags_differ_by_language() {
        let s = settings(&[
            ("CLANG_ENABLE_OBJC_ARC", "YES"),
            ("GCC_C_LANGUAGE_STANDARD", "gnu17"),
            ("CLANG_CXX_LANGUAGE_STANDARD", "gnu++20"),
            ("OTHER_CFLAGS", "-DC"),
            ("HEADER_SEARCH_PATHS", "include"),
        ]);
        let objc = clang(&s, Language::ObjC);
        assert!(has(&objc, &["-fobjc-arc"]) && has(&objc, &["-std=gnu17"]));
        assert!(has(&objc, &["-DC"]));
        assert!(
            objc.iter()
                .any(|f| f.starts_with("-I") && f.ends_with("include"))
        );
        let cpp = clang(&s, Language::Cpp);
        assert!(has(&cpp, &["-std=gnu++20"]) && !has(&cpp, &["-fobjc-arc"]));
    }

    #[test]
    fn metal_flags_are_those_of_swift_build() {
        let fast = ["-fmetal-math-mode=fast", "-fmetal-math-fp32-functions=fast"];
        assert_eq!(metal(&settings(&[])).unwrap(), fast);
        let s = settings(&[
            ("MTL_FAST_MATH", "NO"),
            ("MTL_ENABLE_DEBUG_INFO", "INCLUDE_SOURCE"),
            ("MTL_LANGUAGE_REVISION", "Metal24"),
            ("MTL_PREPROCESSOR_DEFINITIONS", "A=1 \"B=x y\""),
            ("MTL_HEADER_SEARCH_PATHS", "\"my headers\""),
        ]);
        let flags = metal(&s).unwrap();
        for expected in [
            "-fmetal-math-mode=safe",
            "-fmetal-math-fp32-functions=precise",
            "-gline-tables-only",
            "-frecord-sources",
            "-std=ios-metal2.4",
            "-DA=1",
            "-DB=x y",
        ] {
            assert!(has(&flags, &[expected]), "{expected} is not in {flags:?}");
        }
        let include = flags.iter().find(|f| f.starts_with("-I")).unwrap();
        assert!(include.ends_with("my headers"), "{include}");
        assert_eq!(
            metal_link(&s).unwrap(),
            ["-frecord-sources", "-std=ios-metal2.4"]
        );
        let relaxed = settings(&[
            ("MTL_MATH_MODE", "RELAXED"),
            ("MTL_MATH_FP32_FUNCTIONS", "UseLanguageDefault"),
            ("MTL_LANGUAGE_REVISION", "Metal32"),
        ]);
        assert_eq!(
            metal(&relaxed).unwrap(),
            ["-fmetal-math-mode=relaxed", "-std=metal3.2"]
        );
        for (name, value) in [
            ("MTL_LANGUAGE_REVISION", "Metal3/../x"),
            ("MTL_MATH_MODE", "x"),
            ("MTL_COMPILER_FLAGS", "-o ../../x"),
        ] {
            assert!(metal(&settings(&[(name, value)])).is_err(), "{name}");
        }
    }

    #[test]
    fn names_the_settings_without_effect() {
        let s = settings(&[
            ("SWIFT_VERSION", "5.0"),
            ("CLANG_WARN_UNREACHABLE_CODE", "YES"),
            ("LLVM_LTO", "YES"),
            ("SWIFT_LTO", "NO"),
            ("MY_SETTING", "x"),
        ]);
        assert_eq!(ignored(&s), ["LLVM_LTO"]);
    }
}
