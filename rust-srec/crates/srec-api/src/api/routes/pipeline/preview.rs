use std::collections::HashMap;
use std::path::Path;

use axum::{Json, extract::State};
use srec_core::domain::processor::{FileKind, SkipReason, Stage, Tool, VideoRole};

use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::ApiJson;
use crate::api::queries::SessionFilters;
use crate::database::models::job::DagPipelineDefinition;
use crate::database::models::{LiveSessionDbModel, Pagination, StreamerDbModel, TitleEntry};
use crate::pipeline::{
    DestinationKind, FailureReason, FileBucketSummary, PipelinePreview, PreviewContext,
    PreviewFile, PreviewSessionFiles, PreviewStagesInput, SkippedFile, StageDisabledReason,
    StagePreview, StepFailure, StepPreview, StepRef, StepSkipSummary, TracedFile,
    UploadPreviewSummary, ValidationIssue,
};

use super::PreviewRouteState;

/// The most files one list of the response names.
const MAX_LISTED_FILES: usize = 50;

/// The most parts a sample stream can have.
const MAX_SAMPLE_PARTS: usize = 20;

/// Optional unsaved effective pipelines from an editor so users can dry-run
/// changes before saving.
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
    /// Effective `record_danmu` setting to simulate; when omitted, it is the
    /// streamer's saved effective setting, or on without a streamer.
    pub record_danmu: Option<bool>,
}

/// A made-up stream to simulate against, for when there is no recording yet or
/// it does not matter which one.
#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct PreviewSampleStream {
    /// How many parts it was recorded in.
    #[schema(minimum = 1, maximum = 20)]
    pub parts: usize,
    /// Whether its chat was recorded too, one file for each part.
    pub chat: bool,
}

/// A step of a simulated stage.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
pub struct PreviewStepRef {
    #[schema(value_type = crate::api::schemas::Stage)]
    pub stage: Stage,
    /// Its ID as the response names it, which for a step inside an embedded
    /// workflow is not that of a submitted step.
    pub step_id: String,
}

impl From<PreviewStepRef> for StepRef {
    fn from(PreviewStepRef { stage, step_id }: PreviewStepRef) -> Self {
        Self { stage, step_id }
    }
}

impl From<StepRef> for PreviewStepRef {
    fn from(StepRef { stage, step_id }: StepRef) -> Self {
        Self { stage, step_id }
    }
}

/// Request body for `POST /api/pipeline/preview`.
#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct PreviewPipelineRequest {
    /// Streamer whose effective pipelines (or draft) are simulated. Without
    /// one, `sample` and `draft` are required.
    pub streamer_id: Option<String>,
    /// Past session of this streamer to preview against; defaults to the
    /// streamer's most recent session when omitted. Ignored with `sample`.
    pub session_id: Option<String>,
    /// Simulate against a made-up stream instead of a past session.
    pub sample: Option<PreviewSampleStream>,
    /// Optional unsaved draft from the editor. When omitted, the streamer's
    /// saved effective configuration is resolved and simulated.
    pub draft: Option<PreviewPipelineDraft>,
    /// Simulate as if every run of this step failed.
    pub fail: Option<PreviewStepRef>,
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

/// Why a step fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PreviewFailureReason {
    /// The request asked to assume it.
    Assumed,
    /// The video has no subtitle to burn in.
    NoMatchingSubtitle,
    /// Two of its files would have this name.
    SameName,
    /// The file it is to write has the name of one it received.
    ReplacesInput,
    /// The file is there already, and it is set not to replace any.
    AlreadyThere,
}

impl From<FailureReason> for PreviewFailureReason {
    fn from(value: FailureReason) -> Self {
        match value {
            FailureReason::Assumed => Self::Assumed,
            FailureReason::NoMatchingSubtitle => Self::NoMatchingSubtitle,
            FailureReason::SameName => Self::SameName,
            FailureReason::ReplacesInput => Self::ReplacesInput,
            FailureReason::AlreadyThere => Self::AlreadyThere,
        }
    }
}

/// A failure of a step.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewStepFailureResponse {
    pub reason: PreviewFailureReason,
    /// The name of the file it is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

impl From<StepFailure> for PreviewStepFailureResponse {
    fn from(value: StepFailure) -> Self {
        Self {
            reason: value.reason.into(),
            file: value.file,
        }
    }
}

/// One recorded or written file of the simulation.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewTracedFileResponse {
    pub name: String,
    #[schema(value_type = crate::api::schemas::FileKind)]
    pub kind: FileKind,
    /// Lowercase extension; empty when it cannot be told in advance.
    pub format: String,
    /// What a video is, compared to the recorded one.
    #[schema(value_type = Option<crate::api::schemas::VideoRole>)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<VideoRole>,
    /// The step that wrote it; absent for a recorded file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_by: Option<PreviewStepRef>,
    /// Whether it is a plain copy of another file.
    pub is_copy: bool,
    /// The step that deleted it or moved it away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_by: Option<PreviewStepRef>,
    /// Where a step sent a copy of it.
    #[schema(value_type = Option<crate::api::schemas::DestinationKind>)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied_to: Option<DestinationKind>,
    /// Whether it lies where a step copied or moved it, outside the recording
    /// folder.
    pub elsewhere: bool,
}

impl From<TracedFile> for PreviewTracedFileResponse {
    fn from(value: TracedFile) -> Self {
        Self {
            name: value.name,
            kind: value.kind,
            format: value.format,
            role: value.role,
            made_by: value.made_by.map(Into::into),
            is_copy: value.copy_of.is_some(),
            removed_by: value.removed_by.map(Into::into),
            copied_to: value.copied_to,
            elsewhere: value.elsewhere,
        }
    }
}

/// Files of the simulation.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewFileList {
    /// How many there are.
    pub total: usize,
    /// The first of them, as positions in the response's `files`.
    pub files: Vec<usize>,
}

/// A received file a step passed over.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewSkippedFileResponse {
    /// Its position in the response's `files`.
    pub file: usize,
    #[schema(value_type = crate::api::schemas::SkipReason)]
    pub reason: SkipReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Received files a step passed over.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewSkippedFileList {
    /// How many there are.
    pub total: usize,
    /// The first of them.
    pub files: Vec<PreviewSkippedFileResponse>,
}

/// The files one step met over all runs of its stage.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewStepFilesResponse {
    pub received: PreviewFileList,
    pub written: PreviewFileList,
    /// What the steps after it receive, or the next stage after the last one.
    pub handed_on: PreviewFileList,
    pub removed: PreviewFileList,
    pub skipped: PreviewSkippedFileList,
}

/// Dry-run simulation result for a single step in a stage.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewStepResponse {
    pub id: String,
    /// The submitted step it came from: itself, or the workflow step that
    /// embeds it.
    pub submitted_id: String,
    /// The steps whose files it receives; empty when it starts from the files
    /// the stage receives.
    pub depends_on: Vec<String>,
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
    /// Whether the files it hands on cannot be told in advance.
    pub outputs_unknown: bool,
    /// Whether the steps after it still run when it fails.
    pub continue_on_failure: bool,
    /// The first failure of its runs, if one of them fails.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<PreviewStepFailureResponse>,
    /// Whether the failure of a step before it kept it from running.
    pub stopped: bool,
    pub files: PreviewStepFilesResponse,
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
    /// What the next stage receives from it.
    pub handed_on: PreviewFileList,
    #[schema(value_type = Vec<crate::api::schemas::ValidationIssue>)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<ValidationIssue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

/// Collects the files the lists of a response name, so that it carries no
/// others.
struct ListedFiles {
    all: Vec<Option<TracedFile>>,
    /// Where each file of `all` ended up in `listed`.
    positions: HashMap<usize, usize>,
    listed: Vec<PreviewTracedFileResponse>,
}

impl ListedFiles {
    fn new(files: Vec<TracedFile>) -> Self {
        Self {
            all: files.into_iter().map(Some).collect(),
            positions: HashMap::new(),
            listed: Vec::new(),
        }
    }

    fn position(&mut self, id: usize) -> Option<usize> {
        if let Some(&position) = self.positions.get(&id) {
            return Some(position);
        }
        let file = self.all.get_mut(id)?.take()?;
        self.listed.push(file.into());
        let position = self.listed.len() - 1;
        self.positions.insert(id, position);
        Some(position)
    }

    fn list(&mut self, ids: Vec<usize>) -> PreviewFileList {
        PreviewFileList {
            total: ids.len(),
            files: ids
                .into_iter()
                .take(MAX_LISTED_FILES)
                .filter_map(|id| self.position(id))
                .collect(),
        }
    }

    fn list_skipped(&mut self, skipped: Vec<SkippedFile>) -> PreviewSkippedFileList {
        PreviewSkippedFileList {
            total: skipped.len(),
            files: skipped
                .into_iter()
                .take(MAX_LISTED_FILES)
                .filter_map(|skip| {
                    Some(PreviewSkippedFileResponse {
                        file: self.position(skip.file)?,
                        reason: skip.reason,
                        detail: skip.detail,
                    })
                })
                .collect(),
        }
    }

    fn step(&mut self, step: StepPreview) -> PreviewStepResponse {
        let files = step.files;
        PreviewStepResponse {
            id: step.id,
            submitted_id: step.submitted_id,
            depends_on: step.depends_on,
            processor: step.processor,
            preset_name: step.preset_name,
            run_count: step.run_count,
            skip_count: step.skip_count,
            skips: step.skips.into_iter().map(Into::into).collect(),
            destination: step.destination,
            removes_local: step.removes_local,
            uncertain: step.uncertain,
            outputs_unknown: step.outputs_unknown,
            continue_on_failure: step.continue_on_failure,
            failure: step.failure.map(Into::into),
            stopped: step.stopped,
            files: PreviewStepFilesResponse {
                received: self.list(files.received),
                written: self.list(files.written),
                handed_on: self.list(files.handed_on),
                removed: self.list(files.removed),
                skipped: self.list_skipped(files.skipped),
            },
        }
    }

    fn stage(&mut self, stage: StagePreview) -> PreviewStageResponse {
        PreviewStageResponse {
            stage: stage.stage,
            configured: stage.configured,
            invocations: stage.invocations,
            disabled_reason: stage.disabled_reason.map(Into::into),
            steps: stage
                .steps
                .into_iter()
                .map(|step| self.step(step))
                .collect(),
            handed_on: self.list(stage.handed_on),
            issues: stage.issues,
            errors: stage.errors,
        }
    }
}

/// Count of like files in the recording folder.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewFileBucketResponse {
    #[schema(value_type = crate::api::schemas::FileKind)]
    pub kind: FileKind,
    /// Lowercase extension; empty when it cannot be told in advance.
    pub format: String,
    /// What a video is, compared to the recorded one.
    #[schema(value_type = Option<crate::api::schemas::VideoRole>)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<VideoRole>,
    /// For removed files, where a step sent a copy of them; absent when they
    /// are gone.
    #[schema(value_type = Option<crate::api::schemas::DestinationKind>)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied_to: Option<DestinationKind>,
    pub count: usize,
}

impl From<FileBucketSummary> for PreviewFileBucketResponse {
    fn from(value: FileBucketSummary) -> Self {
        Self {
            kind: value.kind,
            format: value.format,
            role: value.role,
            copied_to: value.copied_to,
            count: value.count,
        }
    }
}

/// Count of the files at one destination: those sent to a remote, those left in
/// a folder, or its link files.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PreviewUploadSummaryResponse {
    #[schema(value_type = crate::api::schemas::DestinationKind)]
    pub kind: DestinationKind,
    /// The processor that fills it.
    pub processor: String,
    /// Its path; absent when the step's configuration names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    pub count: usize,
}

impl From<UploadPreviewSummary> for PreviewUploadSummaryResponse {
    fn from(value: UploadPreviewSummary) -> Self {
        Self {
            kind: value.kind,
            processor: value.processor,
            destination: value.destination,
            count: value.count,
        }
    }
}

/// Full dry-run preview response for `POST /api/pipeline/preview`.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PipelinePreviewResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streamer_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streamer_name: Option<String>,
    /// The past session it ran against; absent for a sample stream, whose
    /// destinations keep their placeholders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_start_time: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_title: Option<String>,
    pub segment_count: usize,
    pub chat_count: usize,
    pub paired_count: usize,
    /// Zero for a sample stream.
    pub total_size_bytes: i64,
    pub record_danmu: bool,
    pub danmu_unsupported: bool,
    pub stages: Vec<PreviewStageResponse>,
    /// The files the lists of the stages and their steps name, which are the
    /// first 50 of each.
    pub files: Vec<PreviewTracedFileResponse>,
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

/// Find the session to preview: the one asked for, or the streamer's last one.
async fn previewed_session(
    state: &PreviewRouteState,
    streamer: &StreamerDbModel,
    session_id: Option<&str>,
) -> ApiResult<LiveSessionDbModel> {
    if let Some(session_id) = session_id.map(str::trim).filter(|id| !id.is_empty()) {
        let found = state.session_repository.get_session(session_id).await?;
        if found.streamer_id.as_deref() != Some(streamer.id.as_str()) {
            return Err(ApiError::not_found(format!(
                "Session {session_id} not found for streamer {}",
                streamer.id
            )));
        }
        return Ok(found);
    }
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
    })
}

#[utoipa::path(
    post,
    path = "/api/pipeline/preview",
    tag = "pipeline",
    request_body = PreviewPipelineRequest,
    responses(
        (status = 200, description = "Dry-run preview of post-processing against a past session or a sample stream", body = PipelinePreviewResponse),
        (status = 404, description = "Streamer or session not found", body = crate::api::error::ApiErrorResponse),
        (status = 422, description = "Nothing to simulate, or an unknown step to fail", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn preview_pipeline(
    State(state): State<PreviewRouteState>,
    ApiJson(request): ApiJson<PreviewPipelineRequest>,
) -> ApiResult<Json<PipelinePreviewResponse>> {
    if request.streamer_id.is_none() && (request.sample.is_none() || request.draft.is_none()) {
        return Err(ApiError::validation(
            "Without `streamer_id`, both `sample` and `draft` are required",
        ));
    }
    if let Some(sample) = &request.sample
        && !(1..=MAX_SAMPLE_PARTS).contains(&sample.parts)
    {
        return Err(ApiError::validation(format!(
            "`sample.parts` must be between 1 and {MAX_SAMPLE_PARTS}"
        )));
    }

    let streamer = match &request.streamer_id {
        Some(id) => Some(state.streamer_repository.get_streamer(id).await?),
        None => None,
    };
    let session = match &streamer {
        Some(streamer) if request.sample.is_none() => {
            Some(previewed_session(&state, streamer, request.session_id.as_deref()).await?)
        }
        _ => None,
    };
    let saved = match &streamer {
        Some(streamer) => Some(
            state
                .config_service
                .get_config_for_streamer(&streamer.id)
                .await?,
        ),
        None => None,
    };

    let saved_record_danmu = saved.as_ref().is_none_or(|saved| saved.record_danmu);
    let (stages_input, record_danmu) = match (request.draft, saved) {
        (Some(draft), _) => (
            PreviewStagesInput {
                segment: draft.segment_pipeline,
                paired: draft.paired_pipeline,
                session: draft.session_pipeline,
            },
            draft.record_danmu.unwrap_or(saved_record_danmu),
        ),
        (None, Some(saved)) => (
            PreviewStagesInput {
                segment: saved.pipeline.clone(),
                paired: saved.paired_segment_pipeline.clone(),
                session: saved.session_complete_pipeline.clone(),
            },
            saved_record_danmu,
        ),
        (None, None) => (PreviewStagesInput::default(), saved_record_danmu),
    };

    let session_files = match (&session, &request.sample) {
        (Some(session), _) => {
            let segments = state
                .session_repository
                .list_session_segments_for_session(&session.id, 10_000)
                .await?;
            let outputs = state
                .session_repository
                .get_media_outputs_for_session(&session.id)
                .await?;
            build_session_files(segments, outputs)
        }
        (None, Some(sample)) => PreviewSessionFiles::sample(sample.parts, sample.chat),
        (None, None) => PreviewSessionFiles::default(),
    };

    let platform = match &streamer {
        Some(streamer) if session.is_some() => Some(
            state
                .config_service
                .get_platform_config(&streamer.platform_config_id)
                .await
                .ok()
                .map(|cfg| cfg.platform_name)
                .unwrap_or_else(|| streamer.platform_config_id.clone()),
        ),
        _ => None,
    };
    let danmu_unsupported = streamer.as_ref().is_some_and(|streamer| {
        platforms_parser::danmaku::ProviderRegistry::builtin()
            .get_by_url(&streamer.url)
            .is_none()
    });
    let total_size_bytes = session
        .as_ref()
        .map_or(0, |session| session.total_size_bytes);
    let session_title = session
        .as_ref()
        .and_then(|session| latest_session_title(session.titles.as_deref()));
    let (session_id, session_start_time) = session
        .map(|session| (session.id, session.start_time))
        .unzip();
    let (streamer_id, streamer_name) = streamer
        .map(|streamer| (streamer.id, streamer.name))
        .unzip();
    let ctx = PreviewContext {
        streamer_id: streamer_id.clone().unwrap_or_default(),
        session_id: session_id.clone().unwrap_or_default(),
        streamer_name: streamer_name.clone(),
        session_title: session_title.clone(),
        platform,
        session_start_ms: session_start_time,
        expand_placeholders: session_id.is_some(),
        record_danmu,
        danmu_unsupported,
    };

    let failing: Option<StepRef> = request.fail.map(Into::into);
    let PipelinePreview {
        stages,
        kept_local,
        uploaded,
        removed_local,
        files,
        missing_tools,
        has_uncertain_steps,
    } = state
        .pipeline_manager
        .preview_pipelines(stages_input, &session_files, &ctx, failing.as_ref())
        .await;
    // A stage with errors has no steps to find it among.
    if let Some(failing) = &failing
        && !stages.iter().any(|stage| {
            stage.stage == failing.stage
                && (!stage.errors.is_empty()
                    || stage.steps.iter().any(|step| step.id == failing.step_id))
        })
    {
        return Err(ApiError::validation(format!(
            "There is no step '{}' in the {} stage to fail",
            failing.step_id,
            failing.stage.as_str()
        )));
    }

    let mut files = ListedFiles::new(files);
    let stages = stages.into_iter().map(|stage| files.stage(stage)).collect();
    Ok(Json(PipelinePreviewResponse {
        streamer_id,
        streamer_name,
        session_id,
        session_start_time,
        session_title,
        segment_count: session_files.videos.len(),
        chat_count: session_files.chats.len(),
        paired_count: session_files.pairs.len(),
        total_size_bytes,
        record_danmu,
        danmu_unsupported,
        stages,
        files: files.listed,
        kept_local: kept_local.into_iter().map(Into::into).collect(),
        uploaded: uploaded.into_iter().map(Into::into).collect(),
        removed_local: removed_local.into_iter().map(Into::into).collect(),
        missing_tools,
        has_uncertain_steps,
    }))
}
