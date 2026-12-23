//! Split reason types shared across FLV and HLS pipelines.
//!
//! These types describe why a stream was split into a new segment file.

use std::fmt;

/// Parsed video codec configuration snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoCodecInfo {
    /// Codec identifier (e.g. "AVC", "HEVC", "VVC", "AV1"), or the raw VideoCodecId/FourCC as string.
    pub codec: String,
    /// Profile (e.g. 100 for AVC High, general_profile_idc for HEVC, seq_profile for AV1).
    pub profile: Option<u8>,
    /// Level (e.g. 40 for AVC Level 4.0, general_level_idc for HEVC, seq_level_idx_0 for AV1).
    pub level: Option<u8>,
    /// Resolution width if parseable from the sequence header SPS.
    pub width: Option<u32>,
    /// Resolution height if parseable from the sequence header SPS.
    pub height: Option<u32>,
    /// CRC32 signature of the codec configuration portion.
    pub signature: u32,
}

/// Parsed audio codec configuration snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioCodecInfo {
    /// Codec identifier (e.g. "AAC", "MP3"), or the raw SoundFormat as string.
    pub codec: String,
    /// Sample rate in Hz (best-effort, from ADTS header or AudioSpecificConfig).
    pub sample_rate: Option<u32>,
    /// Number of channels (best-effort).
    pub channels: Option<u8>,
    /// CRC32 signature of the codec configuration portion.
    pub signature: u32,
}

/// Media format change observed across a discontinuity boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscontinuityChange {
    /// Video codec configuration changed across the discontinuity.
    VideoCodec {
        from: VideoCodecInfo,
        to: VideoCodecInfo,
    },
    /// Audio codec configuration changed across the discontinuity.
    AudioCodec {
        from: AudioCodecInfo,
        to: AudioCodecInfo,
    },
    /// Video resolution changed across the discontinuity.
    Resolution { from: (u32, u32), to: (u32, u32) },
    /// Structural change (program layout, init segment bytes, etc.) across the discontinuity.
    StreamStructure { description: String },
}

impl DiscontinuityChange {
    /// Convert a format-change [`SplitReason`] into a [`DiscontinuityChange`],
    /// returning `None` for non-format split reasons.
    pub fn from_split_reason(reason: SplitReason) -> Option<Self> {
        match reason {
            SplitReason::VideoCodecChange { from, to } => Some(Self::VideoCodec { from, to }),
            SplitReason::AudioCodecChange { from, to } => Some(Self::AudioCodec { from, to }),
            SplitReason::ResolutionChange { from, to } => Some(Self::Resolution { from, to }),
            SplitReason::StreamStructureChange { description } => {
                Some(Self::StreamStructure { description })
            }
            _ => None,
        }
    }
}

impl fmt::Display for DiscontinuityChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VideoCodec { from, to } => {
                write!(f, "video codec change: {} -> {}", from.codec, to.codec)?;
                if let (Some(w), Some(h)) = (from.width, from.height) {
                    write!(f, " (from {w}x{h}")?;
                    if let (Some(w2), Some(h2)) = (to.width, to.height) {
                        write!(f, " to {w2}x{h2}")?;
                    }
                    write!(f, ")")?;
                } else if let (Some(w2), Some(h2)) = (to.width, to.height) {
                    write!(f, " (to {w2}x{h2})")?;
                }
                Ok(())
            }
            Self::AudioCodec { from, to } => {
                write!(f, "audio codec change: {} -> {}", from.codec, to.codec)
            }
            Self::Resolution { from, to } => {
                write!(
                    f,
                    "resolution change: {}x{} -> {}x{}",
                    from.0, from.1, to.0, to.1
                )
            }
            Self::StreamStructure { description } => {
                write!(f, "stream structure change: {description}")
            }
        }
    }
}

/// Diagnostic context attached to a discontinuity when media timestamps jumped
/// or reset, or when stream format parameters changed across the boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscontinuityDetails {
    /// Signed media timestamp jump (`new_start - prev_end`) in milliseconds,
    /// when both sides of the boundary exposed parseable media timestamps.
    pub timestamp_delta_ms: Option<i64>,
    /// Whether post-boundary media timestamps reset near zero after the
    /// preceding segment ended well past zero.
    pub timestamp_reset: bool,
    /// Format/codec/resolution change observed across the discontinuity, if any.
    pub format_change: Option<DiscontinuityChange>,
}

/// Reason why a stream split occurred.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitReason {
    /// User requested rotation; the identifier belongs to one recording attempt.
    Manual { request_id: u64 },
    /// Live stream title changed mid-recording.
    TitleChange { from: String, to: String },
    /// Video codec configuration changed.
    VideoCodecChange {
        /// Previous configuration (before the change).
        from: VideoCodecInfo,
        /// New configuration (after the change).
        to: VideoCodecInfo,
    },
    /// Audio codec configuration changed.
    AudioCodecChange {
        /// Previous configuration (before the change).
        from: AudioCodecInfo,
        /// New configuration (after the change).
        to: AudioCodecInfo,
    },
    /// File size limit reached.
    SizeLimit,
    /// Duration limit reached.
    DurationLimit,
    /// A new FLV header arrived from upstream (stream restart/reconnect).
    HeaderReceived,
    /// Video resolution changed.
    ResolutionChange { from: (u32, u32), to: (u32, u32) },
    /// Stream structural parameter changed (program info, transport stream ID, init segment CRC, etc.).
    StreamStructureChange { description: String },
    /// HLS playlist discontinuity tag encountered.
    Discontinuity,
    /// Discontinuity enriched with observed timeline jump/reset and/or format
    /// change details.
    DiscontinuityWithDetails(Box<DiscontinuityDetails>),
    /// HLS playlist `#EXT-X-ENDLIST` tag encountered — authoritative end of
    /// the live stream. Surfaced as the final `HlsData::EndMarker` so the
    /// engine wrapper can promote the terminal event to
    /// `EngineEndSignal::HlsEndlist`.
    EndOfStream,
}

impl SplitReason {
    /// Stable lowercase identifier for this split reason.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Manual { .. } => "manual",
            Self::TitleChange { .. } => "title_change",
            Self::VideoCodecChange { .. } => "video_codec_change",
            Self::AudioCodecChange { .. } => "audio_codec_change",
            Self::SizeLimit => "size_limit",
            Self::DurationLimit => "duration_limit",
            Self::HeaderReceived => "header_received",
            Self::ResolutionChange { .. } => "resolution_change",
            Self::StreamStructureChange { .. } => "stream_structure_change",
            Self::Discontinuity | Self::DiscontinuityWithDetails(_) => "discontinuity",
            Self::EndOfStream => "end_of_stream",
        }
    }
}

impl fmt::Display for SplitReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Manual { .. } => write!(f, "manual cut"),
            Self::TitleChange { from, to } => write!(f, "title change: {from} -> {to}"),
            Self::VideoCodecChange { from, to } => {
                write!(f, "video codec change: {} -> {}", from.codec, to.codec)?;
                if let (Some(w), Some(h)) = (from.width, from.height) {
                    write!(f, " (from {w}x{h}")?;
                    if let (Some(w2), Some(h2)) = (to.width, to.height) {
                        write!(f, " to {w2}x{h2}")?;
                    }
                    write!(f, ")")?;
                } else if let (Some(w2), Some(h2)) = (to.width, to.height) {
                    write!(f, " (to {w2}x{h2})")?;
                }
                Ok(())
            }
            Self::AudioCodecChange { from, to } => {
                write!(f, "audio codec change: {} -> {}", from.codec, to.codec)
            }
            Self::SizeLimit => write!(f, "size limit"),
            Self::DurationLimit => write!(f, "duration limit"),
            Self::HeaderReceived => write!(f, "header received"),
            Self::ResolutionChange { from, to } => {
                write!(
                    f,
                    "resolution change: {}x{} -> {}x{}",
                    from.0, from.1, to.0, to.1
                )
            }
            Self::StreamStructureChange { description } => {
                write!(f, "stream structure change: {description}")
            }
            Self::Discontinuity => write!(f, "discontinuity"),
            Self::DiscontinuityWithDetails(details) => {
                write!(f, "discontinuity")?;
                let mut has_part = false;
                let mut sep = |f: &mut fmt::Formatter<'_>| {
                    if has_part {
                        write!(f, ", ")
                    } else {
                        has_part = true;
                        write!(f, " (")
                    }
                };
                if let Some(change) = &details.format_change {
                    sep(f)?;
                    write!(f, "{change}")?;
                }
                if details.timestamp_reset {
                    sep(f)?;
                    write!(f, "timestamp reset")?;
                } else if let Some(delta_ms) = details.timestamp_delta_ms {
                    sep(f)?;
                    write!(f, "timestamp jump: {delta_ms:+}ms")?;
                }
                if has_part {
                    write!(f, ")")?;
                }
                Ok(())
            }
            Self::EndOfStream => write!(f, "end of stream"),
        }
    }
}
