//! `compote fetch`: the installed .app, copied back from the device; and with `--kept`, the
//! signed .ipa and debug symbols that `compote install --keep-ipa` left in the app's data.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Args;
use compote_device::container::KeptFile;

use super::{ConnectionArgs, Target, connect, photos::size, run, select, target};

#[derive(Args)]
pub struct FetchArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    /// Bundle ID or executable name of the app
    app: String,
    /// Directory to copy to, created if needed.
    #[arg(default_value = ".")]
    directory: PathBuf,
    /// Copy the .ipa and debug symbols that `compote install --keep-ipa` left on the device instead. The app isn't restarted.
    #[arg(long)]
    kept: bool,
    /// Remove those files from the device, and copy nothing.
    #[arg(long, conflicts_with_all = ["kept", "directory"])]
    remove_kept: bool,
}

pub fn fetch(args: FetchArgs) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    let directory = std::path::absolute(&args.directory)?;
    run(move || async move {
        let device = target(&args.connection, &config).await?;
        let mut link = connect(&device, &config).await?;
        let apps = link.apps().await?;
        let app = select(&args.app, &apps)?.bundle_id.clone();
        if args.remove_kept {
            println!(
                "{}",
                match link.remove_kept(&app).await? {
                    true => "Removed the files kept on the device.",
                    false => "No files were kept on the device.",
                }
            );
            return Ok(());
        }
        if !args.kept {
            let copied = link
                .copy_bundle(&app, &directory, &device.consent(&config))
                .await?;
            println!(
                "Copied {} files ({}) to {}",
                copied.files,
                size(copied.bytes),
                copied.path.display()
            );
            if !copied.kept.is_empty() {
                println!(
                    "Also kept on the device: {}. Copy with --kept, remove with --remove-kept.",
                    copied.kept.join(", ")
                );
            }
            return Ok(());
        }
        let fetched = link.fetch_kept(&app, &directory).await?;
        println!("Copied to {}:", directory.display());
        print(&fetched.files);
        if fetched.outdated {
            eprintln!(
                "Warning: {app} was installed again after these files were kept. They may not be those of the installed app."
            );
        }
        Ok(())
    })
}

/// Leaves the signed `app`, packed as an .ipa beside it, and `symbols` in the data of the
/// installed app. `app` is removed.
pub fn keep(app: &Path, symbols: Option<&Path>, device: Target, config: PathBuf) -> Result<()> {
    let bundle_id = crate::devsign::bundle_id(app)?;
    let files = package(app, symbols)?;
    let kept = run(move || async move {
        let mut link = connect(&device, &config).await?;
        link.keep(&bundle_id, &files).await
    })?;
    println!("Kept on the device, for compote fetch --kept:");
    print(&kept);
    Ok(())
}

/// The files to keep: the .ipa, and the symbols, zipped when they are a directory as a .dSYM is.
fn package(app: &Path, symbols: Option<&Path>) -> Result<Vec<PathBuf>> {
    let ipa = crate::ipa::package(app)?;
    let mut files = vec![ipa.clone()];
    if let Some(symbols) = symbols {
        files.push(if symbols.is_dir() {
            let name = symbols
                .file_name()
                .with_context(|| format!("{} has no file name", symbols.display()))?;
            let zip = ipa.with_file_name(name).with_added_extension("zip");
            crate::ipa::archive(symbols, "", &zip)?;
            zip
        } else {
            symbols.to_owned()
        });
    }
    Ok(files)
}

fn print(files: &[KeptFile]) {
    for file in files {
        println!(
            "  {} ({}), SHA-256 {}",
            file.name,
            size(file.size),
            file.sha256
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::manage::InstallArgs;
    use clap::Parser;

    #[derive(Parser)]
    struct Install {
        #[command(flatten)]
        _args: InstallArgs,
    }

    #[derive(Parser)]
    struct Fetch {
        #[command(flatten)]
        args: FetchArgs,
    }

    #[test]
    fn removing_the_kept_files_copies_nothing() {
        let parse = |args: &[&str]| Fetch::try_parse_from([&["t", "Hello"], args].concat());
        let args = parse(&[]).unwrap().args;
        assert!(!args.kept && !args.remove_kept);
        assert_eq!(args.directory, Path::new("."));
        assert!(parse(&["out", "--kept"]).unwrap().args.kept);
        assert!(parse(&["--remove-kept"]).unwrap().args.remove_kept);
        assert!(parse(&["--remove-kept", "--kept"]).is_err());
        assert!(parse(&["out", "--remove-kept"]).is_err());
    }

    #[test]
    fn symbols_are_only_kept_with_the_ipa() {
        let parse = |args: &[&str]| Install::try_parse_from([&["t", "A.app"], args].concat());
        assert!(parse(&[]).is_ok());
        assert!(parse(&["--keep-ipa"]).is_ok());
        assert!(parse(&["--keep-ipa", "--symbols", "A.dSYM"]).is_ok());
        assert!(parse(&["--symbols", "A.dSYM"]).is_err());
    }

    #[test]
    fn a_dsym_is_zipped_beside_the_ipa() {
        let staging = tempfile::tempdir().unwrap();
        let build = tempfile::tempdir().unwrap();
        let app = staging.path().join("Hello.app");
        std::fs::create_dir(&app).unwrap();
        std::fs::write(app.join("Hello"), b"binary").unwrap();
        let dsym = build.path().join("Hello.app.dSYM");
        std::fs::create_dir_all(dsym.join("Contents/Resources/DWARF")).unwrap();
        std::fs::write(dsym.join("Contents/Resources/DWARF/Hello"), b"dwarf").unwrap();

        let files = package(&app, Some(&dsym)).unwrap();
        let expected = ["Hello.ipa", "Hello.app.dSYM.zip"].map(|n| staging.path().join(n));
        assert_eq!(files, expected);
        // The symbols given are left as they are.
        assert!(dsym.is_dir());
        let file = std::fs::File::open(&files[1]).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let name = "Hello.app.dSYM/Contents/Resources/DWARF/Hello";
        assert_eq!(archive.by_name(name).unwrap().size(), 5);
    }
}
