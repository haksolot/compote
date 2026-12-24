//! compote starts this program and talks to it over its standard input and output: see
//! compote-adi-protocol/README.md.

use std::io::{self, BufReader, IsTerminal, Write};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc;

use compote_adi::{Server, System};
use compote_adi_protocol::{Fields, PROTOCOL, Request, greeting};

/// Apple's code calls from one guest machine into another, each on this stack.
const STACK: usize = 16 << 20;

fn version() -> &'static str {
    option_env!("COMPOTE_BUILD_VERSION").unwrap_or(concat!("v", env!("CARGO_PKG_VERSION")))
}

fn main() -> ExitCode {
    if std::env::args_os().len() > 1 || io::stdin().is_terminal() {
        println!(
            "compote-adi {} (protocol {PROTOCOL})\n\
             compote starts this program by itself, to run Apple's ADI code in Unicorn.\n\
             It is free software under the GNU General Public License, version 2, without any\n\
             warranty. Its source is published with every release of compote:\n\
             https://github.com/haksolot/compote/releases",
            version()
        );
        return ExitCode::SUCCESS;
    }
    let (sender, requests) = mpsc::sync_channel(1);
    let worker = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || work(requests));
    if let Err(error) = worker {
        eprintln!("cannot start a thread: {error}");
        return ExitCode::FAILURE;
    }
    // Read here all the time, even while Apple's code runs: when compote ends or is killed, its
    // end of the pipe closes, and the program with it.
    let mut input = BufReader::new(io::stdin().lock());
    let code = loop {
        match Fields::read(&mut input) {
            Ok(Some(fields)) => {
                if sender.send(fields).is_err() {
                    break 1;
                }
            }
            Ok(None) => break 0,
            Err(error) => {
                eprintln!("{error}");
                break 1;
            }
        }
    };
    std::process::exit(code)
}

fn work(requests: mpsc::Receiver<Fields<'static>>) {
    let run = || -> io::Result<()> {
        let mut output = io::stdout().lock();
        output.write_all(greeting(version()).as_bytes())?;
        output.flush()?;
        let mut server = Server::new(Rc::new(System));
        for fields in requests {
            let reply = match Request::parse(fields) {
                Ok(request) => server.answer(request),
                Err(error) => compote_adi_protocol::Reply::Error(error),
            };
            reply.fields().write(&mut output)?;
        }
        Ok(())
    };
    // A panic ends the program too, instead of leaving compote to wait.
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
    std::process::exit(i32::from(!matches!(ended, Ok(Ok(())))));
}
