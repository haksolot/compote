//! Where the time of a touch goes (`mirror-stream --timing`, TASK-4ad9): microseconds of the
//! wall clock, which compote-mirror shares, printed as `mirror-timing` events. Off, each
//! measuring point costs the reading of a flag.

use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use idevice::core_device::rtcp::PT_SENDER_REPORT;
use serde_json::{Value, json};

static ON: AtomicBool = AtomicBool::new(false);
/// The last packets given to the USB pipe: when each was queued, and when it had gone.
static USB: Mutex<VecDeque<(u64, u64)>> = Mutex::new(VecDeque::new());
const USB_KEPT: usize = 512;
/// Seconds between 1900, where NTP counts from, and 1970.
const NTP_TO_UNIX: u64 = 2_208_988_800;

pub fn start() {
    ON.store(true, Ordering::Relaxed);
}

/// Now, or `None` when timing is off.
pub fn stamp() -> Option<u64> {
    ON.load(Ordering::Relaxed).then(now)
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_micros() as u64
}

/// A packet queued then has gone through the USB pipe.
pub fn usb_written(queued: Option<u64>) {
    let Some(queued) = queued else { return };
    let mut usb = USB.lock().unwrap_or_else(|e| e.into_inner());
    if usb.len() == USB_KEPT {
        usb.pop_front();
    }
    usb.push_back((queued, now()));
}

/// When the last packet queued between `read` and `sent` had gone: the touch report's.
fn gone(usb: &VecDeque<(u64, u64)>, read: u64, sent: u64) -> Option<u64> {
    let of_touch = |(queued, _): &&(u64, u64)| (read..=sent).contains(queued);
    usb.iter().rev().find(of_touch).map(|(_, gone)| *gone)
}

/// The event of an input line read at `read` and handed to the connection at `sent`. To be
/// asked for a little later: `usb` is null until the packet has gone, or when it goes through
/// another program or over Wi-Fi.
pub fn input(line: &str, read: u64, sent: u64) -> Value {
    let usb = USB.lock().unwrap_or_else(|e| e.into_inner());
    json!({"event": "mirror-timing", "input": line, "read": read, "sent": sent,
        "usb": gone(&usb, read, sent)})
}

/// The event of a sender report, the device's own pairing of its wall clock and the RTP
/// one: `clock` in microseconds, `rtp`, and when it `arrived`.
pub fn report(rtcp: &[u8], arrived: u64) -> Option<Value> {
    let mut rest = rtcp;
    while rest.len() >= 4 {
        let length = (usize::from(u16::from_be_bytes([rest[2], rest[3]])) + 1) * 4;
        let packet = rest.get(..length)?;
        if packet[1] == PT_SENDER_REPORT && length >= 20 {
            let word = |i: usize| {
                u64::from(u32::from_be_bytes([
                    packet[i],
                    packet[i + 1],
                    packet[i + 2],
                    packet[i + 3],
                ]))
            };
            let seconds = word(8).checked_sub(NTP_TO_UNIX)?;
            let clock = seconds * 1_000_000 + ((word(12) * 1_000_000) >> 32);
            return Some(
                json!({"event": "mirror-timing", "clock": clock, "rtp": word(16),
                "arrived": arrived}),
            );
        }
        rest = &rest[length..];
    }
    None
}

/// A picture written to stdout. `number` counts those written, from 0.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub number: usize,
    pub rtp: u32,
    /// When its first and last packets came.
    pub first: u64,
    pub last: u64,
    pub packets: usize,
    pub bytes: usize,
}

impl Picture {
    pub fn event(&self, written: u64) -> Value {
        json!({"event": "mirror-timing", "picture": self.number, "rtp": self.rtp,
            "first": self.first, "last": self.last, "written": written,
            "packets": self.packets, "bytes": self.bytes})
    }
}

/// Follows the packets of the pictures. Give it each packet, then the stream it let out.
#[derive(Default)]
pub struct Pictures {
    current: Option<Picture>,
    written: usize,
}

impl Pictures {
    pub fn packet(&mut self, rtp: u32, bytes: usize, at: u64) {
        let current = self.current.get_or_insert(Picture {
            number: 0,
            rtp,
            first: at,
            last: at,
            packets: 0,
            bytes: 0,
        });
        if current.rtp != rtp {
            *current = Picture {
                rtp,
                first: at,
                packets: 0,
                bytes: 0,
                ..*current
            };
        }
        current.last = at;
        current.packets += 1;
        current.bytes += bytes;
    }

    /// The picture that `out`, about to be written, contains: whole units, so a picture's
    /// first slice is seen whole. compote-mirror counts the same way what it reads.
    pub fn picture(&mut self, out: &[u8]) -> Option<Picture> {
        // 00 00 01, the two-byte header of a slice (types 0 to 31), then the bit that says
        // it is its picture's first.
        let begun = out
            .windows(6)
            .filter(|w| w[..3] == [0, 0, 1] && (w[3] >> 1) & 0x3f <= 31 && w[5] & 0x80 != 0)
            .count();
        let number = self.written + begun.checked_sub(1)?;
        self.written += begun;
        Some(Picture {
            number,
            ..self.current.clone()?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sender_report_is_read_behind_another_packet() {
        let mut rtcp = vec![0x80, 201, 0, 1, 0, 0, 0, 9];
        rtcp.extend([0x80, 200, 0, 6, 0, 0, 0, 1]);
        // 2026-12-22 00:00:00 UTC and a half.
        rtcp.extend((1_797_897_600u32.wrapping_add(NTP_TO_UNIX as u32)).to_be_bytes());
        rtcp.extend(0x8000_0000u32.to_be_bytes());
        rtcp.extend(24_000u32.to_be_bytes());
        rtcp.extend([0; 8]);
        let event = report(&rtcp, 7).unwrap();
        assert_eq!(event["clock"], 1_797_897_600_500_000u64);
        assert_eq!(event["rtp"], 24_000);
        assert_eq!(event["arrived"], 7);
        assert_eq!(report(&rtcp[..8], 7), None);
        assert_eq!(report(&rtcp[..20], 7), None);
    }

    #[test]
    fn the_packet_of_a_touch_is_the_last_queued_before_it_was_sent() {
        let usb = [(10, 12), (20, 25), (30, 31), (50, 60)].into();
        assert_eq!(gone(&usb, 15, 40), Some(31));
        assert_eq!(gone(&usb, 32, 40), None);
    }

    #[test]
    fn a_picture_has_the_times_of_its_packets() {
        let slice = [0, 0, 0, 1, 0x02, 0x01, 0xd0, 0x55];
        let mut pictures = Pictures::default();
        pictures.packet(1, 100, 10);
        assert_eq!(pictures.picture(&slice).unwrap().number, 0);
        pictures.packet(2, 100, 26);
        assert_eq!(pictures.picture(&[]), None);
        pictures.packet(2, 50, 29);
        let expected = Picture {
            number: 1,
            rtp: 2,
            first: 26,
            last: 29,
            packets: 2,
            bytes: 150,
        };
        assert_eq!(pictures.picture(&slice), Some(expected));
        // A closing delimiter alone begins no picture.
        assert_eq!(pictures.picture(&[0, 0, 0, 1, 0x46, 0x01, 0x50]), None);
    }
}
