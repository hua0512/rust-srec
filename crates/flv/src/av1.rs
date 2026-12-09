use av1::{AV1CodecConfigurationRecord, ObuHeader, seq::SequenceHeaderObu};
use bytes::Bytes;
use media_types::VideoGeometry;

use crate::resolution::Resolution;

/// AV1 Packet
///
/// Container for AV1 data within an enhanced FLV video tag.
#[derive(Debug, Clone, PartialEq)]
pub enum Av1Packet {
    /// AV1 sequence start (codec configuration record).
    SequenceStart(AV1CodecConfigurationRecord),
    /// AV1 raw frame data (low-overhead OBU bitstream).
    Raw(Bytes),
    /// AV1 end of sequence.
    EndOfSequence,
}

impl Av1Packet {
    /// Extracts video geometry from a [`SequenceStart`](Av1Packet::SequenceStart)
    /// sequence header OBU.
    pub fn video_geometry(&self) -> Option<VideoGeometry> {
        let Av1Packet::SequenceStart(config) = self else {
            return None;
        };
        if config.config_obu.is_empty() {
            return None;
        }
        let mut cursor = std::io::Cursor::new(config.config_obu.as_ref());
        let header = ObuHeader::parse(&mut cursor).ok()?;
        let seq = SequenceHeaderObu::parse(header, &mut cursor).ok()?;
        let width = u32::try_from(seq.max_frame_width).ok()?;
        let height = u32::try_from(seq.max_frame_height).ok()?;
        if width == 0 || height == 0 {
            return None;
        }
        Some(VideoGeometry::new(width, height))
    }

    /// Extracts the video resolution from a [`SequenceStart`](Av1Packet::SequenceStart) packet.
    ///
    /// Parses the sequence header OBU embedded in the codec configuration record
    /// to obtain `max_frame_width` and `max_frame_height`.
    ///
    /// Returns `None` for non-`SequenceStart` variants or if parsing fails.
    pub fn get_video_resolution(&self) -> Option<Resolution> {
        self.video_geometry().map(|geom| Resolution {
            width: geom.coded.width as f32,
            height: geom.coded.height as f32,
        })
    }
}

impl std::fmt::Display for Av1Packet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Av1Packet::SequenceStart(config) => write!(
                f,
                "SequenceStart [Profile: {}, Level: {}]",
                config.seq_profile, config.seq_level_idx_0
            ),
            Av1Packet::Raw(data) => write!(f, "Data ({} bytes)", data.len()),
            Av1Packet::EndOfSequence => write!(f, "EndOfSequence"),
        }
    }
}
