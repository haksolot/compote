//! Follows the interface orientation of the app in front. The video says nothing of it: with
//! an app in landscape it keeps its size, the picture lying on its side (TASK-b133). So
//! SpringBoard is asked again and again, apart from the session, which only reads the
//! latest answer: a question without an answer (seen once, for 12 s) holds nothing up.

use std::future::Future;
use std::time::Duration;

use idevice::{
    RsdService,
    rsd::RsdHandshake,
    springboardservices::{InterfaceOrientation, SpringBoardServicesClient},
    tcp::handle::AdapterHandle,
};
use tokio::sync::watch;

use super::events::Orientation;

/// Between an answer and the next question. An answer takes some 30 ms: a turn is seen
/// about half a second after it at worst, for two small messages a second.
const EVERY: Duration = Duration::from_millis(500);
/// How long an answer, and the connection if there is none, may take.
const LIMIT: Duration = Duration::from_secs(2);

pub trait Source: Send {
    /// The orientation now, or `None` when it can't be known this time. Dropped when it
    /// takes too long.
    fn ask(&mut self) -> impl Future<Output = Option<Orientation>> + Send;
}

/// Asks `source` until nobody reads the answers any more. The last answer stands while
/// there is no other.
pub async fn follow(mut source: impl Source, answers: watch::Sender<Option<Orientation>>) {
    while !answers.is_closed() {
        if let Ok(Some(now)) = tokio::time::timeout(LIMIT, source.ask()).await {
            answers.send_if_modified(|last| last.replace(now) != Some(now));
        }
        tokio::time::sleep(EVERY).await;
    }
}

/// SpringBoard, connected to when asked, again after a failure.
pub struct SpringBoard {
    handle: AdapterHandle,
    handshake: RsdHandshake,
    client: Option<SpringBoardServicesClient>,
}

impl SpringBoard {
    pub fn new(handle: AdapterHandle, handshake: RsdHandshake) -> Self {
        SpringBoard {
            handle,
            handshake,
            client: None,
        }
    }
}

impl Source for SpringBoard {
    async fn ask(&mut self) -> Option<Orientation> {
        // Taken out while it is asked: given up halfway, or failed, it is not used again,
        // since a late answer would pass for that to the next question.
        let mut client = match self.client.take() {
            Some(client) => client,
            None => SpringBoardServicesClient::connect_rsd(&mut self.handle, &mut self.handshake)
                .await
                .ok()?,
        };
        let answer = client.get_interface_orientation().await.ok()?;
        self.client = Some(client);
        match answer {
            InterfaceOrientation::Portrait => Some(Orientation::Portrait),
            InterfaceOrientation::PortraitUpsideDown => Some(Orientation::PortraitUpsideDown),
            InterfaceOrientation::LandscapeLeft => Some(Orientation::LandscapeLeft),
            InterfaceOrientation::LandscapeRight => Some(Orientation::LandscapeRight),
            InterfaceOrientation::Unknown => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use tokio::time::Instant;

    /// Each answer with the time it takes; then portrait for ever.
    struct Script(VecDeque<(u64, Option<Orientation>)>);

    impl Source for Script {
        async fn ask(&mut self) -> Option<Orientation> {
            let (ms, answer) = self
                .0
                .pop_front()
                .unwrap_or((30, Some(Orientation::Portrait)));
            tokio::time::sleep(Duration::from_millis(ms)).await;
            answer
        }
    }

    /// The changes read from `script`, each with when it was, in ms.
    async fn changes(
        script: &[(u64, Option<Orientation>)],
        wanted: usize,
    ) -> Vec<(u128, Orientation)> {
        let (tx, mut rx) = watch::channel(None);
        let start = Instant::now();
        tokio::spawn(follow(Script(script.iter().copied().collect()), tx));
        let mut seen = Vec::new();
        while seen.len() < wanted && rx.changed().await.is_ok() {
            let answer = *rx.borrow_and_update();
            seen.push((start.elapsed().as_millis(), answer.unwrap()));
        }
        seen
    }

    #[tokio::test(start_paused = true)]
    async fn a_turn_there_and_back_is_seen_within_the_next_question() {
        use Orientation::{LandscapeRight, Portrait};
        let script = [
            (30, Some(Portrait)),
            (30, Some(Portrait)),
            (30, Some(LandscapeRight)),
            (30, Some(LandscapeRight)),
        ];
        assert_eq!(
            changes(&script, 3).await,
            [(30, Portrait), (1090, LandscapeRight), (2150, Portrait)]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn no_answer_is_given_up_and_the_last_one_stands() {
        use Orientation::{LandscapeLeft, Portrait};
        let script = [
            (30, Some(LandscapeLeft)),
            (12_000, Some(Portrait)),
            (30, None),
            (30, Some(LandscapeLeft)),
        ];
        // 530 + 2000 given up, 3030 + 30 refused, 3560 + 30 the same, 4090 + 30 portrait.
        assert_eq!(
            changes(&script, 2).await,
            [(30, LandscapeLeft), (4120, Portrait)]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn it_stops_when_nobody_listens() {
        let (tx, rx) = watch::channel(None);
        drop(rx);
        let done = follow(Script(VecDeque::new()), tx);
        assert!(
            tokio::time::timeout(Duration::from_secs(5), done)
                .await
                .is_ok()
        );
    }
}
