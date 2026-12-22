//! The receivers near.

use std::{collections::HashMap, io, sync::Arc, time::Duration};

use tokio::{
    task::JoinSet,
    time::{Instant, sleep_until},
};

use super::{Handle, PORT};
use crate::{Compression, DiscoverResponse, Sender, awdl::MacAddr};

/// How long a peer has to announce its service before [`PORT`] is tried.
const ANNOUNCE: Duration = Duration::from_secs(1);
/// A receiver refuses connections until it is woken, which can take many seconds.
const AGAIN: Duration = Duration::from_secs(2);
/// Peers asked at the same time.
const MAX_ASKED: usize = 8;

/// A receiver that wants to be shown to the user.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub node: MacAddr,
    pub port: u16,
    /// What it says of itself. No name in it is proof of who it is.
    pub receiver: DiscoverResponse,
    /// What it takes files in, going by its records.
    pub compression: Compression,
}

/// Looks for receivers: those that announce `_airdrop._tcp`, and, since these records can be
/// lost, every other peer of the link, on [`PORT`]. Each is asked who it is with `/Discover`.
pub struct Finder {
    network: Handle,
    sender: Arc<Sender>,
    asked: HashMap<MacAddr, Asked>,
    answers: JoinSet<(MacAddr, Option<Found>)>,
}

enum Asked {
    /// Not before this time, unless it announces a service.
    Later(Instant),
    /// It failed. Not before this time.
    Again(Instant),
    Now,
    Found,
}

impl Finder {
    pub fn new(network: Handle, sender: Arc<Sender>) -> Finder {
        network.0.state().start_finding();
        network.0.work.notify_one();
        Finder {
            network,
            sender,
            asked: HashMap::new(),
            answers: JoinSet::new(),
        }
    }

    /// The next receiver found. One is returned once, unless it leaves and comes back. This can
    /// be dropped at any time, and called again. It fails when the network is no more.
    pub async fn next(&mut self) -> io::Result<Found> {
        loop {
            let news = self.network.0.clone();
            let mut news = std::pin::pin!(news.news.notified());
            news.as_mut().enable();
            let next = self.ask()?;
            let wait = async {
                match next {
                    Some(next) => sleep_until(next).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                Some(answer) = self.answers.join_next() => {
                    let Ok((node, found)) = answer else {
                        continue;
                    };
                    let is_here = self.asked.contains_key(&node);
                    match found {
                        Some(found) if is_here => {
                            self.asked.insert(node, Asked::Found);
                            return Ok(found);
                        }
                        None if is_here => {
                            self.asked.insert(node, Asked::Again(Instant::now() + AGAIN));
                        }
                        _ => {}
                    }
                }
                () = news => {}
                () = wait => {}
            }
        }
    }

    /// Asks the peers whose time has come. When the next one's does.
    fn ask(&mut self) -> io::Result<Option<Instant>> {
        let services = self.network.0.state().services()?;
        self.asked.retain(|node, _| services.contains_key(node));
        let now = Instant::now();
        let mut next: Option<Instant> = None;
        for (node, service) in services {
            let asked = self.asked.entry(node);
            let asked = asked.or_insert(Asked::Later(now + ANNOUNCE));
            let at = match asked {
                Asked::Later(_) if service.port.is_some() => now,
                Asked::Later(at) | Asked::Again(at) => *at,
                Asked::Now | Asked::Found => continue,
            };
            if at > now {
                next = Some(next.map_or(at, |next| next.min(at)));
                continue;
            }
            if self.answers.len() >= MAX_ASKED {
                // The end of one of them calls this again.
                continue;
            }
            *asked = Asked::Now;
            let (network, sender) = (self.network.clone(), self.sender.clone());
            let port = service.port.unwrap_or(PORT);
            self.answers.spawn(async move {
                let receiver = async {
                    let stream = network.connect(node, port).await.ok()?;
                    let receiver = sender.discover(stream).await.ok()?;
                    receiver.receiver_computer_name.as_ref()?;
                    Some(receiver)
                };
                let found = receiver.await.map(|receiver| Found {
                    node,
                    port,
                    receiver,
                    compression: service.compression,
                });
                (node, found)
            });
        }
        Ok(next)
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        self.network.0.state().finders -= 1;
    }
}
