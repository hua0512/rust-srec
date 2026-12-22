use crate::{Result, TsError};

#[derive(Debug, Clone, Copy)]
pub(crate) struct ParsedPatHeader {
    pub table_id: u8,
    pub transport_stream_id: u16,
    pub version_number: u8,
    pub current_next_indicator: bool,
    pub section_number: u8,
    pub last_section_number: u8,
    pub programs_offset: usize,
    pub programs_end: usize,
}

pub(crate) fn parse_pat_header(data: &[u8]) -> Result<ParsedPatHeader> {
    if data.len() < 8 {
        return Err(TsError::InsufficientData {
            expected: 8,
            actual: data.len(),
        });
    }

    let table_id = data[0];
    if table_id != 0x00 {
        return Err(TsError::InvalidTableId {
            expected: 0x00,
            actual: table_id,
        });
    }

    let section_syntax_indicator = (data[1] & 0x80) != 0;
    if !section_syntax_indicator {
        return Err(TsError::ParseError(
            "PAT must have section syntax indicator set".to_string(),
        ));
    }

    let section_length = ((data[1] as u16 & 0x0F) << 8) | data[2] as u16;
    // Minimum PAT section_length is 9: 5-byte syntax header after section_length + 4-byte CRC32.
    if section_length < 9 {
        return Err(TsError::InvalidSectionLength(section_length));
    }

    let section_end = 3 + section_length as usize;
    if data.len() < section_end {
        return Err(TsError::InsufficientData {
            expected: section_end,
            actual: data.len(),
        });
    }

    let transport_stream_id = ((data[3] as u16) << 8) | data[4] as u16;
    let version_number = (data[5] >> 1) & 0x1F;
    let current_next_indicator = (data[5] & 0x01) != 0;
    let section_number = data[6];
    let last_section_number = data[7];
    let programs_offset = 8;
    let programs_end = section_end - 4;

    Ok(ParsedPatHeader {
        table_id,
        transport_stream_id,
        version_number,
        current_next_indicator,
        section_number,
        last_section_number,
        programs_offset,
        programs_end,
    })
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use crate::{PatRef, TsError};

    #[test]
    fn test_pat_invalid_table_id() {
        let data = vec![0x01, 0x80, 0x0D, 0x00, 0x01, 0x00, 0x00, 0x00];
        assert!(PatRef::parse(data.into()).is_err());
    }

    #[test]
    fn test_pat_insufficient_data() {
        let data = vec![0x00, 0x80];
        assert!(PatRef::parse(data.into()).is_err());
    }

    #[test]
    fn test_pat_basic_parsing() {
        // Example PAT with one program
        let data = vec![
            0x00, // Table ID
            0x80, // Section syntax indicator + section length high
            0x0D, // Section length low (13 bytes total)
            0x00,
            0x01, // Transport stream ID
            0x01, // Version 0 + current/next = 1
            0x00, // Section number
            0x00, // Last section number
            // Program 1
            0x00,
            0x01,        // Program number 1
            0xE0 | 0x10, // PMT PID high (0x1000)
            0x00,        // PMT PID low
            // CRC32 placeholder
            0x00,
            0x00,
            0x00,
            0x00,
        ];

        let pat = PatRef::parse(data.into()).unwrap();
        assert_eq!(pat.table_id, 0x00);
        assert_eq!(pat.transport_stream_id, 0x0001);
        assert_eq!(pat.version_number, 0);
        assert!(pat.current_next_indicator);
        assert_eq!(pat.program_count(), 1);
        let programs: Vec<_> = pat.programs().collect();
        assert_eq!(programs.len(), 1);
        assert_eq!(programs[0].program_number, 1);
        assert_eq!(programs[0].pmt_pid, 0x1000);
    }

    #[test]
    fn test_pat_rejects_section_length_below_9() {
        // section_length = 5 is smaller than the 5-byte header + 4-byte CRC32 minimum (9).
        let data = [0x00, 0x80, 0x05, 0x00, 0x01, 0x01, 0x00, 0x00];
        assert!(matches!(
            PatRef::parse(Bytes::copy_from_slice(&data)),
            Err(TsError::InvalidSectionLength(5))
        ));
    }
}
