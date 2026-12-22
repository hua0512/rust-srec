/// PAT PID (always 0x0000)
pub const PID_PAT: u16 = 0x0000;

/// NULL PID (always 0x1FFF)
pub const PID_NULL: u16 = 0x1FFF;

/// CAT PID (always 0x0001)
pub const PID_CAT: u16 = 0x0001;

/// Continuity counter status for a packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuityStatus {
    /// First packet seen for this PID
    Initial,
    /// Continuity is correct
    Ok,
    /// Discontinuity detected
    Discontinuity { expected: u8, actual: u8 },
    /// Duplicate packet (same CC as previous)
    Duplicate,
}

/// Continuity counter handling mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContinuityMode {
    /// Do not evaluate continuity counters.
    #[default]
    Disabled,
    /// Validate continuity counters and continue parsing while reporting issues.
    Warn,
    /// Validate continuity counters and fail parsing on the first issue.
    Strict,
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use crate::{TsError, TsPacketRef};

    /// A zeroed 188-byte packet with the given control byte and the bytes that
    /// follow the header.
    fn packet(control: u8, after_header: &[u8]) -> Bytes {
        let mut data = vec![0u8; 188];
        data[0] = 0x47;
        data[3] = control;
        data[4..4 + after_header.len()].copy_from_slice(after_header);
        data.into()
    }

    #[test]
    fn rejects_wrong_sync_byte_and_size() {
        let mut data = vec![0u8; 188];
        data[0] = 0x46;
        assert!(matches!(
            TsPacketRef::parse(data.into()),
            Err(TsError::InvalidSyncByte(0x46))
        ));
        assert!(matches!(
            TsPacketRef::parse(vec![0x47; 187].into()),
            Err(TsError::InvalidPacketSize(187))
        ));
    }

    #[test]
    fn parses_header_fields() {
        let mut data = vec![0u8; 188];
        data[..4].copy_from_slice(&[0x47, 0xE1, 0x23, 0x9A]);

        let packet = TsPacketRef::parse(data.into()).unwrap();
        assert!(packet.transport_error_indicator);
        assert!(packet.payload_unit_start_indicator);
        assert!(packet.transport_priority);
        assert_eq!(packet.pid, 0x123);
        assert_eq!(packet.transport_scrambling_control, 2);
        assert_eq!(packet.adaptation_field_control, 1);
        assert_eq!(packet.continuity_counter, 10);
    }

    #[test]
    fn adaptation_field_absent_or_empty_is_none() {
        let payload_only = TsPacketRef::parse(packet(0x10, &[])).unwrap();
        assert!(payload_only.parse_adaptation_field().is_none());

        let zero_length = TsPacketRef::parse(packet(0x30, &[0])).unwrap();
        assert!(zero_length.parse_adaptation_field().is_none());
    }

    #[test]
    fn adaptation_field_flags_and_pcr() {
        // Length 1, random access indicator only.
        let packet_with_rai = TsPacketRef::parse(packet(0x30, &[1, 0x40])).unwrap();
        let field = packet_with_rai.parse_adaptation_field().unwrap();
        assert!(field.random_access_indicator);
        assert!(!field.discontinuity_indicator);
        assert!(field.pcr().is_none());

        // Length 7: the PCR flag and a zero PCR.
        let packet_with_pcr = TsPacketRef::parse(packet(0x20, &[7, 0x10])).unwrap();
        let pcr = packet_with_pcr
            .parse_adaptation_field()
            .unwrap()
            .pcr()
            .unwrap();
        assert_eq!((pcr.base, pcr.extension), (0, 0));
    }
}
