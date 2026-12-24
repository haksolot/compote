//! What Apple's code did on 2026-12-24 with made-up identities, a fixed time and fixed
//! randomness (`recorded.txt`): every call it made to the virtual Darwin with its registers, and
//! every answer it gave. The same input must go on giving the same bytes, or the identities that
//! people have saved could stop working.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::engine::{Engine, Reg};

struct Recording {
    random: u64,
    calls: u64,
    trace: Sha256,
}

thread_local! {
    static RECORDING: RefCell<Option<Recording>> = const { RefCell::new(None) };
}

/// Fills `data` with the recorded randomness (xorshift64*); `false` when nothing is recorded.
pub fn random(data: &mut [u8]) -> bool {
    RECORDING.with_borrow_mut(|recording| {
        let Some(recording) = recording else {
            return false;
        };
        for byte in data {
            recording.random ^= recording.random >> 12;
            recording.random ^= recording.random << 25;
            recording.random ^= recording.random >> 27;
            *byte = (recording.random.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 56) as u8;
        }
        true
    })
}

/// 2026-12-01T00:00:00.123456Z, while recording.
pub fn time() -> Option<Duration> {
    RECORDING.with_borrow(|recording| {
        recording
            .as_ref()
            .map(|_| Duration::new(1_796_083_200, 123_456_000))
    })
}

/// Adds a call of Apple's code to the trace, with its arguments and where it returns; then, with
/// no name, the same registers once it is answered.
pub fn call(name: &str, engine: &Engine) {
    RECORDING.with_borrow_mut(|recording| {
        let Some(recording) = recording else { return };
        recording.calls += u64::from(!name.is_empty());
        recording.trace.update(name.as_bytes());
        for index in (0..8).chain([30]) {
            let value = engine.reg(Reg::X(index)).expect("a register");
            recording.trace.update(value.to_le_bytes());
        }
    });
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

/// Runs `operation` with the recorded time and randomness, and describes what happened.
fn record(name: &str, operation: impl FnOnce() -> String) -> String {
    RECORDING.set(Some(Recording {
        random: 0x9e37_79b9_7f4a_7c15,
        calls: 0,
        trace: Sha256::new(),
    }));
    let outcome = operation();
    let recording = RECORDING.take().unwrap();
    format!(
        "{name}\n  {outcome}\n  {} calls, SHA-256 {}\n",
        recording.calls,
        hex(&recording.trace.finalize())
    )
}

#[test]
fn apple_s_code_does_what_it_did() {
    use crate::{Anisette, default_anisette_directory};

    let directory = default_anisette_directory().map(|d| Anisette::assets_directory(&d));
    if !directory.is_some_and(|d| d.is_dir()) {
        eprintln!("skipped: no Apple assets in the cache");
        return;
    }
    let anisette = Anisette::load().unwrap();
    let mut text = String::new();
    let made_up: Vec<u8> = (0..=255).collect();
    let states: [(&str, &[u8]); 3] = [
        ("no state", &[]),
        ("a state of four bytes", &[8, 1, 16, 1]),
        ("a state of 256 bytes", &made_up),
    ];
    for (label, state) in states {
        for model in [crate::MODEL, crate::FORMER_MODEL] {
            let anisette = anisette.clone().with_model(model);
            text += &record(&format!("one-time password, {label}, {model}"), || {
                let context = match anisette.open([0x42; 16], state) {
                    Ok(context) => context,
                    Err(error) => return format!("open: {error}"),
                };
                match context.request_otp() {
                    Ok(otp) => format!(
                        "{} {} {}",
                        hex(&otp.machine_id),
                        hex(&otp.password),
                        hex(&otp.provisioning_state)
                    ),
                    Err(error) => format!("{:?} {error}", error.adi_status()),
                }
            });
        }
    }
    for length in [1usize, 64, 256, 1024] {
        let challenge: Vec<u8> = (0..length).map(|i| (i * 7) as u8).collect();
        text += &record(&format!("provisioning, a challenge of {length} bytes"), || {
            let mut answer = String::new();
            let end = anisette.provision([0x42; 16], &challenge, |cpim| {
                write!(answer, "cpim {} ", hex(cpim)).unwrap();
                Ok((vec![1; 64], vec![2; 64]))
            });
            match end {
                Ok(state) => answer + "state " + &hex(&state),
                Err(error) => format!("{answer}{:?} {error}", error.adi_status()),
            }
        });
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/recorded.txt");
    if std::env::var_os("COMPOTE_RECORD").is_some() {
        std::fs::write(path, &text).unwrap();
    }
    let recorded = std::fs::read_to_string(path).unwrap_or_default();
    assert_eq!(text, recorded.replace("\r\n", "\n"));
}
