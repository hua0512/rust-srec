use std::path::Path;

use axum::{Json, extract::State};
use srec_core::domain::processor::{FileKind, SkipReason, Stage, Tool};

use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::ApiJson;
use crate::api::queries::SessionFilters;
use crate::database::models::job::DagPipelineDefinition;
use crate::database::models::{Pagination, TitleEntry};
use crate::pipeline::{
    FileBucketSummary, PipelinePreview, PreviewContext, PreviewFile, PreviewSessionFiles,
    PreviewStagesInput, StageDisabledReason, StagePreview, StepPreview, StepSkipSummary,
    UploadPreviewSummary, ValidationIssue,
};

use super::PreviewRouteState;

/// Optional unsaved effective pipelines from an editor so users can dry-run
/// changes against a past stream before saving.
#[derive(Debug, Clone, Default, serde::Deserialize, utoipa::ToSchema)]
pub struct PreviewPipelineDraft {
    /// Effective Stage 1 (`Every part`) DAG to simulate.
    #[schema(value_type = Option<crate::api::schemas::DagPipelineDefinition>)]
    pub segment_pipeline: Option<DagPipelineDefinition>,
    /// Effective Stage 2 (`Part + chat ready`) DAG to simulate.
    #[schema(value_type = Option<crate::api::schemas::DagPipelineDefinition>)]
    pub paired_pipeline: Option<DagPipelineDefinition>,
    /// Effective Stage 3 (`Stream ended`) DAG to simulate.
    #[schema(value_type = Option<crate::api::schemas::DagPipelineDefinition>)]
    pub session_pipeline: Option<DagPipelineDefinition>,
    /// Effective `record_danmu` setting to simulate; defaults to the streamer's
    /// saved effective setting when omitted.
    pub record_danmu: Option<bool>,
}

/// Request body for `POST /api/pipeline/preview`.
#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct PreviewPipelineRequest {
    /// Streamer whose effective pipelines (or draft) are simulated.
    pub streamer_id: String,
    /// Past session of this streamer to preview against; defaults to the
    /// streamer's most recent session when omitted.
    pub session_id: Option<String>,
    /// Optional unsaved draft from the editor. When omitted, the streamer's
    /// saved effective configuration is resolved and simulated.
    pub draft: Option<PreviewPipelineDraft>,
}

/// Why a configured stage would not run for the previewed session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PreviewStageDisabledReason {
    RecordDanmuOff,
    PlatformUnsupported,
    NoChatFiles,
}

impl From<StageDisabledReason> for PreviewStageDisabledReason {
    fn from(value: StageDisabledReason) -> Self {
        match value {
            StageDisabledReason::RecordDanmuOff => Self::RecordDanmuOff,
            StageDisabledReason::PlatformUnsupported => Self::PlatformUnsupported,
            StageDisabledReason::NoChatFiles => Self::NoChatFiles,
        }
    }
}

/// Grouped count of inputs a step would skip for one reason.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewStepSkipResponse {
    #[schema(value_type = crate::api::schemas::SkipReason)]
    pub reason: SkipReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub count: usize,
}

impl From<StepSkipSummary> for PreviewStepSkipResponse {
    fn from(value: StepSkipSummary) -> Self {
        Self {
            reason: value.reason,
            detail: value.detail,
            count: value.count,
        }
    }
}

/// Dry-run simulation result for a single step in a stage.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewStepResponse {
    pub id: String,
    pub processor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset_name: Option<String>,
    pub run_count: usize,
    pub skip_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skips: Vec<PreviewStepSkipResponse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    pub removes_local: bool,
    pub uncertain: bool,
}

impl From<StepPreview> for PreviewStepResponse {
    fn from(value: StepPreview) -> Self {
        Self {
            id: value.id,
            processor: value.processor,
            preset_name: value.preset_name,
            run_count: value.run_count,
            skip_count: value.skip_count,
            skips: value.skips.into_iter().map(Into::into).collect(),
            destination: value.destination,
            removes_local: value.removes_local,
            uncertain: value.uncertain,
        }
    }
}

/// Dry-run simulation result for one lifecycle stage.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewStageResponse {
    #[schema(value_type = crate::api::schemas::Stage)]
    pub stage: Stage,
    pub configured: bool,
    pub invocations: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<PreviewStageDisabledReason>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<PreviewStepResponse>,
    #[schema(value_type = Vec<crate::api::schemas::ValidationIssue>)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<ValidationIssue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

impl From<StagePreview> for PreviewStageResponse {
    fn from(value: StagePreview) -> Self {
        Self {
            stage: value.stage,
            configured: value.configured,
            invocations: value.invocations,
            disabled_reason: value.disabled_reason.map(Into::into),
            steps: value.steps.into_iter().map(Into::into).collect(),
            issues: value.issues,
            errors: value.errors,
        }
    }
}

/// Count of simulated local files sharing one kind and format.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewFileBucketResponse {
    #[schema(value_type = crate::api::schemas::FileKind)]
    pub kind: FileKind,
    pub format: String,
    pub count: usize,
}

impl From<FileBucketSummary> for PreviewFileBucketResponse {
    fn from(value: FileBucketSummary) -> Self {
        Self {
            kind: value.kind,
            format: value.format,
            count: value.count,
        }
    }
}

/// Count of simulated files sent to one expanded remote or folder destination.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewUploadSummaryResponse {
    pub destination: String,
    pub count: usize,
}

impl From<UploadPreviewSummary> for PreviewUploadSummaryResponse {
    fn from(value: UploadPreviewSummary) -> Self {
        Self {
            destination: value.destination,
            count: value.count,
        }
    }
}

/// Full dry-run preview response for `POST /api/pipeline/preview`.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PipelinePreviewResponse {
    pub streamer_id: String,
    pub streamer_name: String,
    pub session_id: String,
    pub session_start_time: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_title: Option<String>,
    pub segment_count: usize,
    pub chat_count: usize,
    pub paired_count: usize,
    pub total_size_bytes: i64,
    pub record_danmu: bool,
    pub danmu_unsupported: bool,
    pub stages: Vec<PreviewStageResponse>,
    pub kept_local: Vec<PreviewFileBucketResponse>,
    pub uploaded: Vec<PreviewUploadSummaryResponse>,
    pub removed_local: Vec<PreviewFileBucketResponse>,
    #[schema(value_type = Vec<crate::api::schemas::Tool>)]
    pub missing_tools: Vec<Tool>,
    pub has_uncertain_steps: bool,
}

fn normalized_stem(path: &str) -> String {
    let raw = Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    raw.strip_suffix("_danmaku").unwrap_or(&raw).to_owned()
}

fn build_session_files(
    mut segments: Vec<crate::database::models::SessionSegmentDbModel>,
    outputs: Vec<crate::database::models::MediaOutputDbModel>,
) -> PreviewSessionFiles {
    segments.sort_by_key(|seg| seg.segment_index);

    let videos: Vec<PreviewFile> = if !segments.is_empty() {
        segments
            .into_iter()
            .map(|seg| PreviewFile::from_path(seg.file_path))
            .collect()
    } else {
        outputs
            .iter()
            .filter(|out| {
                out.file_type.eq_ignore_ascii_case("VIDEO") && out.parent_media_output_id.is_none()
            })
            .map(|out| PreviewFile::from_path(out.file_path.clone()))
            .collect()
    };

    let chats: Vec<PreviewFile> = outputs
        .iter()
        .filter(|out| out.file_type.eq_ignore_ascii_case("DANMU_XML"))
        .map(|out| PreviewFile::from_path(out.file_path.clone()))
        .collect();

    let video_paths: std::collections::HashSet<&str> =
        videos.iter().map(|v| v.path.as_str()).collect();
    let audios: Vec<PreviewFile> = outputs
        .iter()
        .filter(|out| {
            out.file_type.eq_ignore_ascii_case("AUDIO")
                && out.parent_media_output_id.is_none()
                && !video_paths.contains(out.file_path.as_str())
        })
        .map(|out| PreviewFile::from_path(out.file_path.clone()))
        .collect();

    // Match videos to chat files by stem first, then pair any remaining unmatched items
    // in chronological order (handles older sessions with differing timestamp suffixes).
    let mut chat_used = vec![false; chats.len()];
    let mut unmatched_videos: Vec<usize> = Vec::new();
    let mut pairs: Vec<(PreviewFile, PreviewFile)> = Vec::new();

    for (vi, video) in videos.iter().enumerate() {
        let v_stem = normalized_stem(&video.path);
        if let Some((ci, chat)) = chats
            .iter()
            .enumerate()
            .find(|(ci, chat)| !chat_used[*ci] && normalized_stem(&chat.path) == v_stem)
        {
            chat_used[ci] = true;
            pairs.push((video.clone(), chat.clone()));
        } else {
            unmatched_videos.push(vi);
        }
    }

    let unmatched_chats: Vec<usize> = chat_used
        .iter()
        .enumerate()
        .filter_map(|(ci, &used)| (!used).then_some(ci))
        .collect();
    for (&vi, &ci) in unmatched_videos.iter().zip(unmatched_chats.iter()) {
        pairs.push((videos[vi].clone(), chats[ci].clone()));
    }

    PreviewSessionFiles {
        videos,
        chats,
        audios,
        pairs,
    }
}

fn latest_session_title(titles_json: Option<&str>) -> Option<String> {
    let raw = titles_json?;
    let entries: Vec<TitleEntry> = serde_json::from_str(raw).ok()?;
    entries
        .into_iter()
        .rev()
        .map(|entry| entry.title.trim().to_owned())
        .find(|title| !title.is_empty())
}

#[utoipa::path(
    post,
    path = "/api/pipeline/preview",
    tag = "pipeline",
    request_body = PreviewPipelineRequest,
    responses(
        (status = 200, description = "Dry-run preview of post-processing against a past session", body = PipelinePreviewResponse),
        (status = 404, description = "Streamer or session not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn preview_pipeline(
    State(state): State<PreviewRouteState>,
    ApiJson(request): ApiJson<PreviewPipelineRequest>,
) -> ApiResult<Json<PipelinePreviewResponse>> {
    let streamer = state
        .streamer_repository
        .get_streamer(&request.streamer_id)
        .await?;

    let session = match request
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(session_id) => {
            let found = state.session_repository.get_session(session_id).await?;
            if found.streamer_id.as_deref() != Some(streamer.id.as_str()) {
                return Err(ApiError::not_found(format!(
                    "Session {session_id} not found for streamer {}",
                    streamer.id
                )));
            }
            found
        }
        None => {
            let filters = SessionFilters::new().with_streamer_id(&streamer.id);
            let (sessions, _) = state
                .queries
                .list_sessions_filtered(&filters, &Pagination::new(1, 0))
                .await?;
            sessions.into_iter().next().ok_or_else(|| {
                ApiError::not_found(format!(
                    "No past recordings found for streamer '{}'",
                    streamer.name
                ))
            })?
        }
    };

    let merged = state
        .config_service
        .get_config_for_streamer(&streamer.id)
        .await?;

    let (stages_input, record_danmu) = match request.draft {
        Some(draft) => (
            PreviewStagesInput {
                segment: draft.segment_pipeline,
                paired: draft.paired_pipeline,
                session: draft.session_pipeline,
            },
            draft.record_danmu.unwrap_or(merged.record_danmu),
        ),
        None => (
            PreviewStagesInput {
                segment: merged.pipeline.clone(),
                paired: merged.paired_segment_pipeline.clone(),
                session: merged.session_complete_pipeline.clone(),
            },
            merged.record_danmu,
        ),
    };

    let segments = state
        .session_repository
        .list_session_segments_for_session(&session.id, 10_000)
        .await?;
    let outputs = state
        .session_repository
        .get_media_outputs_for_session(&session.id)
        .await?;
    let session_files = build_session_files(segments, outputs);

    let session_title = latest_session_title(session.titles.as_deref());
    let platform_name = state
        .config_service
        .get_platform_config(&streamer.platform_config_id)
        .await
        .ok()
        .map(|cfg| cfg.platform_name)
        .unwrap_or_else(|| streamer.platform_config_id.clone());
    let danmu_unsupported = platforms_parser::danmaku::ProviderRegistry::builtin()
        .get_by_url(&streamer.url)
        .is_none();
    let ctx = PreviewContext {
        streamer_id: streamer.id.clone(),
        session_id: session.id.clone(),
        streamer_name: Some(streamer.name.clone()),
        session_title: session_title.clone(),
        platform: Some(platform_name),
        session_start_ms: Some(session.start_time),
        record_danmu,
        danmu_unsupported,
    };

    let PipelinePreview {
        stages,
        kept_local,
        uploaded,
        removed_local,
        missing_tools,
        has_uncertain_steps,
    } = state
        .pipeline_manager
        .preview_pipelines(stages_input, &session_files, &ctx)
        .await;

    Ok(Json(PipelinePreviewResponse {
        streamer_id: streamer.id,
        streamer_name: streamer.name,
        session_id: session.id,
        session_start_time: session.start_time,
        session_title,
        segment_count: session_files.videos.len(),
        chat_count: session_files.chats.len(),
        paired_count: session_files.pairs.len(),
        total_size_bytes: session.total_size_bytes,
        record_danmu,
        danmu_unsupported,
        stages: stages.into_iter().map(Into::into).collect(),
        kept_local: kept_local.into_iter().map(Into::into).collect(),
        uploaded: uploaded.into_iter().map(Into::into).collect(),
        removed_local: removed_local.into_iter().map(Into::into).collect(),
        missing_tools,
        has_uncertain_steps,
    }))
}
