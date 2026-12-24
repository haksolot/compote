//! What the iPhone does itself with a watch app, once its iOS app is updated: read in the
//! iPhone's log, as nothing else says when it is over. Its daemon appconduitd sends its own
//! copy to the watch, or removes the app from it. compote stays away meanwhile: with compote's
//! transfer beside it, that install was seen to stay stuck for 5 minutes.
//!
//! The words are those of iOS 27.3. Should they change, a silence is still a silence, and with
//! no log at all compote waits for a fixed time.

use std::{cell::Cell, convert::Infallible, future::pending};

use anyhow::Result;
use tokio::time::{Duration, Instant};

use super::{
    relay::{Phone, Waits},
    wire::within,
};

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Nothing,
    Installing,
    Removing,
    /// Its install failed. What it makes of the app comes a little later.
    Failed,
}

/// From the failure of the iPhone's install to the state it then notes.
const AFTER_FAILURE: Duration = Duration::from_secs(3);

/// The iPhone's work on one app.
pub struct Work<'a> {
    /// The watch app's bundle ID.
    app: &'a str,
    waits: Waits,
    start: Instant,
    /// Since when the log is read. None before, and once it can't be.
    heard: Cell<Option<Instant>>,
    deaf: Cell<bool>,
    state: Cell<State>,
    /// The last line about the app.
    last: Cell<Option<Instant>>,
    ended: Cell<Option<Instant>>,
}

impl<'a> Work<'a> {
    pub fn new(app: &'a str, waits: Waits) -> Self {
        Work {
            app,
            waits,
            start: Instant::now(),
            heard: Cell::new(None),
            deaf: Cell::new(false),
            state: Cell::new(State::Nothing),
            last: Cell::new(None),
            ended: Cell::new(None),
        }
    }

    /// Reads the log for as long as it is polled.
    pub async fn follow(&self, phone: &impl Phone) -> Infallible {
        let _ = self.read(phone).await;
        self.deaf.set(true);
        pending().await
    }

    async fn read(&self, phone: &impl Phone) -> Result<Infallible> {
        let mut log = within(self.waits.read, phone.log()).await?;
        self.heard.set(Some(Instant::now()));
        loop {
            self.hear(&log.next().await?);
        }
    }

    fn hear(&self, line: &str) {
        // The process comes before the level: Dec 24 12:00:00 Name appconduitd(Library)[1] <Notice>: ...
        let process = line.split(" <").next().unwrap_or_default();
        if !process.contains(" appconduitd") || !names(line, self.app) {
            return;
        }
        let now = Instant::now();
        self.last.set(Some(now));
        let says = |words: &str| line.contains(words);
        if says("so removing from watch") {
            self.state.set(State::Removing);
        } else if says("Setting state to installed") || says("Setting state to removed") {
            self.state.set(State::Nothing);
            self.ended.set(Some(now));
        } else if self.state.get() == State::Removing {
            // The removal ends its install too: only the state noted ends the removal.
        } else if says("Failed to install app") {
            self.state.set(State::Failed);
        } else if says("Dequeued install operation") || says("Sending install start") {
            self.state.set(State::Installing);
        }
    }

    /// When its last work ended.
    fn ended(&self) -> Option<Instant> {
        match (self.state.get(), self.last.get()) {
            (State::Failed, Some(at)) => Some(at + AFTER_FAILURE),
            _ => self.ended.get(),
        }
    }

    /// Whether it does nothing on the watch, as far as is known: it ended, or didn't begin.
    pub fn is_over(&self) -> bool {
        let now = Instant::now();
        if self.deaf.get() {
            return now >= self.start + self.waits.unheard;
        }
        let Some(heard) = self.heard.get() else {
            return false;
        };
        match (self.state.get(), self.ended()) {
            (State::Installing | State::Removing, _) => false,
            (_, Some(ended)) => now >= ended + self.waits.settle,
            (_, None) => now >= self.last.get().unwrap_or(heard) + self.waits.quiet,
        }
    }

    /// Whether to try again, after the watch refused at `refused` what was begun at `start`:
    /// the iPhone's work ended since, or it is long enough to look.
    pub fn is_worth_a_try(&self, start: Instant, refused: Instant) -> bool {
        let now = Instant::now();
        let pause = match self.deaf.get() {
            true => self.waits.again_unheard,
            false => self.waits.again,
        };
        let ended = self.ended().is_some_and(|ended| ended >= start);
        ended && self.is_over() || now >= refused + pause
    }
}

/// Whether `line` names the bundle ID `app`, and not only one that begins with it.
fn names(line: &str, app: &str) -> bool {
    let goes_on = |rest: &str| {
        let mut rest = rest.chars();
        let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '-');
        match rest.next() {
            Some('.') => part(rest.next()),
            first => part(first),
        }
    };
    line.match_indices(app)
        .any(|(at, _)| !goes_on(&line[at + app.len()..]))
}

#[cfg(test)]
mod tests {
    use super::{super::WAITS, *};

    const APP: &str = "TEAM.dev.example.hello.watchkitapp";

    fn hear(work: &Work, process: &str, words: &str) {
        work.hear(&format!(
            "Dec 24 12:00:00 iPhone {process}[1] <Notice>: {words}"
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn only_the_iphone_s_daemon_on_this_app_is_heard() {
        let work = Work::new(APP, WAITS);
        for (process, words) in [
            (
                "powerd",
                format!("appconduitd: Sending install start {APP}"),
            ),
            ("appconduitd(M)", "other.app: Sending install start".into()),
            ("appconduitd(M)", format!("{APP}2: Sending install start")),
            (
                "appconduitd(M)",
                format!("{APP}.ext: Sending install start"),
            ),
        ] {
            hear(&work, process, &words);
            assert_eq!(work.state.get(), State::Nothing, "{process} {words}");
        }
        hear(
            &work,
            "appconduitd(M)",
            &format!("{APP}: Sending install start"),
        );
        assert_eq!(work.state.get(), State::Installing);
    }

    /// The order of the lines, as the iPhone's log gave them.
    #[tokio::test(start_paused = true)]
    async fn its_work_is_over_once_it_notes_the_state_of_the_app() {
        // Its own copy, refused by the watch. Then a removal, which ends its install first.
        for (first, last) in [
            ("Sending install start", "Setting state to installed for"),
            (
                "app is no longer trusted so removing from watch",
                "Setting state to removed for",
            ),
        ] {
            let work = Work::new(APP, WAITS);
            work.heard.set(Some(Instant::now()));
            hear(&work, "appconduitd(M)", &format!("{APP}: {first}"));
            tokio::time::sleep(Duration::from_secs(60)).await;
            assert!(!work.is_over(), "{first}");
            hear(
                &work,
                "appconduitd(M)",
                &format!("Failed to install app {APP} : Error"),
            );
            // A removal still goes on, however long after.
            if first.contains("removing") {
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
            assert!(!work.is_over(), "{first}");
            hear(&work, "appconduitd(M)", &format!("{last} {APP}"));
            tokio::time::sleep(WAITS.settle).await;
            assert!(work.is_over(), "{first}");
        }
        // The state isn't always noted.
        let work = Work::new(APP, WAITS);
        work.heard.set(Some(Instant::now()));
        hear(
            &work,
            "appconduitd(M)",
            &format!("Failed to install app {APP} : Error"),
        );
        tokio::time::sleep(AFTER_FAILURE + WAITS.settle).await;
        assert!(work.is_over());
    }
}
