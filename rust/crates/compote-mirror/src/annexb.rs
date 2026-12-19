//! Finds where keyframes begin in an H.265 Annex B byte stream that arrives in chunks of
//! any size, so that a decoder can be (re)started on a keyframe.

/// The NAL unit type of a VPS, the first unit of a keyframe's access unit.
const VPS: u8 = 32;

#[derive(Debug, Default)]
pub struct VpsFinder {
    /// The last bytes of the previous chunk: a start code may straddle two chunks.
    tail: Vec<u8>,
}

impl VpsFinder {
    /// The index in `chunk` of the first byte (the NAL header) of the first VPS that
    /// starts in it, if any. Feed every chunk, in order.
    pub fn find(&mut self, chunk: &[u8]) -> Option<usize> {
        let carried = self.tail.len();
        let mut joined = std::mem::take(&mut self.tail);
        joined.extend_from_slice(chunk);
        // A NAL header follows the three bytes 00 00 01 (a 4-byte start code ends so too).
        let found = joined
            .windows(4)
            .position(|w| w[..3] == [0, 0, 1] && (w[3] >> 1) & 0x3f == VPS)
            .map(|i| i + 3 - carried);
        let keep = joined.len().min(3);
        self.tail = joined[joined.len() - keep..].to_vec();
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SC: [u8; 4] = [0, 0, 0, 1];

    fn chunk(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    #[test]
    fn finds_a_vps_after_a_p_frame() {
        let mut f = VpsFinder::default();
        // A TRAIL_R slice, then a VPS (header 0x40 0x01).
        let c = chunk(&[&SC, &[0x02, 0x01, 0xd0, 0x55], &SC, &[0x40, 0x01, 0x0c]]);
        assert_eq!(f.find(&c), Some(12));
    }

    #[test]
    fn a_vps_at_the_very_start() {
        let mut f = VpsFinder::default();
        assert_eq!(f.find(&chunk(&[&SC, &[0x40, 0x01]])), Some(4));
    }

    #[test]
    fn other_parameter_sets_and_slices_are_not_a_vps() {
        let mut f = VpsFinder::default();
        // SPS (0x42), PPS (0x44), IDR slice (0x28).
        let c = chunk(&[&SC, &[0x42, 0x01], &SC, &[0x44, 0x01], &SC, &[0x28, 0x01]]);
        assert_eq!(f.find(&c), None);
    }

    #[test]
    fn a_start_code_split_across_chunks() {
        let mut f = VpsFinder::default();
        assert_eq!(f.find(&[0x02, 0x01, 0xd0, 0x00, 0x00]), None);
        assert_eq!(f.find(&[0x00, 0x01, 0x40, 0x01]), Some(2));
        let mut f = VpsFinder::default();
        assert_eq!(f.find(&[0x02, 0x00, 0x00, 0x00, 0x01]), None);
        assert_eq!(f.find(&[0x40, 0x01]), Some(0));
    }

    #[test]
    fn a_vps_header_byte_in_slice_data_is_not_a_start() {
        let mut f = VpsFinder::default();
        assert_eq!(
            f.find(&chunk(&[&SC, &[0x02, 0x01, 0x40, 0x01, 0x00, 0x40]])),
            None
        );
    }
}
