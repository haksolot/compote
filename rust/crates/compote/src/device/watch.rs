//! The watch app of a free account, put straight on the paired Apple Watch, and
//! `compote watch forget`.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use compote_device::{
    Link,
    consent::{NotAllowed, can_ask, confirm},
    text::printable,
    watch_app::{self, Person, WAITS, WatchApps},
};

use super::{ConnectionArgs, connect, run, target};

#[derive(Args, Clone, Default)]
pub struct TrustArgs {
    /// Let compote write its trust record on the paired Apple Watch without asking here. The watch still asks. Only for a watch app signed with a free account, the first time.
    #[arg(long)]
    pub trust_watch: bool,
}

/// The person at the terminal, and the watch as they know it.
struct User {
    watch: String,
    /// They agreed to the trust record on the command line.
    agreed: bool,
    terminal: bool,
}

impl User {
    fn new(watch: &str, agreed: bool) -> Self {
        Self {
            watch: printable(watch),
            agreed,
            terminal: can_ask(),
        }
    }
}

/// What to do about the trust record: nothing to ask, a question, or an error when nobody can
/// answer.
fn trust_question(watch: &str, agreed: bool, terminal: bool) -> Result<Option<String>> {
    if agreed {
        return Ok(None);
    }
    let writes = format!(
        "compote installs this app on the Apple Watch \"{watch}\" itself, and for that writes a trust record on it"
    );
    if !terminal {
        return Err(NotAllowed::new(format!(
            "{writes}. There is no terminal to ask on: pass --trust-watch to allow it, with someone at the watch to accept there too"
        ))
        .into());
    }
    Ok(Some(format!(
        "{writes}: from then on this computer can install and remove apps on it, through the iPhone. `compote watch forget` undoes it. The watch asks too.\nContinue? [y/N] "
    )))
}

impl Person for User {
    async fn trust(&self) -> Result<()> {
        let Some(question) = trust_question(&self.watch, self.agreed, self.terminal)? else {
            return Ok(());
        };
        if confirm(question).await? {
            return Ok(());
        }
        let left = format!("not confirmed: \"{}\" was left as it is", self.watch);
        Err(NotAllowed::new(left).into())
    }

    async fn reveal(&self) -> Result<bool> {
        if !self.terminal {
            return Ok(false);
        }
        confirm(
            "Developer Mode is off on the Apple Watch. If its Settings > Privacy & Security has no Developer Mode, compote can make the setting appear there, and leaves it off.\nMake it appear? [y/N] "
                .into(),
        )
        .await
    }

    fn say(&self, line: &str) {
        eprintln!("\r{line}");
    }

    fn progress(&self, percent: u64) {
        eprint!("\rSending to the Apple Watch... {percent}%");
        let _ = std::io::stderr().flush();
    }

    async fn interrupted(&self) {
        watch_app::interrupted().await
    }
}

/// Installs the signed watch app at `app` on the watch paired with the iPhone `udid`, which
/// has the iOS app already. `former` and what is returned: the build there, which isn't sent
/// again.
pub async fn install(
    link: &Link,
    config: &Path,
    udid: &str,
    app: &Path,
    watch: &str,
    trust: &TrustArgs,
    former: Option<u64>,
) -> Result<u64> {
    let user = User::new(watch, trust.trust_watch);
    let installed = async {
        let mut watch = WatchApps::open(link, config, udid, &user, WAITS).await?;
        watch.install(app, former).await
    };
    let installed = installed
        .await
        .context("The app is on the iPhone, but its watch app was not installed on the watch")?;
    match installed.kept {
        true => eprintln!(
            "\rThe watch app didn't change: it stays as it is on the Apple Watch {}.",
            user.watch
        ),
        false => eprintln!(
            "\rInstalled on the Apple Watch {}: open it there.",
            user.watch
        ),
    }
    Ok(installed.build)
}

/// Nobody is there: `compote refresh` asks nothing, on the watch either.
struct Nobody;

impl Person for Nobody {
    async fn trust(&self) -> Result<()> {
        Err(NotAllowed::new(
            "The Apple Watch doesn't trust compote any more. Install the app once more, with compote dev or compote install, to be asked again".into(),
        )
        .into())
    }

    async fn reveal(&self) -> Result<bool> {
        Ok(false)
    }

    fn say(&self, line: &str) {
        println!("{line}");
    }

    fn progress(&self, _: u64) {}

    async fn interrupted(&self) {
        watch_app::interrupted().await
    }
}

/// Whether the watch paired with the iPhone `udid` has the app `bundle_id`.
pub async fn has(link: &Link, config: &Path, udid: &str, bundle_id: &str) -> Result<bool> {
    let mut watch = WatchApps::open(link, config, udid, &Nobody, WAITS).await?;
    watch.has(bundle_id).await
}

/// Installs the watch app at `app` over the one that compote installed, asking nothing.
pub async fn renew(link: &Link, config: &Path, udid: &str, app: &Path) -> Result<()> {
    let mut watch = WatchApps::open(link, config, udid, &Nobody, WAITS).await?;
    watch.install(app, None).await?;
    Ok(())
}

/// Removes the watch app `bundle_id`. False when the watch doesn't have it.
pub async fn uninstall(link: &Link, config: &Path, udid: &str, bundle_id: &str) -> Result<bool> {
    let user = User::new("", false);
    let mut watch = WatchApps::open(link, config, udid, &user, WAITS).await?;
    watch.uninstall(bundle_id).await
}

#[derive(Subcommand)]
pub enum WatchCommand {
    /// Make the paired Apple Watch forget compote
    ///
    /// Removes the trust record that compote wrote on the watch to install apps on it, checks
    /// that the watch no longer takes it, then deletes compote's own. Installed apps stay.
    Forget {
        #[command(flatten)]
        connection: ConnectionArgs,
    },
}

pub fn watch(command: WatchCommand) -> Result<()> {
    let WatchCommand::Forget { connection } = command;
    let config = compote_device::default_config_dir()?;
    run(move || async move {
        let device = target(&connection, &config).await?;
        let link = connect(&device, &config).await?;
        let user = User::new("", false);
        let mut watch = WatchApps::open(&link, &config, &device.udid, &user, WAITS).await?;
        match watch.forget().await? {
            true => println!("The Apple Watch no longer trusts compote."),
            false => println!("compote has no trust record for the Apple Watch: nothing to do."),
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trust_record_needs_a_yes_or_the_flag() {
        let question = trust_question("My watch", false, true).unwrap().unwrap();
        for part in ["My watch", "trust record", "watch forget", "[y/N]"] {
            assert!(question.contains(part), "{question}");
        }
        assert_eq!(trust_question("w", true, false).unwrap(), None);
        let error = trust_question("w", false, false).unwrap_err();
        assert!(error.to_string().contains("--trust-watch"), "{error}");
        // `compote dev --watch` stops on it, rather than fail again at each save.
        assert!(error.is::<NotAllowed>());
    }

    #[tokio::test]
    async fn an_unattended_refresh_never_agrees_to_anything() {
        assert!(Nobody.trust().await.unwrap_err().is::<NotAllowed>());
        assert!(!Nobody.reveal().await.unwrap());
    }
}
