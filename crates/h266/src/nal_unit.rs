use bytes_util::{Error, Result};

/// A NAL unit header (7.3.1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NalUnitHeader {
    /// `nuh_layer_id`, 0 to 55.
    pub nuh_layer_id: u8,
    /// `nal_unit_type`
    pub nal_unit_type: NalUnitType,
    /// `nuh_temporal_id_plus1`, 1 to 7.
    pub nuh_temporal_id_plus1: u8,
}

impl NalUnitHeader {
    /// Reads the header at the start of a NAL unit.
    pub fn parse(nal: &[u8]) -> Result<Self> {
        let &[first, second, ..] = nal else {
            return Err(Error::UnexpectedEnd);
        };
        // forbidden_zero_bit. nuh_reserved_zero_bit is ignored.
        if first & 0x80 != 0 || second & 7 == 0 {
            return Err(Error::Invalid("H.266 NAL unit header"));
        }
        Ok(Self {
            nuh_layer_id: first & 0x3f,
            nal_unit_type: NalUnitType(second >> 3),
            nuh_temporal_id_plus1: second & 7,
        })
    }
}

/// `nal_unit_type` (table 5). The values without a name are reserved or
/// unspecified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NalUnitType(pub u8);

impl NalUnitType {
    /// Trailing picture
    pub const TRAIL: Self = Self(0);
    /// Step-wise temporal sublayer access picture
    pub const STSA: Self = Self(1);
    /// Random access decodable leading picture
    pub const RADL: Self = Self(2);
    /// Random access skipped leading picture
    pub const RASL: Self = Self(3);
    /// Instantaneous decoding refresh picture that may have leading pictures
    pub const IDR_W_RADL: Self = Self(7);
    /// Instantaneous decoding refresh picture without leading pictures
    pub const IDR_N_LP: Self = Self(8);
    /// Clean random access picture
    pub const CRA: Self = Self(9);
    /// Gradual decoding refresh picture
    pub const GDR: Self = Self(10);
    /// Operating point information
    pub const OPI: Self = Self(12);
    /// Decoding capability information
    pub const DCI: Self = Self(13);
    /// Video parameter set
    pub const VPS: Self = Self(14);
    /// Sequence parameter set
    pub const SPS: Self = Self(15);
    /// Picture parameter set
    pub const PPS: Self = Self(16);
    /// Adaptation parameter set before the slices
    pub const PREFIX_APS: Self = Self(17);
    /// Adaptation parameter set after the slices
    pub const SUFFIX_APS: Self = Self(18);
    /// Picture header
    pub const PICTURE_HEADER: Self = Self(19);
    /// Access unit delimiter
    pub const ACCESS_UNIT_DELIMITER: Self = Self(20);
    /// End of sequence
    pub const END_OF_SEQUENCE: Self = Self(21);
    /// End of bitstream
    pub const END_OF_BITSTREAM: Self = Self(22);
    /// Supplemental enhancement information before the slices
    pub const PREFIX_SEI: Self = Self(23);
    /// Supplemental enhancement information after the slices
    pub const SUFFIX_SEI: Self = Self(24);
    /// Filler data
    pub const FILLER_DATA: Self = Self(25);

    /// The type of a NAL unit, or `None` when it has no valid header.
    pub fn of(nal: &[u8]) -> Option<Self> {
        NalUnitHeader::parse(nal)
            .ok()
            .map(|header| header.nal_unit_type)
    }

    /// Whether the unit is a coded slice.
    pub const fn is_slice(self) -> bool {
        self.0 < Self::OPI.0
    }
}
