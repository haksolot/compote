//! What was changed on the computer, written down before it is, so that whoever comes next can
//! undo it: the same helper at its end, or another after a crash.

use std::{
    fs::{self, File},
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use rustix::fs::{FlockOperation, flock};

/// Made by `compote setup --airdrop` for the one user who may take the card: the helper serves
/// nobody else. It outlives a session, which `/run/user` does not.
pub const DIRECTORY: &str = "/var/lib/compote-awdl";

const FIRST_LINE: &str = "compote-awdl 1";

/// How the Wi-Fi was before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// The start of the computer that it is true for: another has the Wi-Fi as new.
    pub boot: String,
    pub station: String,
    pub up: bool,
    pub connected: bool,
    /// NetworkManager had it.
    pub managed: bool,
    /// The one NetworkManager had it connected to.
    pub connection: Option<String>,
}

impl Record {
    pub fn write(&self) -> String {
        let Record {
            boot,
            station,
            up,
            connected,
            managed,
            connection,
        } = self;
        let mut out = format!(
            "{FIRST_LINE}\nboot {boot}\nstation {station}\nup {up}\nconnected {connected}\n\
             managed {managed}\n"
        );
        if let Some(connection) = connection {
            out += &format!("connection {connection}\n");
        }
        out
    }

    /// The user can write the file, so what it says is checked: it can name an interface and a
    /// connection, and nothing that a program takes for an option.
    pub fn read(text: &str) -> Option<Record> {
        let mut lines = text.lines();
        if lines.next() != Some(FIRST_LINE) {
            return None;
        }
        let mut next = |key: &str| lines.next()?.strip_prefix(key)?.strip_prefix(' ');
        let record = Record {
            boot: next("boot").filter(|b| is_uuid(b))?.into(),
            station: next("station").filter(|s| is_interface(s))?.into(),
            up: next("up")?.parse().ok()?,
            connected: next("connected")?.parse().ok()?,
            managed: next("managed")?.parse().ok()?,
            connection: match next("connection") {
                None => None,
                Some(uuid) => Some(uuid).filter(|c| is_uuid(c)).map(String::from),
            },
        };
        (record.write() == text).then_some(record)
    }
}

pub fn is_uuid(text: &str) -> bool {
    text.len() == 36 && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

fn is_interface(name: &str) -> bool {
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b"_-.".contains(&b);
    (1..16).contains(&name.len()) && !name.starts_with(['-', '.']) && name.bytes().all(allowed)
}

/// This start of the computer.
pub fn boot() -> io::Result<String> {
    let id = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    Ok(id.trim().into())
}

/// The place of the record, held by one helper at a time.
pub struct Held {
    path: PathBuf,
    _lock: File,
}

impl Held {
    /// The error is for the user.
    pub fn open(directory: &Path) -> Result<Held, String> {
        let again = "run compote setup --airdrop";
        let owner = match fs::symlink_metadata(directory) {
            Ok(found) if found.is_dir() => found.uid(),
            _ => return Err(format!("AirDrop is not set up: {again}")),
        };
        if owner != rustix::process::getuid().as_raw() {
            return Err(format!("AirDrop is set up for another user: {again}"));
        }
        let place = |error| format!("{}: {error}", directory.display());
        // Interfaces belong to a network namespace, of which a computer mostly has one.
        let namespace = fs::metadata("/proc/self/ns/net").map_err(place)?.ino();
        let path = directory.join(namespace.to_string());
        let lock = File::create(path.with_extension("lock")).map_err(place)?;
        flock(&lock, FlockOperation::NonBlockingLockExclusive)
            .map_err(|_| "another compote has the Wi-Fi card")?;
        Ok(Held { path, _lock: lock })
    }

    /// What the last helper left undone.
    pub fn read(&self) -> io::Result<Option<Record>> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let boot = boot()?;
        let record = Record::read(&text).filter(|r| r.boot == boot);
        if record.is_none() {
            // From before a restart, or not ours: it says nothing of the Wi-Fi of now.
            self.clear()?;
        }
        Ok(record)
    }

    /// Whole or not at all, so that a crash leaves no half of it.
    pub fn write(&self, record: &Record) -> io::Result<()> {
        let new = self.path.with_extension("new");
        fs::write(&new, record.write())?;
        fs::rename(&new, &self.path)
    }

    pub fn clear(&self) -> io::Result<()> {
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}
