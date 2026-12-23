//! # FLV Video Module
//!
//! Identifiers in the header of FLV video tags, for legacy tags and for the
//! FourCC-based ones of Enhanced RTMP v2. [`crate::FlvTag`] reads the tags.
//!
//! ## Specifications
//!
//! - [E-RTMP v2 specification](https://github.com/veovera/enhanced-rtmp/blob/main/docs/enhanced/enhanced-rtmp-v2.md#enhanced-video)
//! - [Flash Video File Format Specification v10](https://www.adobe.com/content/dam/acom/en/devnet/flv/video_file_format_spec_v10.pdf)
//! - [Flash Video File Format Specification v10.1](https://www.adobe.com/content/dam/acom/en/devnet/flv/video_file_format_spec_v10_1.pdf)
//!
//! ## Credits
//!
//! Based on specifications from Adobe and the E-RTMP project.
//!
//! Based on the work of [ScuffleCloud project](https://github.com/ScuffleCloud/scuffle/blob/main/crates/flv/src/video.rs)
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

/// Represents the type of video frame in an FLV video tag
#[repr(u8)]
#[derive(Debug, Clone, PartialEq, Copy)]
pub enum VideoFrameType {
    /// Key frame (for AVC, a seekable frame)
    KeyFrame = 1,

    /// Inter frame, for AVC, a non-key seekable frame
    InterFrame = 2,

    /// Disposable inter frame, H.263 only
    DisposableInterFrame = 3,

    /// Generated key frame, reserved for server use only
    GeneratedKeyFrame = 4,

    /// Video info/command frame
    ///
    /// If videoFrameType is not ignored and is set to VideoFrameType::VideoInfoFrame,
    /// the payload will not contain video data. Instead, (Ex)VideoTagHeader
    /// will be followed by a UI8, representing the following meanings:
    ///
    /// * 0 = Start of client-side seeking video frame sequence
    /// * 1 = End of client-side seeking video frame sequence
    ///
    /// frameType is ignored if videoPacketType is Metadata
    VideoInfoFrame = 5,
    // Reserved for future use
    // Reserved = 6,

    // Reserved for future use
    // Reserved2 = 7,
}

impl TryFrom<u8> for VideoFrameType {
    type Error = std::io::Error;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Some(Self::KeyFrame),
            2 => Some(Self::InterFrame),
            3 => Some(Self::DisposableInterFrame),
            4 => Some(Self::GeneratedKeyFrame),
            5 => Some(Self::VideoInfoFrame),
            // 6 => Some(Self::Reserved),
            // 7 => Some(Self::Reserved2),
            _ => None,
        }
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Invalid video frame type: {value}"),
            )
        })
    }
}

#[repr(u8)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Copy)]
pub enum VideoCodecId {
    /// Sorenson H.263
    SorensonH263 = 2,

    /// Screen video
    ScreenVideo = 3,

    /// On2 VP6
    On2VP6 = 4,

    /// On2 VP6 with alpha channel
    On2VP6Alpha = 5,

    /// AVC (H.264)
    Avc = 7,

    /// Reserved for future use
    ExHeader = 9,

    /// Legacy HEVC
    LegacyHevc = 12,
}

impl TryFrom<u8> for VideoCodecId {
    type Error = std::io::Error;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            2 => Some(Self::SorensonH263),
            3 => Some(Self::ScreenVideo),
            4 => Some(Self::On2VP6),
            5 => Some(Self::On2VP6Alpha),
            7 => Some(Self::Avc),
            9 => Some(Self::ExHeader),
            12 => Some(Self::LegacyHevc),
            _ => None,
        }
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Invalid video codec: {value}"),
            )
        })
    }
}

/// Represents a video codec using the FourCC (four character code) identification
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoFourCC {
    /// AVC (H.264) - "avc1"
    Avc1,
    /// HEVC (H.265) - "hvc1"
    Hvc1,
    /// VP8 - "vp08"
    Vp08,
    /// VP9 - "vp09"
    Vp09,
    /// AV1 - "av01"
    Av01,
    /// VVC (H.266) - "vvc1"
    Vvc1,
}

/// Video codec identifier used by legacy and enhanced FLV tags.
///
/// Legacy FLV stores a numeric [`VideoCodecId`], while enhanced FLV stores a
/// [`VideoFourCC`]. Keeping both representations prevents enhanced codecs such
/// as AV1 from being flattened into an unknown legacy codec ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    Legacy(VideoCodecId),
    Enhanced(VideoFourCC),
}

impl VideoCodec {
    /// Returns the numeric representation used by FLV `onMetaData`.
    ///
    /// Legacy codecs use their numeric codec ID. Enhanced codecs use the
    /// big-endian numeric value of their FourCC, as required by Enhanced RTMP.
    pub const fn as_u32(&self) -> u32 {
        match self {
            Self::Legacy(codec_id) => *codec_id as u8 as u32,
            Self::Enhanced(four_cc) => four_cc.as_u32(),
        }
    }
}

impl From<VideoCodecId> for VideoCodec {
    fn from(codec: VideoCodecId) -> Self {
        Self::Legacy(codec)
    }
}

impl From<VideoFourCC> for VideoCodec {
    fn from(codec: VideoFourCC) -> Self {
        Self::Enhanced(codec)
    }
}

impl TryFrom<u32> for VideoCodec {
    type Error = io::Error;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        if let Ok(value) = u8::try_from(value)
            && let Ok(codec_id) = VideoCodecId::try_from(value)
        {
            return Ok(Self::Legacy(codec_id));
        }

        VideoFourCC::try_from(value).map(Self::Enhanced)
    }
}

impl From<VideoCodec> for u32 {
    fn from(codec: VideoCodec) -> Self {
        codec.as_u32()
    }
}

impl VideoFourCC {
    /// Returns the 32-bit integer representation of the FourCC
    pub const fn as_u32(&self) -> u32 {
        match self {
            Self::Avc1 => 0x61766331, // "avc1"
            Self::Hvc1 => 0x68766331, // "hvc1"
            Self::Vp08 => 0x76703038, // "vp08"
            Self::Vp09 => 0x76703039, // "vp09"
            Self::Av01 => 0x61763031, // "av01"
            Self::Vvc1 => 0x76766331, // "vvc1"
        }
    }

    /// Returns the FourCC as a 4-byte ASCII string
    pub const fn as_bytes(&self) -> [u8; 4] {
        self.as_u32().to_be_bytes()
    }

    /// Returns the FourCC as a string
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Avc1 => "avc1",
            Self::Hvc1 => "hvc1",
            Self::Vp08 => "vp08",
            Self::Vp09 => "vp09",
            Self::Av01 => "av01",
            Self::Vvc1 => "vvc1",
        }
    }
}

impl TryFrom<u32> for VideoFourCC {
    type Error = std::io::Error;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0x61766331 => Ok(Self::Avc1),
            0x68766331 => Ok(Self::Hvc1),
            0x76703038 => Ok(Self::Vp08),
            0x76703039 => Ok(Self::Vp09),
            0x61763031 => Ok(Self::Av01),
            0x76766331 => Ok(Self::Vvc1),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown video FourCC: 0x{value:08x}"),
            )),
        }
    }
}

impl From<VideoFourCC> for u32 {
    fn from(four_cc: VideoFourCC) -> Self {
        four_cc.as_u32()
    }
}

impl std::fmt::Display for VideoFourCC {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl TryFrom<[u8; 4]> for VideoFourCC {
    type Error = io::Error;

    fn try_from(bytes: [u8; 4]) -> Result<Self, Self::Error> {
        Self::try_from(u32::from_be_bytes(bytes))
    }
}

/// The `AVCPacketType` byte of legacy AVC and HEVC tags (FLV E.4.3.2).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvcPacketType {
    SeqHdr = 0,
    Nalu = 1,
    EndOfSequence = 2,
}

#[derive(Debug, Clone, PartialEq, Copy, Eq, PartialOrd, Ord, Hash)]
pub struct EnhancedPacketType(pub u8);

impl EnhancedPacketType {
    /// Sequence Start
    pub const SEQUENCE_START: Self = Self(0);
    /// Coded Frames
    pub const CODED_FRAMES: Self = Self(1);
    /// Sequence End
    pub const SEQUENCE_END: Self = Self(2);
    /// Coded Frames X
    pub const CODED_FRAMES_X: Self = Self(3);
    /// Metadata
    pub const METADATA: Self = Self(4);
    /// MPEG-2 Sequence Start
    pub const MPEG2_SEQUENCE_START: Self = Self(5);
    /// Multitrack (E-RTMP v2): the byte after the tag header carries the
    /// `AvMultitrackType` nibble and the per-track packet type nibble.
    pub const MULTITRACK: Self = Self(6);
    /// ModEx (E-RTMP v2): sized side-band records precede the real packet
    /// type, which is carried in the low nibble of the byte after each record.
    pub const MOD_EX: Self = Self(7);
}

impl From<u8> for EnhancedPacketType {
    fn from(value: u8) -> Self {
        Self(value)
    }
}

impl std::fmt::Display for EnhancedPacketType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            0 => write!(f, "SequenceStart"),
            1 => write!(f, "CodedFrames"),
            2 => write!(f, "SequenceEnd"),
            3 => write!(f, "CodedFramesX"),
            4 => write!(f, "Metadata"),
            5 => write!(f, "Mpeg2SequenceStart"),
            6 => write!(f, "Multitrack"),
            7 => write!(f, "ModEx"),
            _ => write!(f, "Unknown({})", self.0),
        }
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;

    #[test]
    fn test_video_codec_numeric_representation() {
        let cases = [
            (VideoCodec::Legacy(VideoCodecId::Avc), 7),
            (VideoCodec::Enhanced(VideoFourCC::Avc1), 0x6176_6331),
            (VideoCodec::Enhanced(VideoFourCC::Hvc1), 0x6876_6331),
            (VideoCodec::Enhanced(VideoFourCC::Vp08), 0x7670_3038),
            (VideoCodec::Enhanced(VideoFourCC::Vp09), 0x7670_3039),
            (VideoCodec::Enhanced(VideoFourCC::Av01), 0x6176_3031),
            (VideoCodec::Enhanced(VideoFourCC::Vvc1), 0x7676_6331),
        ];

        for (codec, value) in cases {
            assert_eq!(codec.as_u32(), value);
            assert_eq!(VideoCodec::try_from(value).unwrap(), codec);
        }
        assert!(VideoCodec::try_from(0).is_err());
    }
}
