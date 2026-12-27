//! The HLS engine: two owned loops plus an off-thread crypto pool.
//!
//! ```text
//! Task A  PlaylistWatcher    async playlist polling; emits PlaylistSnapshot
//!                                |  (coalescing watch channel)
//! Task B  Scheduler Reactor  owns SegmentStateStore; plans snapshots; drives
//!                            bounded fetch-and-process tasks (JoinSet);
//!                            forwards AssemblerInput downstream
//!                                |  (bounded mpsc, permit-reserve)
//! Task C  SequenceAssembler  reorder by MSN, init gating, gap policy,
//!                            terminal events -> HlsStreamEvent
//! ```
//!
//! Control-plane state lives in exactly one place — the reactor. Data-plane
//! payloads move by value as `Bytes` handles. See
//! `crates/mesio/docs/HLS_ENGINE_ARCHITECTURE.md` for the full design.

mod decrypt;
pub(crate) mod output;
pub(crate) mod planner;
pub(crate) mod source_refresh;
pub(crate) mod watcher;

pub(crate) use crate::segment_engine::{
    assembler, budget, crypto, descriptor, fetch, identity, reactor, store,
};

use std::sync::Arc;

use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};
use url::Url;

use crate::config::{
    IdentityPolicyConfig, SegmentEngineConfig, SegmentFetcherConfig, SegmentOutputConfig,
};
use crate::downloader::ClientPool;
use crate::drm::cenc_sink::{CencDecryptSink, CencKeyCache};
use crate::hls::config::HlsConfig;
use crate::hls::events::HlsStreamEvent;
use crate::hls::playlist::PlaylistEngine;
use crate::hls::source_refresh::HlsSourceRefresh;
use crate::hls::twitch_processor::TwitchPlaylistProcessor;
use crate::segment_engine::config::{FetchConfig, OutputConfig, SegmentCoreConfig};
use crate::segment_engine::metrics::PerformanceMetrics;
use crate::session::EventSink;
use crate::{DownloadError, DownloaderConfig};

use assembler::{AssemblerExit, SequenceAssembler};
use budget::ByteBudget;
use crypto::{CryptoBackend, CryptoExecutor, KeyCache};
use decrypt::HlsDecryptor;
use fetch::FetchContext;
use identity::{SegmentIdentityPolicy, StripQueryIdentity};
use output::HlsEventSink;
use planner::PlannerContext;
pub(crate) use reactor::Terminal;
use reactor::{ReactorConfig, run_reactor};
use source_refresh::SourceRefreshDriver;
use store::StoreConfig;
use watcher::PlaylistWatcher;

pub struct EngineHandles {
    pub(crate) watcher: JoinHandle<()>,
    pub(crate) reactor: JoinHandle<Terminal>,
    pub(crate) assembler: JoinHandle<AssemblerExit>,
    pub(crate) performance_metrics: Option<Arc<PerformanceMetrics>>,
}

impl EngineHandles {
    #[cfg(test)]
    pub(crate) async fn join_all(self) {
        let _ = self.watcher.await;
        let _ = self.reactor.await;
        let _ = self.assembler.await;
    }
}

/// `start` with a client pool built from `config.base`, for tests that drive
/// the HLS engine directly.
#[cfg(test)]
pub(crate) async fn start_standalone(
    initial_url: String,
    config: HlsConfig,
    cancel: CancellationToken,
) -> Result<
    (
        mpsc::Receiver<Result<HlsStreamEvent, DownloadError>>,
        EngineHandles,
    ),
    DownloadError,
> {
    config.validate()?;
    let clients = Arc::new(ClientPool::new(&config.base)?);
    start_with_events(initial_url, Arc::new(config), clients, cancel, None, None).await
}

pub(crate) async fn start_with_events(
    initial_url: String,
    config: Arc<HlsConfig>,
    clients: Arc<ClientPool>,
    cancel: CancellationToken,
    events: Option<EventSink>,
    mut source_refresh: Option<HlsSourceRefresh>,
) -> Result<
    (
        mpsc::Receiver<Result<HlsStreamEvent, DownloadError>>,
        EngineHandles,
    ),
    DownloadError,
> {
    config.validate()?;
    let performance_metrics = config
        .output
        .metrics_enabled
        .then(|| Arc::new(PerformanceMetrics::new()));

    // --- Initial playlist + variant selection (one-shot, before any task) ---
    let playlist_engine = Arc::new(
        PlaylistEngine::new(Arc::clone(&clients), Arc::clone(&config)).with_events(events.clone()),
    );
    let mut source_url = initial_url;
    let initial = match playlist_engine.load_media_playlist(&source_url).await {
        Err(refusal) => {
            // A failover source is started long after its URL was issued.
            let refreshed = match source_refresh.as_mut() {
                Some(refresh) => {
                    refresh_expired_source(refresh, &playlist_engine, &source_url, &refusal).await
                }
                None => None,
            };
            let Some(refreshed) = refreshed else {
                return Err(refusal);
            };
            source_url = refreshed.source.url.into();
            refreshed.media
        }
        Ok(initial) => initial,
    };
    let parse_url = |url: &str| {
        Url::parse(url).map_err(|e| DownloadError::Playlist {
            reason: format!(
                "invalid media playlist URL {}: {e}",
                crate::redact::redact_url_str(url)
            ),
        })
    };
    let media_playlist_url = parse_url(&initial.url)?;
    let source_refresh = match source_refresh {
        Some(refresh) => Some(SourceRefreshDriver::new(
            refresh,
            parse_url(&source_url)?,
            Arc::clone(&playlist_engine),
            &config.playlist,
        )),
        None => None,
    };
    let initial_media_playlist = initial.playlist;
    let base_url = initial.base_url;
    let is_live = !initial_media_playlist.end_list;
    let initial_media_sequence = initial_media_playlist.media_sequence;
    info!(
        live = is_live,
        media_sequence = initial_media_sequence,
        url = %crate::redact::Redacted(&media_playlist_url),
        "starting HLS engine"
    );

    // --- Shared data-plane context ---
    let engine = &config.engine;
    let budget = Arc::new(ByteBudget::new(
        engine.max_inflight_download_bytes,
        engine.max_processing_bytes,
    ));
    let crypto_backend = if config.decryption.offload_decryption_to_cpu_pool {
        CryptoBackend::TokioBlocking
    } else {
        CryptoBackend::Inline
    };
    let core_config = Arc::new(SegmentCoreConfig::from(config.as_ref()));
    let decryptor = HlsDecryptor::new(
        CryptoExecutor::new(crypto_backend),
        KeyCache::new(
            config.decryption.key_cache_ttl,
            config.decryption.key_cache_max_entries,
        ),
        config.decryption.clone(),
    );
    let fetch_ctx = Arc::new(FetchContext {
        clients: Arc::clone(&clients),
        config: Arc::clone(&core_config),
        budget,
        decryptor: Some(Arc::new(decryptor)),
        metrics: performance_metrics.clone(),
        cancel: cancel.clone(),
        events: events.clone(),
    });

    // --- Identity policy + planner context (per-source) ---
    let policy = identity_policy(&engine.identity_policy);
    // Either the requested URL or the redirect target identifies the platform.
    let is_twitch = TwitchPlaylistProcessor::is_twitch_playlist(media_playlist_url.as_str())
        || TwitchPlaylistProcessor::is_twitch_playlist(&base_url);
    let is_soop = super::soop_processor::is_soop_playlist(media_playlist_url.as_str())
        || super::soop_processor::is_soop_playlist(base_url.as_str());
    let is_twitcasting = super::twitcasting_processor::is_twitcasting_playlist(&media_playlist_url);
    let planner_ctx = PlannerContext::new(policy, is_twitch, is_soop)
        .with_twitcasting(is_twitcasting)
        .with_drm(config.drm.is_enabled());
    debug!(
        twitch = is_twitch,
        soop = is_soop,
        twitcasting = is_twitcasting,
        drm = config.drm.is_enabled(),
        "planner context built"
    );

    // --- Channels ---
    let (client_event_tx, client_event_rx) = mpsc::channel(32);
    let concurrency = config.scheduler.download_concurrency.max(1);
    let assembler_capacity =
        (concurrency * config.scheduler.processed_segment_buffer_multiplier).max(1);
    let (assembler_tx, assembler_rx) = mpsc::channel(assembler_capacity);

    // --- Task A: watcher ---
    let watcher = PlaylistWatcher::new(
        Arc::clone(&clients),
        Arc::clone(&config),
        media_playlist_url,
        Arc::from(base_url.as_str()),
        cancel.clone(),
    )
    .with_events(events.clone())
    .with_source_refresh(source_refresh);
    let (playlist_rx, watcher_handle) = watcher.spawn(initial_media_playlist);

    // --- Task C: assembler (spawned before the reactor so its receiver is
    // live the moment outcomes start flowing) ---
    let event_sink = HlsEventSink::new(client_event_tx);
    let (emit_cursor, rate_limit_holds, assembler_handle) =
        if let Some(provider) = config.drm.key_provider.as_ref() {
            let key_cache = Arc::new(CencKeyCache::new(
                Arc::clone(provider),
                config.decryption.key_cache_ttl,
                config.decryption.key_cache_max_entries,
            ));
            let decrypt_sink = CencDecryptSink::new(
                event_sink,
                key_cache,
                CryptoExecutor::new(crypto_backend),
                performance_metrics.clone(),
                "hls",
            );
            let mut assembler = SequenceAssembler::new(
                core_config,
                assembler_rx,
                decrypt_sink,
                is_live,
                initial_media_sequence,
                cancel.clone(),
            );
            if let Some(metrics) = &performance_metrics {
                assembler = assembler.with_performance_metrics(Arc::clone(metrics), "hls");
            }
            let emit_cursor = Some(assembler.subscribe_cursor());
            let rate_limit_holds = assembler.rate_limit_holds();
            let handle = tokio::spawn(assembler.run());
            (emit_cursor, rate_limit_holds, handle)
        } else {
            let mut assembler = SequenceAssembler::new(
                core_config,
                assembler_rx,
                event_sink,
                is_live,
                initial_media_sequence,
                cancel.clone(),
            );
            if let Some(metrics) = &performance_metrics {
                assembler = assembler.with_performance_metrics(Arc::clone(metrics), "hls");
            }
            let emit_cursor = Some(assembler.subscribe_cursor());
            let rate_limit_holds = assembler.rate_limit_holds();
            let handle = tokio::spawn(assembler.run());
            (emit_cursor, rate_limit_holds, handle)
        };

    // --- Task B: reactor ---
    let reactor_config = ReactorConfig {
        store: StoreConfig {
            max_state_entries: engine.max_state_entries,
            retry_budget: config.fetcher.max_segment_retries,
            retry_delay_base: config.fetcher.segment_retry_delay_base,
            retry_delay_max: config.fetcher.max_segment_retry_delay,
            retry_deadline: config.fetcher.segment_retry_deadline,
            max_throttled: clients.rate_limiter().policy().max_throttled,
            fallback_size_estimate: engine.initial_segment_size_estimate,
            max_segment_size: engine.max_segment_size_bytes,
            max_retained_init_records: engine.max_retained_init_records,
        },
        max_concurrency: concurrency,
        max_pending_payload_bytes: engine.max_pending_payload_bytes,
        max_pending_items: engine.max_pending_items,
        emit_cursor,
        rate_limit_holds,
        live: is_live,
    };
    let reactor_cancel = cancel.clone();
    let reactor_handle = tokio::spawn(async move {
        let terminal = run_reactor(
            playlist_rx,
            assembler_tx,
            planner_ctx,
            fetch_ctx,
            reactor_config,
            reactor_cancel,
        )
        .await;
        debug!(?terminal, "reactor terminated");
        terminal
    });

    Ok((
        client_event_rx,
        EngineHandles {
            watcher: watcher_handle,
            reactor: reactor_handle,
            assembler: assembler_handle,
            performance_metrics,
        },
    ))
}

/// Replaces a source URL that was refused at startup and is known to have
/// expired. `None` leaves the refusal as the outcome.
async fn refresh_expired_source(
    refresh: &mut HlsSourceRefresh,
    playlists: &PlaylistEngine,
    source_url: &str,
    refusal: &DownloadError,
) -> Option<source_refresh::RefreshedPlaylistSource> {
    if !source_refresh::has_expired(refresh.expires_at)
        || !source_refresh::refuses_source(refusal, true)
    {
        return None;
    }
    let current = Url::parse(source_url).ok()?;
    match source_refresh::refresh_source(&*refresh.refresher, playlists, &current).await {
        Ok(refreshed) => {
            info!("source URL had expired; starting from a fresh one");
            refresh.expires_at = refreshed.source.expires_at;
            Some(refreshed)
        }
        Err(e) => {
            warn!(
                error = %crate::redact::redact_diagnostic(&e),
                "could not replace the expired source URL"
            );
            None
        }
    }
}

/// The runtime identity policy for a configured one.
pub(crate) fn identity_policy(config: &IdentityPolicyConfig) -> SegmentIdentityPolicy {
    match config {
        IdentityPolicyConfig::FullUrl => SegmentIdentityPolicy::default(),
        IdentityPolicyConfig::StripQueryKeys(keys) => {
            SegmentIdentityPolicy::StripQuery(StripQueryIdentity::new(keys.iter().cloned()))
        }
    }
}

/// The engine core's configuration from the settings HLS and DASH share.
pub(crate) fn core_config(
    base: &DownloaderConfig,
    fetcher: &SegmentFetcherConfig,
    output: &SegmentOutputConfig,
    engine: &SegmentEngineConfig,
) -> SegmentCoreConfig {
    SegmentCoreConfig {
        fetch: FetchConfig {
            params: base.params.clone(),
            segment_download_timeout: fetcher.segment_download_timeout,
            max_segment_retries: fetcher.max_segment_retries,
            segment_retry_delay_base: fetcher.segment_retry_delay_base,
            progress_emit_min_bytes: fetcher.progress_emit_min_bytes,
            progress_emit_min_interval: fetcher.progress_emit_min_interval,
            max_segment_size_bytes: engine.max_segment_size_bytes,
        },
        output: OutputConfig {
            gap_evaluation_interval: output.gap_evaluation_interval,
            max_retained_init_payloads: output.max_retained_init_payloads,
            live_max_overall_stall_duration: output.live_max_overall_stall_duration,
            live_gap_strategy: output.live_gap_strategy.clone(),
            vod_gap_strategy: output.vod_gap_strategy.clone(),
            vod_segment_timeout: output.vod_segment_timeout,
            buffer_limits: output.buffer_limits.clone(),
        },
    }
}

impl From<&HlsConfig> for SegmentCoreConfig {
    fn from(config: &HlsConfig) -> Self {
        core_config(
            &config.base,
            &config.fetcher,
            &config.output,
            &config.engine,
        )
    }
}

#[cfg(test)]
mod tests;
