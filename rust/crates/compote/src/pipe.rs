//! `compote ... | head`: when the reader of the output goes away, compote ends as other programs
//! do, without a panic message. `println!` panics on a closed pipe.

use std::panic::{self, AssertUnwindSafe};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set once a write to the output or the error output found its reader gone.
static CLOSED: AtomicBool = AtomicBool::new(false);

/// The status a shell gives for a program ended by SIGPIPE.
const SIGPIPE: u8 = 128 + 13;

/// Runs `main`. The panic still unwinds, so what must be cleaned up is.
pub fn guard(main: fn() -> ExitCode) -> ExitCode {
    let report = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let message = info.payload().downcast_ref::<String>();
        if message.is_some_and(|message| is_closed_pipe(message)) {
            CLOSED.store(true, Ordering::SeqCst);
        }
        // Also silent about the panics that this one causes in other threads.
        if !CLOSED.load(Ordering::SeqCst) {
            report(info);
        }
    }));
    let result = panic::catch_unwind(AssertUnwindSafe(main));
    if CLOSED.load(Ordering::SeqCst) {
        return ExitCode::from(SIGPIPE);
    }
    result.unwrap_or_else(|panic| panic::resume_unwind(panic))
}

/// The panic message of `print!` and `eprint!`, whose system error is in the user's language.
fn is_closed_pipe(message: &str) -> bool {
    let codes: &[&str] = if cfg!(windows) {
        // ERROR_BROKEN_PIPE and ERROR_NO_DATA.
        &["(os error 109)", "(os error 232)"]
    } else {
        // EPIPE.
        &["(os error 32)"]
    };
    message.starts_with("failed printing to std") && codes.iter().any(|c| message.ends_with(c))
}

#[cfg(test)]
mod tests {
    use super::is_closed_pipe;

    #[test]
    fn only_a_closed_pipe_is_silent() {
        let code = if cfg!(windows) { 232 } else { 32 };
        for stream in ["stdout", "stderr"] {
            assert!(is_closed_pipe(&format!(
                "failed printing to {stream}: Broken pipe (os error {code})"
            )));
        }
        // A full disk is worth saying.
        assert!(!is_closed_pipe(
            "failed printing to stdout: No space left on device (os error 28)"
        ));
        assert!(!is_closed_pipe(&format!("reading x (os error {code})")));
    }
}
