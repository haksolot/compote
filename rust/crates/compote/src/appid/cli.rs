//! The options of the commands that sign, and `compote app-id`.

use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::{Args, Subcommand};

use super::{
    Apple, Destination, Private, Request, bundles, has_watch, plan, short, store::Choices,
    watch_lines,
};
use crate::auth::{self, Developer};
use crate::device::{self, ConnectionArgs};

/// The value of `--app-id` for the App ID of the app's own bundle ID.
pub const OWN: &str = "own";

#[derive(Args, Clone, Default)]
pub struct AppIdArgs {
    /// Sign the app under this App ID, one that compote made before for another app, for a free account that can't make a new one. `compote app-id plan` lists them; `own` is the app's own.
    #[arg(long, value_name = "App ID")]
    pub app_id: Option<String>,
    /// With --app-id, use it each time this app is signed. `compote app-id forget` undoes it.
    #[arg(long, requires = "app_id")]
    pub remember_app_id: bool,
    /// Replace the app that is on the device under this App ID, with its data, without asking
    #[arg(long)]
    pub replace_app: bool,
}

#[derive(Subcommand)]
pub enum AppIdCommand {
    /// Say which App IDs signing an app would use, changing nothing
    ///
    /// Reads the App IDs of your account and the apps on the device. Says which App IDs the
    /// app, its extensions and its watch app need, which would be new, and which of those that compote made
    /// before could be used instead. Nothing is registered, signed or installed.
    Plan(PlanArgs),
    /// List the apps you chose another App ID for
    List,
    /// Sign an app under its own App ID again
    ///
    /// Forgets the choice made for it. Apps on your devices stay as they are.
    Forget {
        /// The app's own bundle ID, as `compote app-id list` shows it
        bundle_id: String,
    },
}

#[derive(Args)]
pub struct PlanArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    /// The built .app, such as compote/Hello.app
    app: PathBuf,
    /// Don't look at a device: App IDs that its apps use can't be told then
    #[arg(long)]
    no_device: bool,
}

pub fn run(command: AppIdCommand) -> Result<()> {
    match command {
        AppIdCommand::Plan(args) => print_plan(args),
        AppIdCommand::List => {
            let choices = Choices::load(&crate::paths::config_directory()?)?;
            println!("{}", describe(&choices));
            Ok(())
        }
        AppIdCommand::Forget { bundle_id } => {
            let mut choices = Choices::load(&crate::paths::config_directory()?)?;
            if !choices.forget(short(&bundle_id))? {
                bail!(
                    "No App ID was chosen for {bundle_id}. compote app-id list shows those that were."
                );
            }
            println!("{bundle_id} will be signed under its own App ID.");
            Ok(())
        }
    }
}

fn describe(choices: &Choices) -> String {
    let mut lines = Vec::new();
    for (app, names) in choices.all() {
        lines.push(format!("{app}:"));
        for (bundle, id) in names {
            lines.push(format!("  {bundle} is signed under {}", short(id)));
        }
    }
    if lines.is_empty() {
        return "Every app is signed under its own App ID.".into();
    }
    lines.push(format!("Kept in {}", choices.path().display()));
    lines.join("\n")
}

fn print_plan(args: PlanArgs) -> Result<()> {
    let bundles = bundles(&args.app)?;
    let config = crate::paths::config_directory()?;
    let choices = Choices::load(&config)?;
    let token = auth::token::saved(&config)?;
    let destination = match args.no_device {
        true => None,
        false => {
            let config = compote_device::default_config_dir()?;
            let watch = has_watch(&bundles);
            Some(device::run(move || async move {
                let target = device::target(&args.connection, &config).await?;
                let mut link = device::connect(&target, &config).await?;
                let installed = link.apps().await?;
                let watches = device::watches(&mut link, watch).await?;
                Ok(Destination {
                    udid: target.udid,
                    name: target.name,
                    installed: Some(installed),
                    watches,
                })
            })?)
        }
    };
    let udids = destination.as_ref().map(Destination::udids);
    let private = Private::new(&token, &udids.unwrap_or_default());
    let text = auth::runtime()?.block_on(async {
        let mut developer = Developer::restore(&config, &token).await?;
        let account = developer.list().await?;
        let devices = match has_watch(&bundles) {
            true => Some(developer.devices().await?),
            false => None,
        };
        let request = Request {
            team: &developer.team.team_id,
            bundles: &bundles,
            destination: destination.as_ref(),
            args: &AppIdArgs::default(),
        };
        let mut lines = devices.map_or_else(Vec::new, |devices| {
            watch_lines(&account, &devices, &request)
        });
        lines.push(plan(&account, &choices, &request));
        anyhow::Ok(lines.join("\n"))
    });
    let text = text.map_err(|error| private.hide(error))?;
    println!("{text}");
    Ok(())
}
