//! Metal shaders of Swift packages. SwiftPM outside of macOS copies the `.metal` files a
//! manifest declares and forgets the others; Xcode compiles all of them into the
//! `default.metallib` of the target's resource bundle, where `Bundle.module` finds it.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use super::guard;
use super::swiftpm::{LibraryProduct, PackageDescription, TargetFiles};
use crate::metal::Metal;
use crate::metal::compile::{self, Job, Source};

/// The shaders of one resource bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleShaders {
    pub bundle: String,
    pub sources: Vec<PathBuf>,
}

/// Where SwiftPM looks for a target whose manifest gives no path.
fn directory(root: &Path, target: &TargetFiles) -> Option<PathBuf> {
    if let Some(path) = &target.path {
        return Some(root.join(path)).filter(|p| p.is_dir());
    }
    ["Sources", "Source", "src", "srcs"]
        .iter()
        .map(|d| root.join(d).join(&target.name))
        .find(|p| p.is_dir())
        // One target may have its sources directly there.
        .or_else(|| Some(root.join("Sources")).filter(|p| p.is_dir()))
}

/// The shaders of the targets `product` links in the package at `root`. A `.metal` file the
/// manifest copies is left as it is, for apps that compile it when they run.
pub fn of_product(
    root: &Path,
    package: &PackageDescription,
    product: &LibraryProduct,
) -> Result<Vec<BundleShaders>> {
    let mut out = Vec::new();
    for name in package.linked_targets(product) {
        let Some(target) = package.targets.iter().find(|t| t.name == name) else {
            continue;
        };
        let Some(directory) = directory(root, target) else {
            continue;
        };
        let excluded: Vec<PathBuf> = target
            .exclude
            .iter()
            .chain(&target.copied)
            .map(|p| directory.join(p).components().collect())
            .collect();
        let sources = compile::sources_below(&directory, &excluded)?;
        let Some(first) = sources.first() else {
            continue;
        };
        if !package.targets_with_resources.contains(&name) {
            let below = first.strip_prefix(&directory).unwrap_or(first);
            bail!(
                "The target {name} has Metal shaders and no resources, so SwiftPM makes no bundle for them outside of macOS. Add to the target in Package.swift:\n  resources: [.process(\"{}\")]",
                below.to_string_lossy().replace('\\', "/")
            );
        }
        out.push(BundleShaders {
            bundle: format!("{}_{name}.bundle", package.name),
            sources,
        });
    }
    Ok(out)
}

pub struct Compiler<'a> {
    pub metal: &'a Metal,
    pub sdk: &'a Path,
    pub deployment_target: &'a str,
    /// Compote's own; each library has a directory in it.
    pub directory: &'a Path,
    pub root: &'a Path,
}

impl Compiler<'_> {
    /// Compiles `sources` into the `default.metallib` of `bundle`, in place of their copies.
    /// `original` is what the bundle was copied from: the app and a framework in it may each
    /// bring the same one.
    pub fn compile_into(
        &self,
        original: &Path,
        bundle: &Path,
        name: &str,
        sources: &[PathBuf],
    ) -> Result<()> {
        let library = bundle.join("default.metallib");
        if original.join("default.metallib").exists() {
            bail!(
                "{name} has Metal shaders and a file named default.metallib: remove one of them."
            );
        }
        let list: Vec<Source> = sources
            .iter()
            .map(|path| Source {
                path: path.clone(),
                flags: Vec::new(),
            })
            .collect();
        let built = compile::compile(
            self.metal,
            &Job {
                name,
                sources: &list,
                deployment_target: self.deployment_target,
                sdk: self.sdk,
                // Xcode's defaults: a manifest has no Metal settings.
                compiler_flags: vec![
                    "-fmetal-math-mode=fast".into(),
                    "-fmetal-math-fp32-functions=fast".into(),
                ],
                linker_flags: Vec::new(),
                directory: &self.directory.join(guard::directory_name(name)),
                zone: self.directory,
                root: self.root,
            },
        )?;
        std::fs::copy(built, library)?;
        for source in sources {
            let copy = bundle.join(source.file_name().unwrap_or_default());
            if compile::is_source(&copy) {
                std::fs::remove_file(copy)?;
            }
        }
        Ok(())
    }
}
