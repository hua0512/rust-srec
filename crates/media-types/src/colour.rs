/// How sample values stand for colours, as the code points of ITU-T H.273 that
/// all video codecs share. The value 2 means that a property is unspecified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColourInfo {
    /// `ColourPrimaries`, such as 1 for BT.709 and 9 for BT.2020.
    pub primaries: u8,
    /// `TransferCharacteristics`, such as 1 for BT.709 and 16 for PQ.
    pub transfer: u8,
    /// `MatrixCoefficients`, such as 1 for BT.709 and 9 for BT.2020.
    pub matrix: u8,
    /// `VideoFullRangeFlag`: whether black and white are at the ends of the
    /// sample range.
    pub full_range: bool,
}

impl Default for ColourInfo {
    /// Nothing is signalled. The range is then the limited one.
    fn default() -> Self {
        Self {
            primaries: Self::UNSPECIFIED,
            transfer: Self::UNSPECIFIED,
            matrix: Self::UNSPECIFIED,
            full_range: false,
        }
    }
}

impl ColourInfo {
    /// The code point of a property that is unknown or not signalled.
    pub const UNSPECIFIED: u8 = 2;

    /// Whether the video is high dynamic range, which the transfer function of
    /// PQ (HDR10, HDR10+) or HLG tells.
    ///
    /// Two kinds of HDR do not show here: Dolby Vision without a compatible
    /// base layer, and HLG that only an alternative transfer characteristics
    /// SEI message signals.
    pub const fn is_hdr(self) -> bool {
        const PQ: u8 = 16;
        const HLG: u8 = 18;
        matches!(self.transfer, PQ | HLG)
    }
}
