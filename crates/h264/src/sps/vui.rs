use bytes_util::{BitReader, BitWriter, Error, Result};
use expgolomb::{ReadExpGolomb, WriteExpGolomb};
use h26x::DisplayInfo;

/// Video usability information (E.1.1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VuiParameters {
    /// How the pictures are meant to be shown.
    pub display: DisplayInfo,
    /// What the `timing_info_present_flag` announces.
    pub timing: Option<TimingInfo>,
    /// Buffering of all NAL units (`nal_hrd_parameters_present_flag`).
    pub nal_hrd: Option<HrdParameters>,
    /// Buffering of the slices and filler data
    /// (`vcl_hrd_parameters_present_flag`).
    pub vcl_hrd: Option<HrdParameters>,
    /// `low_delay_hrd_flag`, which is only written with one of the two above.
    pub low_delay_hrd_flag: bool,
    /// `pic_struct_present_flag`: whether picture timing SEI messages tell how
    /// to show fields.
    pub pic_struct_present_flag: bool,
    /// What the `bitstream_restriction_flag` announces.
    pub bitstream_restriction: Option<BitstreamRestriction>,
}

impl VuiParameters {
    /// Reads the elements into `self`. Those before an error stay.
    pub(super) fn read(&mut self, reader: &mut BitReader) -> Result<()> {
        self.display.read(reader)?;
        if reader.flag()? {
            self.timing = Some(TimingInfo {
                num_units_in_tick: reader.bits(32)?,
                time_scale: reader.bits(32)?,
                fixed_frame_rate_flag: reader.flag()?,
            });
        }
        for hrd in [&mut self.nal_hrd, &mut self.vcl_hrd] {
            if reader.flag()? {
                *hrd = Some(HrdParameters::read(reader)?);
            }
        }
        if self.has_hrd() {
            self.low_delay_hrd_flag = reader.flag()?;
        }
        self.pic_struct_present_flag = reader.flag()?;
        if reader.flag()? {
            self.bitstream_restriction = Some(BitstreamRestriction::read(reader)?);
        }
        Ok(())
    }

    pub(super) fn write(&self, writer: &mut BitWriter) -> Result<()> {
        self.display.write(writer);
        writer.optional(self.timing, |writer, timing| {
            writer.bits(timing.num_units_in_tick, 32);
            writer.bits(timing.time_scale, 32);
            writer.flag(timing.fixed_frame_rate_flag);
        });
        for hrd in [&self.nal_hrd, &self.vcl_hrd] {
            writer.flag(hrd.is_some());
            if let Some(hrd) = hrd {
                hrd.write(writer)?;
            }
        }
        if self.has_hrd() {
            writer.flag(self.low_delay_hrd_flag);
        }
        writer.flag(self.pic_struct_present_flag);
        writer.optional(self.bitstream_restriction, |writer, restriction| {
            restriction.write(writer);
        });
        Ok(())
    }

    const fn has_hrd(&self) -> bool {
        self.nal_hrd.is_some() || self.vcl_hrd.is_some()
    }
}

/// The time base of the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimingInfo {
    /// `num_units_in_tick`: clock periods in a tick, which is the time that one
    /// field takes.
    pub num_units_in_tick: u32,
    /// `time_scale`: clock periods in a second.
    pub time_scale: u32,
    /// `fixed_frame_rate_flag`
    pub fixed_frame_rate_flag: bool,
}

impl TimingInfo {
    /// Frames per second of two ticks each, or `None` when an element is zero,
    /// which is not allowed.
    pub fn frame_rate(self) -> Option<f64> {
        (self.num_units_in_tick > 0 && self.time_scale > 0)
            .then(|| f64::from(self.time_scale) / (2.0 * f64::from(self.num_units_in_tick)))
    }
}

/// Parameters of the hypothetical reference decoder (E.1.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HrdParameters {
    /// `bit_rate_scale`, 0 to 15. See [`h26x::hrd_bit_rate`].
    pub bit_rate_scale: u8,
    /// `cpb_size_scale`, 0 to 15. See [`h26x::hrd_cpb_size`].
    pub cpb_size_scale: u8,
    /// The alternative coded picture buffers, 1 to 32.
    pub cpbs: Vec<CpbParameters>,
    /// `initial_cpb_removal_delay_length_minus1`, 0 to 31.
    pub initial_cpb_removal_delay_length_minus1: u8,
    /// `cpb_removal_delay_length_minus1`, 0 to 31.
    pub cpb_removal_delay_length_minus1: u8,
    /// `dpb_output_delay_length_minus1`, 0 to 31.
    pub dpb_output_delay_length_minus1: u8,
    /// `time_offset_length`, 0 to 31.
    pub time_offset_length: u8,
}

/// A coded picture buffer that a decoder can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpbParameters {
    /// `bit_rate_value_minus1`
    pub bit_rate_value_minus1: u32,
    /// `cpb_size_value_minus1`
    pub cpb_size_value_minus1: u32,
    /// `cbr_flag`: whether the bit rate is constant.
    pub cbr_flag: bool,
}

impl HrdParameters {
    fn read(reader: &mut BitReader) -> Result<Self> {
        let cpb_cnt_minus1 = reader.ue_max(31, "cpb_cnt_minus1")?;
        Ok(Self {
            bit_rate_scale: reader.u8(4)?,
            cpb_size_scale: reader.u8(4)?,
            cpbs: (0..=cpb_cnt_minus1)
                .map(|_| {
                    Ok(CpbParameters {
                        bit_rate_value_minus1: reader.ue()?,
                        cpb_size_value_minus1: reader.ue()?,
                        cbr_flag: reader.flag()?,
                    })
                })
                .collect::<Result<_>>()?,
            initial_cpb_removal_delay_length_minus1: reader.u8(5)?,
            cpb_removal_delay_length_minus1: reader.u8(5)?,
            dpb_output_delay_length_minus1: reader.u8(5)?,
            time_offset_length: reader.u8(5)?,
        })
    }

    fn write(&self, writer: &mut BitWriter) -> Result<()> {
        if !(1..=32).contains(&self.cpbs.len()) {
            return Err(Error::Invalid("cpb_cnt_minus1"));
        }
        writer.ue(self.cpbs.len() as u32 - 1);
        writer.bits(self.bit_rate_scale.into(), 4);
        writer.bits(self.cpb_size_scale.into(), 4);
        for cpb in &self.cpbs {
            writer.ue(cpb.bit_rate_value_minus1);
            writer.ue(cpb.cpb_size_value_minus1);
            writer.flag(cpb.cbr_flag);
        }
        for length in [
            self.initial_cpb_removal_delay_length_minus1,
            self.cpb_removal_delay_length_minus1,
            self.dpb_output_delay_length_minus1,
            self.time_offset_length,
        ] {
            writer.bits(length.into(), 5);
        }
        Ok(())
    }
}

/// Limits that the stream keeps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitstreamRestriction {
    /// `motion_vectors_over_pic_boundaries_flag`
    pub motion_vectors_over_pic_boundaries_flag: bool,
    /// `max_bytes_per_pic_denom`, 0 to 16.
    pub max_bytes_per_pic_denom: u32,
    /// `max_bits_per_mb_denom`, 0 to 16.
    pub max_bits_per_mb_denom: u32,
    /// `log2_max_mv_length_horizontal`, 0 to 15.
    pub log2_max_mv_length_horizontal: u32,
    /// `log2_max_mv_length_vertical`, 0 to 15.
    pub log2_max_mv_length_vertical: u32,
    /// `max_num_reorder_frames`: how many frames can come before another one in
    /// decoding order and after it in output order.
    pub max_num_reorder_frames: u32,
    /// `max_dec_frame_buffering`: the frames that the decoded picture buffer has
    /// to hold.
    pub max_dec_frame_buffering: u32,
}

impl BitstreamRestriction {
    fn read(reader: &mut BitReader) -> Result<Self> {
        Ok(Self {
            motion_vectors_over_pic_boundaries_flag: reader.flag()?,
            max_bytes_per_pic_denom: reader.ue()?,
            max_bits_per_mb_denom: reader.ue()?,
            log2_max_mv_length_horizontal: reader.ue()?,
            log2_max_mv_length_vertical: reader.ue()?,
            max_num_reorder_frames: reader.ue()?,
            max_dec_frame_buffering: reader.ue()?,
        })
    }

    fn write(self, writer: &mut BitWriter) {
        writer.flag(self.motion_vectors_over_pic_boundaries_flag);
        for value in [
            self.max_bytes_per_pic_denom,
            self.max_bits_per_mb_denom,
            self.log2_max_mv_length_horizontal,
            self.log2_max_mv_length_vertical,
            self.max_num_reorder_frames,
            self.max_dec_frame_buffering,
        ] {
            writer.ue(value);
        }
    }
}
