//! User-facing settings for danmu statistics aggregation.

use serde::{Deserialize, Serialize};

/// How a session's danmu statistics are aggregated.
///
/// Every field has a default, and `#[serde(default)]` applies per field, so a
/// partial override such as `{"top_talkers": 200}` is valid and inherits the rest.
///
/// The `*_capacity` fields are how many distinct keys are *tracked*; the `top_*`
/// fields are how many are *reported*. They are deliberately separate: capacity
/// governs accuracy, because while fewer distinct keys than capacity have been
/// seen the underlying Space-Saving structures never evict and every count is
/// exact, whereas the reported size only affects payload size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DanmuStatisticsConfig {
    /// Whether to aggregate statistics at all.
    ///
    /// Turning this off still records the danmu XML files; it only stops the
    /// per-session aggregates — which include sender IDs and display names —
    /// from being computed and stored. A session recorded with statistics off has
    /// no statistics row, so the API reports them as unavailable.
    pub enabled: bool,
    /// Talkers and gifters reported per session.
    pub top_talkers: usize,
    /// Normalized catchphrases reported per session. Set to `0` to disable
    /// catchphrase tracking while keeping the rest of the session's statistics.
    pub top_phrases: usize,
    /// Gift names reported per session.
    pub top_gifts: usize,
    /// Distinct senders tracked before approximation begins.
    pub talker_capacity: usize,
    /// Distinct catchphrases tracked before approximation begins.
    pub phrase_capacity: usize,
    /// Distinct gift names tracked before approximation begins.
    pub gift_capacity: usize,
    /// Width of one activity-timeline bucket, in seconds. The aggregator doubles
    /// this for sessions long enough to exceed its point budget.
    pub rate_bucket_secs: u64,
    /// Maximum peak highlights reported per session. Set to `0` to disable
    /// highlight detection.
    pub max_highlights: usize,
}

impl Default for DanmuStatisticsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            top_talkers: 100,
            top_phrases: 30,
            top_gifts: 20,
            talker_capacity: 2048,
            phrase_capacity: 2048,
            gift_capacity: 256,
            rate_bucket_secs: 10,
            max_highlights: 12,
        }
    }
}

impl DanmuStatisticsConfig {
    /// Upper bound on tracking capacity.
    ///
    /// A memory bound, not a throughput one: the aggregator evicts in batches, so
    /// measured throughput is flat across capacities. What capacity does cost is
    /// residency — counter maps per session, each holding this many usernames
    /// and phrases, plus the same again in a resume checkpoint.
    const MAX_CAPACITY: usize = 8192;
    const MIN_CAPACITY: usize = 64;
    /// Upper bound on reported list sizes. Beyond this the payload dominates the
    /// response and no UI presents the entries usefully.
    const MAX_REPORTED: usize = 500;
    /// A bucket wider than an hour makes the activity timeline meaningless.
    const MAX_BUCKET_SECS: u64 = 3600;
    /// Upper bound on reported peak highlights per session.
    const MAX_HIGHLIGHTS: usize = 50;

    /// Clamp user-supplied values into workable ranges.
    ///
    /// Clamps rather than rejects, matching how the other numeric config fields
    /// behave, so an out-of-range value degrades to the nearest usable one
    /// instead of failing a recording.
    pub fn sanitized(mut self) -> Self {
        self.top_talkers = self.top_talkers.clamp(1, Self::MAX_REPORTED);
        // `0` disables catchphrase tracking, while non-zero values stay capped at MAX_REPORTED.
        self.top_phrases = self.top_phrases.min(Self::MAX_REPORTED);
        self.top_gifts = self.top_gifts.clamp(1, Self::MAX_REPORTED);
        self.talker_capacity = self
            .talker_capacity
            .clamp(Self::MIN_CAPACITY, Self::MAX_CAPACITY);
        self.phrase_capacity = self
            .phrase_capacity
            .clamp(Self::MIN_CAPACITY, Self::MAX_CAPACITY);
        self.gift_capacity = self.gift_capacity.clamp(16, Self::MAX_CAPACITY);
        self.rate_bucket_secs = self.rate_bucket_secs.clamp(1, Self::MAX_BUCKET_SECS);
        self.max_highlights = self.max_highlights.min(Self::MAX_HIGHLIGHTS);

        // Reported lists cannot exceed what is tracked, or the tail would be
        // padded with nothing.
        self.top_talkers = self.top_talkers.min(self.talker_capacity);
        self.top_phrases = self.top_phrases.min(self.phrase_capacity);
        self.top_gifts = self.top_gifts.min(self.gift_capacity);

        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitized_clamps_out_of_range_values() {
        let config = DanmuStatisticsConfig {
            top_talkers: 100_000,
            top_phrases: 0,
            top_gifts: 0,
            talker_capacity: 1,
            phrase_capacity: 1,
            rate_bucket_secs: 0,
            max_highlights: 0,
            ..Default::default()
        }
        .sanitized();

        assert_eq!(config.top_talkers, DanmuStatisticsConfig::MIN_CAPACITY);
        assert_eq!(config.top_phrases, 0, "zero disables catchphrase tracking");
        assert_eq!(config.top_gifts, 1);
        assert_eq!(
            config.talker_capacity,
            DanmuStatisticsConfig::MIN_CAPACITY,
            "capacity has a floor so tracking stays useful"
        );
        assert_eq!(config.phrase_capacity, DanmuStatisticsConfig::MIN_CAPACITY);
        assert_eq!(config.rate_bucket_secs, 1);
        assert_eq!(config.max_highlights, 0);

        let capped = DanmuStatisticsConfig {
            top_phrases: 100_000,
            max_highlights: 1_000,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(capped.top_phrases, DanmuStatisticsConfig::MAX_REPORTED);
        assert_eq!(capped.max_highlights, DanmuStatisticsConfig::MAX_HIGHLIGHTS);

        // Legacy JSON containing removed word-frequency keys must still deserialize cleanly.
        let legacy: DanmuStatisticsConfig = serde_json::from_str(
            r#"{"enabled":true,"top_words":50,"word_capacity":1024,"extra_stop_words":["lol"]}"#,
        )
        .expect("legacy JSON config must deserialize");
        assert_eq!(legacy, DanmuStatisticsConfig::default());
    }
}
