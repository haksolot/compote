//! What Apple's code did on 2026-12-24 with made-up identities, a fixed time and fixed
//! randomness, when Unicorn was still part of compote (`recorded.txt`): every call it made to the
//! virtual Darwin with its registers, and every answer it gave. The same input must go on giving
//! the same bytes, or the identities that people have saved could stop working.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use compote_adi::{Host, Server};
use compote_adi_protocol::{Fields, Reply, Request, Result};
use compote_anisette::{Anisette, FORMER_MODEL, MODEL, default_anisette_directory};
use sha2::{Digest, Sha256};

struct Recording {
    random: u64,
    calls: u64,
    trace: Sha256,
}

struct Recorder(RefCell<Recording>);

impl Recorder {
    fn registers(&self, register: &dyn Fn(u8) -> u64) {
        let trace = &mut self.0.borrow_mut().trace;
        for index in (0..8).chain([30]) {
            trace.update(register(index).to_le_bytes());
        }
    }
}

impl Host for Recorder {
    /// xorshift64*
    fn random(&self, data: &mut [u8]) -> Result<()> {
        let random = &mut self.0.borrow_mut().random;
        for byte in data {
            *random ^= *random >> 12;
            *random ^= *random << 25;
            *random ^= *random >> 27;
            *byte = (random.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 56) as u8;
        }
        Ok(())
    }

    /// 2026-12-01T00:00:00.123456Z
    fn time(&self) -> Duration {
        Duration::new(1_796_083_200, 123_456_000)
    }

    fn calling(&self, name: &str, register: &dyn Fn(u8) -> u64) {
        self.0.borrow_mut().calls += 1;
        self.0.borrow_mut().trace.update(name.as_bytes());
        self.registers(register);
    }

    fn called(&self, register: &dyn Fn(u8) -> u64) {
        self.registers(register);
    }
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

/// Asks `requests` as compote does, through the bytes of the protocol, and describes the answer
/// to the last one, or the first error.
fn record(name: &str, anisette: &Anisette, requests: &[Request]) -> String {
    let recorder = Rc::new(Recorder(RefCell::new(Recording {
        random: 0x9e37_79b9_7f4a_7c15,
        calls: 0,
        trace: Sha256::new(),
    })));
    let mut server = Server::new(recorder.clone());
    let mut ask = |request: &Request| {
        let mut bytes = vec![];
        request.fields().write(&mut bytes).unwrap();
        let request_read = Request::parse(Fields::read(&mut &bytes[..]).unwrap().unwrap()).unwrap();
        bytes.clear();
        let reply = server.answer(request_read);
        reply.fields().write(&mut bytes).unwrap();
        Reply::parse(request, Fields::read(&mut &bytes[..]).unwrap().unwrap())
    };
    for request in anisette.preparation() {
        ask(&request).unwrap();
    }
    let mut outcome = String::new();
    for request in requests {
        match ask(request) {
            Ok(Reply::Otp {
                machine_id,
                password,
                state,
            }) => outcome = format!("{} {} {}", hex(&machine_id), hex(&password), hex(&state)),
            Ok(Reply::Started { answer, .. }) => outcome = format!("cpim {}", hex(&answer)),
            Ok(_) => {}
            Err(error) => {
                outcome = format!("{:?} {error}", error.adi_status());
                break;
            }
        }
    }
    let recording = recorder.0.borrow();
    format!(
        "{name}\n  {outcome}\n  {} calls, SHA-256 {}\n",
        recording.calls,
        hex(&recording.trace.clone().finalize())
    )
}

#[test]
fn apple_s_code_does_what_it_did() {
    let directory = default_anisette_directory().map(|d| Anisette::assets_directory(&d));
    if !directory.is_some_and(|d| d.is_dir()) {
        eprintln!("skipped: no Apple assets in the cache");
        return;
    }
    let anisette = Anisette::load().unwrap();
    let open = |state: &[u8]| Request::Open {
        identifier: [0x42; 16],
        state: state.to_vec().into(),
    };
    let mut text = String::new();
    let made_up: Vec<u8> = (0..=255).collect();
    let states: [(&str, &[u8]); 3] = [
        ("no state", &[]),
        ("a state of four bytes", &[8, 1, 16, 1]),
        ("a state of 256 bytes", &made_up),
    ];
    for (label, state) in states {
        for model in [MODEL, FORMER_MODEL] {
            text += &record(
                &format!("one-time password, {label}, {model}"),
                &anisette.clone().with_model(model),
                &[open(state), Request::Otp],
            );
        }
    }
    for length in [1usize, 64, 256, 1024] {
        let challenge: Vec<u8> = (0..length).map(|i| (i * 7) as u8).collect();
        let start = Request::Start {
            challenge: challenge.into(),
        };
        text += &record(
            &format!("provisioning, a challenge of {length} bytes"),
            &anisette,
            &[open(&[]), start],
        );
    }
    let recorded = include_str!("recorded.txt").replace("\r\n", "\n");
    assert_eq!(text, recorded);
}
