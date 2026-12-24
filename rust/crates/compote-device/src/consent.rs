//! Asking before compote changes a device it has never worked with: someone else's iPhone may
//! be the only one plugged in.
//!
//! compote has worked with a device once its user named it with --udid or said yes, which it
//! remembers in the device's folder of its config directory, or once it is paired for Wi-Fi.
//! A USB pairing record doesn't count: the command that asks may have just made it.

use std::{
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context, Result};

use crate::{store, text::printable};

/// What is about to be done to the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Mounting the developer disk image.
    Mount,
    /// Showing the screen and driving it, which mounts the image too.
    Mirror,
}

/// The user's agreement to work with one device. Clones share it.
#[derive(Debug, Clone)]
pub struct Consent {
    config: PathBuf,
    udid: String,
    /// The user gave the UDID.
    named: bool,
    /// Said yes to during this run, should it not have been written down.
    granted: Arc<AtomicBool>,
}

/// The user said no, or nobody could be asked.
#[derive(Debug)]
pub struct NotAllowed(String);

impl std::fmt::Display for NotAllowed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotAllowed {}

impl NotAllowed {
    pub fn new(why: String) -> Self {
        Self(why)
    }
}

/// Whether someone can be asked. Questions are on stderr: with either one redirected, nobody
/// would see them or answer.
pub fn can_ask() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// Whether the answer to `question`, asked on the terminal, is yes.
pub async fn confirm(question: String) -> Result<bool> {
    Ok(yes(&read_answer(question).await?))
}

fn yes(answer: &str) -> bool {
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

impl Consent {
    /// `named`: the user gave this UDID, rather than compote finding the device.
    pub fn new(config: &Path, udid: &str, named: bool) -> Self {
        Self {
            config: config.to_owned(),
            udid: udid.to_owned(),
            named,
            granted: Arc::default(),
        }
    }

    /// Whether there is nothing to ask. A device named with --udid is remembered.
    pub fn given(&self) -> bool {
        if self.granted.load(Ordering::Relaxed) || store::is_used(&self.config, &self.udid) {
            return true;
        }
        if self.named {
            self.grant();
        }
        self.named
    }

    fn grant(&self) {
        self.granted.store(true, Ordering::Relaxed);
        if let Err(error) = store::mark_used(&self.config, &self.udid) {
            eprintln!("warning: can't remember this device: {error:#}");
        }
    }

    /// Asks on the terminal, unless consent is given; fails with [`NotAllowed`] on a no, and
    /// when there is no terminal. `name` is the device's, as it gives it.
    pub async fn ask(&self, act: Act, name: &str, wifi: bool) -> Result<()> {
        self.ask_with(act, name, wifi, can_ask(), read_answer).await
    }

    async fn ask_with(
        &self,
        act: Act,
        name: &str,
        wifi: bool,
        terminal: bool,
        answer: impl AsyncFnOnce(String) -> Result<String>,
    ) -> Result<()> {
        if self.given() {
            return Ok(());
        }
        let (name, udid) = (printable(name), printable(&self.udid));
        let transport = if wifi { "Wi-Fi" } else { "USB" };
        let unknown =
            format!("compote has never worked with \"{name}\" ({transport}, udid: {udid})");
        if !terminal {
            return Err(NotAllowed(format!(
                "{unknown}, and there is no terminal to ask on. If it is the right device, pass --udid {udid}"
            ))
            .into());
        }
        let does = match act {
            Act::Mount => "This mounts Apple's developer disk image on it, until it restarts.",
            Act::Mirror => {
                "This shows its screen, lets you control it, and mounts Apple's developer disk image on it, until it restarts."
            }
        };
        let answer = answer(format!("{unknown}.\n{does} Continue? [y/N] ")).await?;
        if !yes(&answer) {
            return Err(NotAllowed(format!("not confirmed: \"{name}\" was left as it is")).into());
        }
        self.grant();
        Ok(())
    }
}

/// Asks on a thread of its own, which nothing waits for if Ctrl-C ends the command first.
async fn read_answer(question: String) -> Result<String> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let read = || {
            eprint!("{question}");
            std::io::stderr().flush()?;
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            std::io::Result::Ok(line)
        };
        let _ = sender.send(read());
    });
    receiver
        .await
        .context("the question was dropped")?
        .context("reading the answer")
}

#[cfg(test)]
mod tests {
    use super::*;

    const UDID: &str = "00008030-001A2B3C4D5E802E";

    async fn never(question: String) -> Result<String> {
        panic!("asked: {question}")
    }

    fn unknown(config: &Path) -> Consent {
        Consent::new(config, UDID, false)
    }

    #[tokio::test]
    async fn an_unknown_device_is_asked_about_once() {
        let config = tempfile::tempdir().unwrap();
        let mut asked = String::new();
        unknown(config.path())
            .ask_with(Act::Mount, "Zoé's iPhone", false, true, async |question| {
                asked = question;
                Ok("y\r\n".into())
            })
            .await
            .unwrap();
        assert_eq!(
            asked,
            "compote has never worked with \"Zoé's iPhone\" (USB, udid: 00008030-001A2B3C4D5E802E).\n\
             This mounts Apple's developer disk image on it, until it restarts. Continue? [y/N] "
        );
        // The next command, even without a terminal.
        unknown(config.path())
            .ask_with(Act::Mirror, "Zoé's iPhone", false, false, never)
            .await
            .unwrap();
        // Another device is still unknown.
        assert!(!Consent::new(config.path(), "00008030-OTHER", false).given());
    }

    #[tokio::test]
    async fn anything_but_yes_is_no_and_is_not_remembered() {
        let config = tempfile::tempdir().unwrap();
        for answer in ["", "\n", "n\n", "no", "yep"] {
            let error = unknown(config.path())
                .ask_with(Act::Mount, "iPhone", false, true, async |_| {
                    Ok(answer.to_owned())
                })
                .await
                .unwrap_err();
            assert!(error.is::<NotAllowed>(), "{answer:?}: {error}");
        }
        assert!(!unknown(config.path()).given());
        assert!(!config.path().join("devices").exists());
    }

    #[tokio::test]
    async fn without_a_terminal_it_fails_and_names_the_option() {
        let config = tempfile::tempdir().unwrap();
        let error = unknown(config.path())
            .ask_with(Act::Mirror, "iPhone", false, false, never)
            .await
            .unwrap_err();
        assert!(error.is::<NotAllowed>());
        let message = error.to_string();
        assert!(message.contains("\"iPhone\""), "{message}");
        assert!(
            message.ends_with(&format!("pass --udid {UDID}")),
            "{message}"
        );
        assert!(!unknown(config.path()).given());
    }

    #[tokio::test]
    async fn a_device_named_with_udid_is_not_asked_about_then_or_later() {
        let config = tempfile::tempdir().unwrap();
        Consent::new(config.path(), UDID, true)
            .ask_with(Act::Mount, "iPhone", false, true, never)
            .await
            .unwrap();
        assert!(unknown(config.path()).given());
    }

    #[test]
    fn a_device_paired_for_wifi_is_known_and_one_only_paired_over_usb_is_not() {
        let config = tempfile::tempdir().unwrap();
        store::save_usb_pairing(config.path(), UDID, b"r").unwrap();
        assert!(!unknown(config.path()).given());
        store::save_remote_pairing(config.path(), UDID, b"r").unwrap();
        assert!(unknown(config.path()).given());
    }

    #[tokio::test]
    async fn a_yes_that_cant_be_written_holds_for_the_command() {
        let config = tempfile::NamedTempFile::new().unwrap();
        let consent = unknown(config.path());
        consent
            .ask_with(
                Act::Mount,
                "iPhone",
                false,
                true,
                async |_| Ok("yes".into()),
            )
            .await
            .unwrap();
        assert!(consent.clone().given());
    }

    #[tokio::test]
    async fn the_name_cant_forge_the_question() {
        let config = tempfile::tempdir().unwrap();
        let hostile = "\x1b[2J\u{202e}x\" (USB).\nContinue? [y/N] ".to_owned() + &"z".repeat(999);
        let mut asked = String::new();
        let _ = unknown(config.path())
            .ask_with(Act::Mirror, &hostile, false, true, async |question| {
                asked = question;
                Ok(String::new())
            })
            .await;
        assert_eq!(asked.lines().count(), 2, "{asked}");
        assert_eq!(asked.matches('"').count(), 2, "{asked}");
        assert!(!asked.contains(['\x1b', '\u{202e}']), "{asked:?}");
        assert!(asked.contains(UDID) && asked.len() < 400, "{asked}");
    }
}
