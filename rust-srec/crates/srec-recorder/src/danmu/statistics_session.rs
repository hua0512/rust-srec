use std::sync::Arc;

use platforms_parser::danmaku::{
    DanmuMessage, DanmuStatistics, HighlightKind, StatisticsAggregator, StatisticsConfig,
};
use tracing::warn;

use srec_core::domain::DanmuStatisticsConfig;
use srec_sqlite::models::{
    DanmuHighlightEntry, DanmuRateEntry, GiftTallyEntry, HighlightKindEntry, HighlightPhraseEntry,
    PhraseCountEntry, SpentEntry, TopTalkerEntry,
};
use srec_sqlite::repositories::SessionRepository;

use super::checkpoint;
use super::lifecycle::CollectionExitReason;

fn to_aggregator_config(config: &DanmuStatisticsConfig) -> StatisticsConfig {
    StatisticsConfig {
        top_talkers: config.top_talkers,
        top_phrases: config.top_phrases,
        top_gifts: config.top_gifts,
        talker_capacity: config.talker_capacity,
        phrase_capacity: config.phrase_capacity,
        gift_capacity: config.gift_capacity,
        rate_bucket_secs: config.rate_bucket_secs,
        max_highlights: config.max_highlights,
    }
}

/// Owns aggregation, publication, and restart checkpoint policy for one collection.
pub(crate) struct StatisticsSession {
    session_id: String,
    aggregator: StatisticsAggregator,
    repository: Option<Arc<dyn SessionRepository>>,
    enabled: bool,
    last_persisted_total: u64,
    last_checkpoint_total: u64,
}

impl StatisticsSession {
    pub(crate) async fn load(
        session_id: String,
        repository: Option<Arc<dyn SessionRepository>>,
        config: DanmuStatisticsConfig,
    ) -> Self {
        let enabled = config.enabled;
        let repository = repository.filter(|_| enabled);
        let aggregator = checkpoint::load_or_new(
            repository.as_ref(),
            &session_id,
            to_aggregator_config(&config),
        )
        .await;
        let resumed_total = aggregator.total_count();

        Self {
            session_id,
            aggregator,
            repository,
            enabled,
            last_persisted_total: 0,
            last_checkpoint_total: resumed_total,
        }
    }

    pub(crate) fn record_message(&mut self, message: &DanmuMessage) {
        if self.enabled {
            self.aggregator.record_message(message);
        }
    }

    pub(crate) async fn persist_if_changed(&mut self) {
        if self.repository.is_none() || self.aggregator.total_count() == self.last_persisted_total {
            return;
        }
        let statistics = self.aggregator.current_stats();
        persist_statistics(self.repository.as_deref(), &self.session_id, &statistics).await;
        self.last_persisted_total = statistics.total_count;
    }

    pub(crate) async fn checkpoint_if_changed(&mut self) {
        if self.repository.is_none() || self.aggregator.total_count() == self.last_checkpoint_total
        {
            return;
        }
        let state = self.aggregator.export_state();
        checkpoint::save(self.repository.as_ref(), &self.session_id, state).await;
        self.last_checkpoint_total = self.aggregator.total_count();
    }

    pub(crate) async fn finish(self, reason: CollectionExitReason) -> DanmuStatistics {
        if reason.retains_checkpoint() {
            checkpoint::save(
                self.repository.as_ref(),
                &self.session_id,
                self.aggregator.export_state(),
            )
            .await;
        } else {
            checkpoint::discard(self.repository.as_ref(), &self.session_id).await;
        }

        let statistics = self.aggregator.finalize(jiff::Timestamp::now());
        persist_statistics(self.repository.as_deref(), &self.session_id, &statistics).await;
        statistics
    }
}

fn saturating_u64_to_i64(value: u64) -> i64 {
    if value > i64::MAX as u64 {
        i64::MAX
    } else {
        value as i64
    }
}

/// Serialize and upsert one statistics snapshot.
async fn persist_statistics(
    session_repo: Option<&dyn SessionRepository>,
    session_id: &str,
    statistics: &DanmuStatistics,
) {
    let Some(repo) = session_repo else {
        return;
    };

    fn to_json_field<T: serde::Serialize>(
        session_id: &str,
        field: &'static str,
        value: &T,
    ) -> Option<String> {
        match serde_json::to_string(value) {
            Ok(value) => Some(value),
            Err(error) => {
                warn!(session_id, field, %error, "Failed to serialize danmu statistics field");
                None
            }
        }
    }

    let rate_timeseries = statistics
        .rate_timeseries
        .iter()
        .map(|entry| DanmuRateEntry {
            ts: entry.timestamp.as_millisecond(),
            count: saturating_u64_to_i64(entry.count),
        })
        .collect::<Vec<_>>();

    let to_talker_entry = |entry: &platforms_parser::danmaku::TopTalker| TopTalkerEntry {
        user_id: entry.user_id.clone(),
        username: entry.username.clone(),
        message_count: saturating_u64_to_i64(entry.message_count),
        error: saturating_u64_to_i64(entry.error),
        spent: entry.spent.map(|spent| SpentEntry {
            coins: saturating_u64_to_i64(spent.coins),
            coin: spent.coin.name().to_string(),
        }),
    };
    let top_talkers = statistics
        .top_talkers
        .iter()
        .map(to_talker_entry)
        .collect::<Vec<_>>();
    let top_gifters = statistics
        .top_gifters
        .iter()
        .map(to_talker_entry)
        .collect::<Vec<_>>();
    let top_gifts = statistics
        .top_gifts
        .iter()
        .map(|entry| GiftTallyEntry {
            name: entry.name.clone(),
            count: saturating_u64_to_i64(entry.count),
        })
        .collect::<Vec<_>>();
    let top_phrases = statistics
        .top_phrases
        .iter()
        .map(|entry| PhraseCountEntry {
            text: entry.text.clone(),
            count: saturating_u64_to_i64(entry.count),
            error: saturating_u64_to_i64(entry.error),
        })
        .collect::<Vec<_>>();
    let highlights = statistics
        .highlights
        .iter()
        .map(|entry| DanmuHighlightEntry {
            start_ts: entry.start_ts.as_millisecond(),
            end_ts: entry.end_ts.as_millisecond(),
            peak_ts: entry.peak_ts.as_millisecond(),
            kind: match entry.kind {
                HighlightKind::Chat => HighlightKindEntry::Chat,
                HighlightKind::Gift => HighlightKindEntry::Gift,
                HighlightKind::Mixed => HighlightKindEntry::Mixed,
            },
            peak_rate_per_min: saturating_u64_to_i64(entry.peak_rate_per_min),
            baseline_rate_per_min: saturating_u64_to_i64(entry.baseline_rate_per_min),
            message_count: saturating_u64_to_i64(entry.message_count),
            unique_senders: saturating_u64_to_i64(entry.unique_senders),
            gift_count: saturating_u64_to_i64(entry.gift_count),
            top_phrases: entry
                .top_phrases
                .iter()
                .map(|phrase| HighlightPhraseEntry {
                    text: phrase.text.clone(),
                    count: saturating_u64_to_i64(phrase.count),
                })
                .collect(),
            sample_messages: entry.sample_messages.clone(),
        })
        .collect::<Vec<_>>();

    let mut model = srec_sqlite::models::DanmuStatisticsDbModel::new(session_id);
    model.total_danmus = saturating_u64_to_i64(statistics.total_count);
    model.unique_talkers = Some(saturating_u64_to_i64(statistics.unique_talkers));
    model.chat_count = Some(saturating_u64_to_i64(statistics.chat_count));
    model.gift_count = Some(saturating_u64_to_i64(statistics.gift_count));
    model.duration_secs = Some(saturating_u64_to_i64(statistics.duration_secs));
    model.start_time = statistics.start_time.map(|time| time.as_millisecond());
    model.end_time = statistics.end_time.map(|time| time.as_millisecond());
    model.rate_bucket_secs = Some(saturating_u64_to_i64(statistics.bucket_duration_secs));
    model.danmu_rate_timeseries = to_json_field(session_id, "rate_timeseries", &rate_timeseries);
    model.top_talkers = to_json_field(session_id, "top_talkers", &top_talkers);
    model.top_gifters = to_json_field(session_id, "top_gifters", &top_gifters);
    model.top_gifts = to_json_field(session_id, "top_gifts", &top_gifts);
    model.top_phrases = to_json_field(session_id, "top_phrases", &top_phrases);
    model.highlights = to_json_field(session_id, "highlights", &highlights);

    if let Err(error) = repo.upsert_danmu_statistics(&model).await {
        warn!(session_id, %error, "Failed to persist danmu statistics");
    }
}
