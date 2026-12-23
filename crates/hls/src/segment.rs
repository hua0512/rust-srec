use bytes::Bytes;
use media_types::split_reason::SplitReason;

use crate::mp4::{M4sData, M4sInitSegmentData, M4sSegmentData};
use crate::playlist::MediaSegment;
use crate::profile::{SegmentType, StreamProfileOptions};
use crate::ts::TsSegmentData;

/// Main HLS data type representing various segment types
#[derive(Debug, Clone)]
pub enum HlsData {
    TsData(TsSegmentData),
    M4sData(M4sData),
    EndMarker(Option<SplitReason>),
}

impl HlsData {
    /// Create a new TS segment
    #[inline]
    pub fn ts(segment: MediaSegment, data: Bytes) -> Self {
        HlsData::TsData(TsSegmentData::new(segment, data))
    }

    /// Create a new MP4 initialization segment
    #[inline]
    pub fn mp4_init(segment: MediaSegment, data: Bytes) -> Self {
        HlsData::M4sData(M4sData::InitSegment(M4sInitSegmentData { segment, data }))
    }

    /// Create a new MP4 media segment
    #[inline]
    pub fn mp4_segment(segment: MediaSegment, data: Bytes) -> Self {
        HlsData::M4sData(M4sData::Segment(M4sSegmentData { segment, data }))
    }

    /// Create an end of playlist marker
    #[inline]
    pub fn end_marker() -> Self {
        HlsData::EndMarker(None)
    }

    /// Create an end of playlist marker with a split reason
    #[inline]
    pub fn end_marker_with_reason(reason: SplitReason) -> Self {
        HlsData::EndMarker(Some(reason))
    }

    /// Get the segment type
    #[inline]
    pub fn segment_type(&self) -> SegmentType {
        match self {
            HlsData::TsData(_) => SegmentType::Ts,
            HlsData::M4sData(m4s) => m4s.segment_type(),
            HlsData::EndMarker(_) => SegmentType::EndMarker,
        }
    }

    /// Get the segment data if available
    #[inline]
    pub fn data(&self) -> Option<&Bytes> {
        match self {
            HlsData::TsData(ts) => Some(ts.data()),
            HlsData::M4sData(m4s) => Some(m4s.data()),
            HlsData::EndMarker(_) => None,
        }
    }

    /// Get the media segment information if available
    #[inline]
    pub fn media_segment(&self) -> Option<&MediaSegment> {
        match self {
            HlsData::TsData(ts) => Some(&ts.segment),
            HlsData::M4sData(m4s) => m4s.media_segment(),
            HlsData::EndMarker(_) => None,
        }
    }

    /// Check if this is a TS segment
    #[inline]
    pub fn is_ts(&self) -> bool {
        matches!(self, HlsData::TsData(_))
    }

    /// Check if this is an MP4 initialization segment
    #[inline]
    pub fn is_mp4_init(&self) -> bool {
        matches!(self, HlsData::M4sData(M4sData::InitSegment(_)))
    }

    /// Check if this is an MP4 media segment
    #[inline]
    pub fn is_mp4_media(&self) -> bool {
        matches!(self, HlsData::M4sData(M4sData::Segment(_)))
    }

    /// Check if this is an end of playlist marker
    #[inline]
    pub fn is_end_marker(&self) -> bool {
        matches!(self, HlsData::EndMarker(_))
    }

    /// Get the size of the segment data in bytes, or 0 for end markers
    #[inline]
    pub fn size(&self) -> usize {
        match self {
            HlsData::TsData(ts) => ts.data().len(),
            HlsData::M4sData(m4s) => m4s.data().len(),
            HlsData::EndMarker(_) => 0,
        }
    }

    /// Check if this segment contains a keyframe
    /// For TS: checks for Adaptation Field random access indicator across all packets
    /// For MP4: checks for moof box at the beginning for media segments
    #[inline]
    pub fn has_keyframe(&self) -> bool {
        match self {
            HlsData::TsData(ts) => ts
                .analysis(StreamProfileOptions {
                    include_resolution: false,
                })
                .is_ok_and(|analysis| analysis.has_random_access),
            HlsData::M4sData(M4sData::Segment(seg)) => {
                let bytes = seg.data.as_ref();
                if bytes.len() >= 8 {
                    return &bytes[4..8] == b"moof";
                }
                false
            }
            _ => false,
        }
    }

    /// Check if this segment is a discontinuity
    pub fn is_discontinuity(&self) -> bool {
        match self {
            HlsData::TsData(ts) => ts.segment.discontinuity,
            HlsData::M4sData(M4sData::InitSegment(init)) => init.segment.discontinuity,
            HlsData::M4sData(M4sData::Segment(seg)) => seg.segment.discontinuity,
            HlsData::EndMarker(_) => false,
        }
    }

    /// Check if this is an initialization segment
    #[inline]
    pub fn is_init_segment(&self) -> bool {
        matches!(self, HlsData::M4sData(M4sData::InitSegment(_)))
    }
}

impl AsRef<[u8]> for HlsData {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        match self {
            HlsData::TsData(ts) => ts.data().as_ref(),
            HlsData::M4sData(m4s) => m4s.data().as_ref(),
            HlsData::EndMarker(_) => &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_media_segment() -> MediaSegment {
        MediaSegment {
            uri: "test.ts".to_string(),
            duration: 6.0,
            ..Default::default()
        }
    }

    fn make_ts_packet_with_rai(rai: bool) -> Vec<u8> {
        let mut packet = vec![0xFFu8; 188];
        packet[0] = 0x47;
        packet[1] = 0x00;
        packet[2] = 0x00;
        packet[3] = 0x20;
        packet[4] = 1;
        packet[5] = if rai { 0x40 } else { 0x00 };
        packet
    }

    #[test]
    fn test_hlsdata_has_keyframe_detects_rai_across_ts_layouts() {
        let ts_packet = make_ts_packet_with_rai(true);

        let ts_188 = HlsData::ts(make_media_segment(), Bytes::from(ts_packet.clone()));
        assert!(ts_188.has_keyframe());

        let mut m2ts_192 = vec![0u8; 4];
        m2ts_192.extend_from_slice(&ts_packet);
        let ts_192 = HlsData::ts(make_media_segment(), Bytes::from(m2ts_192));
        assert!(ts_192.has_keyframe());

        let mut ts_204 = ts_packet;
        ts_204.extend_from_slice(&[0xAA; 16]);
        let ts_204_data = HlsData::ts(make_media_segment(), Bytes::from(ts_204));
        assert!(ts_204_data.has_keyframe());
    }

    #[test]
    fn test_hlsdata_has_keyframe_returns_false_without_rai_across_ts_layouts() {
        let ts_packet = make_ts_packet_with_rai(false);

        let ts_188 = HlsData::ts(make_media_segment(), Bytes::from(ts_packet.clone()));
        assert!(!ts_188.has_keyframe());

        let mut m2ts_192 = vec![0u8; 4];
        m2ts_192.extend_from_slice(&ts_packet);
        let ts_192 = HlsData::ts(make_media_segment(), Bytes::from(m2ts_192));
        assert!(!ts_192.has_keyframe());

        let mut ts_204 = ts_packet;
        ts_204.extend_from_slice(&[0xAA; 16]);
        let ts_204_data = HlsData::ts(make_media_segment(), Bytes::from(ts_204));
        assert!(!ts_204_data.has_keyframe());
    }
}
