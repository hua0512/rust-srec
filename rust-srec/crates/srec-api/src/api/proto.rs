//! Protocol Buffer types for WebSocket API.
//!
//! This module contains the generated protobuf types and conversion traits
//! for the download progress WebSocket API.

use std::collections::HashMap;

use crate::downloader::engine::{DownloadInfo, DownloadProgress};
use crate::downloader::queue::PendingEntry as QueuePendingEntry;
use crate::pipeline::{ActiveJobInfo, JobPhase, JobProgressSnapshot};

// Generated from `proto/` by `tests::generated_protos_are_current`.
#[rustfmt::skip]
pub mod download_progress;
#[rustfmt::skip]
pub mod log_event;

// Re-export commonly used types
pub use download_progress::{
    ClientMessage, DownloadCancelled, DownloadCompleted, DownloadDequeued, DownloadFailed,
    DownloadMeta, DownloadMetrics, DownloadQueued, DownloadRejected, DownloadSnapshot,
    DownloadState, EventType, JobEnded, JobStarted, JobState, SegmentCompleted,
    StreamerCheckRecorded, UploadProgress, UploadQueue, UploadStarted, UploadState, UploadTerminal,
    UploadTerminalStatus, WsMessage,
};

impl From<&DownloadInfo> for DownloadMeta {
    fn from(info: &DownloadInfo) -> Self {
        Self {
            manual_split: Some(manual_split_to_proto(&info.manual_split)),
            download_id: info.id.clone(),
            streamer_id: info.streamer_id.clone(),
            session_id: info.session_id.clone(),
            engine_type: info.engine_type.as_str().to_string(),
            started_at_ms: info.started_at.as_millisecond(),
            // Identity metadata is immutable; manual_split has its own revision.
            updated_at_ms: info.started_at.as_millisecond(),
            cdn_host: info.cdn_host.clone(),
            download_url: info.url.clone(),
        }
    }
}

pub fn manual_split_to_proto(
    state: &pipeline_common::ManualSplitSnapshot,
) -> download_progress::ManualSplitState {
    download_progress::ManualSplitState {
        supported: state.supported,
        unavailable_reason: state.unavailable_reason.to_string(),
        request_id: state.request_id,
        revision: state.revision,
        status: state.status.as_str().to_string(),
        expiry_reason: state
            .expiry_reason
            .map(|reason| reason.as_str().to_string())
            .unwrap_or_default(),
    }
}

/// Wire shape of a download's live metrics. Shared between initial WebSocket
/// snapshots and live `DOWNLOAD_METRICS` events so both preserve the engine's
/// smoothed speed and playback ratio identically.
pub fn download_metrics_to_proto(
    download_id: &str,
    status: &str,
    progress: &DownloadProgress,
) -> DownloadMetrics {
    DownloadMetrics {
        download_id: download_id.to_string(),
        status: status.to_string(),
        bytes_downloaded: progress.bytes_downloaded,
        duration_secs: sanitize_non_negative_f64(progress.duration_secs),
        speed_bytes_per_sec: progress.speed_bytes_per_sec,
        segments_completed: progress.segments_completed,
        media_duration_secs: sanitize_non_negative_f64(progress.media_duration_secs),
        playback_ratio: sanitize_non_negative_f64(progress.playback_ratio),
    }
}

impl From<&DownloadInfo> for DownloadMetrics {
    fn from(info: &DownloadInfo) -> Self {
        download_metrics_to_proto(&info.id, info.status.as_str(), &info.progress)
    }
}

/// Clamp non-finite or negative floating-point metrics to `0.0` before wire serialization.
fn sanitize_non_negative_f64(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

/// Wire shape of one progress update. Shared between the live
/// `UPLOAD_PROGRESS` and `JOB_PROGRESS` events and the snapshot slices so
/// every path serializes a `JobProgressSnapshot` identically.
pub fn upload_progress_to_proto(
    job_id: &str,
    streamer_id: Option<&str>,
    snapshot: &JobProgressSnapshot,
) -> UploadProgress {
    UploadProgress {
        job_id: job_id.to_string(),
        streamer_id: streamer_id.unwrap_or_default().to_string(),
        percent: snapshot.percent,
        bytes_done: snapshot.bytes_done,
        bytes_total: snapshot.bytes_total,
        speed_bytes_per_sec: snapshot.speed_bytes_per_sec,
        eta_secs: snapshot.eta_secs,
        updated_at_ms: snapshot.updated_at.as_millisecond(),
        files_done: snapshot.files_done.map(saturating_u32),
        files_total: snapshot.files_total.map(saturating_u32),
        out_time_ms: snapshot.out_time_ms,
        duration_ms: snapshot.duration_ms,
        speed_x: snapshot.speed_x,
        phase: snapshot.phase.map(|phase| job_phase_to_proto(phase) as i32),
        current_file: snapshot.current_file.clone(),
        attempt: snapshot.attempt,
        max_attempts: snapshot.max_attempts,
    }
}

fn job_phase_to_proto(phase: JobPhase) -> download_progress::JobPhase {
    match phase {
        JobPhase::Finalizing => download_progress::JobPhase::Finalizing,
        JobPhase::Retrying => download_progress::JobPhase::Retrying,
        JobPhase::Preparing => download_progress::JobPhase::Preparing,
    }
}

fn saturating_u32(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Job state carried by a snapshot: upload and long jobs being processed
/// plus how many uploads are waiting for a worker.
#[derive(Default)]
pub struct SnapshotJobs {
    pub active: Vec<ActiveJobInfo>,
    pub pending_uploads: u32,
    /// Avatar URL by streamer id, for the streamers in `active`.
    pub streamer_avatars: HashMap<String, String>,
}

/// Create a snapshot message from a list of download infos plus the
/// list of currently-queued pending acquires (downloads that have
/// emitted `DownloadQueued` but not yet received their slot) and the
/// jobs shown live.
pub fn create_snapshot_message(
    downloads: Vec<DownloadInfo>,
    queued: Vec<QueuePendingEntry>,
    jobs: SnapshotJobs,
) -> WsMessage {
    let states: Vec<DownloadState> = downloads
        .iter()
        .map(|d| DownloadState {
            meta: Some(DownloadMeta::from(d)),
            metrics: Some(DownloadMetrics::from(d)),
        })
        .collect();

    let queued_msgs: Vec<DownloadQueued> = queued
        .into_iter()
        .map(|q| DownloadQueued {
            streamer_id: q.streamer_id,
            session_id: q.session_id,
            streamer_name: q.streamer_name,
            engine_type: q.engine_type.as_str().to_string(),
            queued_at_ms: q.queued_at_ms,
            is_high_priority: q.priority.is_high(),
        })
        .collect();

    // Each entry is what a client would have assembled from the start event
    // plus the latest progress event.
    let mut upload_msgs = Vec::new();
    let mut job_msgs = Vec::new();
    for info in jobs.active {
        let streamer_id = info.streamer_id.unwrap_or_default();
        let streamer_avatar = jobs
            .streamer_avatars
            .get(&streamer_id)
            .cloned()
            .unwrap_or_default();
        let progress = info
            .progress
            .as_ref()
            .map(|s| upload_progress_to_proto(&info.job_id, Some(&streamer_id), s));
        let started_at_ms = info
            .started_at
            .map(|dt| dt.as_millisecond())
            .unwrap_or_default();
        let streamer_name = info.streamer_name.unwrap_or_default();
        match info.uploader {
            Some(uploader) => upload_msgs.push(UploadState {
                started: Some(UploadStarted {
                    job_id: info.job_id,
                    streamer_id,
                    session_id: info.session_id.unwrap_or_default(),
                    uploader: uploader.to_string(),
                    files_total: info.files_total,
                    started_at_ms,
                    streamer_name,
                    streamer_avatar,
                }),
                progress,
            }),
            None => job_msgs.push(JobState {
                started: Some(JobStarted {
                    job_id: info.job_id,
                    streamer_id,
                    job_type: info.job_type,
                    started_at_ms,
                    streamer_name,
                    streamer_avatar,
                }),
                progress,
            }),
        }
    }

    WsMessage {
        event_type: EventType::Snapshot as i32,
        payload: Some(download_progress::ws_message::Payload::Snapshot(
            DownloadSnapshot {
                downloads: states,
                queued: queued_msgs,
                uploads: upload_msgs,
                pending_uploads: jobs.pending_uploads,
                jobs: job_msgs,
            },
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGENERATE: &str = "UPDATE_GENERATED_PROTOS=1 cargo nextest run --locked -p srec-api --lib -E 'test(generated_protos)'";

    /// The committed protobuf modules must match what `rust-srec/proto/`
    /// generates, so a schema edit cannot ship without its code. Setting
    /// `UPDATE_GENERATED_PROTOS` rewrites the committed files instead.
    #[test]
    fn generated_protos_are_current() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let schemas = protox::compile(
            ["download_progress.proto", "log_event.proto"],
            [root.join("../../proto")],
        )
        .expect("compile proto schemas");
        let requests = schemas
            .file
            .into_iter()
            .map(|file| {
                let module = prost_build::Module::from_protobuf_package_name(file.package());
                (module, file)
            })
            .collect();
        let mut generated = prost_build::Config::new()
            .generate(requests)
            .expect("generate protobuf code");

        let update = std::env::var_os("UPDATE_GENERATED_PROTOS").is_some();
        for (package, path) in [
            ("download_progress", "src/api/proto/download_progress.rs"),
            ("log_event", "src/api/proto/log_event.rs"),
        ] {
            let module = prost_build::Module::from_protobuf_package_name(package);
            let code = generated.remove(&module).expect("generated package");
            let code = format!(
                "// @generated by the `generated_protos_are_current` test. Do not edit.\n{code}"
            );
            let path = root.join(path);
            if update {
                std::fs::write(&path, code).expect("write generated protobuf code");
            } else {
                let committed =
                    std::fs::read_to_string(&path).expect("read generated protobuf code");
                assert!(
                    committed == code,
                    "{} is stale; run `{REGENERATE}`",
                    path.display()
                );
            }
        }
        assert!(
            generated.is_empty(),
            "unexpected packages: {:?}",
            generated.keys()
        );
    }

    /// Non-finite or negative floating-point metrics must serialize as `0.0`,
    /// while engine-computed windowed rates stay intact in snapshots.
    #[test]
    fn snapshot_metrics_preserve_engine_rates_and_clamp_invalid_floats() {
        let invalid = DownloadProgress {
            bytes_downloaded: 10_000,
            duration_secs: -1.0,
            speed_bytes_per_sec: 1_234,
            segments_completed: 2,
            current_segment: None,
            media_duration_secs: f64::NAN,
            playback_ratio: f64::INFINITY,
        };
        let proto = download_metrics_to_proto("dl-1", "downloading", &invalid);
        assert_eq!(proto.speed_bytes_per_sec, 1_234);
        assert_eq!(proto.duration_secs, 0.0);
        assert_eq!(proto.media_duration_secs, 0.0);
        assert_eq!(proto.playback_ratio, 0.0);

        let info = DownloadInfo {
            manual_split: pipeline_common::ManualSplitSnapshot::default(),
            id: "dl-2".to_string(),
            url: "https://example.invalid/live.m3u8".to_string(),
            cdn_host: "example.invalid".to_string(),
            streamer_id: "streamer-1".to_string(),
            session_id: "session-1".to_string(),
            engine_type: crate::downloader::engine::EngineType::Mesio,
            status: crate::downloader::engine::DownloadStatus::Downloading,
            progress: DownloadProgress {
                bytes_downloaded: 50_000,
                duration_secs: 100.0,
                speed_bytes_per_sec: 800,
                segments_completed: 1,
                current_segment: None,
                media_duration_secs: 100.0,
                playback_ratio: 1.02,
            },
            started_at: jiff::Timestamp::UNIX_EPOCH,
        };
        let snapshot_proto = DownloadMetrics::from(&info);
        assert_eq!(snapshot_proto.speed_bytes_per_sec, 800);
        assert_eq!(snapshot_proto.playback_ratio, 1.02);
    }
}
