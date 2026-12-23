//! The framing of the GDB remote protocol: `$<payload>#<two digits>`, with `+` and `-` between
//! packets while they are acknowledged, and a lone 0x03 to interrupt. `$` and `#` are escaped
//! inside a payload.

/// `payload` as a packet.
pub fn packet(payload: &[u8]) -> Vec<u8> {
    let sum = payload
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    let mut packet = Vec::with_capacity(payload.len() + 4);
    packet.push(b'$');
    packet.extend_from_slice(payload);
    packet.extend_from_slice(format!("#{sum:02x}").as_bytes());
    packet
}

/// The payload of `piece`, unless it is a byte between packets.
pub fn payload(piece: &[u8]) -> Option<&[u8]> {
    match piece {
        [b'$' | b'%', payload @ .., b'#', _, _] => Some(payload),
        _ => None,
    }
}

/// `bytes` as binary data of a payload.
pub fn escape(bytes: &[u8]) -> Vec<u8> {
    let mut escaped = Vec::with_capacity(bytes.len() + bytes.len() / 16);
    for &byte in bytes {
        if matches!(byte, b'#' | b'$' | b'}' | b'*') {
            escaped.extend_from_slice(&[b'}', byte ^ 0x20]);
        } else {
            escaped.push(byte);
        }
    }
    escaped
}

pub fn unescape(payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(payload.len());
    let mut payload = payload.iter();
    while let Some(&byte) = payload.next() {
        match byte {
            b'}' => bytes.extend(payload.next().map(|escaped| escaped ^ 0x20)),
            byte => bytes.push(byte),
        }
    }
    bytes
}

/// `payload`, debugserver's answer to `qSupported`, without the compressions it offers: the
/// proxy reads the packets, and answers most of the large ones itself.
pub fn uncompressed(payload: &[u8]) -> Vec<u8> {
    let kept: Vec<&[u8]> = payload
        .split(|byte| *byte == b';')
        .filter(|feature| !feature.starts_with(b"SupportedCompressions="))
        .collect();
    kept.join(&b';')
}

/// Cuts a stream into whole packets and the single bytes between them, changing nothing.
#[derive(Default)]
pub struct Splitter {
    /// The packet that isn't complete yet.
    packet: Vec<u8>,
    /// How many of its last bytes are the `#` and the checksum.
    end: usize,
}

impl Splitter {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut pieces = Vec::new();
        for &byte in bytes {
            if self.packet.is_empty() && !matches!(byte, b'$' | b'%') {
                pieces.push(vec![byte]);
                continue;
            }
            self.packet.push(byte);
            if self.end > 0 || byte == b'#' {
                self.end += 1;
            }
            if self.end == 3 {
                self.end = 0;
                pieces.push(std::mem::take(&mut self.packet));
            }
        }
        pieces
    }
}

/// Whether the packet lldb sends lets the app run until debugserver says that it stopped.
pub fn resumes(payload: &[u8]) -> bool {
    payload.starts_with(b"vCont;") || matches!(payload.first(), Some(b'c' | b's' | b'C' | b'S'))
}

/// Whether what debugserver sends while the app runs says that it doesn't anymore. Anything
/// but its output and JSON messages: a stop can also come compressed.
pub fn stops(payload: &[u8]) -> bool {
    // With compression on, N comes before what isn't compressed.
    let payload = payload.strip_prefix(b"N").unwrap_or(payload);
    !(payload.starts_with(b"O") || payload.starts_with(b"JSON"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_a_stream_wherever_it_is_received() {
        let stream = b"+$OK#9a\x03$T05a#b$#00-$#00";
        let expected: Vec<&[u8]> = vec![
            b"+",
            b"$OK#9a",
            b"\x03",
            b"$T05a#b$",
            b"#",
            b"0",
            b"0",
            b"-",
            b"$#00",
        ];
        for size in 1..stream.len() {
            let mut splitter = Splitter::default();
            let pieces: Vec<_> = stream.chunks(size).flat_map(|c| splitter.feed(c)).collect();
            assert_eq!(pieces, expected, "{size}");
        }
        assert_eq!(payload(b"$OK#9a"), Some(&b"OK"[..]));
        assert_eq!(payload(b"$#00"), Some(&b""[..]));
        assert_eq!(payload(b"+"), None);
        assert_eq!(packet(b"OK"), b"$OK#9a");
    }

    #[test]
    fn escapes_binary_data() {
        let bytes: Vec<u8> = (0..=255).collect();
        let escaped = escape(&bytes);
        assert_eq!(escaped.len(), 260);
        assert!(!escaped.contains(&b'#') && !escaped.contains(&b'$'));
        assert_eq!(unescape(&escaped), bytes);
        assert_eq!(unescape(b"a}"), b"a");
        let features = b"PacketSize=20000;SupportedCompressions=lzfse,zlib-deflate;x+";
        assert_eq!(uncompressed(features), b"PacketSize=20000;x+");
    }

    #[test]
    fn knows_when_the_app_runs() {
        for packet in ["c", "vCont;c", "vCont;s:a1;c", "C05", "s"] {
            assert!(resumes(packet.as_bytes()), "{packet}");
        }
        for packet in ["vCont?", "qC", "Z0,1000,4", "?", "D", ""] {
            assert!(!resumes(packet.as_bytes()), "{packet}");
        }
        for packet in ["T05thread:a1;", "W00", "X09", "E08", "C1f4:x", "NT05"] {
            assert!(stops(packet.as_bytes()), "{packet}");
        }
        for packet in ["O6869", "NO6869", "JSON-async:{}"] {
            assert!(!stops(packet.as_bytes()), "{packet}");
        }
    }
}
