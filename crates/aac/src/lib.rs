//! AAC stream configuration: `AudioSpecificConfig` and ADTS frame headers, after
//! ISO/IEC 14496-3:2019, whose section and table numbers the documentation uses.
//!
//! ```
//! # fn main() -> aac::Result<()> {
//! let config = aac::AudioSpecificConfig::parse(&[0x12, 0x10])?;
//! assert_eq!(config.audio_object_type, aac::AudioObjectType::AAC_LC);
//! assert_eq!(config.sampling_frequency, 44_100);
//! assert_eq!(config.channels(), Some(2));
//! # Ok(())
//! # }
//! ```
//!
//! # License
//!
//! This project is licensed under the [MIT](https://github.com/hua0512/rust-srec/blob/main/LICENSE-MIT) or
//! [Apache-2.0](https://github.com/hua0512/rust-srec/blob/main/LICENSE-APACHE) license. You can choose between one of
//! them if you use this work.
//!
//! `SPDX-License-Identifier: MIT OR Apache-2.0`
#![cfg_attr(all(coverage_nightly, test), feature(coverage_attribute))]
#![deny(missing_docs)]
#![deny(unsafe_code)]

use bytes_util::BitReader;

pub use bytes_util::{Error, Result};

/// `audioObjectType` (table 1.17). Values without a name here are other audio
/// codecs and tools, or reserved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AudioObjectType(pub u8);

impl AudioObjectType {
    /// AAC Main
    pub const AAC_MAIN: Self = Self(1);
    /// AAC Low Complexity
    pub const AAC_LC: Self = Self(2);
    /// AAC Scalable Sample Rate
    pub const AAC_SSR: Self = Self(3);
    /// AAC Long Term Prediction
    pub const AAC_LTP: Self = Self(4);
    /// Spectral band replication, which HE-AAC adds to another type
    pub const SBR: Self = Self(5);
    /// Parametric stereo, which HE-AAC v2 adds to SBR
    pub const PS: Self = Self(29);
    /// Unified speech and audio coding, as in xHE-AAC
    pub const USAC: Self = Self(42);

    /// Reads a type, which has more bits when it is above 30 (table 1.20).
    fn read(reader: &mut BitReader) -> Result<Self> {
        match reader.u8(5)? {
            // audioObjectTypeExt
            31 => Ok(Self(32 + reader.u8(6)?)),
            object_type => Ok(Self(object_type)),
        }
    }
}

/// `samplingFrequencyIndex` (table 1.22).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SamplingFrequencyIndex(pub u8);

impl SamplingFrequencyIndex {
    /// The frequency follows as a number of its own.
    pub const ESCAPE: Self = Self(0xf);

    /// The frequency in Hz, or `None` for the escape value and reserved ones.
    pub fn frequency(self) -> Option<u32> {
        const FREQUENCIES: [u32; 13] = [
            96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025,
            8_000, 7_350,
        ];
        FREQUENCIES.get(usize::from(self.0)).copied()
    }
}

/// The start of an `AudioSpecificConfig` (1.6.2.1, table 1.19). What follows
/// depends on the object type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioSpecificConfig {
    /// `audioObjectType`
    pub audio_object_type: AudioObjectType,
    /// `samplingFrequency` in Hz.
    ///
    /// A stream with spectral band replication has the core coder's rate here,
    /// which can be half of what a decoder outputs.
    pub sampling_frequency: u32,
    /// `channelConfiguration`
    pub channel_configuration: u8,
}

impl AudioSpecificConfig {
    /// Reads the fields. The Null object type and a zero rate are errors.
    pub fn parse(config: &[u8]) -> Result<Self> {
        let mut reader = BitReader::new(config);
        let audio_object_type = AudioObjectType::read(&mut reader)?;
        if audio_object_type.0 == 0 {
            return Err(Error::Invalid("audioObjectType"));
        }
        let sampling_frequency = match SamplingFrequencyIndex(reader.u8(4)?) {
            SamplingFrequencyIndex::ESCAPE => Some(reader.bits(24)?).filter(|rate| *rate > 0),
            index => index.frequency(),
        };
        Ok(Self {
            audio_object_type,
            sampling_frequency: sampling_frequency.ok_or(Error::Invalid("samplingFrequency"))?,
            channel_configuration: reader.u8(4)?,
        })
    }

    /// The number of output channels (table 1.23), or `None` when it is defined
    /// elsewhere in the stream or reserved.
    pub const fn channels(&self) -> Option<u8> {
        match self.channel_configuration {
            channels @ 1..=6 => Some(channels),
            // 6.1
            11 => Some(7),
            // 7.1 with front, with back and with top channels
            7 | 12 | 14 => Some(8),
            // 22.2
            13 => Some(24),
            _ => None,
        }
    }
}

/// The header of an ADTS frame (1.A.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdtsHeader {
    /// The audio object type, which the header stores as `profile_ObjectType`.
    pub audio_object_type: AudioObjectType,
    /// `sampling_frequency_index`, which is not an escape or reserved value.
    pub sampling_frequency_index: SamplingFrequencyIndex,
    /// `channel_configuration`, 1 to 7.
    pub channel_configuration: u8,
    /// Bytes in the header: 7, or 9 with a CRC.
    pub header_length: usize,
    /// Bytes in the frame, with its header.
    pub frame_length: usize,
    /// Raw data blocks in the frame, each of 1024 samples.
    pub raw_data_blocks: u8,
}

impl AdtsHeader {
    /// Reads the header at the start of a frame.
    ///
    /// Channel configuration 0 is an error, because the channels are then only
    /// known from the payload.
    pub fn parse(frame: &[u8]) -> Result<Self> {
        let mut reader = BitReader::new(frame);
        if reader.bits(12)? != 0xfff {
            return Err(Error::Invalid("ADTS syncword"));
        }
        // ID
        reader.skip(1)?;
        if reader.bits(2)? != 0 {
            return Err(Error::Invalid("ADTS layer"));
        }
        let protection_absent = reader.flag()?;
        // The object type without the Null one, so off by one.
        let audio_object_type = AudioObjectType(reader.u8(2)? + 1);
        let sampling_frequency_index = SamplingFrequencyIndex(reader.u8(4)?);
        if sampling_frequency_index.frequency().is_none() {
            return Err(Error::Invalid("ADTS sampling_frequency_index"));
        }
        // private_bit
        reader.skip(1)?;
        let channel_configuration = reader.u8(3)?;
        if channel_configuration == 0 {
            return Err(Error::Invalid("ADTS channel_configuration"));
        }
        // original_copy, home, copyright_identification_bit,
        // copyright_identification_start
        reader.skip(4)?;
        let frame_length = reader.bits(13)? as usize;
        // adts_buffer_fullness
        reader.skip(11)?;
        let raw_data_blocks = reader.u8(2)? + 1;
        let header_length = if protection_absent { 7 } else { 9 };
        if frame_length < header_length {
            return Err(Error::Invalid("ADTS frame length"));
        }
        Ok(Self {
            audio_object_type,
            sampling_frequency_index,
            channel_configuration,
            header_length,
            frame_length,
            raw_data_blocks,
        })
    }

    /// The sampling frequency in Hz.
    pub fn sampling_frequency(&self) -> u32 {
        self.sampling_frequency_index
            .frequency()
            .unwrap_or_default()
    }

    /// The `AudioSpecificConfig` that describes the stream, as MP4 and FLV
    /// sequence headers carry it. Its `GASpecificConfig` is zero: 1024-sample
    /// frames, no core coder and no extension.
    pub fn audio_specific_config(&self) -> [u8; 2] {
        let config = u16::from(self.audio_object_type.0) << 11
            | u16::from(self.sampling_frequency_index.0) << 7
            | u16::from(self.channel_configuration) << 3;
        config.to_be_bytes()
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;

    #[test]
    fn configs_give_the_rate_and_the_channels_of_each_layout() {
        // FFmpeg's AAC-LC 44.1 kHz stereo, with SBR signalled as absent after
        // the core fields. Then an escaped object type and an explicit rate.
        for (config, object_type, rate) in [
            (
                &[0x12, 0x10, 0x56, 0xe5, 0x00][..],
                AudioObjectType::AAC_LC,
                44_100,
            ),
            (&[0xf9, 0x46, 0x40], AudioObjectType::USAC, 48_000),
            (
                &[0x17, 0x80, 0x5d, 0xc0, 0x10],
                AudioObjectType::AAC_LC,
                48_000,
            ),
        ] {
            let parsed = AudioSpecificConfig::parse(config).unwrap();
            assert_eq!(parsed.audio_object_type, object_type);
            assert_eq!(parsed.sampling_frequency, rate);
            assert_eq!(parsed.channels(), Some(2));
        }
        let channels = |configuration: u8| {
            AudioSpecificConfig::parse(&[0x11, 0x80 | configuration << 3])
                .unwrap()
                .channels()
        };
        assert_eq!(channels(0), None);
        assert_eq!(channels(6), Some(6));
        assert_eq!(channels(7), Some(8));
        assert_eq!(channels(8), None);
        assert_eq!(channels(11), Some(7));
        assert_eq!(channels(13), Some(24));
    }

    #[test]
    fn unusable_configs_are_errors() {
        // Truncated, Null object type, reserved frequency index, zero rate.
        for config in [
            &[][..],
            &[0x12],
            &[0x17, 0x80],
            &[0x01, 0x90],
            &[0x16, 0x90],
            &[0x17, 0x80, 0, 0, 0x10],
        ] {
            assert!(AudioSpecificConfig::parse(config).is_err(), "{config:02x?}");
        }
    }

    #[test]
    fn adts_headers_give_frame_layout_and_audio_specific_config() {
        // A live AAC-LC 22.05 kHz mono frame; FFmpeg's 44.1 kHz stereo
        // encoder output with the AudioSpecificConfig FFmpeg writes for it;
        // the same header with a CRC and two raw data blocks.
        let cases = [
            (*b"\xff\xf1\x5c\x40\x45\xa0\xd0", (7, 557, 1), [0x13, 0x88]),
            (*b"\xff\xf1\x50\x80\x2a\xff\xfc", (7, 343, 1), [0x12, 0x10]),
            (*b"\xff\xf0\x50\x80\x2a\xff\xfd", (9, 343, 2), [0x12, 0x10]),
        ];
        for (header, layout, config) in cases {
            let adts = AdtsHeader::parse(&header).unwrap();
            assert_eq!(
                (adts.header_length, adts.frame_length, adts.raw_data_blocks),
                layout
            );
            assert_eq!(adts.audio_specific_config(), config);
            let parsed = AudioSpecificConfig::parse(&config).unwrap();
            assert_eq!(parsed.audio_object_type, adts.audio_object_type);
            assert_eq!(parsed.sampling_frequency, adts.sampling_frequency());
        }
    }

    #[test]
    fn invalid_adts_headers_are_errors() {
        let valid = *b"\xff\xf1\x50\x80\x2a\xff\xfc";
        // Sync word, layer, frequency index, channel configuration 0, and a
        // frame length of 4.
        for (index, byte) in [(1, 0xe1), (1, 0xf3), (2, 0x74), (3, 0), (4, 0)] {
            let mut header = valid;
            header[index] = byte;
            if index == 4 {
                header[3] = 0x80;
                header[5] = 0x9f;
            }
            assert!(AdtsHeader::parse(&header).is_err(), "{header:02x?}");
        }
        assert_eq!(AdtsHeader::parse(&valid[..6]), Err(Error::UnexpectedEnd));
    }
}
