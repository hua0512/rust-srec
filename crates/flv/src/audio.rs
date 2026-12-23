//! # FLV Audio Module
//!
//! Identifiers in the header of FLV audio tags, for legacy tags and for the
//! FourCC-based ones of Enhanced RTMP v2. [`crate::FlvTag`] reads the tags.
//!
//! ## Specifications
//!
//! - [E-RTMP v2 specification](https://github.com/veovera/enhanced-rtmp/blob/main/docs/enhanced/enhanced-rtmp-v2.md#enhanced-audio)
//!
//! ## Credits
//!
//! Based on the work of [ScuffleCloud project](https://github.com/ScuffleCloud/scuffle/blob/main/crates/flv/src/audio.rs)
//!
//! ## License
//!
//! MIT License
//!
//! ## Authors
//!
//! - ScuffleCloud project contributors
//! - hua0512

use std::io;

#[repr(u8)]
#[derive(Debug, Clone, PartialEq, Copy)]
pub enum SoundFormat {
    /// Uncompressed PCM audio
    Pcm = 0,
    /// ADPCM compressed audio
    AdPcm = 1,
    Mp3 = 2,
    PcmLe = 3,
    Nellymoser16khzMono = 4,
    Nellymoser8khzMono = 5,
    Nellymoser = 6,
    G711ALaw = 7,
    G711MuLaw = 8,
    // New in E-RTMP v2
    ExHeader = 9,
    Aac = 10,
    Speex = 11,
    Mp38k = 14,
    DeviceSpecific = 15,
}

impl TryFrom<u8> for SoundFormat {
    type Error = io::Error;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Ok(match value {
            0 => SoundFormat::Pcm,
            1 => SoundFormat::AdPcm,
            2 => SoundFormat::Mp3,
            3 => SoundFormat::PcmLe,
            4 => SoundFormat::Nellymoser16khzMono,
            5 => SoundFormat::Nellymoser8khzMono,
            6 => SoundFormat::Nellymoser,
            7 => SoundFormat::G711ALaw,
            8 => SoundFormat::G711MuLaw,
            9 => SoundFormat::ExHeader,
            10 => SoundFormat::Aac,
            11 => SoundFormat::Speex,
            14 => SoundFormat::Mp38k,
            15 => SoundFormat::DeviceSpecific,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Invalid sound format: {value}"),
                ));
            }
        })
    }
}

/// `AudioPacketType` of Enhanced RTMP v2.
#[repr(u8)]
#[derive(Debug, Clone, PartialEq, Copy)]
pub enum AudioPacketType {
    SequenceStart = 0,
    CodecFrames = 1,
    SequenceEnd = 2,
    MultichannelConfig = 4,
    Multitrack = 5,
    ModEx = 7,
}

#[repr(u8)]
#[derive(Debug, Clone, PartialEq, Copy)]
// New in E-RTMP v2, Audio FourCC
pub enum AudioFourCC {
    Ac3,
    Eac3,
    Opus,
    Mp3,
    Flac,
    Aac,
}

impl AudioFourCC {
    pub fn from_u32(value: u32) -> Result<Self, io::Error> {
        Ok(match value {
            // Enhanced RTMP AudioFourCc values, packed in network byte order.
            0x61632D33 => AudioFourCC::Ac3,  // "ac-3"
            0x65632D33 => AudioFourCC::Eac3, // "ec-3"
            0x4F707573 => AudioFourCC::Opus, // "Opus"
            0x2E6D7033 => AudioFourCC::Mp3,  // ".mp3"
            0x664C6143 => AudioFourCC::Flac, // "fLaC"
            0x6D703461 => AudioFourCC::Aac,  // "mp4a"
            _ => {
                // Historical aliases are accepted only on read.
                match value {
                    // Accept identifiers emitted by older versions; write the
                    // Enhanced RTMP AudioFourCc value "ec-3" for new metadata.
                    0x6561632D | 0x65616333 => AudioFourCC::Eac3,
                    0x61616300 => AudioFourCC::Aac, // "aac\0"
                    _ => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("Invalid or unknown audio fourcc: 0x{value:08x}"),
                        ));
                    }
                }
            }
        })
    }

    /// Returns the canonical 32-bit big-endian value of the FourCC.
    ///
    /// Matches `as_bytes`; `from_u32` additionally accepts the alternate
    /// spellings ("eac-", "eac3", "aac\0") as input.
    pub const fn as_u32(&self) -> u32 {
        match self {
            AudioFourCC::Ac3 => 0x61632D33,  // "ac-3"
            AudioFourCC::Eac3 => 0x65632D33, // "ec-3"
            AudioFourCC::Opus => 0x4F707573, // "Opus"
            AudioFourCC::Mp3 => 0x2E6D7033,  // ".mp3"
            AudioFourCC::Flac => 0x664C6143, // "fLaC"
            AudioFourCC::Aac => 0x6D703461,  // "mp4a"
        }
    }

    pub fn as_bytes(&self) -> &'static [u8] {
        match self {
            AudioFourCC::Ac3 => b"ac-3", // Use consistent representation
            AudioFourCC::Eac3 => b"ec-3",
            AudioFourCC::Opus => b"Opus",
            AudioFourCC::Mp3 => b".mp3",
            AudioFourCC::Flac => b"fLaC", // Match spec example
            AudioFourCC::Aac => b"mp4a",  // Common FourCC
        }
    }
}

/// Audio codec identifier used by legacy and enhanced FLV tags.
///
/// Legacy FLV stores a numeric [`SoundFormat`], while enhanced FLV stores an
/// [`AudioFourCC`]. Keeping both representations prevents enhanced codecs such
/// as Opus from being flattened into the [`SoundFormat::ExHeader`] marker.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AudioCodec {
    Legacy(SoundFormat),
    Enhanced(AudioFourCC),
}

impl AudioCodec {
    /// Returns the numeric representation used by FLV `onMetaData`.
    ///
    /// Legacy codecs use their numeric sound format. Enhanced codecs use the
    /// big-endian numeric value of their FourCC, as required by Enhanced RTMP.
    pub const fn as_u32(&self) -> u32 {
        match self {
            Self::Legacy(sound_format) => *sound_format as u8 as u32,
            Self::Enhanced(four_cc) => four_cc.as_u32(),
        }
    }
}

impl From<SoundFormat> for AudioCodec {
    fn from(codec: SoundFormat) -> Self {
        Self::Legacy(codec)
    }
}

impl From<AudioFourCC> for AudioCodec {
    fn from(codec: AudioFourCC) -> Self {
        Self::Enhanced(codec)
    }
}

impl TryFrom<u32> for AudioCodec {
    type Error = io::Error;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        if let Ok(value) = u8::try_from(value)
            && let Ok(sound_format) = SoundFormat::try_from(value)
        {
            return Ok(Self::Legacy(sound_format));
        }

        AudioFourCC::from_u32(value).map(Self::Enhanced)
    }
}

impl From<AudioCodec> for u32 {
    fn from(codec: AudioCodec) -> Self {
        codec.as_u32()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enhanced_eac3_uses_the_standard_fourcc() {
        assert_eq!(
            AudioFourCC::from_u32(u32::from_be_bytes(*b"ec-3")).unwrap(),
            AudioFourCC::Eac3
        );
        assert_eq!(AudioFourCC::Eac3.as_u32().to_be_bytes(), *b"ec-3");
        assert_eq!(AudioFourCC::Eac3.as_bytes(), b"ec-3");
        let tag = crate::FlvTag::new(
            0,
            0,
            crate::FlvTagType::Audio,
            false,
            bytes::Bytes::from_static(b"\x90ec-3\0"),
        );
        assert_eq!(
            tag.get_audio_codec(),
            Some(AudioCodec::Enhanced(AudioFourCC::Eac3))
        );
        assert!(tag.is_audio_sequence_header());
    }

    #[test]
    fn test_audio_codec_numeric_representation() {
        let cases = [
            (AudioCodec::Legacy(SoundFormat::Aac), 10),
            (AudioCodec::Legacy(SoundFormat::Mp3), 2),
            (AudioCodec::Enhanced(AudioFourCC::Ac3), 0x6163_2D33),
            (AudioCodec::Enhanced(AudioFourCC::Eac3), 0x6563_2D33),
            (AudioCodec::Enhanced(AudioFourCC::Opus), 0x4F70_7573),
            (AudioCodec::Enhanced(AudioFourCC::Mp3), 0x2E6D_7033),
            (AudioCodec::Enhanced(AudioFourCC::Flac), 0x664C_6143),
            (AudioCodec::Enhanced(AudioFourCC::Aac), 0x6D70_3461),
        ];

        for (codec, value) in cases {
            assert_eq!(codec.as_u32(), value);
            assert_eq!(AudioCodec::try_from(value).unwrap(), codec);
        }
        // 12 and 13 are unassigned sound formats and no FourCC.
        assert!(AudioCodec::try_from(12).is_err());
    }
}
