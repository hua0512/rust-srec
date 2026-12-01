//! Configuration mapping utilities for mesio download engine.
//!
//! This module provides functions to map rust-srec's `DownloadConfig` to
//! the configuration structures used by the mesio crate for HLS, DASH and
//! FLV protocol handling.

use std::str::FromStr;
use std::time::Duration;

use mesio::dash::{AudioSelection, LiveStartPolicy, VideoSelection};
use mesio::flv::FlvProtocolConfig;
use mesio::proxy::{ProxyAuth, ProxyConfig, ProxyType};
use mesio::{
    DashConfig, DashProtocolBuilder, DownloadError, DownloaderConfig, FlvProtocolBuilder,
    HlsProtocolBuilder,
};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use tracing::debug;

use crate::traits::DownloadConfig;
use srec_core::domain::engine_config::{
    MesioDashAudioQuality, MesioDashConfig, MesioDashLiveStart, MesioDashVideoQuality,
    MesioEngineConfig, MesioFlvFixConfig, MesioGapSkipStrategy, MesioHlsVariantSelectionPolicy,
    MesioHttpVersionPreference, MesioSequenceHeaderChangeMode,
};
use srec_core::domain::proxy::{ProxyEndpoint, ProxyTarget};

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

/// Build HLS configuration from rust-srec DownloadConfig using HlsProtocolBuilder.
///
/// Maps headers, cookies, and proxy settings from the download configuration
/// to the mesio HlsConfig structure using the builder pattern. Only the
/// download's own headers are sent, never mesio's default request headers.
pub fn build_hls_config(
    config: &DownloadConfig,
    engine_config: &MesioEngineConfig,
) -> mesio::hls::HlsConfig {
    let builder = HlsProtocolBuilder::new()
        .headers(HeaderMap::new())
        .with_config(|c| apply_network(&mut c.base, config));

    let builder = apply_hls_engine_overrides(builder, engine_config);

    builder.get_config()
}

fn apply_hls_engine_overrides(
    mut builder: HlsProtocolBuilder,
    engine_config: &MesioEngineConfig,
) -> HlsProtocolBuilder {
    let Some(ref cfg) = engine_config.hls else {
        return builder;
    };

    let ms = std::time::Duration::from_millis;

    if let Some(ref base) = cfg.base {
        if let Some(v) = base.timeout_ms {
            builder = builder.timeout(ms(v));
        }
        if let Some(v) = base.connect_timeout_ms {
            builder = builder.connect_timeout(ms(v));
        }
        if let Some(v) = base.read_timeout_ms {
            builder = builder.read_timeout(ms(v));
        }
        if let Some(v) = base.write_timeout_ms {
            builder = builder.write_timeout(ms(v));
        }
        if let Some(v) = base.follow_redirects {
            builder = builder.follow_redirects(v);
        }
        if let Some(ref v) = base.user_agent {
            builder = builder.user_agent(v.clone());
        }
        if let Some(v) = base.danger_accept_invalid_certs {
            builder = builder.danger_accept_invalid_certs(v);
        }

        builder = builder.with_config(|hls_config| {
            if let Some(ref v) = base.params {
                hls_config.base.params = v.clone();
            }
            if let Some(v) = base.force_ipv4 {
                hls_config.base.force_ipv4 = v;
            }
            if let Some(v) = base.force_ipv6 {
                hls_config.base.force_ipv6 = v;
            }
            if let Some(v) = base.http_version.as_ref() {
                hls_config.base.http_version = map_http_version(v);
            }
            if let Some(v) = base.http2_keep_alive_interval_ms {
                hls_config.base.http2_keep_alive_interval = Some(ms(v));
            }
            if let Some(v) = base.pool_max_idle_per_host {
                hls_config.base.pool_max_idle_per_host = v;
            }
            if let Some(v) = base.pool_idle_timeout_ms {
                hls_config.base.pool_idle_timeout = ms(v);
            }
        });
    }

    if let Some(ref pc) = cfg.playlist_config {
        if let Some(v) = pc.initial_playlist_fetch_timeout_ms {
            builder = builder.initial_playlist_fetch_timeout(ms(v));
        }
        if let Some(v) = pc.live_refresh_interval_ms {
            builder = builder.live_refresh_interval(ms(v));
        }
        if let Some(v) = pc.live_max_refresh_retries {
            builder = builder.live_max_refresh_retries(v);
        }
        if let Some(v) = pc.live_refresh_retry_delay_ms {
            builder = builder.live_refresh_retry_delay(ms(v));
        }
        if let Some(ref policy) = pc.variant_selection_policy {
            builder = builder.variant_selection_policy(map_variant_selection_policy(policy));
        }

        builder = builder.with_config(|hls_config| {
            if let Some(v) = pc.adaptive_refresh_enabled {
                hls_config.playlist_config.adaptive_refresh_enabled = v;
            }
            if let Some(v) = pc.adaptive_refresh_min_interval_ms {
                hls_config.playlist_config.adaptive_refresh_min_interval = ms(v);
            }
            if let Some(v) = pc.adaptive_refresh_max_interval_ms {
                hls_config.playlist_config.adaptive_refresh_max_interval = ms(v);
            }
        });
    }

    if let Some(ref sc) = cfg.scheduler_config {
        if let Some(v) = sc.download_concurrency {
            builder = builder.download_concurrency(v.max(1));
        }

        builder = builder.with_config(|hls_config| {
            if let Some(v) = sc.processed_segment_buffer_multiplier {
                hls_config
                    .scheduler_config
                    .processed_segment_buffer_multiplier = v.max(1);
            }
        });
    }

    if let Some(ref fc) = cfg.fetcher_config {
        if let Some(v) = fc.segment_download_timeout_ms {
            builder = builder.segment_download_timeout(ms(v));
        }
        if let Some(v) = fc.max_segment_retries {
            builder = builder.max_segment_retries(v);
        }
        if let Some(v) = fc.segment_retry_delay_base_ms {
            builder = builder.segment_retry_delay_base(ms(v));
        }
        if let Some(value) = fc.segment_retry_deadline_ms {
            builder = builder.segment_retry_deadline(value.map(ms));
        }
        if let Some(v) = fc.key_download_timeout_ms {
            builder = builder.key_download_timeout(ms(v));
        }
        if let Some(v) = fc.max_key_retries {
            builder = builder.max_key_retries(v);
        }
        if let Some(v) = fc.key_retry_delay_base_ms {
            builder = builder.key_retry_delay_base(ms(v));
        }
        builder = builder.with_config(|hls_config| {
            if let Some(v) = fc.max_segment_retry_delay_ms {
                hls_config.fetcher_config.max_segment_retry_delay = ms(v);
            }
            if let Some(v) = fc.max_key_retry_delay_ms {
                hls_config.fetcher_config.max_key_retry_delay = ms(v);
            }
            if let Some(v) = fc.progress_emit_min_bytes {
                hls_config.fetcher_config.progress_emit_min_bytes = v;
            }
            if let Some(v) = fc.progress_emit_min_interval_ms {
                hls_config.fetcher_config.progress_emit_min_interval = ms(v);
            }
        });
    }

    if let Some(pc) = cfg.processor_config.as_ref()
        && let Some(v) = pc.processed_segment_ttl_ms
    {
        builder = builder.processed_segment_ttl(ms(v));
    }

    if let Some(ref dc) = cfg.decryption_config {
        if let Some(v) = dc.key_cache_ttl_ms {
            builder = builder.decryption_key_cache_ttl(ms(v));
        }
        if let Some(v) = dc.offload_decryption_to_cpu_pool {
            builder = builder.offload_decryption_to_cpu_pool(v);
        }
    }

    if let Some(ref cc) = cfg.cache_config {
        if let Some(v) = cc.playlist_ttl_ms {
            builder = builder.hls_playlist_cache_ttl(ms(v));
        }
        if let Some(v) = cc.segment_ttl_ms {
            builder = builder.hls_segment_cache_ttl(ms(v));
        }
        if let Some(v) = cc.decryption_key_ttl_ms {
            builder = builder.hls_decryption_key_cache_ttl(ms(v));
        }
    }

    // Optional durations: use tri-state (missing => unchanged, null => clear, value => set)
    if let Some(ref oc) = cfg.output_config {
        if let Some(value) = oc.live_max_overall_stall_duration_ms {
            builder = builder.live_max_overall_stall_duration(value.map(ms));
        }

        builder = builder.with_config(|hls_config| {
            if let Some(v) = oc.gap_evaluation_interval_ms {
                hls_config.output_config.gap_evaluation_interval = ms(v.max(1));
            }
            if let Some(v) = oc.max_pending_init_segments {
                hls_config.output_config.max_pending_init_segments = v;
            }
            if let Some(ref v) = oc.live_gap_strategy {
                hls_config.output_config.live_gap_strategy = map_gap_strategy(v);
            }
            if let Some(ref v) = oc.vod_gap_strategy {
                hls_config.output_config.vod_gap_strategy = map_gap_strategy(v);
            }
            if let Some(value) = oc.vod_segment_timeout_ms {
                hls_config.output_config.vod_segment_timeout = value.map(ms);
            }
            if let Some(ref limits) = oc.buffer_limits {
                if let Some(v) = limits.max_segments {
                    hls_config.output_config.buffer_limits.max_segments = v;
                }
                if let Some(v) = limits.max_bytes {
                    hls_config.output_config.buffer_limits.max_bytes = v;
                }
            }
            if let Some(v) = oc.metrics_enabled {
                hls_config.output_config.metrics_enabled = v;
            }
        });
    }

    builder
}

fn map_gap_strategy(strategy: &MesioGapSkipStrategy) -> mesio::hls::config::GapSkipStrategy {
    let ms = std::time::Duration::from_millis;

    match strategy {
        MesioGapSkipStrategy::WaitIndefinitely => {
            mesio::hls::config::GapSkipStrategy::WaitIndefinitely
        }
        MesioGapSkipStrategy::SkipAfterCount { count } => {
            mesio::hls::config::GapSkipStrategy::SkipAfterCount(*count)
        }
        MesioGapSkipStrategy::SkipAfterDuration { duration_ms } => {
            mesio::hls::config::GapSkipStrategy::SkipAfterDuration(ms(*duration_ms))
        }
        MesioGapSkipStrategy::SkipAfterBoth { count, duration_ms } => {
            mesio::hls::config::GapSkipStrategy::SkipAfterBoth {
                count: *count,
                duration: ms(*duration_ms),
            }
        }
    }
}

fn map_variant_selection_policy(
    policy: &MesioHlsVariantSelectionPolicy,
) -> mesio::hls::config::HlsVariantSelectionPolicy {
    match policy {
        MesioHlsVariantSelectionPolicy::HighestBitrate => {
            mesio::hls::config::HlsVariantSelectionPolicy::HighestBitrate
        }
        MesioHlsVariantSelectionPolicy::LowestBitrate => {
            mesio::hls::config::HlsVariantSelectionPolicy::LowestBitrate
        }
        MesioHlsVariantSelectionPolicy::ClosestToBitrate { target_bitrate } => {
            mesio::hls::config::HlsVariantSelectionPolicy::ClosestToBitrate(*target_bitrate)
        }
        MesioHlsVariantSelectionPolicy::AudioOnly => {
            mesio::hls::config::HlsVariantSelectionPolicy::AudioOnly
        }
        MesioHlsVariantSelectionPolicy::VideoOnly => {
            mesio::hls::config::HlsVariantSelectionPolicy::VideoOnly
        }
        MesioHlsVariantSelectionPolicy::MatchingResolution { width, height } => {
            mesio::hls::config::HlsVariantSelectionPolicy::MatchingResolution {
                width: *width,
                height: *height,
            }
        }
        MesioHlsVariantSelectionPolicy::Custom { value } => {
            mesio::hls::config::HlsVariantSelectionPolicy::Custom(value.clone())
        }
    }
}

fn map_http_version(version: &MesioHttpVersionPreference) -> mesio::config::HttpVersionPreference {
    match version {
        MesioHttpVersionPreference::Auto => mesio::config::HttpVersionPreference::Auto,
        MesioHttpVersionPreference::Http2Only => mesio::config::HttpVersionPreference::Http2Only,
        MesioHttpVersionPreference::Http1Only => mesio::config::HttpVersionPreference::Http1Only,
    }
}

/// Build DASH configuration from rust-srec DownloadConfig using
/// DashProtocolBuilder.
///
/// Maps headers, cookies and proxy settings like [`build_hls_config`], applies
/// `MesioEngineConfig.dash`, and rejects settings the engine cannot run with
/// as [`DownloadError::Configuration`].
pub fn build_dash_config(
    config: &DownloadConfig,
    engine_config: &MesioEngineConfig,
) -> Result<DashConfig, DownloadError> {
    let mut builder = DashProtocolBuilder::new()
        .headers(HeaderMap::new())
        .with_config(|c| apply_network(&mut c.base, config));

    if let Some(ref dash) = engine_config.dash {
        builder = apply_dash_engine_overrides(builder, dash)?;
    }

    let dash_config = builder.get_config();
    dash_config.validate()?;
    Ok(dash_config)
}

fn apply_dash_engine_overrides(
    builder: DashProtocolBuilder,
    cfg: &MesioDashConfig,
) -> Result<DashProtocolBuilder, DownloadError> {
    let invalid = |reason: &str| DownloadError::Configuration {
        reason: format!("DASH: {reason}"),
    };
    if cfg.download_concurrency == 0 {
        return Err(invalid("download_concurrency must be at least 1"));
    }
    for (name, value) in [
        ("manifest_timeout_ms", cfg.manifest_timeout_ms),
        ("min_refresh_interval_ms", cfg.min_refresh_interval_ms),
        ("segment_timeout_ms", cfg.segment_timeout_ms),
    ] {
        if value == 0 {
            return Err(invalid(&format!("{name} must be positive")));
        }
    }
    match cfg.video_quality {
        MesioDashVideoQuality::MaxHeight { height: 0 } => {
            return Err(invalid("video_quality height must be positive"));
        }
        MesioDashVideoQuality::ClosestBandwidth { bandwidth: 0 } => {
            return Err(invalid("video_quality bandwidth must be positive"));
        }
        _ => {}
    }
    if let MesioDashAudioQuality::ClosestBandwidth { bandwidth: 0 } = cfg.audio_quality {
        return Err(invalid("audio_quality bandwidth must be positive"));
    }

    let ms = Duration::from_millis;
    let mut builder = builder
        .video_selection(map_dash_video_quality(cfg.video_quality))
        .audio_selection(map_dash_audio_quality(cfg.audio_quality))
        .include_video(cfg.include_video)
        .include_audio(cfg.include_audio)
        .download_concurrency(cfg.download_concurrency)
        .manifest_fetch_timeout(ms(cfg.manifest_timeout_ms))
        .min_refresh_interval(ms(cfg.min_refresh_interval_ms))
        .max_refresh_retries(cfg.max_refresh_retries)
        .segment_download_timeout(ms(cfg.segment_timeout_ms))
        .max_segment_retries(cfg.max_segment_retries)
        .live_start(map_dash_live_start(cfg.live_start));
    if let Some(language) = cfg.audio_language.as_deref() {
        let language = language.trim();
        if !is_language_tag(language) {
            return Err(invalid(
                "audio_language must be a language tag such as 'en' or 'pt-BR'",
            ));
        }
        builder = builder.audio_language(language);
    }
    Ok(builder)
}

/// Language tag shape: subtags of 1 to 8 ASCII letters or digits separated by
/// '-'. The engine matches tags case-insensitively.
fn is_language_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.split('-').all(|subtag| {
            (1..=8).contains(&subtag.len()) && subtag.chars().all(|c| c.is_ascii_alphanumeric())
        })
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

/// Build FLV configuration from rust-srec DownloadConfig using FlvProtocolBuilder.
///
/// Maps headers, cookies, and proxy settings like [`build_hls_config`] and
/// applies the engine's buffer size.
pub fn build_flv_config(
    config: &DownloadConfig,
    engine_config: &MesioEngineConfig,
) -> FlvProtocolConfig {
    let builder = FlvProtocolBuilder::new()
        .headers(HeaderMap::new())
        .buffer_size(engine_config.buffer_size)
        .with_config(|c| apply_network(&mut c.base, config));

    let builder = if let Some(ref flv) = engine_config.flv
        && let Some(value) = flv.media_stall_timeout_ms
    {
        builder.media_stall_timeout(value.map(std::time::Duration::from_millis))
    } else {
        builder
    };

    builder.get_config()
}

/// Applies the download's headers, cookies and route to a mesio base config.
/// An explicit proxy replaces the environment's proxy; a direct route turns
/// it off.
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

    (base.proxy, base.use_system_proxy) = match &config.proxy {
        ProxyTarget::Explicit(endpoint) => (Some(mesio_proxy(endpoint)), false),
        ProxyTarget::System => (None, true),
        ProxyTarget::Direct => (None, false),
    };
}

/// Mesio's form of a proxy: the address, the protocol spoken to the proxy,
/// and the login.
fn mesio_proxy(endpoint: &ProxyEndpoint) -> ProxyConfig {
    let url = endpoint.url.trim();
    let scheme = url
        .split_once("://")
        .map(|(scheme, _)| scheme.to_ascii_lowercase());
    let proxy_type = match scheme.as_deref() {
        Some("socks5" | "socks5h") => ProxyType::Socks5,
        Some("https") => ProxyType::Https,
        _ => ProxyType::Http,
    };
    ProxyConfig {
        url: url.to_owned(),
        proxy_type,
        auth: endpoint.login().map(|(username, password)| ProxyAuth {
            username: username.to_owned(),
            password: password.to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use crate::DownloadProtocol;

    fn create_test_download_config() -> DownloadConfig {
        DownloadConfig {
            managed_credentials: false,
            credential_binding: None,
            url: "https://example.com/stream.m3u8".to_string(),
            output_dir: PathBuf::from("/tmp/downloads"),
            filename_template: "test-stream".to_string(),
            output_format: "ts".to_string(),
            max_segment_duration_secs: 0,
            max_segment_size_bytes: 0,
            proxy: ProxyTarget::Direct,
            cookies: None,
            headers: Vec::new(),
            streamer_id: "test-streamer".to_string(),
            streamer_name: "test-streamer".to_string(),
            session_id: "test-session".to_string(),
            initial_segment_index: 0,
            protocol: DownloadProtocol::Hls,
            force_protocol: false,
            enable_processing: false,
            engines_override: None,
        }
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
            Some(std::time::Duration::from_secs(5))
        );
        assert_eq!(
            stall_timeout(serde_json::json!({ "media_stall_timeout_ms": null })),
            None
        );
    }

    fn endpoint(url: &str, login: Option<(&str, &str)>) -> ProxyEndpoint {
        ProxyEndpoint::new(
            url,
            login.map(|(user, pass)| (user.to_owned(), pass.to_owned())),
        )
    }

    #[test]
    fn mesio_speaks_the_proxy_scheme() {
        for (url, proxy_type) in [
            ("http://proxy.example.com:8080", ProxyType::Http),
            ("https://secure-proxy.example.com:443", ProxyType::Https),
            ("socks5://socks-proxy.example.com:1080", ProxyType::Socks5),
            ("SOCKS5H://socks-proxy.example.com:1080", ProxyType::Socks5),
        ] {
            let proxy = mesio_proxy(&endpoint(url, None));
            assert_eq!(proxy.proxy_type, proxy_type, "{url}");
            assert_eq!(proxy.url, url);
            assert!(proxy.auth.is_none());
        }
    }

    #[test]
    fn mesio_receives_the_login_as_written() {
        let proxy = mesio_proxy(&endpoint(
            "socks5h://proxy.example:1080",
            Some(("us@er:x/", "p%20ss w@rd")),
        ));
        assert_eq!(proxy.url, "socks5h://proxy.example:1080");
        let auth = proxy.auth.unwrap();
        assert_eq!(
            (auth.username.as_str(), auth.password.as_str()),
            ("us@er:x/", "p%20ss w@rd")
        );
        assert!(
            !format!(
                "{:?}",
                mesio_proxy(&endpoint(
                    "http://proxy.example:8080",
                    Some(("user", "secret"))
                ))
            )
            .contains("secret")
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
                  "max_key_retry_delay_ms": 6666,
                  "progress_emit_min_bytes": 0,
                  "progress_emit_min_interval_ms": 0
                },
                "processor_config": {
                  "processed_segment_ttl_ms": 60000
                },
                "decryption_config": {
                  "offload_decryption_to_cpu_pool": true,
                  "key_cache_ttl_ms": 3600000
                },
                "cache_config": {
                  "playlist_ttl_ms": 1000,
                  "segment_ttl_ms": 2000,
                  "decryption_key_ttl_ms": 3000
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

        let hls_config = build_hls_config(&config, &engine_config);
        // Structured overrides take precedence over shortcuts.
        assert_eq!(hls_config.scheduler_config.download_concurrency, 9);
        assert_eq!(
            hls_config
                .scheduler_config
                .processed_segment_buffer_multiplier,
            2
        );

        assert_eq!(
            hls_config.base.read_timeout,
            std::time::Duration::from_millis(1234)
        );
        assert_eq!(hls_config.base.pool_max_idle_per_host, 7);
        assert!(matches!(
            hls_config.base.http_version,
            mesio::config::HttpVersionPreference::Http1Only
        ));

        assert_eq!(
            hls_config.playlist_config.live_refresh_interval,
            std::time::Duration::from_millis(777)
        );
        assert!(matches!(
            hls_config.playlist_config.variant_selection_policy,
            mesio::hls::config::HlsVariantSelectionPolicy::ClosestToBitrate(9000)
        ));

        assert_eq!(hls_config.fetcher_config.max_segment_retries, 42);
        assert_eq!(
            hls_config.fetcher_config.max_segment_retry_delay,
            std::time::Duration::from_millis(5555)
        );
        assert!(hls_config.fetcher_config.segment_retry_deadline.is_none());
        assert_eq!(
            hls_config.fetcher_config.max_key_retry_delay,
            std::time::Duration::from_millis(6666)
        );
        assert_eq!(hls_config.fetcher_config.progress_emit_min_bytes, 0);
        assert_eq!(
            hls_config.fetcher_config.progress_emit_min_interval,
            std::time::Duration::ZERO
        );
        assert_eq!(
            hls_config.processor_config.processed_segment_ttl,
            std::time::Duration::from_millis(60000)
        );
        assert!(hls_config.decryption_config.offload_decryption_to_cpu_pool);
        assert_eq!(
            hls_config.decryption_config.key_cache_ttl,
            std::time::Duration::from_millis(3600000)
        );
        assert_eq!(
            hls_config.cache_config.playlist_ttl,
            std::time::Duration::from_millis(1000)
        );
        assert_eq!(
            hls_config.cache_config.segment_ttl,
            Some(std::time::Duration::from_millis(2000))
        );
        assert_eq!(
            hls_config.cache_config.decryption_key_ttl,
            Some(std::time::Duration::from_millis(3000))
        );

        assert!(matches!(
            hls_config.output_config.live_gap_strategy,
            mesio::hls::config::GapSkipStrategy::SkipAfterBoth { count: 10, duration }
                if duration == std::time::Duration::from_millis(1000)
        ));
        assert!(hls_config.output_config.vod_segment_timeout.is_none());
        assert_eq!(hls_config.output_config.buffer_limits.max_segments, 11);
        assert_eq!(hls_config.output_config.buffer_limits.max_bytes, 123456);
        assert!(!hls_config.output_config.metrics_enabled);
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
        let proxy = dash.base.proxy.unwrap();
        assert_eq!(proxy.proxy_type, ProxyType::Socks5);

        let direct = build_dash_config(
            &create_test_download_config(),
            &MesioEngineConfig::default(),
        )
        .unwrap();
        assert!(direct.base.proxy.is_none());
        assert!(!direct.base.use_system_proxy);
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
        let engine = mesio::DashConfig::default();
        let ms = |value: u64| std::time::Duration::from_millis(value);
        assert_eq!(engine.selection.video, mesio::dash::VideoSelection::Highest);
        assert_eq!(ours.video_quality, MesioDashVideoQuality::Highest);
        assert_eq!(engine.selection.audio, mesio::dash::AudioSelection::Highest);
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
        assert_eq!(
            engine.live_start,
            mesio::dash::LiveStartPolicy::PresentationDelay(None)
        );
        assert_eq!(ours.live_start, MesioDashLiveStart::Auto);
    }
}
