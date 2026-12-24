// Unicorn, linked statically, uses 16-byte atomics that GCC targets leave to libatomic.
fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os == "linux" && env == "gnu" {
        // The static one when GCC has it: many systems don't have the shared one, and compote
        // needs nothing installed beside it (ADR-4d50). Whole, because it comes before Unicorn on
        // the command line of GNU ld, which would find nothing to take from it.
        match static_libatomic() {
            Some(directory) => {
                println!("cargo:rustc-link-search=native={directory}");
                println!("cargo:rustc-link-lib=static:+whole-archive,-bundle=atomic");
            }
            None => println!("cargo:rustc-link-lib=atomic"),
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
}

/// The directory of GCC's libatomic.a, on the computer that builds for itself.
fn static_libatomic() -> Option<String> {
    if std::env::var("HOST") != std::env::var("TARGET") {
        return None;
    }
    let output = std::process::Command::new("cc")
        .arg("-print-file-name=libatomic.a")
        .output()
        .ok()?;
    // Without it, GCC prints the bare name.
    let path = std::path::PathBuf::from(String::from_utf8(output.stdout).ok()?.trim());
    let path = path.is_absolute().then(|| path.canonicalize().ok())??;
    Some(path.parent()?.to_str()?.to_owned())
}
