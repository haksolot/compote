//! AirDrop over any stream, and the AWDL link that carries it, over any radio (ADR-2653).
//!
//! - [`Sender`] and [`Receiver`] make a transfer, each over the streams it is given.
//! - [`DiscoverRequest`], [`DiscoverResponse`], [`AskRequest`] and [`AskResponse`] are the
//!   binary plists of `POST /Discover` and `POST /Ask`.
//! - [`Upload`] unpacks the body of `POST /Upload` as it arrives, [`ArchiveWriter`] makes one:
//!   an odc cpio archive inside gzip or DVZip.
//! - [`awdl`] is the link: frames, election and schedule, behind a trait that sends and receives
//!   802.11 frames.
//! - [`net`] is what runs over the link, inside the program: IPv6, TCP and mDNS. Its
//!   [`Finder`](net::Finder) finds the receivers near, and its streams carry a transfer.
//! - `radio`, on Linux, is the computer's own Wi-Fi card for the link, taken and given back.
//! - `ble`, on Linux and Windows, is the Bluetooth advertisement that wakes AirDrop on the devices
//!   near.
//!
//! Anyone near can send these, before any authentication. Whatever comes from the other
//! device is refused with an [`Error`] when it is malformed: nothing panics, no size it
//! announces is allocated, and an upload that is refused leaves no file. The names in a
//! message are checked to be safe as file names, but they and every other string are still
//! the sender's words: escape them before showing them, and never open a link unasked.
//!
//! The formats were learned from owly's specification (MIT, <https://github.com/t4t5/owly>,
//! `docs/SPEC.md`), itself drawn from the CISPA paper "Protocol Prying" (arXiv 2606.26967).
//! Only the frames of [`awdl`] were checked against a real device's, in owly's captures. What
//! owly itself leaves open, or was assumed, is marked "Unverified".

mod archive;
pub mod awdl;
#[cfg(any(target_os = "linux", windows))]
pub mod ble;
mod bplist;
mod compression;
mod cpio;
mod http;
mod messages;
mod names;
pub mod net;
#[cfg(target_os = "linux")]
pub mod radio;
mod receive;
mod receiver;
mod sender;
mod tls;
mod transfer;

pub use archive::ArchiveWriter;
pub use compression::Compression;
pub use messages::{
    AskFile, AskForm, AskRequest, AskResponse, DiscoverRequest, DiscoverResponse, Offer,
};
pub use receive::{Limits, Upload};
pub use receiver::{Answer, Received, Receiver};
pub use sender::{Sender, UploadBody};
pub use transfer::{Device, TransferError};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid message: {0}")]
    Message(&'static str),
    #[error("{0:?} is not a safe file name")]
    UnsafeName(String),
    #[error("{0:?} is there twice, or differs from another name only by case")]
    Duplicate(String),
    #[error("{0:?} is neither a plain file nor a directory")]
    NotAFile(String),
    #[error("{0:?} was not in the request the user accepted")]
    NotListed(String),
    #[error("invalid archive: {0}")]
    Archive(&'static str),
    #[error("invalid compressed data: {0}")]
    Compressed(&'static str),
    #[error("the archive is over the limit")]
    TooLarge,
    #[error("the archive is not complete")]
    Incomplete,
    #[error("the upload was already refused")]
    Refused,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
