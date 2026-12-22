use bytes::Bytes;

/// Program Clock Reference (PCR) — 33-bit base @ 90kHz + 9-bit extension @ 27MHz
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcr {
    /// 33-bit base value at 90 kHz
    pub base: u64,
    /// 9-bit extension value at 27 MHz
    pub extension: u16,
}

impl Pcr {
    /// Parse PCR from exactly 6 bytes.
    ///
    /// Layout: `[base32..25][base24..17][base16..9][base8..1][base0 | reserved(6) | ext_high][ext_low]`
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < 6 {
            return None;
        }
        let base = ((data[0] as u64) << 25)
            | ((data[1] as u64) << 17)
            | ((data[2] as u64) << 9)
            | ((data[3] as u64) << 1)
            | ((data[4] as u64) >> 7);
        let extension = (((data[4] & 0x01) as u16) << 8) | data[5] as u16;
        Some(Pcr { base, extension })
    }

    /// Full PCR value at 27 MHz resolution.
    pub fn as_27mhz(&self) -> u64 {
        self.base * 300 + self.extension as u64
    }

    /// PCR as seconds (floating point).
    pub fn as_seconds(&self) -> f64 {
        self.as_27mhz() as f64 / 27_000_000.0
    }
}

/// Zero-copy adaptation field reference.
///
/// Flags are parsed eagerly and the PCR lazily.
#[derive(Debug, Clone)]
pub struct AdaptationFieldRef {
    data: Bytes,
    pub discontinuity_indicator: bool,
    pub random_access_indicator: bool,
    pub elementary_stream_priority_indicator: bool,
    pcr_flag: bool,
}

impl AdaptationFieldRef {
    /// Parse an adaptation field reference from its data bytes (after the length byte).
    pub fn parse(data: Bytes) -> Option<Self> {
        if data.is_empty() {
            return None;
        }

        let flags = data[0];
        Some(AdaptationFieldRef {
            data,
            discontinuity_indicator: (flags & 0x80) != 0,
            random_access_indicator: (flags & 0x40) != 0,
            elementary_stream_priority_indicator: (flags & 0x20) != 0,
            pcr_flag: (flags & 0x10) != 0,
        })
    }

    /// Get PCR if present. Parsed lazily from known offset.
    pub fn pcr(&self) -> Option<Pcr> {
        if !self.pcr_flag {
            return None;
        }
        // PCR starts at offset 1 (after flags byte)
        if self.data.len() < 7 {
            return None;
        }
        Pcr::parse(&self.data[1..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pcr_parse_max() {
        // PCR base = max 33-bit (0x1FFFFFFFF), extension = max 9-bit (0x1FF)
        let data = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        let pcr = Pcr::parse(&data).unwrap();
        assert_eq!(pcr.base, 0x1_FFFF_FFFF);
        assert_eq!(pcr.extension, 0x1FF);
    }

    #[test]
    fn parses_flags_without_pcr() {
        let field = AdaptationFieldRef::parse(Bytes::from_static(&[0x40])).unwrap();
        assert!(!field.discontinuity_indicator);
        assert!(field.random_access_indicator);
        assert!(!field.elementary_stream_priority_indicator);
        assert!(field.pcr().is_none());
    }

    #[test]
    fn parses_pcr() {
        // base = 90000 (1 second at 90 kHz), extension = 0.
        let field = AdaptationFieldRef::parse(Bytes::from_static(&[
            0x10, 0x00, 0x00, 0xAF, 0xC8, 0x7E, 0x00,
        ]))
        .unwrap();
        let pcr = field.pcr().unwrap();
        assert_eq!(pcr.base, 90000);
        assert_eq!(pcr.extension, 0);
    }

    #[test]
    fn truncated_pcr_and_empty_field_are_none() {
        let truncated = AdaptationFieldRef::parse(Bytes::from_static(&[0x10, 0x00, 0x00])).unwrap();
        assert!(truncated.pcr().is_none());
        assert!(AdaptationFieldRef::parse(Bytes::new()).is_none());
    }
}
