//! Individual stream detection.
//!
//! This module handles checking the live status of individual streamers.

use std::collections::{HashMap, HashSet};

use jiff::Timestamp;
use platforms_parser::extractor::error::ExtractorError;
use platforms_parser::extractor::factory::{ExtractorFactory, ExtractorSelection};
use platforms_parser::extractor::platform_extractor::PlatformExtractor;
use serde::{Deserialize, Serialize};
use tracing::{debug, trace, warn};

use crate::downloader::{
    AlternateCdnAvailability, CdnPenalties, StreamSelectionConfig, StreamSelector, VariantGroupKey,
    canonical_cdn_key, canonical_cdn_key_from_url, cdns_without_url, classify_alternate_cdns,
    is_same_quality,
};
use crate::proxies::ProxyTarget;
use crate::streamer::StreamerMetadata;
use crate::{Error, Result};
use srec_core::domain::filter::{Filter, FilterType};
use srec_core::domain::streamer::{UnrecordableInfo, UnrecordableReason};
use srec_core::utils::http_client::ClientCache;

/// Re-export StreamInfo from platforms_parser for convenience.
pub use platforms_parser::media::StreamInfo;

/// Extraction observations retained independently of recording eligibility.
#[derive(Debug, Clone)]
pub struct DetectionResult {
    pub status: LiveStatus,
    pub platform_metadata: Option<platforms_parser::media::PlatformMetadata>,
    pub unrecordable: Option<UnrecordableInfo>,
    /// Canonical CDN keys that the platform gave no URL for on this check,
    /// although another CDN of the same quality got one. Recorded into
    /// per-streamer CDN health so subsequent probes avoid them during cooldown.
    pub failed_resolution_cdns: Vec<String>,
}

impl DetectionResult {
    fn filtered(mut self, filters: &[Filter]) -> Result<Self> {
        self.status = StreamDetector::filter_status(self.status, filters)?;
        Ok(self)
    }
}

impl From<LiveStatus> for DetectionResult {
    fn from(status: LiveStatus) -> Self {
        Self {
            status,
            platform_metadata: None,
            unrecordable: None,
            failed_resolution_cdns: Vec::new(),
        }
    }
}

fn convert_unrecordable(info: platforms_parser::media::UnrecordableInfo) -> UnrecordableInfo {
    let reason = match info.reason {
        platforms_parser::media::UnrecordableReason::Banned => UnrecordableReason::Banned,
        platforms_parser::media::UnrecordableReason::Hidden => UnrecordableReason::Hidden,
        platforms_parser::media::UnrecordableReason::PasswordProtected => {
            UnrecordableReason::PasswordProtected
        }
        platforms_parser::media::UnrecordableReason::DrmProtected => {
            UnrecordableReason::DrmProtected
        }
        platforms_parser::media::UnrecordableReason::Forbidden => UnrecordableReason::Forbidden,
        platforms_parser::media::UnrecordableReason::PermissionRestricted => {
            UnrecordableReason::PermissionRestricted
        }
    };
    UnrecordableInfo {
        reason,
        until: info.until,
        account: None,
    }
}

/// Live status of a streamer.
#[derive(Clone)]
pub enum LiveStatus {
    /// Streamer is currently live.
    Live {
        credential_binding: Option<Box<crate::credentials::CredentialBinding>>,
        credential_snapshot: Option<std::sync::Arc<crate::credentials::CredentialSnapshot>>,
        /// Stream title.
        title: String,
        /// Stream categories, empty if the platform gives none.
        categories: Vec<String>,
        /// Stream start time (if available).
        started_at: Option<Timestamp>,
        /// Viewer count (if available).
        viewer_count: Option<u64>,
        // Avatar url (if available)
        avatar: Option<String>,
        /// Live stream cover image URL (if available).
        cover_url: Option<String>,
        /// Stream information from platform parser (URLs, format, quality, headers).
        /// Note: Some platforms require calling get_url() to resolve the final URL.
        streams: Vec<StreamInfo>,
        /// HTTP headers extracted from MediaInfo.headers (user-agent, referer, etc.).
        /// These should be passed to download engines for platforms that require specific headers.
        media_headers: Option<Box<HashMap<String, String>>>,
        /// Additional platform-specific metadata extracted from MediaInfo.extras.
        media_extras: Option<Box<HashMap<String, String>>>,

        /// Hint for when to check next (used for boundary wakes).
        ///
        /// This is currently used to stop recording exactly at the end of a time-based
        /// schedule window while a download is active.
        next_check_hint: Option<Timestamp>,

        /// Total number of stream candidates the platform extractor returned
        /// for this poll, before selection narrowed the list to one. The
        /// `streams` field above carries the resolved primary stream followed
        /// by any compatible, already-ready backup sibling streams; this
        /// carries every candidate descriptor the extractor returned, used
        /// by the check-history strip's tooltip to show all available
        /// qualities/formats with the selected one marked.
        ///
        /// URLs in this list are unresolved (some platforms require a
        /// per-candidate `get_url()` call). The check-history writer
        /// projects each candidate to a `SelectedStreamSummary` that
        /// strips the URL before persistence — operator-facing diagnostic
        /// surfaces never see signed query params or CDN tokens.
        candidates: Vec<StreamInfo>,

        /// Whether admissible candidates contain alternate same-quality CDNs
        /// beyond the primary stream (and whether any remain outside the
        /// bundled multi-source pool).
        alternate_cdn: AlternateCdnAvailability,
    },
    /// Streamer is offline.
    Offline,
    /// Streamer is live but filtered out (e.g., out of schedule).
    Filtered {
        /// Reason for filtering.
        reason: FilterReason,
        /// Original live status.
        title: String,
        category: Option<String>,
    },
    /// Fatal error - streamer not found on platform.
    NotFound,
    /// Fatal error - streamer is banned on platform.
    Banned,
    /// Fatal error - content is age-restricted.
    AgeRestricted,
    /// Fatal error - content is region-locked.
    RegionLocked,
    /// Fatal error - content is private.
    Private,
    /// Fatal error - unsupported platform.
    UnsupportedPlatform,
}

impl std::fmt::Debug for LiveStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Live {
                credential_binding,
                streams,
                ..
            } => formatter
                .debug_struct("Live")
                .field("credential_binding", credential_binding)
                .field("stream_count", &streams.len())
                .finish_non_exhaustive(),
            Self::Filtered { reason, .. } => {
                formatter.debug_tuple("Filtered").field(reason).finish()
            }
            Self::Offline => formatter.write_str("Offline"),
            Self::NotFound => formatter.write_str("NotFound"),
            Self::Banned => formatter.write_str("Banned"),
            Self::AgeRestricted => formatter.write_str("AgeRestricted"),
            Self::RegionLocked => formatter.write_str("RegionLocked"),
            Self::Private => formatter.write_str("Private"),
            Self::UnsupportedPlatform => formatter.write_str("UnsupportedPlatform"),
        }
    }
}

/// Joins a stream's categories for display, or `None` without any.
pub(crate) fn category_label(categories: &[String]) -> Option<String> {
    (!categories.is_empty()).then(|| categories.join(", "))
}

/// Reason why a stream was filtered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterReason {
    /// Outside scheduled time window.
    OutOfSchedule {
        /// Next time the schedule window opens.
        next_available: Option<Timestamp>,
    },
    /// Title doesn't match keyword filter.
    TitleMismatch,
    /// Category doesn't match filter.
    CategoryMismatch,
}

impl LiveStatus {
    /// Check if the status indicates the streamer is live.
    pub fn is_live(&self) -> bool {
        matches!(self, LiveStatus::Live { .. })
    }

    /// Check if the status indicates the streamer is offline.
    pub fn is_offline(&self) -> bool {
        matches!(self, LiveStatus::Offline)
    }

    /// Get a description of the fatal error, if any.
    pub fn fatal_error_description(&self) -> Option<&'static str> {
        match self {
            LiveStatus::NotFound => Some("Streamer not found on platform"),
            LiveStatus::Banned => Some("Streamer is banned on platform"),
            LiveStatus::AgeRestricted => Some("Content is age-restricted"),
            LiveStatus::RegionLocked => Some("Content is region-locked"),
            LiveStatus::Private => Some("Content is private"),
            LiveStatus::UnsupportedPlatform => Some("Platform is not supported"),
            LiveStatus::Live { .. } | LiveStatus::Offline | LiveStatus::Filtered { .. } => None,
        }
    }

    /// Map a fatal-error variant to its domain discriminator.
    /// Returns `None` for non-fatal variants (Live, Offline, Filtered).
    /// Used by the check-history writer to populate `fatal_kind` without
    /// hand-spelling the variant strings.
    pub fn fatal_kind(&self) -> Option<srec_core::domain::streamer::FatalErrorType> {
        use srec_core::domain::streamer::FatalErrorType;
        match self {
            LiveStatus::NotFound => Some(FatalErrorType::NotFound),
            LiveStatus::Banned => Some(FatalErrorType::Banned),
            LiveStatus::AgeRestricted => Some(FatalErrorType::AgeRestricted),
            LiveStatus::RegionLocked => Some(FatalErrorType::RegionLocked),
            LiveStatus::Private => Some(FatalErrorType::Private),
            LiveStatus::UnsupportedPlatform => Some(FatalErrorType::UnsupportedPlatform),
            LiveStatus::Live { .. } | LiveStatus::Offline | LiveStatus::Filtered { .. } => None,
        }
    }
}

impl FilterReason {
    /// Stable string discriminator for `streamer_check_history.filter_reason`.
    /// Returned as `&'static str` so callers don't pay an allocation per row.
    pub fn as_str(&self) -> &'static str {
        match self {
            FilterReason::OutOfSchedule { .. } => "OutOfSchedule",
            FilterReason::TitleMismatch => "TitleMismatch",
            FilterReason::CategoryMismatch => "CategoryMismatch",
        }
    }
}

/// Resolved configuration a liveness check needs beyond the streamer itself.
///
/// Grouped rather than passed as loose parameters because every field is read from the same
/// `MergedConfig` and they are always supplied together.
pub struct CheckContext<'a> {
    /// Cookies for the extractor request.
    pub cookies: Option<String>,
    /// Stream preferences, merged into `platform_extras` before extraction.
    pub selection_config: Option<&'a StreamSelectionConfig>,
    /// Platform-specific extractor options, merged from all config layers.
    pub platform_extras: Option<serde_json::Value>,
    /// Fresh stored platform metadata for the streamer, if any.
    pub platform_metadata: Option<&'a platforms_parser::media::PlatformMetadata>,
    /// How the extractor connects.
    pub proxy: &'a ProxyTarget,
    /// Which extractor resolves the stream URL.
    pub extractor: ExtractorSelection,
    /// Ephemeral per-streamer CDN cooldown penalties.
    pub penalized_cdns: Option<&'a CdnPenalties>,
}

/// Which server a stream may be resolved to.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ServerChoice<'a> {
    /// Whichever the platform names.
    Any,
    /// Not the one at this URL.
    OtherThan(&'a str),
}

/// Stands in for extraction in tests; receives the cookies and the proxy the
/// extractor would have used.
#[cfg(any(test, feature = "test-support"))]
pub type TestExtraction = std::sync::Arc<
    dyn Fn(Option<String>, ProxyTarget) -> futures::future::BoxFuture<'static, Result<LiveStatus>>
        + Send
        + Sync,
>;

/// Stream detector for checking live status.
pub struct StreamDetector {
    request_timeout: std::time::Duration,
    pool_max_idle_per_host: usize,
    /// Clients kept for distinct proxies at once.
    client_cache: ClientCache<ProxyTarget>,
    /// Shared Linkd session reused for Bigo native room lookups when attached.
    bigo_lookup: Option<
        std::sync::Arc<dyn platforms_parser::extractor::platforms::bigo::native::RoomLookup>,
    >,
    #[cfg(any(test, feature = "test-support"))]
    test_extraction: parking_lot::RwLock<Option<TestExtraction>>,
}

impl StreamDetector {
    /// Create a new stream detector.
    pub fn new() -> Self {
        Self::with_http_config(std::time::Duration::ZERO, 0)
    }

    pub fn with_http_config(
        request_timeout: std::time::Duration,
        pool_max_idle_per_host: usize,
    ) -> Self {
        Self {
            request_timeout,
            pool_max_idle_per_host,
            client_cache: ClientCache::new(64),
            bigo_lookup: None,
            #[cfg(any(test, feature = "test-support"))]
            test_extraction: parking_lot::RwLock::new(None),
        }
    }

    /// Reuse a shared Bigo Linkd session for native room lookups on matching
    /// proxy routes.
    pub fn with_bigo_lookup(
        mut self,
        lookup: std::sync::Arc<
            dyn platforms_parser::extractor::platforms::bigo::native::RoomLookup,
        >,
    ) -> Self {
        self.bigo_lookup = Some(lookup);
        self
    }

    /// Install or clear a test extraction override.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_extraction(&self, extraction: Option<TestExtraction>) {
        *self.test_extraction.write() = extraction;
    }

    pub(crate) fn client_for_proxy(&self, proxy: &ProxyTarget) -> Result<reqwest::Client> {
        Ok(self.client_cache.get_or_try_build(proxy, || {
            crate::proxies::build_platforms_client(
                proxy,
                self.request_timeout,
                self.pool_max_idle_per_host,
            )
        })?)
    }

    /// Merge stream selection preferences into platform_extras.
    ///
    /// This allows platforms like Douyu to use the user's preferred CDN during extraction.
    /// Only values that aren't already set in platform_extras will be added.
    fn merge_selection_config_into_extras(
        platform_extras: Option<serde_json::Value>,
        selection_config: Option<&StreamSelectionConfig>,
        penalized_cdns: Option<&CdnPenalties>,
    ) -> Option<serde_json::Value> {
        let Some(config) = selection_config else {
            return platform_extras;
        };

        // Start with existing extras or create an empty object
        let mut extras = match platform_extras {
            Some(serde_json::Value::Object(map)) => map,
            Some(other) => return Some(other), // Non-object, can't merge
            None => serde_json::Map::new(),
        };

        // Inject the first non-penalized preferred CDN if configured and not
        // already set (falling back to the first entry if all are cooling down).
        // Platforms like Douyu use this hint during extraction.
        if !config.preferred_cdns.is_empty() && !extras.contains_key("cdn") {
            let chosen_cdn = penalized_cdns
                .filter(|penalties| !penalties.is_empty())
                .and_then(|penalties| {
                    config
                        .preferred_cdns
                        .iter()
                        .find(|cdn| !penalties.matches_preference(cdn))
                })
                .unwrap_or(&config.preferred_cdns[0]);
            extras.insert(
                "cdn".to_string(),
                serde_json::Value::String(chosen_cdn.clone()),
            );
            trace!(cdn = %chosen_cdn, "injecting cdn into platform extras");
        }

        // Inject preferred quality if configured and not already set
        // This is used by platforms like Bilibili that need quality during extraction
        if !config.preferred_qualities.is_empty() && !extras.contains_key("quality") {
            extras.insert(
                "quality".to_string(),
                serde_json::Value::String(config.preferred_qualities[0].clone()),
            );
        }

        if extras.is_empty() {
            None
        } else {
            Some(serde_json::Value::Object(extras))
        }
    }

    /// Check the live status of a streamer using resolved configuration.
    pub async fn check_status_with_cookies(
        &self,
        streamer: &StreamerMetadata,
        context: CheckContext<'_>,
    ) -> Result<DetectionResult> {
        #[cfg(any(test, feature = "test-support"))]
        {
            let extract = self.test_extraction.read().clone();
            if let Some(extract) = extract {
                return extract(context.cookies, context.proxy.clone())
                    .await
                    .map(Into::into);
            }
        }
        trace!(
            streamer_name = %streamer.name,
            streamer_url = %streamer.url,
            platform_extras = context.platform_extras.is_some(),
            "detector check"
        );

        let selection_config = context.selection_config;
        let penalized_cdns = context.penalized_cdns;
        let extractor = match self.extractor_for(streamer, context) {
            Ok(extractor) => extractor,
            Err(Error::Extractor(ExtractorError::UnsupportedExtractor)) => {
                warn!("Unsupported platform for URL: {}", streamer.url);
                return Ok(LiveStatus::UnsupportedPlatform.into());
            }
            Err(e) => return Err(e),
        };

        self.check_status_with_extractor(
            streamer,
            selection_config,
            penalized_cdns,
            extractor.as_ref(),
        )
        .await
    }

    /// Asks the platform for a fresh URL of `stream`, which an earlier check
    /// of `streamer` selected. `None` means that no such `server` has it.
    pub(crate) async fn resolve_again(
        &self,
        streamer: &StreamerMetadata,
        stream: &StreamInfo,
        server: ServerChoice<'_>,
        context: CheckContext<'_>,
    ) -> Result<Option<StreamInfo>> {
        let current = match server {
            ServerChoice::Any => {
                let extractor = self.extractor_for(streamer, context)?;
                let mut fresh = stream.clone();
                // Extractors return a stream that has a URL as it is.
                fresh.url.clear();
                fresh.fallback_urls.clear();
                fresh.expires_at = None;
                extractor.get_url(&mut fresh).await?;
                return Ok(Some(fresh));
            }
            ServerChoice::OtherThan(current) => current,
        };

        let selector =
            StreamSelector::with_config(context.selection_config.cloned().unwrap_or_default());
        // The CDN in use comes last instead of being left out: its URLs can
        // name backup servers.
        let in_use = canonical_cdn_key(stream)
            .into_iter()
            .chain(canonical_cdn_key_from_url(current))
            .map(|cdn| (cdn, 1))
            .collect::<CdnPenalties>();
        let context = CheckContext {
            penalized_cdns: Some(&in_use),
            ..context
        };
        let extractor = self.extractor_for(streamer, context)?;
        let offered = extractor.extract().await?.streams;
        let variant = VariantGroupKey::from_stream(stream);
        let candidates = selector
            .sort_candidates_with_penalties(&offered, &in_use)
            .into_iter()
            .filter(|candidate| VariantGroupKey::from_stream(candidate) == variant);
        Ok(find_on_another_server(extractor.as_ref(), &selector, candidates, current).await?)
    }

    /// The platform extractor for `streamer` on the context's route.
    fn extractor_for(
        &self,
        streamer: &StreamerMetadata,
        context: CheckContext<'_>,
    ) -> Result<Box<dyn PlatformExtractor>> {
        let CheckContext {
            cookies,
            selection_config,
            platform_extras,
            platform_metadata,
            proxy,
            extractor: selection,
            penalized_cdns,
        } = context;

        // Merge CDN preference from selection_config into platform_extras
        // This allows platforms like Douyu to use the preferred CDN during extraction
        let merged_extras = Self::merge_selection_config_into_extras(
            platform_extras,
            selection_config,
            penalized_cdns,
        );

        let mut extractor_factory = ExtractorFactory::new(self.client_for_proxy(proxy)?)
            .with_proxy(proxy.clone())
            .with_platform_metadata(platform_metadata.cloned())
            .with_drm_recording(true);
        // Bigo's native stream connects through the route's tunnel. A proxy
        // the tunnel cannot use leaves that stream out instead of connecting
        // directly.
        match crate::proxies::danmu_proxy_for(crate::proxies::SystemProxy::current(), proxy) {
            Ok(tunnel) => extractor_factory = extractor_factory.with_tunnel(tunnel),
            Err(error) => debug!(%error, "no tunnel for raw connections on this route"),
        }
        if let Some(lookup) = &self.bigo_lookup {
            extractor_factory = extractor_factory.with_bigo_lookup(lookup.clone());
        }

        Ok(extractor_factory.create_extractor(&streamer.url, cookies, merged_extras, selection)?)
    }

    async fn check_status_with_extractor(
        &self,
        streamer: &StreamerMetadata,
        selection_config: Option<&StreamSelectionConfig>,
        penalized_cdns: Option<&CdnPenalties>,
        extractor: &dyn PlatformExtractor,
    ) -> Result<DetectionResult> {
        // Extract media information
        let mut media_info = match extractor.extract().await {
            Ok(info) => info,
            // Fatal errors - these should stop monitoring
            Err(ExtractorError::StreamerNotFound) => {
                warn!("Streamer not found on platform: {}", streamer.name);
                return Ok(LiveStatus::NotFound.into());
            }
            Err(ExtractorError::StreamerBanned) => {
                warn!("Streamer is banned: {}", streamer.name);
                return Ok(LiveStatus::Banned.into());
            }
            Err(ExtractorError::AgeRestrictedContent) => {
                warn!("Age-restricted content: {}", streamer.name);
                return Ok(LiveStatus::AgeRestricted.into());
            }
            Err(ExtractorError::RegionLockedContent) => {
                warn!("Region-locked content: {}", streamer.name);
                return Ok(LiveStatus::RegionLocked.into());
            }
            Err(ExtractorError::PrivateContent) => {
                warn!("Private content: {}", streamer.name);
                return Ok(LiveStatus::Private.into());
            }
            // Non-fatal - streamer is just offline
            Err(ExtractorError::NoStreamsFound) => {
                trace!(
                    streamer_name = %streamer.name,
                    streamer_url = %streamer.url,
                    reason = "no_streams",
                    "status=OFFLINE"
                );
                return Ok(LiveStatus::Offline.into());
            }
            // Transient errors - should be retried
            Err(e) => {
                return Err(e.into());
            }
        };

        let platform_metadata = media_info.platform_metadata.take();
        let unrecordable = media_info.unrecordable.take().map(convert_unrecordable);
        let (status, failed_resolution_cdns) = self
            .status_from_media(
                streamer,
                selection_config,
                penalized_cdns,
                extractor,
                media_info,
                unrecordable.as_ref(),
            )
            .await?;
        let unrecordable = matches!(status, LiveStatus::Offline)
            .then_some(unrecordable)
            .flatten();
        Ok(DetectionResult {
            status,
            platform_metadata,
            unrecordable,
            failed_resolution_cdns,
        })
    }

    async fn status_from_media(
        &self,
        streamer: &StreamerMetadata,
        selection_config: Option<&StreamSelectionConfig>,
        penalized_cdns: Option<&CdnPenalties>,
        extractor: &dyn PlatformExtractor,
        mut media_info: platforms_parser::media::MediaInfo,
        unrecordable: Option<&UnrecordableInfo>,
    ) -> Result<(LiveStatus, Vec<String>)> {
        trace!(
            streamer_name = %streamer.name,
            streamer_url = %streamer.url,
            title = %media_info.title,
            is_live = media_info.is_live,
            streams = media_info.streams.len(),
            has_headers = media_info.headers.is_some(),
            "media info"
        );

        if !media_info.streams.is_empty() {
            for (idx, s) in media_info.streams.iter().enumerate() {
                debug!(
                    streamer_name = %streamer.name,
                    idx,
                    quality = %s.quality,
                    stream_format = ?s.stream_format,
                    media_format = ?s.media_format,
                    bitrate = s.bitrate,
                    priority = s.priority,
                    codec = %s.codec,
                    fps = s.fps,
                    "extracted stream candidate"
                );
            }
        }

        if media_info.is_live {
            let categories = media_info.category.take().unwrap_or_default();

            // Extract HTTP headers from MediaInfo.headers for download engines
            let media_headers = media_info.headers.as_ref().map(|h| {
                let mut out = HashMap::with_capacity(h.len());
                out.extend(h.iter().map(|(k, v)| (k.clone(), v.clone())));
                out
            });

            // Extract additional extras from MediaInfo.extras
            let media_extras = media_info.extras.as_ref().map(|e| {
                let mut out = HashMap::with_capacity(e.len());
                out.extend(e.iter().map(|(k, v)| (k.clone(), v.clone())));
                out
            });

            if let Some(headers) = &media_headers {
                trace!(
                    streamer_name = %streamer.name,
                    streamer_url = %streamer.url,
                    count = headers.len(),
                    keys = ?headers.keys().collect::<Vec<_>>(),
                    "media headers extracted"
                );
            }

            // Select the best stream - always emit exactly one stream
            // Use config-based selection if provided, otherwise use default selector
            let selector = match selection_config {
                Some(config) => {
                    debug!(config = ?config, "stream selection config");
                    StreamSelector::with_config(config.clone())
                }
                None => StreamSelector::new(),
            };

            // The selector drops only hard exclusions, so an empty list means no
            // stream may be recorded; other preferences fall back inside it.
            let no_penalties = CdnPenalties::default();
            let penalized_cdns = penalized_cdns.unwrap_or(&no_penalties);
            let candidates =
                selector.sort_candidates_with_penalties(&media_info.streams, penalized_cdns);
            if let Some(stream) = candidates.first() {
                debug!(quality = %stream.quality, "selected stream candidate");
            } else if media_info.streams.iter().any(|s| selector.admits(s)) {
                warn!(
                    streamer = %streamer.name,
                    streams = media_info.streams.len(),
                    "Streamer is live but every stream is on a blacklisted CDN. Treating as OFFLINE."
                );
                return Ok((LiveStatus::Offline, Vec::new()));
            } else if !media_info.streams.is_empty() {
                let mut formats: Vec<&str> = media_info
                    .streams
                    .iter()
                    .map(|s| s.stream_format.as_str())
                    .collect();
                formats.sort_unstable();
                formats.dedup();
                warn!(
                    streamer = %streamer.name,
                    formats = %formats.join(", "),
                    "Streamer is live but only offers formats that are never selected automatically; put the format first in Preferred Formats (e.g. `dash` first) to record it. Treating as OFFLINE."
                );
                return Ok((LiveStatus::Offline, Vec::new()));
            } else if let Some(info) = unrecordable {
                debug!(
                    streamer = %streamer.name,
                    reason = info.reason.as_str(),
                    until = ?info.until,
                    "Streamer is live but currently unrecordable. Treating as OFFLINE."
                );
                return Ok((LiveStatus::Offline, Vec::new()));
            } else {
                // No streams available at all - treat as offline
                warn!(
                    "Streamer {} is reported as live but has no streams available. Treating as OFFLINE.",
                    streamer.name
                );
                return Ok((LiveStatus::Offline, Vec::new()));
            }

            // Resolve final URL for the selected stream.
            // Some platforms (Huya, Douyu, Bilibili) require get_url() to get the real stream URL.
            // We iterate through candidates until we successfully resolve one, then attach any
            // compatible, already-ready sibling streams for single-attempt multi-source failover.
            let resolved = match resolve_candidates(extractor, &candidates, penalized_cdns).await {
                Ok(resolved) => resolved,
                Err(error) => {
                    return terminal_status(&error)
                        .map_or_else(|| Err(error.into()), |status| Ok((status, Vec::new())));
                }
            };

            let streams = selector
                .assemble_attempt_streams(resolved.stream, &candidates[resolved.winner_idx + 1..]);
            let alternate_cdn =
                classify_alternate_cdns(&streams, &candidates, &resolved.substituted_cdns);

            // Take ownership of the full candidate list before `media_info`
            // is consumed by the constructor below. The check-history strip
            // shows all candidates with the selected one marked, so we
            // forward the full Vec rather than just a count. URLs here are
            // unresolved — that's fine, the writer strips them anyway.
            let candidates = std::mem::take(&mut media_info.streams);

            debug!(
                streamer_name = %streamer.name,
                streamer_url = %streamer.url,
                title = %media_info.title,
                categories = ?categories,
                started_at = ?media_info.live_start_time,
                viewers = ?media_info.viewer_count,
                streams = streams.len(),
                candidates = candidates.len(),
                alternate_cdn = ?alternate_cdn,
                media_headers = media_headers.as_ref().map(|h| h.len()).unwrap_or(0),
                extras = media_extras.as_ref().map(|e| e.len()).unwrap_or(0),
                "status=LIVE"
            );

            Ok((
                LiveStatus::Live {
                    credential_binding: None,
                    credential_snapshot: None,
                    title: media_info.title,
                    categories,
                    avatar: media_info.artist_url.clone(),
                    cover_url: media_info.cover_url.clone(),
                    started_at: media_info.live_start_time,
                    viewer_count: media_info.viewer_count,
                    streams,
                    media_headers: media_headers.map(Box::new),
                    media_extras: media_extras.map(Box::new),
                    next_check_hint: None,
                    candidates,
                    alternate_cdn,
                },
                resolved.failed_cdns,
            ))
        } else {
            trace!(
                streamer_name = %streamer.name,
                streamer_url = %streamer.url,
                "status=OFFLINE"
            );
            Ok((LiveStatus::Offline, Vec::new()))
        }
    }

    /// Check status and apply filters.
    ///
    /// # Arguments
    /// * `streamer` - The streamer to check
    /// * `filters` - Filters to apply to the live status
    /// * `cookies` - Optional cookies to use for the request
    /// * `selection_config` - Optional stream selection configuration
    /// * `context` - Resolved configuration for the check
    pub async fn check_status_with_filters(
        &self,
        streamer: &StreamerMetadata,
        filters: &[Filter],
        context: CheckContext<'_>,
    ) -> Result<DetectionResult> {
        self.check_status_with_cookies(streamer, context)
            .await?
            .filtered(filters)
    }

    fn filter_status(status: LiveStatus, filters: &[Filter]) -> Result<LiveStatus> {
        // If offline, no need to filter
        if status.is_offline() {
            return Ok(status);
        }

        // Apply filters
        if let LiveStatus::Live {
            title, categories, ..
        } = &status
        {
            let now = Timestamp::now();
            let mut next_check_hint: Option<Timestamp> = None;

            for filter in filters {
                let matches = filter.matches(title, categories, now);

                if !matches {
                    let reason = match filter.filter_type() {
                        FilterType::TimeBased | FilterType::Cron => {
                            let next_available = filter.next_match_time(now);
                            FilterReason::OutOfSchedule { next_available }
                        }
                        FilterType::Keyword => FilterReason::TitleMismatch,
                        FilterType::Category => FilterReason::CategoryMismatch,
                        FilterType::Regex => FilterReason::TitleMismatch,
                    };

                    return Ok(LiveStatus::Filtered {
                        reason,
                        title: title.clone(),
                        category: category_label(categories),
                    });
                }

                // If the filter is time-based and currently matches, compute the end boundary
                // so `StreamerFsm` can perform a boundary wake while Live.
                if (filter.filter_type() == FilterType::TimeBased
                    || filter.filter_type() == FilterType::Cron)
                    && let Some(end_at) = filter.next_unmatch_time(now)
                {
                    next_check_hint = match next_check_hint {
                        Some(existing) => Some(std::cmp::min(existing, end_at)),
                        None => Some(end_at),
                    };
                }
            }

            // Attach the hint to the live status.
            if let LiveStatus::Live {
                title,
                categories,
                started_at,
                viewer_count,
                avatar,
                cover_url,
                streams,
                media_headers,
                media_extras,
                candidates,
                alternate_cdn,
                ..
            } = status
            {
                return Ok(LiveStatus::Live {
                    credential_binding: None,
                    credential_snapshot: None,
                    title,
                    categories,
                    started_at,
                    viewer_count,
                    avatar,
                    cover_url,
                    streams,
                    media_headers,
                    media_extras,
                    next_check_hint,
                    candidates,
                    alternate_cdn,
                });
            }
        }

        Ok(status)
    }
}

impl Default for StreamDetector {
    fn default() -> Self {
        Self::new()
    }
}

fn terminal_status(error: &ExtractorError) -> Option<LiveStatus> {
    match error {
        ExtractorError::NoStreamsFound => Some(LiveStatus::Offline),
        ExtractorError::StreamerNotFound => Some(LiveStatus::NotFound),
        ExtractorError::StreamerBanned => Some(LiveStatus::Banned),
        ExtractorError::AgeRestrictedContent => Some(LiveStatus::AgeRestricted),
        ExtractorError::RegionLockedContent => Some(LiveStatus::RegionLocked),
        ExtractorError::PrivateContent => Some(LiveStatus::Private),
        ExtractorError::UnsupportedExtractor => Some(LiveStatus::UnsupportedPlatform),
        _ => None,
    }
}

#[derive(Debug)]
struct ResolvedCandidate {
    winner_idx: usize,
    stream: StreamInfo,
    failed_cdns: Vec<String>,
    /// Requested CDN keys that the platform answered with another CDN.
    substituted_cdns: HashSet<String>,
}

/// Resolves `candidates`, best first, and returns the first one that has a URL.
///
/// A platform may answer a request for one CDN with the server of another one,
/// which shows only in the resolved stream. When that server is cooling down,
/// the remaining CDNs of the same quality are asked before it is used.
async fn resolve_candidates(
    extractor: &dyn PlatformExtractor,
    candidates: &[&StreamInfo],
    penalized_cdns: &CdnPenalties,
) -> std::result::Result<ResolvedCandidate, ExtractorError> {
    let mut last_error = None;
    let mut refused = Vec::new();
    let mut substituted_cdns = HashSet::new();
    let mut best: Option<(usize, StreamInfo, u32)> = None;
    for (idx, candidate) in candidates.iter().enumerate() {
        let requested_cdn = canonical_cdn_key(candidate);
        let requested_penalty = penalized_cdns.penalty_for_stream(candidate);
        if let Some((best_idx, _, best_penalty)) = &best {
            if !is_same_quality(candidates[*best_idx], candidate)
                || requested_penalty >= *best_penalty
            {
                break;
            }
            if requested_cdn
                .as_ref()
                .is_some_and(|cdn| substituted_cdns.contains(cdn))
            {
                continue;
            }
        }
        let mut stream = (*candidate).clone();
        match extractor.get_url(&mut stream).await {
            Ok(()) => {
                if let Some(cdn) = requested_cdn
                    && canonical_cdn_key(&stream).is_some_and(|served| served != cdn)
                {
                    substituted_cdns.insert(cdn);
                }
                let penalty = penalized_cdns.penalty_for_stream(&stream);
                if best.as_ref().is_none_or(|(.., held)| penalty < *held) {
                    best = Some((idx, stream, penalty));
                }
                if penalty <= requested_penalty {
                    break;
                }
            }
            Err(error) => {
                // Authentication and shared throttling must reach the operation
                // owner before another candidate can hide the provider evidence.
                // A stream already at hand is still recorded.
                if matches!(
                    error,
                    ExtractorError::Authentication { .. } | ExtractorError::RateLimited { .. }
                ) || terminal_status(&error).is_some()
                {
                    if best.is_some() {
                        warn!(
                            category = error.category(),
                            "stopped looking for a CDN that is not cooling down"
                        );
                        break;
                    }
                    return Err(error);
                }
                refused.push(*candidate);
                warn!(
                    quality = %candidate.quality,
                    stream_format = ?candidate.stream_format,
                    cdn = requested_cdn.as_deref(),
                    category = error.category(),
                    "stream URL candidate failed"
                );
                last_error = Some(error);
            }
        }
    }
    let Some((winner_idx, stream, _)) = best else {
        return Err(last_error
            .unwrap_or_else(|| ExtractorError::Other("No URL resolution candidates".to_owned())));
    };
    Ok(ResolvedCandidate {
        failed_cdns: cdns_without_url(&refused, candidates[winner_idx], &stream),
        winner_idx,
        stream,
        substituted_cdns,
    })
}

/// Streams asked for a URL while looking for another server. Each is a request
/// to the platform.
const MAX_OTHER_SERVER_LOOKUPS: usize = 3;

/// The first of `candidates` that is served from another host than `current`,
/// with its URL there.
async fn find_on_another_server<'a>(
    extractor: &dyn PlatformExtractor,
    selector: &StreamSelector,
    candidates: impl Iterator<Item = &'a StreamInfo>,
    current: &str,
) -> std::result::Result<Option<StreamInfo>, ExtractorError> {
    let current_host = canonical_cdn_key_from_url(current);
    let is_elsewhere = |url: &str| {
        canonical_cdn_key_from_url(url).is_some_and(|host| Some(host) != current_host)
            && !selector.is_url_blacklisted(url)
    };
    for candidate in candidates.take(MAX_OTHER_SERVER_LOOKUPS) {
        let mut stream = candidate.clone();
        match extractor.get_url(&mut stream).await {
            Ok(()) => {}
            Err(
                error
                @ (ExtractorError::Authentication { .. } | ExtractorError::RateLimited { .. }),
            ) => return Err(error),
            Err(_) => continue,
        }
        if is_elsewhere(&stream.url) {
            return Ok(Some(stream));
        }
        let mut backups = std::mem::take(&mut stream.fallback_urls).into_iter();
        if let Some(backup) = backups.find(|url| is_elsewhere(url)) {
            stream.url = backup;
            // The platform's CDN name belongs to the URL replaced here.
            if let Some(serde_json::Value::Object(extras)) = stream.extras.as_mut() {
                extras.remove("cdn");
            }
            return Ok(Some(stream));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    use platforms_parser::media::{StreamFormat, formats::MediaFormat};

    struct FakeExtractor {
        base: platforms_parser::extractor::platform_extractor::Extractor,
        media: std::sync::Mutex<
            Option<std::result::Result<platforms_parser::media::MediaInfo, ExtractorError>>,
        >,
        urls: std::sync::Mutex<std::collections::VecDeque<std::result::Result<(), ExtractorError>>>,
        /// The CDN that answers a request for another one.
        substitutes: HashMap<&'static str, &'static str>,
    }

    impl FakeExtractor {
        fn new(
            media: std::result::Result<platforms_parser::media::MediaInfo, ExtractorError>,
            urls: Vec<std::result::Result<(), ExtractorError>>,
        ) -> Self {
            srec_core::utils::http_client::install_rustls_provider();
            Self {
                base: platforms_parser::extractor::platform_extractor::Extractor::new(
                    "fixture",
                    "https://example.com/channel",
                    reqwest::Client::new(),
                ),
                media: std::sync::Mutex::new(Some(media)),
                urls: std::sync::Mutex::new(urls.into()),
                substitutes: HashMap::new(),
            }
        }
    }

    #[async_trait::async_trait]
    impl PlatformExtractor for FakeExtractor {
        fn get_extractor(&self) -> &platforms_parser::extractor::platform_extractor::Extractor {
            &self.base
        }

        async fn extract(
            &self,
        ) -> std::result::Result<platforms_parser::media::MediaInfo, ExtractorError> {
            self.media.lock().unwrap().take().unwrap()
        }

        async fn get_url(
            &self,
            stream: &mut StreamInfo,
        ) -> std::result::Result<(), ExtractorError> {
            let requested = canonical_cdn_key(stream).unwrap_or_default();
            if let Some(served) = self.substitutes.get(requested.as_str()) {
                stream.extras = Some(serde_json::json!({ "cdn": served }));
            }
            self.urls.lock().unwrap().pop_front().unwrap()
        }
    }

    /// Answers the stream URL of each CDN with the host in `hosts`.
    struct RenamingExtractor {
        fixture: FakeExtractor,
        hosts: HashMap<&'static str, &'static str>,
    }

    #[async_trait::async_trait]
    impl PlatformExtractor for RenamingExtractor {
        fn get_extractor(&self) -> &platforms_parser::extractor::platform_extractor::Extractor {
            self.fixture.get_extractor()
        }

        async fn extract(
            &self,
        ) -> std::result::Result<platforms_parser::media::MediaInfo, ExtractorError> {
            self.fixture.extract().await
        }

        async fn get_url(
            &self,
            stream: &mut StreamInfo,
        ) -> std::result::Result<(), ExtractorError> {
            let cdn = canonical_cdn_key(stream).unwrap_or_default();
            let host = self
                .hosts
                .get(cdn.as_str())
                .ok_or(ExtractorError::NoStreamsFound)?;
            stream.url = format!("https://{host}/live.flv");
            if cdn == "mirrored" {
                stream.fallback_urls = vec!["https://mirror.example.com/live.flv".to_owned()];
            }
            Ok(())
        }
    }

    #[tokio::test]
    async fn another_server_is_one_with_another_host() {
        let extractor = RenamingExtractor {
            fixture: FakeExtractor::new(Err(ExtractorError::NoStreamsFound), Vec::new()),
            hosts: HashMap::from([
                ("alias", "in-use.example.com"),
                ("blocked", "blocked.example.com"),
                ("good", "good.example.com"),
                ("mirrored", "in-use.example.com"),
            ]),
        };
        let selector = StreamSelector::with_config(StreamSelectionConfig {
            blacklisted_cdns: vec!["blocked.example".to_owned()],
            ..Default::default()
        });
        let find = async |cdns: &[&str]| {
            let candidates: Vec<StreamInfo> = cdns
                .iter()
                .map(|cdn| {
                    let mut stream = create_test_stream();
                    stream.extras = Some(serde_json::json!({ "cdn": cdn }));
                    stream
                })
                .collect();
            find_on_another_server(
                &extractor,
                &selector,
                candidates.iter(),
                "https://in-use.example.com/live.flv",
            )
            .await
            .expect("no CDN reports a failure of the account")
            .map(|stream| (canonical_cdn_key(&stream), stream.url))
        };

        // Neither the server in use under another name, nor a CDN that is
        // refused or blocked, can be compared with.
        assert_eq!(find(&["alias", "refused", "blocked"]).await, None);
        assert_eq!(
            find(&["alias", "refused", "good"]).await,
            Some((
                Some("good".to_owned()),
                "https://good.example.com/live.flv".to_owned()
            ))
        );
        // A backup server has no CDN name of its own.
        assert_eq!(
            find(&["mirrored"]).await,
            Some((
                Some("mirror.example.com".to_owned()),
                "https://mirror.example.com/live.flv".to_owned()
            ))
        );
    }

    #[tokio::test]
    async fn detector_keeps_initial_and_url_authentication_errors_typed() {
        let streamer = StreamerMetadata::from_db_model(&srec_sqlite::models::StreamerDbModel::new(
            "fixture",
            "https://example.com/channel",
            "fixture-platform",
        ));
        let detector = StreamDetector::new();
        for during_resolution in [false, true] {
            let authentication = ExtractorError::Authentication {
                code: "-101".into(),
            };
            let extractor = if during_resolution {
                FakeExtractor::new(
                    Ok(platforms_parser::media::MediaInfo::builder(
                        "https://example.com/channel",
                        "fixture",
                        "fixture",
                    )
                    .is_live(true)
                    .streams(vec![create_test_stream()])
                    .build()),
                    vec![Err(authentication)],
                )
            } else {
                FakeExtractor::new(Err(authentication), vec![])
            };
            let error = detector
                .check_status_with_extractor(&streamer, None, None, &extractor)
                .await
                .unwrap_err();
            assert!(
                matches!(error, crate::Error::Extractor(ExtractorError::Authentication { code }) if code == "-101")
            );
        }
        let extractor = FakeExtractor::new(
            Ok(platforms_parser::media::MediaInfo::builder(
                "https://example.com/channel",
                "fixture",
                "fixture",
            )
            .is_live(true)
            .streams(vec![create_test_stream()])
            .build()),
            vec![Err(ExtractorError::Other("signed-url-secret".into()))],
        );
        let error = detector
            .check_status_with_extractor(&streamer, None, None, &extractor)
            .await
            .unwrap_err();
        assert!(matches!(error, crate::Error::Extractor(_)));
        assert!(!error.to_string().contains("signed-url-secret"));
    }

    #[tokio::test]
    async fn candidate_resolution_preserves_auth_and_throttle_evidence() {
        let failures = [
            ExtractorError::Authentication {
                code: "-101".into(),
            },
            ExtractorError::RateLimited {
                code: Some("429".into()),
                retry_after: Some(std::time::Duration::from_secs(3600)),
            },
            ExtractorError::RateLimited {
                code: None,
                retry_after: None,
            },
        ];
        let stream = create_test_stream();
        for error in failures {
            let category = error.category();
            let extractor = FakeExtractor::new(
                Ok(platforms_parser::media::MediaInfo::empty()),
                vec![Err(error), Ok(())],
            );
            let result =
                resolve_candidates(&extractor, &[&stream, &stream], &CdnPenalties::default())
                    .await
                    .unwrap_err();
            assert_eq!(result.category(), category);
            assert_eq!(
                extractor.urls.lock().unwrap().len(),
                1,
                "must stop before hiding account or throttle evidence"
            );
        }
    }

    #[tokio::test]
    async fn candidate_failures_are_errors_but_positive_offline_is_terminal() {
        let stream = create_test_stream();
        let extractor = FakeExtractor::new(
            Ok(platforms_parser::media::MediaInfo::empty()),
            vec![
                Err(ExtractorError::ValidationError("bad candidate".into())),
                Err(ExtractorError::Other("transport failure".into())),
            ],
        );
        let error = resolve_candidates(&extractor, &[&stream, &stream], &CdnPenalties::default())
            .await
            .unwrap_err();
        assert!(terminal_status(&error).is_none());
        assert!(matches!(
            crate::Error::from(error),
            crate::Error::Extractor(_)
        ));
        let extractor = FakeExtractor::new(
            Ok(platforms_parser::media::MediaInfo::empty()),
            vec![Err(ExtractorError::NoStreamsFound), Ok(())],
        );
        let error = resolve_candidates(&extractor, &[&stream, &stream], &CdnPenalties::default())
            .await
            .unwrap_err();
        assert!(matches!(terminal_status(&error), Some(LiveStatus::Offline)));
        assert_eq!(extractor.urls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_room_offering_only_unpreferred_opt_in_streams_is_offline() {
        let streamer = StreamerMetadata::from_db_model(&srec_sqlite::models::StreamerDbModel::new(
            "fixture",
            "https://example.com/channel",
            "fixture-platform",
        ));
        let dash = StreamInfo::builder(
            "https://cdn-a.example.com/origin/index.mpd",
            StreamFormat::Dash,
            MediaFormat::Fmp4,
        )
        .quality("Original")
        .format_opt_in(true)
        .build();
        let extractor = FakeExtractor::new(
            Ok(platforms_parser::media::MediaInfo::builder(
                "https://example.com/channel",
                "fixture",
                "fixture",
            )
            .is_live(true)
            .streams(vec![dash])
            .build()),
            vec![Ok(())],
        );
        let status = StreamDetector::new()
            .check_status_with_extractor(&streamer, None, None, &extractor)
            .await
            .unwrap();
        assert!(matches!(status.status, LiveStatus::Offline), "{status:?}");
    }

    #[tokio::test]
    async fn identity_survives_offline_selection_and_filter_results() {
        let streamer = StreamerMetadata::from_db_model(&srec_sqlite::models::StreamerDbModel::new(
            "fixture",
            "https://example.com/channel",
            "fixture-platform",
        ));
        let metadata = platforms_parser::media::PlatformMetadata {
            platform: "fixture".into(),
            schema_version: 1,
            data: serde_json::json!({"user_id":"456"}),
        };
        let filters = [Filter::Keyword(
            srec_core::domain::filter::KeywordFilter::new(vec![], vec!["fixture".into()]),
        )];
        for (live, streams) in [
            (false, vec![]),
            (true, vec![]),
            (true, vec![create_test_stream()]),
        ] {
            let has_streams = !streams.is_empty();
            let extractor = FakeExtractor::new(
                Ok(platforms_parser::media::MediaInfo::builder(
                    &streamer.url,
                    "fixture",
                    "fixture",
                )
                .is_live(live)
                .streams(streams)
                .platform_metadata(metadata.clone())
                .build()),
                vec![Ok(())],
            );
            let result = StreamDetector::new()
                .check_status_with_extractor(&streamer, None, None, &extractor)
                .await
                .unwrap()
                .filtered(&filters)
                .unwrap();
            assert_eq!(result.platform_metadata, Some(metadata.clone()));
            if has_streams {
                assert!(matches!(result.status, LiveStatus::Filtered { .. }));
            } else {
                assert!(matches!(result.status, LiveStatus::Offline));
            }
        }
    }

    #[tokio::test]
    async fn detector_aggregates_ready_siblings_and_honors_cdn_penalties() {
        let streamer = StreamerMetadata::from_db_model(&srec_sqlite::models::StreamerDbModel::new(
            "fixture",
            "https://example.com/channel",
            "fixture-platform",
        ));
        let make = |url: &str, cdn: &str, priority: u32, needs_res: bool| {
            StreamInfo::builder(url, StreamFormat::Flv, MediaFormat::Flv)
                .quality("原画")
                .bitrate(8_000_000)
                .priority(priority)
                .codec("avc")
                .needs_resolution(needs_res)
                .extras(serde_json::json!({ "cdn": cdn }))
                .build()
        };
        let raw_streams = vec![
            make("https://c1.cdn/live.flv", "c1", 0, false),
            make("https://c2.cdn/live.flv", "c2", 1, false),
            make("https://c3.cdn/live.flv", "c3", 2, true),
        ];
        let extractor = FakeExtractor::new(
            Ok(
                platforms_parser::media::MediaInfo::builder(&streamer.url, "fixture", "fixture")
                    .is_live(true)
                    .streams(raw_streams)
                    .build(),
            ),
            vec![Ok(())],
        );
        let penalties = CdnPenalties::from_iter([("c1", 1)]);
        let result = StreamDetector::new()
            .check_status_with_extractor(&streamer, None, Some(&penalties), &extractor)
            .await
            .unwrap();
        let LiveStatus::Live {
            streams,
            candidates,
            alternate_cdn,
            ..
        } = result.status
        else {
            panic!("expected Live status");
        };
        // c2 jumps ahead of penalized c1; ready c1 is kept as bundled fallback;
        // c3 (needs_resolution) is excluded from the pool and marks UntriedAvailable.
        assert_eq!(candidates.len(), 3);
        assert_eq!(streams.len(), 2);
        assert_eq!(streams[0].url, "https://c2.cdn/live.flv");
        assert_eq!(streams[1].url, "https://c1.cdn/live.flv");
        assert_eq!(alternate_cdn, AlternateCdnAvailability::UntriedAvailable);
        assert!(result.failed_resolution_cdns.is_empty());

        // When candidate 0's get_url() fails on a Huya-shaped room with no prior
        // penalties, resolution falls back to the same-quality alternate CDN
        // (TX 原画) rather than downgrading (AL 蓝光4M) and records "al".
        let huya_streams = vec![
            StreamInfo::builder(
                "https://al.cdn/orig.flv",
                StreamFormat::Flv,
                MediaFormat::Flv,
            )
            .quality("原画")
            .bitrate(10_000)
            .priority(0)
            .extras(serde_json::json!({ "cdn": "AL" }))
            .build(),
            StreamInfo::builder("https://al.cdn/hd.flv", StreamFormat::Flv, MediaFormat::Flv)
                .quality("蓝光4M")
                .bitrate(4_000)
                .priority(0)
                .extras(serde_json::json!({ "cdn": "AL" }))
                .build(),
            StreamInfo::builder(
                "https://tx.cdn/orig.flv",
                StreamFormat::Flv,
                MediaFormat::Flv,
            )
            .quality("原画")
            .bitrate(10_000)
            .priority(20)
            .extras(serde_json::json!({ "cdn": "TX" }))
            .build(),
        ];
        let huya_extractor = FakeExtractor::new(
            Ok(
                platforms_parser::media::MediaInfo::builder(&streamer.url, "fixture", "fixture")
                    .is_live(true)
                    .streams(huya_streams)
                    .build(),
            ),
            vec![
                Err(ExtractorError::ValidationError("AL token failed".into())),
                Ok(()),
            ],
        );
        let huya_result = StreamDetector::new()
            .check_status_with_extractor(&streamer, None, None, &huya_extractor)
            .await
            .unwrap();
        let LiveStatus::Live { streams, .. } = huya_result.status else {
            panic!("expected Live status");
        };
        assert_eq!(streams[0].quality, "原画");
        assert_eq!(streams[0].url, "https://tx.cdn/orig.flv");
        assert_eq!(huya_result.failed_resolution_cdns, vec!["al"]);

        // Preferred CDN hint injection skips a penalized prefix match ("ws" -> "ws-h5").
        let sel_cfg = StreamSelectionConfig {
            preferred_cdns: vec!["ws".into(), "hw".into()],
            ..Default::default()
        };
        let ws_penalized = CdnPenalties::from_iter([("ws-h5", 1)]);
        let merged = StreamDetector::merge_selection_config_into_extras(
            None,
            Some(&sel_cfg),
            Some(&ws_penalized),
        )
        .unwrap();
        assert_eq!(merged["cdn"], "hw");
    }

    /// A cooling server that answers for another CDN is still used when the
    /// other CDNs of that quality are no better, and it counts as one CDN.
    #[tokio::test]
    async fn a_cooling_server_under_another_name_is_kept_over_a_lower_quality() {
        let stream = |quality: &str, cdn: &str| {
            StreamInfo::builder("", StreamFormat::Flv, MediaFormat::Flv)
                .quality(quality)
                .extras(serde_json::json!({ "cdn": cdn }))
                .build()
        };
        let candidates = [
            stream("origin", "hw"),
            stream("origin", "tct"),
            stream("origin", "ws"),
            stream("hd", "al"),
        ];
        let candidates = candidates.iter().collect::<Vec<_>>();
        let penalties = CdnPenalties::from_iter([("ws", 1)]);
        let throttled = ExtractorError::RateLimited {
            code: None,
            retry_after: None,
        };
        for tct in [Ok(()), Err(ExtractorError::NoStreamsFound), Err(throttled)] {
            let mut extractor = FakeExtractor::new(
                Ok(platforms_parser::media::MediaInfo::empty()),
                vec![Ok(()), tct],
            );
            extractor.substitutes = HashMap::from([("hw", "ws"), ("tct", "ws")]);
            let resolved = resolve_candidates(&extractor, &candidates, &penalties)
                .await
                .unwrap();
            assert_eq!(resolved.stream.quality, "origin");
            assert_eq!(canonical_cdn_key(&resolved.stream).as_deref(), Some("ws"));
            assert!(resolved.failed_cdns.is_empty());
        }

        let mut extractor = FakeExtractor::new(
            Ok(platforms_parser::media::MediaInfo::empty()),
            vec![Ok(()), Ok(())],
        );
        extractor.substitutes = HashMap::from([("hw", "ws"), ("tct", "ws")]);
        let resolved = resolve_candidates(&extractor, &candidates, &penalties)
            .await
            .unwrap();
        assert_eq!(
            classify_alternate_cdns(
                std::slice::from_ref(&resolved.stream),
                &candidates,
                &resolved.substituted_cdns,
            ),
            AlternateCdnAvailability::None
        );
    }

    fn create_test_stream() -> StreamInfo {
        StreamInfo {
            url: "https://example.com/stream.flv".to_string(),
            stream_format: StreamFormat::Flv,
            media_format: MediaFormat::Flv,
            quality: "best".to_string(),
            bitrate: 5000000,
            priority: 1,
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
}
