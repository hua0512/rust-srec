use bytes_util::{BitReader, Error, Result};
use expgolomb::ReadExpGolomb;
use h26x::{CropWindow, chroma_subsampling};
use media_types::{Resolution, VideoGeometry};

use crate::profile_tier_level::{ProfileTierLevel, skip_general_constraints};
use crate::{NalUnitHeader, NalUnitType};

/// A sequence parameter set (7.3.2.4) up to its conformance window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sps {
    /// `sps_seq_parameter_set_id`, 0 to 15.
    pub sps_seq_parameter_set_id: u8,
    /// `sps_video_parameter_set_id`, or 0 for an SPS without a VPS.
    pub sps_video_parameter_set_id: u8,
    /// `sps_max_sublayers_minus1`, 0 to 6.
    pub sps_max_sublayers_minus1: u8,
    /// `sps_chroma_format_idc`: 0 for monochrome, then 4:2:0, 4:2:2 and 4:4:4.
    pub sps_chroma_format_idc: u8,
    /// `sps_log2_ctu_size_minus5`, 0 to 2.
    pub sps_log2_ctu_size_minus5: u8,
    /// The profile, tier and level, unless the SPS leaves them to its VPS.
    pub profile_tier_level: Option<ProfileTierLevel>,
    /// `sps_gdr_enabled_flag`: whether the stream may have gradual decoding
    /// refresh pictures.
    pub sps_gdr_enabled_flag: bool,
    /// `sps_ref_pic_resampling_enabled_flag`: whether pictures can refer to
    /// pictures of another size.
    pub sps_ref_pic_resampling_enabled_flag: bool,
    /// `sps_res_change_in_clvs_allowed_flag`: whether the picture size can change
    /// without a new sequence.
    pub sps_res_change_in_clvs_allowed_flag: bool,
    /// `sps_pic_width_max_in_luma_samples`, before cropping.
    pub sps_pic_width_max_in_luma_samples: u32,
    /// `sps_pic_height_max_in_luma_samples`, before cropping.
    pub sps_pic_height_max_in_luma_samples: u32,
    /// The part of a picture of the largest size that is shown, in chroma
    /// samples.
    pub sps_conformance_window: Option<CropWindow>,
}

impl Sps {
    /// Reads an SPS NAL unit, given with its header and without a start code.
    pub fn parse(nal: &[u8]) -> Result<Self> {
        if NalUnitHeader::parse(nal)?.nal_unit_type != NalUnitType::SPS {
            return Err(Error::Invalid("H.266 SPS header"));
        }
        let reader = &mut BitReader::rbsp(&nal[2..]);
        let sps_seq_parameter_set_id = reader.u8(4)?;
        let sps_video_parameter_set_id = reader.u8(4)?;
        let sps_max_sublayers_minus1 = reader.u8(3)?;
        let sps_chroma_format_idc = reader.u8(2)?;
        let sps_log2_ctu_size_minus5 = reader.u8(2)?;
        // sps_ptl_dpb_hrd_params_present_flag
        let profile_tier_level = if reader.flag()? {
            let sublayers = sps_max_sublayers_minus1 + 1;
            Some(ProfileTierLevel::read(
                reader,
                sublayers,
                skip_general_constraints,
            )?)
        } else {
            None
        };
        let sps_gdr_enabled_flag = reader.flag()?;
        let sps_ref_pic_resampling_enabled_flag = reader.flag()?;
        let sps_res_change_in_clvs_allowed_flag =
            sps_ref_pic_resampling_enabled_flag && reader.flag()?;
        let size = Resolution::new(reader.ue()?, reader.ue()?);
        let units = chroma_subsampling(sps_chroma_format_idc);
        let sps_conformance_window = CropWindow::read_optional(reader, size, units)?;
        Ok(Self {
            sps_seq_parameter_set_id,
            sps_video_parameter_set_id,
            sps_max_sublayers_minus1,
            sps_chroma_format_idc,
            sps_log2_ctu_size_minus5,
            profile_tier_level,
            sps_gdr_enabled_flag,
            sps_ref_pic_resampling_enabled_flag,
            sps_res_change_in_clvs_allowed_flag,
            sps_pic_width_max_in_luma_samples: size.width,
            sps_pic_height_max_in_luma_samples: size.height,
            sps_conformance_window,
        })
    }

    /// The largest picture size after cropping. The sample aspect ratio is not
    /// known, because it is in the VUI.
    pub fn geometry(&self) -> VideoGeometry {
        let size = Resolution::new(
            self.sps_pic_width_max_in_luma_samples,
            self.sps_pic_height_max_in_luma_samples,
        );
        let units = chroma_subsampling(self.sps_chroma_format_idc);
        let shown = self
            .sps_conformance_window
            .unwrap_or_default()
            .apply(size, units);
        VideoGeometry::new(shown.width, shown.height)
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;

    /// 4:2:2 with four sublayers of which two have a level, general constraint
    /// information with additional bits, two sub-profiles, reference picture
    /// resampling and a conformance window. It ends after the window. FFmpeg's
    /// `trace_headers` filter reads the same values.
    const CRAFTED: &[u8] =
        b"\x00\x79\x00\x75\x43\x53\xa0\x00\x00\x03\x00\x16\x96\x96\x96\x96\x81\xa0\xa0\x33\x43\x02\
        \x12\x34\x56\x78\x9a\xbc\xde\xf0\xc0\x03\xc0\x40\x04\x40\xc4\x84\x4a\x36";

    #[test]
    fn elements_up_to_the_conformance_window_are_read() {
        let sps = Sps::parse(CRAFTED).unwrap();
        let expected = Sps {
            sps_seq_parameter_set_id: 0,
            sps_video_parameter_set_id: 0,
            sps_max_sublayers_minus1: 3,
            sps_chroma_format_idc: 2,
            sps_log2_ctu_size_minus5: 2,
            profile_tier_level: Some(ProfileTierLevel {
                profile_idc: 33,
                tier_flag: true,
                level_idc: 83,
                frame_only_constraint_flag: true,
                multilayer_enabled_flag: false,
                sublayer_level_idc: vec![Some(67), None, Some(51)],
                sub_profile_idc: vec![0x1234_5678, 0x9abc_def0],
            }),
            sps_gdr_enabled_flag: true,
            sps_ref_pic_resampling_enabled_flag: true,
            sps_res_change_in_clvs_allowed_flag: false,
            sps_pic_width_max_in_luma_samples: 3840,
            sps_pic_height_max_in_luma_samples: 2176,
            sps_conformance_window: Some(CropWindow {
                left: 8,
                right: 16,
                top: 4,
                bottom: 12,
            }),
        };
        assert_eq!(sps, expected);
        assert_eq!(sps.geometry(), VideoGeometry::new(3792, 2160));
        for length in 0..CRAFTED.len() - 1 {
            assert_eq!(Sps::parse(&CRAFTED[..length]), Err(Error::UnexpectedEnd));
        }
    }

    #[test]
    fn profile_and_level_can_be_left_to_the_vps() {
        let sps = Sps::parse(b"\x00\x79\x01\x0c\x00\x0a\x02\x00\xb4\x50").unwrap();
        assert_eq!(sps.sps_video_parameter_set_id, 1);
        assert_eq!(sps.profile_tier_level, None);
        assert_eq!(sps.geometry(), VideoGeometry::new(1280, 720));
    }
}
