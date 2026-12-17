//! Streaming peak highlight detection using 15s slots and 30s rolling windows.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use jiff::Timestamp;
use rustc_hash::{FxHashSet, FxHasher};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::PhraseHeavyHitters;
use super::phrase::{NormalizedPhrase, normalize_phrase};

/// Granularity of slot histograms: two consecutive 15s slots form a 30s rolling window.
pub(super) const SUB_WINDOW_SECS: i64 = 15;
/// Hard cap on tracked 15s slots (24 hours).
const MAX_SLOTS: usize = 5760;
const MAX_HOT_CHAT_SLOTS: usize = 80;
const MAX_HOT_GIFT_SLOTS: usize = 16;
const MAX_SPAN_SECS: i64 = 180;
const MIN_PEAK_SEPARATION_SECS: i64 = 120;
const MIN_PEAK_MSGS_30S: u64 = 5;
const MIN_PEAK_SENDERS_30S: u64 = 4;
const MIN_GIFT_SPIKE_30S: u64 = 5;

const ACTIVE_UNIQUE_SENDERS_CAP: usize = 512;
const ACTIVE_PHRASE_COUNTS_CAP: usize = 128;
const ACTIVE_USER_PHRASE_CAP: usize = 2048;
const ACTIVE_SAMPLES_CAP: usize = 3;
const SAMPLE_MAX_CHARS: usize = 30;
const CLOSED_SLOT_TOP_PHRASES_CAP: usize = 8;
const CLOSED_SLOT_SAMPLES_CAP: usize = 2;
const PREV_SENDERS_CAP: usize = 64;

/// Classification of a detected danmu highlight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HighlightKind {
    Chat,
    Gift,
    Mixed,
}

/// A frequent normalized catchphrase across the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhraseCount {
    pub text: String,
    pub count: u64,
    /// Space-Saving overestimate bound: the true count is at least
    /// `count - error`. Zero means the count is exact.
    #[serde(default)]
    pub error: u64,
}

/// A top phrase associated with a highlight span.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightPhrase {
    pub text: String,
    pub count: u64,
}

/// A detected chat or gift activity peak within a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DanmuHighlight {
    pub start_ts: Timestamp,
    pub end_ts: Timestamp,
    pub peak_ts: Timestamp,
    pub kind: HighlightKind,
    pub peak_rate_per_min: u64,
    pub baseline_rate_per_min: u64,
    pub message_count: u64,
    pub unique_senders: u64,
    pub gift_count: u64,
    pub top_phrases: Vec<HighlightPhrase>,
    pub sample_messages: Vec<String>,
}

fn align_slot_ts(timestamp: Timestamp) -> i64 {
    timestamp.as_second().div_euclid(SUB_WINDOW_SECS) * SUB_WINDOW_SECS
}

fn hash_str(value: &str) -> u64 {
    let mut hasher = FxHasher::default();
    value.hash(&mut hasher);
    hasher.finish()
}

/// Deterministic serialization for `FxHashSet<u64>` so checkpoint round-trips
/// produce identical JSON independent of hash-table bucket order.
mod sorted_u64_set {
    use super::*;

    pub(super) fn serialize<S: Serializer>(
        set: &FxHashSet<u64>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut items: Vec<u64> = set.iter().copied().collect();
        items.sort_unstable();
        items.serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<FxHashSet<u64>, D::Error> {
        let items = Vec::<u64>::deserialize(deserializer)?;
        Ok(items.into_iter().collect())
    }
}

/// Lightweight 15s-window `(user, phrase)` deduplicator used only when
/// `top_phrases > 0` and `max_highlights == 0`.
#[derive(Debug, Default)]
pub(super) struct PhraseWindowDedup {
    slot_ts: i64,
    seen: FxHashSet<(u64, u64)>,
}

impl PhraseWindowDedup {
    pub(super) fn check_and_insert(
        &mut self,
        timestamp: Timestamp,
        user_id: &str,
        phrase_key: &str,
    ) -> bool {
        let aligned = align_slot_ts(timestamp);
        if aligned != self.slot_ts {
            self.slot_ts = aligned;
            self.seen.clear();
        }
        let pair = (hash_str(user_id), hash_str(phrase_key));
        if self.seen.contains(&pair) {
            return false;
        }
        if self.seen.len() < ACTIVE_USER_PHRASE_CAP {
            self.seen.insert(pair);
        }
        true
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ClosedPhrase {
    key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    display: Option<String>,
    count: u32,
}

impl ClosedPhrase {
    fn display_str(&self) -> &str {
        self.display.as_deref().unwrap_or(&self.key)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ClosedSlot {
    slot_idx: u32,
    message_count: u32,
    gift_count: u16,
    unique_senders: u16,
    top_phrases: Vec<ClosedPhrase>,
    samples: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ActiveSlot {
    slot_idx: u32,
    message_count: u32,
    gift_count: u16,
    #[serde(with = "sorted_u64_set")]
    unique_senders: FxHashSet<u64>,
    phrase_counts: HashMap<String, (String, u64)>,
    #[serde(skip)]
    seen_user_phrase: FxHashSet<(u64, u64)>,
    samples: Vec<(u64, String)>,
}

impl ActiveSlot {
    fn new(slot_idx: u32) -> Self {
        Self {
            slot_idx,
            message_count: 0,
            gift_count: 0,
            unique_senders: FxHashSet::default(),
            phrase_counts: HashMap::new(),
            seen_user_phrase: FxHashSet::default(),
            samples: Vec::new(),
        }
    }

    fn into_closed(self) -> (ClosedSlot, Vec<u64>) {
        let mut phrases: Vec<(String, String, u64)> = self
            .phrase_counts
            .into_iter()
            .map(|(k, (d, c))| (k, d, c))
            .collect();
        phrases.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        phrases.truncate(CLOSED_SLOT_TOP_PHRASES_CAP);

        let top_phrases = phrases
            .into_iter()
            .map(|(key, display, count)| {
                let display = (display != key).then_some(display);
                ClosedPhrase {
                    key,
                    display,
                    count: count.min(u32::MAX as u64) as u32,
                }
            })
            .collect();

        let samples: Vec<String> = self
            .samples
            .into_iter()
            .take(CLOSED_SLOT_SAMPLES_CAP)
            .map(|(_, text)| text)
            .collect();

        let unique_senders_count = self.unique_senders.len().min(u16::MAX as usize) as u16;
        let mut prev_senders: Vec<u64> = self.unique_senders.into_iter().collect();
        prev_senders.sort_unstable();
        prev_senders.truncate(PREV_SENDERS_CAP);

        let closed = ClosedSlot {
            slot_idx: self.slot_idx,
            message_count: self.message_count,
            gift_count: self.gift_count,
            unique_senders: unique_senders_count,
            top_phrases,
            samples,
        };
        (closed, prev_senders)
    }
}

/// Bounded streaming tracker for 15s-slot activity histograms and hot-slot phrases.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct HighlightTracker {
    base_slot_ts: Option<i64>,
    slot_msgs: Vec<u32>,
    slot_gifts: Vec<u16>,
    slot_senders: Vec<u16>,
    /// Distinct chat senders across the 30s rolling pair `[i, i + 1]`.
    pair_senders: Vec<u16>,
    prev_slot_idx: Option<u32>,
    prev_slot_senders: Vec<u64>,
    hot_slots: Vec<ClosedSlot>,
    active_slot: Option<ActiveSlot>,
}

impl HighlightTracker {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Record a chat message into the active 15s slot.
    ///
    /// Returns `true` when `(user_id, phrase.key)` has not yet been seen in the
    /// active 15s slot (or when `phrase` is `None`), allowing the caller to share
    /// the same per-window user deduplication when incrementing `PhraseHeavyHitters`.
    pub(super) fn record_chat(
        &mut self,
        timestamp: Timestamp,
        user_id: &str,
        raw_content: &str,
        phrase: Option<&NormalizedPhrase<'_>>,
    ) -> bool {
        let Some(idx) = self.slot_index_for(timestamp) else {
            return true;
        };

        if let Some(active) = &self.active_slot
            && idx < active.slot_idx
        {
            if let Some(count) = self.slot_msgs.get_mut(idx as usize) {
                *count = count.saturating_add(1);
            }
            return true;
        }

        self.advance_to_slot(idx);
        let Some(active) = self.active_slot.as_mut() else {
            return true;
        };

        active.message_count = active.message_count.saturating_add(1);
        let user_hash = hash_str(user_id);
        if active.unique_senders.len() < ACTIVE_UNIQUE_SENDERS_CAP {
            active.unique_senders.insert(user_hash);
        }

        if active.samples.len() < ACTIVE_SAMPLES_CAP {
            let trimmed = raw_content.trim();
            if !trimmed.is_empty()
                && !trimmed.starts_with(['@', '!', '/'])
                && trimmed.chars().count() <= SAMPLE_MAX_CHARS
                && !active.samples.iter().any(|(u, _)| *u == user_hash)
            {
                active.samples.push((user_hash, trimmed.to_string()));
            }
        }

        let Some(phrase) = phrase else {
            return true;
        };

        let pair_key = (user_hash, hash_str(&phrase.key));
        if active.seen_user_phrase.contains(&pair_key) {
            return false;
        }
        if active.seen_user_phrase.len() < ACTIVE_USER_PHRASE_CAP {
            active.seen_user_phrase.insert(pair_key);
        }

        if let Some(entry) = active.phrase_counts.get_mut(phrase.key.as_ref()) {
            entry.1 = entry.1.saturating_add(1);
        } else if active.phrase_counts.len() < ACTIVE_PHRASE_COUNTS_CAP {
            active.phrase_counts.insert(
                phrase.key.as_ref().to_owned(),
                (phrase.display.as_ref().to_owned(), 1),
            );
        }

        true
    }

    /// Record one gift or super-chat message into the active 15s slot.
    pub(super) fn record_gift(&mut self, timestamp: Timestamp) {
        let Some(idx) = self.slot_index_for(timestamp) else {
            return;
        };

        if let Some(active) = &self.active_slot
            && idx < active.slot_idx
        {
            if let Some(count) = self.slot_gifts.get_mut(idx as usize) {
                *count = count.saturating_add(1);
            }
            return;
        }

        self.advance_to_slot(idx);
        if let Some(active) = self.active_slot.as_mut() {
            active.gift_count = active.gift_count.saturating_add(1);
        }
    }

    fn slot_index_for(&mut self, timestamp: Timestamp) -> Option<u32> {
        let aligned = align_slot_ts(timestamp);
        let base = *self.base_slot_ts.get_or_insert(aligned);
        if aligned < base {
            return None;
        }
        let raw_idx = ((aligned - base) / SUB_WINDOW_SECS) as usize;
        if raw_idx >= MAX_SLOTS {
            return None;
        }
        Some(raw_idx as u32)
    }

    fn advance_to_slot(&mut self, idx: u32) {
        match &self.active_slot {
            Some(active) if active.slot_idx == idx => {}
            Some(_) => {
                self.close_active_slot();
                self.active_slot = Some(ActiveSlot::new(idx));
            }
            None => {
                self.active_slot = Some(ActiveSlot::new(idx));
            }
        }
    }

    fn close_active_slot(&mut self) {
        let Some(active) = self.active_slot.take() else {
            return;
        };
        let k = active.slot_idx as usize;
        if k >= MAX_SLOTS {
            return;
        }

        let needed_len = k + 1;
        if self.slot_msgs.len() < needed_len {
            self.slot_msgs.resize(needed_len, 0);
            self.slot_gifts.resize(needed_len, 0);
            self.slot_senders.resize(needed_len, 0);
            self.pair_senders.resize(needed_len, 0);
        }

        let cur_senders = active.unique_senders.len().min(u16::MAX as usize) as u16;
        self.slot_msgs[k] = self.slot_msgs[k].saturating_add(active.message_count);
        self.slot_gifts[k] = self.slot_gifts[k].saturating_add(active.gift_count);
        self.slot_senders[k] = cur_senders;
        self.pair_senders[k] = cur_senders;

        if k > 0 {
            let pair = self.compute_pair_senders(k - 1, &active.unique_senders);
            self.pair_senders[k - 1] = pair;
        }

        let (closed, prev_senders) = active.into_closed();
        let latest_idx = closed.slot_idx;
        self.prev_slot_idx = Some(latest_idx);
        self.prev_slot_senders = prev_senders;

        self.hot_slots.push(closed);
        self.prune_hot_slots(latest_idx);
    }

    fn compute_pair_senders(&self, prev_idx: usize, cur_senders: &FxHashSet<u64>) -> u16 {
        let cur_count = cur_senders.len();
        let prev_count = self.slot_senders.get(prev_idx).copied().unwrap_or(0) as usize;
        if self.prev_slot_idx == Some(prev_idx as u32) {
            let pair = if prev_count <= self.prev_slot_senders.len() {
                let extra = cur_senders
                    .iter()
                    .filter(|u| self.prev_slot_senders.binary_search(u).is_err())
                    .count();
                prev_count + extra
            } else {
                prev_count.max(cur_count)
            };
            pair.min(u16::MAX as usize) as u16
        } else if prev_count == 0 {
            cur_count.min(u16::MAX as usize) as u16
        } else {
            prev_count.max(cur_count).min(u16::MAX as usize) as u16
        }
    }

    fn prune_hot_slots(&mut self, latest_idx: u32) {
        if self.hot_slots.len() <= MAX_HOT_CHAT_SLOTS {
            self.hot_slots.sort_by_key(|s| s.slot_idx);
            return;
        }

        let n = self.hot_slots.len();
        let mut keep = vec![false; n];

        for (i, slot) in self.hot_slots.iter().enumerate() {
            if slot.slot_idx == latest_idx {
                keep[i] = true;
            }
        }

        let mut by_chat: Vec<usize> = (0..n)
            .filter(|&i| self.hot_slots[i].message_count > 0)
            .collect();
        by_chat.sort_by(|&a, &b| {
            self.hot_slots[b]
                .message_count
                .cmp(&self.hot_slots[a].message_count)
                .then_with(|| self.hot_slots[a].slot_idx.cmp(&self.hot_slots[b].slot_idx))
        });
        for &i in by_chat.iter().take(MAX_HOT_CHAT_SLOTS) {
            keep[i] = true;
        }

        let mut by_gift: Vec<usize> = (0..n)
            .filter(|&i| self.hot_slots[i].gift_count > 0)
            .collect();
        by_gift.sort_by(|&a, &b| {
            self.hot_slots[b]
                .gift_count
                .cmp(&self.hot_slots[a].gift_count)
                .then_with(|| self.hot_slots[a].slot_idx.cmp(&self.hot_slots[b].slot_idx))
        });
        for &i in by_gift.iter().take(MAX_HOT_GIFT_SLOTS) {
            keep[i] = true;
        }

        let mut retained = Vec::with_capacity(MAX_HOT_CHAT_SLOTS + MAX_HOT_GIFT_SLOTS + 1);
        for (i, slot) in std::mem::take(&mut self.hot_slots).into_iter().enumerate() {
            if keep[i] {
                retained.push(slot);
            }
        }
        retained.sort_by_key(|s| s.slot_idx);
        self.hot_slots = retained;
    }

    /// Extract up to `max_highlights` peaks ordered chronologically.
    pub(super) fn extract_highlights(
        &self,
        global_phrases: &PhraseHeavyHitters,
        total_chat: u64,
        max_highlights: usize,
    ) -> Vec<DanmuHighlight> {
        if max_highlights == 0 {
            return Vec::new();
        }
        let Some(base_ts) = self.base_slot_ts else {
            return Vec::new();
        };

        let active_end = self
            .active_slot
            .as_ref()
            .map_or(0, |a| a.slot_idx as usize + 1);
        let n_slots = self.slot_msgs.len().max(active_end).min(MAX_SLOTS);
        if n_slots == 0 {
            return Vec::new();
        }

        let mut msgs = vec![0u32; n_slots];
        let mut gifts = vec![0u16; n_slots];
        let mut senders = vec![0u16; n_slots];
        let mut pair_senders = vec![0u16; n_slots];

        let flushed = self.slot_msgs.len().min(n_slots);
        msgs[..flushed].copy_from_slice(&self.slot_msgs[..flushed]);
        gifts[..flushed].copy_from_slice(&self.slot_gifts[..flushed]);
        senders[..flushed].copy_from_slice(&self.slot_senders[..flushed]);
        pair_senders[..flushed].copy_from_slice(&self.pair_senders[..flushed]);

        if let Some(active) = &self.active_slot {
            let k = active.slot_idx as usize;
            if k < n_slots {
                msgs[k] = msgs[k].saturating_add(active.message_count);
                gifts[k] = gifts[k].saturating_add(active.gift_count);
                let cur_senders = active.unique_senders.len().min(u16::MAX as usize) as u16;
                senders[k] = cur_senders;
                pair_senders[k] = cur_senders;
                if k > 0 {
                    pair_senders[k - 1] = self.compute_pair_senders(k - 1, &active.unique_senders);
                }
            }
        }

        let mut roll_msgs = Vec::with_capacity(n_slots);
        let mut roll_gifts = Vec::with_capacity(n_slots);
        let mut roll_senders = Vec::with_capacity(n_slots);
        for i in 0..n_slots {
            let next_msgs = msgs.get(i + 1).copied().unwrap_or(0);
            let next_gifts = gifts.get(i + 1).copied().unwrap_or(0);
            roll_msgs.push(u64::from(msgs[i]) + u64::from(next_msgs));
            roll_gifts.push(u64::from(gifts[i]) + u64::from(next_gifts));
            roll_senders.push(u64::from(pair_senders[i]));
        }

        let mut sorted_msgs = roll_msgs.clone();
        sorted_msgs.sort_unstable();
        let median = median_u64_sorted(&sorted_msgs);

        let mut abs_devs: Vec<f64> = roll_msgs
            .iter()
            .map(|&v| (v as f64 - median).abs())
            .collect();
        abs_devs.sort_unstable_by(f64::total_cmp);
        let mad = median_f64_sorted(&abs_devs);

        let total_roll_msgs: u64 = roll_msgs.iter().sum();
        let mean = total_roll_msgs as f64 / n_slots as f64;
        let baseline = median.max(mean);
        let baseline_rate_per_min = (baseline * 2.0).round() as u64;
        let sigma = (1.4826 * mad).max(mean.max(1.0).sqrt());
        let chat_thresh = (baseline + 2.0 * sigma)
            .ceil()
            .max((baseline * 1.6).ceil())
            .max(MIN_PEAK_MSGS_30S as f64) as u64;

        let total_roll_gifts: u64 = roll_gifts.iter().sum();
        let mean_gifts = total_roll_gifts as f64 / n_slots as f64;
        let gift_thresh = (3.0 * mean_gifts).ceil().max(MIN_GIFT_SPIKE_30S as f64) as u64;

        // Collect hot rolling windows and merge adjacent indices within MAX_SPAN_SECS.
        let mut raw_spans: Vec<RawSpan> = Vec::new();
        for i in 0..n_slots {
            let chat_hot = roll_msgs[i] >= chat_thresh && roll_senders[i] >= MIN_PEAK_SENDERS_30S;
            let gift_hot = roll_gifts[i] >= gift_thresh;
            if !chat_hot && !gift_hot {
                continue;
            }

            let merged = if let Some(last) = raw_spans.last_mut() {
                let adjacent = i <= last.end_roll + 1;
                let proposed_end_slot = (i + 1).min(n_slots - 1);
                let proposed_duration =
                    ((proposed_end_slot - last.start_roll + 1) as i64) * SUB_WINDOW_SECS;
                if adjacent && proposed_duration <= MAX_SPAN_SECS {
                    last.end_roll = i;
                    last.chat_hot |= chat_hot;
                    last.gift_hot |= gift_hot;
                    true
                } else {
                    false
                }
            } else {
                false
            };

            if !merged {
                raw_spans.push(RawSpan {
                    start_roll: i,
                    end_roll: i,
                    chat_hot,
                    gift_hot,
                });
            }
        }

        if raw_spans.is_empty() {
            return Vec::new();
        }

        let gift_scale = chat_thresh as f64 / gift_thresh.max(1) as f64;
        let mut candidates: Vec<CandidateSpan> = raw_spans
            .into_iter()
            .map(|span| {
                let kind = match (span.chat_hot, span.gift_hot) {
                    (true, true) => HighlightKind::Mixed,
                    (true, false) => HighlightKind::Chat,
                    (false, true) => HighlightKind::Gift,
                    (false, false) => unreachable!(),
                };

                let mut start_slot = span.start_roll;
                let mut end_slot = (span.end_roll + 1).min(n_slots - 1);
                while start_slot < end_slot && msgs[start_slot] == 0 && gifts[start_slot] == 0 {
                    start_slot += 1;
                }
                while end_slot > start_slot && msgs[end_slot] == 0 && gifts[end_slot] == 0 {
                    end_slot -= 1;
                }

                let mut peak_roll = span.start_roll;
                let mut peak_30s_msgs = 0u64;
                let mut peak_30s_gifts = 0u64;
                let mut max_senders = 0u64;
                for r in span.start_roll..=span.end_roll {
                    peak_30s_msgs = peak_30s_msgs.max(roll_msgs[r]);
                    peak_30s_gifts = peak_30s_gifts.max(roll_gifts[r]);
                    max_senders = max_senders.max(roll_senders[r]);

                    let better = match kind {
                        HighlightKind::Gift => {
                            (roll_gifts[r], roll_msgs[r])
                                > (roll_gifts[peak_roll], roll_msgs[peak_roll])
                        }
                        HighlightKind::Chat | HighlightKind::Mixed => {
                            (roll_msgs[r], roll_gifts[r])
                                > (roll_msgs[peak_roll], roll_gifts[peak_roll])
                        }
                    };
                    if better {
                        peak_roll = r;
                    }
                }

                let next_slot = (peak_roll + 1).min(end_slot);
                let peak_slot = if next_slot > peak_roll {
                    let choose_next = match kind {
                        HighlightKind::Gift => gifts[next_slot] > gifts[peak_roll],
                        HighlightKind::Chat | HighlightKind::Mixed => {
                            msgs[next_slot] > msgs[peak_roll]
                        }
                    };
                    if choose_next { next_slot } else { peak_roll }
                } else {
                    peak_roll
                }
                .clamp(start_slot, end_slot);

                let message_count: u64 = (start_slot..=end_slot).map(|s| u64::from(msgs[s])).sum();
                let gift_count: u64 = (start_slot..=end_slot).map(|s| u64::from(gifts[s])).sum();

                let gift_boost = (peak_30s_gifts as f64) * gift_scale;
                let intensity = match kind {
                    HighlightKind::Chat => peak_30s_msgs as f64,
                    HighlightKind::Gift => (peak_30s_msgs as f64).max(gift_boost),
                    HighlightKind::Mixed => (peak_30s_msgs as f64) + gift_boost,
                };

                CandidateSpan {
                    start_slot,
                    end_slot,
                    peak_ts_secs: base_ts + peak_slot as i64 * SUB_WINDOW_SECS,
                    start_ts_secs: base_ts + start_slot as i64 * SUB_WINDOW_SECS,
                    end_ts_secs: base_ts + (end_slot as i64 + 1) * SUB_WINDOW_SECS,
                    kind,
                    peak_rate_per_min: peak_30s_msgs.saturating_mul(2),
                    message_count,
                    unique_senders: max_senders,
                    gift_count,
                    intensity,
                }
            })
            .collect();

        // Enforce MIN_PEAK_SEPARATION_SECS between adjacent peaks, keeping the stronger span.
        candidates.sort_by_key(|c| c.peak_ts_secs);
        let mut separated: Vec<CandidateSpan> = Vec::with_capacity(candidates.len());
        for cand in candidates {
            if let Some(last) = separated.last_mut()
                && cand.peak_ts_secs - last.peak_ts_secs < MIN_PEAK_SEPARATION_SECS
            {
                if cand.intensity > last.intensity {
                    *last = cand;
                }
                continue;
            }
            separated.push(cand);
        }

        // Keep the top `max_highlights` spans by intensity, then return chronologically.
        separated.sort_by(|a, b| {
            b.intensity
                .total_cmp(&a.intensity)
                .then_with(|| a.peak_ts_secs.cmp(&b.peak_ts_secs))
        });
        separated.truncate(max_highlights);
        separated.sort_by_key(|c| (c.start_ts_secs, c.peak_ts_secs));

        let total_chat_f = total_chat.max(1) as f64;
        separated
            .into_iter()
            .map(|span| {
                let (top_phrases, sample_messages) =
                    self.summarize_span(&span, global_phrases, total_chat_f);
                DanmuHighlight {
                    start_ts: Timestamp::new(span.start_ts_secs, 0)
                        .unwrap_or(Timestamp::UNIX_EPOCH),
                    end_ts: Timestamp::new(span.end_ts_secs, 0).unwrap_or(Timestamp::UNIX_EPOCH),
                    peak_ts: Timestamp::new(span.peak_ts_secs, 0).unwrap_or(Timestamp::UNIX_EPOCH),
                    kind: span.kind,
                    peak_rate_per_min: span.peak_rate_per_min,
                    baseline_rate_per_min,
                    message_count: span.message_count,
                    unique_senders: span.unique_senders,
                    gift_count: span.gift_count,
                    top_phrases,
                    sample_messages,
                }
            })
            .collect()
    }

    fn summarize_span(
        &self,
        span: &CandidateSpan,
        global_phrases: &PhraseHeavyHitters,
        total_chat_f: f64,
    ) -> (Vec<HighlightPhrase>, Vec<String>) {
        let mut span_phrases: HashMap<&str, (&str, u64)> = HashMap::new();
        let mut candidate_samples: Vec<&str> = Vec::new();

        for slot in &self.hot_slots {
            let idx = slot.slot_idx as usize;
            if idx < span.start_slot || idx > span.end_slot {
                continue;
            }
            for phrase in &slot.top_phrases {
                let entry = span_phrases
                    .entry(phrase.key.as_str())
                    .or_insert_with(|| (phrase.display_str(), 0));
                entry.1 = entry.1.saturating_add(u64::from(phrase.count));
            }
            for sample in &slot.samples {
                if !candidate_samples.contains(&sample.as_str()) {
                    candidate_samples.push(sample.as_str());
                }
            }
        }

        if let Some(active) = &self.active_slot {
            let idx = active.slot_idx as usize;
            if idx >= span.start_slot && idx <= span.end_slot {
                for (key, (display, count)) in &active.phrase_counts {
                    let entry = span_phrases
                        .entry(key.as_str())
                        .or_insert_with(|| (display.as_str(), 0));
                    entry.1 = entry.1.saturating_add(*count);
                }
                for (_, sample) in &active.samples {
                    if !candidate_samples.contains(&sample.as_str()) {
                        candidate_samples.push(sample.as_str());
                    }
                }
            }
        }

        let span_msgs_f = span.message_count.max(1) as f64;
        let mut scored: Vec<(f64, u64, &str, &str)> = span_phrases
            .into_iter()
            .filter_map(|(key, (display, span_count))| {
                if span_count < 2 {
                    return None;
                }
                let global_count = global_phrases.count_of(key).max(span_count);
                let w_share = span_count as f64 / span_msgs_f;
                let g_share = global_count as f64 / total_chat_f;
                let lift = (w_share / g_share).clamp(0.5, 20.0);
                let score = (span_count as f64) * lift.ln_1p();
                Some((score, span_count, display, key))
            })
            .collect();

        scored.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.2.cmp(b.2))
        });
        scored.truncate(3);

        let top_phrase_keys: Vec<&str> = scored.iter().map(|(_, _, _, key)| *key).collect();
        let top_phrases: Vec<HighlightPhrase> = scored
            .into_iter()
            .map(|(_, count, text, _)| HighlightPhrase {
                text: text.to_string(),
                count,
            })
            .collect();

        let sample_messages = if top_phrases.len() < 2 {
            candidate_samples
                .into_iter()
                .filter(|sample| {
                    if top_phrases.iter().any(|p| p.text == *sample) {
                        return false;
                    }
                    match normalize_phrase(sample) {
                        Some(norm) => !top_phrase_keys.contains(&norm.key.as_ref()),
                        None => true,
                    }
                })
                .take(2)
                .map(ToOwned::to_owned)
                .collect()
        } else {
            Vec::new()
        };

        (top_phrases, sample_messages)
    }
}

struct RawSpan {
    start_roll: usize,
    end_roll: usize,
    chat_hot: bool,
    gift_hot: bool,
}

struct CandidateSpan {
    start_slot: usize,
    end_slot: usize,
    peak_ts_secs: i64,
    start_ts_secs: i64,
    end_ts_secs: i64,
    kind: HighlightKind,
    peak_rate_per_min: u64,
    message_count: u64,
    unique_senders: u64,
    gift_count: u64,
    intensity: f64,
}

fn median_u64_sorted(sorted: &[u64]) -> f64 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 {
        sorted[n / 2] as f64
    } else {
        (sorted[n / 2 - 1] as f64 + sorted[n / 2] as f64) / 2.0
    }
}

fn median_f64_sorted(sorted: &[f64]) -> f64 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    }
}
