//! Radiotap (radiotap.org), the header that Linux puts before each frame a monitor interface
//! hears, and wants before each it is to send.

/// The fields read, by their bit: where each is aligned, and its size.
const TIME: (u32, usize, usize) = (0, 8, 8);
const FLAGS: (u32, usize, usize) = (1, 1, 1);
/// Another word of fields follows.
const MORE: u32 = 31;

/// In the flags: the frame has its FCS, and the FCS is wrong.
const HAS_FCS: u8 = 0x10;
const BAD_FCS: u8 = 0x40;

/// The frame without its header and its FCS. `None` when it was damaged on the air, or the
/// header is malformed.
pub fn read(bytes: &[u8]) -> Option<&[u8]> {
    let [version, _, a, b] = *bytes.first_chunk()?;
    let (header, frame) = bytes.split_at_checked(u16::from_le_bytes([a, b]).into())?;
    if version != 0 {
        return None;
    }
    let word = |at: usize| {
        header
            .get(at..)?
            .first_chunk()
            .map(|w| u32::from_le_bytes(*w))
    };
    let present = word(4)?;
    let mut at = 4;
    while word(at)? >> MORE & 1 != 0 {
        at += 4;
    }
    at += 4;
    if present >> TIME.0 & 1 != 0 {
        at = at.next_multiple_of(TIME.1) + TIME.2;
    }
    let mut flags = 0;
    if present >> FLAGS.0 & 1 != 0 {
        flags = *header.get(at)?;
    }
    match flags {
        f if f & BAD_FCS != 0 => None,
        f if f & HAS_FCS != 0 => frame.len().checked_sub(4).map(|end| &frame[..end]),
        _ => Some(frame),
    }
}

/// Goes before a frame to send: at 24 Mb/s, the rate that the link reckons with, once and with
/// no wait for an acknowledgement. A frame sent again after its slot would hold up the others.
/// Unverified: that an iPhone hears this rate as well as 12 Mb/s, which owly sends at.
pub const SEND: [u8; 12] = [
    0, 0, 12, 0, // version, padding, length
    0x04, 0x80, 0, 0, // the rate (bit 2) and the flags of what is sent (bit 15)
    48, 0, // in 500 kb/s, and padding
    0x08, 0, // no acknowledgement
];
