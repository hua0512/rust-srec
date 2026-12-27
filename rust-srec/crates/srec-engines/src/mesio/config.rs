//! Configuration mapping utilities for mesio download engine.
//!
//! This module provides functions to map rust-srec's `DownloadConfig` to
//! the configuration structures used by the mesio crate for HLS, DASH and
//! FLV protocol handling.

use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use mesio::dash::{AudioSelection, DashConfig, LiveStartPolicy, VideoSelection};
use mesio::drm::{ContentKey, DrmConfig, KeyProvider, KeyRequest, StaticKeyProvider};
use mesio::flv::FlvConfig;
use mesio::hls::{HlsConfig, HlsSourceRefresh, RefreshedSource, SourceRefresher};
use mesio::{
    DownloadError, DownloadRequest, DownloaderConfig, GapSkipStrategy, HttpVersionPreference,
};
use reqwest::header::{HeaderName, HeaderValue};
use reqwest::{StatusCode, Url};
use tracing::debug;

use crate::traits::{
    DownloadConfig, DrmKeyError, DrmKeyProvider, DrmKeyRequest, DrmManifestKey, StreamUrlRefresher,
    UrlRefresh,
};
use srec_core::domain::engine_config::{
    MesioDashAudioQuality, MesioDashConfig, MesioDashLiveStart, MesioDashVideoQuality,
    MesioEngineConfig, MesioFlvFixConfig, MesioGapSkipStrategy, MesioHlsVariantSelectionPolicy,
    MesioHttpVersionPreference, MesioSequenceHeaderChangeMode,
};

/// Apply user-configured [`MesioFlvFixConfig`] overrides onto `cfg`.
pub fn apply_flv_fix_config(opts: &MesioFlvFixConfig, cfg: &mut flv_fix::FlvPipelineConfig) {
    if let Some(mode) = opts.sequence_header_change_mode {
        cfg.sequence_header_change_mode = match mode {
            MesioSequenceHeaderChangeMode::Crc32 => flv_fix::SequenceHeaderChangeMode::Crc32,
            MesioSequenceHeaderChangeMode::SemanticSignature => {
                flv_fix::SequenceHeaderChangeMode::SemanticSignature
            }
        };
    }

    if let Some(value) = opts.drop_duplicate_sequence_headers {
        cfg.drop_duplicate_sequence_headers = value;
    }

    if let Some(value) = opts.duplicate_tag_filtering {
        cfg.duplicate_tag_filtering = value;
    }

    if let Some(ref override_cfg) = opts.duplicate_tag_filter_config {
        let mut c = cfg.duplicate_tag_filter_config.clone();
        if let Some(value) = override_cfg.window_capacity_tags {
            c.window_capacity_tags = value;
        }
        if let Some(value) = override_cfg.window_capacity_bytes {
            c.window_capacity_bytes = value;
        }
        if let Some(value) = override_cfg.replay_backjump_threshold_ms {
            c.replay_backjump_threshold_ms = value;
        }
        if let Some(value) = override_cfg.enable_replay_offset_matching {
            c.enable_replay_offset_matching = value;
        }
        cfg.duplicate_tag_filter_config = c;
    }
}

/// Build HLS configuration from rust-srec `DownloadConfig`.
///
/// Maps headers, cookies, and proxy settings from the download configuration
/// to `mesio::HlsConfig`, applies persisted `MesioEngineConfig.hls`
/// overrides, and attaches any configured CENC DRM keys.
pub fn build_hls_config(
    config: &DownloadConfig,
    engine_config: &MesioEngineConfig,
) -> Result<HlsConfig, DownloadError> {
    let mut hls = HlsConfig::default();
    apply_network(&mut hls.base, config);
    apply_hls_engine_overrides(&mut hls, engine_config);
    hls.drm = build_drm_config(config, engine_config)?;
    Ok(hls)
}

/// Build DRM CENC configuration from `DownloadConfig.drm_key_provider` and
/// `MesioEngineConfig.drm`.
///
/// Keys in `drm.key_file` are loaded first; inline `drm.keys` entries override
/// matching KIDs from the file. When a per-download dynamic [`DrmKeyProvider`]
/// is attached, it is consulted first so a global engine-level fallback key
/// cannot shadow stream-specific license negotiation, falling back to static
/// keys if the dynamic provider returns `Ok(None)`.
pub fn build_drm_config(
    config: &DownloadConfig,
    engine_config: &MesioEngineConfig,
) -> Result<DrmConfig, DownloadError> {
    let static_provider = build_static_drm_provider(engine_config)?;
    let dynamic_provider = config
        .drm_key_provider
        .as_ref()
        .map(|provider| Arc::new(EngineDrmKeyProvider(Arc::clone(provider))));

    match (dynamic_provider, static_provider) {
        (Some(dynamic), Some(static_keys)) => {
            Ok(DrmConfig::with_provider(Arc::new(CompositeKeyProvider {
                dynamic,
                static_keys,
            })))
        }
        (Some(dynamic), None) => Ok(DrmConfig::with_provider(dynamic)),
        (None, Some(static_keys)) => Ok(DrmConfig::with_static_keys(static_keys)),
        (None, None) => Ok(DrmConfig::disabled()),
    }
}

fn build_static_drm_provider(
    engine_config: &MesioEngineConfig,
) -> Result<Option<StaticKeyProvider>, DownloadError> {
    let Some(ref drm) = engine_config.drm else {
        return Ok(None);
    };
    let mut provider = if let Some(path) = drm
        .key_file
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
    {
        StaticKeyProvider::from_key_file(Path::new(path))?
    } else {
        StaticKeyProvider::new()
    };
    for spec in &drm.keys {
        provider.add_key_spec(spec)?;
    }
    Ok((!provider.is_empty()).then_some(provider))
}

#[derive(Debug)]
struct EngineDrmKeyProvider(Arc<dyn DrmKeyProvider>);

impl KeyProvider for EngineDrmKeyProvider {
    fn resolve_key<'a>(
        &'a self,
        request: &'a KeyRequest,
    ) -> BoxFuture<'a, Result<Option<ContentKey>, DownloadError>> {
        let engine_req = DrmKeyRequest {
            kid: request.kid,
            key_uri: request.key_uri.clone(),
            key_format: request.key_format.clone(),
            manifest_keys: request
                .manifest_keys
                .iter()
                .map(|entry| DrmManifestKey {
                    uri: entry.uri.clone(),
                    key_format: entry.key_format.clone(),
                    key_id: entry.key_id,
                })
                .collect(),
        };
        Box::pin(async move {
            self.0
                .resolve_key(&engine_req)
                .await
                .map_err(map_drm_key_error)
        })
    }
}

#[derive(Debug)]
struct CompositeKeyProvider {
    dynamic: Arc<EngineDrmKeyProvider>,
    static_keys: StaticKeyProvider,
}

impl KeyProvider for CompositeKeyProvider {
    fn resolve_key<'a>(
        &'a self,
        request: &'a KeyRequest,
    ) -> BoxFuture<'a, Result<Option<ContentKey>, DownloadError>> {
        Box::pin(async move {
            if let Some(key) = self.dynamic.resolve_key(request).await? {
                return Ok(Some(key));
            }
            self.static_keys.resolve_key(request).await
        })
    }
}

/// The engine's view of a download's [`UrlRefresh`].
pub(super) fn build_source_refresh(refresh: &UrlRefresh) -> HlsSourceRefresh {
    HlsSourceRefresh {
        refresher: Arc::new(EngineSourceRefresher(Arc::clone(&refresh.refresher))),
        expires_at: Some(refresh.expires_at),
    }
}

#[derive(Debug)]
struct EngineSourceRefresher(Arc<dyn StreamUrlRefresher>);

impl SourceRefresher for EngineSourceRefresher {
    fn refresh<'a>(
        &'a self,
        current: &'a Url,
    ) -> BoxFuture<'a, Result<RefreshedSource, DownloadError>> {
        Box::pin(async move {
            let refreshed = self.0.refresh(current.as_str()).await.map_err(|error| {
                DownloadError::Internal {
                    reason: error.to_string(),
                }
            })?;
            Ok(RefreshedSource {
                url: DownloadRequest::from_url(&refreshed.url)?.url,
                expires_at: refreshed.expires_at,
            })
        })
    }
}

fn map_drm_key_error(err: DrmKeyError) -> DownloadError {
    match err {
        DrmKeyError::Unauthorized { status, url, .. } => DownloadError::http_status(
            StatusCode::from_u16(status).unwrap_or(StatusCode::FORBIDDEN),
            url,
            "DRM license",
        ),
        DrmKeyError::RateLimited {
            status,
            url,
            retry_after,
        } => DownloadError::rate_limited(
            StatusCode::from_u16(status).unwrap_or(StatusCode::TOO_MANY_REQUESTS),
            url,
            "DRM license",
            retry_after,
        ),
        DrmKeyError::Unsupported(feature) => DownloadError::Unsupported {
            protocol: "drm",
            feature,
        },
        DrmKeyError::Timeout(reason) => DownloadError::Timeout { reason },
        DrmKeyError::Network(reason) => DownloadError::StreamNetwork { reason },
        DrmKeyError::Decryption(reason) => DownloadError::Decryption { reason },
    }
}

fn apply_hls_engine_overrides(hls: &mut HlsConfig, engine_config: &MesioEngineConfig) {
    let Some(ref cfg) = engine_config.hls else {
        return;
    };

    let ms = Duration::from_millis;

    if let Some(ref base) = cfg.base {
        if let Some(v) = base.timeout_ms {
            hls.base.timeout = ms(v);
        }
        if let Some(v) = base.connect_timeout_ms {
            hls.base.connect_timeout = ms(v);
        }
        if let Some(v) = base.read_timeout_ms {
            hls.base.read_timeout = ms(v);
        }
        // `base.write_timeout_ms` is kept in persisted JSON for backwards
        // compatibility; reqwest does not expose a write timeout.
        if let Some(v) = base.follow_redirects {
            hls.base.follow_redirects = v;
        }
        if let Some(ref v) = base.user_agent {
            hls.base.user_agent = v.clone();
        }
        if let Some(v) = base.danger_accept_invalid_certs {
            hls.base.danger_accept_invalid_certs = v;
        }
        if let Some(ref v) = base.params {
            hls.base.params = v.clone();
        }
        if let Some(v) = base.force_ipv4 {
            hls.base.force_ipv4 = v;
        }
        if let Some(v) = base.force_ipv6 {
            hls.base.force_ipv6 = v;
        }
        if let Some(ref v) = base.http_version {
            hls.base.http_version = map_http_version(v);
        }
        if let Some(v) = base.http2_keep_alive_interval_ms {
            hls.base.http2_keep_alive_interval = Some(ms(v));
        }
        if let Some(v) = base.pool_max_idle_per_host {
            hls.base.pool_max_idle_per_host = v;
        }
        if let Some(v) = base.pool_idle_timeout_ms {
            hls.base.pool_idle_timeout = ms(v);
        }
    }

    if let Some(ref pc) = cfg.playlist_config {
        if let Some(v) = pc.initial_playlist_fetch_timeout_ms {
            hls.playlist.initial_playlist_fetch_timeout = ms(v);
        }
        if let Some(v) = pc.live_refresh_interval_ms {
            hls.playlist.live_refresh_interval = ms(v);
        }
        if let Some(v) = pc.live_max_refresh_retries {
            hls.playlist.live_max_refresh_retries = v;
        }
        if let Some(v) = pc.live_refresh_retry_delay_ms {
            hls.playlist.live_refresh_retry_delay = ms(v);
        }
        if let Some(ref policy) = pc.variant_selection_policy {
            hls.playlist.variant_selection_policy = map_variant_selection_policy(policy);
        }
        if let Some(v) = pc.adaptive_refresh_enabled {
            hls.playlist.adaptive_refresh_enabled = v;
        }
        if let Some(v) = pc.adaptive_refresh_min_interval_ms {
            hls.playlist.adaptive_refresh_min_interval = ms(v);
        }
        if let Some(v) = pc.adaptive_refresh_max_interval_ms {
            hls.playlist.adaptive_refresh_max_interval = ms(v);
        }
    }

    if let Some(ref sc) = cfg.scheduler_config {
        if let Some(v) = sc.download_concurrency {
            hls.scheduler.download_concurrency = v.max(1);
        }
        if let Some(v) = sc.processed_segment_buffer_multiplier {
            hls.scheduler.processed_segment_buffer_multiplier = v.max(1);
        }
    }

    if let Some(ref fc) = cfg.fetcher_config {
        if let Some(v) = fc.segment_download_timeout_ms {
            hls.fetcher.segment_download_timeout = ms(v);
        }
        if let Some(v) = fc.max_segment_retries {
            hls.fetcher.max_segment_retries = v;
        }
        if let Some(v) = fc.segment_retry_delay_base_ms {
            hls.fetcher.segment_retry_delay_base = ms(v);
        }
        if let Some(v) = fc.max_segment_retry_delay_ms {
            hls.fetcher.max_segment_retry_delay = ms(v);
        }
        if let Some(value) = fc.segment_retry_deadline_ms {
            hls.fetcher.segment_retry_deadline =
                value.map(ms).filter(|deadline| !deadline.is_zero());
        }
        if let Some(v) = fc.progress_emit_min_bytes {
            hls.fetcher.progress_emit_min_bytes = v;
        }
        if let Some(v) = fc.progress_emit_min_interval_ms {
            hls.fetcher.progress_emit_min_interval = ms(v);
        }
        // Key fetch settings live on `HlsDecryptionConfig`; map them from the
        // persisted `fetcher_config` JSON object for backwards compatibility.
        if let Some(v) = fc.key_download_timeout_ms {
            hls.decryption.key_download_timeout = ms(v);
        }
        if let Some(v) = fc.max_key_retries {
            hls.decryption.max_key_retries = v;
        }
        if let Some(v) = fc.key_retry_delay_base_ms {
            hls.decryption.key_retry_delay_base = ms(v);
        }
        if let Some(v) = fc.max_key_retry_delay_ms {
            hls.decryption.max_key_retry_delay = ms(v);
        }
    }

    if let Some(ref dc) = cfg.decryption_config {
        if let Some(v) = dc.key_cache_ttl_ms {
            hls.decryption.key_cache_ttl = ms(v);
        }
        if let Some(v) = dc.offload_decryption_to_cpu_pool {
            hls.decryption.offload_decryption_to_cpu_pool = v;
        }
    }

    // Optional durations: use tri-state (missing => unchanged, null => clear, value => set)
    if let Some(ref oc) = cfg.output_config {
        if let Some(value) = oc.live_max_overall_stall_duration_ms {
            hls.output.live_max_overall_stall_duration = value.map(ms);
        }
        if let Some(v) = oc.gap_evaluation_interval_ms {
            hls.output.gap_evaluation_interval = ms(v.max(1));
        }
        if let Some(v) = oc.max_pending_init_segments {
            hls.output.max_retained_init_payloads = v;
        }
        if let Some(ref v) = oc.live_gap_strategy {
            hls.output.live_gap_strategy = map_gap_strategy(v);
        }
        if let Some(ref v) = oc.vod_gap_strategy {
            hls.output.vod_gap_strategy = map_gap_strategy(v);
        }
        if let Some(value) = oc.vod_segment_timeout_ms {
            hls.output.vod_segment_timeout = value.map(ms);
        }
        if let Some(ref limits) = oc.buffer_limits {
            if let Some(v) = limits.max_segments {
                hls.output.buffer_limits.max_segments = v;
            }
            if let Some(v) = limits.max_bytes {
                hls.output.buffer_limits.max_bytes = v;
            }
        }
        if let Some(v) = oc.metrics_enabled {
            hls.output.metrics_enabled = v;
        }
    }
}

fn map_gap_strategy(strategy: &MesioGapSkipStrategy) -> GapSkipStrategy {
    let ms = Duration::from_millis;

    match strategy {
        MesioGapSkipStrategy::WaitIndefinitely => GapSkipStrategy::WaitIndefinitely,
        MesioGapSkipStrategy::SkipAfterCount { count } => GapSkipStrategy::SkipAfterCount(*count),
        MesioGapSkipStrategy::SkipAfterDuration { duration_ms } => {
            GapSkipStrategy::SkipAfterDuration(ms(*duration_ms))
        }
        MesioGapSkipStrategy::SkipAfterBoth { count, duration_ms } => {
            GapSkipStrategy::SkipAfterBoth {
                count: *count,
                duration: ms(*duration_ms),
            }
        }
    }
}

fn map_variant_selection_policy(
    policy: &MesioHlsVariantSelectionPolicy,
) -> mesio::hls::HlsVariantSelectionPolicy {
    match policy {
        MesioHlsVariantSelectionPolicy::HighestBitrate => {
            mesio::hls::HlsVariantSelectionPolicy::HighestBitrate
        }
        MesioHlsVariantSelectionPolicy::LowestBitrate => {
            mesio::hls::HlsVariantSelectionPolicy::LowestBitrate
        }
        MesioHlsVariantSelectionPolicy::ClosestToBitrate { target_bitrate } => {
            mesio::hls::HlsVariantSelectionPolicy::ClosestToBitrate(*target_bitrate)
        }
        MesioHlsVariantSelectionPolicy::AudioOnly => {
            mesio::hls::HlsVariantSelectionPolicy::AudioOnly
        }
        MesioHlsVariantSelectionPolicy::VideoOnly => {
            mesio::hls::HlsVariantSelectionPolicy::VideoOnly
        }
        MesioHlsVariantSelectionPolicy::MatchingResolution { width, height } => {
            mesio::hls::HlsVariantSelectionPolicy::MatchingResolution {
                width: *width,
                height: *height,
            }
        }
    }
}

fn map_http_version(version: &MesioHttpVersionPreference) -> HttpVersionPreference {
    match version {
        MesioHttpVersionPreference::Auto => HttpVersionPreference::Auto,
        MesioHttpVersionPreference::Http2Only => HttpVersionPreference::Http2Only,
        MesioHttpVersionPreference::Http1Only => HttpVersionPreference::Http1Only,
    }
}

/// Build DASH configuration from rust-srec `DownloadConfig`.
///
/// Maps headers, cookies and proxy settings like [`build_hls_config`], applies
/// `MesioEngineConfig.dash`, and validates the result with
/// [`DashConfig::validate`].
pub fn build_dash_config(
    config: &DownloadConfig,
    engine_config: &MesioEngineConfig,
) -> Result<DashConfig, DownloadError> {
    let mut dash = DashConfig::default();
    apply_network(&mut dash.base, config);

    if let Some(ref cfg) = engine_config.dash {
        apply_dash_engine_overrides(&mut dash, cfg);
    }

    dash.drm = build_drm_config(config, engine_config)?;
    dash.validate()?;
    Ok(dash)
}

fn apply_dash_engine_overrides(dash: &mut DashConfig, cfg: &MesioDashConfig) {
    let ms = Duration::from_millis;
    dash.selection.video = map_dash_video_quality(cfg.video_quality);
    dash.selection.audio = map_dash_audio_quality(cfg.audio_quality);
    dash.selection.include_video = cfg.include_video;
    dash.selection.include_audio = cfg.include_audio;
    dash.selection.audio_language = cfg
        .audio_language
        .as_deref()
        .map(|language| language.trim().to_owned());
    dash.scheduler.download_concurrency = cfg.download_concurrency;
    dash.manifest.fetch_timeout = ms(cfg.manifest_timeout_ms);
    dash.manifest.min_refresh_interval = ms(cfg.min_refresh_interval_ms);
    dash.manifest.max_refresh_retries = cfg.max_refresh_retries;
    dash.fetcher.segment_download_timeout = ms(cfg.segment_timeout_ms);
    dash.fetcher.max_segment_retries = cfg.max_segment_retries;
    dash.live_start = map_dash_live_start(cfg.live_start);
}

fn map_dash_video_quality(quality: MesioDashVideoQuality) -> VideoSelection {
    match quality {
        MesioDashVideoQuality::Highest => VideoSelection::Highest,
        MesioDashVideoQuality::Lowest => VideoSelection::Lowest,
        MesioDashVideoQuality::MaxHeight { height } => VideoSelection::MaxHeight(height),
        MesioDashVideoQuality::ClosestBandwidth { bandwidth } => {
            VideoSelection::ClosestBandwidth(bandwidth)
        }
    }
}

fn map_dash_audio_quality(quality: MesioDashAudioQuality) -> AudioSelection {
    match quality {
        MesioDashAudioQuality::Highest => AudioSelection::Highest,
        MesioDashAudioQuality::Lowest => AudioSelection::Lowest,
        MesioDashAudioQuality::ClosestBandwidth { bandwidth } => {
            AudioSelection::ClosestBandwidth(bandwidth)
        }
    }
}

fn map_dash_live_start(live_start: MesioDashLiveStart) -> LiveStartPolicy {
    match live_start {
        MesioDashLiveStart::Auto => LiveStartPolicy::PresentationDelay(None),
        MesioDashLiveStart::LiveEdge => LiveStartPolicy::LiveEdge,
        MesioDashLiveStart::Delay { delay_ms } => {
            LiveStartPolicy::PresentationDelay(Some(Duration::from_millis(delay_ms)))
        }
    }
}

/// Build FLV configuration from rust-srec `DownloadConfig`.
///
/// Maps headers, cookies, and proxy settings like [`build_hls_config`] and
/// applies the engine's buffer size and stall timeout.
pub fn build_flv_config(config: &DownloadConfig, engine_config: &MesioEngineConfig) -> FlvConfig {
    let mut flv = FlvConfig {
        buffer_size: engine_config.buffer_size,
        ..FlvConfig::default()
    };
    apply_network(&mut flv.base, config);

    if let Some(ref flv_override) = engine_config.flv
        && let Some(value) = flv_override.media_stall_timeout_ms
    {
        flv.media_stall_timeout = value
            .map(Duration::from_millis)
            .filter(|timeout| !timeout.is_zero());
    }

    flv
}

/// Applies the download's headers, cookies and proxy target to a mesio base
/// config.
fn apply_network(base: &mut DownloaderConfig, config: &DownloadConfig) {
    let cookie = config.cookies.as_deref().map(|cookies| ("Cookie", cookies));
    let headers = config
        .headers
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .chain(cookie);
    for (key, value) in headers {
        debug!("Adding header: {}", key);
        if let (Ok(name), Ok(value)) = (HeaderName::from_str(key), HeaderValue::from_str(value)) {
            base.headers.insert(name, value);
        }
    }

    base.proxy = config.proxy.clone();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use crate::DownloadProtocol;
    use srec_core::domain::proxy::{ProxyEndpoint, ProxyTarget};

    fn create_test_download_config() -> DownloadConfig {
        DownloadConfig::new(
            "https://example.com/stream.m3u8",
            PathBuf::from("/tmp/downloads"),
            "test-streamer",
            "test-streamer",
            "test-session",
        )
        .with_filename_template("test-stream")
        .with_output_format("ts")
        .with_protocol(DownloadProtocol::Hls)
        .with_processing_enabled(false)
    }

    #[test]
    fn flv_downloads_use_the_configured_buffer_size() {
        let engine_config = MesioEngineConfig {
            buffer_size: 256 * 1024,
            ..MesioEngineConfig::default()
        };
        let flv_config = build_flv_config(&create_test_download_config(), &engine_config);
        assert_eq!(flv_config.buffer_size, 256 * 1024);
    }

    #[test]
    fn flv_stall_timeout_override_applies_and_null_disables_it() {
        let download = create_test_download_config();
        let stall_timeout = |flv: serde_json::Value| {
            let engine_config: MesioEngineConfig =
                serde_json::from_value(serde_json::json!({ "flv": flv })).unwrap();
            build_flv_config(&download, &engine_config).media_stall_timeout
        };

        assert_eq!(
            stall_timeout(serde_json::json!({ "media_stall_timeout_ms": 5000 })),
            Some(Duration::from_secs(5))
        );
        assert_eq!(
            stall_timeout(serde_json::json!({ "media_stall_timeout_ms": null })),
            None
        );
        assert_eq!(
            stall_timeout(serde_json::json!({ "media_stall_timeout_ms": 0 })),
            None
        );
    }

    #[test]
    fn test_build_hls_config_applies_engine_overrides() {
        let config = create_test_download_config();
        let engine_config: MesioEngineConfig = serde_json::from_str(
            r#"
            {
              "hls": {
                "base": {
                  "read_timeout_ms": 1234,
                  "http_version": "http1_only",
                  "pool_max_idle_per_host": 7
                },
                "playlist_config": {
                  "live_refresh_interval_ms": 777,
                  "variant_selection_policy": { "type": "closest_to_bitrate", "target_bitrate": 9000 }
                },
                "scheduler_config": {
                  "download_concurrency": 9,
                  "processed_segment_buffer_multiplier": 2
                },
                "fetcher_config": {
                  "max_segment_retries": 42,
                  "max_segment_retry_delay_ms": 5555,
                  "segment_retry_deadline_ms": null,
                  "key_download_timeout_ms": 4444,
                  "max_key_retries": 6,
                  "key_retry_delay_base_ms": 333,
                  "max_key_retry_delay_ms": 6666,
                  "progress_emit_min_bytes": 0,
                  "progress_emit_min_interval_ms": 0
                },
                "decryption_config": {
                  "offload_decryption_to_cpu_pool": true,
                  "key_cache_ttl_ms": 3000
                },
                "output_config": {
                  "live_gap_strategy": { "type":"skip_after_both","count":10,"duration_ms":1000 },
                  "vod_segment_timeout_ms": null,
                  "buffer_limits": { "max_segments": 11, "max_bytes": 123456 },
                  "metrics_enabled": false
                }
              }
            }
            "#,
        )
        .unwrap();

        let hls_config = build_hls_config(&config, &engine_config).unwrap();
        assert_eq!(hls_config.scheduler.download_concurrency, 9);
        assert_eq!(hls_config.scheduler.processed_segment_buffer_multiplier, 2);

        assert_eq!(hls_config.base.read_timeout, Duration::from_millis(1234));
        assert_eq!(hls_config.base.pool_max_idle_per_host, 7);
        assert_eq!(
            hls_config.base.http_version,
            HttpVersionPreference::Http1Only
        );

        assert_eq!(
            hls_config.playlist.live_refresh_interval,
            Duration::from_millis(777)
        );
        assert!(matches!(
            hls_config.playlist.variant_selection_policy,
            mesio::hls::HlsVariantSelectionPolicy::ClosestToBitrate(9000)
        ));

        assert_eq!(hls_config.fetcher.max_segment_retries, 42);
        assert_eq!(
            hls_config.fetcher.max_segment_retry_delay,
            Duration::from_millis(5555)
        );
        assert!(hls_config.fetcher.segment_retry_deadline.is_none());
        assert_eq!(hls_config.fetcher.progress_emit_min_bytes, 0);
        assert_eq!(
            hls_config.fetcher.progress_emit_min_interval,
            Duration::ZERO
        );

        assert_eq!(
            hls_config.decryption.key_download_timeout,
            Duration::from_millis(4444)
        );
        assert_eq!(hls_config.decryption.max_key_retries, 6);
        assert_eq!(
            hls_config.decryption.key_retry_delay_base,
            Duration::from_millis(333)
        );
        assert_eq!(
            hls_config.decryption.max_key_retry_delay,
            Duration::from_millis(6666)
        );
        assert!(hls_config.decryption.offload_decryption_to_cpu_pool);

        assert_eq!(
            hls_config.decryption.key_cache_ttl,
            Duration::from_millis(3000)
        );

        assert!(matches!(
            hls_config.output.live_gap_strategy,
            GapSkipStrategy::SkipAfterBoth { count: 10, duration }
                if duration == Duration::from_millis(1000)
        ));
        assert!(hls_config.output.vod_segment_timeout.is_none());
        assert_eq!(hls_config.output.buffer_limits.max_segments, 11);
        assert_eq!(hls_config.output.buffer_limits.max_bytes, 123456);
        assert!(!hls_config.output.metrics_enabled);

        // Settings saved by earlier versions still load: the retired cache
        // groups are ignored, the retired `custom` policy records the highest
        // bitrate, and `segment_retry_deadline_ms: 0` disables the retry time
        // cap.
        let legacy: MesioEngineConfig = serde_json::from_str(
            r#"{
              "hls": {
                "playlist_config": {
                  "variant_selection_policy": { "type": "custom", "value": "1080p" }
                },
                "fetcher_config": { "segment_retry_deadline_ms": 0 },
                "processor_config": { "processed_segment_ttl_ms": 15000 },
                "cache_config": { "playlist_ttl_ms": 1000, "decryption_key_ttl_ms": 3000 }
              }
            }"#,
        )
        .unwrap();
        let legacy_hls = build_hls_config(&config, &legacy).unwrap();
        assert!(matches!(
            legacy_hls.playlist.variant_selection_policy,
            mesio::hls::HlsVariantSelectionPolicy::HighestBitrate
        ));
        assert!(legacy_hls.fetcher.segment_retry_deadline.is_none());
    }

    fn dash_engine_config(dash: serde_json::Value) -> MesioEngineConfig {
        serde_json::from_value(serde_json::json!({ "dash": dash })).unwrap()
    }

    #[test]
    fn build_dash_config_maps_request_settings() {
        let mut config = create_test_download_config();
        config.url = "https://example.com/live.mpd".to_string();
        config.headers = vec![("Referer".to_string(), "https://example.com".to_string())];
        config.cookies = Some("auth=secret".to_string());
        config.proxy =
            ProxyTarget::Explicit(ProxyEndpoint::new("socks5://proxy.example.com:1080", None));

        let dash = build_dash_config(&config, &MesioEngineConfig::default()).unwrap();

        let header = |name| {
            dash.base
                .headers
                .get(name)
                .map(|value| value.to_str().unwrap().to_owned())
        };
        assert_eq!(
            header(reqwest::header::REFERER).as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            header(reqwest::header::COOKIE).as_deref(),
            Some("auth=secret")
        );
        assert_eq!(dash.base.proxy, config.proxy);

        // HLS and FLV builders share `apply_network` for headers, cookies and proxy.
        let hls = build_hls_config(&config, &MesioEngineConfig::default()).unwrap();
        let flv = build_flv_config(&config, &MesioEngineConfig::default());
        for base in [&hls.base, &flv.base] {
            assert_eq!(
                base.headers
                    .get(reqwest::header::COOKIE)
                    .and_then(|v| v.to_str().ok()),
                Some("auth=secret")
            );
            assert_eq!(base.proxy, config.proxy);
        }

        let direct = build_dash_config(
            &create_test_download_config(),
            &MesioEngineConfig::default(),
        )
        .unwrap();
        assert_eq!(direct.base.proxy, ProxyTarget::Direct);
    }

    #[test]
    fn build_dash_config_applies_engine_overrides() {
        let config = create_test_download_config();
        let engine_config = dash_engine_config(serde_json::json!({
            "video_quality": { "type": "max_height", "height": 720 },
            "audio_quality": { "type": "lowest" },
            "audio_language": " pt-BR ",
            "include_video": true,
            "include_audio": false,
            "download_concurrency": 2,
            "manifest_timeout_ms": 3000,
            "min_refresh_interval_ms": 500,
            "max_refresh_retries": 9,
            "segment_timeout_ms": 4000,
            "max_segment_retries": 7,
            "live_start": { "type": "delay", "delay_ms": 6000 }
        }));

        let dash = build_dash_config(&config, &engine_config).unwrap();

        assert_eq!(dash.selection.video, VideoSelection::MaxHeight(720));
        assert_eq!(dash.selection.audio, AudioSelection::Lowest);
        assert_eq!(dash.selection.audio_language.as_deref(), Some("pt-BR"));
        assert!(dash.selection.include_video);
        assert!(!dash.selection.include_audio);
        assert_eq!(dash.scheduler.download_concurrency, 2);
        assert_eq!(dash.manifest.fetch_timeout, Duration::from_millis(3000));
        assert_eq!(
            dash.manifest.min_refresh_interval,
            Duration::from_millis(500)
        );
        assert_eq!(dash.manifest.max_refresh_retries, 9);
        assert_eq!(
            dash.fetcher.segment_download_timeout,
            Duration::from_millis(4000)
        );
        assert_eq!(dash.fetcher.max_segment_retries, 7);
        assert_eq!(
            dash.live_start,
            LiveStartPolicy::PresentationDelay(Some(Duration::from_millis(6000)))
        );

        let edge = dash_engine_config(serde_json::json!({
            "video_quality": { "type": "closest_bandwidth", "bandwidth": 3000000 },
            "live_start": { "type": "live_edge" }
        }));
        let dash = build_dash_config(&config, &edge).unwrap();
        assert_eq!(
            dash.selection.video,
            VideoSelection::ClosestBandwidth(3_000_000)
        );
        assert_eq!(dash.live_start, LiveStartPolicy::LiveEdge);
    }

    #[test]
    fn build_dash_config_rejects_unusable_settings_as_configuration_errors() {
        let config = create_test_download_config();
        for dash in [
            serde_json::json!({ "include_video": false, "include_audio": false }),
            serde_json::json!({ "download_concurrency": 0 }),
            serde_json::json!({ "manifest_timeout_ms": 0 }),
            serde_json::json!({ "min_refresh_interval_ms": 0 }),
            serde_json::json!({ "segment_timeout_ms": 0 }),
            serde_json::json!({ "video_quality": { "type": "max_height", "height": 0 } }),
            serde_json::json!({ "video_quality": { "type": "closest_bandwidth", "bandwidth": 0 } }),
            serde_json::json!({ "audio_quality": { "type": "closest_bandwidth", "bandwidth": 0 } }),
            serde_json::json!({ "audio_language": "" }),
            serde_json::json!({ "audio_language": "english please" }),
            serde_json::json!({ "audio_language": "toolongsubtag" }),
        ] {
            let result = build_dash_config(&config, &dash_engine_config(dash.clone()));
            assert!(
                matches!(result, Err(DownloadError::Configuration { .. })),
                "{dash}"
            );
        }
    }

    #[test]
    fn test_mesio_flv_fix_config_apply() {
        let json = r#"
        {
          "flv_fix": {
            "sequence_header_change_mode": "semantic_signature",
            "drop_duplicate_sequence_headers": true,
            "duplicate_tag_filtering": true,
            "duplicate_tag_filter_config": {
              "window_capacity_tags": 123,
              "window_capacity_bytes": 1048576,
              "replay_backjump_threshold_ms": 5000,
              "enable_replay_offset_matching": true
            }
          }
        }"#;
        let parsed: MesioEngineConfig = serde_json::from_str(json).unwrap();
        let opts = parsed.flv_fix.unwrap();

        let mut cfg = flv_fix::FlvPipelineConfig::default();
        apply_flv_fix_config(&opts, &mut cfg);

        assert_eq!(
            cfg.sequence_header_change_mode,
            flv_fix::SequenceHeaderChangeMode::SemanticSignature
        );
        assert!(cfg.drop_duplicate_sequence_headers);
        assert!(cfg.duplicate_tag_filtering);
        assert_eq!(cfg.duplicate_tag_filter_config.window_capacity_tags, 123);
        assert_eq!(
            cfg.duplicate_tag_filter_config.window_capacity_bytes,
            1048576
        );
        assert_eq!(
            cfg.duplicate_tag_filter_config.replay_backjump_threshold_ms,
            5000
        );
        assert!(
            cfg.duplicate_tag_filter_config
                .enable_replay_offset_matching
        );
    }

    #[test]
    fn mesio_dash_defaults_match_the_engine() {
        let ours = MesioDashConfig::default();
        let engine = DashConfig::default();
        let ms = Duration::from_millis;
        assert_eq!(engine.selection.video, VideoSelection::Highest);
        assert_eq!(ours.video_quality, MesioDashVideoQuality::Highest);
        assert_eq!(engine.selection.audio, AudioSelection::Highest);
        assert_eq!(ours.audio_quality, MesioDashAudioQuality::Highest);
        assert_eq!(ours.audio_language, engine.selection.audio_language);
        assert_eq!(ours.include_video, engine.selection.include_video);
        assert_eq!(ours.include_audio, engine.selection.include_audio);
        assert_eq!(
            ours.download_concurrency,
            engine.scheduler.download_concurrency
        );
        assert_eq!(ms(ours.manifest_timeout_ms), engine.manifest.fetch_timeout);
        assert_eq!(
            ms(ours.min_refresh_interval_ms),
            engine.manifest.min_refresh_interval
        );
        assert_eq!(
            ours.max_refresh_retries,
            engine.manifest.max_refresh_retries
        );
        assert_eq!(
            ms(ours.segment_timeout_ms),
            engine.fetcher.segment_download_timeout
        );
        assert_eq!(ours.max_segment_retries, engine.fetcher.max_segment_retries);
        assert_eq!(engine.live_start, LiveStartPolicy::PresentationDelay(None));
        assert_eq!(ours.live_start, MesioDashLiveStart::Auto);
    }

    #[tokio::test]
    async fn build_hls_and_dash_configs_wire_drm_keys_with_inline_override() {
        use mesio::drm::KeyRequest;
        use srec_core::domain::engine_config::MesioDrmConfig;

        let config = create_test_download_config();
        let dir = tempfile::tempdir().unwrap();
        let key_file = dir.path().join("keys.txt");
        std::fs::write(
            &key_file,
            "00112233445566778899aabbccddeeff:11111111111111111111111111111111\n*:22222222222222222222222222222222\n",
        )
        .unwrap();

        let engine_config = MesioEngineConfig {
            drm: Some(MesioDrmConfig {
                keys: vec![
                    "00112233-4455-6677-8899-aabbccddeeff:33333333333333333333333333333333"
                        .to_owned(),
                ],
                key_file: Some(key_file.to_string_lossy().into_owned()),
            }),
            ..MesioEngineConfig::default()
        };

        let hls = build_hls_config(&config, &engine_config).unwrap();
        let dash = build_dash_config(&config, &engine_config).unwrap();
        assert!(hls.drm.is_enabled());
        assert!(dash.drm.is_enabled());

        let req = KeyRequest::new;
        for provider in [
            hls.drm.key_provider.unwrap(),
            dash.drm.key_provider.unwrap(),
        ] {
            assert_eq!(
                provider
                    .resolve_key(&req([
                        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb,
                        0xcc, 0xdd, 0xee, 0xff,
                    ]))
                    .await
                    .unwrap(),
                Some([0x33; 16])
            );
            assert_eq!(
                provider.resolve_key(&req([0xaa; 16])).await.unwrap(),
                Some([0x22; 16])
            );
        }

        // A dynamic per-download provider takes precedence over static fallback
        // keys and falls back when it returns Ok(None), while preserving error
        // classifications.
        #[derive(Debug)]
        struct TestDynamicProvider;
        impl DrmKeyProvider for TestDynamicProvider {
            fn resolve_key<'a>(
                &'a self,
                request: &'a DrmKeyRequest,
            ) -> BoxFuture<'a, Result<Option<[u8; 16]>, DrmKeyError>> {
                Box::pin(async move {
                    if request.kid == [0xaa; 16] {
                        Ok(Some([0x99; 16]))
                    } else if request.kid == [0xee; 16] {
                        Err(DrmKeyError::Unauthorized {
                            status: 403,
                            url: "https://license.example/drm?token=secret".to_owned(),
                            message: "forbidden".to_owned(),
                        })
                    } else if request.kid == [0xef; 16] {
                        Err(DrmKeyError::RateLimited {
                            status: 429,
                            url: "https://license.example/drm".to_owned(),
                            retry_after: Duration::from_secs(30),
                        })
                    } else {
                        Ok(None)
                    }
                })
            }
        }

        let dyn_config = config
            .clone()
            .with_drm_key_provider(Arc::new(TestDynamicProvider));
        let composed = build_hls_config(&dyn_config, &engine_config)
            .unwrap()
            .drm
            .key_provider
            .unwrap();
        assert_eq!(
            composed.resolve_key(&req([0xaa; 16])).await.unwrap(),
            Some([0x99; 16])
        );
        assert_eq!(
            composed
                .resolve_key(&req([
                    0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc,
                    0xdd, 0xee, 0xff,
                ]))
                .await
                .unwrap(),
            Some([0x33; 16])
        );
        assert!(matches!(
            composed.resolve_key(&req([0xee; 16])).await,
            Err(DownloadError::HttpStatus {
                status: StatusCode::FORBIDDEN,
                ..
            })
        ));
        assert!(matches!(
            composed.resolve_key(&req([0xef; 16])).await,
            Err(DownloadError::RateLimited {
                status: StatusCode::TOO_MANY_REQUESTS,
                ..
            })
        ));

        let bad_engine = MesioEngineConfig {
            drm: Some(MesioDrmConfig {
                keys: vec!["not-a-valid-key".to_owned()],
                key_file: None,
            }),
            ..MesioEngineConfig::default()
        };
        assert!(matches!(
            build_hls_config(&config, &bad_engine),
            Err(DownloadError::Configuration { .. })
        ));
        assert!(matches!(
            build_dash_config(&config, &bad_engine),
            Err(DownloadError::Configuration { .. })
        ));
    }
}
