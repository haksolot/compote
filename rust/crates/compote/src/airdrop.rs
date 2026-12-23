//! `compote setup --airdrop`: installs the helper that takes the Wi-Fi card for AirDrop, once,
//! with the only two rights it needs. The user is not root for anything after that.

use std::io::IsTerminal;

use anyhow::{Context, Result, bail};
use compote_airdrop::radio;

use crate::root;

const NOTICE: &str = "\
AirDrop needs this computer's Wi-Fi card for itself: during a transfer, and for half an hour at
most, the Wi-Fi is off. compote gives it back after, also when it crashed.

This installs a small program that takes the card and gives it back, for you alone:
  - it may change the network settings of this computer (CAP_NET_ADMIN), and send and hear
    frames (CAP_NET_RAW), and nothing else
  - remove it with: sudo rm -r /usr/local/libexec/compote-awdl /var/lib/compote-awdl
";

/// Asks first, and only when there is a card that it could take.
pub fn setup() -> Result<()> {
    let card = match radio::check() {
        Ok(card) => card,
        Err(reason) => {
            bail!("AirDrop cannot use this computer's Wi-Fi, nothing was installed\n{reason}")
        }
    };
    // Beside this program and nowhere else: it is about to be given rights.
    let helper = std::env::current_exe()
        .and_then(|exe| exe.canonicalize())
        .context("finding compote's own directory")?
        .with_file_name("compote-awdl");
    let helper = std::fs::read(&helper).with_context(|| format!("reading {}", helper.display()))?;
    if !std::io::stdin().is_terminal() {
        bail!("run compote setup --airdrop in a terminal: it asks before it installs anything");
    }
    println!("{NOTICE}");
    let answer = crate::prompt(&format!("Install it, to use {card} for AirDrop? [y/N] "))?;
    if !matches!(answer.to_lowercase().as_str(), "y" | "yes") {
        println!("Nothing was installed.");
        return Ok(());
    }
    let user = root::user()?;
    if !root::run(&radio::install_script(user.uid, user.gid), &helper)? {
        bail!("the AirDrop helper was not installed (it takes setcap, of libcap)");
    }
    println!("AirDrop is set up.");
    Ok(())
}
