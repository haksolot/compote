//! Apple's ADI code, run in Unicorn: the part of compote under the GNU GPL version 2.
//!
//! Apple's code runs only inside isolated guest machines; host files, processes and credentials
//! are never exposed to it. This program opens no file and no connection: compote gives it
//! Apple's images, checked and prepared, over the protocol of `compote-adi-protocol`.

mod bytes;
mod engine;
mod error;
mod mac;
mod machine;
mod runtime;
mod services;

use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use compote_adi_protocol::{Error, Image, Reply, Request, Result, require};

use mac::Mac;
use runtime::AdiRuntime;

/// What Apple's code gets from outside: randomness and the time.
pub trait Host {
    fn random(&self, data: &mut [u8]) -> Result<()>;
    /// Since 1970.
    fn time(&self) -> Duration;
    /// Apple's code calls the service `name`, with these values in its registers.
    fn calling(&self, _name: &str, _register: &dyn Fn(u8) -> u64) {}
    /// The service has answered.
    fn called(&self, _register: &dyn Fn(u8) -> u64) {}
}

/// This computer.
pub struct System;

impl Host for System {
    fn random(&self, data: &mut [u8]) -> Result<()> {
        getrandom::fill(data).map_err(|e| Error::new(format!("No system randomness: {e}")))
    }

    fn time(&self) -> Duration {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
    }
}

/// Answers the requests of one process: one identity.
pub struct Server {
    host: Rc<dyn Host>,
    tables: Option<compote_adi_protocol::Mac>,
    images: Vec<Image>,
    runtime: Option<AdiRuntime>,
}

impl Server {
    pub fn new(host: Rc<dyn Host>) -> Self {
        Self {
            host,
            tables: None,
            images: vec![],
            runtime: None,
        }
    }

    pub fn answer(&mut self, request: Request) -> Reply {
        self.run(request).unwrap_or_else(Reply::Error)
    }

    fn run(&mut self, request: Request) -> Result<Reply> {
        let runtime = || {
            let runtime = self.runtime.as_ref();
            runtime.ok_or_else(|| Error::new("No identity is open"))
        };
        Ok(match request {
            Request::Mac(tables) => {
                self.tables = Some(tables.into_owned());
                Reply::Done
            }
            Request::Image(image) => {
                require(self.images.len() < 16, "Too many images")?;
                self.images.push(image.into_owned());
                Reply::Done
            }
            Request::Open { identifier, state } => {
                let tables = self.tables.take();
                let tables = tables.ok_or_else(|| Error::new("No virtual Mac was described"))?;
                let images = std::mem::take(&mut self.images);
                let mac = Rc::new(Mac::new(tables, images, self.host.clone())?);
                self.runtime = Some(AdiRuntime::new(identifier, &state, &mac)?);
                Reply::Done
            }
            Request::Otp => {
                let (machine_id, password, state) = runtime()?.request_otp()?;
                Reply::Otp {
                    machine_id,
                    password,
                    state,
                }
            }
            Request::Start { challenge } => {
                let (session, answer) = runtime()?.start_provisioning(&challenge)?;
                Reply::Started { session, answer }
            }
            Request::End { session, ptm, tk } => Reply::Ended {
                state: runtime()?.end_provisioning(session, &ptm, &tk)?,
            },
        })
    }
}
