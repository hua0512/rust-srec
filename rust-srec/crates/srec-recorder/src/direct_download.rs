//! One-shot direct FLV / HLS (M3U8) download orchestration service.
//!
//! Manages on-demand downloads of direct FLV and HLS stream URLs (both live
//! streams and finite VOD assets) with custom HTTP headers, extensionless URL
//! probing, real-time progress events, clean cancellation with file
//! finalization, retry, optional file deletion, and optional post-processing
//! pipeline integration.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use dashmap::DashMap;
use jiff::Timestamp;
use parking_lot::{Mutex as SyncMutex, RwLock};
use serde::Serialize;
use srec_core::domain::direct_download::{
    DirectDownloadPipelinePort, DirectDownloadStatus, DirectStreamFormat,
    MAX_DIRECT_DOWNLOAD_NAME_CHARS, MAX_DIRECT_FILENAME_STEM_BYTES, ResolvedStreamFormat,
    derive_default_download_name, direct_download_correlation_id, redact_direct_url,
    split_cookie_and_headers, truncate_filename_stem, validate_custom_headers, validate_direct_url,
};
use srec_core::domain::filename::{expand_placeholders, sanitize_filename_for_template};
use srec_core::domain::proxy::ProxyRoute;
use srec_core::utils::ssrf::validate_outbound_url;
use srec_core::utils::task_supervisor::DrainedTasks;
pub use srec_engines::direct_probe::{
    self, DirectHlsVariant, DirectProbeError, DirectStreamProbeResult, build_probe_headers,
    detect_format_from_url, inspect_direct_response, probe_direct_stream,
};
use srec_engines::{
    DownloadConfig, DownloadHandle, DownloadProtocol, EngineEndSignal, EngineType, SegmentEvent,
};
use srec_sqlite::models::direct_download::{
    DirectDownloadDbModel, DirectDownloadFilters, DirectDownloadStatsDb,
};
use srec_sqlite::repositories::{
    DirectDownloadRepository, SqlxConfigRepository, SqlxStreamerRepository,
};
use srec_sqlite::time::{ms_to_datetime, now_ms};
use tokio::sync::{Mutex as AsyncMutex, Notify, RwLock as AsyncRwLock, broadcast};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::config::ConfigService;
use crate::downloader::DownloadManager;
use crate::proxies::ProxyService;
use crate::{Error, Result};

/// Default timeout for probing an unknown/extensionless direct stream URL.
const DIRECT_PROBE_TIMEOUT: Duration = Duration::from_secs(15);
/// Minimum interval between broadcast progress events for one task.
const PROGRESS_BROADCAST_INTERVAL: Duration = Duration::from_millis(500);
/// Minimum interval between periodic SQLite progress flushes for one task.
const PROGRESS_DB_FLUSH_INTERVAL: Duration = Duration::from_secs(2);
/// Broadcast channel capacity for live WebSocket subscribers.
const EVENT_CHANNEL_CAPACITY: usize = 256;

/// Input to create and immediately schedule a direct FLV/HLS download.
#[derive(Debug, Clone)]
pub struct CreateDirectDownloadInput {
    pub url: String,
    pub name: Option<String>,
    pub format: DirectStreamFormat,
    pub headers: BTreeMap<String, String>,
    pub proxy_route: ProxyRoute,
    pub engine_id: Option<String>,
    pub output_dir: Option<String>,
    pub output_filename: Option<String>,
    pub output_format: Option<String>,
    pub max_segment_duration_secs: u64,
    pub max_segment_size_bytes: u64,
    pub pipeline_preset_id: Option<String>,
}

/// Optional overrides applied when retrying a failed or cancelled direct download.
#[derive(Debug, Clone, Default)]
pub struct RetryDirectDownloadInput {
    pub url: Option<String>,
    pub format: Option<DirectStreamFormat>,
    pub headers: Option<BTreeMap<String, String>>,
    pub proxy_route: Option<ProxyRoute>,
    pub engine_id: Option<Option<String>>,
}

/// Live in-memory view of a direct download task, combining persisted DB state
/// with up-to-the-millisecond active transfer metrics.
#[derive(Debug, Clone, Serialize)]
pub struct DirectDownloadView {
    pub id: String,
    pub name: String,
    pub url: String,
    pub requested_format: DirectStreamFormat,
    pub detected_format: Option<ResolvedStreamFormat>,
    pub is_live: Option<bool>,
    pub status: DirectDownloadStatus,
    pub headers: BTreeMap<String, String>,
    pub proxy_route: ProxyRoute,
    pub engine_id: Option<String>,
    pub engine_type: Option<String>,
    pub output_dir: String,
    pub output_filename: String,
    pub output_format: Option<String>,
    pub max_segment_duration_secs: u64,
    pub max_segment_size_bytes: u64,
    pub pipeline_preset_id: Option<String>,
    pub pipeline_dag_id: Option<String>,
    pub output_paths: Vec<String>,
    pub bytes_downloaded: u64,
    pub duration_secs: f64,
    pub media_duration_secs: f64,
    pub speed_bytes_per_sec: u64,
    pub segments_completed: u32,
    pub error_message: Option<String>,
    pub created_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub completed_at: Option<Timestamp>,
    pub updated_at: Timestamp,
}

/// Aggregate counts and live throughput across all direct downloads.
#[derive(Debug, Clone, Default, Serialize)]
pub struct DirectDownloadStats {
    pub total: u64,
    pub pending: u64,
    pub downloading: u64,
    pub completed: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub active_speed_bytes_per_sec: u64,
}

/// Live event emitted on the direct-downloads WebSocket stream.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DirectDownloadEvent {
    Created {
        item: Box<DirectDownloadView>,
    },
    Updated {
        item: Box<DirectDownloadView>,
    },
    Progress {
        id: String,
        status: DirectDownloadStatus,
        bytes_downloaded: u64,
        duration_secs: f64,
        media_duration_secs: f64,
        speed_bytes_per_sec: u64,
        segments_completed: u32,
    },
    Deleted {
        id: String,
    },
}

/// Result of deleting a direct download record (and optionally its files).
#[derive(Debug, Clone)]
pub struct DeleteDirectDownloadOutcome {
    pub id: String,
    pub files_deleted: usize,
}

#[derive(Debug, Clone, Default)]
struct DirectLiveMetrics {
    status: DirectDownloadStatus,
    detected_format: Option<ResolvedStreamFormat>,
    is_live: Option<bool>,
    engine_type: Option<String>,
    bytes_downloaded: u64,
    duration_secs: f64,
    media_duration_secs: f64,
    speed_bytes_per_sec: u64,
    segments_completed: u32,
    output_paths: Vec<String>,
    started_at_ms: Option<i64>,
}

struct ActiveDirectEntry {
    cancel: CancellationToken,
    /// Weak reference so `ActiveDirectEntry` never extends `DownloadHandle::event_tx`'s
    /// lifetime past `engine.run(handle)`, allowing `event_consumer` to observe EOF.
    handle: SyncMutex<Option<Weak<DownloadHandle>>>,
    metrics: RwLock<DirectLiveMetrics>,
}

struct ConcurrencyState {
    in_flight: usize,
    limit: usize,
}

/// Dynamic concurrency gate that honors runtime `max_concurrent_downloads`
/// updates: increasing the limit wakes queued tasks immediately, while
/// decreasing lets in-flight downloads finish naturally.
struct ConcurrencyGate {
    state: parking_lot::Mutex<ConcurrencyState>,
    notify: Notify,
}

struct ConcurrencyPermit {
    gate: Arc<ConcurrencyGate>,
}

impl Drop for ConcurrencyPermit {
    fn drop(&mut self) {
        {
            let mut state = self.gate.state.lock();
            state.in_flight = state.in_flight.saturating_sub(1);
        }
        self.gate.notify.notify_one();
    }
}

impl ConcurrencyGate {
    fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            state: parking_lot::Mutex::new(ConcurrencyState {
                in_flight: 0,
                limit: limit.max(1),
            }),
            notify: Notify::new(),
        })
    }

    fn limit(&self) -> usize {
        self.state.lock().limit
    }

    fn set_limit(&self, limit: usize) {
        let mut state = self.state.lock();
        state.limit = limit.max(1);
        drop(state);
        self.notify.notify_waiters();
    }

    async fn acquire(self: &Arc<Self>, cancel: &CancellationToken) -> Option<ConcurrencyPermit> {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            // Register as a waiter before inspecting `state` so concurrent
            // releases or limit increases cannot be missed.
            notified.as_mut().enable();
            {
                let mut state = self.state.lock();
                if state.in_flight < state.limit {
                    state.in_flight += 1;
                    return Some(ConcurrencyPermit {
                        gate: Arc::clone(self),
                    });
                }
            }
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return None,
                _ = notified => {}
            }
        }
    }
}

/// Dependencies required to build [`DirectDownloadService`].
pub struct DirectDownloadServiceDeps {
    pub repository: Arc<dyn DirectDownloadRepository>,
    pub config_service: Arc<ConfigService<SqlxConfigRepository, SqlxStreamerRepository>>,
    pub proxies: Arc<ProxyService>,
    pub download_manager: Arc<DownloadManager>,
    pub pipeline_port: Option<Arc<dyn DirectDownloadPipelinePort>>,
    pub root_cancel: CancellationToken,
    pub max_concurrent_downloads: usize,
}

/// Orchestrates one-shot direct FLV and HLS (M3U8) downloads.
pub struct DirectDownloadService {
    repository: Arc<dyn DirectDownloadRepository>,
    config_service: Arc<ConfigService<SqlxConfigRepository, SqlxStreamerRepository>>,
    proxies: Arc<ProxyService>,
    download_manager: Arc<DownloadManager>,
    pipeline_port: Option<Arc<dyn DirectDownloadPipelinePort>>,
    root_cancel: CancellationToken,
    concurrency: Arc<ConcurrencyGate>,
    active: Arc<DashMap<String, Arc<ActiveDirectEntry>>>,
    /// Shared-read / exclusive-write gate fencing `create_and_start` and `retry`
    /// persistence + spawning against [`Self::shutdown_until`].
    admission_gate: AsyncRwLock<()>,
    /// Serializes database status transitions (`mark_terminal`, `reset_for_retry`,
    /// `delete`) with `self.active` mutations so readers and follow-up commands
    /// never observe a torn state or stale active entry.
    state_transition_lock: AsyncMutex<()>,
    tasks: SyncMutex<JoinSet<()>>,
    stop_deadline: SyncMutex<Option<tokio::time::Instant>>,
    accepting: AtomicBool,
    events_tx: broadcast::Sender<DirectDownloadEvent>,
}

impl DirectDownloadService {
    pub fn new(deps: DirectDownloadServiceDeps) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Arc::new(Self {
            repository: deps.repository,
            config_service: deps.config_service,
            proxies: deps.proxies,
            download_manager: deps.download_manager,
            pipeline_port: deps.pipeline_port,
            root_cancel: deps.root_cancel,
            concurrency: ConcurrencyGate::new(deps.max_concurrent_downloads),
            active: Arc::new(DashMap::new()),
            admission_gate: AsyncRwLock::new(()),
            state_transition_lock: AsyncMutex::new(()),
            tasks: SyncMutex::new(JoinSet::new()),
            stop_deadline: SyncMutex::new(None),
            accepting: AtomicBool::new(true),
            events_tx,
        })
    }

    /// Fence new task admission immediately when shutdown begins.
    pub fn begin_shutdown(&self) {
        self.accepting.store(false, Ordering::Release);
    }

    /// Current direct-download concurrency limit.
    pub fn max_concurrent_downloads(&self) -> usize {
        self.concurrency.limit()
    }

    /// Adjust the direct-download concurrency limit at runtime.
    pub fn set_max_concurrent_downloads(&self, limit: usize) {
        self.concurrency.set_limit(limit);
    }

    async fn allow_private_targets(&self) -> bool {
        self.config_service
            .get_cached_global_config()
            .await
            .map(|cfg| cfg.stream_proxy_allow_private_targets)
            .unwrap_or(false)
    }

    /// Mark any stale `PENDING` / `DOWNLOADING` rows left behind by a prior
    /// server crash/restart as `FAILED` so they are immediately retryable.
    pub async fn recover_interrupted(&self) -> Result<u64> {
        let count = self.repository.recover_interrupted_on_startup().await?;
        if count > 0 {
            info!(
                recovered = count,
                "Marked interrupted direct downloads as failed on startup"
            );
        }
        Ok(count)
    }

    /// Subscribe to real-time direct download lifecycle and progress events.
    pub fn subscribe(&self) -> broadcast::Receiver<DirectDownloadEvent> {
        self.events_tx.subscribe()
    }

    /// Number of tasks currently downloading (`DOWNLOADING`).
    pub fn downloading_count(&self) -> usize {
        self.active
            .iter()
            .filter(|entry| entry.metrics.read().status == DirectDownloadStatus::Downloading)
            .count()
    }

    /// Number of tasks currently queued (`PENDING`).
    pub fn pending_count(&self) -> usize {
        self.active
            .iter()
            .filter(|entry| entry.metrics.read().status == DirectDownloadStatus::Pending)
            .count()
    }

    /// Aggregate throughput (bytes/sec) across all active direct downloads.
    pub fn total_speed_bytes_per_sec(&self) -> u64 {
        self.active
            .iter()
            .map(|entry| entry.metrics.read().speed_bytes_per_sec)
            .fold(0_u64, u64::saturating_add)
    }

    /// Probe a direct FLV or HLS URL without creating a download task.
    pub async fn probe(
        &self,
        url: &str,
        headers: Option<&BTreeMap<String, String>>,
        requested_format: DirectStreamFormat,
        proxy_route: Option<&ProxyRoute>,
    ) -> Result<DirectStreamProbeResult> {
        let parsed_url = validate_direct_url(url)?;
        let allow_private_targets = self.allow_private_targets().await;
        validate_outbound_url(&parsed_url, allow_private_targets).await?;
        let validated_headers = match headers {
            Some(map) => validate_custom_headers(map)?,
            None => BTreeMap::new(),
        };
        let route = proxy_route.cloned().unwrap_or(ProxyRoute::Inherit);
        let target = self.proxies.routes().target(&route).await?;
        probe_direct_stream(
            &parsed_url,
            &validated_headers,
            requested_format,
            &target,
            allow_private_targets,
            DIRECT_PROBE_TIMEOUT,
        )
        .await
        .map_err(map_probe_error)
    }

    /// Validate, persist, and immediately start a new direct FLV/HLS download.
    pub async fn create_and_start(
        self: &Arc<Self>,
        input: CreateDirectDownloadInput,
    ) -> Result<DirectDownloadView> {
        if !self.accepting.load(Ordering::Acquire) {
            return Err(Error::other("Direct download service is shutting down"));
        }

        let parsed_url = validate_direct_url(&input.url)?;
        let allow_private_targets = self.allow_private_targets().await;
        validate_outbound_url(&parsed_url, allow_private_targets).await?;
        let validated_headers = validate_custom_headers(&input.headers)?;
        let headers_json = if validated_headers.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&validated_headers)?)
        };

        // Validate proxy route up front so a non-existent saved proxy fails with 422/404 immediately.
        let _ = self.proxies.routes().target(&input.proxy_route).await?;

        // Validate engine selection up front (rejects Streamlink or missing engine IDs).
        let engine_id = input
            .engine_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let (_, resolved_engine_type) = self
            .download_manager
            .resolve_direct_engine(engine_id.as_deref())
            .await?;

        let output_format = validate_optional_output_format(input.output_format.as_deref())?;

        let id = uuid::Uuid::new_v4().to_string();
        let name = input
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| derive_default_download_name(&parsed_url));
        if name.chars().count() > MAX_DIRECT_DOWNLOAD_NAME_CHARS {
            return Err(Error::validation(format!(
                "Download name exceeds {MAX_DIRECT_DOWNLOAD_NAME_CHARS} characters"
            )));
        }

        let output_dir = self
            .resolve_output_dir(input.output_dir.as_deref(), &id, &name)
            .await?;

        let output_filename = match input
            .output_filename
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(explicit) => truncate_filename_stem(explicit, MAX_DIRECT_FILENAME_STEM_BYTES),
            None => format!(
                "{}-%Y%m%d-%H%M%S",
                truncate_filename_stem(&name, MAX_DIRECT_FILENAME_STEM_BYTES)
            ),
        };

        let pipeline_preset_id = input
            .pipeline_preset_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if let (Some(preset_id), Some(port)) =
            (pipeline_preset_id.as_deref(), self.pipeline_port.as_ref())
        {
            port.validate_preset(preset_id).await?;
        }

        let proxy_route_col = input.proxy_route.kind();
        let proxy_id_col = input.proxy_route.proxy_id();
        let now = now_ms();
        let row = DirectDownloadDbModel {
            id: id.clone(),
            name,
            url: parsed_url.to_string(),
            requested_format: input.format.as_str().to_owned(),
            detected_format: None,
            is_live: None,
            status: DirectDownloadStatus::Pending.as_str().to_owned(),
            headers_json,
            proxy_route: proxy_route_col.to_owned(),
            proxy_id: proxy_id_col.map(str::to_owned),
            engine_id,
            engine_type: Some(resolved_engine_type.as_str().to_owned()),
            output_dir: output_dir.to_string_lossy().into_owned(),
            output_filename,
            output_format,
            max_segment_duration_secs: input.max_segment_duration_secs as i64,
            max_segment_size_bytes: input.max_segment_size_bytes as i64,
            pipeline_preset_id,
            pipeline_dag_id: None,
            output_paths_json: "[]".to_owned(),
            bytes_downloaded: 0,
            duration_secs: 0.0,
            segments_completed: 0,
            error_message: None,
            created_at: now,
            started_at: None,
            completed_at: None,
            updated_at: now,
        };

        let _admission = self.admission_gate.read().await;
        if !self.accepting.load(Ordering::Acquire) {
            return Err(Error::other("Direct download service is shutting down"));
        }

        self.repository.create(&row).await?;
        let view = self.row_to_view(&row);
        self.spawn_execution(row);
        drop(_admission);
        self.publish(DirectDownloadEvent::Created {
            item: Box::new(view.clone()),
        });
        Ok(view)
    }

    /// List direct downloads matching `filters`, overlaying live metrics onto active rows.
    pub async fn list(
        &self,
        filters: &DirectDownloadFilters,
        limit: u32,
        offset: u32,
    ) -> Result<(Vec<DirectDownloadView>, u64)> {
        let (rows, total) = self.repository.list(filters, limit, offset).await?;
        let items = rows.iter().map(|row| self.row_to_view(row)).collect();
        Ok((items, total))
    }

    /// Fetch a single direct download by ID with live metrics overlaid if active.
    pub async fn get(&self, id: &str) -> Result<DirectDownloadView> {
        let row = self.repository.get(id).await?;
        Ok(self.row_to_view(&row))
    }

    /// Return currently active direct downloads for WebSocket initial snapshots.
    pub async fn active_views(&self) -> Vec<DirectDownloadView> {
        let ids: Vec<String> = self
            .active
            .iter()
            .map(|entry| entry.key().clone())
            .collect();
        let mut views = Vec::with_capacity(ids.len());
        for id in ids {
            if let Ok(row) = self.repository.get(&id).await {
                let view = self.row_to_view(&row);
                if view.status.is_active() {
                    views.push(view);
                }
            }
        }
        views
    }

    /// Aggregate status counts and active throughput.
    pub async fn stats(&self) -> Result<DirectDownloadStats> {
        let db: DirectDownloadStatsDb = self.repository.stats().await?;
        Ok(DirectDownloadStats {
            total: db.total,
            pending: db.pending,
            downloading: db.downloading,
            completed: db.completed,
            failed: db.failed,
            cancelled: db.cancelled,
            active_speed_bytes_per_sec: self.total_speed_bytes_per_sec(),
        })
    }

    /// Gracefully stop an active or pending direct download so any recorded
    /// file is finalized cleanly on disk.
    pub async fn cancel(&self, id: &str) -> Result<DirectDownloadView> {
        let row = self.repository.get(id).await?;
        let status = row.parsed_status();
        if !status.is_active() {
            return Err(Error::conflict(format!(
                "Direct download '{}' is already {}",
                id, status
            )));
        }
        // Clone the token first so the `DashMap` read guard is dropped before
        // `row_to_view` re-reads `self.active` on the same shard.
        if let Some(cancel) = self.active.get(id).map(|entry| entry.cancel.clone()) {
            let view = self.row_to_view(&row);
            cancel.cancel();
            return Ok(view);
        }

        // Task is not tracked in memory; serialize with `finish_task` and
        // `retry` before marking an orphaned active row cancelled in DB.
        let _transition = self.state_transition_lock.lock().await;
        let current = self.repository.get(id).await?;
        let current_status = current.parsed_status();
        if !current_status.is_active() {
            return Err(Error::conflict(format!(
                "Direct download '{}' is already {}",
                id, current_status
            )));
        }
        if let Some(cancel) = self.active.get(id).map(|entry| entry.cancel.clone()) {
            let view = self.row_to_view(&current);
            cancel.cancel();
            return Ok(view);
        }
        let now = now_ms();
        self.repository
            .mark_terminal(
                id,
                DirectDownloadStatus::Cancelled.as_str(),
                current.parsed_is_live(),
                current.bytes_downloaded,
                current.duration_secs,
                current.segments_completed,
                &current.output_paths_json,
                None,
                now,
            )
            .await?;
        let updated = self.repository.get(id).await?;
        let view = self.row_to_view(&updated);
        self.publish(DirectDownloadEvent::Updated {
            item: Box::new(view.clone()),
        });
        Ok(view)
    }

    /// Retry a failed or cancelled direct download, optionally replacing its
    /// URL, format, custom headers, or engine ID.
    pub async fn retry(
        self: &Arc<Self>,
        id: &str,
        input: RetryDirectDownloadInput,
    ) -> Result<DirectDownloadView> {
        if !self.accepting.load(Ordering::Acquire) {
            return Err(Error::other("Direct download service is shutting down"));
        }

        let existing = self.repository.get(id).await?;
        if !existing.parsed_status().can_retry() {
            return Err(Error::conflict(format!(
                "Direct download '{}' cannot be retried while in status {}",
                id, existing.status
            )));
        }

        let parsed_url = match input.url.as_deref() {
            Some(new_url) => validate_direct_url(new_url)?,
            None => validate_direct_url(&existing.url)?,
        };
        let allow_private_targets = self.allow_private_targets().await;
        validate_outbound_url(&parsed_url, allow_private_targets).await?;
        let url = parsed_url.to_string();
        let requested_format = input
            .format
            .unwrap_or_else(|| existing.parsed_requested_format());
        let headers_json = match input.headers {
            Some(map) => {
                let validated = validate_custom_headers(&map)?;
                if validated.is_empty() {
                    None
                } else {
                    Some(serde_json::to_string(&validated)?)
                }
            }
            None => existing.headers_json.clone(),
        };
        let effective_proxy_route = match input.proxy_route {
            Some(route) => route,
            None => ProxyRoute::from_columns(&existing.proxy_route, existing.proxy_id.as_deref())?,
        };
        // Validate proxy route up front so a deleted saved proxy fails immediately
        // instead of failing asynchronously after resetting the row.
        let _ = self.proxies.routes().target(&effective_proxy_route).await?;

        let engine_id = match input.engine_id {
            Some(explicit) => explicit
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            None => existing.engine_id.clone(),
        };

        let _ = self
            .download_manager
            .resolve_direct_engine(engine_id.as_deref())
            .await?;

        let _admission = self.admission_gate.read().await;
        if !self.accepting.load(Ordering::Acquire) {
            return Err(Error::other("Direct download service is shutting down"));
        }

        let _transition = self.state_transition_lock.lock().await;
        if self.active.contains_key(id) {
            return Err(Error::conflict(format!(
                "Direct download '{}' cannot be retried while active",
                id
            )));
        }

        let reset = self
            .repository
            .reset_for_retry(
                id,
                &url,
                requested_format.as_str(),
                headers_json.as_deref(),
                effective_proxy_route.kind(),
                effective_proxy_route.proxy_id(),
                engine_id.as_deref(),
            )
            .await?;

        let view = self.row_to_view(&reset);
        self.spawn_execution(reset);
        self.publish(DirectDownloadEvent::Updated {
            item: Box::new(view.clone()),
        });
        drop(_transition);
        drop(_admission);
        Ok(view)
    }

    /// Delete a terminal direct download record, optionally removing its
    /// finalized output files from disk first.
    pub async fn delete(
        &self,
        id: &str,
        delete_files: bool,
    ) -> Result<DeleteDirectDownloadOutcome> {
        let row = self.repository.get(id).await?;
        if row.parsed_status().is_active() {
            return Err(Error::conflict(
                "Cancel the active direct download before deleting it",
            ));
        }

        // Wait for any in-flight `finish_task` cleanup before checking `active`
        // and deleting the DB row, so a delete right after observing terminal
        // status does not collide with a stale active entry or a concurrent retry.
        let _transition = self.state_transition_lock.lock().await;
        if self.active.contains_key(id) {
            return Err(Error::conflict(
                "Cancel the active direct download before deleting it",
            ));
        }

        // Remove the database row atomically first (guarded against active rows)
        // so a concurrent retry cannot restart the task while output files are deleted.
        self.repository.delete(id).await?;
        drop(_transition);

        let mut files_deleted = 0usize;
        if delete_files {
            let unique_paths: HashSet<PathBuf> = row
                .parsed_output_paths()
                .into_iter()
                .map(|raw| srec_core::utils::fs::normalize_media_path(&raw))
                .collect();
            for path in unique_paths {
                match tokio::fs::remove_file(&path).await {
                    Ok(()) => files_deleted += 1,
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => {
                        warn!(
                            direct_download_id = %id,
                            path = %path.display(),
                            error = %err,
                            "Failed to remove direct download output file from disk"
                        );
                    }
                }
            }
        }

        self.publish(DirectDownloadEvent::Deleted { id: id.to_owned() });
        Ok(DeleteDirectDownloadOutcome {
            id: id.to_owned(),
            files_deleted,
        })
    }

    /// Resolve a finalized output file path by task ID and output index.
    ///
    /// Paths come strictly from the persisted `output_paths_json` column,
    /// never from caller input.
    pub async fn resolve_output_file_path(&self, id: &str, index: usize) -> Result<PathBuf> {
        let view = self.get(id).await?;
        let raw = view
            .output_paths
            .get(index)
            .ok_or_else(|| Error::not_found("direct_download_file", format!("{id}/{index}")))?;
        Ok(srec_core::utils::fs::normalize_media_path(raw))
    }

    /// Stop accepting new tasks, fence in-flight admissions, cancel running
    /// downloads (propagating `deadline` to their engine handles), and join
    /// every task to completion.
    ///
    /// Returns `true` when all admissions and tasks settled before `deadline`.
    /// If `deadline` passes with tasks still running, containment continues
    /// without abandoning running work and returns `false` once every task has
    /// exited. Dropping this future restores any unfinished tasks via
    /// [`DrainedTasks`] so [`Self::abort_all`] can reap them.
    pub async fn shutdown_until(&self, deadline: tokio::time::Instant) -> bool {
        self.begin_shutdown();

        let (admission_fence, admission_deadline_exceeded) =
            match tokio::time::timeout_at(deadline, self.admission_gate.write()).await {
                Ok(guard) => (guard, false),
                Err(_) => {
                    warn!("Direct download admission grace period exceeded; awaiting containment");
                    (self.admission_gate.write().await, true)
                }
            };

        *self.stop_deadline.lock() = Some(deadline);
        for entry in self.active.iter() {
            if let Some(handle) = entry.handle.lock().as_ref().and_then(Weak::upgrade) {
                handle.set_stop_deadline(deadline);
            }
            entry.cancel.cancel();
        }
        drop(admission_fence);

        let mut tasks = DrainedTasks::take_from(&self.tasks);
        let tasks_in_budget = tasks
            .join_with_grace(
                deadline,
                |unfinished| {
                    warn!(
                        unfinished,
                        "Direct download grace period exceeded; awaiting containment"
                    );
                },
                |result, contained| match (result, contained) {
                    (Ok(()), false) => debug!("Direct download task stopped"),
                    (Ok(()), true) => debug!("Direct download task stopped during containment"),
                    (Err(error), false) => {
                        warn!(%error, "Direct download task failed while shutting down");
                    }
                    (Err(error), true) => {
                        warn!(%error, "Direct download task failed during containment");
                    }
                },
            )
            .await;

        !admission_deadline_exceeded && tasks_in_budget
    }

    /// Force-abort any remaining direct download tasks by `hard_deadline`.
    ///
    /// Returns the number of tasks that were still running when abort started.
    pub async fn abort_all(&self, hard_deadline: tokio::time::Instant) -> usize {
        self.begin_shutdown();
        *self.stop_deadline.lock() = Some(hard_deadline);
        for entry in self.active.iter() {
            if let Some(handle) = entry.handle.lock().as_ref().and_then(Weak::upgrade) {
                handle.set_stop_deadline(hard_deadline);
            }
            entry.cancel.cancel();
        }

        let mut tasks = DrainedTasks::take_from(&self.tasks);
        let aborted = tasks.len();
        let unfinished = tasks.abort_and_reap(hard_deadline, "Direct download").await;
        if unfinished > 0 {
            warn!(
                unfinished,
                "Aborted direct download tasks did not settle before the reap deadline"
            );
        }
        aborted
    }

    async fn resolve_output_dir(
        &self,
        requested: Option<&str>,
        id: &str,
        name: &str,
    ) -> Result<PathBuf> {
        let template = match requested.map(str::trim).filter(|s| !s.is_empty()) {
            Some(dir) => dir.to_owned(),
            None => {
                let global = self.config_service.get_global_config().await?;
                let folder = global.output_folder.trim();
                if folder.is_empty() {
                    ".".to_owned()
                } else {
                    folder.to_owned()
                }
            }
        };

        let expanded =
            expand_placeholders(&template, id, id, Some(name), Some(name), Some("direct"));
        Ok(PathBuf::from(expanded))
    }

    /// Spawn a background download task while the caller holds `admission_gate`.
    fn spawn_execution(self: &Arc<Self>, row: DirectDownloadDbModel) {
        let cancel = self.root_cancel.child_token();
        let entry = Arc::new(ActiveDirectEntry {
            cancel: cancel.clone(),
            handle: SyncMutex::new(None),
            metrics: RwLock::new(DirectLiveMetrics {
                status: DirectDownloadStatus::Pending,
                detected_format: row.parsed_detected_format(),
                is_live: row.parsed_is_live(),
                engine_type: row.engine_type.clone(),
                output_paths: row.parsed_output_paths(),
                ..Default::default()
            }),
        });
        self.active.insert(row.id.clone(), entry.clone());

        let service = Arc::clone(self);
        let mut tasks = self.tasks.lock();
        // Reap already-finished tasks so the JoinSet stays bounded over long uptimes.
        while tasks.try_join_next().is_some() {}
        tasks.spawn(async move {
            service.run_download_task(row, entry, cancel).await;
        });
    }

    async fn run_download_task(
        self: Arc<Self>,
        row: DirectDownloadDbModel,
        entry: Arc<ActiveDirectEntry>,
        cancel: CancellationToken,
    ) {
        let id = row.id.clone();
        let redacted_url = redact_direct_url(&row.url);

        // Acquire a concurrency slot, racing against cancellation.
        let Some(_permit) = self.concurrency.acquire(&cancel).await else {
            self.finish_task(&id, &entry, DirectDownloadStatus::Cancelled, None)
                .await;
            return;
        };

        if cancel.is_cancelled() {
            self.finish_task(&id, &entry, DirectDownloadStatus::Cancelled, None)
                .await;
            return;
        }

        let outcome = self.execute_download(&row, &entry, &cancel).await;
        let (final_status, error_message) = match outcome {
            Ok(()) if cancel.is_cancelled() => (DirectDownloadStatus::Cancelled, None),
            Ok(()) => (DirectDownloadStatus::Completed, None),
            Err(_) if cancel.is_cancelled() => (DirectDownloadStatus::Cancelled, None),
            Err(err) => {
                warn!(
                    direct_download_id = %id,
                    url = %redacted_url,
                    error = %err,
                    "Direct download failed"
                );
                (DirectDownloadStatus::Failed, Some(err))
            }
        };

        // Enqueue optional post-processing pipeline BEFORE marking the task
        // terminal / removing it from `self.active` so a concurrent
        // `DELETE ?delete_files=true` cannot wipe files while the DAG is
        // being created, and the final `Updated` event already carries
        // `pipeline_dag_id`.
        if final_status == DirectDownloadStatus::Completed
            && let (Some(preset_id), Some(port)) = (
                row.pipeline_preset_id.as_deref(),
                self.pipeline_port.as_ref(),
            )
        {
            let output_paths = entry.metrics.read().output_paths.clone();
            if !output_paths.is_empty() {
                match port
                    .enqueue_for_direct_download(&id, &row.name, preset_id, output_paths)
                    .await
                {
                    Ok(dag_id) => {
                        if let Err(err) = self.repository.set_pipeline_dag_id(&id, &dag_id).await {
                            warn!(
                                direct_download_id = %id,
                                dag_id = %dag_id,
                                error = %err,
                                "Failed to record post-processing DAG ID on direct download"
                            );
                        }
                    }
                    Err(err) => {
                        warn!(
                            direct_download_id = %id,
                            preset_id = %preset_id,
                            error = %err,
                            "Failed to enqueue post-processing pipeline for completed direct download"
                        );
                    }
                }
            }
        }

        self.finish_task(&id, &entry, final_status, error_message)
            .await;
    }

    async fn execute_download(
        &self,
        row: &DirectDownloadDbModel,
        entry: &Arc<ActiveDirectEntry>,
        cancel: &CancellationToken,
    ) -> std::result::Result<(), String> {
        let parsed_url = validate_direct_url(&row.url).map_err(|e| e.to_string())?;
        let allow_private_targets = self.allow_private_targets().await;
        validate_outbound_url(&parsed_url, allow_private_targets)
            .await
            .map_err(|e| e.to_string())?;
        let headers = row.parsed_headers();
        let proxy_route = ProxyRoute::from_columns(&row.proxy_route, row.proxy_id.as_deref())
            .map_err(|e| e.to_string())?;
        let proxy_target = self
            .proxies
            .routes()
            .target(&proxy_route)
            .await
            .map_err(|e| e.to_string())?;

        // Resolve format without issuing a redundant GET when the user already
        // specified FLV/HLS or the URL ends in `.flv` / `.m3u8` / `.m3u` (avoids
        // burning single-use signed CDN tokens). Extensionless URLs in `auto`
        // mode are probed over HTTP to sniff magic bytes / Content-Type.
        let requested = row.parsed_requested_format();
        let (download_url, detected_format, is_live) = match requested.into_resolved() {
            Some(explicit) => (parsed_url.to_string(), explicit, None),
            None => match detect_format_from_url(&parsed_url) {
                Some(url_fmt) => (parsed_url.to_string(), url_fmt, None),
                None => {
                    let probe = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return Err("Cancelled".to_owned()),
                        res = probe_direct_stream(
                            &parsed_url,
                            &headers,
                            DirectStreamFormat::Auto,
                            &proxy_target,
                            allow_private_targets,
                            DIRECT_PROBE_TIMEOUT,
                        ) => res.map_err(|e| e.to_string())?,
                    };
                    let final_parsed =
                        validate_direct_url(&probe.final_url).map_err(|e| e.to_string())?;
                    validate_outbound_url(&final_parsed, allow_private_targets)
                        .await
                        .map_err(|e| e.to_string())?;
                    (final_parsed.to_string(), probe.format, probe.is_live)
                }
            },
        };

        let (engine, engine_type) = self
            .download_manager
            .resolve_direct_engine(row.engine_id.as_deref())
            .await
            .map_err(|e| e.to_string())?;

        let available = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("Cancelled".to_owned()),
            ready = engine.wait_available() => ready,
        };
        if !available {
            return Err(format!("Download engine '{engine_type}' is not available"));
        }
        if cancel.is_cancelled() {
            return Err("Cancelled".to_owned());
        }

        let output_dir = PathBuf::from(&row.output_dir);
        self.download_manager
            .prepare_direct_output_dir(&output_dir)
            .await
            .map_err(|e| e.to_string())?;

        let started_at = now_ms();
        {
            let mut m = entry.metrics.write();
            m.status = DirectDownloadStatus::Downloading;
            m.detected_format = Some(detected_format);
            m.is_live = is_live;
            m.engine_type = Some(engine_type.as_str().to_owned());
            m.started_at_ms = Some(started_at);
        }
        self.repository
            .mark_downloading(
                &row.id,
                detected_format.as_str(),
                is_live,
                engine_type.as_str(),
                started_at,
            )
            .await
            .map_err(|e| e.to_string())?;

        if let Ok(updated) = self.repository.get(&row.id).await {
            self.publish(DirectDownloadEvent::Updated {
                item: Box::new(self.row_to_view(&updated)),
            });
        }

        let (cookies, extra_headers) = split_cookie_and_headers(&headers);
        let protocol = match detected_format {
            ResolvedStreamFormat::Flv => DownloadProtocol::Flv,
            ResolvedStreamFormat::Hls => DownloadProtocol::Hls,
        };
        let output_format = row
            .output_format
            .clone()
            .unwrap_or_else(|| detected_format.default_extension().to_owned());

        let ffmpeg_segmented =
            engine_type == EngineType::Ffmpeg && row.max_segment_duration_secs > 0;
        let filename_template =
            build_engine_filename_template(&row.output_filename, ffmpeg_segmented);
        let correlation = direct_download_correlation_id(&row.id);
        let mut config = DownloadConfig::new(
            download_url,
            output_dir,
            correlation.clone(),
            row.name.clone(),
            correlation,
        )
        .with_filename_template(filename_template)
        .with_output_format(output_format)
        .with_protocol(protocol)
        .with_force_protocol(true)
        .with_max_segment_duration(row.max_segment_duration_secs.max(0) as u64)
        .with_max_segment_size(row.max_segment_size_bytes.max(0) as u64)
        .with_proxy(proxy_target)
        .with_processing_enabled(true);

        if let Some(cookie_str) = cookies {
            config = config.with_cookies(cookie_str);
        }
        for (k, v) in extra_headers {
            config = config.with_header(k, v);
        }

        let (event_tx, mut event_rx) = tokio::sync::mpsc::channel::<SegmentEvent>(64);
        let handle = Arc::new(DownloadHandle::new(
            row.id.clone(),
            engine_type,
            config,
            event_tx,
        ));
        *entry.handle.lock() = Some(Arc::downgrade(&handle));
        if let Some(deadline) = *self.stop_deadline.lock() {
            handle.set_stop_deadline(deadline);
        }

        // Forward our task cancel token to the engine handle's token.
        let handle_cancel = handle.cancellation_token.clone();
        let task_cancel = cancel.clone();
        let cancel_forwarder = tokio::spawn(async move {
            task_cancel.cancelled().await;
            handle_cancel.cancel();
        });

        let repo = self.repository.clone();
        let events_tx = self.events_tx.clone();
        let entry_for_events = Arc::clone(entry);
        let task_id = row.id.clone();

        let event_consumer = tokio::spawn(async move {
            let mut last_broadcast = Instant::now() - PROGRESS_BROADCAST_INTERVAL;
            let mut last_db_flush = Instant::now();
            let mut failure_message: Option<String> = None;
            let mut completed_segments_bytes: u64 = 0;
            let mut completed_segments_duration_secs: f64 = 0.0;

            while let Some(event) = event_rx.recv().await {
                match event {
                    SegmentEvent::Progress(progress) => {
                        let (bytes, dur, media_dur, speed, segs, paths_json) = {
                            let mut m = entry_for_events.metrics.write();
                            m.bytes_downloaded =
                                progress.bytes_downloaded.max(completed_segments_bytes);
                            m.duration_secs =
                                progress.duration_secs.max(completed_segments_duration_secs);
                            m.media_duration_secs = progress.media_duration_secs;
                            m.speed_bytes_per_sec = progress.speed_bytes_per_sec;
                            m.segments_completed =
                                m.segments_completed.max(progress.segments_completed);
                            let json = serde_json::to_string(&m.output_paths)
                                .unwrap_or_else(|_| "[]".to_owned());
                            (
                                m.bytes_downloaded,
                                m.duration_secs,
                                m.media_duration_secs,
                                m.speed_bytes_per_sec,
                                m.segments_completed,
                                json,
                            )
                        };

                        if last_broadcast.elapsed() >= PROGRESS_BROADCAST_INTERVAL {
                            last_broadcast = Instant::now();
                            let _ = events_tx.send(DirectDownloadEvent::Progress {
                                id: task_id.clone(),
                                status: DirectDownloadStatus::Downloading,
                                bytes_downloaded: bytes,
                                duration_secs: dur,
                                media_duration_secs: media_dur,
                                speed_bytes_per_sec: speed,
                                segments_completed: segs,
                            });
                        }

                        if last_db_flush.elapsed() >= PROGRESS_DB_FLUSH_INTERVAL {
                            last_db_flush = Instant::now();
                            let _ = repo
                                .update_progress(
                                    &task_id,
                                    bytes as i64,
                                    dur,
                                    segs as i32,
                                    &paths_json,
                                )
                                .await;
                        }
                    }
                    SegmentEvent::SegmentCompleted(info) => {
                        let resolved = resolve_segment_path(&info.path);
                        let (bytes, dur, segs, paths_json) = {
                            let mut m = entry_for_events.metrics.write();
                            if !m.output_paths.contains(&resolved) {
                                m.output_paths.push(resolved);
                                completed_segments_bytes =
                                    completed_segments_bytes.saturating_add(info.size_bytes);
                                completed_segments_duration_secs += info.duration_secs.max(0.0);
                            }
                            m.segments_completed = m.output_paths.len() as u32;
                            m.bytes_downloaded = m.bytes_downloaded.max(completed_segments_bytes);
                            m.duration_secs = m.duration_secs.max(completed_segments_duration_secs);
                            let json = serde_json::to_string(&m.output_paths)
                                .unwrap_or_else(|_| "[]".to_owned());
                            (
                                m.bytes_downloaded,
                                m.duration_secs,
                                m.segments_completed,
                                json,
                            )
                        };
                        let _ = repo
                            .update_progress(&task_id, bytes as i64, dur, segs as i32, &paths_json)
                            .await;
                    }
                    SegmentEvent::DownloadCompleted {
                        total_bytes,
                        total_duration_secs,
                        engine_signal,
                        ..
                    } => {
                        let mut m = entry_for_events.metrics.write();
                        m.bytes_downloaded = m.bytes_downloaded.max(total_bytes);
                        m.duration_secs = m.duration_secs.max(total_duration_secs);
                        m.speed_bytes_per_sec = 0;
                        if engine_signal == EngineEndSignal::HlsEndlist && m.is_live.is_none() {
                            m.is_live = Some(false);
                        }
                    }
                    SegmentEvent::DownloadFailed { message, .. } => {
                        failure_message = Some(message);
                    }
                    SegmentEvent::OutputIoError { detail, .. } => {
                        failure_message = Some(detail);
                    }
                    SegmentEvent::SegmentStarted { .. } | SegmentEvent::SourceSelected { .. } => {}
                }
            }

            failure_message
        });

        let engine_result = engine.run(handle).await;
        cancel_forwarder.abort();
        let event_failure = event_consumer.await.ok().flatten();

        match (engine_result, event_failure) {
            (Ok(()), None) => Ok(()),
            (Err(err), _) => Err(err.message),
            (Ok(()), Some(msg)) => Err(msg),
        }
    }

    async fn finish_task(
        &self,
        id: &str,
        entry: &Arc<ActiveDirectEntry>,
        status: DirectDownloadStatus,
        error_message: Option<String>,
    ) {
        let completed_at = now_ms();
        let (is_live, bytes, dur, segs, paths_json) = {
            let mut m = entry.metrics.write();
            // Keep `m.status` active until `mark_terminal` persists the full
            // terminal row (`error_message`, `completed_at`, `updated_at`), so
            // concurrent reads never see a torn terminal status overlay.
            m.speed_bytes_per_sec = 0;
            let json = serde_json::to_string(&m.output_paths).unwrap_or_else(|_| "[]".to_owned());
            (
                m.is_live,
                m.bytes_downloaded,
                m.duration_secs,
                m.segments_completed,
                json,
            )
        };

        let _transition = self.state_transition_lock.lock().await;

        if let Err(err) = self
            .repository
            .mark_terminal(
                id,
                status.as_str(),
                is_live,
                bytes as i64,
                dur,
                segs as i32,
                &paths_json,
                error_message.as_deref(),
                completed_at,
            )
            .await
        {
            warn!(
                direct_download_id = %id,
                error = %err,
                "Failed to persist terminal direct download state"
            );
        }

        let removed = self
            .active
            .remove_if(id, |_, current| Arc::ptr_eq(current, entry))
            .is_some();

        if removed
            && let Ok(updated) = self.repository.get(id).await
            && !updated.parsed_status().is_active()
        {
            self.publish(DirectDownloadEvent::Updated {
                item: Box::new(self.row_to_view(&updated)),
            });
        }
    }

    fn publish(&self, event: DirectDownloadEvent) {
        if self.events_tx.send(event).is_err() {
            debug!("No active subscribers for direct download event");
        }
    }

    fn row_to_view(&self, row: &DirectDownloadDbModel) -> DirectDownloadView {
        let proxy_route = ProxyRoute::from_columns(&row.proxy_route, row.proxy_id.as_deref())
            .unwrap_or(ProxyRoute::Inherit);

        let mut view = DirectDownloadView {
            id: row.id.clone(),
            name: row.name.clone(),
            url: row.url.clone(),
            requested_format: row.parsed_requested_format(),
            detected_format: row.parsed_detected_format(),
            is_live: row.parsed_is_live(),
            status: row.parsed_status(),
            headers: row.parsed_headers(),
            proxy_route,
            engine_id: row.engine_id.clone(),
            engine_type: row.engine_type.clone(),
            output_dir: row.output_dir.clone(),
            output_filename: row.output_filename.clone(),
            output_format: row.output_format.clone(),
            max_segment_duration_secs: row.max_segment_duration_secs.max(0) as u64,
            max_segment_size_bytes: row.max_segment_size_bytes.max(0) as u64,
            pipeline_preset_id: row.pipeline_preset_id.clone(),
            pipeline_dag_id: row.pipeline_dag_id.clone(),
            output_paths: row.parsed_output_paths(),
            bytes_downloaded: row.bytes_downloaded.max(0) as u64,
            duration_secs: row.duration_secs.max(0.0),
            media_duration_secs: 0.0,
            speed_bytes_per_sec: 0,
            segments_completed: row.segments_completed.max(0) as u32,
            error_message: row.error_message.clone(),
            created_at: ms_to_datetime(row.created_at),
            started_at: row.started_at.map(ms_to_datetime),
            completed_at: row.completed_at.map(ms_to_datetime),
            updated_at: ms_to_datetime(row.updated_at),
        };

        if view.status.is_active()
            && let Some(entry) = self.active.get(&row.id)
        {
            let live = entry.metrics.read();
            view.status = live.status;
            if live.detected_format.is_some() {
                view.detected_format = live.detected_format;
            }
            if live.is_live.is_some() {
                view.is_live = live.is_live;
            }
            if live.engine_type.is_some() {
                view.engine_type = live.engine_type.clone();
            }
            view.bytes_downloaded = view.bytes_downloaded.max(live.bytes_downloaded);
            view.duration_secs = view.duration_secs.max(live.duration_secs);
            view.media_duration_secs = live.media_duration_secs;
            view.speed_bytes_per_sec = live.speed_bytes_per_sec;
            view.segments_completed = view.segments_completed.max(live.segments_completed);
            if !live.output_paths.is_empty() {
                view.output_paths = live.output_paths.clone();
            }
            if let Some(started_ms) = live.started_at_ms {
                view.started_at = Some(ms_to_datetime(started_ms));
            }
        }

        view
    }
}

fn build_engine_filename_template(stored_name: &str, require_time_suffix: bool) -> String {
    // Allow standard strftime tokens when our default `...-%Y%m%d-%H%M%S` was generated,
    // while escaping any stray `%` characters in custom user filenames. When FFmpeg runs
    // in `-f segment -strftime 1` mode, always ensure a timestamp suffix is present so
    // rolled segments do not overwrite the same file path.
    if let Some(prefix) = stored_name.strip_suffix("-%Y%m%d-%H%M%S") {
        format!("{}-%Y%m%d-%H%M%S", sanitize_filename_for_template(prefix))
    } else if require_time_suffix {
        format!(
            "{}-%Y%m%d-%H%M%S",
            sanitize_filename_for_template(stored_name)
        )
    } else {
        sanitize_filename_for_template(stored_name)
    }
}

fn validate_optional_output_format(raw: Option<&str>) -> Result<Option<String>> {
    let Some(value) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let clean = value.trim_start_matches('.').to_ascii_lowercase();
    if clean.is_empty() || clean.len() > 16 || !clean.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(Error::validation(format!(
            "Invalid output format '{value}'; expected a short alphanumeric extension such as flv, ts, mp4, or mkv"
        )));
    }
    Ok(Some(clean))
}

fn resolve_segment_path(path: &Path) -> String {
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    resolved.to_string_lossy().into_owned()
}

fn map_probe_error(err: DirectProbeError) -> Error {
    match err {
        DirectProbeError::InvalidHeader(msg)
        | DirectProbeError::UnsupportedFormat(msg)
        | DirectProbeError::TargetNotAllowed(msg) => Error::validation(msg),
        other => Error::other(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use srec_core::CoreError;
    use srec_sqlite::DbResult;
    use srec_sqlite::repositories::{CredentialProfileRepository, SqlxDirectDownloadRepository};

    use super::*;
    use crate::credentials::PlatformAdmission;
    use crate::monitor::RateLimiterManager;

    struct Gate {
        entered: Notify,
        release: Notify,
        has_entered: AtomicBool,
    }

    impl Gate {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                entered: Notify::new(),
                release: Notify::new(),
                has_entered: AtomicBool::new(false),
            })
        }

        async fn pause(&self) {
            let released = self.release.notified();
            tokio::pin!(released);
            released.as_mut().enable();
            self.has_entered.store(true, Ordering::Release);
            self.entered.notify_waiters();
            released.await;
        }

        async fn wait_entered(&self) {
            loop {
                let notified = self.entered.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.has_entered.load(Ordering::Acquire) {
                    return;
                }
                notified.await;
            }
        }

        fn release(&self) {
            self.release.notify_waiters();
        }
    }

    struct GatedMarkTerminalRepo {
        inner: SqlxDirectDownloadRepository,
        before_commit: Arc<Gate>,
        after_commit: Arc<Gate>,
        armed: AtomicBool,
    }

    #[async_trait]
    impl DirectDownloadRepository for GatedMarkTerminalRepo {
        async fn create(&self, row: &DirectDownloadDbModel) -> DbResult<()> {
            self.inner.create(row).await
        }

        async fn get(&self, id: &str) -> DbResult<DirectDownloadDbModel> {
            self.inner.get(id).await
        }

        async fn list(
            &self,
            filters: &DirectDownloadFilters,
            limit: u32,
            offset: u32,
        ) -> DbResult<(Vec<DirectDownloadDbModel>, u64)> {
            self.inner.list(filters, limit, offset).await
        }

        async fn stats(&self) -> DbResult<DirectDownloadStatsDb> {
            self.inner.stats().await
        }

        async fn mark_downloading(
            &self,
            id: &str,
            detected_format: &str,
            is_live: Option<bool>,
            engine_type: &str,
            started_at: i64,
        ) -> DbResult<()> {
            self.inner
                .mark_downloading(id, detected_format, is_live, engine_type, started_at)
                .await
        }

        async fn update_progress(
            &self,
            id: &str,
            bytes_downloaded: i64,
            duration_secs: f64,
            segments_completed: i32,
            output_paths_json: &str,
        ) -> DbResult<()> {
            self.inner
                .update_progress(
                    id,
                    bytes_downloaded,
                    duration_secs,
                    segments_completed,
                    output_paths_json,
                )
                .await
        }

        async fn mark_terminal(
            &self,
            id: &str,
            status: &str,
            is_live: Option<bool>,
            bytes_downloaded: i64,
            duration_secs: f64,
            segments_completed: i32,
            output_paths_json: &str,
            error_message: Option<&str>,
            completed_at: i64,
        ) -> DbResult<()> {
            let gate = self.armed.swap(false, Ordering::AcqRel);
            if gate {
                self.before_commit.pause().await;
            }
            let result = self
                .inner
                .mark_terminal(
                    id,
                    status,
                    is_live,
                    bytes_downloaded,
                    duration_secs,
                    segments_completed,
                    output_paths_json,
                    error_message,
                    completed_at,
                )
                .await;
            if gate {
                self.after_commit.pause().await;
            }
            result
        }

        async fn set_pipeline_dag_id(&self, id: &str, dag_id: &str) -> DbResult<()> {
            self.inner.set_pipeline_dag_id(id, dag_id).await
        }

        async fn reset_for_retry(
            &self,
            id: &str,
            url: &str,
            requested_format: &str,
            headers_json: Option<&str>,
            proxy_route: &str,
            proxy_id: Option<&str>,
            engine_id: Option<&str>,
        ) -> DbResult<DirectDownloadDbModel> {
            self.inner
                .reset_for_retry(
                    id,
                    url,
                    requested_format,
                    headers_json,
                    proxy_route,
                    proxy_id,
                    engine_id,
                )
                .await
        }

        async fn delete(&self, id: &str) -> DbResult<()> {
            self.inner.delete(id).await
        }

        async fn recover_interrupted_on_startup(&self) -> DbResult<u64> {
            self.inner.recover_interrupted_on_startup().await
        }
    }

    async fn build_service_with_repo(
        pool: &sqlx::SqlitePool,
        repository: Arc<dyn DirectDownloadRepository>,
    ) -> Arc<DirectDownloadService> {
        let config_repo = Arc::new(SqlxConfigRepository::new(pool.clone(), pool.clone()));
        let streamer_repo = Arc::new(SqlxStreamerRepository::new(pool.clone(), pool.clone()));
        let config_service = Arc::new(ConfigService::new(config_repo, streamer_repo));
        let profiles = Arc::new(CredentialProfileRepository::new(pool.clone(), pool.clone()));
        let admission = Arc::new(PlatformAdmission::new(RateLimiterManager::new()));
        let proxies = Arc::new(ProxyService::new(
            pool.clone(),
            pool.clone(),
            config_service.clone(),
            profiles,
            admission,
        ));
        DirectDownloadService::new(DirectDownloadServiceDeps {
            repository,
            config_service,
            proxies,
            download_manager: Arc::new(DownloadManager::new()),
            pipeline_port: None,
            root_cancel: CancellationToken::new(),
            max_concurrent_downloads: 1,
        })
    }

    #[tokio::test]
    async fn finish_task_never_exposes_torn_terminal_view_or_blocks_immediate_retry() {
        let pool = srec_sqlite::init_pool_with_size("sqlite::memory:", 1)
            .await
            .unwrap();
        srec_sqlite::run_migrations(&pool).await.unwrap();
        sqlx::query("UPDATE global_config SET stream_proxy_allow_private_targets = 1")
            .execute(&pool)
            .await
            .unwrap();

        let before_commit = Gate::new();
        let after_commit = Gate::new();
        let repo = Arc::new(GatedMarkTerminalRepo {
            inner: SqlxDirectDownloadRepository::new(pool.clone(), pool.clone()),
            before_commit: before_commit.clone(),
            after_commit: after_commit.clone(),
            armed: AtomicBool::new(true),
        });
        let service = build_service_with_repo(&pool, repo.clone()).await;

        let now = now_ms();
        let id = "dd-terminal-race".to_owned();
        let row = DirectDownloadDbModel {
            id: id.clone(),
            name: "Fail Then Retry".to_owned(),
            url: "http://127.0.0.1:9/missing.flv".to_owned(),
            requested_format: DirectStreamFormat::Auto.as_str().to_owned(),
            detected_format: Some(ResolvedStreamFormat::Flv.as_str().to_owned()),
            is_live: None,
            status: DirectDownloadStatus::Downloading.as_str().to_owned(),
            headers_json: None,
            proxy_route: ProxyRoute::Direct.kind().to_owned(),
            proxy_id: None,
            engine_id: None,
            engine_type: Some(EngineType::Mesio.as_str().to_owned()),
            output_dir: ".".to_owned(),
            output_filename: "Fail Then Retry".to_owned(),
            output_format: None,
            max_segment_duration_secs: 0,
            max_segment_size_bytes: 0,
            pipeline_preset_id: None,
            pipeline_dag_id: None,
            output_paths_json: "[]".to_owned(),
            bytes_downloaded: 0,
            duration_secs: 0.0,
            segments_completed: 0,
            error_message: None,
            created_at: now,
            started_at: Some(now),
            completed_at: None,
            updated_at: now,
        };
        repo.create(&row).await.unwrap();

        let entry = Arc::new(ActiveDirectEntry {
            cancel: service.root_cancel.child_token(),
            handle: SyncMutex::new(None),
            metrics: RwLock::new(DirectLiveMetrics {
                status: DirectDownloadStatus::Downloading,
                detected_format: Some(ResolvedStreamFormat::Flv),
                engine_type: Some(EngineType::Mesio.as_str().to_owned()),
                started_at_ms: Some(now),
                ..Default::default()
            }),
        });
        service.active.insert(id.clone(), entry.clone());

        let finish_service = Arc::clone(&service);
        let finish_id = id.clone();
        let finish_entry = Arc::clone(&entry);
        let finish_handle = tokio::spawn(async move {
            finish_service
                .finish_task(
                    &finish_id,
                    &finish_entry,
                    DirectDownloadStatus::Failed,
                    Some("HTTP 404 Not Found".to_owned()),
                )
                .await;
        });

        // Window 1: `finish_task` has entered `mark_terminal`, before DB commit.
        // Readers must still see consistent DOWNLOADING, never a torn FAILED
        // with missing `error_message` / `completed_at`.
        before_commit.wait_entered().await;
        let pre_commit = service.get(&id).await.unwrap();
        assert_eq!(pre_commit.status, DirectDownloadStatus::Downloading);
        assert_eq!(pre_commit.error_message, None);
        assert_eq!(pre_commit.completed_at, None);
        assert!(matches!(
            service.delete(&id, false).await,
            Err(Error::Core(CoreError::Conflict(_)))
        ));
        assert!(matches!(
            service
                .retry(&id, RetryDirectDownloadInput::default())
                .await,
            Err(Error::Core(CoreError::Conflict(_)))
        ));

        // Window 2: `mark_terminal` committed in SQLite, before `finish_task`
        // removes `entry` from `self.active` and releases `state_transition_lock`.
        before_commit.release();
        after_commit.wait_entered().await;

        let post_commit = service.get(&id).await.unwrap();
        assert_eq!(post_commit.status, DirectDownloadStatus::Failed);
        assert_eq!(
            post_commit.error_message.as_deref(),
            Some("HTTP 404 Not Found")
        );
        assert!(post_commit.completed_at.is_some());
        assert!(service.active_views().await.is_empty());
        assert!(matches!(
            service.cancel(&id).await,
            Err(Error::Core(CoreError::Conflict(_)))
        ));

        // Hold the sole concurrency slot so the retried task parks in PENDING
        // without opening a socket, then invoke `retry` while `finish_task` is
        // still completing cleanup.
        let held_permit = service
            .concurrency
            .acquire(&CancellationToken::new())
            .await
            .expect("concurrency slot available");
        let retry_service = Arc::clone(&service);
        let retry_id = id.clone();
        let retry_handle = tokio::spawn(async move {
            retry_service
                .retry(
                    &retry_id,
                    RetryDirectDownloadInput {
                        url: Some("http://127.0.0.1:9/recovered.flv".to_owned()),
                        ..Default::default()
                    },
                )
                .await
        });

        // Release `finish_task`; it must finish cleanup, then `retry` succeeds
        // and its fresh active entry must remain tracked.
        after_commit.release();
        finish_handle.await.unwrap();

        let retried = tokio::time::timeout(Duration::from_secs(5), retry_handle)
            .await
            .expect("retry settles promptly")
            .unwrap()
            .expect("immediate retry after FAILED must succeed");
        assert_eq!(retried.status, DirectDownloadStatus::Pending);
        assert_eq!(retried.error_message, None);
        assert!(service.active.contains_key(&id));
        assert!(!Arc::ptr_eq(
            service.active.get(&id).unwrap().value(),
            &entry
        ));

        // Clean shutdown: cancel the parked retry, release the held slot, and
        // wait for background engine version probes so no child process leaks
        // past test exit.
        service.cancel(&id).await.unwrap();
        drop(held_permit);
        assert!(
            service
                .shutdown_until(tokio::time::Instant::now() + Duration::from_secs(5))
                .await
        );
        for engine_type in [EngineType::Ffmpeg, EngineType::Streamlink] {
            if let Some(engine) = service.download_manager.get_engine(engine_type) {
                let _ = engine.wait_available().await;
            }
        }
    }
}
