use bytes_util::{BitReader, BitWriter, Error, Result};
use expgolomb::{ReadExpGolomb, WriteExpGolomb};

/// The elements from `chroma_format_idc` to the scaling lists, which depend on
/// the profile (7.3.2.1.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChromaFormat {
    /// `chroma_format_idc`: 0 for monochrome, then 4:2:0, 4:2:2 and 4:4:4.
    pub chroma_format_idc: u8,
    /// `separate_colour_plane_flag`: whether the three planes of 4:4:4 are coded
    /// like monochrome pictures.
    pub separate_colour_plane_flag: bool,
    /// `bit_depth_luma_minus8`, 0 to 6.
    pub bit_depth_luma_minus8: u8,
    /// `bit_depth_chroma_minus8`, 0 to 6.
    pub bit_depth_chroma_minus8: u8,
    /// `qpprime_y_zero_transform_bypass_flag`
    pub qpprime_y_zero_transform_bypass_flag: bool,
    /// The `delta_scale` values of each scaling list, 8 lists or 12 for 4:4:4,
    /// or none without a `seq_scaling_matrix_present_flag`. The first six are for
    /// 4x4 blocks and the others for 8x8 blocks.
    ///
    /// A list that is not present is empty. One that ends early has fewer
    /// deltas than coefficients.
    pub scaling_lists: Vec<Vec<i32>>,
}

impl ChromaFormat {
    /// Whether an SPS with this `profile_idc` has the elements.
    pub(super) const fn is_in_profile(profile_idc: u8) -> bool {
        matches!(
            profile_idc,
            44 | 83 | 86 | 100 | 110 | 118 | 122 | 128 | 134 | 135 | 138 | 139 | 244
        )
    }

    const fn scaling_list_count(chroma_format_idc: u8) -> usize {
        if chroma_format_idc == 3 { 12 } else { 8 }
    }

    pub(super) fn read(reader: &mut BitReader) -> Result<Self> {
        let chroma_format_idc = reader.ue_max_u8(3, "chroma_format_idc")?;
        let mut format = Self {
            chroma_format_idc,
            separate_colour_plane_flag: chroma_format_idc == 3 && reader.flag()?,
            bit_depth_luma_minus8: reader.ue_max_u8(6, "bit_depth_luma_minus8")?,
            bit_depth_chroma_minus8: reader.ue_max_u8(6, "bit_depth_chroma_minus8")?,
            qpprime_y_zero_transform_bypass_flag: reader.flag()?,
            scaling_lists: Vec::new(),
        };
        // seq_scaling_matrix_present_flag
        if reader.flag()? {
            for list in 0..Self::scaling_list_count(chroma_format_idc) {
                // seq_scaling_list_present_flag
                let deltas = if reader.flag()? {
                    read_scaling_list(reader, if list < 6 { 16 } else { 64 })?
                } else {
                    Vec::new()
                };
                format.scaling_lists.push(deltas);
            }
        }
        Ok(format)
    }

    pub(super) fn write(&self, writer: &mut BitWriter) -> Result<()> {
        writer.ue(self.chroma_format_idc.into());
        if self.chroma_format_idc == 3 {
            writer.flag(self.separate_colour_plane_flag);
        }
        writer.ue(self.bit_depth_luma_minus8.into());
        writer.ue(self.bit_depth_chroma_minus8.into());
        writer.flag(self.qpprime_y_zero_transform_bypass_flag);
        writer.flag(!self.scaling_lists.is_empty());
        if ![0, Self::scaling_list_count(self.chroma_format_idc)]
            .contains(&self.scaling_lists.len())
        {
            return Err(Error::Invalid("number of scaling lists"));
        }
        for deltas in &self.scaling_lists {
            writer.flag(!deltas.is_empty());
            deltas.iter().for_each(|&delta| writer.se(delta));
        }
        Ok(())
    }
}

/// `scaling_list` (7.3.2.1.1.1): a list stops carrying deltas once one of them
/// brings the next scale to zero.
fn read_scaling_list(reader: &mut BitReader, size: usize) -> Result<Vec<i32>> {
    let mut deltas = Vec::with_capacity(size);
    let mut scale = 8;
    for _ in 0..size {
        let delta = reader.se()?;
        deltas.push(delta);
        scale = delta.wrapping_add(scale) & 0xff;
        if scale == 0 {
            break;
        }
    }
    Ok(deltas)
}
