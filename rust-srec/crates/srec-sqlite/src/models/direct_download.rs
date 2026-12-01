//! Database models for one-shot direct FLV / HLS (M3U8) download tasks.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sqlx::FromRow;

use srec_core::domain::direct_download::{
    DirectDownloadStatus, DirectStreamFormat, ResolvedStreamFormat,
};

/// Persistent row in the `direct_downloads` table.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct DirectDownloadDbModel {
    pub id: String,
    pub name: String,
    pub url: String,
    pub requested_format: String,
    pub detected_format: Option<String>,
    pub is_live: Option<i64>,
    pub status: String,
    pub headers_json: Option<String>,
    pub proxy_route: String,
    pub proxy_id: Option<String>,
    pub engine_id: Option<String>,
    pub engine_type: Option<String>,
    pub output_dir: String,
    pub output_filename: String,
    pub output_format: Option<String>,
    pub max_segment_duration_secs: i64,
    pub max_segment_size_bytes: i64,
    pub pipeline_preset_id: Option<String>,
    pub pipeline_dag_id: Option<String>,
    pub output_paths_json: String,
    pub bytes_downloaded: i64,
    pub duration_secs: f64,
    pub segments_completed: i32,
    pub error_message: Option<String>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub completed_at: Option<i64>,
    pub updated_at: i64,
}

impl DirectDownloadDbModel {
    /// Parse the persisted status string into [`DirectDownloadStatus`].
    pub fn parsed_status(&self) -> DirectDownloadStatus {
        self.status.parse().unwrap_or(DirectDownloadStatus::Failed)
    }

    /// Parse the persisted requested format string into [`DirectStreamFormat`].
    pub fn parsed_requested_format(&self) -> DirectStreamFormat {
        self.requested_format
            .parse()
            .unwrap_or(DirectStreamFormat::Auto)
    }

    /// Parse the persisted detected format string into [`ResolvedStreamFormat`].
    pub fn parsed_detected_format(&self) -> Option<ResolvedStreamFormat> {
        self.detected_format
            .as_deref()
            .and_then(|value| value.parse().ok())
    }

    /// Parse `is_live` (`NULL` / `0` / `1`) into `Option<bool>`.
    pub fn parsed_is_live(&self) -> Option<bool> {
        self.is_live.map(|v| v != 0)
    }

    /// Deserialize the stored custom headers JSON map (defaults to empty on missing/invalid JSON).
    pub fn parsed_headers(&self) -> BTreeMap<String, String> {
        self.headers_json
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default()
    }

    /// Deserialize the stored finalized output file paths array.
    pub fn parsed_output_paths(&self) -> Vec<String> {
        serde_json::from_str(&self.output_paths_json).unwrap_or_default()
    }
}

/// Filter parameters for listing direct downloads.
#[derive(Debug, Clone, Default)]
pub struct DirectDownloadFilters {
    pub status: Option<DirectDownloadStatus>,
    pub search: Option<String>,
}

/// Aggregate row counts by status for the `direct_downloads` table.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DirectDownloadStatsDb {
    pub total: u64,
    pub pending: u64,
    pub downloading: u64,
    pub completed: u64,
    pub failed: u64,
    pub cancelled: u64,
}
