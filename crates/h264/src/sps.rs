use bytes_util::{BitReader, BitWriter, Error, Partial, Result};
use expgolomb::{ReadExpGolomb, WriteExpGolomb};
use h26x::{CropWindow, chroma_subsampling};
use media_types::{ColourInfo, Resolution, VideoGeometry};

use crate::NalUnitType;

mod chroma_format;
mod pic_order_cnt;
mod vui;

pub use chroma_format::ChromaFormat;
pub use pic_order_cnt::{PicOrderCnt, PicOrderCntType1};
pub use vui::{BitstreamRestriction, CpbParameters, HrdParameters, TimingInfo, VuiParameters};

/// A sequence parameter set (7.3.2.1.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sps {
    /// `nal_ref_idc`, 0 to 3. It is not 0 for an SPS.
    pub nal_ref_idc: u8,
    /// `profile_idc`
    pub profile_idc: u8,
    /// The byte with the six `constraint_set` flags and two reserved bits, which
    /// `avcC` calls `profile_compatibility`. See
    /// [`constraint_set_flag`](Self::constraint_set_flag).
    pub constraint_flags: u8,
    /// `level_idc`: ten times the level number, except for level 1b.
    pub level_idc: u8,
    /// `seq_parameter_set_id`, 0 to 31.
    pub seq_parameter_set_id: u8,
    /// The sample format, which only the High profiles and those built on them
    /// have. The others are 4:2:0 at 8 bits.
    pub chroma_format: Option<ChromaFormat>,
    /// `log2_max_frame_num_minus4`, 0 to 12.
    pub log2_max_frame_num_minus4: u32,
    /// `pic_order_cnt_type` and what belongs to it.
    pub pic_order_cnt: PicOrderCnt,
    /// `max_num_ref_frames`
    pub max_num_ref_frames: u32,
    /// `gaps_in_frame_num_value_allowed_flag`
    pub gaps_in_frame_num_value_allowed_flag: bool,
    /// `pic_width_in_mbs_minus1`. A macroblock is 16 samples wide and high.
    pub pic_width_in_mbs_minus1: u32,
    /// `pic_height_in_map_units_minus1`. A map unit is one macroblock high, or
    /// two when the picture can be coded as fields.
    pub pic_height_in_map_units_minus1: u32,
    /// `mb_adaptive_frame_field_flag`, which is there when
    /// `frame_mbs_only_flag` is not set.
    pub mb_adaptive_frame_field_flag: Option<bool>,
    /// `direct_8x8_inference_flag`
    pub direct_8x8_inference_flag: bool,
    /// The cropping rectangle that `frame_cropping_flag` announces.
    pub frame_cropping: Option<CropWindow>,
    /// Video usability information (annex E).
    pub vui: Option<VuiParameters>,
}

impl Sps {
    /// Reads an SPS NAL unit, given with its header and without a start code.
    pub fn parse(nal: &[u8]) -> Result<Self> {
        Self::parse_partial(nal)?.complete()
    }

    /// Reads an SPS NAL unit like [`parse`](Self::parse). An error in the video
    /// usability information keeps what comes before it.
    pub fn parse_partial(nal: &[u8]) -> Result<Partial<Self>> {
        if NalUnitType::of(nal) != Some(NalUnitType::SPS) {
            return Err(Error::Invalid("H.264 SPS header"));
        }
        let mut reader = BitReader::rbsp(&nal[1..]);
        let sps = Self::read_until_vui(nal[0] >> 5, &mut reader)?;
        Ok(Partial::read(sps, |sps| {
            // vui_parameters_present_flag
            if reader.flag()? {
                sps.vui.insert(VuiParameters::default()).read(&mut reader)?;
            }
            Ok(())
        }))
    }

    fn read_until_vui(nal_ref_idc: u8, reader: &mut BitReader) -> Result<Self> {
        let profile_idc = reader.u8(8)?;
        let mut sps = Self {
            nal_ref_idc,
            profile_idc,
            constraint_flags: reader.u8(8)?,
            level_idc: reader.u8(8)?,
            seq_parameter_set_id: reader.ue_max_u8(31, "seq_parameter_set_id")?,
            chroma_format: if ChromaFormat::is_in_profile(profile_idc) {
                Some(ChromaFormat::read(reader)?)
            } else {
                None
            },
            log2_max_frame_num_minus4: reader.ue()?,
            pic_order_cnt: PicOrderCnt::read(reader)?,
            max_num_ref_frames: reader.ue()?,
            gaps_in_frame_num_value_allowed_flag: reader.flag()?,
            pic_width_in_mbs_minus1: reader.ue()?,
            pic_height_in_map_units_minus1: reader.ue()?,
            // frame_mbs_only_flag
            mb_adaptive_frame_field_flag: if reader.flag()? {
                None
            } else {
                Some(reader.flag()?)
            },
            direct_8x8_inference_flag: reader.flag()?,
            frame_cropping: None,
            vui: None,
        };
        let size = sps.frame_size().ok_or(Error::Invalid("picture size"))?;
        sps.frame_cropping = CropWindow::read_optional(reader, size, sps.crop_units())?;
        Ok(sps)
    }

    /// Appends the SPS as a NAL unit with its header and without a start code.
    ///
    /// What was parsed is written back bit by bit, apart from data after the
    /// SPS. On an error, `out` has part of the unit.
    pub fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        out.push((self.nal_ref_idc & 3) << 5 | NalUnitType::SPS.0);
        let mut writer = BitWriter::rbsp(out);
        for byte in [self.profile_idc, self.constraint_flags, self.level_idc] {
            writer.bits(byte.into(), 8);
        }
        writer.ue(self.seq_parameter_set_id.into());
        if ChromaFormat::is_in_profile(self.profile_idc) != self.chroma_format.is_some() {
            return Err(Error::Invalid("chroma format for the profile"));
        }
        if let Some(chroma_format) = &self.chroma_format {
            chroma_format.write(&mut writer)?;
        }
        writer.ue(self.log2_max_frame_num_minus4);
        self.pic_order_cnt.write(&mut writer)?;
        writer.ue(self.max_num_ref_frames);
        writer.flag(self.gaps_in_frame_num_value_allowed_flag);
        writer.ue(self.pic_width_in_mbs_minus1);
        writer.ue(self.pic_height_in_map_units_minus1);
        writer.flag(self.mb_adaptive_frame_field_flag.is_none());
        if let Some(flag) = self.mb_adaptive_frame_field_flag {
            writer.flag(flag);
        }
        writer.flag(self.direct_8x8_inference_flag);
        writer.optional(self.frame_cropping, |writer, window| window.write(writer));
        writer.flag(self.vui.is_some());
        if let Some(vui) = &self.vui {
            vui.write(&mut writer)?;
        }
        writer.trailing_bits();
        Ok(())
    }

    /// `constraint_set0_flag` to `constraint_set5_flag`. What they mean depends
    /// on the profile (7.4.2.1.1).
    pub const fn constraint_set_flag(&self, set: u8) -> bool {
        set < 6 && self.constraint_flags & (0x80 >> set) != 0
    }

    /// `chroma_format_idc`: 0 for monochrome, then 4:2:0, 4:2:2 and 4:4:4.
    pub fn chroma_format_idc(&self) -> u8 {
        self.chroma_format
            .as_ref()
            .map_or(1, |format| format.chroma_format_idc)
    }

    /// Bits per luma sample.
    pub fn bit_depth_luma(&self) -> u8 {
        8 + self
            .chroma_format
            .as_ref()
            .map_or(0, |format| format.bit_depth_luma_minus8)
    }

    /// Bits per chroma sample.
    pub fn bit_depth_chroma(&self) -> u8 {
        8 + self
            .chroma_format
            .as_ref()
            .map_or(0, |format| format.bit_depth_chroma_minus8)
    }

    /// 2 when the picture can be coded as fields, which doubles the vertical
    /// units (`2 - frame_mbs_only_flag`).
    fn field_factor(&self) -> u32 {
        1 + u32::from(self.mb_adaptive_frame_field_flag.is_some())
    }

    /// The size of a frame before cropping, unless it is too large to count.
    fn frame_size(&self) -> Option<Resolution> {
        let size = |units_minus1: u32, unit: u32| units_minus1.checked_add(1)?.checked_mul(unit);
        Some(Resolution::new(
            size(self.pic_width_in_mbs_minus1, 16)?,
            size(
                self.pic_height_in_map_units_minus1,
                16 * self.field_factor(),
            )?,
        ))
    }

    /// `CropUnitX` and `CropUnitY` (equations 7-19 to 7-22). Separately coded
    /// colour planes are each monochrome.
    fn crop_units(&self) -> (u32, u32) {
        let (sub_width, sub_height) = match &self.chroma_format {
            Some(format) if format.separate_colour_plane_flag => (1, 1),
            _ => chroma_subsampling(self.chroma_format_idc()),
        };
        (sub_width, sub_height * self.field_factor())
    }

    /// Cropped picture size and sample aspect ratio.
    pub fn geometry(&self) -> VideoGeometry {
        let size = self.frame_size().unwrap_or(Resolution::new(0, 0));
        VideoGeometry {
            coded: self
                .frame_cropping
                .unwrap_or_default()
                .apply(size, self.crop_units()),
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

    /// Frames per second, or `None` when the SPS has no usable timing.
    pub fn frame_rate(&self) -> Option<f64> {
        self.vui.as_ref()?.timing?.frame_rate()
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests;
