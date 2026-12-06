//! # Source Management
//!
//! This module provides [`ContentSource`] and internal source health tracking
//! with priority-ordered failover.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use tracing::{debug, trace};

use crate::DownloadError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceFailureDisposition {
    DeactivateSource,
    TryNextSource,
}

/// Source health status tracking
#[derive(Debug, Clone)]
struct SourceHealth {
    /// Number of successful requests
    successes: u32,
    /// Number of failed requests
    failures: u32,
    /// Average response time in milliseconds
    avg_response_time: u64,
    /// Current health score (0-100)
    score: u8,
    /// Whether the source is currently considered active
    active: bool,
    /// Number of consecutive failures
    consecutive_failures: u32,
    /// When the source was temporarily disabled (for circuit breaker)
    disabled_until: Option<Instant>,
}

impl Default for SourceHealth {
    fn default() -> Self {
        Self {
            successes: 0,
            failures: 0,
            avg_response_time: 0,
            score: 100, // Start with full health
            active: true,
            consecutive_failures: 0,
            disabled_until: None,
        }
    }
}

/// Represents a content source (URL) with priority
#[derive(Clone)]
pub struct ContentSource {
    /// The URL of the content source
    pub url: String,
    /// Priority of the source (lower number = higher priority)
    pub priority: u8,
    /// Human-readable label for this source
    pub label: Option<String>,
    /// Optional geographic location information
    pub location: Option<String>,
}

impl std::fmt::Debug for ContentSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContentSource")
            .field("url", &crate::redact::redact_url_for_log(&self.url))
            .field("priority", &self.priority)
            .finish_non_exhaustive()
    }
}

impl ContentSource {
    /// Create a new content source with the given URL and priority
    pub fn new(url: impl Into<String>, priority: u8) -> Self {
        Self {
            url: url.into(),
            priority,
            label: None,
            location: None,
        }
    }

    /// Set a label for this source
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Set a location for this source
    pub fn with_location(mut self, location: impl Into<String>) -> Self {
        self.location = Some(location.into());
        self
    }
}

/// Manager for handling multiple content sources in priority order.
pub(crate) struct SourceManager {
    /// Available content sources sorted by priority (lower = higher priority)
    sources: Vec<ContentSource>,
    /// Health tracking for each source
    health: HashMap<String, SourceHealth>,
}

impl std::fmt::Debug for SourceManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceManager")
            .field("source_count", &self.sources.len())
            .finish_non_exhaustive()
    }
}

impl Default for SourceManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceManager {
    /// Create a new source manager ordered by priority.
    pub(crate) fn new() -> Self {
        Self {
            sources: Vec::new(),
            health: HashMap::new(),
        }
    }

    /// Add a content source
    pub(crate) fn add_source(&mut self, source: ContentSource) {
        self.health.entry(source.url.clone()).or_default();
        self.sources.push(source);
        self.sources.sort_by_key(|s| s.priority);
    }

    /// Check if a source is available (active and not in circuit breaker state)
    fn is_source_available(&self, url: &str) -> bool {
        match self.health.get(url) {
            Some(health) => {
                if !health.active {
                    return false;
                }

                if let Some(disabled_until) = health.disabled_until
                    && Instant::now() < disabled_until
                {
                    return false; // Still in circuit breaker timeout
                }

                true
            }
            None => true, // New source, assume available
        }
    }

    /// Select the highest-priority available source while skipping URLs already
    /// attempted in the current failover sweep.
    pub(crate) fn select_source_excluding(
        &mut self,
        excluded_urls: &HashSet<String>,
    ) -> Option<ContentSource> {
        self.sources
            .iter()
            .find(|s| !excluded_urls.contains(&s.url) && self.is_source_available(&s.url))
            .cloned()
    }

    /// Record a successful request to a source
    pub(crate) fn record_success(&mut self, url: &str, response_time: Duration) {
        self.record_result(url, true, response_time);
    }

    /// Decide whether a failed source is permanently invalid or only failed
    /// for this selection attempt.
    fn source_failure_disposition(error: &DownloadError) -> SourceFailureDisposition {
        match error {
            DownloadError::StreamNetwork { .. } => SourceFailureDisposition::TryNextSource,
            DownloadError::Network { source } => source.status().map_or(
                SourceFailureDisposition::TryNextSource,
                Self::status_disposition,
            ),
            DownloadError::HttpStatus { status, .. } => Self::status_disposition(*status),
            _ if error.is_non_recoverable_source_error() => {
                SourceFailureDisposition::DeactivateSource
            }
            _ => SourceFailureDisposition::TryNextSource,
        }
    }

    /// Only a permanent client error deactivates the source; transient ones
    /// are left to the circuit breaker.
    fn status_disposition(status: reqwest::StatusCode) -> SourceFailureDisposition {
        if crate::error::is_permanent_client_error(status) {
            SourceFailureDisposition::DeactivateSource
        } else {
            SourceFailureDisposition::TryNextSource
        }
    }

    /// Record a failed request to a source and update health
    pub(crate) fn record_failure(
        &mut self,
        url: &str,
        error: &DownloadError,
        response_time: Duration,
    ) {
        if Self::source_failure_disposition(error) == SourceFailureDisposition::DeactivateSource {
            self.set_source_active(url, false);
            return;
        }

        self.record_result(url, false, response_time);
    }

    /// Record the result of a request to a source
    fn record_result(&mut self, url: &str, success: bool, response_time: Duration) {
        let health = self.health.entry(url.to_string()).or_default();

        if success {
            health.successes += 1;
            health.consecutive_failures = 0;
            health.disabled_until = None;
        } else {
            health.failures += 1;
            health.consecutive_failures += 1;
        }

        // Only successes measure speed: a failure's duration is a timeout, an
        // instant refusal, or how long a stream ran before breaking.
        let time_ms = response_time.as_millis() as u64;
        if success {
            if health.avg_response_time == 0 {
                health.avg_response_time = time_ms;
            } else {
                // 70% old value, 30% new value for smoothing
                health.avg_response_time = (health.avg_response_time * 7 + time_ms * 3) / 10;
            }
        }

        Self::calculate_health_score(health);

        // Circuit breaker logic: disable source temporarily after repeated failures
        if !success && health.consecutive_failures >= 3 {
            const MAX_BACKOFF_SECS: u64 = 300; // 5 minutes

            let exp = (health.consecutive_failures - 3).min(31);
            let backoff_secs = (1_u64.checked_shl(exp).unwrap_or(u64::MAX)).min(MAX_BACKOFF_SECS);
            let backoff_duration = Duration::from_secs(backoff_secs);
            health.disabled_until = Some(Instant::now() + backoff_duration);

            debug!(
                url = %crate::redact::redact_url_for_log(url),
                consecutive_failures = health.consecutive_failures,
                backoff_seconds = backoff_duration.as_secs(),
                "Source temporarily disabled due to consecutive failures"
            );
        }

        // Poor health is handled by the circuit breaker above, never by
        // clearing `active`: an inactive source is never selected again, so
        // it could never record the success that would reactivate it.
        // `active` is reserved for permanent deactivation.

        trace!(
            url = %crate::redact::redact_url_for_log(url),
            success = success,
            response_time_ms = time_ms,
            avg_response_time_ms = health.avg_response_time,
            health_score = health.score,
            active = health.active,
            consecutive_failures = health.consecutive_failures,
            "Source health updated"
        );
    }

    /// Calculate and update health score for a health record
    fn calculate_health_score(health: &mut SourceHealth) {
        let total = health.successes + health.failures;
        if total == 0 {
            health.score = 100;
            return;
        }

        let success_rate = (health.successes as f32 * 100.0 / total as f32) as u8;

        if success_rate == 0 {
            let consecutive_penalty = (health.consecutive_failures * 5).min(255) as u8;
            health.score = (10_u8).saturating_sub(consecutive_penalty);
            return;
        }

        let time_score = if health.avg_response_time < 100 {
            80 + (20 * (100 - health.avg_response_time) / 100) as u8
        } else if health.avg_response_time < 500 {
            60 + (20 * (500 - health.avg_response_time) / 400) as u8
        } else if health.avg_response_time < 1000 {
            40 + (20 * (1000 - health.avg_response_time) / 500) as u8
        } else {
            (40 * 1000 / health.avg_response_time.max(1)) as u8
        };

        // 80% success rate, 20% response-time score
        health.score = ((success_rate as u32 * 80 + time_score as u32 * 20) / 100) as u8;
    }

    /// Manually set the active status of a source
    pub(crate) fn set_source_active(&mut self, url: &str, active: bool) {
        if let Some(health) = self.health.get_mut(url) {
            health.active = active;
            debug!(
                url = %crate::redact::redact_url_for_log(url),
                active = active,
                "Source active status updated manually"
            );
        }
    }

    #[cfg(test)]
    fn add_url(&mut self, url: impl Into<String>, priority: u8) {
        self.add_source(ContentSource::new(url.into(), priority));
    }

    #[cfg(test)]
    fn healthy_count(&self) -> usize {
        self.sources
            .iter()
            .filter(|s| self.is_source_available(&s.url))
            .count()
    }

    #[cfg(test)]
    fn select_source(&mut self) -> Option<ContentSource> {
        self.select_source_excluding(&HashSet::new())
    }

    #[cfg(test)]
    fn get_source_health(&self, url: &str) -> Option<(u8, u64, bool)> {
        self.health
            .get(url)
            .map(|h| (h.score, h.avg_response_time, h.active))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::StatusCode;

    #[test]
    fn record_failure_keeps_sources_with_transient_client_errors_available() {
        for status in [
            StatusCode::UNAUTHORIZED,
            StatusCode::FORBIDDEN,
            StatusCode::NOT_FOUND,
            StatusCode::REQUEST_TIMEOUT,
            StatusCode::TOO_EARLY,
            StatusCode::TOO_MANY_REQUESTS,
        ] {
            let url = format!("https://cdn.example/stream.m3u8?token={}", status.as_u16());
            let mut manager = SourceManager::new();
            manager.add_url(&url, 0);

            let error = DownloadError::http_status(status, url.clone(), "initial_request");
            manager.record_failure(&url, &error, Duration::from_millis(10));

            assert_eq!(
                manager.healthy_count(),
                1,
                "{status} should not permanently deactivate the source"
            );
            assert_eq!(
                manager.select_source().map(|source| source.url),
                Some(url),
                "{status} source should remain selectable for a later attempt"
            );
        }
    }

    #[test]
    fn record_failure_deactivates_other_client_errors() {
        for status in [StatusCode::BAD_REQUEST, StatusCode::GONE] {
            let url = "https://cdn.example/missing.m3u8";
            let mut manager = SourceManager::new();
            manager.add_url(url, 0);

            let error = DownloadError::http_status(status, url, "initial_request");
            manager.record_failure(url, &error, Duration::from_millis(10));

            assert_eq!(manager.healthy_count(), 0, "{status}");
            assert!(manager.select_source().is_none(), "{status}");
        }
    }

    fn server_error(url: &str) -> DownloadError {
        DownloadError::http_status(StatusCode::BAD_GATEWAY, url, "initial_request")
    }

    #[test]
    fn unhealthy_source_backs_off_and_becomes_selectable_again() {
        let url = "https://cdn.example/live.m3u8";
        let mut manager = SourceManager::new();
        manager.add_url(url, 0);
        manager.record_success(url, Duration::from_millis(2000));
        for _ in 0..4 {
            manager.record_failure(url, &server_error(url), Duration::from_millis(10));
        }
        // 1 success in 5 at ~2 s: a health score this low used to deactivate
        // the source for good.
        assert!(manager.get_source_health(url).unwrap().0 <= 20);
        assert!(manager.select_source().is_none(), "circuit breaker is open");

        // Once the backoff elapses the source is offered again.
        manager.health.get_mut(url).unwrap().disabled_until =
            Some(Instant::now() - Duration::from_secs(1));
        assert_eq!(manager.select_source().map(|s| s.url).as_deref(), Some(url));
    }

    #[test]
    fn repeated_failures_without_success_never_deactivate_permanently() {
        let url = "https://cdn.example/live.m3u8";
        let mut manager = SourceManager::new();
        manager.add_url(url, 0);
        for _ in 0..12 {
            manager.record_failure(url, &server_error(url), Duration::from_millis(10));
        }

        let (_, _, active) = manager.get_source_health(url).unwrap();
        assert!(active);
        let disabled_until = manager.health[url].disabled_until.expect("backing off");
        assert!(disabled_until <= Instant::now() + Duration::from_secs(300));
    }

    #[test]
    fn failure_durations_do_not_skew_the_average_response_time() {
        let url = "https://cdn.example/live.m3u8";
        let mut manager = SourceManager::new();
        manager.add_url(url, 0);
        manager.record_success(url, Duration::from_millis(200));
        // A stream that ran for an hour before breaking.
        manager.record_failure(url, &server_error(url), Duration::from_secs(3600));

        assert_eq!(manager.get_source_health(url).unwrap().1, 200);
    }
}
