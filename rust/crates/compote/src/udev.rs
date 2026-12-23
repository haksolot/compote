//! The permission to use iPhones over USB on Linux: a udev rule, installed once by
//! `compote setup`. Without it only root may open them.

use std::{io::IsTerminal, path::Path};

use anyhow::{Result, bail};

use crate::root;

/// Before 73-seat-late.rules, which acts on the uaccess tag.
pub const RULE_PATH: &str = "/etc/udev/rules.d/70-compote.rules";

pub fn installed() -> bool {
    Path::new(RULE_PATH).exists()
}

/// Lets the user `uid`, and whoever sits at this computer, open Apple's iOS devices. The
/// owner matters where no one sits: WSL, or a session over ssh.
fn rule(uid: u32) -> String {
    format!(
        "# Installed by compote setup: lets you use an iPhone or iPad over USB.\n\
         ACTION!=\"remove\", SUBSYSTEM==\"usb\", ENV{{DEVTYPE}}==\"usb_device\", \
         ATTR{{idVendor}}==\"05ac\", ATTR{{idProduct}}==\"12[9a]?\", \
         MODE=\"0660\", OWNER=\"{uid}\", TAG+=\"uaccess\"\n"
    )
}

/// Installs the rule through sudo, unless it is there or nobody can type a password.
pub fn ensure(quiet: bool) -> Result<()> {
    if installed() {
        if !quiet {
            println!("The udev rule for iPhones is installed.");
        }
        return Ok(());
    }
    if !root::is_root()? && !std::io::stdin().is_terminal() {
        if !quiet {
            println!("Run compote setup in a terminal to allow compote to use iPhones over USB.");
        }
        return Ok(());
    }
    println!("compote needs a udev rule to use iPhones over USB: {RULE_PATH}");
    let script = format!(
        "set -e; umask 022; mkdir -p /etc/udev/rules.d; cat > {RULE_PATH}; \
         udevadm control --reload; \
         udevadm trigger --subsystem-match=usb --attr-match=idVendor=05ac"
    );
    if !root::run(&script, rule(root::user()?.uid).as_bytes())? {
        bail!("the udev rule was not installed; run compote setup again");
    }
    println!("The udev rule for iPhones is installed.\n");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rule_names_the_user_and_only_ios_devices() {
        let rule = rule(1000);
        assert!(rule.contains(r#"OWNER="1000""#), "{rule}");
        assert!(rule.contains(r#"ATTR{idProduct}=="12[9a]?""#), "{rule}");
        assert_eq!(rule.lines().count(), 2);
    }
}
