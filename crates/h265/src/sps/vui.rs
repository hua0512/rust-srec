use bytes_util::{BitReader, Result};
use expgolomb::ReadExpGolomb;
use h26x::{CropWindow, DisplayInfo};

use super::HrdParameters;

/// Video usability information (E.2.1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VuiParameters {
    /// How the pictures are meant to be shown.
    pub display: DisplayInfo,
    /// `neutral_chroma_indication_flag`
    pub neutral_chroma_indication_flag: bool,
    /// `field_seq_flag`: whether each picture is a field.
    pub field_seq_flag: bool,
    /// `frame_field_info_present_flag`: whether picture timing SEI messages tell
    /// how to show fields.
    pub frame_field_info_present_flag: bool,
    /// The part of the conformance window to show when nothing else tells, in
    /// chroma samples from the edges of that window.
    pub default_display_window: Option<CropWindow>,
    /// What the `vui_timing_info_present_flag` announces.
    pub timing: Option<TimingInfo>,
    /// What the `bitstream_restriction_flag` announces.
    pub bitstream_restriction: Option<BitstreamRestriction>,
}

impl VuiParameters {
    /// Reads the elements into `self`. Those before an error stay.
    pub(super) fn read(&mut self, reader: &mut BitReader, sub_layers: u8) -> Result<()> {
        self.display.read(reader)?;
        self.neutral_chroma_indication_flag = reader.flag()?;
        self.field_seq_flag = reader.flag()?;
        self.frame_field_info_present_flag = reader.flag()?;
        if reader.flag()? {
            self.default_display_window = Some(CropWindow::read(reader)?);
        }
        if reader.flag()? {
            self.timing = Some(TimingInfo {
                num_units_in_tick: reader.bits(32)?,
                time_scale: reader.bits(32)?,
                // vui_poc_proportional_to_timing_flag
                num_ticks_poc_diff_one_minus1: if reader.flag()? {
                    Some(reader.ue()?)
                } else {
                    None
                },
                // vui_hrd_parameters_present_flag
                hrd: if reader.flag()? {
                    Some(HrdParameters::read(reader, sub_layers)?)
                } else {
                    None
                },
            });
        }
        if reader.flag()? {
            self.bitstream_restriction = Some(BitstreamRestriction::read(reader)?);
        }
        Ok(())
    }
}

/// The time base of the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimingInfo {
    /// `vui_num_units_in_tick`: clock periods in a tick, which is the time that
    /// one picture takes at the full rate.
    pub num_units_in_tick: u32,
    /// `vui_time_scale`: clock periods in a second.
    pub time_scale: u32,
    /// `vui_num_ticks_poc_diff_one_minus1`, for a stream whose picture order
    /// counts are proportional to the output times.
    pub num_ticks_poc_diff_one_minus1: Option<u32>,
    /// What the `vui_hrd_parameters_present_flag` announces.
    pub hrd: Option<HrdParameters>,
}

/// Limits that the stream keeps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitstreamRestriction {
    /// `tiles_fixed_structure_flag`
    pub tiles_fixed_structure_flag: bool,
    /// `motion_vectors_over_pic_boundaries_flag`
    pub motion_vectors_over_pic_boundaries_flag: bool,
    /// `restricted_ref_pic_lists_flag`
    pub restricted_ref_pic_lists_flag: bool,
    /// `min_spatial_segmentation_idc`, 0 to 4095.
    pub min_spatial_segmentation_idc: u32,
    /// `max_bytes_per_pic_denom`, 0 to 16.
    pub max_bytes_per_pic_denom: u32,
    /// `max_bits_per_min_cu_denom`, 0 to 16.
    pub max_bits_per_min_cu_denom: u32,
    /// `log2_max_mv_length_horizontal`, 0 to 15.
    pub log2_max_mv_length_horizontal: u32,
    /// `log2_max_mv_length_vertical`, 0 to 15.
    pub log2_max_mv_length_vertical: u32,
}

impl BitstreamRestriction {
    fn read(reader: &mut BitReader) -> Result<Self> {
        Ok(Self {
            tiles_fixed_structure_flag: reader.flag()?,
            motion_vectors_over_pic_boundaries_flag: reader.flag()?,
            restricted_ref_pic_lists_flag: reader.flag()?,
            min_spatial_segmentation_idc: reader.ue()?,
            max_bytes_per_pic_denom: reader.ue()?,
            max_bits_per_min_cu_denom: reader.ue()?,
            log2_max_mv_length_horizontal: reader.ue()?,
            log2_max_mv_length_vertical: reader.ue()?,
        })
    }
}
