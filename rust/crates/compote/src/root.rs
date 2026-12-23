//! The few steps of `compote setup` on Linux that root does, once, through sudo.

use std::{
    io::Write,
    os::unix::fs::MetadataExt,
    process::{Command, Stdio},
};

use anyhow::{Context, Result};

/// Whom something is installed for.
pub struct User {
    pub uid: u32,
    pub gid: u32,
}

/// Whom the kernel runs us as.
fn own() -> Result<User> {
    let own = std::fs::metadata("/proc/self").context("reading /proc/self")?;
    Ok(User {
        uid: own.uid(),
        gid: own.gid(),
    })
}

pub fn is_root() -> Result<bool> {
    Ok(own()?.uid == 0)
}

/// Us, or with `sudo compote setup` the user behind it.
pub fn user() -> Result<User> {
    let own = own()?;
    let behind = |variable, us: u32| {
        let id = std::env::var(variable).ok().filter(|_| own.uid == 0);
        id.and_then(|id| id.parse().ok()).unwrap_or(us)
    };
    Ok(User {
        uid: behind("SUDO_UID", own.uid),
        gid: behind("SUDO_GID", own.gid),
    })
}

/// Has root run this script of sh, with `input` as its input. Whether it succeeded.
pub fn run(script: &str, input: &[u8]) -> Result<bool> {
    let mut command = if is_root()? {
        Command::new("sh")
    } else {
        println!("sudo may ask for your password to install it.");
        let mut sudo = Command::new("sudo");
        sudo.arg("sh");
        sudo
    };
    let mut child = command
        .args(["-c", script])
        .stdin(Stdio::piped())
        .spawn()
        .context("running sudo")?;
    // sudo reads the password from the terminal, not from here. When it is refused, nobody
    // reads the input: the exit code says so.
    let _ = child
        .stdin
        .take()
        .context("no input to write to")?
        .write_all(input);
    Ok(child.wait()?.success())
}
