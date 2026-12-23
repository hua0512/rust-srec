use bytes_util::{BitReader, Result};
use expgolomb::ReadExpGolomb;

/// Parameters of the hypothetical reference decoder (E.2.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HrdParameters {
    /// What the `sub_pic_hrd_params_present_flag` announces.
    pub sub_pic: Option<SubPicHrdParameters>,
    /// `bit_rate_scale`, 0 to 15. See [`h26x::hrd_bit_rate`].
    pub bit_rate_scale: u8,
    /// `cpb_size_scale`, 0 to 15. See [`h26x::hrd_cpb_size`].
    pub cpb_size_scale: u8,
    /// `initial_cpb_removal_delay_length_minus1`, 0 to 31.
    pub initial_cpb_removal_delay_length_minus1: u8,
    /// `au_cpb_removal_delay_length_minus1`, 0 to 31.
    pub au_cpb_removal_delay_length_minus1: u8,
    /// `dpb_output_delay_length_minus1`, 0 to 31.
    pub dpb_output_delay_length_minus1: u8,
    /// The parameters of each sub-layer.
    pub sub_layers: Vec<HrdSubLayer>,
}

/// How a decoder works on parts of an access unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubPicHrdParameters {
    /// `tick_divisor_minus2`
    pub tick_divisor_minus2: u8,
    /// `du_cpb_removal_delay_increment_length_minus1`, 0 to 31.
    pub du_cpb_removal_delay_increment_length_minus1: u8,
    /// `sub_pic_cpb_params_in_pic_timing_sei_flag`
    pub sub_pic_cpb_params_in_pic_timing_sei_flag: bool,
    /// `dpb_output_delay_du_length_minus1`, 0 to 31.
    pub dpb_output_delay_du_length_minus1: u8,
    /// `cpb_size_du_scale`, 0 to 15. See [`h26x::hrd_cpb_size`].
    pub cpb_size_du_scale: u8,
}

/// The parameters of a sub-layer and those below it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HrdSubLayer {
    /// `fixed_pic_rate_general_flag`
    pub fixed_pic_rate_general_flag: bool,
    /// `fixed_pic_rate_within_cvs_flag`, which the flag above implies.
    pub fixed_pic_rate_within_cvs_flag: bool,
    /// `elemental_duration_in_tc_minus1`, for a fixed picture rate.
    pub elemental_duration_in_tc_minus1: Option<u32>,
    /// `low_delay_hrd_flag`
    pub low_delay_hrd_flag: bool,
    /// The alternative coded picture buffers for all NAL units, 32 at most. None
    /// without a `nal_hrd_parameters_present_flag`.
    pub nal_cpbs: Vec<CpbParameters>,
    /// The alternative coded picture buffers for the slices and filler data, 32
    /// at most. None without a `vcl_hrd_parameters_present_flag`.
    pub vcl_cpbs: Vec<CpbParameters>,
}

/// A coded picture buffer that a decoder can use (E.2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpbParameters {
    /// `bit_rate_value_minus1`
    pub bit_rate_value_minus1: u32,
    /// `cpb_size_value_minus1`
    pub cpb_size_value_minus1: u32,
    /// The same for a decoder that works on parts of an access unit.
    pub sub_pic: Option<SubPicCpbParameters>,
    /// `cbr_flag`: whether the bit rate is constant.
    pub cbr_flag: bool,
}

/// A coded picture buffer for a decoder that works on parts of an access unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubPicCpbParameters {
    /// `cpb_size_du_value_minus1`
    pub cpb_size_du_value_minus1: u32,
    /// `bit_rate_du_value_minus1`
    pub bit_rate_du_value_minus1: u32,
}

impl HrdParameters {
    /// The three lengths when there are no parameters that contain them
    /// (E.3.2).
    const DEFAULT_LENGTH_MINUS1: u8 = 23;

    /// Reads `hrd_parameters( 1, sub_layers - 1 )`.
    pub(super) fn read(reader: &mut BitReader, sub_layers: u8) -> Result<Self> {
        let nal = reader.flag()?;
        let vcl = reader.flag()?;
        let mut hrd = Self {
            sub_pic: None,
            bit_rate_scale: 0,
            cpb_size_scale: 0,
            initial_cpb_removal_delay_length_minus1: Self::DEFAULT_LENGTH_MINUS1,
            au_cpb_removal_delay_length_minus1: Self::DEFAULT_LENGTH_MINUS1,
            dpb_output_delay_length_minus1: Self::DEFAULT_LENGTH_MINUS1,
            sub_layers: Vec::with_capacity(sub_layers.into()),
        };
        if nal || vcl {
            if reader.flag()? {
                hrd.sub_pic = Some(SubPicHrdParameters {
                    tick_divisor_minus2: reader.u8(8)?,
                    du_cpb_removal_delay_increment_length_minus1: reader.u8(5)?,
                    sub_pic_cpb_params_in_pic_timing_sei_flag: reader.flag()?,
                    dpb_output_delay_du_length_minus1: reader.u8(5)?,
                    cpb_size_du_scale: 0,
                });
            }
            hrd.bit_rate_scale = reader.u8(4)?;
            hrd.cpb_size_scale = reader.u8(4)?;
            if let Some(sub_pic) = &mut hrd.sub_pic {
                sub_pic.cpb_size_du_scale = reader.u8(4)?;
            }
            hrd.initial_cpb_removal_delay_length_minus1 = reader.u8(5)?;
            hrd.au_cpb_removal_delay_length_minus1 = reader.u8(5)?;
            hrd.dpb_output_delay_length_minus1 = reader.u8(5)?;
        }
        for _ in 0..sub_layers {
            let sub_layer = HrdSubLayer::read(reader, nal, vcl, hrd.sub_pic.is_some())?;
            hrd.sub_layers.push(sub_layer);
        }
        Ok(hrd)
    }
}

impl HrdSubLayer {
    fn read(reader: &mut BitReader, nal: bool, vcl: bool, sub_pic: bool) -> Result<Self> {
        let fixed_pic_rate_general_flag = reader.flag()?;
        let mut sub_layer = Self {
            fixed_pic_rate_general_flag,
            fixed_pic_rate_within_cvs_flag: fixed_pic_rate_general_flag || reader.flag()?,
            ..Self::default()
        };
        if sub_layer.fixed_pic_rate_within_cvs_flag {
            sub_layer.elemental_duration_in_tc_minus1 = Some(reader.ue()?);
        } else {
            sub_layer.low_delay_hrd_flag = reader.flag()?;
        }
        let cpb_count = if sub_layer.low_delay_hrd_flag {
            1
        } else {
            reader.ue_max(31, "cpb_cnt_minus1")? + 1
        };
        for (present, cpbs) in [
            (nal, &mut sub_layer.nal_cpbs),
            (vcl, &mut sub_layer.vcl_cpbs),
        ] {
            if present {
                for _ in 0..cpb_count {
                    cpbs.push(CpbParameters::read(reader, sub_pic)?);
                }
            }
        }
        Ok(sub_layer)
    }
}

impl CpbParameters {
    fn read(reader: &mut BitReader, sub_pic: bool) -> Result<Self> {
        Ok(Self {
            bit_rate_value_minus1: reader.ue()?,
            cpb_size_value_minus1: reader.ue()?,
            sub_pic: if sub_pic {
                Some(SubPicCpbParameters {
                    cpb_size_du_value_minus1: reader.ue()?,
                    bit_rate_du_value_minus1: reader.ue()?,
                })
            } else {
                None
            },
            cbr_flag: reader.flag()?,
        })
    }
}
