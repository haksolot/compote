//! Downloads the pinned Apple assets from the macOS restore image by HTTP range
//! requests, and prints what it took.
//!
//!     cargo run -p compote-anisette --example install_assets [directory]
//!
//! Without a directory, it installs into compote's cache
//! (`<cache>/anisette/<build>`), where `Anisette::load()` reads them. Only the
//! assets missing or not matching their pins are fetched.

use std::path::PathBuf;
use std::time::Instant;

use compote_anisette::{Anisette, cache_name, default_anisette_directory, install_assets};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let directory = match std::env::args_os().nth(1) {
        Some(path) => PathBuf::from(path),
        None => Anisette::assets_directory(
            &default_anisette_directory().ok_or("Cannot locate compote's cache directory")?,
        ),
    };
    eprintln!(
        "installing the Apple assets of {} into {}",
        cache_name(),
        directory.display()
    );
    let started = Instant::now();
    let report = install_assets(&directory)?;
    let elapsed = started.elapsed();
    if report.installed.is_empty() {
        println!("every asset was already installed and valid");
    } else {
        println!("installed: {}", report.installed.join(", "));
    }
    println!(
        "downloaded {} bytes ({:.1} MiB) in {} requests, {:.1} s",
        report.downloaded,
        report.downloaded as f64 / (1 << 20) as f64,
        report.requests,
        elapsed.as_secs_f64()
    );
    Ok(())
}
