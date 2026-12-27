//! Per-streamer ephemeral CDN cooldown registry.
//!
//! Tracks recent CDN failures per `(streamer_id, cdn_key)` so subsequent
//! probes deprioritize a degraded CDN within the same quality tier without
//! affecting any other streamer or permanently blacklisting a sole CDN.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use platforms_parser::media::StreamInfo;

use super::stream_selector::{canonical_cdn_key, canonical_cdn_key_from_url};

/// Cooldown after a CDN's first failure for a streamer.
const FIRST_FAILURE_COOLDOWN: Duration = Duration::from_secs(120);
/// Cooldown after a CDN's second consecutive failure for a streamer.
const SECOND_FAILURE_COOLDOWN: Duration = Duration::from_secs(300);
/// Upper bound on cooldown after three or more consecutive failures.
const MAX_FAILURE_COOLDOWN: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy)]
struct CdnPenalty {
    failures: u32,
    penalized_until: Instant,
    blame: Blame,
}

/// Whether anything but the CDN can still explain its last failure.
#[derive(Debug, Clone, Copy)]
enum Blame {
    /// Holds the failures and the cooldown to return to if the platform turns
    /// out to be unreachable too.
    Unconfirmed(Option<(u32, Instant)>),
    Confirmed,
}

/// Snapshot of active ephemeral CDN cooldown penalties for one streamer.
///
/// Keys are normalized lowercase CDN names or hostnames (never URL paths or
/// query tokens); values are consecutive failure counts (`>= 1`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CdnPenalties {
    penalties: HashMap<String, u32>,
}

impl<K: AsRef<str>> FromIterator<(K, u32)> for CdnPenalties {
    fn from_iter<I: IntoIterator<Item = (K, u32)>>(iter: I) -> Self {
        let mut penalties = HashMap::new();
        for (raw_key, failures) in iter {
            if failures > 0
                && let Some(key) = normalize_cdn_key(raw_key.as_ref())
            {
                penalties.insert(key, failures);
            }
        }
        Self { penalties }
    }
}

impl CdnPenalties {
    /// Returns `true` when no CDNs are cooling down.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.penalties.is_empty()
    }

    /// Number of penalized CDNs in this snapshot.
    #[must_use]
    pub fn len(&self) -> usize {
        self.penalties.len()
    }

    /// Look up the failure count for an exact normalized CDN key.
    #[must_use]
    pub fn get(&self, cdn_key: &str) -> Option<u32> {
        let key = normalize_cdn_key(cdn_key)?;
        self.penalties.get(&key).copied()
    }

    /// Returns `true` when `cdn_key` is present in this snapshot.
    #[must_use]
    pub fn contains(&self, cdn_key: &str) -> bool {
        self.get(cdn_key).is_some()
    }

    /// Returns `true` when any penalized CDN matches a user `preferred_cdns`
    /// entry using the same case-insensitive substring rule as
    /// [`super::StreamSelector`].
    #[must_use]
    pub fn matches_preference(&self, preferred_cdn: &str) -> bool {
        let Some(pref) = normalize_cdn_key(preferred_cdn) else {
            return false;
        };
        self.penalties
            .keys()
            .any(|penalized| penalized.contains(pref.as_str()) || pref.contains(penalized.as_str()))
    }

    /// Penalty tier for `stream` (`0` = healthy, `>= 1` = consecutive failure
    /// count during active cooldown).
    #[must_use]
    pub fn penalty_for_stream(&self, stream: &StreamInfo) -> u32 {
        if self.penalties.is_empty() {
            return 0;
        }
        if let Some(cdn) = canonical_cdn_key(stream)
            && let Some(&failures) = self.penalties.get(&cdn)
        {
            return failures;
        }
        if let Some(host) = canonical_cdn_key_from_url(&stream.url)
            && let Some(&failures) = self.penalties.get(&host)
        {
            return failures;
        }
        0
    }
}

/// In-memory per-streamer CDN health tracker.
///
/// Keys are `(streamer_id, normalized_cdn_key)` where `normalized_cdn_key` is a
/// lowercased CDN name (from `StreamInfo.extras["cdn"]`) or URL host — never a
/// URL path, query string, or token.
#[derive(Debug, Default)]
pub struct CdnHealthRegistry {
    entries: DashMap<String, HashMap<String, CdnPenalty>>,
}

impl CdnHealthRegistry {
    /// Construct an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a CDN failure for `streamer_id` using the current monotonic clock.
    ///
    /// The cooldown starts at once, and the next live check settles whether it
    /// stays: [`Self::confirm_failures`] or [`Self::withdraw_unconfirmed`].
    ///
    /// Returns `Some((failures, cooldown))` when `cdn_key` is non-empty.
    pub fn record_failure(&self, streamer_id: &str, cdn_key: &str) -> Option<(u32, Duration)> {
        self.record_failure_at(streamer_id, cdn_key, Instant::now())
    }

    /// Record a CDN failure for `streamer_id` at an explicit `now` timestamp.
    ///
    /// Returns `Some((failures, cooldown))` when `cdn_key` is non-empty.
    pub fn record_failure_at(
        &self,
        streamer_id: &str,
        cdn_key: &str,
        now: Instant,
    ) -> Option<(u32, Duration)> {
        let key = normalize_cdn_key(cdn_key)?;

        let mut per_streamer = self.entries.entry(streamer_id.to_owned()).or_default();
        per_streamer.retain(|_, penalty| now < penalty.penalized_until);

        let existing = per_streamer.get(&key);
        let next_failures = existing.map_or(1, |existing| existing.failures.saturating_add(1));
        let before = existing.and_then(|existing| match existing.blame {
            Blame::Unconfirmed(before) => before,
            Blame::Confirmed => Some((existing.failures, existing.penalized_until)),
        });
        let cooldown = cooldown_for_failures(next_failures);
        let penalized_until = now.checked_add(cooldown).unwrap_or(now);

        per_streamer.insert(
            key,
            CdnPenalty {
                failures: next_failures,
                penalized_until,
                blame: Blame::Unconfirmed(before),
            },
        );
        Some((next_failures, cooldown))
    }

    /// The platform answered, so the connection works and the failures recorded
    /// for `streamer_id` so far are the CDNs' own.
    pub fn confirm_failures(&self, streamer_id: &str) {
        if let Some(mut per_streamer) = self.entries.get_mut(streamer_id) {
            for penalty in per_streamer.values_mut() {
                penalty.blame = Blame::Confirmed;
            }
        }
    }

    /// The platform could not be reached either, so take back the failures
    /// recorded for `streamer_id` since it last answered. Returns their CDNs.
    pub fn withdraw_unconfirmed(&self, streamer_id: &str) -> Vec<String> {
        let mut withdrawn = Vec::new();
        if let Some(mut per_streamer) = self.entries.get_mut(streamer_id) {
            per_streamer.retain(|cdn, penalty| {
                let Blame::Unconfirmed(before) = penalty.blame else {
                    return true;
                };
                withdrawn.push(cdn.clone());
                let Some((failures, penalized_until)) = before else {
                    return false;
                };
                *penalty = CdnPenalty {
                    failures,
                    penalized_until,
                    blame: Blame::Confirmed,
                };
                true
            });
        }
        withdrawn
    }

    /// Return all currently active CDN penalties for `streamer_id` using the
    /// current monotonic clock.
    #[must_use]
    pub fn active_penalties(&self, streamer_id: &str) -> CdnPenalties {
        self.active_penalties_at(streamer_id, Instant::now())
    }

    /// Return all currently active CDN penalties for `streamer_id` at an
    /// explicit `now` timestamp.
    #[must_use]
    pub fn active_penalties_at(&self, streamer_id: &str, now: Instant) -> CdnPenalties {
        let Some(per_streamer) = self.entries.get(streamer_id) else {
            return CdnPenalties::default();
        };

        let mut penalties = HashMap::new();
        for (cdn_key, penalty) in per_streamer.iter() {
            if now < penalty.penalized_until {
                penalties.insert(cdn_key.clone(), penalty.failures);
            }
        }
        CdnPenalties { penalties }
    }

    /// Clear any active penalty for a single `cdn_key` on `streamer_id` (e.g.
    /// once that CDN has delivered sustained media), leaving penalties on other
    /// CDNs for the same streamer intact.
    ///
    /// Returns `true` if an active (unexpired) cooldown entry was removed.
    pub fn clear_cdn(&self, streamer_id: &str, cdn_key: &str) -> bool {
        self.clear_cdn_at(streamer_id, cdn_key, Instant::now())
    }

    /// Clear any active penalty for a single `cdn_key` on `streamer_id` at an
    /// explicit `now` timestamp, returning `true` only if an active (unexpired)
    /// cooldown entry was removed.
    pub fn clear_cdn_at(&self, streamer_id: &str, cdn_key: &str, now: Instant) -> bool {
        let Some(key) = normalize_cdn_key(cdn_key) else {
            return false;
        };
        let mut cleared_active = false;
        self.entries.remove_if_mut(streamer_id, |_, per_streamer| {
            if let Some(removed) = per_streamer.remove(&key) {
                cleared_active = now < removed.penalized_until;
            }
            per_streamer.retain(|_, penalty| now < penalty.penalized_until);
            per_streamer.is_empty()
        });
        cleared_active
    }

    /// Clear all CDN penalties for `streamer_id` (e.g. after confirmed offline
    /// or streamer retirement).
    pub fn clear_streamer(&self, streamer_id: &str) {
        self.entries.remove(streamer_id);
    }
}

fn normalize_cdn_key(cdn_key: &str) -> Option<String> {
    let trimmed = cdn_key.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_ascii_lowercase())
}

fn cooldown_for_failures(failures: u32) -> Duration {
    match failures {
        0 | 1 => FIRST_FAILURE_COOLDOWN,
        2 => SECOND_FAILURE_COOLDOWN,
        _ => MAX_FAILURE_COOLDOWN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn penalties_are_isolated_per_streamer_escalate_match_preferences_and_expire() {
        let registry = CdnHealthRegistry::new();
        let t0 = Instant::now();

        // Blank keys are ignored.
        assert_eq!(registry.record_failure_at("s1", "  ", t0), None);
        assert!(registry.active_penalties_at("s1", t0).is_empty());

        // Single-streamer isolation, case normalization, and preference substring match.
        assert_eq!(
            registry.record_failure_at("s1", "WS-H5", t0),
            Some((1, Duration::from_secs(120)))
        );
        let snap = registry.active_penalties_at("s1", t0);
        assert_eq!(snap.get("ws-h5"), Some(1));
        assert!(snap.matches_preference("ws"));
        assert!(!snap.matches_preference("hw"));
        assert!(registry.active_penalties_at("s2", t0).is_empty());

        // First cooldown expires at +120s.
        assert!(
            registry
                .active_penalties_at("s1", t0 + Duration::from_secs(119))
                .contains("ws-h5")
        );
        assert!(
            registry
                .active_penalties_at("s1", t0 + Duration::from_secs(120))
                .is_empty()
        );

        // Consecutive failures within window escalate 120s -> 300s -> 600s cap.
        let t1 = t0 + Duration::from_secs(10);
        assert_eq!(
            registry.record_failure_at("s1", "ws-h5", t1),
            Some((2, Duration::from_secs(300)))
        );
        assert_eq!(registry.active_penalties_at("s1", t1).get("ws-h5"), Some(2));
        assert!(
            registry
                .active_penalties_at("s1", t1 + Duration::from_secs(299))
                .contains("ws-h5")
        );
        assert!(
            registry
                .active_penalties_at("s1", t1 + Duration::from_secs(300))
                .is_empty()
        );

        let t2 = t1 + Duration::from_secs(10);
        assert_eq!(
            registry.record_failure_at("s1", "ws-h5", t2),
            Some((3, Duration::from_secs(600)))
        );
        assert_eq!(
            registry.record_failure_at("s1", "ws-h5", t2),
            Some((4, Duration::from_secs(600)))
        );
        assert_eq!(registry.active_penalties_at("s1", t2).get("ws-h5"), Some(4));
        assert!(
            registry
                .active_penalties_at("s1", t2 + Duration::from_secs(599))
                .contains("ws-h5")
        );
        assert!(
            registry
                .active_penalties_at("s1", t2 + Duration::from_secs(600))
                .is_empty()
        );

        // Clearing one active CDN returns true, preserves other penalized CDNs,
        // and returns false for missing, blank, or already-expired entries.
        assert_eq!(
            registry.record_failure_at("s1", "hw-h5", t2),
            Some((1, Duration::from_secs(120)))
        );
        assert!(registry.clear_cdn_at("s1", "HW-H5", t2));
        assert!(!registry.clear_cdn_at("s1", "HW-H5", t2));
        assert!(!registry.clear_cdn_at("s1", "  ", t2));
        let active = registry.active_penalties_at("s1", t2);
        assert!(!active.contains("hw-h5"));
        assert_eq!(active.get("ws-h5"), Some(4));
        assert!(!registry.clear_cdn_at("s1", "ws-h5", t2 + Duration::from_secs(600)));

        // Only failures since the last confirmation are withdrawn, and a CDN
        // that was cooling down before them goes back to that cooldown.
        registry.record_failure_at("s1", "ws-h5", t2);
        registry.confirm_failures("s1");
        registry.record_failure_at("s1", "ws-h5", t2);
        registry.record_failure_at("s1", "ws-h5", t2);
        registry.record_failure_at("s1", "tct", t2);
        let mut withdrawn = registry.withdraw_unconfirmed("s1");
        withdrawn.sort();
        assert_eq!(withdrawn, ["tct", "ws-h5"]);
        let active = registry.active_penalties_at("s1", t2);
        assert_eq!((active.len(), active.get("ws-h5")), (1, Some(1)));
        assert!(registry.withdraw_unconfirmed("s1").is_empty());

        // Clearing the streamer drops everything for that streamer.
        registry.record_failure_at("s1", "ws-h5", t2);
        registry.clear_streamer("s1");
        assert!(registry.active_penalties_at("s1", t2).is_empty());
    }
}
