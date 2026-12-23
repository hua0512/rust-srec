use bytes_util::{BitReader, Error, Partial, Result};
use expgolomb::ReadExpGolomb;
use h26x::{CropWindow, chroma_subsampling};
use media_types::{ColourInfo, Resolution, VideoGeometry};

use crate::{NalUnitHeader, NalUnitType};

mod derived;
mod extensions;
mod hrd;
mod profile_tier_level;
mod ref_pics;
mod scaling_list;
mod vui;

pub use extensions::{
    Palette, Sps3dExtension, SpsMultilayerExtension, SpsRangeExtension, SpsSccExtension,
};
pub use hrd::{
    CpbParameters, HrdParameters, HrdSubLayer, SubPicCpbParameters, SubPicHrdParameters,
};
pub use profile_tier_level::{ProfileTierLevel, RangeConstraints};
pub use ref_pics::{LongTermRefPic, RefPic, ShortTermRefPicSet};
pub use scaling_list::ScalingListData;
pub use vui::{BitstreamRestriction, TimingInfo, VuiParameters};

/// A sequence parameter set of the base layer (7.3.2.2.1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sps {
    /// `sps_video_parameter_set_id`, 0 to 15.
    pub sps_video_parameter_set_id: u8,
    /// `sps_max_sub_layers_minus1`, 0 to 6.
    pub sps_max_sub_layers_minus1: u8,
    /// `sps_temporal_id_nesting_flag`
    pub sps_temporal_id_nesting_flag: bool,
    /// The general part of `profile_tier_level`, which holds for the whole
    /// stream.
    pub profile_tier_level: ProfileTierLevel,
    /// What `profile_tier_level` says about each sub-layer but the highest.
    /// Parts that are not present are inferred from the next higher sub-layer.
    pub sub_layer_profile_tier_levels: Vec<ProfileTierLevel>,
    /// `sps_seq_parameter_set_id`, 0 to 15.
    pub sps_seq_parameter_set_id: u8,
    /// `chroma_format_idc`: 0 for monochrome, then 4:2:0, 4:2:2 and 4:4:4.
    pub chroma_format_idc: u8,
    /// `separate_colour_plane_flag`: whether the three planes of 4:4:4 are coded
    /// like monochrome pictures.
    pub separate_colour_plane_flag: bool,
    /// `pic_width_in_luma_samples`, before cropping.
    pub pic_width_in_luma_samples: u32,
    /// `pic_height_in_luma_samples`, before cropping.
    pub pic_height_in_luma_samples: u32,
    /// The part of the picture that is shown, in chroma samples.
    pub conformance_window: Option<CropWindow>,
    /// `bit_depth_luma_minus8`, 0 to 8.
    pub bit_depth_luma_minus8: u8,
    /// `bit_depth_chroma_minus8`, 0 to 8.
    pub bit_depth_chroma_minus8: u8,
    /// `log2_max_pic_order_cnt_lsb_minus4`, 0 to 12.
    pub log2_max_pic_order_cnt_lsb_minus4: u8,
    /// The decoded picture buffer for each sub-layer. Without a
    /// `sps_sub_layer_ordering_info_present_flag` they are all like the highest.
    pub sub_layer_ordering: Vec<SubLayerOrdering>,
    /// `log2_min_luma_coding_block_size_minus3`, 0 to 3.
    pub log2_min_luma_coding_block_size_minus3: u8,
    /// `log2_diff_max_min_luma_coding_block_size`, 0 to 3.
    pub log2_diff_max_min_luma_coding_block_size: u8,
    /// `log2_min_luma_transform_block_size_minus2`, 0 to 3.
    pub log2_min_luma_transform_block_size_minus2: u8,
    /// `log2_diff_max_min_luma_transform_block_size`, 0 to 3.
    pub log2_diff_max_min_luma_transform_block_size: u8,
    /// `max_transform_hierarchy_depth_inter`, 0 to 4.
    pub max_transform_hierarchy_depth_inter: u8,
    /// `max_transform_hierarchy_depth_intra`, 0 to 4.
    pub max_transform_hierarchy_depth_intra: u8,
    /// `scaling_list_enabled_flag`. The default lists apply when it is set and
    /// there are no lists in `scaling_list_data`.
    pub scaling_list_enabled_flag: bool,
    /// What the `sps_scaling_list_data_present_flag` announces.
    pub scaling_list_data: Option<Box<ScalingListData>>,
    /// `amp_enabled_flag`: asymmetric motion partitions.
    pub amp_enabled_flag: bool,
    /// `sample_adaptive_offset_enabled_flag`
    pub sample_adaptive_offset_enabled_flag: bool,
    /// What the `pcm_enabled_flag` announces.
    pub pcm: Option<Pcm>,
    /// The short-term reference picture sets, 64 at most.
    pub short_term_ref_pic_sets: Vec<ShortTermRefPicSet>,
    /// `long_term_ref_pics_present_flag`
    pub long_term_ref_pics_present_flag: bool,
    /// The long-term reference pictures that slices can choose from, 32 at
    /// most.
    pub long_term_ref_pics: Vec<LongTermRefPic>,
    /// `sps_temporal_mvp_enabled_flag`
    pub sps_temporal_mvp_enabled_flag: bool,
    /// `strong_intra_smoothing_enabled_flag`
    pub strong_intra_smoothing_enabled_flag: bool,
    /// Video usability information (annex E).
    pub vui: Option<VuiParameters>,
    /// What the `sps_range_extension_flag` announces.
    pub range_extension: Option<SpsRangeExtension>,
    /// What the `sps_multilayer_extension_flag` announces.
    pub multilayer_extension: Option<SpsMultilayerExtension>,
    /// What the `sps_3d_extension_flag` announces.
    pub sps_3d_extension: Option<Sps3dExtension>,
    /// What the `sps_scc_extension_flag` announces.
    pub scc_extension: Option<SpsSccExtension>,
}

/// What the decoded picture buffer has to do for a sub-layer and those below it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SubLayerOrdering {
    /// `sps_max_dec_pic_buffering_minus1`: the size of the buffer in pictures.
    pub sps_max_dec_pic_buffering_minus1: u32,
    /// `sps_max_num_reorder_pics`: how many pictures can come before another one
    /// in decoding order and after it in output order.
    pub sps_max_num_reorder_pics: u32,
    /// `sps_max_latency_increase_plus1`
    pub sps_max_latency_increase_plus1: u32,
}

/// Coding blocks whose samples are not transformed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcm {
    /// `pcm_sample_bit_depth_luma_minus1`, 0 to 15.
    pub pcm_sample_bit_depth_luma_minus1: u8,
    /// `pcm_sample_bit_depth_chroma_minus1`, 0 to 15.
    pub pcm_sample_bit_depth_chroma_minus1: u8,
    /// `log2_min_pcm_luma_coding_block_size_minus3`, 0 to 2.
    pub log2_min_pcm_luma_coding_block_size_minus3: u8,
    /// `log2_diff_max_min_pcm_luma_coding_block_size`, 0 to 2.
    pub log2_diff_max_min_pcm_luma_coding_block_size: u8,
    /// `pcm_loop_filter_disabled_flag`
    pub pcm_loop_filter_disabled_flag: bool,
}

impl Sps {
    /// Reads an SPS NAL unit, given with its header and without a start code.
    ///
    /// The SPS of an enhancement layer is an error: it leaves out what it
    /// shares with the base layer, and it does not describe the picture that a
    /// player shows.
    pub fn parse(nal: &[u8]) -> Result<Self> {
        Self::parse_partial(nal)?.complete()
    }

    /// Reads an SPS NAL unit like [`parse`](Self::parse). An error after the bit
    /// depths keeps what comes before it.
    pub fn parse_partial(nal: &[u8]) -> Result<Partial<Self>> {
        let header = NalUnitHeader::parse(nal)?;
        if header.nal_unit_type != NalUnitType::SPS || header.nuh_layer_id != 0 {
            return Err(Error::Invalid("H.265 SPS header"));
        }
        let mut reader = BitReader::rbsp(&nal[2..]);
        let sps = Self::read_picture_format(&mut reader)?;
        Ok(Partial::read(sps, |sps| {
            sps.read_coding_tools(&mut reader)?;
            // vui_parameters_present_flag
            if reader.flag()? {
                let sub_layers = sps.sps_max_sub_layers_minus1 + 1;
                sps.vui
                    .insert(VuiParameters::default())
                    .read(&mut reader, sub_layers)?;
            }
            // sps_extension_present_flag
            if reader.flag()? {
                sps.read_extensions(&mut reader)?;
            }
            Ok(())
        }))
    }

    /// Reads up to `bit_depth_chroma_minus8`.
    fn read_picture_format(reader: &mut BitReader) -> Result<Self> {
        let mut sps = Self {
            sps_video_parameter_set_id: reader.u8(4)?,
            sps_max_sub_layers_minus1: reader.u8(3)?,
            sps_temporal_id_nesting_flag: reader.flag()?,
            ..Self::default()
        };
        if sps.sps_max_sub_layers_minus1 > 6 {
            return Err(Error::Invalid("sps_max_sub_layers_minus1"));
        }
        sps.profile_tier_level = ProfileTierLevel::read(reader)?;
        sps.sub_layer_profile_tier_levels =
            profile_tier_level::read_sub_layers(reader, sps.sps_max_sub_layers_minus1)?
                .resolve(sps.profile_tier_level);
        sps.sps_seq_parameter_set_id = reader.ue_max_u8(15, "sps_seq_parameter_set_id")?;
        sps.chroma_format_idc = reader.ue_max_u8(3, "chroma_format_idc")?;
        sps.separate_colour_plane_flag = sps.chroma_format_idc == 3 && reader.flag()?;
        sps.pic_width_in_luma_samples = reader.ue()?;
        sps.pic_height_in_luma_samples = reader.ue()?;
        sps.conformance_window =
            CropWindow::read_optional(reader, sps.picture_size(), sps.crop_units())?;
        sps.bit_depth_luma_minus8 = reader.ue_max_u8(8, "bit_depth_luma_minus8")?;
        sps.bit_depth_chroma_minus8 = reader.ue_max_u8(8, "bit_depth_chroma_minus8")?;
        Ok(sps)
    }

    /// Reads on from `log2_max_pic_order_cnt_lsb_minus4` to
    /// `strong_intra_smoothing_enabled_flag`.
    fn read_coding_tools(&mut self, reader: &mut BitReader) -> Result<()> {
        self.log2_max_pic_order_cnt_lsb_minus4 =
            reader.ue_max_u8(12, "log2_max_pic_order_cnt_lsb_minus4")?;
        self.read_sub_layer_ordering(reader)?;

        self.log2_min_luma_coding_block_size_minus3 =
            reader.ue_max_u8(3, "log2_min_luma_coding_block_size_minus3")?;
        self.log2_diff_max_min_luma_coding_block_size =
            reader.ue_max_u8(3, "log2_diff_max_min_luma_coding_block_size")?;
        self.log2_min_luma_transform_block_size_minus2 =
            reader.ue_max_u8(3, "log2_min_luma_transform_block_size_minus2")?;
        self.log2_diff_max_min_luma_transform_block_size =
            reader.ue_max_u8(3, "log2_diff_max_min_luma_transform_block_size")?;
        self.max_transform_hierarchy_depth_inter =
            reader.ue_max_u8(4, "max_transform_hierarchy_depth_inter")?;
        self.max_transform_hierarchy_depth_intra =
            reader.ue_max_u8(4, "max_transform_hierarchy_depth_intra")?;

        self.scaling_list_enabled_flag = reader.flag()?;
        // sps_scaling_list_data_present_flag
        if self.scaling_list_enabled_flag && reader.flag()? {
            self.scaling_list_data = Some(ScalingListData::read(reader)?);
        }
        self.amp_enabled_flag = reader.flag()?;
        self.sample_adaptive_offset_enabled_flag = reader.flag()?;
        // pcm_enabled_flag
        if reader.flag()? {
            self.pcm = Some(Pcm {
                pcm_sample_bit_depth_luma_minus1: reader.u8(4)?,
                pcm_sample_bit_depth_chroma_minus1: reader.u8(4)?,
                log2_min_pcm_luma_coding_block_size_minus3: reader
                    .ue_max_u8(2, "log2_min_pcm_luma_coding_block_size_minus3")?,
                log2_diff_max_min_pcm_luma_coding_block_size: reader
                    .ue_max_u8(2, "log2_diff_max_min_pcm_luma_coding_block_size")?,
                pcm_loop_filter_disabled_flag: reader.flag()?,
            });
        }

        ShortTermRefPicSet::read_all(reader, &mut self.short_term_ref_pic_sets)?;
        self.long_term_ref_pics_present_flag = reader.flag()?;
        if self.long_term_ref_pics_present_flag {
            let poc_lsb_bits = u32::from(self.log2_max_pic_order_cnt_lsb_minus4) + 4;
            LongTermRefPic::read_all(reader, poc_lsb_bits, &mut self.long_term_ref_pics)?;
        }
        self.sps_temporal_mvp_enabled_flag = reader.flag()?;
        self.strong_intra_smoothing_enabled_flag = reader.flag()?;
        Ok(())
    }

    fn read_sub_layer_ordering(&mut self, reader: &mut BitReader) -> Result<()> {
        let sub_layers = usize::from(self.sps_max_sub_layers_minus1) + 1;
        // sps_sub_layer_ordering_info_present_flag
        let present = if reader.flag()? { sub_layers } else { 1 };
        for _ in 0..present {
            self.sub_layer_ordering.push(SubLayerOrdering {
                sps_max_dec_pic_buffering_minus1: reader.ue()?,
                sps_max_num_reorder_pics: reader.ue()?,
                sps_max_latency_increase_plus1: reader.ue()?,
            });
        }
        self.sub_layer_ordering
            .resize(sub_layers, self.sub_layer_ordering[0]);
        Ok(())
    }

    /// Reads the flags after `sps_extension_present_flag` and the extensions.
    /// Decoders ignore the data that `sps_extension_4bits` announces.
    fn read_extensions(&mut self, reader: &mut BitReader) -> Result<()> {
        let range = reader.flag()?;
        let multilayer = reader.flag()?;
        let three_d = reader.flag()?;
        let scc = reader.flag()?;
        // sps_extension_4bits
        reader.skip(4)?;
        if range {
            self.range_extension = Some(SpsRangeExtension::read(reader)?);
        }
        if multilayer {
            self.multilayer_extension = Some(SpsMultilayerExtension::read(reader)?);
        }
        if three_d {
            self.sps_3d_extension = Some(Sps3dExtension::read(reader)?);
        }
        if scc {
            self.scc_extension = Some(SpsSccExtension::read(reader, self)?);
        }
        Ok(())
    }

    /// The size of a picture before cropping.
    const fn picture_size(&self) -> Resolution {
        Resolution::new(
            self.pic_width_in_luma_samples,
            self.pic_height_in_luma_samples,
        )
    }

    /// The units of the conformance and default display windows, which are not
    /// affected by separate colour planes: both are 1 for 4:4:4.
    const fn crop_units(&self) -> (u32, u32) {
        chroma_subsampling(self.chroma_format_idc)
    }

    /// Cropped picture size and sample aspect ratio.
    pub fn geometry(&self) -> VideoGeometry {
        VideoGeometry {
            coded: self
                .conformance_window
                .unwrap_or_default()
                .apply(self.picture_size(), self.crop_units()),
            sar: self
                .vui
                .as_ref()
                .and_then(|vui| vui.display.sample_aspect_ratio()),
            ..VideoGeometry::new(0, 0)
        }
    }

    /// Colour properties, or `None` when the SPS does not have any.
    pub fn colour(&self) -> Option<ColourInfo> {
        self.vui.as_ref()?.display.colour()
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests;
