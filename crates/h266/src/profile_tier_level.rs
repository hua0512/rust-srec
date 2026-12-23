use bytes_util::{BitReader, Result};

/// The profile, tier and level of a stream (7.3.3.1), without its general
/// constraint information.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileTierLevel {
    /// `general_profile_idc`: 1 for Main 10 and 33 for Main 10 4:4:4.
    pub profile_idc: u8,
    /// `general_tier_flag`: whether the stream uses the High tier.
    pub tier_flag: bool,
    /// `general_level_idc`: sixteen times the major level number, plus three
    /// times the minor one.
    pub level_idc: u8,
    /// `ptl_frame_only_constraint_flag`: whether the pictures are frames, not
    /// fields.
    pub frame_only_constraint_flag: bool,
    /// `ptl_multilayer_enabled_flag`
    pub multilayer_enabled_flag: bool,
    /// `sublayer_level_idc` of each sublayer but the highest, or `None` where it
    /// is that of the next higher sublayer.
    pub sublayer_level_idc: Vec<Option<u8>>,
    /// `general_sub_profile_idc`: registered interoperability indicators.
    pub sub_profile_idc: Vec<u32>,
}

impl ProfileTierLevel {
    /// Reads `profile_tier_level( 1, sublayers − 1 )`, which a `vvcC` record
    /// stores in the same layout.
    ///
    /// `skip_constraints` skips the general constraint information, whose length
    /// depends on the context.
    pub(crate) fn read(
        reader: &mut BitReader,
        sublayers: u8,
        skip_constraints: impl FnOnce(&mut BitReader) -> Result<()>,
    ) -> Result<Self> {
        let mut ptl = Self {
            profile_idc: reader.u8(7)?,
            tier_flag: reader.flag()?,
            level_idc: reader.u8(8)?,
            frame_only_constraint_flag: reader.flag()?,
            multilayer_enabled_flag: reader.flag()?,
            sublayer_level_idc: vec![None; sublayers.saturating_sub(1).into()],
            sub_profile_idc: Vec::new(),
        };
        skip_constraints(reader)?;
        // ptl_sublayer_level_present_flag, from the highest sublayer to the
        // lowest, like the levels.
        let present = reader.u8(ptl.sublayer_level_idc.len() as u32)?;
        reader.align();
        for (sublayer, level) in ptl.sublayer_level_idc.iter_mut().enumerate().rev() {
            if present >> sublayer & 1 != 0 {
                *level = Some(reader.u8(8)?);
            }
        }
        for _ in 0..reader.u8(8)? {
            ptl.sub_profile_idc.push(reader.bits(32)?);
        }
        Ok(ptl)
    }
}

/// Skips `general_constraints_info()` (7.3.3.2).
pub(crate) fn skip_general_constraints(reader: &mut BitReader) -> Result<()> {
    /// Bits from `gci_intra_only_constraint_flag` up to
    /// `gci_num_additional_bits`.
    const CONSTRAINT_BITS: u32 = 71;

    // gci_present_flag
    if reader.flag()? {
        reader.skip(CONSTRAINT_BITS)?;
        let additional_bits = reader.bits(8)?;
        reader.skip(additional_bits)?;
    }
    reader.align();
    Ok(())
}
