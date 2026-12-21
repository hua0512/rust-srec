use std::fmt;
use std::io::Read;

use ::aac::PartialAudioSpecificConfig;
use bytes::{Buf, Bytes};
use bytes_util::BytesCursorExt;
use media_types::VideoGeometry;
use tracing::{debug, trace};

use crate::audio::{AudioCodec, AudioFourCC, AudioPacketType, SoundFormat};
use crate::resolution::Resolution;
use crate::video::{EnhancedPacketType, VideoCodec, VideoCodecId, VideoFourCC, VideoFrameType};
use crate::{framing, framing::ParsedTagHeader};

use super::audio::AudioData;
use super::script::ScriptData;
use super::video::VideoData;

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

impl SequenceHeader<'_> {
    /// Parses the core sampling frequency in Hz from an AAC `AudioSpecificConfig`
    /// carried by either a legacy FLV AAC or Enhanced RTMP `mp4a` sequence header.
    ///
    /// Returns `None` for non-AAC sequence headers, malformed or truncated bytes,
    /// or reserved/zero fields (such as ISO/IEC 14496-3 Null object type 0).
    pub fn aac_sample_rate(&self) -> Option<u32> {
        let Self::Audio {
            codec: AudioCodec::Legacy(SoundFormat::Aac) | AudioCodec::Enhanced(AudioFourCC::Aac),
            configuration,
        } = self
        else {
            return None;
        };
        PartialAudioSpecificConfig::parse(configuration)
            .ok()
            .filter(|config| {
                config.audio_object_type.as_u16() != 0 && config.sampling_frequency > 0
            })
            .map(|config| config.sampling_frequency)
    }
}

/// E-RTMP tag header fields with ModEx records skipped and the Multitrack
/// wrapper descended into. Audio and video share the record layout and differ
/// only in the packet-type discriminants ([`EnhancedPacketType::MULTITRACK`]/
/// [`EnhancedPacketType::MOD_EX`] for video, [`AudioPacketType::Multitrack`]/
/// [`AudioPacketType::ModEx`] for audio).
struct ExPacketHeader {
    /// The effective packet type nibble: taken from the first byte, replaced
    /// by the value carried after any ModEx records, then by the per-track
    /// packet type when the tag is a Multitrack wrapper.
    packet_type: u8,
    /// The four FourCC bytes when present; `TagClass::keyframe_media` uses
    /// their presence as its payload-present check.
    four_cc_bytes: Option<[u8; 4]>,
    multitrack: bool,
    payload_offset: usize,
    only_timestamp_modifiers: bool,
}

/// Parses the E-RTMP header of an enhanced audio or video payload (first byte
/// has the ExHeader marker).
///
/// ModEx packets are `[size][data]` records whose trailing byte carries the
/// ModEx data type in the high nibble and the next packet type in the low
/// nibble. Multitrack packets carry the `AvMultitrackType` nibble and the
/// per-track packet type in the following byte; in every multitrack layout
/// the next four bytes are a FourCC (shared for OneTrack/ManyTracks, the
/// first track's for ManyTracksManyCodecs). Returns `None` when the bytes
/// needed to resolve the packet type are missing, or on a nested Multitrack
/// wrapper, which E-RTMP forbids.
fn parse_ex_packet_header(data: &[u8], multitrack: u8, mod_ex: u8) -> Option<ExPacketHeader> {
    let first_byte = *data.first()?;
    let mut packet_type = first_byte & 0x0F;
    let mut pos = 1_usize;
    let mut only_timestamp_modifiers = true;

    while packet_type == mod_ex {
        // modExDataSize is UI8 + 1, escaping to UI16 + 1 when the UI8 is 255.
        let mut size = *data.get(pos)? as usize + 1;
        pos += 1;
        if size == 256 {
            let bytes = <[u8; 2]>::try_from(data.get(pos..pos + 2)?).ok()?;
            size = u16::from_be_bytes(bytes) as usize + 1;
            pos += 2;
        }
        pos = pos.checked_add(size)?;
        let modifier = *data.get(pos)?;
        let record = data.get(pos - size..pos)?;
        only_timestamp_modifiers &= modifier >> 4 == 0
            && size == 3
            && u32::from_be_bytes([0, record[0], record[1], record[2]]) < 1_000_000;
        packet_type = modifier & 0x0F;
        pos += 1;
    }

    let is_multitrack = packet_type == multitrack;
    if is_multitrack {
        // High nibble is AvMultitrackType; the FourCC read below lands on the
        // same offset for all of its values, so the nibble needs no decoding.
        packet_type = *data.get(pos)? & 0x0F;
        pos += 1;
        if packet_type == multitrack {
            return None;
        }
    }

    Some(ExPacketHeader {
        packet_type,
        multitrack: is_multitrack,
        payload_offset: pos + 4,
        only_timestamp_modifiers,
        four_cc_bytes: data
            .get(pos..pos + 4)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok()),
    })
}

fn read_si24(bytes: &[u8]) -> Option<i32> {
    let [b0, b1, b2] = *bytes.get(..3)? else {
        return None;
    };
    let raw = ((b0 as i32) << 16) | ((b1 as i32) << 8) | (b2 as i32);
    Some((raw << 8) >> 8)
}

fn parse_enhanced_video_header(data: &[u8]) -> Option<ExPacketHeader> {
    parse_ex_packet_header(
        data,
        EnhancedPacketType::MULTITRACK.0,
        EnhancedPacketType::MOD_EX.0,
    )
}

fn video_codec_from_payload(data: &[u8]) -> Option<VideoCodec> {
    let first_byte = *data.first()?;
    let frame_type = (first_byte >> 4) & 0x07;
    if frame_type == VideoFrameType::VideoInfoFrame as u8 {
        return None;
    }

    if first_byte & 0x80 != 0 {
        return parse_enhanced_video_header(data)?
            .four_cc_bytes
            .and_then(|bytes| VideoFourCC::try_from(bytes).ok())
            .map(VideoCodec::Enhanced);
    }

    VideoCodecId::try_from(first_byte & 0x0F)
        .ok()
        .filter(|codec_id| *codec_id != VideoCodecId::ExHeader)
        .map(VideoCodec::Legacy)
}

fn codec_kind_from_video_codec(codec: VideoCodec) -> Option<CodecKind> {
    Some(match codec {
        VideoCodec::Legacy(VideoCodecId::SorensonH263) => CodecKind::SorensonH263,
        VideoCodec::Legacy(VideoCodecId::ScreenVideo) => CodecKind::ScreenVideo,
        VideoCodec::Legacy(VideoCodecId::On2VP6) => CodecKind::On2Vp6,
        VideoCodec::Legacy(VideoCodecId::On2VP6Alpha) => CodecKind::On2Vp6Alpha,
        VideoCodec::Legacy(VideoCodecId::Avc) | VideoCodec::Enhanced(VideoFourCC::Avc1) => {
            CodecKind::Avc
        }
        VideoCodec::Legacy(VideoCodecId::LegacyHevc) | VideoCodec::Enhanced(VideoFourCC::Hvc1) => {
            CodecKind::Hevc
        }
        VideoCodec::Enhanced(VideoFourCC::Vp08) => CodecKind::Vp8,
        VideoCodec::Enhanced(VideoFourCC::Vp09) => CodecKind::Vp9,
        VideoCodec::Enhanced(VideoFourCC::Av01) => CodecKind::Av1,
        VideoCodec::Legacy(VideoCodecId::ExHeader) => return None,
    })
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
            let Some(header) = parse_enhanced_video_header(data) else {
                return Self {
                    keyframe,
                    enhanced: true,
                    ..Self::default()
                };
            };
            let packet_type = EnhancedPacketType::from(header.packet_type);
            let codec = header
                .four_cc_bytes
                .and_then(|bytes| VideoFourCC::try_from(bytes).ok())
                .map(VideoCodec::Enhanced)
                .and_then(codec_kind_from_video_codec);
            let coded_frames = packet_type == EnhancedPacketType::CODED_FRAMES
                || packet_type == EnhancedPacketType::CODED_FRAMES_X;
            let composition_size = usize::from(
                packet_type == EnhancedPacketType::CODED_FRAMES
                    && matches!(codec, Some(CodecKind::Avc | CodecKind::Hevc)),
            ) * 3;

            return Self {
                media: !header.multitrack
                    && codec.is_some()
                    && matches!(frame_type, 1..=4)
                    && (packet_type == EnhancedPacketType::CODED_FRAMES
                        || (packet_type == EnhancedPacketType::CODED_FRAMES_X
                            && matches!(codec, Some(CodecKind::Avc | CodecKind::Hevc))))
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
        let codec = video_codec.and_then(codec_kind_from_video_codec);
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
            let Some(header) = parse_ex_packet_header(
                data,
                AudioPacketType::Multitrack as u8,
                AudioPacketType::ModEx as u8,
            ) else {
                return Self {
                    enhanced: true,
                    ..Self::default()
                };
            };
            let codec = header
                .four_cc_bytes
                .and_then(|bytes| AudioFourCC::from_u32(u32::from_be_bytes(bytes)).ok())
                .map(|codec| match codec {
                    AudioFourCC::Ac3 => CodecKind::Ac3,
                    AudioFourCC::Eac3 => CodecKind::EAc3,
                    AudioFourCC::Opus => CodecKind::Opus,
                    AudioFourCC::Mp3 => CodecKind::Mp3,
                    AudioFourCC::Flac => CodecKind::Flac,
                    AudioFourCC::Aac => CodecKind::Aac,
                });

            return Self {
                media: !header.multitrack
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

        let codec = Some(match sound_format {
            SoundFormat::Pcm => CodecKind::Pcm,
            SoundFormat::AdPcm => CodecKind::AdPcm,
            SoundFormat::Mp3 => CodecKind::Mp3,
            SoundFormat::PcmLe => CodecKind::PcmLe,
            SoundFormat::Nellymoser16khzMono => CodecKind::Nellymoser16khzMono,
            SoundFormat::Nellymoser8khzMono => CodecKind::Nellymoser8khzMono,
            SoundFormat::Nellymoser => CodecKind::Nellymoser,
            SoundFormat::G711ALaw => CodecKind::G711ALaw,
            SoundFormat::G711MuLaw => CodecKind::G711MuLaw,
            SoundFormat::Aac => CodecKind::Aac,
            SoundFormat::Speex => CodecKind::Speex,
            SoundFormat::Mp38k => CodecKind::Mp38k,
            SoundFormat::DeviceSpecific => CodecKind::DeviceSpecific,
            SoundFormat::ExHeader => return Self::default(),
        });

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

fn demux_tag_header(reader: &mut std::io::Cursor<Bytes>) -> std::io::Result<ParsedTagHeader> {
    let mut header_bytes = [0u8; framing::TAG_HEADER_SIZE];
    reader.read_exact(&mut header_bytes)?;
    framing::parse_tag_header_bytes(header_bytes)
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
                let header = parse_enhanced_video_header(data)?;
                if header.multitrack || !header.only_timestamp_modifiers {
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
                let header = parse_ex_packet_header(
                    data,
                    AudioPacketType::Multitrack as u8,
                    AudioPacketType::ModEx as u8,
                )?;
                if header.multitrack || !header.only_timestamp_modifiers {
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

    pub fn demux(reader: &mut std::io::Cursor<Bytes>) -> std::io::Result<FlvTag> {
        let header = demux_tag_header(reader)?;
        if reader.remaining() < header.data_size as usize {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                format!(
                    "Not enough bytes to read for tag type {}. Expected {} bytes, got {} bytes",
                    header.tag_type,
                    header.data_size,
                    reader.remaining()
                ),
            ));
        }

        let data = reader.extract_bytes(header.data_size as usize)?;

        Ok(Self::new(
            header.timestamp_ms,
            header.stream_id,
            header.tag_type,
            header.is_filtered,
            data,
        ))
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

    /// Returns whether this tag carries coded audio or video media frames
    /// (excluding script data, sequence headers, end-of-sequence markers,
    /// filtered/encrypted tags, and non-media control/config packets such as
    /// `VideoInfoFrame`, enhanced video metadata, and `MultichannelConfig`).
    ///
    /// Unlike [`TagClass::media`], which intentionally excludes Enhanced RTMP
    /// multitrack wrappers from payload deduplication, this returns `true` for
    /// multitrack tags carrying coded audio or video frames.
    pub fn is_coded_media(&self) -> bool {
        if self.class.media {
            return true;
        }
        if self.is_filtered
            || !self.class.enhanced
            || self.class.sequence_header
            || self.class.end_of_sequence
        {
            return false;
        }
        let data = self.data.as_ref();
        match self.tag_type {
            FlvTagType::Video => {
                let Some(&first_byte) = data.first() else {
                    return false;
                };
                let frame_type = (first_byte >> 4) & 0x07;
                if !matches!(frame_type, 1..=4) {
                    return false;
                }
                let Some(header) = parse_enhanced_video_header(data) else {
                    return false;
                };
                if !header.multitrack || self.class.codec.is_none() {
                    return false;
                }
                let packet_type = EnhancedPacketType::from(header.packet_type);
                let is_coded = packet_type == EnhancedPacketType::CODED_FRAMES
                    || (packet_type == EnhancedPacketType::CODED_FRAMES_X
                        && matches!(self.class.codec, Some(CodecKind::Avc | CodecKind::Hevc)));
                is_coded && data.len() > header.payload_offset
            }
            FlvTagType::Audio => {
                let Some(header) = parse_ex_packet_header(
                    data,
                    AudioPacketType::Multitrack as u8,
                    AudioPacketType::ModEx as u8,
                ) else {
                    return false;
                };
                header.multitrack
                    && self.class.codec.is_some()
                    && header.packet_type == AudioPacketType::CodecFrames as u8
                    && data.len() > header.payload_offset
            }
            _ => false,
        }
    }
}

impl FlvTag {
    pub fn size(&self) -> usize {
        self.data.len() + 11
    }

    pub fn decode_audio(&self) -> std::io::Result<AudioData> {
        if self.is_filtered {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "cannot decode filtered/encrypted FLV audio tag payload",
            ));
        }

        if self.tag_type != FlvTagType::Audio {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "tag is not an audio tag",
            ));
        }

        let mut cursor = std::io::Cursor::new(self.data.clone());
        AudioData::demux(&mut cursor, None)
    }

    pub fn decode_video(&self) -> std::io::Result<VideoData> {
        if self.is_filtered {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "cannot decode filtered/encrypted FLV video tag payload",
            ));
        }

        if self.tag_type != FlvTagType::Video {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "tag is not a video tag",
            ));
        }

        let mut cursor = std::io::Cursor::new(self.data.clone());
        VideoData::demux(&mut cursor)
    }

    pub fn decode_script(&self) -> std::io::Result<ScriptData> {
        if self.is_filtered {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "cannot decode filtered/encrypted FLV script tag payload",
            ));
        }

        if self.tag_type != FlvTagType::ScriptData {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "tag is not a script tag",
            ));
        }

        let mut cursor = std::io::Cursor::new(self.data.clone());
        ScriptData::demux(&mut cursor)
    }

    /// Extract video display geometry (coded cropped dimensions and VUI SAR)
    /// from a video sequence header tag.
    pub fn video_geometry(&self) -> Option<VideoGeometry> {
        if self.is_filtered || self.tag_type != FlvTagType::Video {
            return None;
        }

        // The AVC/HEVC header alone is >= 5 bytes; shorter payloads cannot carry a sequence header.
        if self.data.len() < 5 {
            trace!(
                len = self.data.len(),
                "Video tag too small for resolution parsing"
            );
            return None;
        }

        let mut reader = std::io::Cursor::new(self.data.clone());
        match VideoData::demux(&mut reader) {
            Ok(video_data) => video_data
                .body
                .video_geometry()
                .filter(|geom| geom.coded.width > 0 && geom.coded.height > 0),
            Err(e) => {
                debug!(
                    len = self.data.len(),
                    error = %e,
                    "Failed to demux video tag while extracting resolution"
                );
                None
            }
        }
    }

    /// Get the video resolution from the tag
    pub fn get_video_resolution(&self) -> Option<Resolution> {
        self.video_geometry().map(|geom| Resolution {
            width: geom.coded.width as f32,
            height: geom.coded.height as f32,
        })
    }

    pub fn get_video_codec_id(&self) -> Option<VideoCodecId> {
        match self.get_video_codec()? {
            VideoCodec::Legacy(codec_id) => Some(codec_id),
            VideoCodec::Enhanced(_) => None,
        }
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

        parse_ex_packet_header(
            &self.data,
            AudioPacketType::Multitrack as u8,
            AudioPacketType::ModEx as u8,
        )?
        .four_cc_bytes
        .and_then(|bytes| AudioFourCC::from_u32(u32::from_be_bytes(bytes)).ok())
        .map(AudioCodec::Enhanced)
    }

    pub fn get_audio_codec_id(&self) -> Option<SoundFormat> {
        if self.tag_type != FlvTagType::Audio {
            return None;
        }

        if self.class.enhanced {
            return Some(SoundFormat::ExHeader);
        }

        match self.class.codec? {
            CodecKind::Pcm => Some(SoundFormat::Pcm),
            CodecKind::AdPcm => Some(SoundFormat::AdPcm),
            CodecKind::Mp3 => Some(SoundFormat::Mp3),
            CodecKind::PcmLe => Some(SoundFormat::PcmLe),
            CodecKind::Nellymoser16khzMono => Some(SoundFormat::Nellymoser16khzMono),
            CodecKind::Nellymoser8khzMono => Some(SoundFormat::Nellymoser8khzMono),
            CodecKind::Nellymoser => Some(SoundFormat::Nellymoser),
            CodecKind::G711ALaw => Some(SoundFormat::G711ALaw),
            CodecKind::G711MuLaw => Some(SoundFormat::G711MuLaw),
            CodecKind::Aac => Some(SoundFormat::Aac),
            CodecKind::Speex => Some(SoundFormat::Speex),
            CodecKind::Mp38k => Some(SoundFormat::Mp38k),
            CodecKind::DeviceSpecific => Some(SoundFormat::DeviceSpecific),
            _ => None,
        }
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
        if self.tag_type != FlvTagType::Video || self.is_filtered || !self.class.media {
            return None;
        }
        if !matches!(self.class.codec, Some(CodecKind::Avc | CodecKind::Hevc)) {
            return Some(0);
        }

        if self.class.enhanced {
            let pkt_type = *self.data.first()? & 0x0F;
            if pkt_type == EnhancedPacketType::CODED_FRAMES.0 {
                read_si24(self.data.get(5..)?)
            } else if pkt_type == EnhancedPacketType::CODED_FRAMES_X.0 {
                Some(0)
            } else {
                let header = parse_enhanced_video_header(&self.data)?;
                if EnhancedPacketType::from(header.packet_type) == EnhancedPacketType::CODED_FRAMES
                {
                    read_si24(self.data.get(header.payload_offset..)?)
                } else {
                    Some(0)
                }
            }
        } else {
            read_si24(self.data.get(2..)?)
        }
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
            assert!(tag.decode_video().unwrap().body.is_sequence_header());
            assert!(tag.is_video_sequence_header());
            assert!(!tag.is_key_frame_nalu());
            assert_eq!(tag.classification().codec, Some(CodecKind::Av1));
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
    fn enhanced_keyframe_coded_frames_is_keyframe_nalu() {
        // KeyFrame + CodedFrames (hvc1)
        let tag = video_tag(&[0x91, b'h', b'v', b'c', b'1', 0, 0, 0]);
        assert!(tag.is_key_frame());
        assert!(tag.is_key_frame_nalu());
        assert!(!tag.is_video_sequence_header());

        // KeyFrame + CodedFramesX (av01)
        let tag = video_tag(&[0x93, b'a', b'v', b'0', b'1', 0, 0, 0]);
        assert!(tag.is_key_frame_nalu());
    }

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

    #[test]
    fn classifies_enhanced_aac_sequence_header() {
        let tag = audio_tag(&[0x90, b'm', b'p', b'4', b'a']);
        let class = tag.classification();

        assert!(class.sequence_header);
        assert!(class.enhanced);
        assert_eq!(class.codec, Some(CodecKind::Aac));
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
        assert_eq!(video.get_video_codec_id(), None);
        assert_eq!(video.get_video_codec(), None);

        let audio = audio_tag(&[]);
        assert!(!audio.is_audio_sequence_header());
        assert_eq!(audio.get_audio_codec_id(), None);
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
    fn sequence_header_aac_sample_rate_supports_legacy_and_enhanced_configs() {
        // Legacy AAC-LC 22.05 kHz mono (0x13 0x88) and explicit 24-bit 48 kHz stereo.
        assert_eq!(
            audio_tag(&[0xaf, 0x00, 0x13, 0x88])
                .sequence_header()
                .and_then(|hdr| hdr.aac_sample_rate()),
            Some(22_050)
        );
        assert_eq!(
            audio_tag(&[0xaf, 0x00, 0x17, 0x80, 0x5d, 0xc0, 0x10])
                .sequence_header()
                .and_then(|hdr| hdr.aac_sample_rate()),
            Some(48_000)
        );
        // Enhanced RTMP mp4a SequenceStart (48 kHz stereo) and ModEx-wrapped mp4a (22.05 kHz).
        assert_eq!(
            audio_tag(&[0x90, b'm', b'p', b'4', b'a', 0x11, 0x90])
                .sequence_header()
                .and_then(|hdr| hdr.aac_sample_rate()),
            Some(48_000)
        );
        assert_eq!(
            audio_tag(&[
                0x97, 0x02, 0x00, 0x00, 0x01, 0x00, b'm', b'p', b'4', b'a', 0x13, 0x88
            ])
            .sequence_header()
            .and_then(|hdr| hdr.aac_sample_rate()),
            Some(22_050)
        );
        // Non-AAC (Opus), video sequence headers, reserved AOT=0, and truncated payloads return None.
        for tag in [
            audio_tag(&[0x90, b'O', b'p', b'u', b's', 0x12, 0x10]),
            video_tag(&[0x17, 0x00, 0x00, 0x00, 0x00, 0x01]),
            audio_tag(&[0xaf, 0x00, 0x01, 0x10]),
            audio_tag(&[0xaf, 0x00, 0x13]),
        ] {
            assert_eq!(
                tag.sequence_header().and_then(|hdr| hdr.aac_sample_rate()),
                None
            );
        }
    }

    #[test]
    fn is_coded_media_distinguishes_coded_frames_including_multitrack_from_control_tags() {
        let coded = [
            ("legacy AAC raw", audio_tag(&[0xaf, 0x01, 0xde, 0x02])),
            ("legacy MP3", audio_tag(&[0x2f, 0xff, 0xfb])),
            ("legacy PCM", audio_tag(&[0x3f, 0x00, 0x01])),
            (
                "legacy AVC NALU",
                video_tag(&[0x17, 0x01, 0x00, 0x00, 0x00, 0x65]),
            ),
            ("legacy H.263", video_tag(&[0x12, 0x00, 0x84])),
            (
                "enhanced HEVC CodedFrames",
                video_tag(&[0x91, b'h', b'v', b'c', b'1', 0x00, 0x00, 0x00, 0x26]),
            ),
            (
                "enhanced multitrack video keyframe",
                video_tag(&[0x96, 0x03, b'a', b'v', b'c', b'1', 0x00, 0x65]),
            ),
            (
                "enhanced multitrack video interframe",
                video_tag(&[0xa6, 0x03, b'a', b'v', b'c', b'1', 0x00, 0x41]),
            ),
            (
                "enhanced multitrack audio CodecFrames",
                audio_tag(&[0x95, 0x01, b'm', b'p', b'4', b'a', 0x00, 0xde]),
            ),
        ];
        for (label, tag) in coded {
            assert!(tag.is_coded_media(), "{label} should be coded media");
        }

        let non_media = [
            (
                "legacy AAC seq header",
                audio_tag(&[0xaf, 0x00, 0x13, 0x88]),
            ),
            (
                "legacy AVC seq header",
                video_tag(&[0x17, 0x00, 0x00, 0x00, 0x00, 0x01]),
            ),
            (
                "empty legacy AVC keyframe",
                video_tag(&[0x17, 0x01, 0, 0, 0]),
            ),
            (
                "unknown enhanced video FourCC",
                video_tag(&[0x91, b'?', b'?', b'?', b'?', 0x01]),
            ),
            (
                "AV1 CodedFramesX (invalid for AV1)",
                video_tag(&[0x93, b'a', b'v', b'0', b'1', 0x12, 0x00]),
            ),
            ("legacy AVC EOS", video_tag(&[0x17, 0x02, 0x00, 0x00, 0x00])),
            ("VideoInfoFrame", video_tag(&[0x57, 0x01])),
            (
                "enhanced video Metadata",
                video_tag(&[0x94, b'h', b'v', b'c', b'1', 0x00]),
            ),
            (
                "enhanced audio MultichannelConfig",
                audio_tag(&[0x94, b'O', b'p', b'u', b's', 0x00]),
            ),
            (
                "enhanced multitrack SequenceStart",
                audio_tag(&[0x95, 0x00, b'm', b'p', b'4', b'a', 0x00, 0x13, 0x88]),
            ),
            (
                "filtered audio",
                FlvTag::new(
                    0,
                    0,
                    FlvTagType::Audio,
                    true,
                    Bytes::from_static(&[0xaf, 0x01, 0xde]),
                ),
            ),
            (
                "script tag",
                FlvTag::new(
                    0,
                    0,
                    FlvTagType::ScriptData,
                    false,
                    Bytes::from_static(&[0x02, 0x00, 0x00]),
                ),
            ),
        ];
        for (label, tag) in non_media {
            assert!(!tag.is_coded_media(), "{label} should not be coded media");
        }
    }
}
