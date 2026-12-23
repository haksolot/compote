//! Metal sources to one library: each to AIR, then all to a `.metallib`, with the flags of
//! Swift Build's specifications (MetalCompiler.xcspec and MetalLinker.xcspec of
//! swiftlang/swift-build, Apache-2.0). As there, `metal` links too.
//!
//! SwiftUI's `[[ stitchable ]]` functions need no flag of their own there. Core Image kernels
//! do, `-fcikernel` in both steps, which a project gives in MTL_COMPILER_FLAGS and
//! MTLLINKER_FLAGS.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, bail};

use super::{Metal, explain};
use crate::build::guard;
use crate::xcode::{is_current, jobs, quoted, unix};

pub struct Source {
    pub path: PathBuf,
    /// Flags of this file only.
    pub flags: Vec<String>,
}

pub struct Job<'a> {
    /// What it is for, in messages.
    pub name: &'a str,
    pub sources: &'a [Source],
    /// `17.0`
    pub deployment_target: &'a str,
    pub sdk: &'a Path,
    pub compiler_flags: Vec<String>,
    pub linker_flags: Vec<String>,
    /// Below `zone`, compote's own: what is compiled stays there for the next build.
    pub directory: &'a Path,
    pub zone: &'a Path,
    /// Where relative paths of the flags start.
    pub root: &'a Path,
}

/// Compiles what changed, and gives the library's path in the job's directory.
pub fn compile(metal: &Metal, job: &Job) -> Result<PathBuf> {
    guard::inside(job.zone, job.directory)?;
    std::fs::create_dir_all(job.directory)?;
    let target = format!("air64-apple-ios{}", job.deployment_target);
    // Another version of the compiler makes everything again.
    let stamp = {
        let data = std::fs::metadata(&metal.compiler)
            .with_context(|| format!("Could not read {}", metal.compiler.display()))?;
        format!(
            "{} {} {:?}",
            unix(&metal.compiler),
            data.len(),
            data.modified()?
        )
    };

    let mut names = BTreeSet::new();
    let mut work = Vec::new();
    for source in job.sources {
        let name = source.path.file_name().unwrap_or_default();
        let mut name = name.to_string_lossy().into_owned();
        guard::plain_name("A Metal source", &name)?;
        while !names.insert(name.to_lowercase()) {
            name = format!("_{name}");
        }
        let air = job.directory.join(format!("{name}.air"));
        for extension in ["air", "d", "resp"] {
            guard::inside(job.zone, &air.with_extension(extension))?;
        }
        let mut arguments: Vec<String> = vec![
            "-c".into(),
            "-target".into(),
            target.clone(),
            "-isysroot".into(),
            unix(job.sdk),
        ];
        arguments.extend(job.compiler_flags.iter().cloned());
        arguments.extend(source.flags.iter().cloned());
        arguments.extend([
            "-MMD".into(),
            "-MT".into(),
            "dependencies".into(),
            "-MF".into(),
            unix(&air.with_extension("d")),
            "-o".into(),
            unix(&air),
            unix(&source.path),
        ]);
        work.push((air, arguments));
    }
    let recorded = |arguments: &[String]| [arguments, std::slice::from_ref(&stamp)].concat();
    let stale: Vec<_> = work
        .iter()
        .filter(|(air, arguments)| !is_current(air, &recorded(arguments)))
        .collect();
    if !stale.is_empty() {
        println!("Compiling {} ({} Metal files)", job.name, stale.len());
    }
    let next = AtomicUsize::new(0);
    // Every file is tried, so that all the errors are seen at once.
    let errors = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs().min(stale.len()) {
            scope.spawn(|| {
                while let Some((air, arguments)) = stale.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let result = step(metal, job, air, arguments, &recorded(arguments));
                    if let Err(error) = result {
                        errors.lock().unwrap().push(error);
                    }
                }
            });
        }
    });
    if let Some(error) = errors.into_inner().unwrap().into_iter().next() {
        return Err(error);
    }

    let library = job.directory.join("library.metallib");
    let mut arguments: Vec<String> = vec!["-target".into(), target];
    arguments.extend(job.linker_flags.iter().cloned());
    arguments.extend(["-o".into(), unix(&library)]);
    arguments.extend(work.iter().map(|(air, _)| unix(air)));
    guard::inside(job.zone, &library)?;
    let record = recorded(&arguments);
    let modified = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let current = stale.is_empty()
        && modified(&library).is_some()
        && std::fs::read_to_string(library.with_extension("resp")).ok() == Some(text(&record));
    if !current {
        step(metal, job, &library, &arguments, &record)?;
    }
    Ok(library)
}

fn text(arguments: &[String]) -> String {
    arguments.iter().map(|a| quoted(a) + "\n").collect()
}

/// Runs `metal`, and prints what it says in one piece: it names the file and the line.
fn step(
    metal: &Metal,
    job: &Job,
    output: &Path,
    arguments: &[String],
    record: &[String],
) -> Result<()> {
    // A failure must not leave a file that looks made by this command.
    if output.exists() {
        std::fs::remove_file(output)?;
    }
    let result = metal
        .command()
        .args(arguments)
        .current_dir(job.root)
        .env("SDKROOT", job.sdk)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("Could not run {}", metal.compiler.display()))?;
    for stream in [&result.stdout, &result.stderr] {
        if !stream.is_empty() {
            eprint!("{}", String::from_utf8_lossy(stream));
        }
    }
    if !result.status.success() || !output.is_file() {
        if output.exists() {
            std::fs::remove_file(output)?;
        }
        bail!(
            "Could not compile the Metal shaders of {} ({}){}",
            job.name,
            result.status,
            explain(result.status.code())
        );
    }
    std::fs::write(output.with_extension("resp"), text(record))?;
    Ok(())
}

/// Checks flags a project gives: `metal` is clang, and some of its flags write files anywhere
/// or load code into it.
pub fn check_flags(setting: &str, flags: &[String]) -> Result<()> {
    const WITH_VALUE: &[&str] = &["-D", "-U", "-I", "-F", "-iquote", "-isystem", "-include"];
    const PREFIXES: &[&str] = &[
        "-D",
        "-U",
        "-I",
        "-F",
        "-iquote",
        "-isystem",
        "-std=",
        "-O",
        "-W",
        "-g",
        "-fmetal-",
        "-ffast-math",
        "-fno-fast-math",
        "-fcikernel",
        "-cikernel",
        "-fpreserve-invariance",
        "-frecord-sources",
        "-fmodules=",
        "-ffp-",
        "-fvisibility=",
    ];
    const EXACT: &[&str] = &["-w", "-v", "-include"];
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        // -Wl, -Wp, and -Wa, hand any flag to another tool.
        let passes_on = ["-Wl,", "-Wp,", "-Wa,"].iter().any(|p| flag.starts_with(p));
        let known = EXACT.contains(&flag.as_str()) || PREFIXES.iter().any(|p| flag.starts_with(p));
        if passes_on || !known {
            bail!(
                "{setting} has the flag '{flag}', which compote does not pass to the Metal compiler: remove it."
            );
        }
        if WITH_VALUE.contains(&flag.as_str()) {
            flags
                .next()
                .with_context(|| format!("{setting}: nothing follows {flag}"))?;
        }
    }
    Ok(())
}

/// The `.metal` files below a directory, but not in `excluded`. Links are not followed.
pub fn sources_below(directory: &Path, excluded: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut pending = vec![directory.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory)? {
            let entry = entry?;
            let path = entry.path();
            if excluded.contains(&path) {
                continue;
            }
            let kind = entry.file_type()?;
            if kind.is_dir() {
                if !entry.file_name().to_string_lossy().starts_with('.') {
                    pending.push(path);
                }
            } else if is_source(&path) {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

pub fn is_source(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "metal") && path.is_file()
}
