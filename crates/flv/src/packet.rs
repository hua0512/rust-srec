//! The packets inside audio and video tags.

use aac::AudioSpecificConfig;
use av1::Av1CodecConfigurationRecord;
use codecs::VideoConfig;
use tracing::debug;

use crate::audio::{AudioCodec, AudioFourCC, AudioPacketType, SoundFormat};
use crate::tag::CodecKind;
use crate::video::{
    AvcPacketType, EnhancedPacketType, VideoCodec, VideoCodecId, VideoFourCC, VideoFrameType,
};

/// What an audio or video tag carries for one track.
///
/// A multitrack tag has a packet for each of its tracks, any other tag has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet<'a> {
    /// The track in a multitrack tag. Track 0 is the default one by convention.
    pub track_id: Option<u8>,
    /// `None` for a codec that this crate does not know.
    pub codec: Option<CodecKind>,
    pub kind: PacketKind,
    /// `PTS - DTS` in milliseconds. Zero for packets without the field.
    pub composition_time_ms: i32,
    /// The bytes after all FLV fields. [`Bytes::slice_ref`] on
    /// [`FlvTag::data`] makes a buffer of them without a copy.
    ///
    /// For a codec that this crate does not know, they start with the FLV fields
    /// that only that codec has, such as a composition time.
    ///
    /// [`Bytes::slice_ref`]: bytes::Bytes::slice_ref
    /// [`FlvTag::data`]: crate::FlvTag::data
    pub data: &'a [u8],
}

/// What the data of a [`Packet`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketKind {
    /// The decoder configuration, such as an `AVCDecoderConfigurationRecord` or
    /// an `AudioSpecificConfig`.
    SequenceStart,
    /// The decoder configuration of AV1 as an MPEG-2 TS video descriptor.
    Mpeg2SequenceStart,
    /// Coded audio or a coded picture.
    CodedFrames,
    SequenceEnd,
    /// AMF-encoded pairs of a name and a value for the video that follows. The
    /// only name that Enhanced RTMP defines is `colorInfo`, for HDR.
    Metadata,
    /// The order of the audio channels.
    MultichannelConfig,
    /// A packet type that is reserved.
    Unknown(u8),
}

impl PacketKind {
    const fn from_video(packet_type: EnhancedPacketType) -> Self {
        match packet_type {
            EnhancedPacketType::SEQUENCE_START => Self::SequenceStart,
            EnhancedPacketType::CODED_FRAMES | EnhancedPacketType::CODED_FRAMES_X => {
                Self::CodedFrames
            }
            EnhancedPacketType::SEQUENCE_END => Self::SequenceEnd,
            EnhancedPacketType::METADATA => Self::Metadata,
            EnhancedPacketType::MPEG2_SEQUENCE_START => Self::Mpeg2SequenceStart,
            EnhancedPacketType(other) => Self::Unknown(other),
        }
    }

    const fn from_audio(packet_type: u8) -> Self {
        const SEQUENCE_START: u8 = AudioPacketType::SequenceStart as u8;
        const CODED_FRAMES: u8 = AudioPacketType::CodecFrames as u8;
        const SEQUENCE_END: u8 = AudioPacketType::SequenceEnd as u8;
        const MULTICHANNEL_CONFIG: u8 = AudioPacketType::MultichannelConfig as u8;

        match packet_type {
            SEQUENCE_START => Self::SequenceStart,
            CODED_FRAMES => Self::CodedFrames,
            SEQUENCE_END => Self::SequenceEnd,
            MULTICHANNEL_CONFIG => Self::MultichannelConfig,
            other => Self::Unknown(other),
        }
    }
}

impl Packet<'_> {
    /// Reads the decoder configuration of a video track.
    ///
    /// Returns `None` for other packets, for codecs without a configuration
    /// record this crate reads, and for malformed records.
    pub fn video_config(&self) -> Option<VideoConfig> {
        let codec = match self.codec? {
            CodecKind::Avc => codecs::VideoCodec::H264,
            CodecKind::Hevc => codecs::VideoCodec::H265,
            CodecKind::Vvc => codecs::VideoCodec::H266,
            CodecKind::Av1 => codecs::VideoCodec::Av1,
            _ => return None,
        };
        let config = match self.kind {
            PacketKind::SequenceStart => VideoConfig::parse(codec, self.data),
            PacketKind::Mpeg2SequenceStart if codec == codecs::VideoCodec::Av1 => {
                Av1CodecConfigurationRecord::parse_descriptor(self.data)
                    .map(|record| VideoConfig::from(&record))
            }
            _ => return None,
        };
        config
            .inspect_err(|error| {
                debug!(
                    codec = codec.name(),
                    len = self.data.len(),
                    %error,
                    "Malformed configuration record in FLV video sequence header"
                );
            })
            .ok()
    }

    /// Reads the `AudioSpecificConfig` of an AAC track. Returns `None` for other
    /// packets and for a malformed configuration.
    pub fn aac_config(&self) -> Option<AudioSpecificConfig> {
        if self.codec != Some(CodecKind::Aac) || self.kind != PacketKind::SequenceStart {
            return None;
        }
        AudioSpecificConfig::parse(self.data).ok()
    }
}

/// The packets of a tag. A packet that is cut short is the end.
#[derive(Debug, Clone)]
pub(crate) enum Packets<'a> {
    Legacy(Option<Packet<'a>>),
    Enhanced(EnhancedPackets<'a>),
}

impl<'a> Packets<'a> {
    pub(crate) fn of_video(data: &'a [u8]) -> Option<Self> {
        let first_byte = *data.first()?;
        let command = (first_byte >> 4) & 0x07 == VideoFrameType::VideoInfoFrame as u8;
        if first_byte & 0x80 == 0 {
            if command {
                return None;
            }
            return Some(Self::Legacy(legacy_video_packet(first_byte, data)));
        }
        let header = ExPacketHeader::parse(data, Media::Video)?;
        // The frame type of a metadata packet has no meaning.
        let metadata = header.multitrack.is_none()
            && EnhancedPacketType(header.packet_type) == EnhancedPacketType::METADATA;
        if command && !metadata {
            return None;
        }
        EnhancedPackets::new(header, data).map(Self::Enhanced)
    }

    pub(crate) fn of_audio(data: &'a [u8]) -> Option<Self> {
        let sound_format = SoundFormat::try_from(*data.first()? >> 4).ok();
        if sound_format == Some(SoundFormat::ExHeader) {
            let header = ExPacketHeader::parse(data, Media::Audio)?;
            return EnhancedPackets::new(header, data).map(Self::Enhanced);
        }
        let codec = sound_format
            .map(AudioCodec::Legacy)
            .and_then(CodecKind::from_audio_codec);
        Some(Self::Legacy(legacy_audio_packet(codec, data)))
    }
}

impl<'a> Iterator for Packets<'a> {
    type Item = Packet<'a>;

    fn next(&mut self) -> Option<Packet<'a>> {
        match self {
            Self::Legacy(packet) => packet.take(),
            Self::Enhanced(packets) => packets.next(),
        }
    }
}

fn legacy_video_packet(first_byte: u8, data: &[u8]) -> Option<Packet<'_>> {
    const SEQUENCE_START: u8 = AvcPacketType::SeqHdr as u8;
    const CODED_FRAMES: u8 = AvcPacketType::Nalu as u8;
    const SEQUENCE_END: u8 = AvcPacketType::EndOfSequence as u8;

    let codec = VideoCodecId::try_from(first_byte & 0x0F)
        .ok()
        .map(VideoCodec::Legacy)
        .and_then(CodecKind::from_video_codec);
    if !codec.is_some_and(CodecKind::has_composition_time) {
        return Some(Packet {
            track_id: None,
            codec,
            kind: PacketKind::CodedFrames,
            composition_time_ms: 0,
            data: &data[1..],
        });
    }
    let (&[_, packet_type, time @ ..], data) = data.split_first_chunk::<5>()?;
    let kind = match packet_type {
        SEQUENCE_START => PacketKind::SequenceStart,
        CODED_FRAMES => PacketKind::CodedFrames,
        SEQUENCE_END => PacketKind::SequenceEnd,
        other => PacketKind::Unknown(other),
    };
    Some(Packet {
        track_id: None,
        codec,
        kind,
        // The field is only defined for frames.
        composition_time_ms: if kind == PacketKind::CodedFrames {
            si24(time)
        } else {
            0
        },
        data,
    })
}

fn legacy_audio_packet(codec: Option<CodecKind>, data: &[u8]) -> Option<Packet<'_>> {
    let (kind, data) = if codec == Some(CodecKind::Aac) {
        let kind = match *data.get(1)? {
            0 => PacketKind::SequenceStart,
            1 => PacketKind::CodedFrames,
            other => PacketKind::Unknown(other),
        };
        (kind, &data[2..])
    } else {
        (PacketKind::CodedFrames, &data[1..])
    };
    Some(Packet {
        track_id: None,
        codec,
        kind,
        composition_time_ms: 0,
        data,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Media {
    Audio,
    Video,
}

impl Media {
    fn codec(self, four_cc: [u8; 4]) -> Option<CodecKind> {
        match self {
            Self::Audio => AudioFourCC::from_u32(u32::from_be_bytes(four_cc))
                .ok()
                .map(AudioCodec::Enhanced)
                .and_then(CodecKind::from_audio_codec),
            Self::Video => VideoFourCC::try_from(four_cc)
                .ok()
                .map(VideoCodec::Enhanced)
                .and_then(CodecKind::from_video_codec),
        }
    }
}

/// E-RTMP tag header fields with ModEx records skipped and the Multitrack
/// wrapper descended into. Audio and video share the record layout and differ
/// only in the packet-type discriminants ([`EnhancedPacketType::MULTITRACK`]/
/// [`EnhancedPacketType::MOD_EX`] for video, [`AudioPacketType::Multitrack`]/
/// [`AudioPacketType::ModEx`] for audio).
pub(crate) struct ExPacketHeader {
    media: Media,
    /// The effective packet type nibble: taken from the first byte, replaced
    /// by the value carried after any ModEx records, then by the per-track
    /// packet type when the tag is a Multitrack wrapper.
    pub(crate) packet_type: u8,
    /// The four FourCC bytes when present; `TagClass::keyframe_media` uses
    /// their presence as its payload-present check.
    pub(crate) four_cc_bytes: Option<[u8; 4]>,
    /// The `AvMultitrackType` nibble of a Multitrack wrapper.
    pub(crate) multitrack: Option<u8>,
    pub(crate) payload_offset: usize,
    pub(crate) only_timestamp_modifiers: bool,
}

impl ExPacketHeader {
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
    pub(crate) fn parse(data: &[u8], media: Media) -> Option<Self> {
        let (multitrack, mod_ex) = match media {
            Media::Audio => (
                AudioPacketType::Multitrack as u8,
                AudioPacketType::ModEx as u8,
            ),
            Media::Video => (
                EnhancedPacketType::MULTITRACK.0,
                EnhancedPacketType::MOD_EX.0,
            ),
        };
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

        let mut multitrack_type = None;
        if packet_type == multitrack {
            // The FourCC read below is at the same offset for every AvMultitrackType.
            let track_byte = *data.get(pos)?;
            multitrack_type = Some(track_byte >> 4);
            packet_type = track_byte & 0x0F;
            pos += 1;
            if packet_type == multitrack {
                return None;
            }
        }

        Some(Self {
            media,
            packet_type,
            multitrack: multitrack_type,
            payload_offset: pos + 4,
            only_timestamp_modifiers,
            four_cc_bytes: data
                .get(pos..pos + 4)
                .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok()),
        })
    }

    /// The codec of the packet, or of the first track of a Multitrack one.
    pub(crate) fn codec(&self) -> Option<CodecKind> {
        self.media.codec(self.four_cc_bytes?)
    }
}

/// Where the tracks of a tag are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// One packet without a track.
    Single,
    /// One track, up to the end of the tag.
    OneTrack,
    /// Tracks with a size, which share the codec.
    ManyTracks,
    /// Tracks with a FourCC and a size.
    ManyTracksManyCodecs,
}

#[derive(Debug, Clone)]
pub(crate) struct EnhancedPackets<'a> {
    media: Media,
    layout: Layout,
    packet_type: u8,
    /// The codec of the first packet, and of all others that share it.
    codec: Option<CodecKind>,
    /// The bytes after the last packet read. `None` at the end.
    rest: Option<&'a [u8]>,
}

impl<'a> EnhancedPackets<'a> {
    fn new(header: ExPacketHeader, data: &'a [u8]) -> Option<Self> {
        let layout = match header.multitrack {
            None => Layout::Single,
            Some(0) => Layout::OneTrack,
            Some(1) => Layout::ManyTracks,
            Some(2) => Layout::ManyTracksManyCodecs,
            Some(_) => return None,
        };
        let four_cc = header.four_cc_bytes?;
        let start = if layout == Layout::ManyTracksManyCodecs {
            // The FourCC in the header is a part of the first track.
            header.payload_offset - four_cc.len()
        } else {
            header.payload_offset
        };
        Some(Self {
            media: header.media,
            layout,
            packet_type: header.packet_type,
            codec: header.codec(),
            rest: data.get(start..),
        })
    }

    fn next(&mut self) -> Option<Packet<'a>> {
        let mut rest = self.rest.take()?;
        let codec = if self.layout == Layout::ManyTracksManyCodecs {
            let (&four_cc, after) = rest.split_first_chunk()?;
            rest = after;
            self.media.codec(four_cc)
        } else {
            self.codec
        };
        let track_id = if self.layout == Layout::Single {
            None
        } else {
            let (&id, after) = rest.split_first()?;
            rest = after;
            Some(id)
        };
        let (mut data, rest) = match self.layout {
            Layout::Single | Layout::OneTrack => (rest, None),
            Layout::ManyTracks | Layout::ManyTracksManyCodecs => {
                let (&[high, middle, low], tracks) = rest.split_first_chunk()?;
                let size = u32::from_be_bytes([0, high, middle, low]) as usize;
                let (track, after) = tracks.split_at_checked(size)?;
                (track, Some(after))
            }
        };

        // The packet type of coded frames is the same number for audio, whose
        // codecs have no composition time.
        let composition_time_ms = if EnhancedPacketType(self.packet_type)
            == EnhancedPacketType::CODED_FRAMES
            && codec.is_some_and(CodecKind::has_composition_time)
        {
            let (&time, after) = data.split_first_chunk()?;
            data = after;
            si24(time)
        } else {
            0
        };
        self.rest = rest;
        Some(Packet {
            track_id,
            codec,
            kind: match self.media {
                Media::Audio => PacketKind::from_audio(self.packet_type),
                Media::Video => PacketKind::from_video(EnhancedPacketType(self.packet_type)),
            },
            composition_time_ms,
            data,
        })
    }
}

const fn si24([high, middle, low]: [u8; 3]) -> i32 {
    i32::from_be_bytes([high, middle, low, 0]) >> 8
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use super::*;
    use crate::{FlvTag, FlvTagType};

    fn tag(tag_type: FlvTagType, data: &[u8]) -> FlvTag {
        FlvTag::new(0, 0, tag_type, false, Bytes::copy_from_slice(data))
    }

    fn packets(tag: &FlvTag) -> Vec<Packet<'_>> {
        tag.packets().collect()
    }

    fn packet(codec: CodecKind, kind: PacketKind, data: &[u8]) -> Packet<'_> {
        Packet {
            track_id: None,
            codec: Some(codec),
            kind,
            composition_time_ms: 0,
            data,
        }
    }

    #[test]
    fn a_tag_without_tracks_has_one_packet_without_the_flv_fields() {
        use CodecKind::{Aac, Av1, Avc, Hevc, Mp3, Opus, SorensonH263};
        use FlvTagType::{Audio, Video};
        use PacketKind::{
            CodedFrames, Metadata, Mpeg2SequenceStart, MultichannelConfig, SequenceEnd,
            SequenceStart, Unknown,
        };

        for (tag_type, data, codec, kind, time, payload) in [
            (
                Video,
                &b"\x17\0\0\0\0\x01"[..],
                Avc,
                SequenceStart,
                0,
                &b"\x01"[..],
            ),
            (
                Video,
                b"\x27\x01\xff\xff\xd7ab",
                Avc,
                CodedFrames,
                -41,
                b"ab",
            ),
            (Video, b"\x1c\x01\0\0\x55ab", Hevc, CodedFrames, 85, b"ab"),
            (Video, b"\x17\x02\0\0\0", Avc, SequenceEnd, 0, b""),
            (
                Video,
                b"\x12\0\0\x84",
                SorensonH263,
                CodedFrames,
                0,
                b"\0\0\x84",
            ),
            (Audio, b"\xaf\0\x12\x10", Aac, SequenceStart, 0, b"\x12\x10"),
            (Audio, b"\xaf\x01ab", Aac, CodedFrames, 0, b"ab"),
            (Audio, b"\x2fab", Mp3, CodedFrames, 0, b"ab"),
            (Video, b"\x91hvc1\0\0\x53ab", Hevc, CodedFrames, 83, b"ab"),
            (Video, b"\xa3hvc1ab", Hevc, CodedFrames, 0, b"ab"),
            (Video, b"\x91av01abcd", Av1, CodedFrames, 0, b"abcd"),
            (Video, b"\x95av01\x80", Av1, Mpeg2SequenceStart, 0, b"\x80"),
            (Video, b"\x92av01", Av1, SequenceEnd, 0, b""),
            (Video, b"\x98av01a", Av1, Unknown(8), 0, b"a"),
            // After ModEx.
            (
                Video,
                b"\x97\x02\0\0\x01\x01avc1\0\0\x01a",
                Avc,
                CodedFrames,
                1,
                b"a",
            ),
            (Audio, b"\x91Opusabcd", Opus, CodedFrames, 0, b"abcd"),
            (
                Audio,
                b"\x94Opus\x01\x02",
                Opus,
                MultichannelConfig,
                0,
                b"\x01\x02",
            ),
            // The frame type of metadata has no meaning: here it is reserved,
            // then the one of commands.
            (
                Video,
                b"\x84hvc1\x02\0\x09",
                Hevc,
                Metadata,
                0,
                b"\x02\0\x09",
            ),
            (
                Video,
                b"\xd4hvc1\x02\0\x09",
                Hevc,
                Metadata,
                0,
                b"\x02\0\x09",
            ),
        ] {
            let expected = Packet {
                composition_time_ms: time,
                ..packet(codec, kind, payload)
            };
            assert_eq!(packets(&tag(tag_type, data)), [expected], "{data:02x?}");
        }
    }

    #[test]
    fn a_multitrack_tag_has_a_packet_for_each_track() {
        use CodecKind::{Aac, Av1, Hevc, Opus};
        use PacketKind::{CodedFrames, SequenceStart};

        let track = |id, packet| Packet {
            track_id: Some(id),
            ..packet
        };

        let one = tag(FlvTagType::Video, b"\x96\x01hvc1\x05\0\0\x02ab");
        let expected = Packet {
            composition_time_ms: 2,
            ..track(5, packet(Hevc, CodedFrames, b"ab"))
        };
        assert_eq!(packets(&one), [expected]);

        let same_codec = tag(
            FlvTagType::Audio,
            b"\x95\x10mp4a\0\0\0\x02\x11\xb0\x01\0\0\x02\x12\x10",
        );
        assert_eq!(
            packets(&same_codec),
            [
                track(0, packet(Aac, SequenceStart, b"\x11\xb0")),
                track(1, packet(Aac, SequenceStart, b"\x12\x10")),
            ]
        );
        let rates = same_codec
            .packets()
            .map(|packet| packet.aac_config().unwrap().sampling_frequency);
        assert!(rates.eq([48_000, 44_100]));

        // The size of a track counts its composition time. A codec that is not
        // known does not hide the tracks after it.
        let codecs = tag(
            FlvTagType::Video,
            b"\x96\x21hvc1\0\0\0\x04\0\0\x07aabcd\x01\0\0\x01bav01\x02\0\0\x01c",
        );
        assert_eq!(
            packets(&codecs),
            [
                Packet {
                    composition_time_ms: 7,
                    ..track(0, packet(Hevc, CodedFrames, b"a"))
                },
                Packet {
                    codec: None,
                    ..track(1, packet(Hevc, CodedFrames, b"b"))
                },
                track(2, packet(Av1, CodedFrames, b"c")),
            ]
        );

        let audio = tag(
            FlvTagType::Audio,
            b"\x95\x21Opus\0\0\0\x01amp4a\x01\0\0\x01b",
        );
        assert_eq!(
            packets(&audio),
            [
                track(0, packet(Opus, CodedFrames, b"a")),
                track(1, packet(Aac, CodedFrames, b"b")),
            ]
        );
    }

    #[test]
    fn packets_end_where_a_tag_is_cut_short_or_reserved() {
        for (tag_type, data, count) in [
            (FlvTagType::Video, &b""[..], 0),
            (FlvTagType::Video, b"\x17\x01\0\0", 0),
            (FlvTagType::Video, b"\x91hvc", 0),
            (FlvTagType::Video, b"\x91hvc1\0\0", 0),
            (FlvTagType::Audio, b"\xaf", 0),
            // The second of two tracks, first in its header, then in its data.
            (FlvTagType::Video, b"\x96\x13hvc1\0\0\0\x01a\x01\0\0", 1),
            (
                FlvTagType::Video,
                b"\x96\x13hvc1\0\0\0\x01a\x01\0\0\x02b",
                1,
            ),
            // A track too small for its composition time, before a whole one.
            (
                FlvTagType::Video,
                b"\x96\x11hvc1\0\0\0\x01a\x01\0\0\x04\0\0\0b",
                0,
            ),
            // A reserved multitrack type, and one inside another.
            (FlvTagType::Video, b"\x96\x31hvc1\0\0\0\x01a", 0),
            (FlvTagType::Video, b"\x96\x16hvc1\0\0\0\x01a", 0),
            // Seek commands and script data.
            (FlvTagType::Video, b"\x57\0", 0),
            (FlvTagType::Video, b"\xd0\0", 0),
            (FlvTagType::Video, b"\xd6\x04hvc1\0a", 0),
            (FlvTagType::ScriptData, b"\x02\0\x0aonMetaData", 0),
        ] {
            let tag = tag(tag_type, data);
            let mut packets = tag.packets();
            assert_eq!(packets.by_ref().count(), count, "{data:02x?}");
            assert_eq!(packets.next(), None, "{data:02x?}");
        }

        let mut filtered = tag(FlvTagType::Video, b"\x91av01a");
        filtered.set_filtered(true);
        assert_eq!(filtered.packets().next(), None);
    }

    #[test]
    fn a_codec_that_is_not_known_keeps_its_data() {
        for (tag_type, data) in [
            (FlvTagType::Video, &b"\x1fab"[..]),
            (FlvTagType::Audio, b"\xcfab"),
            (FlvTagType::Video, b"\x91abcdab"),
            (FlvTagType::Audio, b"\x91abcdab"),
        ] {
            let expected = Packet {
                track_id: None,
                codec: None,
                kind: PacketKind::CodedFrames,
                composition_time_ms: 0,
                data: b"ab",
            };
            assert_eq!(packets(&tag(tag_type, data)), [expected], "{data:02x?}");
        }
    }
}
