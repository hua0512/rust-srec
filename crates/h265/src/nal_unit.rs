use bytes_util::{Error, Result};

/// A NAL unit header (7.3.1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NalUnitHeader {
    /// `nal_unit_type`
    pub nal_unit_type: NalUnitType,
    /// `nuh_layer_id`, which is 0 for the base layer.
    pub nuh_layer_id: u8,
    /// `nuh_temporal_id_plus1`, 1 to 7.
    pub nuh_temporal_id_plus1: u8,
}

impl NalUnitHeader {
    /// Reads the header at the start of a NAL unit.
    pub fn parse(nal: &[u8]) -> Result<Self> {
        let &[first, second, ..] = nal else {
            return Err(Error::UnexpectedEnd);
        };
        // forbidden_zero_bit
        if first & 0x80 != 0 || second & 7 == 0 {
            return Err(Error::Invalid("H.265 NAL unit header"));
        }
        Ok(Self {
            nal_unit_type: NalUnitType(first >> 1),
            nuh_layer_id: (first & 1) << 5 | second >> 3,
            nuh_temporal_id_plus1: second & 7,
        })
    }
}

/// `nal_unit_type` (table 7-1). The values without a name are reserved or
/// unspecified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NalUnitType(pub u8);

impl NalUnitType {
    /// Trailing picture that no other of its sub-layer refers to
    pub const TRAIL_N: Self = Self(0);
    /// Trailing picture
    pub const TRAIL_R: Self = Self(1);
    /// Temporal sub-layer access picture without references
    pub const TSA_N: Self = Self(2);
    /// Temporal sub-layer access picture
    pub const TSA_R: Self = Self(3);
    /// Step-wise temporal sub-layer access picture without references
    pub const STSA_N: Self = Self(4);
    /// Step-wise temporal sub-layer access picture
    pub const STSA_R: Self = Self(5);
    /// Random access decodable leading picture without references
    pub const RADL_N: Self = Self(6);
    /// Random access decodable leading picture
    pub const RADL_R: Self = Self(7);
    /// Random access skipped leading picture without references
    pub const RASL_N: Self = Self(8);
    /// Random access skipped leading picture
    pub const RASL_R: Self = Self(9);
    /// Broken link access picture that may have leading pictures
    pub const BLA_W_LP: Self = Self(16);
    /// Broken link access picture that may have decodable leading pictures
    pub const BLA_W_RADL: Self = Self(17);
    /// Broken link access picture without leading pictures
    pub const BLA_N_LP: Self = Self(18);
    /// Instantaneous decoding refresh picture that may have leading pictures
    pub const IDR_W_RADL: Self = Self(19);
    /// Instantaneous decoding refresh picture without leading pictures
    pub const IDR_N_LP: Self = Self(20);
    /// Clean random access picture
    pub const CRA: Self = Self(21);
    /// Video parameter set
    pub const VPS: Self = Self(32);
    /// Sequence parameter set
    pub const SPS: Self = Self(33);
    /// Picture parameter set
    pub const PPS: Self = Self(34);
    /// Access unit delimiter
    pub const ACCESS_UNIT_DELIMITER: Self = Self(35);
    /// End of sequence
    pub const END_OF_SEQUENCE: Self = Self(36);
    /// End of bitstream
    pub const END_OF_BITSTREAM: Self = Self(37);
    /// Filler data
    pub const FILLER_DATA: Self = Self(38);
    /// Supplemental enhancement information before the slices
    pub const PREFIX_SEI: Self = Self(39);
    /// Supplemental enhancement information after the slices
    pub const SUFFIX_SEI: Self = Self(40);

    /// The type of a NAL unit, or `None` when it has no valid header.
    pub fn of(nal: &[u8]) -> Option<Self> {
        NalUnitHeader::parse(nal)
            .ok()
            .map(|header| header.nal_unit_type)
    }

    /// Whether the unit is a coded slice segment.
    pub const fn is_slice(self) -> bool {
        self.0 < Self::VPS.0
    }
}
