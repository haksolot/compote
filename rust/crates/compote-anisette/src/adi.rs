//! compote-adi, the separate program under the GNU GPL that runs Apple's code in Unicorn:
//! finding it, starting it, and talking to it (compote-adi-protocol/README.md).
//!
//! One-time passwords and identities go through its standard input and output only.

use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use compote_adi_protocol::{Fields, PROTOCOL, Reply, Request, read_greeting};

use crate::error::{Error, Result};

/// Names another compote-adi than the one beside this program, for development.
const VARIABLE: &str = "COMPOTE_ADI";

/// How long the program may take.
pub(crate) struct Limits {
    /// To greet: long enough for an antivirus that reads a program before its first start.
    pub greeting: Duration,
    /// To answer: it gives up by itself on a call of Apple's code after a minute.
    pub reply: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            greeting: Duration::from_secs(30),
            reply: Duration::from_secs(120),
        }
    }
}

const REMEDY: &str = "Install compote again: compote-adi comes with it. Built from source: \
                      `cargo build -p compote-adi`, in the same profile as compote";

/// compote-adi beside this program, or the one `COMPOTE_ADI` names.
pub(crate) fn locate() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os(VARIABLE).filter(|path| !path.is_empty()) {
        let path = PathBuf::from(path);
        return if path.is_file() {
            Ok(path)
        } else {
            Err(Error::new(format!(
                "{VARIABLE} names {}, which is not a file",
                path.display()
            )))
        };
    }
    let program = std::env::current_exe()
        .map_err(|error| Error::new(format!("Cannot locate this program: {error}")))?;
    // Links resolved, but on Windows, where paths would get a \\?\ prefix.
    let program = if cfg!(windows) {
        program
    } else {
        program.canonicalize().unwrap_or(program)
    };
    let path = program.with_file_name(format!("compote-adi{}", std::env::consts::EXE_SUFFIX));
    if path.is_file() {
        return Ok(path);
    }
    Err(Error::new(format!(
        "compote-adi, which makes the headers of an Apple login, is missing: {} does not exist. {REMEDY}",
        path.display()
    )))
}

/// Finds compote-adi, starts it, and returns its version when it is one this compote can use.
/// An error says what to do.
pub fn check_program() -> Result<String> {
    Ok(Program::start(&locate()?, Limits::default())?
        .version
        .clone())
}

pub(crate) fn unexpected() -> Error {
    Error::new("compote-adi gave another reply than the one asked for")
}

/// A running compote-adi. It ends with this value, and with this process however it ends: the
/// program stops when its standard input closes.
pub(crate) struct Program {
    child: Child,
    input: ChildStdin,
    replies: Receiver<io::Result<Option<Fields<'static>>>>,
    /// The end of what it wrote on its standard error.
    complaint: Option<JoinHandle<String>>,
    version: String,
    limits: Limits,
}

/// Stops the program unless it is handed over.
struct Stop(Option<Child>);

impl Drop for Stop {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Program {
    pub fn start(path: &Path, limits: Limits) -> Result<Self> {
        let failed = |why: String| {
            Error::new(format!(
                "compote-adi, which makes the headers of an Apple login, does not start: {}: {why}. {REMEDY}",
                path.display()
            ))
        };
        let mut child = Command::new(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| failed(error.to_string()))?;
        let input = child.stdin.take().expect("a pipe");
        let output = child.stdout.take().expect("a pipe");
        let errors = child.stderr.take().expect("a pipe");
        let mut child = Stop(Some(child));

        let complaint = std::thread::spawn(move || last_line(errors));
        let (greeted, greeting) = channel();
        let (sender, replies) = channel();
        std::thread::spawn(move || {
            let mut output = BufReader::new(output);
            let greeting = read_greeting(&mut output);
            let go_on = matches!(greeting, Ok(Some((PROTOCOL, _))));
            if greeted.send(greeting).is_err() || !go_on {
                return;
            }
            loop {
                let reply = Fields::read(&mut output);
                let last = !matches!(reply, Ok(Some(_)));
                if sender.send(reply).is_err() || last {
                    return;
                }
            }
        });

        let version = match greeting.recv_timeout(limits.greeting) {
            Ok(Ok(Some((PROTOCOL, version)))) => version,
            Ok(Ok(Some((protocol, version)))) => {
                return Err(Error::new(format!(
                    "compote-adi {version} does not go with this compote: it speaks protocol \
                     {protocol}, not {PROTOCOL} ({}). {REMEDY}",
                    path.display()
                )));
            }
            Ok(_) => {
                drop(child);
                let complaint = complaint.join().unwrap_or_default();
                return Err(failed(if complaint.is_empty() {
                    "it is not compote-adi".to_owned()
                } else {
                    complaint
                }));
            }
            Err(_) => {
                return Err(failed(format!(
                    "no answer in {} seconds",
                    limits.greeting.as_secs_f32()
                )));
            }
        };
        Ok(Self {
            child: child.0.take().expect("the program"),
            input,
            replies,
            complaint: Some(complaint),
            version,
            limits,
        })
    }

    /// Sends a request and waits for its reply.
    pub fn ask(&mut self, request: &Request) -> Result<Reply> {
        let Self {
            child,
            input,
            replies,
            complaint,
            limits,
            ..
        } = self;
        // Written from another thread: a program that no longer reads would block this one.
        let reply = std::thread::scope(|scope| {
            scope.spawn(move || {
                // A program that is gone gives no reply, which says more than this error.
                let _ = request.fields().write(input);
            });
            let reply = replies.recv_timeout(limits.reply);
            if !matches!(reply, Ok(Ok(Some(_)))) {
                let _ = child.kill();
            }
            reply
        });
        match reply {
            Ok(Ok(Some(fields))) => Reply::parse(request, fields),
            Err(RecvTimeoutError::Timeout) => Err(Error::new(format!(
                "compote-adi did not answer in {} seconds, and was stopped. Try again",
                self.limits.reply.as_secs_f32()
            ))),
            _ => {
                let why = complaint.take().and_then(|c| c.join().ok());
                let why = why.filter(|why| !why.is_empty());
                Err(Error::new(format!(
                    "compote-adi stopped before it answered{}",
                    why.map(|why| format!(": {why}")).unwrap_or_default()
                )))
            }
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The last line of the last 4 KiB of `errors`.
fn last_line(mut errors: impl Read) -> String {
    let mut end = vec![];
    let mut buffer = [0; 4096];
    while let Ok(count @ 1..) = errors.read(&mut buffer) {
        end.extend_from_slice(&buffer[..count]);
        end.drain(..end.len().saturating_sub(4096));
    }
    let text = String::from_utf8_lossy(&end);
    let line = text.lines().rfind(|line| !line.trim().is_empty());
    line.unwrap_or_default().trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Where cargo puts the examples. How deep it puts tests under target/debug depends on its
    /// version.
    fn examples() -> PathBuf {
        let test = std::env::current_exe().unwrap();
        test.ancestors()
            .map(|folder| folder.join("examples"))
            .find(|folder| folder.join(built()).is_file())
            .expect("run the tests with the examples, not --lib alone")
    }

    fn built() -> String {
        format!("stand_in_adi{}", std::env::consts::EXE_SUFFIX)
    }

    /// A folder on the same disk as the examples, for the links.
    fn folder() -> tempfile::TempDir {
        tempfile::tempdir_in(examples()).unwrap()
    }

    /// examples/stand_in_adi.rs, under the name of what it does. A link, not a copy: a program
    /// that another test starts meanwhile would hold the copy open for writing, and Linux
    /// doesn't start such a file.
    fn stand_in(directory: &Path, name: &str) -> PathBuf {
        let link = directory.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        std::fs::hard_link(examples().join(built()), &link).unwrap();
        link
    }

    fn short() -> Limits {
        Limits {
            greeting: Duration::from_secs(5),
            reply: Duration::from_secs(1),
        }
    }

    fn refusal(name: &str) -> String {
        let directory = folder();
        let limits = Limits {
            greeting: Duration::from_secs(if name == "silent" { 1 } else { 20 }),
            ..short()
        };
        let program = Program::start(&stand_in(directory.path(), name), limits);
        program.err().expect("a refusal").to_string()
    }

    #[test]
    fn a_program_that_does_not_start_is_reported_with_what_to_do() {
        let old = refusal("old");
        assert!(
            old.contains("compote-adi v0.1.0 does not go with this compote"),
            "{old}"
        );
        assert!(refusal("other").contains("it is not compote-adi"));
        let broken = refusal("broken");
        assert!(broken.contains("no library libsomething"), "{broken}");
        let started = Instant::now();
        let silent = refusal("silent");
        assert!(silent.contains("no answer in 1 seconds"), "{silent}");
        assert!(started.elapsed() < Duration::from_secs(20));
        for message in [old, broken, silent] {
            assert!(message.contains("Install compote again"), "{message}");
        }
        let missing = Program::start(Path::new("/no/compote-adi"), short());
        assert!(
            missing
                .err()
                .unwrap()
                .to_string()
                .contains("does not start")
        );
    }

    #[test]
    fn a_program_that_stops_answering_is_stopped() {
        let directory = folder();
        let request = Request::Open {
            identifier: [0; 16],
            state: vec![0; 4 << 20].into(),
        };
        for (name, expected) in [
            ("deaf", "did not answer in 1 seconds"),
            ("stops", "stopped before it answered: out of memory"),
        ] {
            let mut program = Program::start(&stand_in(directory.path(), name), short()).unwrap();
            let started = Instant::now();
            let error = program.ask(&request).err().unwrap().to_string();
            assert!(error.contains(expected), "{error}");
            assert!(started.elapsed() < Duration::from_secs(20), "{name}");
            assert!(program.child.wait().is_ok());
        }
    }

    #[test]
    fn the_program_gets_no_argument() {
        let directory = folder();
        let program = Program::start(&stand_in(directory.path(), "arguments"), short()).unwrap();
        assert_eq!(program.version, "0-arguments");
    }
}
