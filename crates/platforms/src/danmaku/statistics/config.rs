//! Configuration for danmaku statistics aggregation.

use serde::{Deserialize, Serialize};

/// Tuning for [`super::StatisticsAggregator`].
///
/// The `*_capacity` fields are how many distinct keys are *tracked*; the
/// `top_*` fields are how many are *reported*. They are separate because the
/// tracking capacity governs accuracy — while fewer distinct keys than capacity
/// have been seen, Space-Saving never evicts and every count is exact — whereas
/// the reported size only affects payload size. Deriving one from the other
/// silently changes the accuracy regime when a caller asks for a longer list.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatisticsConfig {
    /// Talkers and gifters returned by snapshots.
    pub top_talkers: usize,
    /// Normalized catchphrases returned by snapshots. Set to `0` to disable
    /// catchphrase frequency tracking.
    pub top_phrases: usize,
    /// Gift names returned by snapshots.
    pub top_gifts: usize,
    /// Distinct senders tracked before Space-Saving eviction begins.
    pub talker_capacity: usize,
    /// Distinct phrases tracked before Space-Saving eviction begins.
    pub phrase_capacity: usize,
    /// Distinct gift names tracked before eviction begins.
    pub gift_capacity: usize,
    /// Initial width of one rate-timeseries bucket.
    pub rate_bucket_secs: u64,
    /// Maximum peak highlights returned by snapshots. Set to `0` to disable
    /// highlight detection.
    pub max_highlights: usize,
}

impl Default for StatisticsConfig {
    fn default() -> Self {
        Self {
            top_talkers: 100,
            top_phrases: 30,
            top_gifts: 20,
            // Generous enough that ordinary rooms never evict, so their counts
            // are exact rather than Space-Saving approximations.
            talker_capacity: 2048,
            phrase_capacity: 2048,
            gift_capacity: 256,
            rate_bucket_secs: 10,
            max_highlights: 12,
        }
    }
}
