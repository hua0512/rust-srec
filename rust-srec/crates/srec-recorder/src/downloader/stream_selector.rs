//! Stream selector for choosing the best stream from available options.
//!
//! This module provides filtering and sorting logic to select the optimal
//! stream based on user preferences (quality, format, CDN, bitrate, etc.).

use super::cdn_health::CdnPenalties;
use platforms_parser::media::{StreamFormat, StreamInfo, formats::MediaFormat};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use tracing::debug;

/// Maximum total URLs (primary + backup sources) assembled into a single
/// recording attempt's multi-source pool.
pub const MAX_ATTEMPT_SOURCES: usize = 4;

/// Availability of alternate same-quality CDNs beyond the primary stream.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AlternateCdnAvailability {
    /// Only one CDN (or no identifiable alternate CDN) at the selected quality.
    #[default]
    None,
    /// Alternate same-quality CDNs exist, and all of them were bundled into
    /// the current attempt's multi-source pool (`streams` / `fallback_urls`).
    /// Single-URL engines (FFmpeg, Streamlink) can still fail over via a fresh
    /// re-probe; Mesio already tries every bundled source at startup.
    BundledOnly,
    /// At least one same-quality alternate CDN was not bundled into the
    /// current attempt's pool (lazy `get_url()`, `needs_resolution`,
    /// incompatible headers, or beyond [`MAX_ATTEMPT_SOURCES`]). Eligible for
    /// bounded immediate re-probe on zero-media startup failure on every engine.
    UntriedAvailable,
}

/// Extract the canonical lowercase CDN key for `stream` (`extras["cdn"]` if
/// present and non-empty, otherwise the URL's lowercase host). Never includes
/// paths, query parameters, or tokens.
///
/// The key identifies the server only once the stream is resolved. Before that
/// it is the CDN to ask the platform for, and the platform may answer with
/// another one.
#[must_use]
pub fn canonical_cdn_key(stream: &StreamInfo) -> Option<String> {
    if let Some(cdn) = stream
        .extras
        .as_ref()
        .and_then(|e| e.get("cdn"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(cdn.to_ascii_lowercase());
    }
    canonical_cdn_key_from_url(&stream.url)
}

/// Extract a canonical lowercase host key from a stream URL.
#[must_use]
pub fn canonical_cdn_key_from_url(url: &str) -> Option<String> {
    srec_core::utils::url::extract_host(url)
        .map(|h| h.trim().to_ascii_lowercase())
        .filter(|h| !h.is_empty())
}

/// A configured CDN name in lowercase. An entry pasted as a URL stands for its
/// host.
fn normalized_cdn_entry(entry: &str) -> String {
    canonical_cdn_key_from_url(entry).unwrap_or_else(|| entry.to_lowercase())
}

fn normalized_camera(stream: &StreamInfo) -> Option<String> {
    stream
        .extras
        .as_ref()
        .and_then(|e| e.get("camera"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
}

fn normalized_dr_type(stream: &StreamInfo) -> Option<String> {
    stream
        .extras
        .as_ref()
        .and_then(|e| e.get("dr_type"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("sdr"))
        .map(str::to_ascii_lowercase)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct QualityTierKey {
    is_audio_only: bool,
    quality: String,
    bitrate: u64,
    camera: Option<String>,
    dr_type: Option<String>,
}

impl QualityTierKey {
    fn from_stream(stream: &StreamInfo) -> Self {
        Self {
            is_audio_only: stream.is_audio_only,
            quality: stream.quality.trim().to_lowercase(),
            bitrate: stream.bitrate,
            camera: normalized_camera(stream),
            dr_type: normalized_dr_type(stream),
        }
    }
}

/// Whether both streams carry the same picture at the same quality, so that one
/// can replace the other without a downgrade.
pub(crate) fn is_same_quality(a: &StreamInfo, b: &StreamInfo) -> bool {
    QualityTierKey::from_stream(a) == QualityTierKey::from_stream(b)
}

/// Strict compatibility key defining which sibling [`StreamInfo`] variants may
/// safely share one engine session's multi-source pool.
#[derive(Debug, Clone, PartialEq)]
pub struct VariantGroupKey {
    pub stream_format: StreamFormat,
    pub media_format: MediaFormat,
    pub is_audio_only: bool,
    pub codec: String,
    pub quality: String,
    pub bitrate: u64,
    pub camera: Option<String>,
    pub dr_type: Option<String>,
    pub extra_headers: Vec<(String, String)>,
    pub host_header: Option<String>,
    pub bili_drm: Option<serde_json::Value>,
}

impl VariantGroupKey {
    #[must_use]
    pub fn from_stream(stream: &StreamInfo) -> Self {
        let mut extra_headers = Vec::new();
        let mut host_header = None;
        let mut bili_drm = None;

        if let Some(extras) = stream.extras.as_ref() {
            if let Some(headers) = extras.get("headers").and_then(|v| v.as_object()) {
                for (k, v) in headers {
                    if let Some(val) = v.as_str() {
                        extra_headers.push((k.to_ascii_lowercase(), val.to_owned()));
                    }
                }
                extra_headers.sort();
            }
            host_header = extras
                .get("host_header")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            bili_drm = extras.get("bili_drm").cloned();
        }

        Self {
            stream_format: stream.stream_format,
            media_format: stream.media_format,
            is_audio_only: stream.is_audio_only,
            codec: stream.codec.trim().to_ascii_lowercase(),
            quality: stream.quality.trim().to_lowercase(),
            bitrate: stream.bitrate,
            camera: normalized_camera(stream),
            dr_type: normalized_dr_type(stream),
            extra_headers,
            host_header,
            bili_drm,
        }
    }
}

fn is_http_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.len() > 8
        && (trimmed[..7].eq_ignore_ascii_case("http://")
            || trimmed[..8].eq_ignore_ascii_case("https://"))
}

/// Classify whether admissible `candidates` contain alternate same-quality CDNs
/// beyond the primary stream in `selected_streams`, and whether any of them
/// were not already covered by `selected_streams` and their `fallback_urls`.
///
/// `substituted_cdns` are the keys the platform answered with another CDN when
/// it was asked for them, so they offer no server of their own.
#[must_use]
pub fn classify_alternate_cdns(
    selected_streams: &[StreamInfo],
    candidates: &[&StreamInfo],
    substituted_cdns: &HashSet<String>,
) -> AlternateCdnAvailability {
    let Some(primary) = selected_streams.first() else {
        return AlternateCdnAvailability::None;
    };
    let primary_quality = QualityTierKey::from_stream(primary);
    let primary_cdn = canonical_cdn_key(primary);

    let mut bundled_cdns = HashSet::new();
    let mut bundled_hosts = Vec::new();
    for stream in selected_streams {
        if let Some(cdn) = canonical_cdn_key(stream) {
            bundled_cdns.insert(cdn);
        }
        if let Some(host) = canonical_cdn_key_from_url(&stream.url) {
            bundled_cdns.insert(host.clone());
            bundled_hosts.push(host);
        }
        for url in &stream.fallback_urls {
            if let Some(host) = canonical_cdn_key_from_url(url) {
                bundled_cdns.insert(host.clone());
                bundled_hosts.push(host);
            }
        }
    }

    let mut saw_alternate = false;
    for candidate in candidates {
        if QualityTierKey::from_stream(candidate) != primary_quality {
            continue;
        }
        let Some(cdn) = canonical_cdn_key(candidate) else {
            continue;
        };
        if primary_cdn.as_deref() == Some(cdn.as_str()) || substituted_cdns.contains(&cdn) {
            continue;
        }
        saw_alternate = true;
        let covered = bundled_cdns.contains(&cdn)
            || bundled_hosts.iter().any(|host| {
                host == &cdn
                    || host
                        .strip_prefix(cdn.as_str())
                        .is_some_and(|rest| rest.starts_with('.'))
            });
        if !covered {
            return AlternateCdnAvailability::UntriedAvailable;
        }
    }

    if saw_alternate {
        AlternateCdnAvailability::BundledOnly
    } else {
        AlternateCdnAvailability::None
    }
}

/// Configuration for stream selection preferences.
///
/// Quality names vary by platform:
/// - Chinese platforms (Huya, Douyu, Bilibili): "原画", "蓝光", "超清", "高清", "流畅"
/// - Western platforms (Twitch, YouTube): "1080p60", "1080p", "720p60", "720p", "480p", "360p"
/// - Some platforms use descriptive names: "source", "high", "medium", "low"
///
/// Configure platform-specific quality preferences at the platform or template level.
/// The matching uses substring matching, so "1080" will match "1080p", "1080p60", etc.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StreamSelectionConfig {
    /// Preferred stream formats in order of preference.
    /// None or empty means accept any format.
    pub preferred_formats: Option<Vec<StreamFormat>>,
    /// Preferred media formats in order of preference.
    /// Empty means accept any format.
    pub preferred_media_formats: Vec<MediaFormat>,
    /// Preferred quality levels in order of preference.
    /// Uses substring matching - "1080" matches "1080p", "1080p60", etc.
    /// Platform-specific examples:
    /// - Chinese: ["原画", "蓝光", "超清", "高清"]
    /// - Western: ["source", "1080p", "720p", "480p"]
    ///   Empty means accept any quality (falls back to bitrate/priority sorting).
    pub preferred_qualities: Vec<String>,
    /// Preferred CDN providers in order of preference.
    /// Empty means accept any CDN.
    pub preferred_cdns: Vec<String>,
    /// Blacklisted CDN providers that should be excluded.
    /// Streams from these CDNs will be filtered out entirely.
    /// Uses substring matching (case-insensitive).
    pub blacklisted_cdns: Vec<String>,
    /// Minimum bitrate in bits per second (0 = no minimum).
    pub min_bitrate: u64,
    /// Maximum bitrate in bits per second (0 = no maximum).
    pub max_bitrate: u64,
}

impl StreamSelectionConfig {
    /// Merge another config into this one, with the other config taking precedence.
    ///
    /// Non-empty/non-zero values from `other` override values from `self`.
    /// This supports the layered config hierarchy (global → platform → template → streamer).
    #[must_use]
    pub fn merge(&self, other: &Self) -> Self {
        Self {
            // Use other's formats if specified AND non-empty, otherwise keep self's
            preferred_formats: match &other.preferred_formats {
                Some(formats) if !formats.is_empty() => other.preferred_formats.clone(),
                _ => self.preferred_formats.clone(),
            },
            preferred_media_formats: if other.preferred_media_formats.is_empty() {
                self.preferred_media_formats.clone()
            } else {
                other.preferred_media_formats.clone()
            },
            preferred_qualities: if other.preferred_qualities.is_empty() {
                self.preferred_qualities.clone()
            } else {
                other.preferred_qualities.clone()
            },
            preferred_cdns: if other.preferred_cdns.is_empty() {
                self.preferred_cdns.clone()
            } else {
                other.preferred_cdns.clone()
            },
            // Blacklists are combined (union) rather than replaced
            // This ensures child configs can add to parent blacklists
            blacklisted_cdns: {
                let mut combined = self.blacklisted_cdns.clone();
                for cdn in &other.blacklisted_cdns {
                    if !combined.contains(cdn) {
                        combined.push(cdn.clone());
                    }
                }
                combined
            },
            // Use other's bitrate limits if non-zero
            min_bitrate: if other.min_bitrate > 0 {
                other.min_bitrate
            } else {
                self.min_bitrate
            },
            max_bitrate: if other.max_bitrate > 0 {
                other.max_bitrate
            } else {
                self.max_bitrate
            },
        }
    }
}

/// Stream selector for choosing the best stream.
pub struct StreamSelector {
    config: StreamSelectionConfig,
    normalized_qualities: Vec<String>,
    normalized_preferred_cdns: Vec<String>,
    normalized_blacklisted_cdns: Vec<String>,
}

impl StreamSelector {
    /// Create a new stream selector with default configuration.
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(StreamSelectionConfig::default())
    }

    /// Create a new stream selector with custom configuration.
    #[must_use]
    pub fn with_config(config: StreamSelectionConfig) -> Self {
        let normalized_qualities = config
            .preferred_qualities
            .iter()
            .map(|q| q.trim().to_lowercase())
            .collect();
        let normalized_preferred_cdns = config
            .preferred_cdns
            .iter()
            .map(|cdn| normalized_cdn_entry(cdn))
            .collect();
        let normalized_blacklisted_cdns = config
            .blacklisted_cdns
            .iter()
            .map(|cdn| normalized_cdn_entry(cdn))
            .collect();
        Self {
            config,
            normalized_qualities,
            normalized_preferred_cdns,
            normalized_blacklisted_cdns,
        }
    }

    /// Select the best stream from the available streams.
    ///
    /// Returns the best matching stream, or None if no streams match the criteria.
    #[must_use]
    pub fn select_best<'a>(&self, streams: &'a [StreamInfo]) -> Option<&'a StreamInfo> {
        self.sort_candidates(streams).first().copied()
    }

    /// Sort candidates by preference.
    #[must_use]
    pub fn sort_candidates<'a>(&self, streams: &'a [StreamInfo]) -> Vec<&'a StreamInfo> {
        if streams.is_empty() {
            return Vec::new();
        }

        // Hard excludes, applied before any preference is scored: blacklisted
        // CDNs and opt-in-only streams the format preference does not select.
        let eligible: Vec<&StreamInfo> = streams
            .iter()
            .filter(|s| self.admits(s) && !self.is_cdn_blacklisted(s))
            .collect();

        if eligible.is_empty() {
            return Vec::new();
        }

        // Filter streams based on criteria (bitrate, etc.)
        let filtered: Vec<&StreamInfo> = eligible
            .iter()
            .filter(|s| self.matches_criteria(s))
            .copied()
            .collect();

        // If no streams match criteria, fall back to non-blacklisted streams
        let candidates = if filtered.is_empty() {
            debug!(
                available = eligible.len(),
                min_bitrate = self.config.min_bitrate,
                max_bitrate = self.config.max_bitrate,
                "stream selection fallback (no candidates matched criteria)"
            );
            eligible
        } else {
            filtered
        };

        // Sort by preference and return the best one
        let mut sorted = candidates;
        sorted.sort_by_cached_key(|s| self.stream_sort_key(s));

        sorted
    }

    /// Sort candidates by preference while grouping same-quality variants
    /// contiguously and applying ephemeral per-streamer CDN cooldown penalties
    /// **strictly within each quality tier**.
    ///
    /// Quality tier dominance is derived from the baseline (unpenalized) sort
    /// order so:
    /// - when no CDN is penalized, index `0` is identical to `sort_candidates`,
    ///   and subsequent entries exhaust every CDN at the top quality tier
    ///   before falling back to lower qualities (e.g., if `get_url()` fails);
    /// - when CDNs are cooling down, healthy CDNs overtake penalized CDNs only
    ///   within the same quality tier — never downgrading quality even when
    ///   `preferred_qualities` is empty;
    /// - penalties never exclude candidates, keeping a sole CDN selectable.
    #[must_use]
    pub fn sort_candidates_with_penalties<'a>(
        &self,
        streams: &'a [StreamInfo],
        penalized_cdns: &CdnPenalties,
    ) -> Vec<&'a StreamInfo> {
        let baseline = self.sort_candidates(streams);
        if baseline.len() <= 1 {
            return baseline;
        }

        let mut quality_tiers: HashMap<QualityTierKey, usize> = HashMap::new();
        for stream in &baseline {
            let next_tier = quality_tiers.len();
            quality_tiers
                .entry(QualityTierKey::from_stream(stream))
                .or_insert(next_tier);
        }

        let mut indexed: Vec<(usize, &StreamInfo)> = baseline.into_iter().enumerate().collect();
        indexed.sort_by_key(|&(baseline_rank, stream)| {
            let quality_tier = quality_tiers
                .get(&QualityTierKey::from_stream(stream))
                .copied()
                .unwrap_or(usize::MAX);
            let penalty = penalized_cdns.penalty_for_stream(stream);
            (quality_tier, penalty, baseline_rank)
        });
        indexed.into_iter().map(|(_, s)| s).collect()
    }

    /// Assemble the single-attempt multi-source stream list `[primary, ...siblings]`
    /// from the resolved `primary` stream and the remaining sorted candidates.
    ///
    /// Only already-ready (`StreamInfo::is_ready`), HTTP(S), non-blacklisted
    /// siblings matching `primary`'s [`VariantGroupKey`] are appended, capped
    /// at [`MAX_ATTEMPT_SOURCES`] total distinct URLs.
    #[must_use]
    pub fn assemble_attempt_streams(
        &self,
        mut primary: StreamInfo,
        remaining_candidates: &[&StreamInfo],
    ) -> Vec<StreamInfo> {
        let mut seen_urls = HashSet::new();
        if !primary.url.is_empty() {
            seen_urls.insert(primary.url.clone());
        }

        let mut filtered_primary_fallbacks = Vec::new();
        for url in std::mem::take(&mut primary.fallback_urls) {
            if seen_urls.len() >= MAX_ATTEMPT_SOURCES {
                break;
            }
            if is_http_url(&url) && !self.is_url_blacklisted(&url) && seen_urls.insert(url.clone())
            {
                filtered_primary_fallbacks.push(url);
            }
        }
        primary.fallback_urls = filtered_primary_fallbacks;

        let primary_key = VariantGroupKey::from_stream(&primary);
        let primary_is_http = is_http_url(&primary.url);
        let mut result = vec![primary];

        if !primary_is_http || seen_urls.len() >= MAX_ATTEMPT_SOURCES {
            return result;
        }

        for candidate in remaining_candidates {
            if seen_urls.len() >= MAX_ATTEMPT_SOURCES {
                break;
            }
            if !candidate.is_ready() || !is_http_url(&candidate.url) {
                continue;
            }
            if VariantGroupKey::from_stream(candidate) != primary_key {
                continue;
            }
            if self.is_url_blacklisted(&candidate.url) || !seen_urls.insert(candidate.url.clone()) {
                continue;
            }

            let mut sibling = (*candidate).clone();
            let mut sibling_fallbacks = Vec::new();
            for url in std::mem::take(&mut sibling.fallback_urls) {
                if seen_urls.len() >= MAX_ATTEMPT_SOURCES {
                    break;
                }
                if is_http_url(&url)
                    && !self.is_url_blacklisted(&url)
                    && seen_urls.insert(url.clone())
                {
                    sibling_fallbacks.push(url);
                }
            }
            sibling.fallback_urls = sibling_fallbacks;
            result.push(sibling);
        }

        result
    }

    /// Check whether the host of a raw URL matches any configured
    /// `blacklisted_cdns` entry. Signed query strings and paths can contain any
    /// short name by chance, so only the host counts.
    #[must_use]
    pub fn is_url_blacklisted(&self, url: &str) -> bool {
        if self.normalized_blacklisted_cdns.is_empty() {
            return false;
        }
        canonical_cdn_key_from_url(url).is_some_and(|host| {
            self.normalized_blacklisted_cdns
                .iter()
                .any(|blacklisted| host.contains(blacklisted.as_str()))
        })
    }

    /// Whether `stream` may be chosen at all. A stream marked
    /// [`StreamInfo::format_opt_in`] is admitted only when its format is the
    /// first preferred format; ranking it below other formats would not be
    /// enough, because quality and CDN preferences are scored before format.
    #[must_use]
    pub fn admits(&self, stream: &StreamInfo) -> bool {
        !stream.format_opt_in
            || self
                .config
                .preferred_formats
                .as_deref()
                .and_then(<[StreamFormat]>::first)
                == Some(&stream.stream_format)
    }

    /// Check if a stream matches the selection criteria.
    #[inline]
    fn matches_criteria(&self, stream: &StreamInfo) -> bool {
        // Check bitrate constraints
        if self.config.min_bitrate > 0 && stream.bitrate < self.config.min_bitrate {
            return false;
        }
        if self.config.max_bitrate > 0 && stream.bitrate > self.config.max_bitrate {
            return false;
        }

        true
    }

    /// Compute the composite sort key for a candidate stream (lower is better).
    fn stream_sort_key(
        &self,
        stream: &StreamInfo,
    ) -> (usize, usize, usize, usize, u32, std::cmp::Reverse<u64>) {
        // Priority Order:
        // 1. Quality Preference
        // 2. CDN Preference
        // 3. Format Preference
        // 4. Media Format Preference
        // 5. Priority Field (lower value = higher priority)
        // 6. Bitrate (higher value = better)
        (
            self.quality_score(stream),
            self.cdn_score(stream),
            self.format_score(stream),
            self.media_format_score(stream),
            stream.priority,
            std::cmp::Reverse(stream.bitrate),
        )
    }

    /// Get the format preference score (lower is better).
    fn format_score(&self, stream: &StreamInfo) -> usize {
        match &self.config.preferred_formats {
            Some(formats) if !formats.is_empty() => formats
                .iter()
                .position(|f| f == &stream.stream_format)
                .unwrap_or(usize::MAX),
            // No preference or empty list -> equal score
            _ => 0,
        }
    }

    /// Get the media format preference score (lower is better).
    fn media_format_score(&self, stream: &StreamInfo) -> usize {
        if self.config.preferred_media_formats.is_empty() {
            return 0;
        }

        self.config
            .preferred_media_formats
            .iter()
            .position(|f| f == &stream.media_format)
            .unwrap_or(usize::MAX)
    }

    /// Get the quality preference score (lower is better).
    ///
    /// Uses case-insensitive substring matching to handle platform variations.
    /// A blank quality on either side matches nothing, because every string
    /// contains the empty string.
    fn quality_score(&self, stream: &StreamInfo) -> usize {
        if self.normalized_qualities.is_empty() {
            return 0;
        }

        let trimmed = stream.quality.trim();
        if trimmed.is_empty() {
            return usize::MAX;
        }
        let stream_quality_lower = trimmed.to_lowercase();

        self.normalized_qualities
            .iter()
            .position(|pref_lower| {
                // Check both directions for flexibility
                !pref_lower.is_empty()
                    && (stream_quality_lower.contains(pref_lower.as_str())
                        || pref_lower.contains(stream_quality_lower.as_str()))
            })
            .unwrap_or(usize::MAX)
    }

    /// Extract the CDN identifier from stream extras or fall back to the URL's
    /// host. Returns a reference when possible to avoid allocation.
    #[inline]
    fn get_cdn_source<'a>(&self, stream: &'a StreamInfo) -> Cow<'a, str> {
        stream
            .extras
            .as_ref()
            .and_then(|e| e.get("cdn"))
            .and_then(|v| v.as_str())
            .map(Cow::Borrowed)
            .unwrap_or_else(|| {
                Cow::Owned(canonical_cdn_key_from_url(&stream.url).unwrap_or_default())
            })
    }

    /// Get the CDN preference score (lower is better).
    fn cdn_score(&self, stream: &StreamInfo) -> usize {
        if self.normalized_preferred_cdns.is_empty() {
            // A neutral score leaves ordering to the other stream preferences.
            return 0;
        }

        let cdn_lower = self.get_cdn_source(stream).to_lowercase();
        self.normalized_preferred_cdns
            .iter()
            .position(|c| cdn_lower.contains(c.as_str()))
            .unwrap_or(usize::MAX)
    }

    /// Check if a stream's CDN is blacklisted.
    /// Uses case-insensitive substring matching.
    /// Falls back to the URL's host if CDN info is not available in extras.
    fn is_cdn_blacklisted(&self, stream: &StreamInfo) -> bool {
        if self.normalized_blacklisted_cdns.is_empty() {
            return false;
        }

        let cdn_lower = self.get_cdn_source(stream).to_lowercase();
        self.normalized_blacklisted_cdns
            .iter()
            .any(|blacklisted| cdn_lower.contains(blacklisted.as_str()))
    }
}

impl Default for StreamSelector {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_stream(
        url: &str,
        format: StreamFormat,
        quality: &str,
        bitrate: u64,
        priority: u32,
    ) -> StreamInfo {
        StreamInfo {
            url: url.to_string(),
            stream_format: format,
            media_format: MediaFormat::Flv,
            quality: quality.to_string(),
            bitrate,
            priority,
            extras: None,
            codec: "h264".to_string(),
            fps: 30.0,
            is_headers_needed: false,
            is_audio_only: false,
            format_opt_in: false,
            fallback_urls: Vec::new(),
            needs_resolution: false,
            expires_at: None,
        }
    }

    // ========== StreamSelectionConfig::merge tests ==========

    /// A set field overrides the base; an empty list (`None` or `Some(vec![])`,
    /// as deserialized from `"preferred_formats": []`) or a zero bitrate inherits it.
    #[test]
    fn merge_overrides_set_fields_and_inherits_empty_or_zero_ones() {
        let base = StreamSelectionConfig {
            preferred_formats: Some(vec![StreamFormat::Flv]),
            preferred_qualities: vec!["1080p".to_string()],
            preferred_cdns: vec!["cdn1".to_string()],
            min_bitrate: 1000,
            max_bitrate: 5000,
            ..Default::default()
        };
        let other = StreamSelectionConfig {
            preferred_formats: Some(vec![StreamFormat::Hls]),
            preferred_qualities: vec![],
            preferred_cdns: vec![],
            min_bitrate: 0,
            max_bitrate: 8000,
            ..Default::default()
        };

        let merged = base.merge(&other);

        assert_eq!(merged.preferred_formats, Some(vec![StreamFormat::Hls]));
        assert_eq!(merged.preferred_qualities, vec!["1080p".to_string()]);
        assert_eq!(merged.preferred_cdns, vec!["cdn1".to_string()]);
        assert_eq!(merged.min_bitrate, 1000);
        assert_eq!(merged.max_bitrate, 8000);

        let base = StreamSelectionConfig {
            preferred_formats: Some(vec![StreamFormat::Flv, StreamFormat::Hls]),
            preferred_qualities: vec!["1080p".to_string(), "720p".to_string()],
            ..Default::default()
        };
        let other = StreamSelectionConfig {
            preferred_formats: Some(vec![]),
            preferred_qualities: vec![],
            ..Default::default()
        };

        let merged = base.merge(&other);

        assert_eq!(
            merged.preferred_formats,
            Some(vec![StreamFormat::Flv, StreamFormat::Hls])
        );
        assert_eq!(
            merged.preferred_qualities,
            vec!["1080p".to_string(), "720p".to_string()]
        );
    }

    // ========== StreamSelector tests ==========

    /// A TikTok-shaped room: FLV/HLS plus opt-in DASH variants, where
    /// "Original" exists only as DASH.
    fn rooms_with_opt_in_dash() -> Vec<StreamInfo> {
        let stream = |url: &str, format, media, quality: &str, bitrate, priority| {
            StreamInfo::builder(url, format, media)
                .quality(quality)
                .bitrate(bitrate)
                .priority(priority)
                .format_opt_in(format == StreamFormat::Dash)
                .build()
        };
        vec![
            stream(
                "https://pull-flv.example.com/hd.flv",
                StreamFormat::Flv,
                MediaFormat::Flv,
                "720p",
                1_800_000,
                97,
            ),
            stream(
                "https://pull-hls.example.com/hd/index.m3u8",
                StreamFormat::Hls,
                MediaFormat::Ts,
                "720p",
                1_800_000,
                97,
            ),
            stream(
                "https://pull-flv.example.com/sd.flv",
                StreamFormat::Flv,
                MediaFormat::Flv,
                "540p",
                1_000_000,
                98,
            ),
            stream(
                "https://pull-cmaf.example.com/origin/index.mpd",
                StreamFormat::Dash,
                MediaFormat::Fmp4,
                "Original",
                4_000_000,
                90,
            ),
            stream(
                "https://pull-cmaf.example.com/hd/index.mpd",
                StreamFormat::Dash,
                MediaFormat::Fmp4,
                "720p",
                1_800_000,
                97,
            ),
        ]
    }

    fn pick(config: StreamSelectionConfig) -> (StreamFormat, String) {
        let streams = rooms_with_opt_in_dash();
        let best = StreamSelector::with_config(config)
            .select_best(&streams)
            .cloned()
            .unwrap();
        (best.stream_format, best.quality)
    }

    fn formats(formats: &[StreamFormat]) -> Option<Vec<StreamFormat>> {
        Some(formats.to_vec())
    }

    #[test]
    fn opt_in_dash_never_wins_without_dash_first() {
        let flv_720 = (StreamFormat::Flv, "720p".to_string());
        let cases = [
            StreamSelectionConfig::default(),
            // "Original" exists only as DASH: quality is scored before
            // format, but DASH is excluded before any scoring.
            StreamSelectionConfig {
                preferred_qualities: vec!["Original".into()],
                ..Default::default()
            },
            StreamSelectionConfig {
                preferred_cdns: vec!["pull-cmaf".into()],
                ..Default::default()
            },
            StreamSelectionConfig {
                preferred_formats: formats(&[StreamFormat::Flv]),
                preferred_qualities: vec!["Original".into()],
                ..Default::default()
            },
            // DASH listed, but not first: FLV still wins.
            StreamSelectionConfig {
                preferred_formats: formats(&[StreamFormat::Flv, StreamFormat::Dash]),
                preferred_qualities: vec!["Original".into()],
                ..Default::default()
            },
            // Only the DASH Original meets the bitrate floor; the fallback
            // to streams outside the criteria still excludes DASH.
            StreamSelectionConfig {
                min_bitrate: 3_000_000,
                ..Default::default()
            },
        ];
        for config in cases {
            assert_eq!(pick(config.clone()), flv_720, "{config:?}");
            let streams = rooms_with_opt_in_dash();
            assert!(
                StreamSelector::with_config(config)
                    .sort_candidates(&streams)
                    .iter()
                    .all(|s| s.stream_format != StreamFormat::Dash)
            );
        }

        let hls_first = StreamSelectionConfig {
            preferred_formats: formats(&[StreamFormat::Hls, StreamFormat::Dash]),
            preferred_qualities: vec!["Original".into()],
            ..Default::default()
        };
        assert_eq!(pick(hls_first), (StreamFormat::Hls, "720p".to_string()));
    }

    #[test]
    fn opt_in_dash_is_chosen_when_dash_is_the_first_preferred_format() {
        let dash_first = StreamSelectionConfig {
            preferred_formats: formats(&[StreamFormat::Dash]),
            ..Default::default()
        };
        assert_eq!(
            pick(dash_first.clone()),
            (StreamFormat::Dash, "Original".to_string())
        );
        // A tie on quality is broken by the format preference.
        assert_eq!(
            pick(StreamSelectionConfig {
                preferred_formats: formats(&[StreamFormat::Dash, StreamFormat::Flv]),
                preferred_qualities: vec!["720p".into()],
                ..Default::default()
            }),
            (StreamFormat::Dash, "720p".to_string())
        );
        // Quality is still scored before format.
        assert_eq!(
            pick(StreamSelectionConfig {
                preferred_qualities: vec!["540p".into()],
                ..dash_first
            }),
            (StreamFormat::Flv, "540p".to_string())
        );
    }

    #[test]
    fn dash_without_opt_in_competes_normally() {
        // Streamlink's DASH streams are not opt-in and keep being ranked by
        // priority like any other format.
        let streams = vec![
            create_test_stream(
                "http://example.com/stream.flv",
                StreamFormat::Flv,
                "1080p",
                5000000,
                2,
            ),
            create_test_stream(
                "http://example.com/stream.mpd",
                StreamFormat::Dash,
                "1080p",
                5000000,
                1,
            ),
        ];
        let best = StreamSelector::new().select_best(&streams).unwrap();
        assert_eq!(best.stream_format, StreamFormat::Dash);
    }

    /// Each case's preferred stream has the lower bitrate, so it can only win
    /// on its quality score. A preference no stream matches leaves the choice
    /// to bitrate. Both stream orders are tried, so list position cannot decide.
    #[test]
    fn preferred_quality_beats_a_higher_bitrate() {
        let cases: [(&[&str], [&str; 2], &str); 5] = [
            // List order: the first preference that any stream matches wins.
            (&["720p", "1080p"], ["1080p", "720p"], "720p"),
            (&["4K", "720p", "1080p"], ["1080p", "720p"], "720p"),
            (&["SOURCE"], ["1080p", "Source"], "Source"),
            // A CJK preference matches inside a longer platform label.
            (&["原画", "蓝光"], ["超清", "蓝光4M"], "蓝光4M"),
            // Nothing matches: the higher bitrate wins.
            (&["4K"], ["1080p", "720p"], "1080p"),
        ];
        for (preferences, [higher, lower], expected) in cases {
            let selector = StreamSelector::with_config(StreamSelectionConfig {
                preferred_qualities: preferences.iter().map(|q| q.to_string()).collect(),
                ..Default::default()
            });
            let mut streams = [
                create_test_stream("http://a/high", StreamFormat::Flv, higher, 8_000_000, 1),
                create_test_stream("http://a/low", StreamFormat::Flv, lower, 2_000_000, 1),
            ];
            for _ in 0..2 {
                assert_eq!(
                    selector.select_best(&streams).unwrap().quality,
                    expected,
                    "{preferences:?}"
                );
                streams.reverse();
            }
        }
    }

    /// The other stream has the higher bitrate, so it wins whenever a blank
    /// quality on either side counts as a match.
    #[test]
    fn blank_quality_does_not_match_a_preference() {
        let cases: [(&[&str], &str); 3] = [
            // An unlabelled stream.
            (&["1080p"], ""),
            (&["1080p 60fps"], " "),
            // A blank entry in the preference list.
            (&["", " ", "1080p"], "720p"),
        ];
        for (preferences, other) in cases {
            let selector = StreamSelector::with_config(StreamSelectionConfig {
                preferred_qualities: preferences.iter().map(|q| q.to_string()).collect(),
                ..Default::default()
            });
            let streams = [
                create_test_stream("http://a/other", StreamFormat::Flv, other, 8_000_000, 1),
                create_test_stream("http://a/1080p", StreamFormat::Flv, "1080p", 2_000_000, 1),
            ];
            assert_eq!(
                selector.select_best(&streams).unwrap().quality,
                "1080p",
                "{preferences:?} vs {other:?}"
            );
        }
    }

    /// Each case's expected stream would lose without the bitrate limits.
    #[test]
    fn bitrate_limits_exclude_streams_unless_none_qualify() {
        let streams = [
            create_test_stream("http://a/720p", StreamFormat::Flv, "720p", 3_000_000, 1),
            create_test_stream("http://a/1080p", StreamFormat::Flv, "1080p", 5_000_000, 2),
        ];
        let cases = [
            // The minimum overrides the quality preference.
            (4_000_000, 0, vec!["720p".to_string()], "1080p"),
            // The maximum overrides the higher bitrate.
            (0, 4_000_000, vec![], "720p"),
            // Nothing qualifies, so every stream competes again.
            (10_000_000, 0, vec!["720p".to_string()], "720p"),
        ];
        for (min_bitrate, max_bitrate, preferred_qualities, expected) in cases {
            let selector = StreamSelector::with_config(StreamSelectionConfig {
                min_bitrate,
                max_bitrate,
                preferred_qualities,
                ..Default::default()
            });
            assert_eq!(
                selector.select_best(&streams).unwrap().quality,
                expected,
                "min={min_bitrate} max={max_bitrate}"
            );
        }
    }

    #[test]
    fn test_select_best_cdn_priority_over_format() {
        // Test that preferred CDN is selected even if it's not the preferred format
        // Default config should have no preference for format, but we set one here to test priority
        let config = StreamSelectionConfig {
            preferred_cdns: vec!["akm".to_string()],
            preferred_formats: Some(vec![StreamFormat::Flv]), // FLV preferred
            ..Default::default()
        };
        let selector = StreamSelector::with_config(config);

        let mut stream_hls_preferred_cdn = create_test_stream(
            "http://example.com/hls.m3u8",
            StreamFormat::Hls,
            "1080p",
            10000,
            1,
        );
        let mut extras = serde_json::Map::new();
        extras.insert(
            "cdn".to_string(),
            serde_json::Value::String("akm".to_string()),
        );
        stream_hls_preferred_cdn.extras = Some(serde_json::Value::Object(extras));

        let mut stream_flv_other_cdn = create_test_stream(
            "http://example.com/flv.flv",
            StreamFormat::Flv,
            "1080p",
            10000,
            1,
        );
        let mut extras_flv = serde_json::Map::new();
        extras_flv.insert(
            "cdn".to_string(),
            serde_json::Value::String("other".to_string()),
        );
        stream_flv_other_cdn.extras = Some(serde_json::Value::Object(extras_flv));

        let streams = vec![stream_hls_preferred_cdn, stream_flv_other_cdn];

        let best = selector.select_best(&streams);
        assert!(best.is_some());

        // With Quality > CDN > Format priority, CDN should win even if Format prefers FLV
        assert_eq!(best.unwrap().stream_format, StreamFormat::Hls);
        assert_eq!(best.unwrap().url, "http://example.com/hls.m3u8");
    }

    /// The blacklist matches a stream's `cdn` extra case-insensitively, wins
    /// over a CDN preference, and is checked against the extra instead of the
    /// URL when the extra is present.
    #[test]
    fn cdn_blacklist_matches_the_cdn_extra_case_insensitively_and_beats_preferences() {
        let with_cdn = |url: &str, format, priority, cdn: &str| {
            let mut stream = create_test_stream(url, format, "1080p", 5000000, priority);
            stream.extras = Some(serde_json::json!({ "cdn": cdn }));
            stream
        };

        let selector = StreamSelector::with_config(StreamSelectionConfig {
            blacklisted_cdns: vec!["BADCDN".to_string()],
            ..Default::default()
        });
        let streams = [with_cdn(
            "http://example.com/stream.flv",
            StreamFormat::Flv,
            1,
            "badcdn",
        )];
        assert!(selector.select_best(&streams).is_none());

        // The blacklisted stream is preferred and has the better priority.
        let selector = StreamSelector::with_config(StreamSelectionConfig {
            preferred_cdns: vec!["goodcdn".to_string(), "badcdn".to_string()],
            blacklisted_cdns: vec!["badcdn".to_string()],
            ..Default::default()
        });
        let streams = [
            with_cdn("http://example.com/bad.flv", StreamFormat::Flv, 1, "badcdn"),
            with_cdn(
                "http://example.com/good.flv",
                StreamFormat::Flv,
                2,
                "goodcdn",
            ),
        ];
        assert_eq!(
            selector.select_best(&streams).unwrap().url,
            "http://example.com/good.flv"
        );

        let selector = StreamSelector::with_config(StreamSelectionConfig {
            blacklisted_cdns: vec!["badcdn".to_string()],
            ..Default::default()
        });
        let streams = [with_cdn(
            "https://badcdn.example.com/stream.m3u8",
            StreamFormat::Hls,
            1,
            "goodcdn",
        )];
        assert!(selector.select_best(&streams).is_some());
    }

    #[test]
    fn cdn_penalties_switch_within_quality_tier_without_ever_downgrading_quality() {
        let with_cdn = |url: &str, quality: &str, bitrate: u64, priority: u32, cdn: &str| {
            StreamInfo::builder(url, StreamFormat::Flv, MediaFormat::Flv)
                .quality(quality)
                .bitrate(bitrate)
                .priority(priority)
                .extras(serde_json::json!({ "cdn": cdn }))
                .build()
        };

        // 1. Empty preferred_qualities (Huya/Douyu shape where primary CDN has lower priority):
        //    even without penalties, top quality CDNs stay contiguous before lower qualities;
        //    penalizing AL switches to TX at 原画 and never downgrades to AL/TX 蓝光4M.
        let selector = StreamSelector::new();
        let huya_like = [
            with_cdn("https://al.cdn/orig.flv", "原画", 10_000, 0, "AL"),
            with_cdn("https://al.cdn/hd.flv", "蓝光4M", 4_000, 0, "AL"),
            with_cdn("https://tx.cdn/orig.flv", "原画", 10_000, 20, "TX"),
            with_cdn("https://tx.cdn/hd.flv", "蓝光4M", 4_000, 20, "TX"),
        ];
        let unpenalized =
            selector.sort_candidates_with_penalties(&huya_like, &CdnPenalties::default());
        assert_eq!(
            unpenalized
                .iter()
                .map(|s| (s.quality.as_str(), s.url.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("原画", "https://al.cdn/orig.flv"),
                ("原画", "https://tx.cdn/orig.flv"),
                ("蓝光4M", "https://al.cdn/hd.flv"),
                ("蓝光4M", "https://tx.cdn/hd.flv"),
            ]
        );
        let penalties = CdnPenalties::from_iter([("al", 1)]);
        let sorted = selector.sort_candidates_with_penalties(&huya_like, &penalties);
        let order: Vec<(&str, &str)> = sorted
            .iter()
            .map(|s| (s.quality.as_str(), s.url.as_str()))
            .collect();
        assert_eq!(
            order,
            vec![
                ("原画", "https://tx.cdn/orig.flv"),
                ("原画", "https://al.cdn/orig.flv"),
                ("蓝光4M", "https://tx.cdn/hd.flv"),
                ("蓝光4M", "https://al.cdn/hd.flv"),
            ]
        );

        // 2. Top quality exists ONLY on the penalized CDN: never downgrade to healthy lower quality
        //    (whether distinguished by quality name or lower bitrate under the same label).
        let single_top_cdn = [
            with_cdn(
                "https://gotcha01.cdn/orig.flv",
                "原画",
                10_000,
                0,
                "gotcha01",
            ),
            with_cdn(
                "https://gotcha02.cdn/orig-low.flv",
                "原画",
                2_000,
                0,
                "gotcha02",
            ),
            with_cdn(
                "https://gotcha204.cdn/hd.flv",
                "蓝光",
                4_000,
                0,
                "gotcha204",
            ),
        ];
        let penalties = CdnPenalties::from_iter([("gotcha01", 3)]);
        let sorted = selector.sort_candidates_with_penalties(&single_top_cdn, &penalties);
        assert_eq!(sorted[0].quality, "原画");
        assert_eq!(sorted[0].url, "https://gotcha01.cdn/orig.flv");
        let assembled = selector.assemble_attempt_streams(sorted[0].clone(), &sorted[1..]);
        assert_eq!(assembled.len(), 1);
        assert_eq!(
            classify_alternate_cdns(&assembled, &sorted, &HashSet::new()),
            AlternateCdnAvailability::None
        );

        // 3. Configured preferred_qualities + preferred_cdns: switches CDN within preferred quality,
        //    and keeps sole CDN selectable when all CDNs are penalized.
        let configured = StreamSelector::with_config(StreamSelectionConfig {
            preferred_qualities: vec!["1080p".into(), "720p".into()],
            preferred_cdns: vec!["hw".into(), "ws".into()],
            ..Default::default()
        });
        let douyu_like = [
            with_cdn("", "1080p", 8_000, 0, "hw"),
            with_cdn("", "1080p", 8_000, 10, "ws"),
            with_cdn("", "720p", 4_000, 10, "ws"),
        ];
        let sorted = configured
            .sort_candidates_with_penalties(&douyu_like, &CdnPenalties::from_iter([("hw", 1)]));
        assert_eq!(canonical_cdn_key(sorted[0]).as_deref(), Some("ws"));
        assert_eq!(sorted[0].quality, "1080p");

        let sole = [with_cdn(
            "https://only.cdn/live.flv",
            "1080p",
            8_000,
            0,
            "only",
        )];
        let sorted = configured
            .sort_candidates_with_penalties(&sole, &CdnPenalties::from_iter([("only", 5)]));
        assert_eq!(sorted.len(), 1);
    }

    /// Without a `cdn` extra the host stands in for it, and the path and query
    /// never do.
    #[test]
    fn cdn_lists_match_the_host_of_a_stream_without_a_cdn_extra() {
        let stream = |url: &str| create_test_stream(url, StreamFormat::Flv, "1080p", 5_000_000, 1);
        let streams = [
            stream("https://hw.example.com/live.flv?token=ab"),
            stream("https://al.example.com/live.flv?token=HW1"),
        ];
        let select = |blacklisted: &str, preferred: &str| {
            StreamSelector::with_config(StreamSelectionConfig {
                blacklisted_cdns: vec![blacklisted.to_string()],
                preferred_cdns: vec![preferred.to_string()],
                ..Default::default()
            })
            .select_best(&streams)
            .map(|stream| stream.url.clone())
        };

        let al = Some(streams[1].url.clone());
        assert_eq!(select("HW", "hw"), al);
        assert_eq!(select("https://hw.example.com/", "live.flv"), al);
        assert_eq!(select("token", "al."), al);
    }

    #[test]
    fn assemble_attempt_streams_filters_readiness_compatibility_blacklists_and_cap() {
        let selector = StreamSelector::with_config(StreamSelectionConfig {
            blacklisted_cdns: vec!["blocked.cdn".into()],
            ..Default::default()
        });
        let primary = StreamInfo::builder(
            "https://c1.cdn/live.flv",
            StreamFormat::Flv,
            MediaFormat::Flv,
        )
        .quality("原画")
        .codec("avc")
        .fallback_urls(vec![
            "https://blocked.cdn/live.flv".into(),
            "https://c1-bak.cdn/live.flv?sign=blocked.cdn".into(),
        ])
        .extras(serde_json::json!({ "cdn": "c1" }))
        .build();

        let ready_sibling = StreamInfo::builder(
            "https://c2.cdn/live.flv",
            StreamFormat::Flv,
            MediaFormat::Flv,
        )
        .quality("原画")
        .codec("AVC")
        .extras(serde_json::json!({ "cdn": "c2" }))
        .build();
        let needs_res_sibling = StreamInfo::builder(
            "https://huya-wup.cdn/live.flv",
            StreamFormat::Flv,
            MediaFormat::Flv,
        )
        .quality("原画")
        .codec("avc")
        .needs_resolution(true)
        .extras(serde_json::json!({ "cdn": "c3" }))
        .build();
        let lazy_empty = StreamInfo::builder("", StreamFormat::Flv, MediaFormat::Flv)
            .quality("原画")
            .codec("avc")
            .extras(serde_json::json!({ "cdn": "c4" }))
            .build();
        let mismatched_codec = StreamInfo::builder(
            "https://hevc.cdn/live.flv",
            StreamFormat::Flv,
            MediaFormat::Flv,
        )
        .quality("原画")
        .codec("hevc")
        .build();
        let mismatched_header = StreamInfo::builder(
            "https://hdr.cdn/live.flv",
            StreamFormat::Flv,
            MediaFormat::Flv,
        )
        .quality("原画")
        .codec("avc")
        .extras(serde_json::json!({ "host_header": "alt.host" }))
        .build();
        let ready_c5 = StreamInfo::builder(
            "https://c5.cdn/live.flv",
            StreamFormat::Flv,
            MediaFormat::Flv,
        )
        .quality("原画")
        .codec("avc")
        .extras(serde_json::json!({ "cdn": "c5" }))
        .build();
        let over_cap = StreamInfo::builder(
            "https://c6.cdn/live.flv",
            StreamFormat::Flv,
            MediaFormat::Flv,
        )
        .quality("原画")
        .codec("avc")
        .extras(serde_json::json!({ "cdn": "c6" }))
        .build();

        let remaining = [
            &ready_sibling,
            &needs_res_sibling,
            &lazy_empty,
            &mismatched_codec,
            &mismatched_header,
            &ready_c5,
            &over_cap,
        ];
        let assembled = selector.assemble_attempt_streams(primary.clone(), &remaining);
        let urls: Vec<&str> = assembled
            .iter()
            .flat_map(|s| {
                std::iter::once(s.url.as_str()).chain(s.fallback_urls.iter().map(String::as_str))
            })
            .collect();
        // primary + c1-bak + c2 + c5 = 4 total (blocked.cdn, needs_resolution, empty,
        // mismatched codec/header, and over-cap c6 excluded).
        assert_eq!(
            urls,
            vec![
                "https://c1.cdn/live.flv",
                "https://c1-bak.cdn/live.flv?sign=blocked.cdn",
                "https://c2.cdn/live.flv",
                "https://c5.cdn/live.flv",
            ]
        );

        let mut all_candidates = vec![&primary];
        all_candidates.extend_from_slice(&remaining);
        assert_eq!(
            classify_alternate_cdns(&assembled, &all_candidates, &HashSet::new()),
            AlternateCdnAvailability::UntriedAvailable
        );
        // When only primary + ready_sibling exist and both are bundled:
        let two_only = selector.assemble_attempt_streams(primary.clone(), &[&ready_sibling]);
        assert_eq!(
            classify_alternate_cdns(&two_only, &[&primary, &ready_sibling], &HashSet::new()),
            AlternateCdnAvailability::BundledOnly
        );
        // Single CDN:
        assert_eq!(
            classify_alternate_cdns(std::slice::from_ref(&primary), &[&primary], &HashSet::new()),
            AlternateCdnAvailability::None
        );
    }

    #[test]
    fn double_screen_perspectives_stay_isolated_while_same_camera_backup_pools() {
        let selector = StreamSelector::new();
        let douyin_stream = |url: &str, priority: u32, extras: serde_json::Value| {
            StreamInfo::builder(url, StreamFormat::Flv, MediaFormat::Flv)
                .quality("原画")
                .codec("hevc")
                .bitrate(0)
                .priority(priority)
                .extras(extras)
                .build()
        };

        let cam0_main = douyin_stream(
            "https://pull-flv-l1.douyincdn.com/cam0_main.flv",
            0,
            serde_json::json!({ "camera": "Cam0", "line": "main" }),
        );
        let cam0_backup = douyin_stream(
            "https://pull-flv-l6.douyincdn.com/cam0_bak.flv",
            1,
            serde_json::json!({ "camera": " cam0 ", "line": "backup" }),
        );
        let cam1_main = douyin_stream(
            "https://pull-flv-l2.douyincdn.com/cam1_main.flv",
            1_000,
            serde_json::json!({ "camera": "cam1", "line": "main" }),
        );
        let default_cam_main = douyin_stream(
            "https://pull-flv-l3.douyincdn.com/default_main.flv",
            2_000,
            serde_json::json!({ "camera": "  ", "line": "main" }),
        );

        let penalties = CdnPenalties::from_iter([("pull-flv-l1.douyincdn.com", 2)]);

        // Distinct perspectives (including camera present vs blank/omitted) never merge into
        // one multi-source pool, never count as alternate CDNs, and never jump ahead when
        // the primary perspective's CDN is cooling down.
        let two_perspectives = [
            cam0_main.clone(),
            cam1_main.clone(),
            default_cam_main.clone(),
        ];
        let sorted = selector.sort_candidates_with_penalties(&two_perspectives, &penalties);
        assert_eq!(sorted[0].url, cam0_main.url);
        let assembled = selector.assemble_attempt_streams(sorted[0].clone(), &sorted[1..]);
        assert_eq!(assembled.len(), 1);
        assert_eq!(assembled[0].url, cam0_main.url);
        assert_eq!(
            classify_alternate_cdns(&assembled, &sorted, &HashSet::new()),
            AlternateCdnAvailability::None
        );

        // Main + backup sharing the same camera still bundle together and fail over within
        // that perspective while keeping other perspectives isolated.
        let with_backup = [cam0_main.clone(), cam0_backup.clone(), cam1_main.clone()];
        let unpenalized =
            selector.sort_candidates_with_penalties(&with_backup, &CdnPenalties::default());
        let bundled = selector.assemble_attempt_streams(unpenalized[0].clone(), &unpenalized[1..]);
        assert_eq!(
            bundled.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(),
            vec![cam0_main.url.as_str(), cam0_backup.url.as_str()]
        );
        assert_eq!(
            classify_alternate_cdns(&bundled, &unpenalized, &HashSet::new()),
            AlternateCdnAvailability::BundledOnly
        );

        let penalized = selector.sort_candidates_with_penalties(&with_backup, &penalties);
        assert_eq!(
            penalized.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(),
            vec![
                cam0_backup.url.as_str(),
                cam0_main.url.as_str(),
                cam1_main.url.as_str(),
            ]
        );
    }

    #[test]
    fn dynamic_range_variants_isolate_hdr_and_treat_sdr_as_omitted() {
        let selector = StreamSelector::new();
        let make = |url: &str, priority: u32, extras: serde_json::Value| {
            StreamInfo::builder(url, StreamFormat::Flv, MediaFormat::Flv)
                .quality("原画")
                .codec("hevc")
                .bitrate(8_000_000)
                .priority(priority)
                .extras(extras)
                .build()
        };

        let sdr_omitted = make(
            "https://c1.cdn/live.flv",
            0,
            serde_json::json!({ "cdn": "c1" }),
        );
        let sdr_explicit = make(
            "https://c2.cdn/live.flv",
            1,
            serde_json::json!({ "cdn": "c2", "dr_type": " SDR " }),
        );
        let hdr = make(
            "https://c3.cdn/live.flv",
            2,
            serde_json::json!({ "cdn": "c3", "dr_type": " HDR " }),
        );

        assert_eq!(
            VariantGroupKey::from_stream(&sdr_omitted),
            VariantGroupKey::from_stream(&sdr_explicit)
        );
        assert_eq!(VariantGroupKey::from_stream(&sdr_explicit).dr_type, None);
        assert_eq!(
            VariantGroupKey::from_stream(&hdr).dr_type.as_deref(),
            Some("hdr")
        );
        assert_ne!(
            VariantGroupKey::from_stream(&sdr_omitted),
            VariantGroupKey::from_stream(&hdr)
        );

        let penalties = CdnPenalties::from_iter([("c1", 1)]);

        // Without an SDR backup, HDR must not overtake penalized SDR, bundle with it,
        // or be reported as an alternate CDN.
        let sdr_and_hdr = [sdr_omitted.clone(), hdr.clone()];
        let sorted = selector.sort_candidates_with_penalties(&sdr_and_hdr, &penalties);
        assert_eq!(sorted[0].url, sdr_omitted.url);
        let assembled = selector.assemble_attempt_streams(sorted[0].clone(), &sorted[1..]);
        assert_eq!(assembled.len(), 1);
        assert_eq!(
            classify_alternate_cdns(&assembled, &sorted, &HashSet::new()),
            AlternateCdnAvailability::None
        );

        // Explicit "SDR" shares the same tier and variant group as omitted dr_type.
        let all = [sdr_omitted.clone(), sdr_explicit.clone(), hdr.clone()];
        let sorted = selector.sort_candidates_with_penalties(&all, &penalties);
        assert_eq!(
            sorted.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(),
            vec![
                sdr_explicit.url.as_str(),
                sdr_omitted.url.as_str(),
                hdr.url.as_str(),
            ]
        );
        let assembled = selector.assemble_attempt_streams(sorted[0].clone(), &sorted[1..]);
        assert_eq!(
            assembled.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(),
            vec![sdr_explicit.url.as_str(), sdr_omitted.url.as_str()]
        );
        assert_eq!(
            classify_alternate_cdns(&assembled, &sorted, &HashSet::new()),
            AlternateCdnAvailability::BundledOnly
        );
    }
}
