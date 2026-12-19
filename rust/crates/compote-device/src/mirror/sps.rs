//! The picture size an HEVC sequence parameter set declares.

/// Width and height of the decoded picture an SPS NAL unit (header included) declares,
/// after its conformance window. `None` if the NAL unit is not an SPS or is truncated.
pub fn picture_size(nal: &[u8]) -> Option<(u32, u32)> {
    const SPS: u8 = 33;
    if nal.len() < 3 || (nal[0] >> 1) & 0x3f != SPS {
        return None;
    }
    let rbsp = unescape(&nal[2..]);
    let mut r = Bits {
        data: &rbsp,
        pos: 0,
    };
    r.skip(4)?; // sps_video_parameter_set_id
    let sub_layers = r.bits(3)? as usize; // sps_max_sub_layers_minus1
    r.skip(1)?; // sps_temporal_id_nesting_flag
    // profile_tier_level: the general profile (88 bits) and level (8 bits)...
    r.skip(96)?;
    // ...then per sub-layer presence flags, padded to eight entries, and their data.
    let mut present = Vec::new();
    for _ in 0..sub_layers {
        present.push((r.bits(1)? == 1, r.bits(1)? == 1));
    }
    if sub_layers > 0 {
        r.skip(2 * (8 - sub_layers))?;
    }
    for (profile, level) in present {
        r.skip(if profile { 88 } else { 0 } + if level { 8 } else { 0 })?;
    }
    r.ue()?; // sps_seq_parameter_set_id
    let chroma_format_idc = r.ue()?;
    if chroma_format_idc == 3 {
        r.skip(1)?; // separate_colour_plane_flag
    }
    let width = r.ue()?;
    let height = r.ue()?;
    if r.bits(1)? == 1 {
        // Conformance window offsets, in chroma sample units.
        let (sub_w, sub_h) = match chroma_format_idc {
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        };
        let (left, right, top, bottom) = (r.ue()?, r.ue()?, r.ue()?, r.ue()?);
        let crop_w = sub_w * (left + right);
        let crop_h = sub_h * (top + bottom);
        return Some((width.checked_sub(crop_w)?, height.checked_sub(crop_h)?));
    }
    Some((width, height))
}

/// Removes the emulation-prevention bytes (`00 00 03` -> `00 00`).
fn unescape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for &b in data {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.pos / 8)?;
        let bit = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(bit as u32)
    }

    fn bits(&mut self, n: usize) -> Option<u32> {
        (0..n).try_fold(0, |acc, _| Some((acc << 1) | self.bit()?))
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        if self.pos + n > self.data.len() * 8 {
            return None;
        }
        self.pos += n;
        Some(())
    }

    /// Unsigned Exp-Golomb.
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The SPS an iPhone 15 Pro on iOS 27.3 sent in TASK-1d2a; ffprobe reads it as
    /// 1184x2576 with no conformance window. It contains an emulation-prevention byte.
    const IPHONE_SPS: [u8; 63] = [
        0x42, 0x01, 0x11, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0xb0, 0x00, 0x00, 0x03, 0x00, 0x00,
        0x03, 0x00, 0x96, 0x48, 0x00, 0x94, 0x20, 0x02, 0x84, 0x58, 0x80, 0xce, 0xe4, 0x52, 0x18,
        0xb9, 0xfc, 0x4f, 0xc2, 0xfe, 0x86, 0xfd, 0x43, 0xfe, 0xa8, 0x23, 0xf5, 0x50, 0x4f, 0xea,
        0xa8, 0x2b, 0xf5, 0x55, 0x05, 0xfe, 0xaa, 0xa8, 0x33, 0xf5, 0x55, 0x52, 0x9b, 0x81, 0x01,
        0x01, 0x00, 0x40,
    ];

    #[test]
    fn reads_the_iphone_sps() {
        assert_eq!(picture_size(&IPHONE_SPS), Some((1184, 2576)));
    }

    #[test]
    fn rejects_other_nal_units() {
        // The PPS from the same stream.
        assert_eq!(
            picture_size(&[0x44, 0x01, 0x48, 0x07, 0x2f, 0x05, 0xb2, 0x40]),
            None
        );
    }

    #[test]
    fn rejects_a_truncated_sps() {
        assert_eq!(picture_size(&IPHONE_SPS[..14]), None);
        assert_eq!(picture_size(&[]), None);
    }
}

/// What a chunk of Annex B output carries that matters for the geometry events.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Scan {
    /// The picture size of the last SPS in the chunk.
    pub sps_size: Option<(u32, u32)>,
    /// Whether the chunk holds a slice of a keyframe (an IRAP picture).
    pub keyframe: bool,
    /// Whether the chunk holds a VPS, the first NAL unit of a keyframe's access unit.
    pub vps: bool,
}

/// Looks through Annex B output (4-byte start codes, as the depacketizer writes them).
pub fn scan(annexb: &[u8]) -> Scan {
    const START: [u8; 4] = [0, 0, 0, 1];
    let mut found = Scan::default();
    let starts: Vec<usize> = annexb
        .windows(4)
        .enumerate()
        .filter(|(_, w)| *w == START)
        .map(|(i, _)| i + 4)
        .collect();
    for (n, &begin) in starts.iter().enumerate() {
        let end = starts.get(n + 1).map_or(annexb.len(), |next| next - 4);
        let Some(nal) = annexb.get(begin..end) else {
            continue;
        };
        let Some(&header) = nal.first() else { continue };
        match (header >> 1) & 0x3f {
            32 => found.vps = true,
            33 => found.sps_size = picture_size(nal).or(found.sps_size),
            16..=21 => found.keyframe = true,
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod scan_tests {
    use super::*;

    fn annexb(nals: &[&[u8]]) -> Vec<u8> {
        nals.iter()
            .flat_map(|n| [&[0u8, 0, 0, 1][..], n].concat())
            .collect()
    }

    #[test]
    fn finds_the_sps_and_a_keyframe() {
        let sps = tests_fixture();
        // VPS header, the SPS, PPS header, an IDR_N_LP slice header (type 20).
        let chunk = annexb(&[
            &[0x40, 0x01, 0x0c],
            &sps,
            &[0x44, 0x01, 0xc0],
            &[0x28, 0x01, 0xaf],
        ]);
        assert_eq!(
            scan(&chunk),
            Scan {
                sps_size: Some((1184, 2576)),
                keyframe: true,
                vps: true
            }
        );
    }

    #[test]
    fn a_vps_alone_starts_a_keyframe() {
        let chunk = annexb(&[&[0x40, 0x01, 0x0c, 0x01]]);
        assert_eq!(
            scan(&chunk),
            Scan {
                sps_size: None,
                keyframe: false,
                vps: true
            }
        );
    }

    #[test]
    fn a_p_frame_is_neither() {
        // AUD (type 35) then a TRAIL_R slice (type 1).
        let chunk = annexb(&[&[0x46, 0x01, 0x50], &[0x02, 0x01, 0xd0]]);
        assert_eq!(scan(&chunk), Scan::default());
    }

    #[test]
    fn empty_output() {
        assert_eq!(scan(&[]), Scan::default());
    }

    fn tests_fixture() -> Vec<u8> {
        vec![
            0x42, 0x01, 0x11, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0xb0, 0x00, 0x00, 0x03, 0x00,
            0x00, 0x03, 0x00, 0x96, 0x48, 0x00, 0x94, 0x20, 0x02, 0x84, 0x58, 0x80, 0xce, 0xe4,
            0x52, 0x18, 0xb9, 0xfc, 0x4f, 0xc2, 0xfe, 0x86, 0xfd, 0x43, 0xfe, 0xa8, 0x23, 0xf5,
            0x50, 0x4f, 0xea, 0xa8, 0x2b, 0xf5, 0x55, 0x05, 0xfe, 0xaa, 0xa8, 0x33, 0xf5, 0x55,
            0x52, 0x9b, 0x81, 0x01, 0x01, 0x00, 0x40,
        ]
    }
}
