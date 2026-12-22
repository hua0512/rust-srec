//! Danmu statistics calculation.
//!
//! Provides statistics aggregation for danmu messages during a session.

mod config;
mod highlights;
mod phrase;

use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

pub use config::StatisticsConfig;
pub use highlights::{DanmuHighlight, HighlightKind, HighlightPhrase, PhraseCount};

use super::gift_value::GiftValue;
use super::message::{DanmuMessage, DanmuType};
use highlights::{HighlightTracker, PhraseWindowDedup};
use phrase::normalize_phrase;

/// Statistics for a danmu collection session.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DanmuStatistics {
    /// Total number of danmu messages received
    pub total_count: u64,
    /// Number of chat messages
    pub chat_count: u64,
    /// Number of gift messages
    pub gift_count: u64,
    /// Approximate number of distinct senders (HyperLogLog estimate, ~1.6%
    /// standard error; see `HyperLogLog`)
    pub unique_talkers: u64,
    /// Most active senders, highest count first
    pub top_talkers: Vec<TopTalker>,
    /// Top gift senders, those who spent the most first, then those who sent the
    /// most (`message_count` holds total gift items, not messages)
    pub top_gifters: Vec<TopTalker>,
    /// Most-sent gifts by name (total items across the session)
    pub top_gifts: Vec<GiftCount>,
    /// Most frequent normalized short catchphrases, highest count first
    pub top_phrases: Vec<PhraseCount>,
    /// Detected chat and gift activity peaks, ordered chronologically
    pub highlights: Vec<DanmuHighlight>,
    /// Danmu rate timeseries (timestamp -> count)
    pub rate_timeseries: Vec<RateDataPoint>,
    /// Session start time
    pub start_time: Option<Timestamp>,
    /// Session end time
    pub end_time: Option<Timestamp>,
    /// Duration in seconds
    pub duration_secs: u64,
    /// Width of one `rate_timeseries` bucket.
    ///
    /// Not fixed for the session: `StatisticsAggregator::coarsen_rate_data`
    /// doubles it whenever the point count would exceed its bound, so consumers
    /// must read this rather than assume the configured value.
    #[serde(default)]
    pub bucket_duration_secs: u64,
}

/// A top talker entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopTalker {
    pub user_id: String,
    pub username: String,
    pub message_count: u64,
    /// Space-Saving overestimate bound: the true count is at least
    /// `message_count - error`. Zero means the count is exact.
    #[serde(default)]
    pub error: u64,
    /// What a gift sender paid in total. `None` when all the gifts were free or
    /// had no known price. If `error` is not zero, gifts sent before the sender
    /// was last dropped from tracking are missing from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spent: Option<GiftValue>,
}

/// A gift tally entry (gift name -> total items sent).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GiftCount {
    pub name: String,
    pub count: u64,
}

/// A rate timeseries data point.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RateDataPoint {
    pub timestamp: Timestamp,
    pub count: u64,
}

/// Fixed-size HyperLogLog for estimating distinct senders.
///
/// 2^12 registers (4 KiB) give a standard error of ~1.6%, which is plenty for
/// an engagement metric; the alternative (an exact `HashSet<String>`) grows
/// unbounded in high-churn rooms, which the heavy-hitter structures in this
/// module deliberately avoid.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct HyperLogLog {
    registers: Vec<u8>,
}

impl HyperLogLog {
    /// log2 of the register count.
    const P: u32 = 12;

    fn new() -> Self {
        Self {
            registers: vec![0; 1 << Self::P],
        }
    }

    fn insert(&mut self, value: &str) {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        value.hash(&mut hasher);
        let hash = hasher.finish();
        // High P bits pick the register; the rank is the position of the
        // first set bit in the remaining bits.
        let index = (hash >> (64 - Self::P)) as usize;
        let rest = hash << Self::P;
        let rank = (rest.leading_zeros() + 1).min(64 - Self::P + 1) as u8;
        if rank > self.registers[index] {
            self.registers[index] = rank;
        }
    }

    fn estimate(&self) -> u64 {
        let m = self.registers.len() as f64;
        let sum: f64 = self.registers.iter().map(|&r| (-(r as f64)).exp2()).sum();
        let alpha = 0.7213 / (1.0 + 1.079 / m);
        let raw = alpha * m * m / sum;

        // Linear-counting correction for small cardinalities.
        if raw <= 2.5 * m {
            let zeros = self.registers.iter().filter(|&&r| r == 0).count();
            if zeros > 0 {
                return (m * (m / zeros as f64).ln()).round() as u64;
            }
        }
        raw.round() as u64
    }
}

/// Bounded gift-name tally (Space-Saving eviction).
///
/// Platform gift catalogs are small (hundreds of names at most), so the
/// capacity is rarely hit; the eviction path only guards against a
/// misbehaving provider flooding unique names.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct BoundedTally {
    capacity: usize,
    counts: HashMap<String, u64>,
}

impl BoundedTally {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            counts: HashMap::new(),
        }
    }

    fn add(&mut self, key: &str, n: u64) {
        if let Some(count) = self.counts.get_mut(key) {
            *count = count.saturating_add(n);
            return;
        }
        if self.counts.len() < self.capacity {
            self.counts.insert(key.to_string(), n);
            return;
        }
        let min_entry = self
            .counts
            .iter()
            .min_by_key(|(_, count)| **count)
            .map(|(key, count)| (key.clone(), *count));
        if let Some((min_key, min_count)) = min_entry {
            self.counts.remove(&min_key);
            self.counts
                .insert(key.to_string(), min_count.saturating_add(n));
        }
    }

    /// Drop all but the `capacity` highest entries, for a checkpoint restored
    /// under a smaller configured capacity.
    fn shrink_to_capacity(&mut self, capacity: usize) {
        self.capacity = capacity.max(1);
        if self.counts.len() <= self.capacity {
            return;
        }
        let mut entries: Vec<_> = std::mem::take(&mut self.counts).into_iter().collect();
        entries.sort_by(|(ak, a), (bk, b)| b.cmp(a).then_with(|| ak.cmp(bk)));
        entries.truncate(self.capacity);
        self.counts = entries.into_iter().collect();
    }

    fn top_n(&self, n: usize) -> Vec<GiftCount> {
        let mut entries: Vec<_> = self.counts.iter().collect();
        entries.sort_by(|(ak, a), (bk, b)| b.cmp(a).then_with(|| ak.cmp(bk)));
        entries.truncate(n);
        entries
            .into_iter()
            .map(|(name, count)| GiftCount {
                name: name.clone(),
                count: *count,
            })
            .collect()
    }
}

/// Counters evicted per pass, as a fraction of capacity.
///
/// Space-Saving needs the lowest counter to admit a new key, and finding it is a
/// linear scan. Evicting a batch amortizes that scan over the admissions the freed
/// slots absorb, which turns an O(capacity) cost per admission into
/// O(capacity / batch). The trade is that a batch also discards counters that only
/// one admission needed room for.
const EVICTION_BATCH_DIVISOR: usize = 20;

/// The count a newly admitted key inherits after `evict_batch`, and the number of
/// evictions the batch made room for.
///
/// Space-Saving's invariant is that the lowest tracked count upper-bounds the true
/// frequency of anything untracked. `floor` is the *highest* count in the evicted
/// batch, so it is at least that lower bound: admitting with `count = floor + n`
/// keeps `count` an upper bound on the truth, and recording `error = floor` keeps
/// `count - error` a lower bound. A batch only makes the estimate looser, never
/// wrong, and `error` reports by how much.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
struct AdmissionFloor {
    floor: u64,
}

/// Select the `batch` lowest-ranked keys, returning them with the highest rank
/// among them.
///
/// `select_nth_unstable_by_key` partitions in O(n) rather than sorting, and only
/// the chosen keys are cloned.
fn lowest_keys<C, R: Ord + Copy>(
    counters: &HashMap<String, C>,
    batch: usize,
    rank_of: impl Fn(&C) -> R,
) -> (Vec<String>, R) {
    let batch = batch.clamp(1, counters.len());
    let mut entries: Vec<(R, &str)> = counters
        .iter()
        .map(|(key, counter)| (rank_of(counter), key.as_str()))
        .collect();

    // Everything before `nth` is <= `nth`, so `nth` has the highest rank in the
    // selected batch.
    let (lowest, nth, _) = entries.select_nth_unstable_by_key(batch - 1, |&(rank, _)| rank);
    let highest = nth.0;
    let doomed = lowest
        .iter()
        .chain(std::iter::once(&*nth))
        .map(|&(_, key)| key.to_string())
        .collect();
    (doomed, highest)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TalkerCounter {
    username: String,
    count: u64,
    error: u64,
    /// Money spent on gifts. Unlike `count` it starts at nothing after an
    /// eviction: the evicted counters are those that spent the least, so what is
    /// lost is small, and nobody is credited with money they did not spend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spent: Option<GiftValue>,
}

impl TalkerCounter {
    fn add(&mut self, n: u64, spent: Option<GiftValue>) {
        self.count = self.count.saturating_add(n);
        self.spent = match (self.spent, spent) {
            // A room sells gifts for one kind of coin.
            (Some(total), Some(more)) => Some(GiftValue {
                coins: total.coins.saturating_add(more.coins),
                ..total
            }),
            (total, more) => total.or(more),
        };
    }

    /// What decides the order of a ranking and who is evicted first: money, then
    /// the count. Chatters spend nothing, so only the count matters for them.
    fn rank(&self) -> (u64, u64) {
        (self.spent.map_or(0, GiftValue::milli_yuan), self.count)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TalkerHeavyHitters {
    capacity: usize,
    counters: HashMap<String, TalkerCounter>,
    /// Absent on checkpoints written before batch eviction; zero is the safe
    /// starting bound.
    #[serde(default)]
    admission: AdmissionFloor,
}

impl TalkerHeavyHitters {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            counters: HashMap::new(),
            admission: AdmissionFloor::default(),
        }
    }

    fn increment(&mut self, user_id: &str, username: &str) {
        self.increment_by(user_id, username, 1, None);
    }

    fn increment_by(&mut self, user_id: &str, username: &str, n: u64, spent: Option<GiftValue>) {
        if let Some(counter) = self.counters.get_mut(user_id) {
            counter.add(n, spent);
            if counter.username != username {
                counter.username = username.to_string();
            }
            return;
        }

        if self.counters.len() >= self.capacity {
            self.evict_batch();
        }
        let floor = self.admission.floor;
        self.counters.insert(
            user_id.to_string(),
            TalkerCounter {
                username: username.to_string(),
                count: floor.saturating_add(n),
                error: floor,
                spent,
            },
        );
    }

    /// Free a batch of slots and raise the admission floor accordingly.
    fn evict_batch(&mut self) {
        let batch = (self.capacity / EVICTION_BATCH_DIVISOR).max(1);
        let (doomed, _) = lowest_keys(&self.counters, batch, TalkerCounter::rank);
        for key in doomed {
            if let Some(counter) = self.counters.remove(&key) {
                // Somebody who spent little may have sent many gifts, so the
                // highest rank in the batch need not have its highest count.
                self.admission.floor = self.admission.floor.max(counter.count);
            }
        }
    }

    /// Highest rank first, ties by user id.
    fn compare_entries(a: (&str, &TalkerCounter), b: (&str, &TalkerCounter)) -> Ordering {
        b.1.rank()
            .cmp(&a.1.rank())
            .then_with(|| a.0.cmp(b.0))
            .then_with(|| a.1.error.cmp(&b.1.error))
    }

    /// Drop all but the `capacity` highest counters, for a checkpoint restored
    /// under a smaller configured capacity.
    fn shrink_to_capacity(&mut self, capacity: usize) {
        self.capacity = capacity.max(1);
        if self.counters.len() <= self.capacity {
            return;
        }
        let mut entries: Vec<_> = std::mem::take(&mut self.counters).into_iter().collect();
        entries.sort_by(|(aid, a), (bid, b)| Self::compare_entries((aid, a), (bid, b)));
        entries.truncate(self.capacity);
        self.counters = entries.into_iter().collect();
    }

    fn top_n(&self, n: usize) -> Vec<TopTalker> {
        if n == 0 || self.counters.is_empty() {
            return Vec::new();
        }

        let mut entries: Vec<_> = self.counters.iter().collect();
        entries.sort_by(|(aid, a), (bid, b)| Self::compare_entries((aid, a), (bid, b)));
        entries.truncate(n);
        entries
            .into_iter()
            .map(|(user_id, counter)| TopTalker {
                user_id: user_id.clone(),
                username: counter.username.clone(),
                message_count: counter.count,
                error: counter.error,
                spent: counter.spent,
            })
            .collect()
    }

    fn into_top_n(self, n: usize) -> Vec<TopTalker> {
        if n == 0 || self.counters.is_empty() {
            return Vec::new();
        }

        let mut entries: Vec<_> = self.counters.into_iter().collect();
        entries.sort_by(|(aid, a), (bid, b)| Self::compare_entries((aid, a), (bid, b)));
        entries.truncate(n);
        entries
            .into_iter()
            .map(|(user_id, counter)| TopTalker {
                user_id,
                username: counter.username,
                message_count: counter.count,
                error: counter.error,
                spent: counter.spent,
            })
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PhraseCounter {
    /// Preserved display form when it differs from the map key (omitted when identical).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    display: Option<String>,
    count: u64,
    error: u64,
}

/// Bounded normalized catchphrase tally (Space-Saving eviction).
///
/// `PhraseCounter::error` is the overestimate an evicted-and-readmitted phrase may
/// carry, bounded by `total_increments / capacity`; `count - error` is a lower
/// bound on the true frequency. Snapshots report both so consumers can tell an
/// exact count from an approximate one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PhraseHeavyHitters {
    capacity: usize,
    counters: HashMap<String, PhraseCounter>,
    #[serde(default)]
    admission: AdmissionFloor,
}

impl PhraseHeavyHitters {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            counters: HashMap::new(),
            admission: AdmissionFloor::default(),
        }
    }

    fn increment(&mut self, key: &str, display: &str) {
        if let Some(counter) = self.counters.get_mut(key) {
            counter.count = counter.count.saturating_add(1);
            return;
        }

        if self.counters.len() < self.capacity {
            let floor = self.admission.floor;
            let stored_display = (display != key).then(|| display.to_string());
            self.counters.insert(
                key.to_string(),
                PhraseCounter {
                    display: stored_display,
                    count: floor.saturating_add(1),
                    error: floor,
                },
            );
            return;
        }

        self.evict_batch();
        let floor = self.admission.floor;
        let stored_display = (display != key).then(|| display.to_string());
        self.counters.insert(
            key.to_string(),
            PhraseCounter {
                display: stored_display,
                count: floor.saturating_add(1),
                error: floor,
            },
        );
    }

    pub(super) fn count_of(&self, key: &str) -> u64 {
        self.counters.get(key).map_or(0, |counter| counter.count)
    }

    /// Free a batch of slots and raise the admission floor accordingly.
    fn evict_batch(&mut self) {
        let batch = (self.capacity / EVICTION_BATCH_DIVISOR).max(1);
        let (doomed, floor) = lowest_keys(&self.counters, batch, |counter| counter.count);
        for key in doomed {
            self.counters.remove(&key);
        }
        self.admission.floor = self.admission.floor.max(floor);
    }

    fn display_text<'a>(key: &'a str, counter: &'a PhraseCounter) -> &'a str {
        counter.display.as_deref().unwrap_or(key)
    }

    fn compare_entries(a: (&str, &PhraseCounter), b: (&str, &PhraseCounter)) -> Ordering {
        b.1.count
            .cmp(&a.1.count)
            .then_with(|| Self::display_text(a.0, a.1).cmp(Self::display_text(b.0, b.1)))
            .then_with(|| a.1.error.cmp(&b.1.error))
    }

    /// Drop all but the `capacity` highest counters, for a checkpoint restored
    /// under a smaller configured capacity.
    fn shrink_to_capacity(&mut self, capacity: usize) {
        self.capacity = capacity.max(1);
        if self.counters.len() <= self.capacity {
            return;
        }
        let mut entries: Vec<_> = std::mem::take(&mut self.counters).into_iter().collect();
        entries.sort_by(|(ak, a), (bk, b)| Self::compare_entries((ak, a), (bk, b)));
        entries.truncate(self.capacity);
        self.counters = entries.into_iter().collect();
    }

    fn top_n(&self, n: usize) -> Vec<PhraseCount> {
        if n == 0 || self.counters.is_empty() {
            return Vec::new();
        }

        let mut entries: Vec<(&str, &PhraseCounter)> = self
            .counters
            .iter()
            .filter(|(_, counter)| counter.count >= 2)
            .map(|(key, counter)| (key.as_str(), counter))
            .collect();
        entries.sort_by(|&a, &b| Self::compare_entries(a, b));
        entries.truncate(n);
        entries
            .into_iter()
            .map(|(key, counter)| PhraseCount {
                text: Self::display_text(key, counter).to_string(),
                count: counter.count,
                error: counter.error,
            })
            .collect()
    }

    fn into_top_n(self, n: usize) -> Vec<PhraseCount> {
        if n == 0 || self.counters.is_empty() {
            return Vec::new();
        }

        let mut entries: Vec<(String, PhraseCounter)> = self
            .counters
            .into_iter()
            .filter(|(_, counter)| counter.count >= 2)
            .collect();
        entries.sort_by(|(ak, a), (bk, b)| Self::compare_entries((ak, a), (bk, b)));
        entries.truncate(n);
        entries
            .into_iter()
            .map(|(key, counter)| PhraseCount {
                text: counter.display.unwrap_or(key),
                count: counter.count,
                error: counter.error,
            })
            .collect()
    }
}

/// A checkpoint of an aggregator's internal state.
///
/// Exists so a collector restarted mid-session can continue counting instead of
/// beginning at zero: the published `DanmuStatistics` cannot be reloaded into an
/// aggregator, because a HyperLogLog estimate does not yield back its registers
/// and a truncated top-N does not yield back the counters behind it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AggregatorState {
    /// Layout version. A checkpoint written by a different version is discarded
    /// rather than migrated, so collection degrades to starting fresh.
    pub version: u32,
    total_count: u64,
    chat_count: u64,
    gift_count: u64,
    talker_hh: TalkerHeavyHitters,
    gifter_hh: TalkerHeavyHitters,
    gift_tally: BoundedTally,
    unique_hll: HyperLogLog,
    phrase_hh: PhraseHeavyHitters,
    highlights: HighlightTracker,
    rate_data: VecDeque<RateDataPoint>,
    current_bucket: Option<(Timestamp, u64)>,
    bucket_duration_secs: u64,
    start_time: Option<Timestamp>,
}

impl AggregatorState {
    /// Current layout version. Bump on any change to the fields above or to the
    /// meaning of the structures they hold, except for an added field whose
    /// default is right for a checkpoint without it.
    pub const VERSION: u32 = 2;

    /// Messages counted when this checkpoint was taken, for logging a resume.
    pub fn total_count(&self) -> u64 {
        self.total_count
    }
}

/// Aggregator for calculating danmu statistics.
#[derive(Debug)]
pub struct StatisticsAggregator {
    /// Total message count
    total_count: u64,
    /// Chat message count
    chat_count: u64,
    /// Gift message count
    gift_count: u64,
    /// Heavy hitters for active talkers (Space-Saving).
    talker_hh: TalkerHeavyHitters,
    /// Heavy hitters for gift senders, by money spent and then by gift items.
    gifter_hh: TalkerHeavyHitters,
    /// Tally of gift names, weighted by gift items.
    gift_tally: BoundedTally,
    /// Distinct-sender estimator.
    unique_hll: HyperLogLog,
    /// Heavy hitters for normalized short catchphrases (Space-Saving).
    phrase_hh: PhraseHeavyHitters,
    /// Streaming 15s-slot activity tracker for highlight detection.
    highlights: HighlightTracker,
    /// Per-window user/phrase deduplicator used only when highlights are disabled
    /// (`max_highlights == 0`) while `top_phrases > 0`.
    phrase_dedup: PhraseWindowDedup,
    /// Rate data points.
    rate_data: VecDeque<RateDataPoint>,
    /// Current rate bucket
    current_bucket: Option<(Timestamp, u64)>,
    /// Current bucket width; doubled by `coarsen_rate_data`.
    bucket_duration_secs: u64,
    /// Session start time
    start_time: Option<Timestamp>,
    /// Maximum number of rate points kept in memory.
    max_rate_points: usize,
    /// Reporting sizes and capacities.
    config: StatisticsConfig,
}

impl StatisticsAggregator {
    /// Create a new statistics aggregator with default tuning.
    pub fn new() -> Self {
        Self::with_settings(StatisticsConfig::default())
    }

    /// Create a new statistics aggregator from a full configuration.
    pub fn with_settings(config: StatisticsConfig) -> Self {
        let max_rate_points = Self::max_rate_points_for(config.rate_bucket_secs);
        Self {
            total_count: 0,
            chat_count: 0,
            gift_count: 0,
            talker_hh: TalkerHeavyHitters::new(config.talker_capacity),
            gifter_hh: TalkerHeavyHitters::new(config.talker_capacity),
            gift_tally: BoundedTally::new(config.gift_capacity),
            unique_hll: HyperLogLog::new(),
            phrase_hh: PhraseHeavyHitters::new(config.phrase_capacity),
            highlights: HighlightTracker::new(),
            phrase_dedup: PhraseWindowDedup::default(),
            rate_data: VecDeque::new(),
            current_bucket: None,
            bucket_duration_secs: config.rate_bucket_secs.max(1),
            start_time: None,
            max_rate_points,
            config,
        }
    }

    /// Point budget for the rate timeseries: enough to cover six hours at the
    /// configured width before `coarsen_rate_data` halves the resolution.
    fn max_rate_points_for(bucket_duration_secs: u64) -> usize {
        ((6 * 60 * 60) / bucket_duration_secs.max(1) as usize).max(60)
    }

    /// Take a checkpoint of everything needed to continue counting later.
    pub fn export_state(&self) -> AggregatorState {
        AggregatorState {
            version: AggregatorState::VERSION,
            total_count: self.total_count,
            chat_count: self.chat_count,
            gift_count: self.gift_count,
            talker_hh: self.talker_hh.clone(),
            gifter_hh: self.gifter_hh.clone(),
            gift_tally: self.gift_tally.clone(),
            unique_hll: self.unique_hll.clone(),
            phrase_hh: self.phrase_hh.clone(),
            highlights: self.highlights.clone(),
            rate_data: self.rate_data.clone(),
            current_bucket: self.current_bucket,
            bucket_duration_secs: self.bucket_duration_secs,
            start_time: self.start_time,
        }
    }

    /// Rebuild an aggregator from a checkpoint, under a possibly-changed `config`.
    ///
    /// Returns `None` for a checkpoint whose `version` this build does not
    /// understand, so a layout change makes collection start fresh rather than
    /// fail. Counter maps larger than the configured capacity are trimmed to
    /// their highest entries, since the configuration may have shrunk between
    /// runs; the rate timeseries keeps the width it was recorded at, because
    /// re-bucketing stored points under a new width would misplace them.
    pub fn from_state(state: AggregatorState, config: StatisticsConfig) -> Option<Self> {
        if state.version != AggregatorState::VERSION {
            return None;
        }

        let mut talker_hh = state.talker_hh;
        let mut gifter_hh = state.gifter_hh;
        let mut phrase_hh = state.phrase_hh;
        let mut gift_tally = state.gift_tally;
        talker_hh.shrink_to_capacity(config.talker_capacity);
        gifter_hh.shrink_to_capacity(config.talker_capacity);
        if config.top_phrases == 0 {
            // Start from an empty tally, not just empty counters: a kept
            // admission floor would inflate the first counts if phrase counting
            // is turned back on later in the session.
            phrase_hh = PhraseHeavyHitters::new(config.phrase_capacity);
        } else {
            phrase_hh.shrink_to_capacity(config.phrase_capacity);
        }
        gift_tally.shrink_to_capacity(config.gift_capacity);
        let highlights = if config.max_highlights == 0 {
            HighlightTracker::new()
        } else {
            state.highlights
        };

        let bucket_duration_secs = state.bucket_duration_secs.max(1);
        Some(Self {
            total_count: state.total_count,
            chat_count: state.chat_count,
            gift_count: state.gift_count,
            talker_hh,
            gifter_hh,
            gift_tally,
            unique_hll: state.unique_hll,
            phrase_hh,
            highlights,
            phrase_dedup: PhraseWindowDedup::default(),
            rate_data: state.rate_data,
            current_bucket: state.current_bucket,
            bucket_duration_secs,
            start_time: state.start_time,
            max_rate_points: Self::max_rate_points_for(bucket_duration_secs),
            config,
        })
    }

    /// Messages recorded so far, for callers deciding whether a snapshot or
    /// checkpoint would carry anything new.
    pub fn total_count(&self) -> u64 {
        self.total_count
    }

    /// Record a message.
    ///
    /// Gift and super-chat messages (`DanmuType::Gift`/`SuperChat`) update the
    /// gifter/gift tallies from `gift_value` and the `gift_name`/`gift_count`
    /// metadata keys set by the platform providers and record gift burst
    /// activity; chat messages feed normalized catchphrases and highlight
    /// tracking.
    pub fn record_message(&mut self, message: &DanmuMessage) {
        let timestamp = message.timestamp;

        // Track earliest seen message timestamp even when out-of-order frames arrive.
        if self.start_time.is_none_or(|start| timestamp < start) {
            self.start_time = Some(timestamp);
        }

        // Update counts
        let is_gift = matches!(message.message_type, DanmuType::Gift | DanmuType::SuperChat);
        self.total_count += 1;
        if is_gift {
            self.gift_count += 1;
        } else {
            self.chat_count += 1;
        }

        let sender = sender_key(message);
        self.talker_hh.increment(sender, &message.username);
        self.unique_hll.insert(sender);

        if is_gift {
            // `gift_count` metadata = items in this batch; SuperChat and
            // providers without batch info count as one item.
            let items = message
                .metadata
                .as_ref()
                .and_then(|meta| meta.get("gift_count"))
                .and_then(|value| value.as_u64())
                .unwrap_or(1)
                .max(1);
            let spent = message
                .gift_value
                .filter(|value| value.milli_yuan() > 0)
                .map(|value| value.times(items));
            self.gifter_hh
                .increment_by(sender, &message.username, items, spent);
            if let Some(name) = message
                .metadata
                .as_ref()
                .and_then(|meta| meta.get("gift_name"))
                .and_then(|value| value.as_str())
            {
                self.gift_tally.add(name, items);
            }
            if self.config.max_highlights > 0 {
                self.highlights.record_gift(timestamp);
            }
        } else if self.config.top_phrases > 0 || self.config.max_highlights > 0 {
            let phrase = normalize_phrase(&message.content);
            let is_new_for_user = if self.config.max_highlights > 0 {
                self.highlights
                    .record_chat(timestamp, sender, &message.content, phrase.as_ref())
            } else if let Some(phrase) = &phrase {
                self.phrase_dedup
                    .check_and_insert(timestamp, sender, &phrase.key)
            } else {
                false
            };

            if self.config.top_phrases > 0
                && is_new_for_user
                && let Some(phrase) = phrase
            {
                self.phrase_hh.increment(&phrase.key, &phrase.display);
            }
        }

        // Update rate data
        self.update_rate_bucket(timestamp);
    }

    /// Update the rate bucket while preserving strictly monotonic bucket timestamps
    /// across `rate_data` and `current_bucket`, even when messages arrive out of order.
    fn update_rate_bucket(&mut self, timestamp: Timestamp) {
        let bucket_start = self.get_bucket_start(timestamp);

        match &mut self.current_bucket {
            Some((start, count)) if *start == bucket_start => {
                *count = count.saturating_add(1);
            }
            Some((start, count)) if bucket_start > *start => {
                self.rate_data.push_back(RateDataPoint {
                    timestamp: *start,
                    count: *count,
                });
                if self.rate_data.len() > self.max_rate_points {
                    self.coarsen_rate_data();
                }
                // Recompute: `coarsen_rate_data` doubles `bucket_duration_secs`,
                // which changes the bucket alignment for new messages and may merge
                // `bucket_start` into the newly coarsened trailing bucket.
                let bucket_start = self.get_bucket_start(timestamp);
                if let Some(last) = self
                    .rate_data
                    .pop_back_if(|last| last.timestamp == bucket_start)
                {
                    self.current_bucket = Some((bucket_start, last.count.saturating_add(1)));
                } else {
                    self.current_bucket = Some((bucket_start, 1));
                }
            }
            Some(_) => {
                // Out-of-order message earlier than `current_bucket`: insert or merge
                // in sorted order inside `rate_data` so timestamps never regress.
                match self
                    .rate_data
                    .binary_search_by(|point| point.timestamp.cmp(&bucket_start))
                {
                    Ok(idx) => {
                        self.rate_data[idx].count = self.rate_data[idx].count.saturating_add(1);
                    }
                    Err(idx) => {
                        self.rate_data.insert(
                            idx,
                            RateDataPoint {
                                timestamp: bucket_start,
                                count: 1,
                            },
                        );
                        if self.rate_data.len() > self.max_rate_points {
                            if let Some((cur_start, cur_count)) = self.current_bucket.take() {
                                self.rate_data.push_back(RateDataPoint {
                                    timestamp: cur_start,
                                    count: cur_count,
                                });
                            }
                            self.coarsen_rate_data();
                            self.current_bucket =
                                self.rate_data.pop_back().map(|p| (p.timestamp, p.count));
                        }
                    }
                }
            }
            None => {
                self.current_bucket = Some((bucket_start, 1));
            }
        }
    }

    /// Halve the rate-timeseries resolution in place: double
    /// `bucket_duration_secs` and re-bucket every stored point under the new
    /// alignment, merging counts that land in the same bucket.
    ///
    /// Long sessions therefore keep full-session coverage with a bounded
    /// number of points, instead of silently dropping the oldest buckets.
    fn coarsen_rate_data(&mut self) {
        self.bucket_duration_secs = self.bucket_duration_secs.saturating_mul(2);
        let old = std::mem::take(&mut self.rate_data);
        for point in old {
            let bucket_start = self.get_bucket_start(point.timestamp);
            match self.rate_data.back_mut() {
                Some(last) if last.timestamp == bucket_start => {
                    last.count = last.count.saturating_add(point.count);
                }
                _ => self.rate_data.push_back(RateDataPoint {
                    timestamp: bucket_start,
                    count: point.count,
                }),
            }
        }
    }

    /// Get the bucket start time for a timestamp.
    fn get_bucket_start(&self, timestamp: Timestamp) -> Timestamp {
        let secs = timestamp.as_second();
        let bucket_secs =
            (secs / self.bucket_duration_secs as i64) * self.bucket_duration_secs as i64;
        Timestamp::new(bucket_secs, 0).unwrap_or(timestamp)
    }

    /// Finalize and return statistics.
    pub fn finalize(mut self, end_time: Timestamp) -> DanmuStatistics {
        // Flush current bucket
        if let Some((start, count)) = self.current_bucket.take() {
            self.rate_data.push_back(RateDataPoint {
                timestamp: start,
                count,
            });
        }

        // Calculate duration
        let duration_secs = self
            .start_time
            .map(|start| end_time.duration_since(start).as_secs().max(0) as u64)
            .unwrap_or(0);

        let highlights = self.highlights.extract_highlights(
            &self.phrase_hh,
            self.chat_count,
            self.config.max_highlights,
        );
        let top_talkers = self.talker_hh.into_top_n(self.config.top_talkers);
        let top_gifters = self.gifter_hh.into_top_n(self.config.top_talkers);
        let top_phrases = self.phrase_hh.into_top_n(self.config.top_phrases);
        DanmuStatistics {
            total_count: self.total_count,
            chat_count: self.chat_count,
            gift_count: self.gift_count,
            unique_talkers: self.unique_hll.estimate(),
            top_talkers,
            top_gifters,
            top_gifts: self.gift_tally.top_n(self.config.top_gifts),
            top_phrases,
            highlights,
            rate_timeseries: self.rate_data.into_iter().collect(),
            start_time: self.start_time,
            end_time: Some(end_time),
            duration_secs,
            bucket_duration_secs: self.bucket_duration_secs,
        }
    }

    /// Get current statistics without finalizing.
    ///
    /// `end_time` stays `None` because the session is still running, but
    /// `duration_secs` is the elapsed time so far so consumers can compute a
    /// per-minute rate from a live snapshot the same way they do from a final one.
    pub fn current_stats(&self) -> DanmuStatistics {
        let highlights = self.highlights.extract_highlights(
            &self.phrase_hh,
            self.chat_count,
            self.config.max_highlights,
        );
        let top_talkers = self.talker_hh.top_n(self.config.top_talkers);
        let top_gifters = self.gifter_hh.top_n(self.config.top_talkers);
        let top_phrases = self.phrase_hh.top_n(self.config.top_phrases);

        let mut rate_data: Vec<_> = self.rate_data.iter().cloned().collect();
        if let Some((start, count)) = &self.current_bucket {
            rate_data.push(RateDataPoint {
                timestamp: *start,
                count: *count,
            });
        }

        let duration_secs = self
            .start_time
            .map(|start| Timestamp::now().duration_since(start).as_secs().max(0) as u64)
            .unwrap_or(0);

        DanmuStatistics {
            total_count: self.total_count,
            chat_count: self.chat_count,
            gift_count: self.gift_count,
            unique_talkers: self.unique_hll.estimate(),
            top_talkers,
            top_gifters,
            top_gifts: self.gift_tally.top_n(self.config.top_gifts),
            top_phrases,
            highlights,
            rate_timeseries: rate_data,
            start_time: self.start_time,
            end_time: None,
            duration_secs,
            bucket_duration_secs: self.bucket_duration_secs,
        }
    }
}

impl Default for StatisticsAggregator {
    fn default() -> Self {
        Self::new()
    }
}

/// What tells the senders of a recording apart. Bilibili hides the id of gift
/// senders from viewers without an account and only sends a masked name.
fn sender_key(message: &DanmuMessage) -> &str {
    match message.user_id.as_str() {
        "" | "0" => &message.username,
        user_id => user_id,
    }
}

#[cfg(test)]
mod tests {
    use super::super::gift_value::Coin;
    use super::*;
    use std::time::Instant;

    fn aggregator(
        top_talkers: usize,
        top_phrases: usize,
        bucket_secs: u64,
    ) -> StatisticsAggregator {
        StatisticsAggregator::with_settings(StatisticsConfig {
            top_talkers,
            top_phrases,
            rate_bucket_secs: bucket_secs,
            ..StatisticsConfig::default()
        })
    }

    fn chat_at(user_id: &str, username: &str, content: &str, timestamp: Timestamp) -> DanmuMessage {
        DanmuMessage::chat("test-id", user_id, username, content).with_timestamp(timestamp)
    }

    fn gift_at(
        user_id: &str,
        username: &str,
        gift_name: &str,
        gift_count: u32,
        timestamp: Timestamp,
    ) -> DanmuMessage {
        DanmuMessage::gift("test-id", user_id, username, gift_name, gift_count)
            .with_timestamp(timestamp)
    }

    #[test]
    fn test_record_message() {
        let mut agg = StatisticsAggregator::new();
        let now = Timestamp::now();

        agg.record_message(&chat_at("user1", "User One", "Hello world!", now));
        agg.record_message(&chat_at("user2", "User Two", "Hi there!", now));
        agg.record_message(&chat_at("user1", "User One", "Another message", now));

        let stats = agg.current_stats();
        assert_eq!(stats.total_count, 3);
        assert_eq!(stats.chat_count, 3);
        assert_eq!(stats.gift_count, 0);
        assert_eq!(stats.unique_talkers, 2);
    }

    #[test]
    fn test_top_talkers() {
        let mut agg = aggregator(3, 10, 10);
        let now = Timestamp::now();

        // User1: 5 messages, User2: 3 messages, User3: 1 message
        for _ in 0..5 {
            agg.record_message(&chat_at("user1", "User One", "msg", now));
        }
        for _ in 0..3 {
            agg.record_message(&chat_at("user2", "User Two", "msg", now));
        }
        agg.record_message(&chat_at("user3", "User Three", "msg", now));

        let stats = agg.current_stats();
        assert_eq!(stats.top_talkers.len(), 3);
        assert_eq!(stats.top_talkers[0].user_id, "user1");
        assert_eq!(stats.top_talkers[0].message_count, 5);
        assert_eq!(stats.top_talkers[1].user_id, "user2");
        assert_eq!(stats.top_talkers[1].message_count, 3);
    }

    #[test]
    fn test_rate_timeseries() {
        let mut agg = aggregator(10, 10, 10);
        let base = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();

        // Messages in first bucket
        agg.record_message(&chat_at("user1", "User", "msg1", base));
        agg.record_message(&chat_at(
            "user1",
            "User",
            "msg2",
            base + jiff::SignedDuration::from_secs(5),
        ));

        // Messages in second bucket
        agg.record_message(&chat_at(
            "user1",
            "User",
            "msg3",
            base + jiff::SignedDuration::from_secs(15),
        ));

        let end_time = base + jiff::SignedDuration::from_secs(20);
        let stats = agg.finalize(end_time);

        assert_eq!(stats.rate_timeseries.len(), 2);
        assert_eq!(stats.rate_timeseries[0].count, 2); // First bucket
        assert_eq!(stats.rate_timeseries[1].count, 1); // Second bucket
    }

    #[test]
    fn top_phrases_normalizes_deduplicates_per_user_window_and_filters_singletons() {
        let mut agg = aggregator(10, 10, 10);
        let base = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();

        // One chatter spamming the same phrase 20 times inside one 15s slot
        // counts as a single vote, which the `count >= 2` filter then drops.
        for s in 0..10 {
            agg.record_message(&chat_at(
                "spammer",
                "Spammer",
                "666666",
                base + jiff::SignedDuration::from_secs(s),
            ));
            agg.record_message(&chat_at(
                "spammer",
                "Spammer",
                "６６６！",
                base + jiff::SignedDuration::from_secs(s),
            ));
        }
        assert!(
            agg.current_stats().top_phrases.is_empty(),
            "single-user repeat in one 15s slot must not reach count >= 2"
        );

        // Distinct users sending normalized variants count toward the same phrase,
        // and the same user in a later 15s slot counts again.
        agg.record_message(&chat_at("u1", "U1", "[鼓掌][鼓掌]", base));
        agg.record_message(&chat_at("u2", "U2", "[鼓掌]", base));
        agg.record_message(&chat_at(
            "u1",
            "U1",
            "[鼓掌][鼓掌][鼓掌]",
            base + jiff::SignedDuration::from_secs(16),
        ));
        agg.record_message(&chat_at("u3", "U3", "？？？？", base));
        agg.record_message(&chat_at("u4", "U4", "?", base));
        agg.record_message(&chat_at("u5", "U5", "once only", base));
        agg.record_message(&chat_at("u6", "U6", "!command", base));
        agg.record_message(&chat_at("u7", "U7", "@streamer hello", base));

        let stats = agg.current_stats();
        let count_of = |text: &str| {
            stats
                .top_phrases
                .iter()
                .find(|entry| entry.text == text)
                .map(|entry| entry.count)
        };

        assert_eq!(count_of("[鼓掌]"), Some(3));
        assert_eq!(count_of("?"), Some(2));
        assert_eq!(count_of("666"), None);
        assert_eq!(count_of("once only"), None);
        assert_eq!(count_of("!command"), None);
    }

    #[test]
    fn zero_phrase_and_highlight_config_skips_disabled_trackers() {
        let now = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();

        // Both disabled: skip normalization, phrase counting, and highlight tracking.
        let mut both_off = StatisticsAggregator::with_settings(StatisticsConfig {
            top_phrases: 0,
            max_highlights: 0,
            ..StatisticsConfig::default()
        });
        both_off.record_message(&chat_at("u1", "U1", "666", now));
        both_off.record_message(&chat_at("u2", "U2", "666", now));
        assert!(both_off.phrase_hh.counters.is_empty());
        let stats = both_off.current_stats();
        assert!(stats.top_phrases.is_empty());
        assert!(stats.highlights.is_empty());
        assert_eq!(stats.total_count, 2);

        // Highlights disabled, phrases enabled: phrases still normalize and dedup per user slot.
        let mut phrases_only = StatisticsAggregator::with_settings(StatisticsConfig {
            top_phrases: 10,
            max_highlights: 0,
            ..StatisticsConfig::default()
        });
        for _ in 0..5 {
            phrases_only.record_message(&chat_at("u1", "U1", "老婆老婆", now));
        }
        phrases_only.record_message(&chat_at("u2", "U2", "老婆", now));
        let stats = phrases_only.current_stats();
        assert!(stats.highlights.is_empty());
        assert_eq!(stats.top_phrases.len(), 1);
        assert_eq!(stats.top_phrases[0].text, "老婆");
        assert_eq!(stats.top_phrases[0].count, 2);
    }

    /// When the number of rate buckets exceeds `max_rate_points`, resolution is
    /// halved instead of dropping the oldest points: the first bucket's
    /// timestamp must survive and the total count must be preserved.
    #[test]
    fn test_rate_timeseries_coarsens_instead_of_dropping() {
        let mut agg = aggregator(10, 10, 10);
        let base = "2024-01-01T00:00:00Z".parse::<jiff::Timestamp>().unwrap();

        // One message per 10s bucket, spanning well past max_rate_points buckets.
        let buckets = agg.max_rate_points as i64 + 100;
        for i in 0..buckets {
            agg.record_message(&chat_at(
                "user1",
                "User",
                "msg",
                base + jiff::SignedDuration::from_secs(i * 10),
            ));
        }

        let end_time = base + jiff::SignedDuration::from_secs(buckets * 10);
        let max_points = agg.max_rate_points;
        let stats = agg.finalize(end_time);

        assert!(
            stats.rate_timeseries.len() <= max_points + 1,
            "rate points must stay bounded (got {})",
            stats.rate_timeseries.len()
        );
        let total: u64 = stats.rate_timeseries.iter().map(|p| p.count).sum();
        assert_eq!(total, buckets as u64, "coarsening must not lose counts");
        assert_eq!(
            stats.rate_timeseries.first().map(|p| p.timestamp),
            Some(base),
            "earliest bucket must survive coarsening"
        );
    }

    #[test]
    fn test_finalize() {
        let mut agg = StatisticsAggregator::new();
        let start = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();
        let end = start + jiff::SignedDuration::from_mins(30);

        agg.record_message(&chat_at("user1", "User", "Hello", start));

        let stats = agg.finalize(end);

        assert_eq!(stats.start_time, Some(start));
        assert_eq!(stats.end_time, Some(end));
        assert_eq!(stats.duration_secs, 1800); // 30 minutes
    }

    /// Gifters are ranked by total gift items (`gift_count` metadata), not by
    /// message count, and gift names are tallied the same way. SuperChat
    /// messages carry no gift metadata and must count as one item.
    #[test]
    fn test_gift_aggregation() {
        let mut agg = StatisticsAggregator::new();
        let now = Timestamp::now();

        // whale: one message of 10 rockets; regular: three single flowers.
        agg.record_message(&gift_at("whale", "Whale", "Rocket", 10, now));
        for _ in 0..3 {
            agg.record_message(&gift_at("regular", "Regular", "Flower", 1, now));
        }
        agg.record_message(
            &DanmuMessage::super_chat("sc-1", "sc_user", "SC User", "hello", 30)
                .with_timestamp(now),
        );

        let stats = agg.current_stats();
        assert_eq!(stats.gift_count, 5);

        assert_eq!(stats.top_gifters[0].user_id, "whale");
        assert_eq!(stats.top_gifters[0].message_count, 10);
        assert_eq!(stats.top_gifters[1].user_id, "regular");
        assert_eq!(stats.top_gifters[1].message_count, 3);
        assert_eq!(stats.top_gifters[2].user_id, "sc_user");
        assert_eq!(stats.top_gifters[2].message_count, 1);

        let rocket = stats.top_gifts.iter().find(|g| g.name == "Rocket");
        assert_eq!(rocket.map(|g| g.count), Some(10));
        let flower = stats.top_gifts.iter().find(|g| g.name == "Flower");
        assert_eq!(flower.map(|g| g.count), Some(3));

        // Gift messages must not pollute top_phrases.
        assert!(
            stats.top_phrases.is_empty(),
            "gift content must not populate catchphrases: {:?}",
            stats.top_phrases
        );
    }

    /// Money comes before the number of gifts, free gifts and gifts without a
    /// known price count as nothing spent, and a checkpoint keeps the totals.
    #[test]
    fn gift_senders_are_ranked_by_what_they_spent() {
        let mut agg = StatisticsAggregator::new();
        let now = Timestamp::now();
        let gold = |coins| GiftValue::new(coins, Coin::BilibiliGold);
        let silver = GiftValue::new(100, Coin::BilibiliSilver);

        agg.record_message(&gift_at("free", "Free", "辣条", 500, now).with_gift_value(silver));
        agg.record_message(&gift_at("unknown", "Unknown", "?", 20, now));
        agg.record_message(
            &gift_at("small", "Small", "小花花", 30, now).with_gift_value(gold(100)),
        );
        agg.record_message(
            &DanmuMessage::super_chat("sc", "talker", "Talker", "hello", 30)
                .with_gift_value(gold(30_000))
                .with_timestamp(now),
        );
        agg.record_message(&gift_at("big", "Big", "舰长", 1, now).with_gift_value(gold(138_000)));

        let json = serde_json::to_vec(&agg.export_state()).expect("serialize checkpoint");
        let state = serde_json::from_slice(&json).expect("deserialize checkpoint");
        let mut agg = StatisticsAggregator::from_state(state, StatisticsConfig::default())
            .expect("checkpoint loads");
        agg.record_message(&gift_at("small", "Small", "小花花", 1, now).with_gift_value(gold(100)));

        let ranking = |stats: DanmuStatistics| -> Vec<_> {
            stats
                .top_gifters
                .into_iter()
                .map(|gifter| (gifter.user_id, gifter.message_count, gifter.spent))
                .collect()
        };
        let expected = [
            ("big".to_string(), 1, Some(gold(138_000))),
            ("talker".to_string(), 1, Some(gold(30_000))),
            ("small".to_string(), 31, Some(gold(3_100))),
            ("free".to_string(), 500, None),
            ("unknown".to_string(), 20, None),
        ];
        assert_eq!(ranking(agg.current_stats()), expected);
        assert_eq!(ranking(agg.finalize(now)), expected);
    }

    /// Senders of free gifts are the ones dropped when there are too many to
    /// track, however few gifts the paying ones sent, and the item counts stay
    /// bounded although they no longer decide who goes.
    #[test]
    fn a_flood_of_free_gifts_does_not_push_out_a_paying_sender() {
        let mut hitters = TalkerHeavyHitters::new(64);
        let spent = GiftValue::new(500, Coin::BigoDiamond);
        hitters.increment_by("big", "Big", 1, Some(spent));
        for i in 0..1_000 {
            hitters.increment_by(&format!("free-{i}"), "Free", 1 + i % 7, None);
        }

        let top = hitters.top_n(64);
        assert_eq!(top[0].user_id, "big");
        assert_eq!((top[0].message_count, top[0].error), (1, 0));
        assert_eq!(top[0].spent, Some(spent));
        for entry in &top[1..] {
            let i: u64 = entry.user_id["free-".len()..].parse().unwrap();
            let sent = 1 + i % 7;
            assert!(
                entry.message_count - entry.error <= sent && sent <= entry.message_count,
                "{entry:?} sent {sent}"
            );
        }
    }

    #[test]
    fn senders_with_a_hidden_id_are_told_apart_by_name() {
        let mut agg = StatisticsAggregator::new();
        let now = Timestamp::now();
        agg.record_message(&gift_at("0", "A***", "Rocket", 2, now));
        agg.record_message(&gift_at("0", "B***", "Rocket", 1, now));

        let stats = agg.current_stats();
        let gifters: Vec<_> = stats
            .top_gifters
            .iter()
            .map(|gifter| (gifter.username.as_str(), gifter.message_count))
            .collect();
        assert_eq!(gifters, [("A***", 2), ("B***", 1)]);
    }

    /// Phrase counts must stay close to the truth in a long, high-cardinality
    /// session under Space-Saving batch eviction.
    #[test]
    fn phrase_counts_are_not_inflated_by_collisions() {
        let mut agg = StatisticsAggregator::with_settings(StatisticsConfig {
            top_phrases: 50,
            phrase_capacity: 64,
            ..StatisticsConfig::default()
        });
        let now = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();

        let noise = 10_000usize;
        for i in 0..noise {
            let user = format!("u{i}");
            agg.record_message(&chat_at(&user, "User", &format!("noise{i}"), now));
            agg.record_message(&chat_at(&user, "User", "hotphrase", now));
        }
        for i in 0..3 {
            agg.record_message(&chat_at(&format!("rare-{i}"), "User", "rarelyseen", now));
        }

        let stats = agg.current_stats();
        let hot = stats
            .top_phrases
            .iter()
            .find(|entry| entry.text == "hotphrase")
            .expect("the hot phrase must be tracked");
        assert_eq!(
            hot.count, noise as u64,
            "an always-resident phrase must be counted exactly"
        );

        if let Some(rare) = stats
            .top_phrases
            .iter()
            .find(|entry| entry.text == "rarelyseen")
        {
            assert!(
                rare.count - rare.error <= 3,
                "reported count {} with error bound {} implies a true count above 3",
                rare.count,
                rare.error
            );
        }
    }

    /// Batch eviction frees several slots per scan, so an admitted key inherits
    /// the highest count in the evicted batch rather than the single lowest
    /// count: reported count is never below the truth, and `count - error` is
    /// never above it.
    #[test]
    fn batch_eviction_keeps_counts_bounded() {
        let mut agg = StatisticsAggregator::with_settings(StatisticsConfig {
            top_phrases: 50,
            phrase_capacity: 64,
            ..StatisticsConfig::default()
        });
        let now = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();

        let messages = 10_000usize;
        for i in 0..messages {
            let user = format!("u{i}");
            agg.record_message(&chat_at(&user, "User", &format!("noise{i}"), now));
            agg.record_message(&chat_at(&user, "User", "hot", now));
        }

        let stats = agg.current_stats();
        let hot = stats
            .top_phrases
            .iter()
            .find(|entry| entry.text == "hot")
            .expect("an always-resident phrase must be tracked");
        assert_eq!(
            (hot.count, hot.error),
            (messages as u64, 0),
            "a phrase that never faces eviction stays exact"
        );

        for entry in &stats.top_phrases {
            if entry.text == "hot" {
                continue;
            }
            let true_count = 1;
            assert!(
                entry.count >= true_count,
                "{} reported {} below its true count",
                entry.text,
                entry.count
            );
            assert!(
                entry.count - entry.error <= true_count,
                "{} claims a lower bound of {} above its true count {true_count}",
                entry.text,
                entry.count - entry.error
            );
        }
    }

    #[test]
    fn every_slot_freed_by_phrase_batch_eviction_uses_the_admission_floor() {
        let mut hitters = PhraseHeavyHitters::new(64);
        for i in 0..64 {
            let key = format!("phrase-{i}");
            hitters.increment(&key, &key);
        }

        hitters.increment("trigger", "trigger");
        let evicted = (0..64)
            .map(|i| format!("phrase-{i}"))
            .find(|phrase| !hitters.counters.contains_key(phrase))
            .expect("batch eviction must free more than the trigger's slot");

        hitters.increment(&evicted, &evicted);
        let counter = hitters
            .counters
            .get(&evicted)
            .expect("the evicted phrase is readmitted");
        assert!(
            counter.error > 0,
            "readmission must retain the eviction floor"
        );
        assert!(
            counter.count - counter.error <= 2,
            "the reported lower bound cannot exceed the true count"
        );
    }

    #[test]
    fn every_slot_freed_by_talker_batch_eviction_uses_the_admission_floor() {
        let mut hitters = TalkerHeavyHitters::new(64);
        for i in 0..64 {
            hitters.increment(&format!("user-{i}"), "User");
        }

        hitters.increment("trigger", "Trigger");
        let evicted = (0..64)
            .map(|i| format!("user-{i}"))
            .find(|user_id| !hitters.counters.contains_key(user_id))
            .expect("batch eviction must free more than the trigger's slot");

        hitters.increment(&evicted, "Returned");
        let counter = hitters
            .counters
            .get(&evicted)
            .expect("the evicted talker is readmitted");
        assert!(
            counter.error > 0,
            "readmission must retain the eviction floor"
        );
        assert!(
            counter.count - counter.error <= 2,
            "the reported lower bound cannot exceed the true count"
        );
    }

    /// While fewer distinct keys than the configured capacity have been seen,
    /// Space-Saving never evicts, so counts are exact and carry no error bound.
    /// This is why capacity is configured separately from the reported size.
    #[test]
    fn counts_are_exact_below_capacity() {
        let mut agg = StatisticsAggregator::with_settings(StatisticsConfig {
            top_talkers: 5,
            talker_capacity: 64,
            ..StatisticsConfig::default()
        });
        let now = Timestamp::now();

        for i in 0..32 {
            let user = format!("user-{i}");
            for _ in 0..=i {
                agg.record_message(&chat_at(&user, "User", "msg", now));
            }
        }

        let stats = agg.current_stats();
        assert_eq!(
            stats.top_talkers.len(),
            5,
            "output size is the reported size"
        );
        assert_eq!(
            stats.top_talkers[0].user_id, "user-31",
            "the busiest talker ranks first"
        );
        assert_eq!(stats.top_talkers[0].message_count, 32);
        assert!(
            stats.top_talkers.iter().all(|talker| talker.error == 0),
            "no eviction below capacity means no overestimate: {:?}",
            stats.top_talkers
        );
    }

    /// Snapshots must report the bucket width, because `coarsen_rate_data`
    /// changes it mid-session and a consumer converting counts to a per-minute
    /// rate cannot otherwise know the divisor.
    #[test]
    fn snapshots_report_the_rate_bucket_width() {
        let mut agg = aggregator(10, 10, 10);
        let base = "2024-01-01T00:00:00Z".parse::<jiff::Timestamp>().unwrap();
        agg.record_message(&chat_at("u1", "User", "msg", base));
        assert_eq!(agg.current_stats().bucket_duration_secs, 10);

        // Push past the point budget so the resolution halves.
        let buckets = agg.max_rate_points as i64 + 10;
        for i in 0..buckets {
            agg.record_message(&chat_at(
                "u1",
                "User",
                "msg",
                base + jiff::SignedDuration::from_secs(i * 10),
            ));
        }

        let stats = agg.finalize(base + jiff::SignedDuration::from_secs(buckets * 10));
        assert!(
            stats.bucket_duration_secs > 10,
            "coarsening must be visible to consumers, got {}",
            stats.bucket_duration_secs
        );
    }

    /// A checkpoint must let counting continue, not restart, preserving
    /// catchphrase counters and highlight history across the round trip.
    #[test]
    fn checkpoint_round_trip_continues_counting() {
        let config = StatisticsConfig::default();
        let mut first = StatisticsAggregator::with_settings(config.clone());
        let base = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();

        // 20 minutes of quiet baseline with one clear burst at minute 10 (chronological).
        for minute in 0..20 {
            let ts = base + jiff::SignedDuration::from_mins(minute);
            first.record_message(&chat_at("steady", "Steady", "hello", ts));
            if minute == 10 {
                for i in 0..10 {
                    first.record_message(&chat_at(
                        &format!("burst-{i}"),
                        "User",
                        "卧槽",
                        ts + jiff::SignedDuration::from_secs(i),
                    ));
                }
            }
        }
        let before = first.current_stats();
        assert!(!before.highlights.is_empty());

        let json = serde_json::to_vec(&first.export_state()).expect("serialize checkpoint");
        let decoded: AggregatorState =
            serde_json::from_slice(&json).expect("deserialize checkpoint");
        let mut resumed = StatisticsAggregator::from_state(decoded, config)
            .expect("a checkpoint at the current version must load");
        let after = resumed.current_stats();

        assert_eq!(after.total_count, before.total_count);
        assert_eq!(after.unique_talkers, before.unique_talkers);
        assert_eq!(after.start_time, before.start_time);
        assert_eq!(after.bucket_duration_secs, before.bucket_duration_secs);
        assert_eq!(after.top_talkers.len(), before.top_talkers.len());
        assert_eq!(after.top_phrases, before.top_phrases);
        assert_eq!(after.highlights, before.highlights);

        // Continuing must add to the restored totals rather than start over.
        resumed.record_message(&chat_at(
            "user-9",
            "User",
            "extra",
            base + jiff::SignedDuration::from_mins(21),
        ));
        assert_eq!(resumed.current_stats().total_count, before.total_count + 1);
    }

    /// Checkpoints from v1 or an unknown future layout version are refused so
    /// collection degrades to starting fresh.
    #[test]
    fn checkpoint_from_another_version_is_refused() {
        let mut agg = StatisticsAggregator::new();
        agg.record_message(&chat_at("u1", "User", "hi", Timestamp::now()));

        for bad_version in [1, AggregatorState::VERSION + 1] {
            let mut state = agg.export_state();
            state.version = bad_version;
            assert!(
                StatisticsAggregator::from_state(state, StatisticsConfig::default()).is_none(),
                "layout version {bad_version} must not be loaded"
            );
        }

        // Legacy v1 JSON (carrying `word_hh` and no `phrase_hh`/`highlights`) fails decode cleanly.
        let legacy_v1 = r#"{"version":1,"total_count":10,"chat_count":10,"gift_count":0}"#;
        assert!(serde_json::from_str::<AggregatorState>(legacy_v1).is_err());
    }

    /// A checkpoint taken with a larger capacity must load under a smaller one,
    /// keeping the highest counters rather than overflowing the new bound.
    #[test]
    fn checkpoint_shrinks_to_a_smaller_capacity() {
        let mut agg = StatisticsAggregator::with_settings(StatisticsConfig {
            talker_capacity: 512,
            ..StatisticsConfig::default()
        });
        let now = Timestamp::now();
        for i in 0..200 {
            let user = format!("user-{i}");
            for _ in 0..=i {
                agg.record_message(&chat_at(&user, "User", "msg", now));
            }
        }

        let resumed = StatisticsAggregator::from_state(
            agg.export_state(),
            StatisticsConfig {
                top_talkers: 10,
                talker_capacity: 32,
                ..StatisticsConfig::default()
            },
        )
        .expect("checkpoint loads");

        assert!(resumed.talker_hh.counters.len() <= 32);
        let stats = resumed.current_stats();
        assert_eq!(
            stats.top_talkers[0].user_id, "user-199",
            "the busiest talkers must be the ones kept"
        );
    }

    /// The HyperLogLog estimate must be close to the true cardinality for
    /// both tiny (exact via linear counting) and larger sender sets.
    #[test]
    fn test_unique_talkers_estimate() {
        let mut agg = StatisticsAggregator::new();
        let now = Timestamp::now();

        let total_users = 5_000usize;
        for i in 0..total_users {
            let user_id = format!("user-{i}");
            // Every user sends two messages; uniques must not double.
            agg.record_message(&chat_at(&user_id, "User", "msg", now));
            agg.record_message(&chat_at(&user_id, "User", "msg again", now));
        }

        let estimate = agg.current_stats().unique_talkers as f64;
        let error = (estimate - total_users as f64).abs() / total_users as f64;
        assert!(
            error < 0.05,
            "HLL estimate {estimate} deviates {:.1}% from {total_users}",
            error * 100.0
        );
    }

    /// Quiet room (~1-2 msgs/min baseline) detects a small conversational burst
    /// and emits up to 2 deduplicated `sample_messages` when fewer than 2 phrases repeat.
    #[test]
    fn quiet_room_highlight_falls_back_to_sample_messages() {
        let mut agg = StatisticsAggregator::new();
        let base = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();
        let burst = base + jiff::SignedDuration::from_mins(30);
        let reactions = [
            "这也太帅了吧",
            "刚切进来就看到这幕",
            "笑死我了真的",
            "主播反应太快了",
            "刚刚那个操作绝了",
            "哈哈哈真离谱",
        ];

        for minute in 0..60 {
            let ts = base + jiff::SignedDuration::from_mins(minute);
            agg.record_message(&chat_at(
                &format!("quiet-{}", minute % 5),
                "Quiet",
                "嗯嗯",
                ts,
            ));
            if minute == 30 {
                for (i, text) in reactions.iter().enumerate() {
                    agg.record_message(&chat_at(
                        &format!("react-{i}"),
                        "Viewer",
                        text,
                        ts + jiff::SignedDuration::from_secs(i as i64 * 3),
                    ));
                }
            }
        }

        let stats = agg.finalize(base + jiff::SignedDuration::from_mins(60));
        assert_eq!(stats.highlights.len(), 1, "{:?}", stats.highlights);
        let h = &stats.highlights[0];
        assert_eq!(h.kind, HighlightKind::Chat);
        assert!(h.top_phrases.len() < 2);
        assert_eq!(h.sample_messages.len(), 2, "{h:?}");
        assert_ne!(h.sample_messages[0], h.sample_messages[1]);
        assert!(h.peak_ts >= burst && h.peak_ts < burst + jiff::SignedDuration::from_secs(30));

        // When one repeated phrase qualifies (`top_phrases.len() == 1`), raw
        // samples whose normalized form matches that phrase must be skipped.
        let mut dedup_agg = StatisticsAggregator::new();
        for minute in 0..40 {
            let ts = base + jiff::SignedDuration::from_mins(minute);
            dedup_agg.record_message(&chat_at(&format!("q-{}", minute % 5), "Quiet", "嗯嗯", ts));
            if minute == 20 {
                for i in 0..5 {
                    dedup_agg.record_message(&chat_at(
                        &format!("fan-{i}"),
                        "Fan",
                        "年年15级灯牌快乐！！！",
                        ts + jiff::SignedDuration::from_secs(i),
                    ));
                }
                dedup_agg.record_message(&chat_at(
                    "other",
                    "Other",
                    "这首歌好绝",
                    ts + jiff::SignedDuration::from_secs(6),
                ));
            }
        }
        let dedup_stats = dedup_agg.finalize(base + jiff::SignedDuration::from_mins(40));
        assert_eq!(dedup_stats.highlights.len(), 1);
        let dh = &dedup_stats.highlights[0];
        assert_eq!(dh.top_phrases.len(), 1);
        assert_eq!(dh.top_phrases[0].text, "年年15级灯牌快乐");
        assert!(
            dh.sample_messages
                .iter()
                .all(|s| !s.contains("年年15级灯牌快乐")),
            "normalized duplicate leaked into sample_messages: {:?}",
            dh.sample_messages
        );
    }

    /// Dense room ranks burst-specific phrases above ubiquitous background phrases via Lift,
    /// and rejects high-volume spam from fewer than `MIN_PEAK_SENDERS_30S` users.
    #[test]
    fn dense_room_ranks_by_lift_and_rejects_single_spammer() {
        let mut agg = StatisticsAggregator::new();
        let base = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();
        let peak_ts = base + jiff::SignedDuration::from_secs(40 * 15);
        let isolated_spam = base + jiff::SignedDuration::from_secs(85 * 15);

        for slot in 0..90i64 {
            let slot_ts = base + jiff::SignedDuration::from_secs(slot * 15);
            if (84..=86).contains(&slot) {
                // Only 2 distinct users spamming 40 messages in slot 85 with silent
                // neighbor slots: 30s window has < 4 unique senders so it must be rejected.
                if slot == 85 {
                    for i in 0..40 {
                        agg.record_message(&chat_at(
                            if i % 2 == 0 { "spam-a" } else { "spam-b" },
                            "Spam",
                            "刷屏",
                            slot_ts + jiff::SignedDuration::from_secs(i % 14),
                        ));
                    }
                }
                continue;
            }

            if slot == 40 {
                // Genuine burst from 30 distinct users:
                // 12 say ubiquitous "666", 10 say burst-specific "神仙操作", 8 say "卧槽".
                for i in 0..12 {
                    agg.record_message(&chat_at(
                        &format!("p6-{i}"),
                        "V",
                        "666",
                        slot_ts + jiff::SignedDuration::from_secs(i % 14),
                    ));
                }
                for i in 0..10 {
                    agg.record_message(&chat_at(
                        &format!("ps-{i}"),
                        "V",
                        "神仙操作",
                        slot_ts + jiff::SignedDuration::from_secs(i % 14),
                    ));
                }
                for i in 0..8 {
                    agg.record_message(&chat_at(
                        &format!("pw-{i}"),
                        "V",
                        "卧槽",
                        slot_ts + jiff::SignedDuration::from_secs(i % 14),
                    ));
                }
                continue;
            }

            // Steady background: 6 messages per 15s slot, mostly "666".
            for u in 0..6 {
                agg.record_message(&chat_at(
                    &format!("bg-{u}"),
                    "Bg",
                    "666",
                    slot_ts + jiff::SignedDuration::from_secs(u),
                ));
            }
        }

        let stats = agg.finalize(base + jiff::SignedDuration::from_secs(90 * 15));

        // Isolated 2-user spam at slot 85 must NOT become a highlight.
        assert!(
            stats
                .highlights
                .iter()
                .all(|h| h.peak_ts < isolated_spam - jiff::SignedDuration::from_secs(15)),
            "2-sender spam must be rejected: {:?}",
            stats.highlights
        );

        let peak = stats
            .highlights
            .iter()
            .find(|h| h.start_ts <= peak_ts && h.end_ts > peak_ts)
            .expect("genuine burst at slot 40 must be detected");
        assert_eq!(peak.kind, HighlightKind::Chat);
        assert!(
            peak.sample_messages.is_empty(),
            "when >= 2 phrases qualify, sample_messages must be empty"
        );
        // Lift must promote burst-specific "神仙操作" (10, only in burst) above
        // ubiquitous background "666" (12 in burst, ~540 globally).
        assert_eq!(
            peak.top_phrases.first().map(|p| p.text.as_str()),
            Some("神仙操作"),
            "Lift must rank burst-specific phrase first: {:?}",
            peak.top_phrases
        );
    }

    /// Adjacent hot slots merge into one span (capped at 180s), and distinct peaks
    /// closer than 120s collapse to the stronger peak.
    #[test]
    fn adjacent_hot_windows_merge_and_close_peaks_enforce_separation() {
        let mut agg = StatisticsAggregator::new();
        let base = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();
        let strong_ts = base + jiff::SignedDuration::from_secs(66 * 15);

        for slot in 0..120i64 {
            let ts = base + jiff::SignedDuration::from_secs(slot * 15);
            if slot % 2 == 0 {
                agg.record_message(&chat_at("bg", "Bg", "hi", ts));
            }
            if (20..=23).contains(&slot) {
                for u in 0..8 {
                    agg.record_message(&chat_at(&format!("m-{slot}-{u}"), "V", "燃起来了", ts));
                }
            } else if slot == 60 {
                for u in 0..10 {
                    agg.record_message(&chat_at(&format!("w-{u}"), "V", "不错", ts));
                }
            } else if slot == 66 {
                for u in 0..20 {
                    agg.record_message(&chat_at(&format!("s-{u}"), "V", "绝杀", ts));
                }
            }
        }

        let stats = agg.finalize(base + jiff::SignedDuration::from_secs(120 * 15));
        assert_eq!(stats.highlights.len(), 2, "{:?}", stats.highlights);

        let merged = &stats.highlights[0];
        assert!(merged.end_ts.duration_since(merged.start_ts).as_secs() >= 45);
        assert!(merged.end_ts.duration_since(merged.start_ts).as_secs() <= 180);

        let kept = &stats.highlights[1];
        assert_eq!(kept.peak_ts, strong_ts);
        assert!(kept.peak_ts.duration_since(merged.peak_ts).as_secs() >= 120);
    }

    /// Pure gift waves classify as `Gift`, while simultaneous chat and gift surges
    /// classify as `Mixed`.
    #[test]
    fn gift_and_mixed_highlights_are_classified_properly() {
        let mut agg = StatisticsAggregator::new();
        let base = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();

        for minute in 0..20i64 {
            let ts = base + jiff::SignedDuration::from_mins(minute);
            agg.record_message(&chat_at("bg", "Bg", "hello", ts));
            if minute == 5 {
                // Pure gift wave (6 gift messages, no chat spike).
                for i in 0..6 {
                    agg.record_message(&gift_at(
                        &format!("g-{i}"),
                        "Gifter",
                        "Rocket",
                        1,
                        ts + jiff::SignedDuration::from_secs(i),
                    ));
                }
            } else if minute == 15 {
                // Simultaneous chat + gift explosion -> Mixed.
                for i in 0..10 {
                    agg.record_message(&chat_at(
                        &format!("mc-{i}"),
                        "Viewer",
                        "老板大气",
                        ts + jiff::SignedDuration::from_secs(i),
                    ));
                }
                for i in 0..6 {
                    agg.record_message(&gift_at(
                        &format!("mg-{i}"),
                        "Gifter",
                        "Rocket",
                        1,
                        ts + jiff::SignedDuration::from_secs(i),
                    ));
                }
            }
        }

        let stats = agg.finalize(base + jiff::SignedDuration::from_mins(20));
        assert_eq!(stats.highlights.len(), 2, "{:?}", stats.highlights);
        assert_eq!(stats.highlights[0].kind, HighlightKind::Gift);
        assert_eq!(stats.highlights[0].gift_count, 6);
        assert_eq!(stats.highlights[1].kind, HighlightKind::Mixed);
        assert_eq!(stats.highlights[1].gift_count, 6);
        assert!(stats.highlights[1].message_count >= 10);
    }

    #[test]
    fn test_heavy_hitter_high_cardinality_bounds() {
        // Small capacities keep the eviction path hot, which is what this test
        // bounds; the defaults would rarely evict at this message count.
        let mut agg = StatisticsAggregator::with_settings(StatisticsConfig {
            top_talkers: 10,
            top_phrases: 50,
            talker_capacity: 80,
            phrase_capacity: 200,
            ..StatisticsConfig::default()
        });
        let now = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();
        let total_messages = 50_000usize;

        let start = Instant::now();
        for i in 0..total_messages {
            // Very high-cardinality users.
            let user_id = format!("user-{}", i % 20_000);
            let username = format!("User{}", i % 20_000);
            // High-cardinality catchphrases mixed with hot reactions.
            let content = if i.is_multiple_of(5) {
                "666666".to_string()
            } else {
                format!("phrase{}", i % 30_000)
            };
            agg.record_message(&chat_at(&user_id, &username, &content, now));
        }
        let elapsed = start.elapsed();

        // Internal heavy-hitter structures must stay bounded.
        assert!(agg.talker_hh.counters.len() <= agg.talker_hh.capacity);
        assert!(agg.phrase_hh.counters.len() <= agg.phrase_hh.capacity);
        assert_eq!(agg.total_count as usize, total_messages);

        // Public outputs are also bounded by config.
        let stats = agg.current_stats();
        assert!(stats.top_talkers.len() <= 10);
        assert!(stats.top_phrases.len() <= 50);

        // Non-failing signal for local profiling/regression checks.
        eprintln!(
            "high_cardinality_bounds: messages={} elapsed_ms={}",
            total_messages,
            elapsed.as_millis()
        );
    }

    /// A 100k-message 6-hour synthetic stream must keep its compressed
    /// checkpoint within 64 KiB and preserve bounded highlight state.
    #[test]
    fn synthetic_six_hour_100k_stream_checkpoint_stays_within_budget() {
        use std::io::Write;

        let mut agg = StatisticsAggregator::new();
        let base = "2024-01-01T12:00:00Z".parse::<jiff::Timestamp>().unwrap();
        let total_slots = 6 * 3600 / 15; // 1440 slots across 6 hours
        let phrases = [
            "666666",
            "哈哈哈",
            "卧槽",
            "[流泪][流泪]",
            "老婆老婆",
            "？？？？",
            "主播牛逼",
            "笑死",
            "来了来了",
            "冲冲冲",
        ];

        let mut total_messages = 0usize;
        let start = Instant::now();
        for slot in 0..total_slots {
            // 12 periodic bursts (every 120 slots = 30 min) with ~300 msgs vs ~67 baseline.
            let is_burst = slot % 120 == 60;
            let count = if is_burst { 300 } else { 68 };
            let slot_ts = base + jiff::SignedDuration::from_secs(slot as i64 * 15);
            for j in 0..count {
                let i = total_messages;
                let ts = slot_ts + jiff::SignedDuration::from_secs((j % 15) as i64);
                let user_id = format!("u{}", i % 1500);
                let content = if is_burst && j % 3 == 0 {
                    format!("高能{}", slot / 120)
                } else if i.is_multiple_of(4) {
                    phrases[i % phrases.len()].to_string()
                } else {
                    format!("弹幕{}", i % 400)
                };
                agg.record_message(&chat_at(&user_id, "User", &content, ts));
                total_messages += 1;
            }
        }
        let elapsed = start.elapsed();
        assert!(total_messages >= 100_000, "got {total_messages}");

        let state = agg.export_state();
        let json = serde_json::to_vec(&state).expect("serialize state");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&json).expect("gzip write");
        let compressed = gz.finish().expect("gzip finish");

        eprintln!(
            "six_hour_100k: messages={} elapsed_ms={} json_bytes={} gzip_bytes={}",
            total_messages,
            elapsed.as_millis(),
            json.len(),
            compressed.len()
        );

        assert!(
            compressed.len() <= 64 * 1024,
            "compressed checkpoint {} bytes exceeded 64 KiB budget",
            compressed.len()
        );

        let stats = agg.finalize(base + jiff::SignedDuration::from_secs(6 * 3600));
        assert!(!stats.top_phrases.is_empty());
        assert_eq!(stats.highlights.len(), 12, "{:?}", stats.highlights);
    }

    #[test]
    fn out_of_order_rates_stay_monotonic() {
        let mut agg = StatisticsAggregator::with_settings(StatisticsConfig {
            rate_bucket_secs: 10,
            ..StatisticsConfig::default()
        });

        let t = |secs: i64| Timestamp::from_second(1_700_000_000 + secs).unwrap();
        agg.record_message(&chat_at("u1", "U1", "keepme", t(32)));
        agg.record_message(&chat_at("u2", "U2", "keepme", t(11)));
        agg.record_message(&chat_at("u3", "U3", "keepme", t(24)));
        agg.record_message(&chat_at("u1", "U1", "other", t(18)));
        agg.record_message(&chat_at("u2", "U2", "keepme", t(39)));

        let stats = agg.current_stats();
        assert_eq!(stats.start_time, Some(t(11)));
        assert_eq!(stats.total_count, 5);
        assert_eq!(stats.top_phrases[0].text, "keepme");
        assert_eq!(stats.top_phrases[0].count, 4);

        let buckets: Vec<(i64, u64)> = stats
            .rate_timeseries
            .iter()
            .map(|p| (p.timestamp.as_second() - 1_700_000_000, p.count))
            .collect();
        assert_eq!(buckets, vec![(10, 2), (20, 1), (30, 2)]);
    }
}
