//! Input carried out by a task of its own, so that a gesture that lasts (a tap is held 50 ms,
//! a drag 300) doesn't stop the video meanwhile (TASK-4ad9).

use std::{
    future::Future,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use tokio::sync::mpsc::UnboundedReceiver;

use super::plan::Action;

/// Where actions go.
pub trait Hid: Send {
    /// Carries out one action other than a sleep; the error is the device's.
    fn act(&mut self, action: Action) -> impl Future<Output = Result<(), String>> + Send;
}

/// The actions of one input line.
pub struct Job {
    pub line: String,
    pub actions: Vec<Action>,
    /// When the line was read, if its timing is asked for.
    pub read: Option<u64>,
}

/// Carries out the jobs in their order until there are no more, skipping those left once
/// `stop` is set. `done` hears of each: what the device refused, if anything.
pub async fn perform(
    hid: &mut impl Hid,
    mut jobs: UnboundedReceiver<Job>,
    stop: &AtomicBool,
    mut done: impl FnMut(&Job, Result<(), String>),
) {
    while let Some(job) = jobs.recv().await {
        if stop.load(Ordering::Relaxed) {
            continue;
        }
        let mut result = Ok(());
        for &action in &job.actions {
            result = match action {
                Action::Sleep { ms } => {
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    Ok(())
                }
                action => hid.act(action).await,
            };
            if result.is_err() {
                break;
            }
        }
        done(&job, result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mirror::plan::{CONTACT, RELEASE};
    use tokio::{sync::mpsc, time::Instant};

    struct Fake {
        start: Instant,
        seen: Vec<(u128, Action)>,
        refuses: bool,
    }

    impl Hid for Fake {
        async fn act(&mut self, action: Action) -> Result<(), String> {
            self.seen.push((self.start.elapsed().as_millis(), action));
            if self.refuses {
                return Err("no".into());
            }
            Ok(())
        }
    }

    fn touch(state: u8) -> Action {
        Action::Touch { state, x: 1, y: 2 }
    }

    fn tap(line: &str) -> Job {
        Job {
            line: line.into(),
            actions: vec![touch(CONTACT), Action::Sleep { ms: 50 }, touch(RELEASE)],
            read: None,
        }
    }

    async fn run(refuses: bool, stop: bool) -> (Vec<(u128, Action)>, Vec<String>) {
        let (tx, rx) = mpsc::unbounded_channel();
        // Queued at once: whoever reads the lines doesn't wait for the gestures.
        tx.send(tap("one")).ok().unwrap();
        tx.send(tap("two")).ok().unwrap();
        drop(tx);
        let mut fake = Fake {
            start: Instant::now(),
            seen: Vec::new(),
            refuses,
        };
        let mut said = Vec::new();
        perform(&mut fake, rx, &AtomicBool::new(stop), |job, result| {
            said.push(format!("{} {result:?}", job.line));
        })
        .await;
        (fake.seen, said)
    }

    #[tokio::test(start_paused = true)]
    async fn gestures_follow_one_another_and_are_finished_at_the_end_of_input() {
        let (seen, said) = run(false, false).await;
        let expected = [
            (0, touch(CONTACT)),
            (50, touch(RELEASE)),
            (50, touch(CONTACT)),
            (100, touch(RELEASE)),
        ];
        // The paused clock rounds a sleep up to the next millisecond.
        assert_eq!(seen.len(), 4);
        for ((at, action), (when, what)) in seen.iter().zip(expected) {
            assert_eq!(*action, what);
            assert!((when..=when + 3).contains(at), "{at} for {when}");
        }
        assert_eq!(said, ["one Ok(())", "two Ok(())"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_ends_its_line_only() {
        let (seen, said) = run(true, false).await;
        assert_eq!(seen.len(), 2);
        assert_eq!(said, [r#"one Err("no")"#, r#"two Err("no")"#]);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_more_is_done_once_stopped() {
        assert_eq!(run(false, true).await, (vec![], vec![]));
    }
}
