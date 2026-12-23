use bytes_util::{BitReader, Result};
use expgolomb::ReadExpGolomb;

use super::Sps;

/// Tools for higher bit depths and chroma formats (7.3.2.2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpsRangeExtension {
    /// `transform_skip_rotation_enabled_flag`
    pub transform_skip_rotation_enabled_flag: bool,
    /// `transform_skip_context_enabled_flag`
    pub transform_skip_context_enabled_flag: bool,
    /// `implicit_rdpcm_enabled_flag`
    pub implicit_rdpcm_enabled_flag: bool,
    /// `explicit_rdpcm_enabled_flag`
    pub explicit_rdpcm_enabled_flag: bool,
    /// `extended_precision_processing_flag`
    pub extended_precision_processing_flag: bool,
    /// `intra_smoothing_disabled_flag`
    pub intra_smoothing_disabled_flag: bool,
    /// `high_precision_offsets_enabled_flag`
    pub high_precision_offsets_enabled_flag: bool,
    /// `persistent_rice_adaptation_enabled_flag`
    pub persistent_rice_adaptation_enabled_flag: bool,
    /// `cabac_bypass_alignment_enabled_flag`
    pub cabac_bypass_alignment_enabled_flag: bool,
}

impl SpsRangeExtension {
    pub(super) fn read(reader: &mut BitReader) -> Result<Self> {
        Ok(Self {
            transform_skip_rotation_enabled_flag: reader.flag()?,
            transform_skip_context_enabled_flag: reader.flag()?,
            implicit_rdpcm_enabled_flag: reader.flag()?,
            explicit_rdpcm_enabled_flag: reader.flag()?,
            extended_precision_processing_flag: reader.flag()?,
            intra_smoothing_disabled_flag: reader.flag()?,
            high_precision_offsets_enabled_flag: reader.flag()?,
            persistent_rice_adaptation_enabled_flag: reader.flag()?,
            cabac_bypass_alignment_enabled_flag: reader.flag()?,
        })
    }
}

/// The extension for streams with several layers (F.7.3.2.2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpsMultilayerExtension {
    /// `inter_view_mv_vert_constraint_flag`
    pub inter_view_mv_vert_constraint_flag: bool,
}

impl SpsMultilayerExtension {
    pub(super) fn read(reader: &mut BitReader) -> Result<Self> {
        Ok(Self {
            inter_view_mv_vert_constraint_flag: reader.flag()?,
        })
    }
}

/// The extension for 3D video (I.7.3.2.2.5). The arrays have the element for
/// texture layers, then the one for depth layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sps3dExtension {
    /// `iv_di_mc_enabled_flag`
    pub iv_di_mc_enabled_flag: [bool; 2],
    /// `iv_mv_scal_enabled_flag`
    pub iv_mv_scal_enabled_flag: [bool; 2],
    /// `log2_ivmc_sub_pb_size_minus3`
    pub log2_ivmc_sub_pb_size_minus3: u32,
    /// `iv_res_pred_enabled_flag`
    pub iv_res_pred_enabled_flag: bool,
    /// `depth_ref_enabled_flag`
    pub depth_ref_enabled_flag: bool,
    /// `vsp_mc_enabled_flag`
    pub vsp_mc_enabled_flag: bool,
    /// `dbbp_enabled_flag`
    pub dbbp_enabled_flag: bool,
    /// `tex_mc_enabled_flag`
    pub tex_mc_enabled_flag: bool,
    /// `log2_texmc_sub_pb_size_minus3`
    pub log2_texmc_sub_pb_size_minus3: u32,
    /// `intra_contour_enabled_flag`
    pub intra_contour_enabled_flag: bool,
    /// `intra_dc_only_wedge_enabled_flag`
    pub intra_dc_only_wedge_enabled_flag: bool,
    /// `cqt_cu_part_pred_enabled_flag`
    pub cqt_cu_part_pred_enabled_flag: bool,
    /// `inter_dc_only_enabled_flag`
    pub inter_dc_only_enabled_flag: bool,
    /// `skip_intra_enabled_flag`
    pub skip_intra_enabled_flag: bool,
}

impl Sps3dExtension {
    pub(super) fn read(reader: &mut BitReader) -> Result<Self> {
        let texture = [reader.flag()?, reader.flag()?];
        let log2_ivmc_sub_pb_size_minus3 = reader.ue()?;
        let iv_res_pred_enabled_flag = reader.flag()?;
        let depth_ref_enabled_flag = reader.flag()?;
        let vsp_mc_enabled_flag = reader.flag()?;
        let dbbp_enabled_flag = reader.flag()?;
        let depth = [reader.flag()?, reader.flag()?];
        Ok(Self {
            iv_di_mc_enabled_flag: [texture[0], depth[0]],
            iv_mv_scal_enabled_flag: [texture[1], depth[1]],
            log2_ivmc_sub_pb_size_minus3,
            iv_res_pred_enabled_flag,
            depth_ref_enabled_flag,
            vsp_mc_enabled_flag,
            dbbp_enabled_flag,
            tex_mc_enabled_flag: reader.flag()?,
            log2_texmc_sub_pb_size_minus3: reader.ue()?,
            intra_contour_enabled_flag: reader.flag()?,
            intra_dc_only_wedge_enabled_flag: reader.flag()?,
            cqt_cu_part_pred_enabled_flag: reader.flag()?,
            inter_dc_only_enabled_flag: reader.flag()?,
            skip_intra_enabled_flag: reader.flag()?,
        })
    }
}

/// Tools for screen content (7.3.2.2.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpsSccExtension {
    /// `sps_curr_pic_ref_enabled_flag`
    pub sps_curr_pic_ref_enabled_flag: bool,
    /// What the `palette_mode_enabled_flag` announces.
    pub palette: Option<Palette>,
    /// `motion_vector_resolution_control_idc`, 0 to 2.
    pub motion_vector_resolution_control_idc: u8,
    /// `intra_boundary_filtering_disabled_flag`
    pub intra_boundary_filtering_disabled_flag: bool,
}

/// Coding blocks whose samples come from a palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    /// `palette_max_size`, 0 to 64.
    pub palette_max_size: u32,
    /// `delta_palette_max_predictor_size`, 0 to 128.
    pub delta_palette_max_predictor_size: u32,
    /// `sps_palette_predictor_initializer` for each component. None without a
    /// `sps_palette_predictor_initializers_present_flag`.
    pub sps_palette_predictor_initializers: Vec<Vec<u16>>,
}

impl SpsSccExtension {
    pub(super) fn read(reader: &mut BitReader, sps: &Sps) -> Result<Self> {
        Ok(Self {
            sps_curr_pic_ref_enabled_flag: reader.flag()?,
            palette: if reader.flag()? {
                Some(Palette::read(reader, sps)?)
            } else {
                None
            },
            motion_vector_resolution_control_idc: reader.u8(2)?,
            intra_boundary_filtering_disabled_flag: reader.flag()?,
        })
    }
}

impl Palette {
    fn read(reader: &mut BitReader, sps: &Sps) -> Result<Self> {
        let mut palette = Self {
            palette_max_size: reader.ue_max(64, "palette_max_size")?,
            delta_palette_max_predictor_size: reader
                .ue_max(128, "delta_palette_max_predictor_size")?,
            sps_palette_predictor_initializers: Vec::new(),
        };
        // sps_palette_predictor_initializers_present_flag
        if reader.flag()? {
            let element = "sps_num_palette_predictor_initializers_minus1";
            let count = reader.ue_max(127, element)? + 1;
            let bit_depths = [
                sps.bit_depth_luma(),
                sps.bit_depth_chroma(),
                sps.bit_depth_chroma(),
            ];
            let components = if sps.chroma_format_idc == 0 { 1 } else { 3 };
            for bit_depth in &bit_depths[..components] {
                let initializers = (0..count).map(|_| reader.u16((*bit_depth).into()));
                palette
                    .sps_palette_predictor_initializers
                    .push(initializers.collect::<Result<_>>()?);
            }
        }
        Ok(palette)
    }

    /// `PaletteMaxPredictorSize` (equation 7-35).
    pub const fn palette_max_predictor_size(&self) -> u32 {
        self.palette_max_size + self.delta_palette_max_predictor_size
    }
}
