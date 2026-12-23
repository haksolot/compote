//! NetworkManager, asked through its own `nmcli` to let go of the card and to take it back.
//! Without it, whatever runs the Wi-Fi sees its interface go down and come up again.

use std::{
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
};

use super::record::is_uuid;

const NMCLI: &str = "/usr/bin/nmcli";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Managed {
    pub connection: Option<String>,
}

/// Runs with none of the helper's rights, and nothing from its caller: neither its environment
/// nor its terminal, whose Ctrl-C is not to stop it.
fn nmcli(arguments: &[&str]) -> Result<String, String> {
    let output = Command::new(NMCLI)
        .args(arguments)
        .env_clear()
        .env("LC_ALL", "C")
        .current_dir("/")
        .stdin(Stdio::null())
        .process_group(0)
        .output();
    let output = output.map_err(|e| format!("{NMCLI}: {e}"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(format!("NetworkManager: {}", said.trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// `None` when NetworkManager does not run, or leaves this interface alone.
pub fn managed(interface: &str) -> Option<Managed> {
    if !Path::new(NMCLI).exists() {
        return None;
    }
    let fields = "GENERAL.NM-MANAGED,GENERAL.CON-UUID";
    let said = nmcli(&["-g", fields, "device", "show", interface]).ok()?;
    read(&said)
}

fn read(said: &str) -> Option<Managed> {
    let mut lines = said.lines();
    (lines.next()? == "yes").then(|| Managed {
        connection: lines.next().filter(|c| is_uuid(c)).map(String::from),
    })
}

/// Until NetworkManager starts again: nothing is written in its settings.
pub fn manage(interface: &str, managed: bool) -> Result<(), String> {
    let managed = if managed { "yes" } else { "no" };
    nmcli(&["-w", "10", "device", "set", interface, "managed", managed]).map(drop)
}

pub fn connect(interface: &str, connection: &str) -> Result<(), String> {
    let up = ["-w", "20", "connection", "up", "uuid", connection];
    nmcli(&[&up[..], &["ifname", interface]].concat()).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nmcli_says_who_has_the_interface_and_what_it_is_connected_to() {
        let uuid = "0b6e3b5c-0000-4000-8000-000000000001";
        let with = |connection: Option<&str>| {
            Some(Managed {
                connection: connection.map(String::from),
            })
        };
        assert_eq!(read(&format!("yes\n{uuid}\n")), with(Some(uuid)));
        assert_eq!(read("yes\n\n"), with(None));
        assert_eq!(read("yes\n--help\n"), with(None));
        assert_eq!(read(&format!("no\n{uuid}\n")), None);
        assert_eq!(read(""), None);
    }
}
