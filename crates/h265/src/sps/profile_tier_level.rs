use bytes_util::{BitReader, BitWriter, Result};

/// The profile, tier and level of the stream or of a sub-layer (7.3.3).
///
/// `hvcC` stores the general one in the same layout.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProfileTierLevel {
    /// `general_profile_space`, which is 0.
    pub profile_space: u8,
    /// `general_tier_flag`: whether the stream uses the High tier.
    pub tier_flag: bool,
    /// `general_profile_idc`: 1 for Main, 2 for Main 10, 3 for Main Still
    /// Picture and 4 for the format range extensions.
    pub profile_idc: u8,
    /// `general_profile_compatibility_flag`s, with that of profile 0 in the
    /// highest bit. See [`conforms_to`](Self::conforms_to).
    pub compatibility_flags: u32,
    /// The 48 bits from `general_progressive_source_flag` to
    /// `general_inbld_flag`. What the lower 44 of them mean depends on the
    /// profile, so read them through the methods.
    pub constraint_indicator_flags: u64,
    /// `general_level_idc`: thirty times the level number.
    pub level_idc: u8,
}

/// The constraints that narrow down a profile of the format range extensions
/// and those built on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeConstraints {
    /// `general_max_12bit_constraint_flag`
    pub max_12bit: bool,
    /// `general_max_10bit_constraint_flag`
    pub max_10bit: bool,
    /// `general_max_8bit_constraint_flag`
    pub max_8bit: bool,
    /// `general_max_422chroma_constraint_flag`
    pub max_422chroma: bool,
    /// `general_max_420chroma_constraint_flag`
    pub max_420chroma: bool,
    /// `general_max_monochrome_constraint_flag`
    pub max_monochrome: bool,
    /// `general_intra_constraint_flag`
    pub intra: bool,
    /// `general_lower_bit_rate_constraint_flag`
    pub lower_bit_rate: bool,
    /// `general_max_14bit_constraint_flag`, which not all of the profiles have.
    pub max_14bit: Option<bool>,
}

impl ProfileTierLevel {
    pub(crate) fn read(reader: &mut BitReader) -> Result<Self> {
        let profile = Self::read_profile(reader)?;
        Ok(Self {
            level_idc: reader.u8(8)?,
            ..profile
        })
    }

    /// Reads everything but the level.
    fn read_profile(reader: &mut BitReader) -> Result<Self> {
        Ok(Self {
            profile_space: reader.u8(2)?,
            tier_flag: reader.flag()?,
            profile_idc: reader.u8(5)?,
            compatibility_flags: reader.bits(32)?,
            constraint_indicator_flags: u64::from(reader.bits(16)?) << 32
                | u64::from(reader.bits(32)?),
            level_idc: 0,
        })
    }

    pub(crate) fn write(&self, writer: &mut BitWriter) {
        writer.bits(self.profile_space.into(), 2);
        writer.flag(self.tier_flag);
        writer.bits(self.profile_idc.into(), 5);
        writer.bits(self.compatibility_flags, 32);
        writer.bits((self.constraint_indicator_flags >> 32) as u32, 16);
        writer.bits(self.constraint_indicator_flags as u32, 32);
        writer.bits(self.level_idc.into(), 8);
    }

    /// Whether the stream conforms to the profile with this number, either as
    /// its own or through a compatibility flag.
    pub const fn conforms_to(&self, profile_idc: u8) -> bool {
        self.profile_idc == profile_idc
            || profile_idc < 32 && self.compatibility_flags & (0x8000_0000 >> profile_idc) != 0
    }

    fn conforms_to_any(&self, profiles: &[u8]) -> bool {
        profiles.iter().any(|&profile| self.conforms_to(profile))
    }

    /// The flag `offset` bits after `general_progressive_source_flag`.
    const fn constraint(&self, offset: u32) -> bool {
        self.constraint_indicator_flags & (1 << (47 - offset)) != 0
    }

    /// `general_progressive_source_flag`
    pub const fn progressive_source(&self) -> bool {
        self.constraint(0)
    }

    /// `general_interlaced_source_flag`
    pub const fn interlaced_source(&self) -> bool {
        self.constraint(1)
    }

    /// `general_non_packed_constraint_flag`
    pub const fn non_packed(&self) -> bool {
        self.constraint(2)
    }

    /// `general_frame_only_constraint_flag`
    pub const fn frame_only(&self) -> bool {
        self.constraint(3)
    }

    /// The constraints of profiles 4 to 11, or `None` for other profiles.
    pub fn range_constraints(&self) -> Option<RangeConstraints> {
        self.conforms_to_any(&[4, 5, 6, 7, 8, 9, 10, 11])
            .then(|| RangeConstraints {
                max_12bit: self.constraint(4),
                max_10bit: self.constraint(5),
                max_8bit: self.constraint(6),
                max_422chroma: self.constraint(7),
                max_420chroma: self.constraint(8),
                max_monochrome: self.constraint(9),
                intra: self.constraint(10),
                lower_bit_rate: self.constraint(12),
                max_14bit: self
                    .conforms_to_any(&[5, 9, 10, 11])
                    .then(|| self.constraint(13)),
            })
    }

    /// `general_one_picture_only_constraint_flag`, or `None` for a profile that
    /// does not have it.
    pub fn one_picture_only(&self) -> Option<bool> {
        self.conforms_to_any(&[2, 4, 5, 6, 7, 8, 9, 10, 11])
            .then(|| self.constraint(11))
    }

    /// `general_inbld_flag`: whether a decoder needs a base layer from elsewhere.
    /// `None` for a profile that does not have the flag.
    pub fn inbld(&self) -> Option<bool> {
        self.conforms_to_any(&[1, 2, 3, 4, 5, 9, 11])
            .then(|| self.constraint(47))
    }
}

/// The parts of `profile_tier_level` that are present for each sub-layer but the
/// highest: everything but the level, and the level.
pub(super) struct SubLayers {
    parts: [(Option<ProfileTierLevel>, Option<u8>); 6],
    count: usize,
}

/// Reads the sub-layer part of `profile_tier_level`. There are 6 sub-layers
/// below the highest at most.
pub(super) fn read_sub_layers(
    reader: &mut BitReader,
    max_sub_layers_minus1: u8,
) -> Result<SubLayers> {
    let count = usize::from(max_sub_layers_minus1).min(6);
    let mut parts = [(None, None); 6];
    if count > 0 {
        // sub_layer_profile_present_flag and sub_layer_level_present_flag of
        // each sub-layer, padded with reserved bits to eight pairs.
        let mut present = reader.bits(16)?;
        for (profile, level) in &mut parts[..count] {
            if present & 0x8000 != 0 {
                *profile = Some(ProfileTierLevel::read_profile(reader)?);
            }
            if present & 0x4000 != 0 {
                *level = Some(reader.u8(8)?);
            }
            present <<= 2;
        }
    }
    Ok(SubLayers { parts, count })
}

impl SubLayers {
    /// Fills in what is not present from the next higher sub-layer. The highest
    /// one is like the whole stream (7.4.4).
    pub(super) fn resolve(self, general: ProfileTierLevel) -> Vec<ProfileTierLevel> {
        let mut layers = vec![general; self.count];
        let mut higher = general;
        for (layer, (profile, level)) in layers.iter_mut().zip(self.parts).rev() {
            *layer = ProfileTierLevel {
                level_idc: level.unwrap_or(higher.level_idc),
                ..profile.unwrap_or(higher)
            };
            higher = *layer;
        }
        layers
    }
}
