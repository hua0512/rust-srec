/// `nal_unit_type` (table 7-1). The values without a name are reserved or
/// unspecified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NalUnitType(pub u8);

impl NalUnitType {
    /// Coded slice of a non-IDR picture
    pub const NON_IDR_SLICE: Self = Self(1);
    /// Coded slice data partition A
    pub const DATA_PARTITION_A: Self = Self(2);
    /// Coded slice data partition B
    pub const DATA_PARTITION_B: Self = Self(3);
    /// Coded slice data partition C
    pub const DATA_PARTITION_C: Self = Self(4);
    /// Coded slice of an IDR picture
    pub const IDR_SLICE: Self = Self(5);
    /// Supplemental enhancement information
    pub const SEI: Self = Self(6);
    /// Sequence parameter set
    pub const SPS: Self = Self(7);
    /// Picture parameter set
    pub const PPS: Self = Self(8);
    /// Access unit delimiter
    pub const ACCESS_UNIT_DELIMITER: Self = Self(9);
    /// End of sequence
    pub const END_OF_SEQUENCE: Self = Self(10);
    /// End of stream
    pub const END_OF_STREAM: Self = Self(11);
    /// Filler data
    pub const FILLER_DATA: Self = Self(12);
    /// Sequence parameter set extension
    pub const SPS_EXTENSION: Self = Self(13);
    /// Prefix NAL unit
    pub const PREFIX: Self = Self(14);
    /// Subset sequence parameter set
    pub const SUBSET_SPS: Self = Self(15);
    /// Depth parameter set
    pub const DEPTH_PARAMETER_SET: Self = Self(16);
    /// Coded slice of an auxiliary coded picture without partitioning
    pub const AUXILIARY_SLICE: Self = Self(19);
    /// Coded slice extension
    pub const SLICE_EXTENSION: Self = Self(20);
    /// Coded slice extension for a depth view or a 3D-AVC texture view
    pub const DEPTH_SLICE_EXTENSION: Self = Self(21);

    /// The type of a NAL unit, or `None` when it has no valid header.
    pub fn of(nal: &[u8]) -> Option<Self> {
        nal.first()
            // forbidden_zero_bit
            .filter(|&header| header & 0x80 == 0)
            .map(|header| Self(header & 0x1f))
    }

    /// Whether the unit is a coded slice of the base view.
    pub const fn is_slice(self) -> bool {
        matches!(self.0, 1..=5)
    }
}
