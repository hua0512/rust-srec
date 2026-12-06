use hls::HlsData;
use std::time::Duration;

pub use crate::segment_engine::assembler::GapSkipReason;

#[doc(hidden)]
#[derive(Debug, Clone)]
pub enum HlsStreamEvent {
    Data(Box<HlsData>),
    PlaylistRefreshed {
        media_sequence_base: u64,
        target_duration: f64,
    },
    DiscontinuityTagEncountered {
        // Contextual info, e.g., sequence number before/after
        // For example, if associated with a specific hls::MediaSegment.
        // media_segment_uri: String,
    },
    /// `#EXT-X-ENDLIST` tag observed on the media playlist. Emitted by the
    /// playlist engine before the monitor task exits, so downstream consumers
    /// can distinguish an authoritative end-of-stream from a cancel or error
    /// exit. Followed by [`Self::StreamEnded`] once the segment pipeline drains.
    EndlistEncountered,
    StreamEnded,
    /// A segment timed out and was skipped.
    SegmentTimeout {
        /// The sequence number of the segment that timed out
        sequence_number: u64,
        /// How long we waited before timing out
        waited_duration: Duration,
    },
    /// Gap was skipped due to strategy threshold.
    GapSkipped {
        /// The sequence number we were waiting for
        from_sequence: u64,
        /// The sequence number we skipped to
        to_sequence: u64,
        /// The reason the gap was skipped
        reason: GapSkipReason,
    },
}
