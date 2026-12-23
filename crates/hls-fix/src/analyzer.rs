//! # HLS Analyzer Module
//!
//! This module provides functionality for analyzing HLS (HTTP Live Streaming) segments
//! and collecting statistics about the content.
//!
//! ## Key Features:
//!
//! - Analyzes different segment types (TS, fMP4 init, fMP4 media)
//! - Tracks content metadata (codecs, bitrates, resolutions)
//! - Collects statistics on segments (counts, durations, sizes)
//!
//! ## License
//!
//! MIT License
//!
//! ## Authors
//!
//! - hua0512
//!

use hls::{HlsData, M4sData, SegmentType};
use mp4::fragment::{
    Av1ValidationOptions, extract_av1_track_ids_from_init,
    validate_av1_media_segment_with_track_ids_and_options,
};
use std::fmt;
use tracing::{debug, info};

// Stats structure to hold all the metrics
#[derive(Debug, Clone)]
pub struct HlsStats {
    // General stats
    pub total_size: u64,
    pub total_duration: f32,
    pub has_ts_segments: bool,
    pub has_mp4_segments: bool,

    // Segment counts
    pub ts_segment_count: u32,
    pub mp4_init_segment_count: u32,
    pub mp4_media_segment_count: u32,
    pub total_segment_count: u32,

    // Sizes by segment type
    pub ts_segments_size: u64,
    pub mp4_init_segments_size: u64,
    pub mp4_media_segments_size: u64,

    // Duration tracking
    pub ts_segments_duration: f32,
    pub mp4_segments_duration: f32,

    // Last segment info
    pub last_segment_type: Option<SegmentType>,
    pub last_segment_size: u64,
    pub last_segment_duration: f32,
}

impl Default for HlsStats {
    fn default() -> Self {
        Self {
            total_size: 0,
            total_duration: 0.0,
            has_ts_segments: false,
            has_mp4_segments: false,
            ts_segment_count: 0,
            mp4_init_segment_count: 0,
            mp4_media_segment_count: 0,
            total_segment_count: 0,
            ts_segments_size: 0,
            mp4_init_segments_size: 0,
            mp4_media_segments_size: 0,
            ts_segments_duration: 0.0,
            mp4_segments_duration: 0.0,
            last_segment_type: None,
            last_segment_size: 0,
            last_segment_duration: 0.0,
        }
    }
}

impl HlsStats {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Calculate overall average bitrate in kbps
    pub fn calculate_overall_bitrate(&self) -> f32 {
        if self.total_duration <= 0.0 {
            return 0.0;
        }

        // Convert bytes to bits and duration to seconds
        let bits = (self.total_size * 8) as f32;
        let kbits = bits / 1000.0;

        // Return kbps
        kbits / self.total_duration
    }

    /// Calculate TS segments bitrate in kbps
    pub fn calculate_ts_bitrate(&self) -> f32 {
        if self.ts_segments_duration <= 0.0 {
            return 0.0;
        }

        // Convert bytes to bits and duration to seconds
        let bits = (self.ts_segments_size * 8) as f32;
        let kbits = bits / 1000.0;

        // Return kbps
        kbits / self.ts_segments_duration
    }

    /// Calculate MP4 segments bitrate in kbps (excluding init segments)
    pub fn calculate_mp4_bitrate(&self) -> f32 {
        if self.mp4_segments_duration <= 0.0 {
            return 0.0;
        }

        // Convert bytes to bits and duration to seconds
        let bits = (self.mp4_media_segments_size * 8) as f32;
        let kbits = bits / 1000.0;

        // Return kbps
        kbits / self.mp4_segments_duration
    }
}

impl fmt::Display for HlsStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "HLS Stream Statistics:")?;
        writeln!(f, "  Total size: {} bytes", self.total_size)?;
        writeln!(f, "  Total duration: {:.2}s", self.total_duration)?;
        writeln!(
            f,
            "  Overall bitrate: {:.2} kbps",
            self.calculate_overall_bitrate()
        )?;

        writeln!(f, "  Segments:")?;
        writeln!(f, "    Total segments: {}", self.total_segment_count)?;

        if self.has_ts_segments {
            writeln!(f, "    TS segments: {}", self.ts_segment_count)?;
            writeln!(f, "    TS segments size: {} bytes", self.ts_segments_size)?;
            writeln!(
                f,
                "    TS segments duration: {:.2}s",
                self.ts_segments_duration
            )?;
            writeln!(f, "    TS bitrate: {:.2} kbps", self.calculate_ts_bitrate())?;
        }

        if self.has_mp4_segments {
            writeln!(f, "    MP4 segments: {}", self.mp4_media_segment_count)?;
            writeln!(f, "    MP4 init segments: {}", self.mp4_init_segment_count)?;
            writeln!(
                f,
                "    MP4 segments size: {} bytes",
                self.mp4_media_segments_size
            )?;
            writeln!(
                f,
                "    MP4 init segments size: {} bytes",
                self.mp4_init_segments_size
            )?;
            writeln!(
                f,
                "    MP4 segments duration: {:.2}s",
                self.mp4_segments_duration
            )?;
            writeln!(
                f,
                "    MP4 bitrate: {:.2} kbps",
                self.calculate_mp4_bitrate()
            )?;
        }

        // Last segment info
        if let Some(segment_type) = &self.last_segment_type {
            writeln!(f, "  Last segment:")?;
            writeln!(f, "    Type: {segment_type:?}")?;
            writeln!(f, "    Size: {} bytes", self.last_segment_size)?;
            if self.last_segment_duration > 0.0 {
                writeln!(f, "    Duration: {:.2}s", self.last_segment_duration)?;
            }
        }

        Ok(())
    }
}

/// HLS analyzer for collecting segment statistics
#[derive(Default)]
pub struct HlsAnalyzer {
    pub stats: HlsStats,
    last_mp4_av1_track_ids: Option<Vec<u32>>,
}

impl HlsAnalyzer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.stats.reset();
        self.last_mp4_av1_track_ids = None;
    }

    /// Analyze a segment and update statistics
    pub fn analyze_segment(&mut self, segment: &HlsData) -> Result<(), String> {
        match segment {
            HlsData::TsData(ts_data) => {
                self.stats.has_ts_segments = true;
                self.stats.ts_segment_count += 1;

                let segment_size = ts_data.data().len() as u64;
                self.stats.ts_segments_size += segment_size;
                self.stats.total_size += segment_size;

                let duration = ts_data.segment.duration;
                self.stats.ts_segments_duration += duration;
                self.stats.total_duration += duration;

                // Update last segment info
                self.stats.last_segment_type = Some(SegmentType::Ts);
                self.stats.last_segment_size = segment_size;
                self.stats.last_segment_duration = duration;
            }
            HlsData::M4sData(M4sData::InitSegment(init_segment)) => {
                self.stats.has_mp4_segments = true;
                self.stats.mp4_init_segment_count += 1;

                let mut track_ids = extract_av1_track_ids_from_init(&init_segment.data);
                track_ids.sort_unstable();
                track_ids.dedup();
                self.last_mp4_av1_track_ids = Some(track_ids);

                let segment_size = init_segment.data.len() as u64;
                self.stats.mp4_init_segments_size += segment_size;
                self.stats.total_size += segment_size;

                // Update last segment info
                self.stats.last_segment_type = Some(SegmentType::M4sInit);
                self.stats.last_segment_size = segment_size;
                self.stats.last_segment_duration = 0.0; // Init segments don't have duration
            }
            HlsData::M4sData(M4sData::Segment(media_segment)) => {
                if let Some(track_ids) = &self.last_mp4_av1_track_ids {
                    // Reject the OBU types AV1-in-ISOBMFF says SHOULD NOT
                    // appear in samples; reserved types are let through.
                    let options = Av1ValidationOptions {
                        enforce_should_not_obus: true,
                        enforce_reserved_obus: false,
                    };

                    let validation = validate_av1_media_segment_with_track_ids_and_options(
                        &media_segment.data,
                        track_ids,
                        options,
                    )
                    .map_err(|e| format!("AV1 fMP4 media-segment validation failed: {e}"))?;

                    if validation.checked_samples > 0 {
                        debug!(
                            checked_tracks = validation.checked_tracks,
                            checked_samples = validation.checked_samples,
                            "Validated AV1 fMP4 media samples"
                        );
                    }
                }

                self.stats.has_mp4_segments = true;
                self.stats.mp4_media_segment_count += 1;

                let segment_size = media_segment.data.len() as u64;
                self.stats.mp4_media_segments_size += segment_size;
                self.stats.total_size += segment_size;

                let duration = media_segment.segment.duration;
                self.stats.mp4_segments_duration += duration;
                self.stats.total_duration += duration;

                // Update last segment info
                self.stats.last_segment_type = Some(SegmentType::M4sMedia);
                self.stats.last_segment_size = segment_size;
                self.stats.last_segment_duration = duration;
            }
            HlsData::EndMarker(_) => {
                debug!("End marker received, no analysis needed");
            }
        }

        self.stats.total_segment_count = self.stats.ts_segment_count
            + self.stats.mp4_init_segment_count
            + self.stats.mp4_media_segment_count;

        Ok(())
    }

    /// Build final stats after analyzing all segments
    pub fn build_stats(&mut self) -> Result<HlsStats, String> {
        info!(
            "HLS analysis complete: {} segments, {:.2}s total duration",
            self.stats.total_segment_count, self.stats.total_duration
        );

        Ok(self.stats.clone())
    }
}
