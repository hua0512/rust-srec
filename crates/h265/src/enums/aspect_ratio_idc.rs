/// Interpretation of sample aspect ratio indicator.
///
/// ISO/IEC 23008-2 - Table E.1
#[derive(Debug, Clone, PartialEq)]
#[repr(u8)]
pub enum AspectRatioIdc {
    /// Unspecified
    Unspecified = 0,
    /// 1:1 (square)
    Square = 1,
    /// 12:11
    Aspect12_11 = 2,
    /// 10:11
    Aspect10_11 = 3,
    /// 16:11
    Aspect16_11 = 4,
    /// 40:33
    Aspect40_33 = 5,
    /// 24:11
    Aspect24_11 = 6,
    /// 20:11
    Aspect20_11 = 7,
    /// 32:11
    Aspect32_11 = 8,
    /// 80:33
    Aspect80_33 = 9,
    /// 18:11
    Aspect18_11 = 10,
    /// 15:11
    Aspect15_11 = 11,
    /// 64:33
    Aspect64_33 = 12,
    /// 160:99
    Aspect160_99 = 13,
    /// 4:3
    Aspect4_3 = 14,
    /// 3:2
    Aspect3_2 = 15,
    /// 2:1
    Aspect2_1 = 16,
    /// EXTENDED_SAR
    ExtendedSar = 255,
}

impl AspectRatioIdc {
    /// Standard `(sar_width, sar_height)` ratio for predefined values (`1..=16`,
    /// ISO/IEC 23008-2 Table E.1).
    ///
    /// Returns `None` for `Unspecified` and `ExtendedSar` (which carries
    /// explicit `sar_width`/`sar_height` fields in [`crate::AspectRatioInfo`]).
    pub const fn ratio(&self) -> Option<(u32, u32)> {
        match self {
            Self::Square => Some((1, 1)),
            Self::Aspect12_11 => Some((12, 11)),
            Self::Aspect10_11 => Some((10, 11)),
            Self::Aspect16_11 => Some((16, 11)),
            Self::Aspect40_33 => Some((40, 33)),
            Self::Aspect24_11 => Some((24, 11)),
            Self::Aspect20_11 => Some((20, 11)),
            Self::Aspect32_11 => Some((32, 11)),
            Self::Aspect80_33 => Some((80, 33)),
            Self::Aspect18_11 => Some((18, 11)),
            Self::Aspect15_11 => Some((15, 11)),
            Self::Aspect64_33 => Some((64, 33)),
            Self::Aspect160_99 => Some((160, 99)),
            Self::Aspect4_3 => Some((4, 3)),
            Self::Aspect3_2 => Some((3, 2)),
            Self::Aspect2_1 => Some((2, 1)),
            Self::Unspecified | Self::ExtendedSar => None,
        }
    }
}

impl From<u8> for AspectRatioIdc {
    fn from(value: u8) -> Self {
        match value {
            0 => AspectRatioIdc::Unspecified,
            1 => AspectRatioIdc::Square,
            2 => AspectRatioIdc::Aspect12_11,
            3 => AspectRatioIdc::Aspect10_11,
            4 => AspectRatioIdc::Aspect16_11,
            5 => AspectRatioIdc::Aspect40_33,
            6 => AspectRatioIdc::Aspect24_11,
            7 => AspectRatioIdc::Aspect20_11,
            8 => AspectRatioIdc::Aspect32_11,
            9 => AspectRatioIdc::Aspect80_33,
            10 => AspectRatioIdc::Aspect18_11,
            11 => AspectRatioIdc::Aspect15_11,
            12 => AspectRatioIdc::Aspect64_33,
            13 => AspectRatioIdc::Aspect160_99,
            14 => AspectRatioIdc::Aspect4_3,
            15 => AspectRatioIdc::Aspect3_2,
            16 => AspectRatioIdc::Aspect2_1,
            255 => AspectRatioIdc::ExtendedSar,
            _ => AspectRatioIdc::ExtendedSar,
        }
    }
}
