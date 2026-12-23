use std::fmt::Display;

/// The type of segment
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentType {
    /// Transport Stream segment
    Ts,
    /// MP4 initialization segment
    M4sInit,
    /// MP4 media segment
    M4sMedia,
    /// End of playlist marker
    EndMarker,
}

impl Display for SegmentType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SegmentType::Ts => write!(f, "ts"),
            SegmentType::M4sInit => write!(f, "m4s"),
            SegmentType::M4sMedia => write!(f, "m4s"),
            SegmentType::EndMarker => write!(f, "end_marker"),
        }
    }
}

/// Options for [`TsSegmentData::analysis`](crate::TsSegmentData::analysis).
#[derive(Debug, Clone, Copy)]
pub struct StreamProfileOptions {
    /// Whether to look for the video resolution, which means scanning the
    /// video payloads for parameter sets.
    pub include_resolution: bool,
}

impl Default for StreamProfileOptions {
    fn default() -> Self {
        Self {
            include_resolution: true,
        }
    }
}
