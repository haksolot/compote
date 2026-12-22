//! The permission to use iPhones over USB on Linux: a udev rule, installed once by
//! `compote setup`. Without it only root may open them.

use std::{
    io::{IsTerminal, Write},
    os::unix::fs::MetadataExt,
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};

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
    // Whom the kernel runs us as.
    let uid = std::fs::metadata("/proc/self")
        .context("reading /proc/self")?
        .uid();
    let root = uid == 0;
    if !root && !std::io::stdin().is_terminal() {
        if !quiet {
            println!("Run compote setup in a terminal to allow compote to use iPhones over USB.");
        }
        return Ok(());
    }
    // sudo compote setup: the rule is for the user behind it.
    let user = std::env::var("SUDO_UID")
        .ok()
        .filter(|_| root)
        .and_then(|uid| uid.parse().ok())
        .unwrap_or(uid);
    println!("compote needs a udev rule to use iPhones over USB: {RULE_PATH}");
    let script = format!(
        "set -e; umask 022; mkdir -p /etc/udev/rules.d; cat > {RULE_PATH}; \
         udevadm control --reload; \
         udevadm trigger --subsystem-match=usb --attr-match=idVendor=05ac"
    );
    let mut command = if root {
        Command::new("sh")
    } else {
        println!("sudo may ask for your password to install it.");
        let mut sudo = Command::new("sudo");
        sudo.arg("sh");
        sudo
    };
    let mut child = command
        .args(["-c", &script])
        .stdin(Stdio::piped())
        .spawn()
        .context("running sudo")?;
    // sudo reads the password from the terminal, not from here.
    child
        .stdin
        .take()
        .context("no input to write the rule to")?
        .write_all(rule(user).as_bytes())
        .context("writing the udev rule")?;
    if !child.wait()?.success() {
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
