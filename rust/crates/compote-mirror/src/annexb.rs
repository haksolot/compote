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

/// Counts the pictures that begin in an Annex B stream arriving in chunks: a picture
/// begins with its first slice segment (a VCL NAL unit, types 0-31, whose
/// first_slice_segment_in_pic_flag is set).
#[derive(Debug, Default)]
pub struct PictureCounter {
    /// The last bytes of the previous chunk: a start code and slice header may straddle.
    tail: Vec<u8>,
}

impl PictureCounter {
    /// How many pictures begin in `chunk`. Feed every chunk, in order.
    pub fn count(&mut self, chunk: &[u8]) -> usize {
        let mut joined = std::mem::take(&mut self.tail);
        joined.extend_from_slice(chunk);
        // 00 00 01, a two-byte NAL header of a VCL type, then the slice header's first
        // byte, whose top bit is first_slice_segment_in_pic_flag. Six bytes, and the tail
        // keeps five, so a match is never counted twice.
        let count = joined
            .windows(6)
            .filter(|w| w[..3] == [0, 0, 1] && (w[3] >> 1) & 0x3f <= 31 && w[5] & 0x80 != 0)
            .count();
        let keep = joined.len().min(5);
        self.tail = joined[joined.len() - keep..].to_vec();
        count
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    const SC: [u8; 4] = [0, 0, 0, 1];
    const AUD: [u8; 3] = [0x46, 0x01, 0x50];

    #[test]
    fn one_picture_per_first_slice() {
        let mut c = PictureCounter::default();
        // AUD, TRAIL_R first slice (0x02 0x01, flag byte 0xd0), then the closing AUD.
        let p = [&SC[..], &AUD, &SC, &[0x02, 0x01, 0xd0, 0x55], &SC, &AUD].concat();
        assert_eq!(c.count(&p), 1);
        assert_eq!(c.count(&[p.clone(), p].concat()), 2);
    }

    #[test]
    fn a_keyframe_counts_once_and_parameter_sets_dont() {
        let mut c = PictureCounter::default();
        // VPS, SPS, PPS, IDR_N_LP first slice (0x28 0x01, flag set).
        let k = [
            &SC[..],
            &[0x40, 0x01, 0x0c],
            &SC,
            &[0x42, 0x01, 0x01],
            &SC,
            &[0x44, 0x01, 0xc0],
            &SC,
            &[0x28, 0x01, 0xaf],
        ]
        .concat();
        assert_eq!(c.count(&k), 1);
    }

    #[test]
    fn a_second_slice_of_the_same_picture_doesnt_count() {
        let mut c = PictureCounter::default();
        // Flag byte with its top bit clear: not the first slice segment.
        assert_eq!(c.count(&[&SC[..], &[0x02, 0x01, 0x4d]].concat()), 0);
    }

    #[test]
    fn a_slice_header_split_across_chunks() {
        let mut c = PictureCounter::default();
        assert_eq!(c.count(&[0x11, 0x00, 0x00, 0x00, 0x01, 0x02]), 0);
        assert_eq!(c.count(&[0x01, 0xd0, 0x99]), 1);
        let mut c = PictureCounter::default();
        assert_eq!(c.count(&[0x11, 0x00, 0x00]), 0);
        assert_eq!(c.count(&[0x01, 0x02, 0x01, 0xd0]), 1);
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
