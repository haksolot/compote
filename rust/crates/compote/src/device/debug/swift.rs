//! What lldb's Swift compiler needs for `expression` and `po`: the iOS SDK, which lldb only
//! finds by itself on a Mac, and the modules of that SDK as the app's build compiled them.
//!
//! lldb could compile these modules again, but not reuse the compiler's files by their names in
//! the module cache: those hold a hash of options that lldb has otherwise. That takes it
//! minutes, and the lldb of a toolchain with assertions stops on one in the standard library.
//! A module without the hash in a search directory is taken as it is.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::build::sdk::DarwinSdk;

/// In a module cache, the links to its modules without the hash in their names.
const MODULES: &str = "compote-lldb";

/// The lldb settings, to give before it opens `executable`, that compote built.
pub fn settings(sdk: &DarwinSdk, executable: Option<&Path>) -> Vec<String> {
    let mut settings = vec![set("target.sdk-path", &sdk.sdk_dir)];
    let mut paths = executable.map(project_modules).unwrap_or_default();
    let shared = compote_anisette::compote_cache_directory().map(|d| d.join("ModuleCache"));
    let caches = executable.map(package_caches).unwrap_or_default();
    let cache = caches.into_iter().chain(shared).find(|c| has_swift(c));
    if let Some(cache) = cache {
        // For the Clang modules, which lldb compiles once with options of its own.
        settings.push(set("symbols.clang-modules-cache-path", &cache));
        match link_modules(&cache) {
            Ok(modules) => paths.push(modules),
            Err(error) => eprintln!(
                "lldb will compile the SDK's Swift modules itself, which is slow: {error:#}"
            ),
        }
    }
    let append = |path: &PathBuf| setting("append", "target.swift-module-search-paths", path);
    settings.extend(paths.iter().map(append));
    settings
}

pub fn set(name: &str, path: &Path) -> String {
    setting("set", name, path)
}

fn setting(verb: &str, name: &str, path: &Path) -> String {
    let mut path = path.to_string_lossy().into_owned();
    if cfg!(windows) {
        path = path.replace('\\', "/");
    }
    format!("settings {verb} {name} {}", super::quote(&path))
}

/// The directories of the modules of the Xcode project whose app holds `executable`, the last
/// built first. The app of a Swift package names its modules itself.
fn project_modules(executable: &Path) -> Vec<PathBuf> {
    let children = |directory: PathBuf| {
        let entries = std::fs::read_dir(directory).into_iter().flatten();
        entries.flatten().map(|e| e.path())
    };
    let Some(output) = executable.parent().and_then(Path::parent) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for configuration in children(output.join(".compote-tmp/xcode")) {
        let packages = configuration
            .join("Packages/.build")
            .join(crate::build::DEFAULT_TRIPLE);
        let targets = children(configuration.join("Intermediates")).flat_map(children);
        let packages = children(packages).map(|c| c.join("Modules"));
        for directory in targets.chain(packages) {
            let modules = children(directory.clone())
                .filter(|f| f.extension().is_some_and(|e| e == "swiftmodule"));
            let built = modules.filter_map(|f| f.metadata().ok()?.modified().ok());
            if let Some(time) = built.max() {
                found.push((time, directory));
            }
        }
    }
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|(_, directory)| directory).collect()
}

/// The module caches of the Swift package whose app holds `executable`,
/// `compote/<Product>.app/<Product>`. An Xcode project has none: it uses the shared one.
fn package_caches(executable: &Path) -> Vec<PathBuf> {
    let Some(output) = executable.parent().and_then(Path::parent) else {
        return Vec::new();
    };
    let builds = output
        .join(".compote-tmp/pack/.build")
        .join(crate::build::DEFAULT_TRIPLE);
    ["debug", "release"]
        .map(|c| builds.join(c).join("ModuleCache"))
        .to_vec()
}

/// The name of the module in the cache's file `name`, `<module>-<hash>.swiftmodule`.
fn module(name: &str) -> Option<&str> {
    let (module, hash) = name.strip_suffix(".swiftmodule")?.rsplit_once('-')?;
    (!module.is_empty() && !hash.is_empty()).then_some(module)
}

fn has_swift(cache: &Path) -> bool {
    std::fs::read_dir(cache).is_ok_and(|files| {
        files
            .flatten()
            .any(|f| f.file_name().to_str().and_then(module) == Some("Swift"))
    })
}

/// Links the newest of each module of `cache` in [`MODULES`], and returns that directory.
fn link_modules(cache: &Path) -> std::io::Result<PathBuf> {
    let mut newest: HashMap<String, (SystemTime, PathBuf)> = HashMap::new();
    for file in std::fs::read_dir(cache)?.flatten() {
        let name = file.file_name();
        let Some(module) = name.to_str().and_then(module) else {
            continue;
        };
        let time = file.metadata()?.modified()?;
        let known = newest.get(module).is_some_and(|(known, _)| *known >= time);
        if !known {
            newest.insert(module.to_owned(), (time, file.path()));
        }
    }
    let directory = cache.join(MODULES);
    std::fs::create_dir_all(&directory)?;
    for old in std::fs::read_dir(&directory)?.flatten() {
        let name = old.file_name();
        let module = name.to_str().and_then(|n| n.strip_suffix(".swiftmodule"));
        let current = module.and_then(|m| newest.get(m));
        if current.is_some_and(|(time, _)| {
            old.metadata()
                .is_ok_and(|m| m.modified().ok() == Some(*time))
        }) {
            newest.remove(module.unwrap_or_default());
        } else {
            // Another lldb may hold it: it then keeps the former one, and so does this one.
            let _ = std::fs::remove_file(old.path());
        }
    }
    for (module, (_, file)) in newest {
        let link = directory.join(format!("{module}.swiftmodule"));
        if !link.exists() && std::fs::hard_link(&file, &link).is_err() {
            // A file system without links. The copy has the date of now: it is made again.
            std::fs::copy(&file, &link)?;
        }
    }
    Ok(directory)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_newest_of_each_module() {
        assert_eq!(module("Swift-254O9VKPCHZY1.swiftmodule"), Some("Swift"));
        assert_eq!(module("Swift-254O9VKPCHZY1.swiftmodule.lock"), None);
        assert_eq!(module("Swift.swiftmodule"), None);

        let cache = tempfile::tempdir().unwrap();
        let write = |name: &str, age: u64| {
            let file = std::fs::File::create(cache.path().join(name)).unwrap();
            std::fs::write(cache.path().join(name), name).unwrap();
            let time = SystemTime::now() - std::time::Duration::from_secs(age);
            file.set_modified(time).unwrap();
        };
        assert!(!has_swift(cache.path()));
        write("Swift-OLD.swiftmodule", 100);
        write("Swift-NEW.swiftmodule", 50);
        write("UIKit-A.swiftmodule", 100);
        write("modules.timestamp", 0);
        assert!(has_swift(cache.path()));
        let read = |name: &str| std::fs::read_to_string(cache.path().join(MODULES).join(name));
        for _ in 0..2 {
            let directory = link_modules(cache.path()).unwrap();
            assert_eq!(std::fs::read_dir(directory).unwrap().count(), 2);
            assert_eq!(read("Swift.swiftmodule").unwrap(), "Swift-NEW.swiftmodule");
        }
        // The SDK was updated, and the build made the module again.
        write("Swift-LAST.swiftmodule", 10);
        std::fs::remove_file(cache.path().join("UIKit-A.swiftmodule")).unwrap();
        link_modules(cache.path()).unwrap();
        assert_eq!(read("Swift.swiftmodule").unwrap(), "Swift-LAST.swiftmodule");
        assert!(read("UIKit.swiftmodule").is_err());
    }

    #[test]
    fn finds_the_modules_of_an_xcode_project() {
        let project = tempfile::tempdir().unwrap();
        let debug = project.path().join("compote/.compote-tmp/xcode/Debug");
        let own = debug.join("Intermediates/Hello/Hello");
        let package = debug.join("Packages/.build/arm64-apple-ios/debug/Modules");
        let empty = debug.join("Intermediates/Hello/Resources");
        for directory in [&own, &package, &empty] {
            std::fs::create_dir_all(directory).unwrap();
        }
        std::fs::write(own.join("Hello.swiftmodule"), "").unwrap();
        std::fs::write(package.join("Kit.swiftmodule"), "").unwrap();
        let mut found = project_modules(&project.path().join("compote/Hello.app/Hello"));
        found.sort();
        assert_eq!(found, [own, package]);
        assert!(project_modules(Path::new("Hello")).is_empty());
    }

    #[test]
    fn finds_the_package_of_the_app() {
        let caches = package_caches(Path::new("/p/compote/Hello.app/Hello"));
        let expected = "/p/compote/.compote-tmp/pack/.build/arm64-apple-ios/debug/ModuleCache";
        assert_eq!(caches[0], Path::new(expected));
    }
}
