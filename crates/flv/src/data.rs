use bytes::Bytes;
pub use media_types::split_reason::SplitReason;

use crate::{header::FlvHeader, tag::FlvTag};

#[derive(Debug, Clone, PartialEq)]
pub enum FlvData {
    Header(FlvHeader),
    Tag(FlvTag),
    /// Explicit split marker emitted before a re-injected header.
    Split(SplitReason),
    EndOfSequence(Bytes),
}

impl FlvData {
    pub fn size(&self) -> usize {
        match self {
            FlvData::Header(_) => 9 + 4,
            FlvData::Tag(tag) => tag.size() + 4,
            FlvData::Split(_) => 0,
            FlvData::EndOfSequence(data) => data.len() + 4,
        }
    }

    pub fn is_header(&self) -> bool {
        matches!(self, FlvData::Header(_))
    }

    pub fn is_split(&self) -> bool {
        matches!(self, FlvData::Split(_))
    }

    // Helper for easier comparison in tests, ignoring data potentially
}
