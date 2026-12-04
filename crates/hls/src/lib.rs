// HLS (HTTP Live Streaming) segment data handling
pub mod mp4;
pub mod playlist;
pub mod profile;
pub mod resolution;
pub mod segment;
pub mod ts;

// Export common types for ease of use
pub use media_types::Resolution;
pub use media_types::split_reason::{DiscontinuityChange, DiscontinuityDetails, SplitReason};
pub use mp4::{M4sData, M4sInitSegmentData, M4sSegmentData};
pub use playlist::{
    AlternativeMedia, AlternativeMediaType, ByteRange, ClosedCaptions, DateRange, ExtTag,
    HdcpLevel, InstreamId, Key, KeyMethod, Map, MasterPlaylist, MediaPlaylist, MediaPlaylistType,
    MediaSegment, Playlist, PlaylistParseError, QuotedOrUnquoted, SessionData, SessionDataField,
    Start, VariantStream, is_master_playlist, parse_master_playlist, parse_media_playlist,
    parse_playlist,
};
pub use profile::{SegmentType, StreamProfile, StreamProfileOptions};
pub use segment::HlsData;
pub use ts::{ProgramInfo, StreamEntry, TsAnalysis, TsSegmentData, TsStreamInfo};
