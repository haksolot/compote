//! Tries, on a real device, the two ways to get an installed app back (TASK-3963):
//!
//!     cargo run -p compote-device --example app_copy -- bundle <bundle-id> <directory>
//!     cargo run -p compote-device --example app_copy -- keep <bundle-id> <file>...
//!     cargo run -p compote-device --example app_copy -- fetch <bundle-id> <directory>
//!     cargo run -p compote-device --example app_copy -- paths <bundle-id>
//!
//! `bundle` has the app copy its own bundle, with nothing prepared: it restarts the app and
//! leaves it stopped. `keep` leaves files in the app's container, as `compote install
//! --keep-ipa` does, and `fetch` gets them back, as `compote fetch` does. `paths` only reads:
//! it prints where the app and its data are.
//!
//! The device is the one on USB, or with COMPOTE_WIFI=1 the one paired for Wi-Fi.
//! COMPOTE_UDID chooses among several.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use compote_device::Link;

const USAGE: &str = "usage: app_copy bundle|keep|fetch|paths <bundle-id> [path...]";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    compote_device::block_on(move || async move { run(&args).await })
}

async fn run(args: &[String]) -> Result<()> {
    let [verb, bundle_id, paths @ ..] = args else {
        bail!(USAGE);
    };
    let config = compote_device::default_config_dir()?;
    let udid = std::env::var("COMPOTE_UDID").ok();
    let mut link = match std::env::var_os("COMPOTE_WIFI") {
        Some(_) => Link::wifi(&config, udid.as_deref(), None).await?,
        None => Link::usb(&config, udid.as_deref()).await?,
    };
    match verb.as_str() {
        "bundle" => {
            let out = Path::new(paths.first().context(USAGE)?);
            let copied = link.copy_bundle(bundle_id, out).await?;
            println!(
                "Copied {} files ({} bytes) to {}",
                copied.files,
                copied.bytes,
                copied.path.display()
            );
        }
        "keep" => {
            let files: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            if files.is_empty() {
                bail!(USAGE);
            }
            for file in link.keep(bundle_id, &files).await? {
                println!("{}  {} ({} bytes)", file.sha256, file.name, file.size);
            }
        }
        "fetch" => {
            let out = Path::new(paths.first().context(USAGE)?);
            let fetched = link.fetch_kept(bundle_id, out).await?;
            for file in &fetched.files {
                println!("{}  {} ({} bytes)", file.sha256, file.name, file.size);
            }
            println!("installed again since: {}", fetched.outdated);
        }
        "paths" => {
            let installed = link.installed(bundle_id).await?;
            println!("bundle {}\ndata   {}", installed.bundle, installed.data);
        }
        _ => bail!(USAGE),
    }
    Ok(())
}
