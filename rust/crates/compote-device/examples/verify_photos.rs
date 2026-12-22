//! Checks what `compote photos pull` copied against the device, over USB, reading only:
//!
//!     cargo run -p compote-device --example verify_photos -- <directory> [udid]
//!
//! For each file it compares the SHA-256 of the copy with that of the device's file, read
//! again through idevice's own file reader rather than compote's, the modification dates,
//! and the hash the device itself computes when it answers GetFileHash.

use std::{fs::File, io::Read, path::Path, time::UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use compote_device::{
    Link,
    idevice::{
        IdeviceService,
        afc::{AfcClient, opcode::AfcFopenMode},
    },
};
use sha1::Sha1;
use sha2::{Digest, Sha256};

const CHUNK: usize = 1 << 20;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let directory = args
        .next()
        .context("usage: verify_photos <directory> [udid]")?;
    let udid = args.next();
    compote_device::block_on(
        move || async move { verify(Path::new(&directory), udid.as_deref()).await },
    )
}

async fn verify(directory: &Path, udid: Option<&str>) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    let Link::Usb(provider) = Link::usb(&config, udid).await? else {
        bail!("not on USB");
    };
    let mut afc = AfcClient::connect(&provider).await?;
    // On a connection of its own: a device that doesn't know the request may close it.
    let mut hasher = AfcClient::connect(&provider).await?;

    let (mut same, mut different, mut by_device) = (0, 0, 0);
    for folder in sorted(directory)?.into_iter().filter(|p| p.is_dir()) {
        for path in sorted(&folder)?.into_iter().filter(|p| p.is_file()) {
            let relative = path
                .strip_prefix(directory)?
                .to_string_lossy()
                .replace('\\', "/");
            if relative.contains("/.compote-") {
                println!("PARTIAL    {relative}");
                different += 1;
                continue;
            }
            let remote = format!("/DCIM/{relative}");
            let (sha256, sha1, size) = local_hashes(&path)?;
            let seconds = path
                .metadata()?
                .modified()?
                .duration_since(UNIX_EPOCH)?
                .as_secs();

            let checked = async {
                let details = afc.get_file_info(&remote).await?;
                let device = device_sha256(&mut afc, &remote).await?;
                anyhow::Ok((details, device))
            };
            let (details, device) = match checked.await {
                Ok(checked) => checked,
                Err(error) => {
                    println!("UNREADABLE {relative}: {error:#}");
                    different += 1;
                    continue;
                }
            };
            let mut faults = Vec::new();
            if device != sha256 {
                faults.push(format!("sha256 on the device {device}"));
            }
            if details.size as u64 != size {
                faults.push(format!("size {size}, on the device {}", details.size));
            }
            if details.modified.and_utc().timestamp() != seconds as i64 {
                faults.push(format!("date on the device {} UTC", details.modified));
            }
            let own = match hasher.get_file_hash(&remote).await {
                Ok(hash) => {
                    let hash = hex(&hash);
                    let expected = match hash.len() {
                        40 => Some(&sha1),
                        64 => Some(&sha256),
                        _ => None,
                    };
                    match expected {
                        Some(expected) if *expected == hash => {
                            by_device += 1;
                            format!("device's own hash agrees ({hash})")
                        }
                        // Maybe another algorithm of that length: shown, not judged.
                        _ => format!("device's own hash not recognized: {hash}"),
                    }
                }
                Err(error) => format!("device gives no hash: {error}"),
            };
            if faults.is_empty() {
                same += 1;
                println!("OK         {relative} {size} bytes sha256 {sha256}; {own}");
            } else {
                different += 1;
                println!(
                    "DIFFERENT  {relative} sha256 {sha256}; {}; {own}",
                    faults.join("; ")
                );
            }
        }
    }
    println!("{same} identical, {different} not, {by_device} confirmed by the device's own hash");
    if different > 0 || same == 0 {
        bail!("the copy does not match the device");
    }
    Ok(())
}

fn sorted(directory: &Path) -> Result<Vec<std::path::PathBuf>> {
    let mut paths = std::fs::read_dir(directory)
        .with_context(|| format!("reading {}", directory.display()))?
        .map(|entry| Ok(entry?.path()))
        .collect::<Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}

/// The SHA-256, SHA-1 and size of the file at `path`.
fn local_hashes(path: &Path) -> Result<(String, String, u64)> {
    let (mut sha256, mut sha1, mut size) = (Sha256::new(), Sha1::new(), 0);
    let mut file = File::open(path)?;
    let mut buffer = vec![0; CHUNK];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            return Ok((hex(&sha256.finalize()), hex(&sha1.finalize()), size));
        }
        sha256.update(&buffer[..count]);
        sha1.update(&buffer[..count]);
        size += count as u64;
    }
}

async fn device_sha256(afc: &mut AfcClient, path: &str) -> Result<String> {
    let mut file = afc.open(path, AfcFopenMode::RdOnly).await?;
    let mut sha256 = Sha256::new();
    let read = loop {
        match file.read_n(CHUNK).await {
            Ok(data) if data.is_empty() => break Ok(()),
            Ok(data) => sha256.update(&data),
            Err(error) => break Err(error),
        }
    };
    let closed = file.close().await;
    read?;
    closed?;
    Ok(hex(&sha256.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
