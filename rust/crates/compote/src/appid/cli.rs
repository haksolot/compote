//! The options of the commands that sign, and `compote app-id`.

use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, Subcommand};

use super::{Apple, Destination, Request, bundles, plan};
use crate::auth::{self, Developer};
use crate::device::{self, ConnectionArgs};

/// The value of `--app-id` for the App ID of the app's own bundle ID.
pub const OWN: &str = "own";

#[derive(Args, Clone, Default)]
pub struct AppIdArgs {
    /// Sign the app under this App ID, one that compote made before for another app, for a free account that can't make a new one. `compote app-id plan` lists them; `own` is the app's own.
    #[arg(long, value_name = "App ID")]
    pub app_id: Option<String>,
}

#[derive(Subcommand)]
pub enum AppIdCommand {
    /// Say which App IDs signing an app would use, changing nothing
    ///
    /// Reads the App IDs of your account and the apps on the device. Says which App IDs the
    /// app and its extensions need, which would be new, and which of those that compote made
    /// before could be used instead. Nothing is registered, signed or installed.
    Plan(PlanArgs),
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
    }
}

fn print_plan(args: PlanArgs) -> Result<()> {
    let bundles = bundles(&args.app)?;
    let config = crate::paths::config_directory()?;
    let token = auth::token::saved(&config)?;
    let destination = match args.no_device {
        true => None,
        false => {
            let config = compote_device::default_config_dir()?;
            Some(device::run(move || async move {
                let target = device::target(&args.connection, &config).await?;
                let installed = device::connect(&target, &config).await?.apps().await?;
                Ok(Destination {
                    udid: target.udid,
                    name: target.name,
                    installed: Some(installed),
                })
            })?)
        }
    };
    let text = auth::runtime()?.block_on(async {
        let mut developer = Developer::restore(&config, &token).await?;
        let account = developer.list().await?;
        let request = Request {
            team: &developer.team.team_id,
            bundles: &bundles,
            destination: destination.as_ref(),
            args: &AppIdArgs::default(),
        };
        anyhow::Ok(plan(&account, &request))
    })?;
    println!("{text}");
    Ok(())
}
