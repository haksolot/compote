//! The program itself, started as compote starts it. What needs Apple's files uses those in
//! compote's cache, and is skipped without them, as on CI.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use compote_adi_protocol::{Fields, Request};
use compote_anisette::{Anisette, Error, default_anisette_directory};

const PROGRAM: &str = env!("CARGO_BIN_EXE_compote-adi");

fn anisette() -> Option<Anisette> {
    let directory = Anisette::assets_directory(&default_anisette_directory()?);
    if !directory.is_dir() {
        eprintln!("skipped: no Apple assets in {}", directory.display());
        return None;
    }
    Some(Anisette::load().expect("the cached assets load"))
}

#[test]
fn an_identity_that_is_not_provisioned_is_reported_as_such() {
    let Some(anisette) = anisette() else { return };
    let mut context = anisette
        .open_in(Path::new(PROGRAM), [0x42; 16], &[])
        .expect("ADI starts");
    // Twice: an error does not end the program.
    for _ in 0..2 {
        let error = context.request_otp().unwrap_err();
        assert!(error.is_not_provisioned(), "{error}");
        assert_eq!(error.adi_status(), Some(Error::NOT_PROVISIONED));
    }
    let error = context
        .provision(&[7; 64], |_| panic!("no challenge was accepted"))
        .unwrap_err();
    assert_eq!(error.adi_status(), Some(-45031), "{error}");
}

#[test]
fn it_says_what_it_is_and_refuses_what_is_no_request() {
    let run = |arguments: &[&str], input: &[u8]| {
        let mut child = Command::new(PROGRAM)
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input);
        child.wait_with_output().unwrap()
    };
    let version = run(&["--version"], b"");
    let text = String::from_utf8(version.stdout).unwrap();
    assert!(text.starts_with("compote-adi v") && text.contains("GNU General Public License"));

    assert!(run(&[], b"").status.success());
    let junk = run(&[], b"GET / HTTP/1.1\r\n\r\n");
    assert_eq!(junk.status.code(), Some(1));
    let mut request = vec![];
    Request::Otp.fields().write(&mut request).unwrap();
    assert!(run(&[], &request).status.success());
}

/// Not a test: a compote that asks for an identity, then waits to be killed.
#[test]
#[ignore = "started by compote_adi_ends_with_a_compote_that_is_killed"]
fn a_compote_to_kill() {
    if std::env::var_os("COMPOTE_TEST_TO_KILL").is_none() {
        return;
    }
    let mut child = Command::new(PROGRAM).stdin(Stdio::piped()).spawn().unwrap();
    let input = child.stdin.as_mut().unwrap();
    if let Some(anisette) = anisette() {
        for request in anisette.preparation() {
            request.fields().write(input).unwrap();
        }
        let open = Request::Open {
            identifier: [0x42; 16],
            state: vec![].into(),
        };
        open.fields().write(input).unwrap();
    }
    eprintln!("ready");
    std::thread::sleep(Duration::from_secs(120));
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn compote_adi_ends_with_a_compote_that_is_killed() {
    let mut compote = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "a_compote_to_kill", "--nocapture"])
        .env("COMPOTE_TEST_TO_KILL", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    fn read_until(words: &str, mut from: impl Read) {
        let mut said = vec![];
        while !String::from_utf8_lossy(&said).contains(words) {
            let mut byte = [0];
            assert_eq!(from.read(&mut byte).unwrap(), 1, "it did not say {words}");
            said.push(byte[0]);
        }
    }
    read_until("ready", compote.stderr.as_mut().unwrap());
    // compote-adi started too, and shares this pipe.
    let mut output = compote.stdout.take().unwrap();
    read_until("compote-adi 1 v", &mut output);
    compote.kill().unwrap();
    compote.wait().unwrap();
    // compote-adi holds the other end of this pipe: it closes once the program is gone.
    let killed = Instant::now();
    output.read_to_end(&mut vec![]).unwrap();
    assert!(killed.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_request_with_missing_fields_gets_an_error() {
    let mut child = Command::new(PROGRAM)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(b"\x01\0\0\0\x04\0\0\0open").unwrap();
    Request::Otp.fields().write(&mut input).unwrap();
    let mut output = std::io::BufReader::new(child.stdout.take().unwrap());
    let greeting = compote_adi_protocol::read_greeting(&mut output).unwrap();
    assert_eq!(greeting.unwrap().0, compote_adi_protocol::PROTOCOL);
    for expected in ["without its 2 fields", "No identity is open"] {
        let fields = Fields::read(&mut output).unwrap().unwrap();
        let error = compote_adi_protocol::Reply::parse(&Request::Otp, fields);
        let error = error.err().unwrap().to_string();
        assert!(error.contains(expected), "{error}");
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}
