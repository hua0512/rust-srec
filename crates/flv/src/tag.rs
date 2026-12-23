use std::fmt;

use aac::AudioSpecificConfig;
use bytes::Bytes;
use codecs::VideoConfig;
use media_types::VideoGeometry;

use crate::audio::{AudioCodec, AudioFourCC, AudioPacketType, SoundFormat};
use crate::packet::{ExPacketHeader, Media, Packet, Packets};
use crate::video::{EnhancedPacketType, VideoCodec, VideoCodecId, VideoFourCC, VideoFrameType};

/// An FLV Tag with a `Bytes` payload buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct FlvTag {
    /// The tag timestamp in milliseconds, as the raw 32 bits of the header
    /// (lower 24 bits plus the TimestampExtended high byte). The FLV spec
    /// defines this field as signed; see [`FlvTag::signed_timestamp_ms`].
    pub timestamp_ms: u32,
    /// A stream id
    pub stream_id: u32,
    /// The type of the tag
    tag_type: FlvTagType,
    /// Whether the tag payload is filtered/encrypted (Filter bit set in tag header).
    ///
    /// When this is true, the payload is not a plain legacy AUDIODATA/VIDEODATA/SCRIPTDATA payload.
    is_filtered: bool,
    /// Copy free buffer
    data: Bytes,
    class: TagClass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecKind {
    SorensonH263,
    ScreenVideo,
    On2Vp6,
    On2Vp6Alpha,
    Avc,
    Hevc,
    Vvc,
    Vp8,
    Vp9,
    Av1,
    Pcm,
    AdPcm,
    Mp3,
    PcmLe,
    Nellymoser16khzMono,
    Nellymoser8khzMono,
    Nellymoser,
    G711ALaw,
    G711MuLaw,
    Aac,
    Speex,
    Mp38k,
    DeviceSpecific,
    Ac3,
    EAc3,
    Opus,
    Flac,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TagClass {
    /// A recognized, nonempty media packet eligible for payload comparisons.
    /// Multitrack wrappers and control packets are deliberately excluded.
    pub media: bool,
    pub keyframe: bool,
    pub keyframe_media: bool,
    pub sequence_header: bool,
    pub end_of_sequence: bool,
    pub enhanced: bool,
    pub codec: Option<CodecKind>,
}

/// Borrowed configuration bytes after a recognized sequence header.
///
/// Container-only fields are excluded. The configuration itself is not decoded
/// or validated, and legacy/enhanced codec declarations remain distinguishable.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SequenceHeader<'a> {
    Audio {
        codec: AudioCodec,
        configuration: &'a [u8],
    },
    Video {
        codec: VideoCodec,
        /// Preserves the distinction between sequence start and the MPEG-2
        /// descriptor form used for AV1. Legacy headers use SEQUENCE_START.
        packet_type: EnhancedPacketType,
        configuration: &'a [u8],
    },
}

impl CodecKind {
    /// Whether the codec reorders frames, so that its tags have a composition
    /// time and an `AVCDecoderConfigurationRecord` or a later equivalent.
    pub(crate) const fn has_composition_time(self) -> bool {
        matches!(self, Self::Avc | Self::Hevc | Self::Vvc)
    }

    pub(crate) fn from_video_codec(codec: VideoCodec) -> Option<Self> {
        Some(match codec {
            VideoCodec::Legacy(VideoCodecId::SorensonH263) => Self::SorensonH263,
            VideoCodec::Legacy(VideoCodecId::ScreenVideo) => Self::ScreenVideo,
            VideoCodec::Legacy(VideoCodecId::On2VP6) => Self::On2Vp6,
            VideoCodec::Legacy(VideoCodecId::On2VP6Alpha) => Self::On2Vp6Alpha,
            VideoCodec::Legacy(VideoCodecId::Avc) | VideoCodec::Enhanced(VideoFourCC::Avc1) => {
                Self::Avc
            }
            VideoCodec::Legacy(VideoCodecId::LegacyHevc)
            | VideoCodec::Enhanced(VideoFourCC::Hvc1) => Self::Hevc,
            VideoCodec::Enhanced(VideoFourCC::Vp08) => Self::Vp8,
            VideoCodec::Enhanced(VideoFourCC::Vp09) => Self::Vp9,
            VideoCodec::Enhanced(VideoFourCC::Av01) => Self::Av1,
            VideoCodec::Enhanced(VideoFourCC::Vvc1) => Self::Vvc,
            VideoCodec::Legacy(VideoCodecId::ExHeader) => return None,
        })
    }

    pub(crate) fn from_audio_codec(codec: AudioCodec) -> Option<Self> {
        Some(match codec {
            AudioCodec::Legacy(SoundFormat::Pcm) => Self::Pcm,
            AudioCodec::Legacy(SoundFormat::AdPcm) => Self::AdPcm,
            AudioCodec::Legacy(SoundFormat::Mp3) | AudioCodec::Enhanced(AudioFourCC::Mp3) => {
                Self::Mp3
            }
            AudioCodec::Legacy(SoundFormat::PcmLe) => Self::PcmLe,
            AudioCodec::Legacy(SoundFormat::Nellymoser16khzMono) => Self::Nellymoser16khzMono,
            AudioCodec::Legacy(SoundFormat::Nellymoser8khzMono) => Self::Nellymoser8khzMono,
            AudioCodec::Legacy(SoundFormat::Nellymoser) => Self::Nellymoser,
            AudioCodec::Legacy(SoundFormat::G711ALaw) => Self::G711ALaw,
            AudioCodec::Legacy(SoundFormat::G711MuLaw) => Self::G711MuLaw,
            AudioCodec::Legacy(SoundFormat::Aac) | AudioCodec::Enhanced(AudioFourCC::Aac) => {
                Self::Aac
            }
            AudioCodec::Legacy(SoundFormat::Speex) => Self::Speex,
            AudioCodec::Legacy(SoundFormat::Mp38k) => Self::Mp38k,
            AudioCodec::Legacy(SoundFormat::DeviceSpecific) => Self::DeviceSpecific,
            AudioCodec::Legacy(SoundFormat::ExHeader) => return None,
            AudioCodec::Enhanced(AudioFourCC::Ac3) => Self::Ac3,
            AudioCodec::Enhanced(AudioFourCC::Eac3) => Self::EAc3,
            AudioCodec::Enhanced(AudioFourCC::Opus) => Self::Opus,
            AudioCodec::Enhanced(AudioFourCC::Flac) => Self::Flac,
        })
    }
}

fn video_codec_from_payload(data: &[u8]) -> Option<VideoCodec> {
    let first_byte = *data.first()?;
    let frame_type = (first_byte >> 4) & 0x07;
    if frame_type == VideoFrameType::VideoInfoFrame as u8 {
        return None;
    }

    if first_byte & 0x80 != 0 {
        return ExPacketHeader::parse(data, Media::Video)?
            .four_cc_bytes
            .and_then(|bytes| VideoFourCC::try_from(bytes).ok())
            .map(VideoCodec::Enhanced);
    }

    VideoCodecId::try_from(first_byte & 0x0F)
        .ok()
        .filter(|codec_id| *codec_id != VideoCodecId::ExHeader)
        .map(VideoCodec::Legacy)
}

impl TagClass {
    fn from_payload(tag_type: FlvTagType, is_filtered: bool, data: &[u8]) -> Self {
        if is_filtered {
            return Self::default();
        }

        match tag_type {
            FlvTagType::Video => Self::from_video_payload(data),
            FlvTagType::Audio => Self::from_audio_payload(data),
            _ => Self::default(),
        }
    }

    fn from_video_payload(data: &[u8]) -> Self {
        let Some(&first_byte) = data.first() else {
            return Self::default();
        };

        let enhanced = first_byte & 0x80 != 0;
        let frame_type = (first_byte >> 4) & 0x07;
        let keyframe = frame_type == VideoFrameType::KeyFrame as u8;

        if frame_type == VideoFrameType::VideoInfoFrame as u8 {
            return Self {
                enhanced,
                ..Self::default()
            };
        }

        if enhanced {
            // A truncated or nested-multitrack header cannot be classified
            // beyond the frame type; report no packet flags rather than guess.
            let Some(header) = ExPacketHeader::parse(data, Media::Video) else {
                return Self {
                    keyframe,
                    enhanced: true,
                    ..Self::default()
                };
            };
            let packet_type = EnhancedPacketType::from(header.packet_type);
            let codec = header.codec();
            let coded_frames = packet_type == EnhancedPacketType::CODED_FRAMES
                || packet_type == EnhancedPacketType::CODED_FRAMES_X;
            let has_composition_time = codec.is_some_and(CodecKind::has_composition_time);
            let composition_size = usize::from(
                packet_type == EnhancedPacketType::CODED_FRAMES && has_composition_time,
            ) * 3;

            return Self {
                media: header.multitrack.is_none()
                    && codec.is_some()
                    && matches!(frame_type, 1..=4)
                    && (packet_type == EnhancedPacketType::CODED_FRAMES
                        || (packet_type == EnhancedPacketType::CODED_FRAMES_X
                            && has_composition_time))
                    && data.len() > header.payload_offset + composition_size,
                keyframe,
                keyframe_media: keyframe && coded_frames && header.four_cc_bytes.is_some(),
                sequence_header: packet_type == EnhancedPacketType::SEQUENCE_START
                    || (packet_type == EnhancedPacketType::MPEG2_SEQUENCE_START
                        && codec == Some(CodecKind::Av1)),
                end_of_sequence: packet_type == EnhancedPacketType::SEQUENCE_END,
                enhanced: true,
                codec,
            };
        }

        let video_codec = video_codec_from_payload(data);
        let codec_id = match video_codec {
            Some(VideoCodec::Legacy(codec_id)) => Some(codec_id),
            _ => None,
        };
        let codec = video_codec.and_then(CodecKind::from_video_codec);
        let packet_type = data.get(1).copied();
        let packetized = matches!(codec_id, Some(VideoCodecId::Avc | VideoCodecId::LegacyHevc));

        Self {
            media: matches!(frame_type, 1..=4)
                && if packetized {
                    packet_type == Some(1) && data.len() > 5
                } else {
                    codec.is_some() && data.len() > 1
                },
            keyframe,
            keyframe_media: keyframe
                && if packetized {
                    packet_type == Some(1)
                } else {
                    codec.is_some() && data.len() >= 2
                },
            sequence_header: packetized && packet_type == Some(0),
            end_of_sequence: packetized && packet_type == Some(2),
            enhanced: false,
            codec,
        }
    }

    fn from_audio_payload(data: &[u8]) -> Self {
        let Some(&first_byte) = data.first() else {
            return Self::default();
        };
        let Ok(sound_format) = SoundFormat::try_from(first_byte >> 4) else {
            return Self::default();
        };

        if sound_format == SoundFormat::ExHeader {
            // A truncated or nested-multitrack header cannot be classified
            // beyond the ExHeader marker; report no packet flags rather than
            // guess.
            let Some(header) = ExPacketHeader::parse(data, Media::Audio) else {
                return Self {
                    enhanced: true,
                    ..Self::default()
                };
            };
            let codec = header.codec();
            return Self {
                media: header.multitrack.is_none()
                    && codec.is_some()
                    && header.packet_type == AudioPacketType::CodecFrames as u8
                    && data.len() > header.payload_offset,
                sequence_header: header.packet_type == AudioPacketType::SequenceStart as u8,
                end_of_sequence: header.packet_type == AudioPacketType::SequenceEnd as u8,
                enhanced: true,
                codec,
                ..Self::default()
            };
        }

        let codec = CodecKind::from_audio_codec(AudioCodec::Legacy(sound_format));

        Self {
            media: if sound_format == SoundFormat::Aac {
                data.get(1) == Some(&1) && data.len() > 2
            } else {
                sound_format != SoundFormat::DeviceSpecific && data.len() > 1
            },
            sequence_header: sound_format == SoundFormat::Aac && data.get(1) == Some(&0),
            codec,
            ..Self::default()
        }
    }
}

impl FlvTag {
    /// Inspect decoder configuration without demuxing or copying its payload.
    ///
    /// Known timestamp ModEx records are excluded from configuration. Returns
    /// `None` for non-sequence tags, incomplete headers, unknown modifiers or
    /// codecs, and multitrack wrappers. Callers comparing unsupported layouts
    /// should conservatively compare the complete original payload instead.
    pub fn sequence_header(&self) -> Option<SequenceHeader<'_>> {
        if !self.class.sequence_header {
            return None;
        }
        let data = self.data.as_ref();
        match self.tag_type {
            FlvTagType::Video if self.class.enhanced => {
                let header = ExPacketHeader::parse(data, Media::Video)?;
                if header.multitrack.is_some() || !header.only_timestamp_modifiers {
                    return None;
                }
                Some(SequenceHeader::Video {
                    codec: VideoCodec::Enhanced(VideoFourCC::try_from(header.four_cc_bytes?).ok()?),
                    packet_type: EnhancedPacketType::from(header.packet_type),
                    configuration: data.get(header.payload_offset..)?,
                })
            }
            FlvTagType::Video => Some(SequenceHeader::Video {
                codec: video_codec_from_payload(data)?,
                packet_type: EnhancedPacketType::SEQUENCE_START,
                configuration: data.get(5..)?,
            }),
            FlvTagType::Audio if self.class.enhanced => {
                let header = ExPacketHeader::parse(data, Media::Audio)?;
                if header.multitrack.is_some() || !header.only_timestamp_modifiers {
                    return None;
                }
                Some(SequenceHeader::Audio {
                    codec: AudioCodec::Enhanced(
                        AudioFourCC::from_u32(u32::from_be_bytes(header.four_cc_bytes?)).ok()?,
                    ),
                    configuration: data.get(header.payload_offset..)?,
                })
            }
            FlvTagType::Audio => Some(SequenceHeader::Audio {
                codec: AudioCodec::Legacy(SoundFormat::Aac),
                configuration: data.get(2..)?,
            }),
            _ => None,
        }
    }

    pub fn new(
        timestamp_ms: u32,
        stream_id: u32,
        tag_type: FlvTagType,
        is_filtered: bool,
        data: Bytes,
    ) -> Self {
        let class = TagClass::from_payload(tag_type, is_filtered, &data);
        Self {
            timestamp_ms,
            stream_id,
            tag_type,
            is_filtered,
            data,
            class,
        }
    }

    /// The timestamp as the signed 32-bit value (SI32) the FLV spec defines.
    ///
    /// Sources may start slightly below zero (e.g. a stream opening on a
    /// B-frame), which the raw `timestamp_ms` shows as a value near
    /// `u32::MAX`. Use this where a timestamp's position relative to zero
    /// matters, such as choosing a timeline base. To order two nearby
    /// timestamps, compare their wrapping difference instead, which also
    /// holds where the signed value wraps after about 24.8 days.
    pub fn signed_timestamp_ms(&self) -> i32 {
        self.timestamp_ms as i32
    }

    pub fn classification(&self) -> TagClass {
        self.class
    }

    pub fn tag_type(&self) -> FlvTagType {
        self.tag_type
    }

    pub fn set_tag_type(&mut self, tag_type: FlvTagType) {
        self.tag_type = tag_type;
        self.refresh_classification();
    }

    pub fn is_filtered(&self) -> bool {
        self.is_filtered
    }

    pub fn set_filtered(&mut self, is_filtered: bool) {
        self.is_filtered = is_filtered;
        self.refresh_classification();
    }

    pub fn data(&self) -> &Bytes {
        &self.data
    }

    pub fn into_data(self) -> Bytes {
        self.data
    }

    pub fn set_data(&mut self, data: Bytes) {
        self.data = data;
        self.refresh_classification();
    }

    fn refresh_classification(&mut self) {
        self.class = TagClass::from_payload(self.tag_type, self.is_filtered, &self.data);
    }

    pub fn is_script_tag(&self) -> bool {
        matches!(self.tag_type, FlvTagType::ScriptData)
    }

    pub fn is_audio_tag(&self) -> bool {
        matches!(self.tag_type, FlvTagType::Audio)
    }

    pub fn is_video_tag(&self) -> bool {
        matches!(self.tag_type, FlvTagType::Video)
    }

    pub fn is_key_frame(&self) -> bool {
        self.tag_type == FlvTagType::Video && self.class.keyframe
    }

    pub fn is_video_sequence_header(&self) -> bool {
        self.tag_type == FlvTagType::Video && self.class.sequence_header
    }

    /// Determines if the audio tag is a sequence header.
    ///
    /// For audio tags, the sequence header is indicated by the second byte being 0
    /// in AAC format audio packets. This function checks the following:
    /// - If the tag type is `Audio`.
    /// - If the sound format is AAC (10).
    /// - If the AAC packet type (at offset 1) is 0, which indicates a sequence header.
    pub fn is_audio_sequence_header(&self) -> bool {
        self.tag_type == FlvTagType::Audio && self.class.sequence_header
    }
}

impl FlvTag {
    pub fn size(&self) -> usize {
        self.data.len() + 11
    }

    /// The packets in an audio or video tag: one for each track of a multitrack
    /// tag, otherwise one.
    ///
    /// They end at a packet that is cut short. There are none in other tags, in
    /// filtered tags, in seek commands and in layouts that are reserved.
    pub fn packets(&self) -> impl Iterator<Item = Packet<'_>> {
        let packets = match self.tag_type {
            _ if self.is_filtered => None,
            FlvTagType::Video => Packets::of_video(&self.data),
            FlvTagType::Audio => Packets::of_audio(&self.data),
            _ => None,
        };
        packets.into_iter().flatten()
    }

    /// Reads the decoder configuration of a video sequence header.
    ///
    /// Returns `None` for other tags, for codecs without a configuration record
    /// this crate reads, and for malformed records. A multitrack tag gives the
    /// configuration of its first track, the one whose codec
    /// [`FlvTag::get_video_codec`] returns; [`FlvTag::packets`] has the others.
    pub fn video_config(&self) -> Option<VideoConfig> {
        if !self.is_video_sequence_header() {
            return None;
        }
        self.packets().next()?.video_config()
    }

    /// The display geometry (cropped size and sample aspect ratio) in a video
    /// sequence header.
    pub fn video_geometry(&self) -> Option<VideoGeometry> {
        self.video_config()?.geometry
    }

    /// Reads the `AudioSpecificConfig` of an AAC sequence header, legacy or
    /// enhanced. A multitrack tag gives the one of its first track.
    pub fn aac_config(&self) -> Option<AudioSpecificConfig> {
        if !self.is_audio_sequence_header() {
            return None;
        }
        self.packets().next()?.aac_config()
    }

    /// Returns the codec identifier carried by this video tag.
    ///
    /// Legacy tags return [`VideoCodec::Legacy`], while enhanced tags return
    /// [`VideoCodec::Enhanced`] with their FourCC value.
    pub fn get_video_codec(&self) -> Option<VideoCodec> {
        if self.tag_type != FlvTagType::Video || self.is_filtered {
            return None;
        }

        video_codec_from_payload(&self.data)
    }

    /// Returns the codec identifier carried by this audio tag.
    ///
    /// Legacy tags return [`AudioCodec::Legacy`] with their [`SoundFormat`],
    /// while enhanced (ExHeader) tags return [`AudioCodec::Enhanced`] with
    /// their FourCC value.
    pub fn get_audio_codec(&self) -> Option<AudioCodec> {
        if self.tag_type != FlvTagType::Audio || self.is_filtered {
            return None;
        }

        let first_byte = *self.data.first()?;
        let sound_format = SoundFormat::try_from(first_byte >> 4).ok()?;
        if sound_format != SoundFormat::ExHeader {
            return Some(AudioCodec::Legacy(sound_format));
        }

        ExPacketHeader::parse(&self.data, Media::Audio)?
            .four_cc_bytes
            .and_then(|bytes| AudioFourCC::from_u32(u32::from_be_bytes(bytes)).ok())
            .map(AudioCodec::Enhanced)
    }

    /// Check if the tag is a key frame NALU
    pub fn is_key_frame_nalu(&self) -> bool {
        self.tag_type == FlvTagType::Video && self.class.keyframe_media
    }

    /// Returns the signed composition time offset (`PTS - DTS`, in ms) carried
    /// by a decodable video media tag, without decoding the full payload.
    ///
    /// Returns `Some(0)` for video media packets whose wire format has no
    /// composition-time field (such as `CODED_FRAMES_X`, AV1, VP9, or legacy
    /// non-AVC/HEVC codecs), and `None` for non-video tags, sequence headers,
    /// filtered payloads, multitrack wrappers, or truncated tags.
    pub fn video_composition_time_ms(&self) -> Option<i32> {
        if self.tag_type != FlvTagType::Video || !self.class.media {
            return None;
        }
        Some(self.packets().next()?.composition_time_ms)
    }
}

/// FLV Tag Type
///
/// This is the type of the tag.
///
/// Defined by:
/// - video_file_format_spec_v10.pdf (Chapter 1 - The FLV File Format - FLV tags)
/// - video_file_format_spec_v10_1.pdf (Annex E.4.1 - FLV Tag)
///
/// The 3 types that are supported are:
/// - Audio(8)
/// - Video(9)
/// - ScriptData(18)
///
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlvTagType {
    Audio = 8,
    Video = 9,
    ScriptData = 18,
    Unknown(u8),
}

impl From<u8> for FlvTagType {
    fn from(value: u8) -> Self {
        match value {
            8 => FlvTagType::Audio,
            9 => FlvTagType::Video,
            18 => FlvTagType::ScriptData,
            _ => FlvTagType::Unknown(value),
        }
    }
}

impl From<FlvTagType> for u8 {
    fn from(value: FlvTagType) -> Self {
        match value {
            FlvTagType::Audio => 8,
            FlvTagType::Video => 9,
            FlvTagType::ScriptData => 18,
            FlvTagType::Unknown(val) => val,
        }
    }
}

impl fmt::Display for FlvTagType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FlvTagType::Audio => write!(f, "Audio"),
            FlvTagType::Video => write!(f, "Video"),
            FlvTagType::ScriptData => write!(f, "Script"),
            FlvTagType::Unknown(value) => write!(f, "Unknown({value})"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn av1_mpeg2_sequence_start_is_configuration_with_or_without_wrappers() {
        let config = [
            0x80, 4, 129, 13, 12, 0, 10, 15, 0, 0, 0, 106, 239, 191, 225, 188, 2, 25, 144, 16, 16,
            16, 64,
        ];
        for prefix in [
            &b"\x95av01"[..],
            &b"\x97\x02\0\0\x01\x05av01"[..],
            &b"\x96\x05av01\0"[..],
        ] {
            let mut data = prefix.to_vec();
            data.extend_from_slice(&config);
            let tag = video_tag(&data);
            assert!(tag.is_video_sequence_header());
            assert!(!tag.is_key_frame_nalu());
            assert_eq!(tag.classification().codec, Some(CodecKind::Av1));
            let config = tag.video_config().unwrap();
            assert_eq!((config.profile, config.level), (Some(0), Some(13)));
            assert!(config.geometry.is_some());
        }
        // A coded frame with the same FourCC must remain media, not config.
        let coded = video_tag(b"\x91av01\x12\0");
        assert!(!coded.is_video_sequence_header());
        assert!(coded.is_key_frame_nalu());
        assert!(!video_tag(b"\x95hvc1").is_video_sequence_header());
    }

    fn video_tag(data: &[u8]) -> FlvTag {
        FlvTag::new(0, 0, FlvTagType::Video, false, Bytes::copy_from_slice(data))
    }

    fn audio_tag(data: &[u8]) -> FlvTag {
        FlvTag::new(0, 0, FlvTagType::Audio, false, Bytes::copy_from_slice(data))
    }

    // Enhanced byte 0 layout: [IsExHeader:1][FrameType:3][PacketType:4].
    // 0x9_ = ExHeader + KeyFrame, 0xA_ = ExHeader + InterFrame.

    #[test]
    fn classifies_enhanced_hevc_coded_frame_at_construction() {
        let tag = FlvTag::new(
            42,
            0,
            FlvTagType::Video,
            false,
            Bytes::from_static(&[0x91, b'h', b'v', b'c', b'1', 0, 0, 0]),
        );

        assert_eq!(
            tag.classification(),
            TagClass {
                media: false,
                keyframe: true,
                keyframe_media: true,
                sequence_header: false,
                end_of_sequence: false,
                enhanced: true,
                codec: Some(CodecKind::Hevc),
            }
        );
    }

    #[test]
    fn classifies_legacy_avc_sequence_header() {
        let tag = video_tag(&[0x17, 0x00, 0, 0, 0]);
        let class = tag.classification();

        assert!(class.keyframe);
        assert!(!class.keyframe_media);
        assert!(class.sequence_header);
        assert!(!class.end_of_sequence);
        assert!(!class.enhanced);
        assert_eq!(class.codec, Some(CodecKind::Avc));
    }

    #[test]
    fn classifies_enhanced_av1_sequence_end() {
        let tag = video_tag(&[0x92, b'a', b'v', b'0', b'1']);
        let class = tag.classification();

        assert!(class.keyframe);
        assert!(!class.keyframe_media);
        assert!(!class.sequence_header);
        assert!(class.end_of_sequence);
        assert!(class.enhanced);
        assert_eq!(class.codec, Some(CodecKind::Av1));
        assert_eq!(
            tag.get_video_codec(),
            Some(VideoCodec::Enhanced(VideoFourCC::Av01))
        );
    }

    #[test]
    fn returns_legacy_video_codec() {
        let tag = video_tag(&[0x17, 0, 0, 0, 0]);

        assert_eq!(
            tag.get_video_codec(),
            Some(VideoCodec::Legacy(VideoCodecId::Avc))
        );
    }

    // Audio ExHeader byte 0 layout: [SoundFormat:4][AudioPacketType:4].
    // 0x95 = ExHeader + Multitrack, 0x97 = ExHeader + ModEx; the multitrack
    // byte carries [AvMultitrackType:4][AudioPacketType:4].

    #[test]
    fn audio_multitrack_one_track_sequence_start_classifies_codec() {
        // Shared FourCC, track id, then an AudioSpecificConfig.
        let tag = audio_tag(&[0x95, 0x00, b'm', b'p', b'4', b'a', 0x00, 0x12, 0x10]);
        let class = tag.classification();

        assert!(class.sequence_header);
        assert!(class.enhanced);
        assert_eq!(class.codec, Some(CodecKind::Aac));
        assert!(tag.is_audio_sequence_header());
    }

    #[test]
    fn audio_multitrack_many_tracks_sequence_end_classifies_codec() {
        // Shared FourCC, then per track: track id + UI24 track size.
        let tag = audio_tag(&[0x95, 0x12, b'm', b'p', b'4', b'a', 0x00, 0x00, 0x00, 0x00]);
        let class = tag.classification();

        assert!(class.end_of_sequence);
        assert!(!class.sequence_header);
        assert_eq!(class.codec, Some(CodecKind::Aac));
    }

    #[test]
    fn audio_mod_ex_record_resolves_real_packet_type() {
        // Record = size byte 0x02 (3 bytes of data), the data, then
        // TimestampOffsetNano + CodedFrames.
        let tag = audio_tag(&[
            0x97, 0x02, 0x00, 0x00, 0x01, 0x01, b'O', b'p', b'u', b's', 0xAA,
        ]);
        let class = tag.classification();

        assert!(!class.sequence_header);
        assert!(!class.end_of_sequence);
        assert!(class.enhanced);
        assert_eq!(class.codec, Some(CodecKind::Opus));
    }

    #[test]
    fn truncated_audio_multitrack_and_mod_ex_headers_classify_nothing() {
        for payload in [&[0x95][..], &[0x97][..], &[0x97, 0x02, 0x00][..]] {
            let tag = audio_tag(payload);
            let class = tag.classification();

            assert!(class.enhanced);
            assert!(!class.sequence_header);
            assert!(!class.end_of_sequence);
            assert_eq!(class.codec, None);
        }
    }

    #[test]
    fn nested_audio_multitrack_is_rejected() {
        // An audio Multitrack per-track packet type of Multitrack is forbidden
        // by E-RTMP; refuse to classify instead of misreading the FourCC.
        let tag = audio_tag(&[0x95, 0x25, b'm', b'p', b'4', b'a', 0x00]);
        let class = tag.classification();

        assert!(class.enhanced);
        assert!(!class.sequence_header);
        assert_eq!(class.codec, None);
    }

    #[test]
    fn returns_legacy_and_enhanced_audio_codecs() {
        let legacy = audio_tag(&[0xAF, 0x00]);
        assert_eq!(
            legacy.get_audio_codec(),
            Some(AudioCodec::Legacy(SoundFormat::Aac))
        );

        let enhanced = audio_tag(&[0x91, b'O', b'p', b'u', b's', 0xAA]);
        assert_eq!(
            enhanced.get_audio_codec(),
            Some(AudioCodec::Enhanced(AudioFourCC::Opus))
        );

        let multitrack = audio_tag(&[0x95, 0x00, b'm', b'p', b'4', b'a', 0x00, 0x12, 0x10]);
        assert_eq!(
            multitrack.get_audio_codec(),
            Some(AudioCodec::Enhanced(AudioFourCC::Aac))
        );
    }

    #[test]
    fn filtered_payload_has_no_classification() {
        let tag = FlvTag::new(
            0,
            0,
            FlvTagType::Video,
            true,
            Bytes::from_static(&[0x91, b'h', b'v', b'c', b'1']),
        );

        assert_eq!(tag.classification(), TagClass::default());
        assert_eq!(tag.get_video_codec(), None);
    }

    #[test]
    fn classification_stays_current_when_payload_fields_change() {
        let mut tag = video_tag(&[0x27, 0x01, 0, 0, 0]);
        assert!(!tag.is_key_frame_nalu());

        tag.set_data(Bytes::from_static(&[0x17, 0x01, 0, 0, 0]));
        assert!(tag.is_key_frame_nalu());

        tag.set_filtered(true);
        assert_eq!(tag.classification(), TagClass::default());

        tag.set_tag_type(FlvTagType::Audio);
        tag.set_filtered(false);
        tag.set_data(Bytes::from_static(&[0xAF, 0x00]));
        assert!(tag.is_audio_sequence_header());
        assert_eq!(tag.tag_type(), FlvTagType::Audio);
        assert!(!tag.is_filtered());
        assert_eq!(tag.data(), &Bytes::from_static(&[0xAF, 0x00]));
    }

    #[test]
    fn enhanced_interframe_is_not_keyframe() {
        // InterFrame + CodedFrames must not be treated as a keyframe:
        // frame type lives in bits 4-6, not in the packet-type nibble.
        let tag = video_tag(&[0xA1, b'h', b'v', b'c', b'1', 0, 0, 0]);
        assert!(!tag.is_key_frame());
        assert!(!tag.is_key_frame_nalu());
    }

    #[test]
    fn enhanced_sequence_start_is_header_not_keyframe_nalu() {
        // KeyFrame + SequenceStart carries codec config, not frame data.
        let tag = video_tag(&[0x90, b'h', b'v', b'c', b'1', 0, 0, 0]);
        assert!(tag.is_video_sequence_header());
        assert!(!tag.is_key_frame_nalu());
    }

    #[test]
    fn enhanced_command_does_not_expose_a_codec_or_packet_classification() {
        let tag = video_tag(&[0xD0, 0x00]);

        assert!(tag.classification().enhanced);
        assert!(!tag.is_video_sequence_header());
        assert_eq!(tag.classification().codec, None);
        assert_eq!(tag.get_video_codec(), None);
    }

    // Multitrack byte layout: [AvMultitrackType:4][VideoPacketType:4].
    // 0x00 = OneTrack + SequenceStart, 0x13 = ManyTracks + CodedFramesX,
    // 0x21 = ManyTracksManyCodecs + CodedFrames.

    #[test]
    fn multitrack_one_track_sequence_start_classifies_codec() {
        // 0x96 = ExHeader + KeyFrame + Multitrack; then the shared FourCC,
        // track id, and an av1C configuration record.
        let tag = video_tag(&[
            0x96, 0x00, b'a', b'v', b'0', b'1', 0x00, 0x81, 0x0D, 0x0C, 0x00,
        ]);
        let class = tag.classification();

        assert!(class.enhanced);
        assert!(class.sequence_header);
        assert!(!class.end_of_sequence);
        assert!(!class.keyframe_media);
        assert_eq!(class.codec, Some(CodecKind::Av1));
        assert_eq!(
            tag.get_video_codec(),
            Some(VideoCodec::Enhanced(VideoFourCC::Av01))
        );
    }

    #[test]
    fn multitrack_many_tracks_coded_frames_is_keyframe_media() {
        // Shared FourCC, then per track: track id + UI24 track size + payload.
        let tag = video_tag(&[
            0x96, 0x13, b'h', b'v', b'c', b'1', 0x00, 0x00, 0x00, 0x02, 0xAA, 0xBB,
        ]);
        let class = tag.classification();

        assert!(class.keyframe);
        assert!(class.keyframe_media);
        assert!(!class.sequence_header);
        assert_eq!(class.codec, Some(CodecKind::Hevc));
    }

    #[test]
    fn multitrack_many_codecs_uses_first_track_four_cc() {
        // ManyTracksManyCodecs puts each track's FourCC ahead of its track id.
        let tag = video_tag(&[
            0x96, 0x21, b'a', b'v', b'0', b'1', 0x01, 0x00, 0x00, 0x01, 0xCC,
        ]);

        assert_eq!(
            tag.get_video_codec(),
            Some(VideoCodec::Enhanced(VideoFourCC::Av01))
        );
        assert!(tag.classification().keyframe_media);
        assert_eq!(tag.classification().codec, Some(CodecKind::Av1));
    }

    #[test]
    fn mod_ex_record_resolves_real_packet_type() {
        // 0x97 = ExHeader + KeyFrame + ModEx; record = size byte 0x02 (3 bytes
        // of data), the data, then 0x01 = TimestampOffsetNano + CodedFrames.
        let tag = video_tag(&[
            0x97, 0x02, 0x00, 0x00, 0x01, 0x01, b'a', b'v', b'0', b'1', 0xDE, 0xAD,
        ]);
        let class = tag.classification();

        assert!(class.keyframe_media);
        assert!(!class.sequence_header);
        assert_eq!(class.codec, Some(CodecKind::Av1));
        assert_eq!(
            tag.get_video_codec(),
            Some(VideoCodec::Enhanced(VideoFourCC::Av01))
        );
    }

    #[test]
    fn mod_ex_ui16_size_escape_is_honored() {
        // Size byte 0xFF escapes to a UI16 size; 0x0000 + 1 = one data byte.
        let tag = video_tag(&[
            0x97, 0xFF, 0x00, 0x00, 0x42, 0x00, b'a', b'v', b'0', b'1', 0x81, 0x0D, 0x0C, 0x00,
        ]);

        assert!(tag.is_video_sequence_header());
        assert_eq!(
            tag.get_video_codec(),
            Some(VideoCodec::Enhanced(VideoFourCC::Av01))
        );
    }

    #[test]
    fn mod_ex_record_chains_into_multitrack() {
        // ModEx record (one data byte) resolving to Multitrack, then
        // ManyTracks + CodedFramesX with the shared FourCC.
        let tag = video_tag(&[
            0x97, 0x00, 0x42, 0x06, 0x13, b'h', b'v', b'c', b'1', 0x00, 0x00, 0x00, 0x02, 0xAA,
            0xBB,
        ]);
        let class = tag.classification();

        assert!(class.keyframe_media);
        assert_eq!(class.codec, Some(CodecKind::Hevc));
        assert_eq!(
            tag.get_video_codec(),
            Some(VideoCodec::Enhanced(VideoFourCC::Hvc1))
        );
    }

    #[test]
    fn truncated_multitrack_and_mod_ex_headers_classify_nothing() {
        // Missing the multitrack byte / ModEx record: only the frame type and
        // the ExHeader bit are trustworthy.
        for payload in [&[0x96][..], &[0x97][..], &[0x97, 0x02, 0x00][..]] {
            let tag = video_tag(payload);
            let class = tag.classification();

            assert!(class.enhanced);
            assert!(class.keyframe);
            assert!(!class.sequence_header);
            assert!(!class.keyframe_media);
            assert_eq!(class.codec, None);
            assert_eq!(tag.get_video_codec(), None);
        }
    }

    #[test]
    fn nested_multitrack_is_rejected() {
        // A Multitrack per-track packet type of Multitrack is forbidden by
        // E-RTMP; refuse to classify instead of misreading the FourCC.
        let tag = video_tag(&[0x96, 0x16, b'a', b'v', b'0', b'1', 0x00]);
        let class = tag.classification();

        assert!(class.enhanced);
        assert!(!class.sequence_header);
        assert_eq!(class.codec, None);
        assert_eq!(tag.get_video_codec(), None);
    }

    #[test]
    fn legacy_avc_packet_types() {
        // 0x17 = KeyFrame + AVC; byte 1 is AVCPacketType.
        let seq_header = video_tag(&[0x17, 0x00, 0, 0, 0]);
        assert!(seq_header.is_video_sequence_header());
        assert!(!seq_header.is_key_frame_nalu());

        let keyframe_nalu = video_tag(&[0x17, 0x01, 0, 0, 0]);
        assert!(keyframe_nalu.is_key_frame_nalu());
        assert!(!keyframe_nalu.is_video_sequence_header());

        // 0x27 = InterFrame + AVC
        let inter_nalu = video_tag(&[0x27, 0x01, 0, 0, 0]);
        assert!(!inter_nalu.is_key_frame_nalu());
    }

    #[test]
    fn legacy_h263_keyframe_is_gop_boundary_not_sequence_header() {
        // 0x12 = KeyFrame + SorensonH263; byte 1 is frame data (here 0x00),
        // which must not be misread as an AVCPacketType sequence-header marker.
        let tag = video_tag(&[0x12, 0x00, 0x00, 0x84]);
        assert!(tag.is_key_frame_nalu());
        assert!(!tag.is_video_sequence_header());
    }

    #[test]
    fn empty_payload_predicates_do_not_panic() {
        let video = video_tag(&[]);
        assert!(!video.is_key_frame());
        assert!(!video.is_key_frame_nalu());
        assert!(!video.is_video_sequence_header());
        assert_eq!(video.get_video_codec(), None);

        let audio = audio_tag(&[]);
        assert!(!audio.is_audio_sequence_header());
        assert_eq!(audio.get_audio_codec(), None);

        // One-byte legacy AVC tag: too short to carry an AVCPacketType.
        let short = video_tag(&[0x17]);
        assert!(!short.is_video_sequence_header());
        assert!(!short.is_key_frame_nalu());
    }

    #[test]
    fn video_composition_time_ms_parses_legacy_enhanced_and_signed_offsets() {
        // Legacy AVC NALU with +85ms CTS (0x000055).
        assert_eq!(
            video_tag(&[0x17, 0x01, 0x00, 0x00, 0x55, 0x00]).video_composition_time_ms(),
            Some(85)
        );
        // Legacy AVC NALU with negative -41ms CTS (0xFFFFD7).
        assert_eq!(
            video_tag(&[0x27, 0x01, 0xFF, 0xFF, 0xD7, 0x00]).video_composition_time_ms(),
            Some(-41)
        );
        // Enhanced HEVC CodedFrames with +83ms CTS (0x000053).
        assert_eq!(
            video_tag(&[0x91, b'h', b'v', b'c', b'1', 0x00, 0x00, 0x53, 0x00])
                .video_composition_time_ms(),
            Some(83)
        );
        // Enhanced HEVC CodedFrames wrapped in a 3-byte ModEx timestamp modifier.
        assert_eq!(
            video_tag(&[
                0x97, 0x02, 0x00, 0x00, 0x01, 0x01, b'h', b'v', b'c', b'1', 0x00, 0x00, 0x54, 0x00
            ])
            .video_composition_time_ms(),
            Some(84)
        );
        // Enhanced HEVC CodedFramesX carries no CTS field (implicitly 0).
        assert_eq!(
            video_tag(&[0x93, b'h', b'v', b'c', b'1', 0x00]).video_composition_time_ms(),
            Some(0)
        );
        // Sequence headers, non-video, and filtered tags return None.
        assert_eq!(
            video_tag(&[0x17, 0x00, 0x00, 0x00, 0x55, 0x00]).video_composition_time_ms(),
            None
        );
        assert_eq!(
            audio_tag(&[0xaf, 0x01, 0x00]).video_composition_time_ms(),
            None
        );
        let filtered = FlvTag::new(
            0,
            0,
            FlvTagType::Video,
            true,
            Bytes::from_static(&[0x17, 0x01, 0x00, 0x00, 0x55, 0x00]),
        );
        assert_eq!(filtered.video_composition_time_ms(), None);
    }

    #[test]
    fn video_config_is_read_from_every_sequence_header_layout() {
        use codecs::VideoCodec::{Av1, H264, H265, H266};
        use h264::AvcDecoderConfigurationRecord;
        use h265::HevcDecoderConfigurationRecord;

        const AVC_SPS: &[u8] = b"\x67\x42\xc0\x1e\xd9\x00\xa0\x2f\xea\x6c\x04\x40\x00\x00\x03\x00\
            \x40\x00\x00\x0c\x83\xc5\x8b\x92";
        const HEVC_SPS: &[u8] = b"\x42\x01\x01\x01\x60\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\
            \x00\x5d\xa0\x05\x02\x01\x69\x61\xf8";
        const VVC_SPS: &[u8] = b"\x00\x79\x01\x0c\x00\x0a\x02\x00\xb4\x50";

        let mut avcc = Vec::new();
        AvcDecoderConfigurationRecord::from_parameter_sets(AVC_SPS, b"\x68\xcb")
            .and_then(|record| record.write(&mut avcc))
            .unwrap();
        let mut hvcc = Vec::new();
        HevcDecoderConfigurationRecord::from_parameter_sets(b"\x40\x01", HEVC_SPS, b"\x44\x01")
            .and_then(|record| record.write(&mut hvcc))
            .unwrap();
        let vvcc = [b"\xfe\x01\x8f\x00\x01\x00\x0a", VVC_SPS].concat();
        let av1c = b"\x81\x0d\x0c\x00".to_vec();
        // The size of the first track, which another track follows.
        let sized = |record: &[u8]| {
            let size = &(record.len() as u32).to_be_bytes()[1..];
            [size, record, b"\x01\x00\x00\x02\xff\xff"].concat()
        };

        for (header, record, codec, size) in [
            (&b"\x17\0\0\0\0"[..], avcc.clone(), H264, Some((638, 358))),
            (b"\x1c\0\0\0\0", hvcc.clone(), H265, Some((640, 360))),
            (b"\x90avc1", avcc.clone(), H264, Some((638, 358))),
            (b"\x90hvc1", hvcc.clone(), H265, Some((640, 360))),
            (b"\x90vvc1", vvcc.clone(), H266, Some((1280, 720))),
            (b"\x90av01", av1c, Av1, None),
            // ModEx, then the multitrack types.
            (
                b"\x97\x02\0\0\x01\x00hvc1",
                hvcc.clone(),
                H265,
                Some((640, 360)),
            ),
            (b"\x96\x00avc1\0", avcc.clone(), H264, Some((638, 358))),
            (b"\x96\x10vvc1\0", sized(&vvcc), H266, Some((1280, 720))),
            (b"\x96\x20hvc1\0", sized(&hvcc), H265, Some((640, 360))),
        ] {
            let tag = video_tag(&[header, &record].concat());
            let config = tag.video_config().unwrap();
            assert_eq!(config.codec, codec, "{header:02x?}");
            assert_eq!(
                tag.video_geometry()
                    .map(|geometry| (geometry.coded.width, geometry.coded.height)),
                size,
                "{header:02x?}"
            );
        }

        // A coded frame, a record cut short, a track cut short, a codec without
        // a record and a filtered tag.
        for data in [
            &[b"\x91avc1\0\0\0", &avcc[..]].concat()[..],
            &[b"\x90avc1", &avcc[..4]].concat(),
            b"\x96\x10avc1\0\0\0\x20\x01",
            b"\x90vp09\x01\x01\x00\x00",
        ] {
            assert_eq!(video_tag(data).video_config(), None, "{data:02x?}");
        }
        let mut filtered = video_tag(&[b"\x90avc1", &avcc[..]].concat());
        filtered.set_filtered(true);
        assert_eq!(filtered.video_config(), None);
    }

    #[test]
    fn enhanced_vvc_tags_have_the_layout_of_avc_and_hevc() {
        let coded = video_tag(b"\x91vvc1\x00\x00\x53\x00");
        assert!(coded.classification().media && coded.is_key_frame_nalu());
        assert_eq!(coded.classification().codec, Some(CodecKind::Vvc));
        assert_eq!(coded.video_composition_time_ms(), Some(83));
        assert!(video_tag(b"\xa3vvc1\x00").classification().media);
        // The composition time without a frame.
        assert!(!video_tag(b"\xa1vvc1\x00\x00\x53").classification().media);
    }

    #[test]
    fn aac_config_is_read_from_legacy_and_enhanced_sequence_headers() {
        for (data, rate, channels) in [
            // Legacy AAC-LC, with an indexed and with an explicit rate.
            (&b"\xaf\x00\x13\x88"[..], 22_050, 1),
            (b"\xaf\x00\x17\x80\x5d\xc0\x10", 48_000, 2),
            // Enhanced: plain, after ModEx, and as the first of two tracks.
            (b"\x90mp4a\x11\x90", 48_000, 2),
            (b"\x97\x02\0\0\x01\x00mp4a\x13\x88", 22_050, 1),
            (
                b"\x95\x10mp4a\0\0\0\x02\x11\xb0\x01\0\0\x02\x12\x10",
                48_000,
                6,
            ),
        ] {
            let config = audio_tag(data).aac_config().unwrap();
            assert_eq!(config.sampling_frequency, rate, "{data:02x?}");
            assert_eq!(config.channels(), Some(channels), "{data:02x?}");
        }
        // Opus, video, the Null object type, a truncated configuration and a
        // coded frame.
        for tag in [
            audio_tag(b"\x90Opus\x12\x10"),
            video_tag(b"\x17\x00\x00\x00\x00\x01"),
            audio_tag(b"\xaf\x00\x01\x10"),
            audio_tag(b"\xaf\x00\x13"),
            audio_tag(b"\xaf\x01\x12\x10"),
        ] {
            assert_eq!(tag.aac_config(), None);
        }
    }
}
