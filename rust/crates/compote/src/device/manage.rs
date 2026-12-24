//! `install`, `uninstall` and `wifi enable|status`, with the options and output of the Swift
//! ones (InstallCommand, UninstallCommand, WifiCommand in swift/Sources/XToolSupport).

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use compote_device::store::WifiStatus;

use super::{ConnectionArgs, connect, run, select, target};
use crate::appid::{self, Destination, cli::AppIdArgs};
use crate::devsign;
use crate::refresh::store::{Installed, Store};

// MARK: - install

#[derive(Args)]
pub struct InstallArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    /// The path to a custom app/ipa to install
    path: PathBuf,
    #[command(flatten)]
    app_ids: AppIdArgs,
    #[command(flatten)]
    trust: super::watch::TrustArgs,
    /// Also leave the signed app, as an .ipa, in the installed app's data, for `compote fetch --kept` to get back from any computer. It takes that much more space on the device.
    #[arg(long)]
    keep_ipa: bool,
    /// With --keep-ipa, also leave these debug symbols: a .dSYM, or another file.
    #[arg(long, value_name = "path", requires = "keep_ipa")]
    symbols: Option<PathBuf>,
}

/// Signs a copy of the `.app` or `.ipa` for the device with the saved Apple ID and installs
/// it. The file given is left as it is. Returns false when the install failed, after saying
/// why.
pub fn install(args: InstallArgs) -> Result<bool> {
    let config = compote_device::default_config_dir()?;
    let source = args.path.clone();
    if !source.exists() {
        bail!("{} does not exist", source.display());
    }
    if let Some(symbols) = args.symbols.as_ref().filter(|s| !s.exists()) {
        bail!("{} does not exist", symbols.display());
    }
    // Fails early, before a device is looked for, when nobody is logged in.
    crate::auth::token::saved(&crate::paths::config_directory()?)?;

    let device = {
        let config = config.clone();
        let connection = args.connection.clone();
        run(move || async move { target(&connection, &config).await })?
    };
    println!("Installing to device: {}", device.describe());

    let staging = Staging::new()?;
    let app = staging.app_from(&source)?;
    let watch = appid::has_watch(&appid::bundles(&app)?);
    let (installed, watches) = {
        let (device, config) = (device.clone(), config.clone());
        run(move || async move {
            let mut link = connect(&device, &config).await?;
            let installed = link.apps().await?;
            anyhow::Ok((installed, super::watches(&mut link, watch).await?))
        })?
    };
    let destination = Destination {
        udid: device.udid.clone(),
        name: device.name.clone(),
        installed: Some(installed),
        watches,
    };
    let signer = devsign::sign(&app, destination, &args.app_ids)?;

    let result = {
        let (device, config, app) = (device.clone(), config.clone(), app.clone());
        run(move || async move {
            let mut link = connect(&device, &config).await?;
            link.install(&app, progress).await
        })
    };
    match result {
        Ok(()) => {
            signer.installed(&app);
            println!("\nSuccessfully installed!");
            signer.say_watch();
            if args.keep_ipa {
                let (device, config) = (device.clone(), config.clone());
                super::fetch::keep(&app, args.symbols.as_deref(), device, config)
                    .context("The app is installed, but its .ipa was not kept on the device")?;
            }
            if let Some((watch_app, watch)) = signer.for_watch(&app) {
                let watch = watch.to_owned();
                run(move || async move {
                    let link = connect(&device, &config).await?;
                    let udid = &device.udid;
                    super::watch::install(&link, &config, udid, &watch_app, &watch, &args.trust)
                        .await
                })
                .map_err(|error| signer.hide(error))?;
            }
            Ok(true)
        }
        Err(error) => {
            println!("\nError: {:#}", signer.explain_install(error));
            Ok(false)
        }
    }
}

fn progress(percent: u64) {
    eprint!("\rInstalling... {percent}%");
    let _ = std::io::stderr().flush();
}

/// A temporary directory holding the copy of the app that is signed, removed when dropped.
struct Staging {
    dir: PathBuf,
}

impl Staging {
    fn new() -> Result<Self> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("compote-install-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("Could not create {}", dir.display()))?;
        Ok(Self { dir })
    }

    /// Copies the `.app` at `source`, or the one in the `.ipa` at `source`, into the
    /// staging directory, and returns its path there.
    fn app_from(&self, source: &Path) -> Result<PathBuf> {
        if source.is_dir() {
            let name = source
                .file_name()
                .with_context(|| format!("{} has no file name", source.display()))?;
            let app = self.dir.join(name);
            crate::sdk::extract::copy_tree(source, &app)?;
            return Ok(app);
        }
        let file = std::fs::File::open(source)
            .with_context(|| format!("Could not open {}", source.display()))?;
        let mut archive = zip::ZipArchive::new(file)
            .with_context(|| format!("{} is neither an .app nor an .ipa", source.display()))?;
        archive
            .extract(&self.dir)
            .with_context(|| format!("Could not extract {}", source.display()))?;
        payload_app(&self.dir.join("Payload"))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The one `.app` in an ipa's `Payload` folder.
fn payload_app(payload: &Path) -> Result<PathBuf> {
    let mut apps = std::fs::read_dir(payload)
        .with_context(|| format!("The ipa has no {} folder", payload.display()))?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|e| e == "app") && path.is_dir());
    match (apps.next(), apps.next()) {
        (Some(app), None) => Ok(app),
        (None, _) => bail!("The ipa has no app in Payload/"),
        (Some(_), Some(_)) => bail!("The ipa has more than one app in Payload/"),
    }
}

// MARK: - uninstall

#[derive(Args)]
pub struct UninstallArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    /// The app to uninstall: bundle ID or executable name
    bundle_id: String,
    /// Also remove its watch app, when compote put it on the paired Apple Watch itself. The watch comes first: if it can't be reached, nothing is removed.
    #[arg(long)]
    watch: bool,
}

/// The watch app that went with the app `identifier` on the device `udid`, as compote signed
/// it: by default, the bundle ID that compote gives a watch app.
fn watch_app_of(apps: &[Installed], udid: &str, identifier: &str) -> String {
    apps.iter()
        .filter(|app| app.udid == udid && app.identifier == identifier)
        .flat_map(|app| &app.bundles)
        .find(|bundle| {
            let name = bundle.path.strip_prefix("Watch/");
            name.is_some_and(|name| !name.contains('/'))
        })
        .map_or_else(
            || format!("{identifier}.watchkitapp"),
            |bundle| bundle.identifier.clone(),
        )
}

pub fn uninstall(args: UninstallArgs) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    run(move || async move {
        let device = target(&args.connection, &config).await?;
        let mut link = connect(&device, &config).await?;
        let apps = link.apps().await?;
        let app = select(&args.bundle_id, &apps)?.bundle_id.clone();
        let store = Store::new(&crate::paths::config_directory()?);
        if args.watch {
            let watch_app = watch_app_of(&store.all()?, &device.udid, &app);
            let removed = super::watch::uninstall(&link, &config, &device.udid, &watch_app)
                .await
                .context("Nothing was removed from the iPhone")?;
            match removed {
                true => println!("Uninstalled {watch_app} from the Apple Watch."),
                false => println!("The Apple Watch doesn't have {watch_app}."),
            }
        }
        link.uninstall(&app).await?;
        println!("Uninstalled {app}.");
        if let Err(error) = store.forget(&device.udid, &app) {
            eprintln!("warning: compote still has a copy of it: {error:#}");
        }
        Ok(())
    })
}

// MARK: - wifi

#[derive(Subcommand)]
pub enum WifiCommand {
    /// Pair a device on USB for Wi-Fi
    ///
    /// Allows network connections on the device and saves a Remote Pairing record, readable
    /// only by you, in compote's config directory. Running it again is harmless.
    Enable {
        /// UDID of the device. Defaults to the only device on USB.
        #[arg(short, long)]
        udid: Option<String>,
    },
    /// Show which devices are paired for Wi-Fi
    Status,
}

pub fn wifi(command: WifiCommand) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    match command {
        WifiCommand::Enable { udid } => run(move || async move {
            let (udid, record) = compote_device::wifi::enable(udid.as_deref(), &config).await?;
            println!("{udid} is paired for Wi-Fi.\nRecord: {}", record.display());
            Ok(())
        }),
        WifiCommand::Status => run(move || async move {
            let statuses = compote_device::wifi::statuses(&config).await;
            println!("{}", describe_wifi(&statuses).join("\n"));
            Ok(())
        }),
    }
}

/// One line per device, as `compote wifi status` prints them.
pub fn describe_wifi(statuses: &[WifiStatus]) -> Vec<String> {
    if statuses.is_empty() {
        return vec![
            "No device is paired for Wi-Fi. Plug one in and run compote wifi enable.".to_owned(),
        ];
    }
    statuses
        .iter()
        .map(|status| {
            let on_usb = status.network_connections.is_some();
            match (status.paired, status.network_connections) {
                (true, Some(false)) => format!(
                    "{}: paired, but network connections are off (on USB; run compote wifi enable)",
                    status.udid
                ),
                (true, _) => format!(
                    "{}: paired for Wi-Fi{}",
                    status.udid,
                    if on_usb { " (on USB)" } else { "" }
                ),
                (false, _) => format!(
                    "{}: not paired for Wi-Fi (on USB; run compote wifi enable)",
                    status.udid
                ),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refresh::store::SignedBundle;

    #[test]
    fn the_watch_app_removed_is_the_one_that_went_with_the_app() {
        let bundle = |path: &str, identifier: &str| SignedBundle {
            path: path.into(),
            identifier: identifier.into(),
        };
        let app = Installed {
            udid: "PHONE".into(),
            device: "iPhone".into(),
            identifier: "dev.a".into(),
            app: "dev.a".into(),
            executable: None,
            team: "TEAMID1234".into(),
            bundles: vec![
                bundle("", "dev.a"),
                bundle("Watch/A.app/PlugIns/B.appex", "dev.a.w.b"),
                bundle("Watch/A.app", "dev.a.w"),
            ],
            watches: vec![],
            reused: false,
            ends: 0,
            copy: None,
        };
        let apps = [app];
        assert_eq!(watch_app_of(&apps, "PHONE", "dev.a"), "dev.a.w");
        for (udid, app) in [("OTHER", "dev.a"), ("PHONE", "dev.b")] {
            assert_eq!(watch_app_of(&apps, udid, app), format!("{app}.watchkitapp"));
        }
    }

    fn status(udid: &str, paired: bool, network: Option<bool>) -> WifiStatus {
        WifiStatus {
            udid: udid.to_owned(),
            paired,
            network_connections: network,
        }
    }

    #[test]
    fn wifi_status_lines_match_the_swift_ones() {
        assert_eq!(
            describe_wifi(&[]),
            ["No device is paired for Wi-Fi. Plug one in and run compote wifi enable."]
        );
        assert_eq!(
            describe_wifi(&[
                status("A", true, None),
                status("B", true, Some(true)),
                status("C", true, Some(false)),
                status("D", false, Some(false)),
            ]),
            [
                "A: paired for Wi-Fi",
                "B: paired for Wi-Fi (on USB)",
                "C: paired, but network connections are off (on USB; run compote wifi enable)",
                "D: not paired for Wi-Fi (on USB; run compote wifi enable)",
            ]
        );
    }

    #[test]
    fn the_app_of_an_ipa_is_the_one_in_payload() {
        let dir = tempfile::tempdir().unwrap();
        let payload = dir.path().join("Payload");
        assert!(payload_app(&payload).is_err());
        std::fs::create_dir_all(payload.join("Hello.app")).unwrap();
        std::fs::write(payload.join("notes.txt"), "").unwrap();
        assert_eq!(payload_app(&payload).unwrap(), payload.join("Hello.app"));
        std::fs::create_dir_all(payload.join("Other.app")).unwrap();
        assert!(payload_app(&payload).is_err());
    }
}
