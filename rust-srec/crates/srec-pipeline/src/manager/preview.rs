//! Dry-run simulation of post-processing, over the files of a past recording or
//! of a sample one, without creating jobs or touching files on disk.
//!
//! This module resolves workflows, presets and processors; [`simulator`] then
//! follows the files through the stages.

use std::path::Path;

use serde::{Deserialize, Serialize};
use srec_core::domain::processor::{FileKind, SkipReason, Stage, Tool, VideoRole};
use srec_sqlite::models::job::{DagPipelineDefinition, PipelineStep};

use super::PipelineManager;
use super::lint::{DagPlacement, SubmittedIds, ValidationIssue, ValidationIssueCode};
use simulator::{ResolvedPreviewStep, ResolvedStage, simulate_resolved};

mod simulator;
#[cfg(test)]
mod tests;

/// A recorded file fed into the dry-run simulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewFile {
    pub path: String,
    pub kind: FileKind,
    /// Lowercase extension without a leading dot (e.g. `"flv"`, `"xml"`);
    /// empty when it is not known.
    pub ext: String,
}

impl PreviewFile {
    /// Derive `kind` and lowercase `ext` from `path`.
    pub fn from_path(path: impl Into<String>) -> Self {
        let path = path.into();
        let ext = Path::new(&path)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let kind = FileKind::of_extension(&ext);
        Self { path, kind, ext }
    }
}

/// Recorded inputs extracted from a past session.
#[derive(Debug, Clone, Default)]
pub struct PreviewSessionFiles {
    pub videos: Vec<PreviewFile>,
    pub chats: Vec<PreviewFile>,
    pub audios: Vec<PreviewFile>,
    /// Matched `(video, chat)` pairs for Stage 2 (`paired`).
    pub pairs: Vec<(PreviewFile, PreviewFile)>,
}

impl PreviewSessionFiles {
    /// A made-up recording of `parts` parts. The format of its videos depends
    /// on the engine and the stream, so it is left open.
    pub fn sample(parts: usize, with_chat: bool) -> Self {
        let mut sample = Self::default();
        for part in 1..=parts {
            let video = PreviewFile {
                path: format!("part-{part}"),
                kind: FileKind::Video,
                ext: String::new(),
            };
            if with_chat {
                let chat = PreviewFile::from_path(format!("part-{part}.xml"));
                sample.pairs.push((video.clone(), chat.clone()));
                sample.chats.push(chat);
            }
            sample.videos.push(video);
        }
        sample
    }
}

/// Metadata used to expand destination placeholders and evaluate Stage 2 readiness.
#[derive(Debug, Clone)]
pub struct PreviewContext {
    pub streamer_id: String,
    pub session_id: String,
    pub streamer_name: Option<String>,
    pub session_title: Option<String>,
    pub platform: Option<String>,
    pub session_start_ms: Option<i64>,
    /// Whether to fill in the placeholders of destinations, for which the
    /// fields above must describe a real recording.
    pub expand_placeholders: bool,
    pub record_danmu: bool,
    pub danmu_unsupported: bool,
}

impl PreviewContext {
    /// The context of [`PreviewSessionFiles::sample`], which belongs to nobody.
    pub fn sample(record_danmu: bool) -> Self {
        Self {
            streamer_id: String::new(),
            session_id: String::new(),
            streamer_name: None,
            session_title: None,
            platform: None,
            session_start_ms: None,
            expand_placeholders: false,
            record_danmu,
            danmu_unsupported: false,
        }
    }
}

/// Effective stage DAGs to dry-run.
#[derive(Debug, Clone, Default)]
pub struct PreviewStagesInput {
    pub segment: Option<DagPipelineDefinition>,
    pub paired: Option<DagPipelineDefinition>,
    pub session: Option<DagPipelineDefinition>,
}

/// Why a configured stage would not run for the previewed session/config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageDisabledReason {
    RecordDanmuOff,
    PlatformUnsupported,
    NoChatFiles,
}

/// Grouped count of inputs a step would skip for a single reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepSkipSummary {
    pub reason: SkipReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub count: usize,
}

/// A step of a resolved stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepRef {
    pub stage: Stage,
    pub step_id: String,
}

/// Where a step sends files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DestinationKind {
    /// Another machine or service.
    Remote,
    /// A folder it copies or moves them to.
    Folder,
    /// A folder it fills with link files that point at the recording, which are
    /// no copies of it.
    Links,
}

/// One file of a simulation. Steps refer to it by its position in
/// [`PipelinePreview::files`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TracedFile {
    pub name: String,
    pub kind: FileKind,
    /// Lowercase extension; empty when it is not known.
    pub format: String,
    /// Set for videos.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<VideoRole>,
    /// The step that wrote it; `None` for a recorded file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_by: Option<StepRef>,
    /// The file it is a plain copy of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_of: Option<usize>,
    /// The step that deleted it or moved it away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_by: Option<StepRef>,
    /// Where a step sent a copy of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied_to: Option<DestinationKind>,
    /// Whether it lies where a step copied or moved it, outside the recording
    /// folder.
    pub elsewhere: bool,
}

/// Why a step fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureReason {
    /// The simulation was asked to assume it.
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

/// The first failure of a step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepFailure {
    pub reason: FailureReason,
    /// The name of the file it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

impl StepFailure {
    fn assumed() -> Self {
        Self {
            reason: FailureReason::Assumed,
            file: None,
        }
    }

    fn new(reason: FailureReason, file: String) -> Self {
        Self {
            reason,
            file: Some(file),
        }
    }
}

/// A received file a step passed over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedFile {
    pub file: usize,
    pub reason: SkipReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// The files one step met over all runs of its stage, each list without
/// repeats.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepFiles {
    pub received: Vec<usize>,
    pub written: Vec<usize>,
    pub handed_on: Vec<usize>,
    pub removed: Vec<usize>,
    pub skipped: Vec<SkippedFile>,
}

/// Dry-run simulation result for one step in a stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepPreview {
    pub id: String,
    /// The step of the submitted definition it came from: itself, or the
    /// workflow step that embeds it.
    pub submitted_id: String,
    /// The steps whose files it receives; without any, it receives those the
    /// stage starts from.
    pub depends_on: Vec<String>,
    pub processor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset_name: Option<String>,
    pub run_count: usize,
    pub skip_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skips: Vec<StepSkipSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    /// Whether `destination` is on another machine or service, rather than a
    /// folder.
    pub sends_to_remote: bool,
    pub removes_local: bool,
    pub uncertain: bool,
    /// Whether it hands on files that cannot be told in advance.
    pub outputs_unknown: bool,
    pub continue_on_failure: bool,
    /// Set when one of its runs failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<StepFailure>,
    /// Whether a failure before it kept it from running.
    pub stopped: bool,
    pub files: StepFiles,
}

/// Dry-run simulation result for one lifecycle stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagePreview {
    pub stage: Stage,
    pub configured: bool,
    pub invocations: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<StageDisabledReason>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<StepPreview>,
    /// What its runs hand on to the next stage, as positions in
    /// [`PipelinePreview::files`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handed_on: Vec<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<ValidationIssue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

/// Count of like files in the recording folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileBucketSummary {
    pub kind: FileKind,
    /// Lowercase extension; empty when it is not known.
    pub format: String,
    /// Set for videos.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<VideoRole>,
    /// For removed files, where a copy of them went; `None` when they are gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied_to: Option<DestinationKind>,
    pub count: usize,
}

/// Count of the files at one destination: those sent to a remote, or those left
/// in a folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadPreviewSummary {
    pub kind: DestinationKind,
    pub processor: String,
    /// `None` when its configuration names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    pub count: usize,
}

/// Full three-stage dry-run preview against a past recording session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelinePreview {
    pub stages: Vec<StagePreview>,
    pub kept_local: Vec<FileBucketSummary>,
    pub uploaded: Vec<UploadPreviewSummary>,
    pub removed_local: Vec<FileBucketSummary>,
    /// Every file, recorded or written, in the order they came to be.
    pub files: Vec<TracedFile>,
    pub missing_tools: Vec<Tool>,
    pub has_uncertain_steps: bool,
}

impl StagePreview {
    fn empty(stage: Stage, issues: Vec<ValidationIssue>, errors: Vec<String>) -> Self {
        Self {
            stage,
            configured: !errors.is_empty(),
            invocations: 0,
            disabled_reason: None,
            steps: Vec::new(),
            handed_on: Vec::new(),
            issues,
            errors,
        }
    }
}

impl PipelineManager {
    async fn resolve_stage_for_preview(
        &self,
        stage: Stage,
        feeds_later_stage: bool,
        maybe_dag: Option<DagPipelineDefinition>,
        missing_tools: &mut Vec<Tool>,
    ) -> ResolvedStage {
        let without_steps = |issues, errors| ResolvedStage {
            stage,
            steps: None,
            issues,
            errors,
        };
        let Some(dag) = maybe_dag.filter(|d| !d.steps.is_empty()) else {
            return without_steps(Vec::new(), Vec::new());
        };
        let submitted = SubmittedIds::new(&dag);

        let placement = DagPlacement {
            stage: Some(stage),
            feeds_later_stage: Some(feeds_later_stage),
        };
        let analysis = match self.analyze_dag_definition(dag.clone(), placement).await {
            Ok(a) => a,
            Err(error) => {
                return without_steps(Vec::new(), vec![error.to_string()]);
            }
        };

        for issue in &analysis.issues {
            if issue.code == ValidationIssueCode::ToolNotFound
                && let Some(tool) = issue.params.tool
                && !missing_tools.contains(&tool)
            {
                missing_tools.push(tool);
            }
        }

        if !analysis.errors.is_empty() {
            return without_steps(analysis.issues, analysis.errors);
        }

        let mut resolved = match self.expand_workflows_in_dag(dag).await {
            Ok(expanded) => expanded,
            Err(error) => return without_steps(analysis.issues, vec![error.to_string()]),
        };

        let mut preset_names = Vec::with_capacity(resolved.steps.len());
        let mut resolve_errors = Vec::new();
        for step in &mut resolved.steps {
            preset_names.push(match &step.step {
                PipelineStep::Preset { name } | PipelineStep::Workflow { name } => {
                    Some(name.clone())
                }
                PipelineStep::Inline { .. } => None,
            });
            match self.resolve_dag_step(&step.step).await {
                Ok(inline) => step.step = inline,
                Err(error) => resolve_errors.push(error.to_string()),
            }
        }
        if !resolve_errors.is_empty() {
            return without_steps(analysis.issues, resolve_errors);
        }
        let processors = match self.step_processors(&resolved) {
            Ok(processors) => processors,
            Err(error) => return without_steps(analysis.issues, vec![error.to_string()]),
        };

        let steps = resolved
            .steps
            .into_iter()
            .zip(preset_names)
            .zip(processors)
            .filter_map(|((step, preset_name), info)| {
                let PipelineStep::Inline { processor, .. } = step.step else {
                    return None;
                };
                Some(ResolvedPreviewStep {
                    submitted_id: submitted.of(&step.id),
                    id: step.id,
                    processor,
                    preset_name,
                    depends_on: step.depends_on,
                    pass_to_next_stage: step.pass_to_next_stage,
                    continue_on_failure: step.continue_on_failure,
                    info,
                })
            })
            .collect();
        ResolvedStage {
            stage,
            steps: Some(steps),
            issues: analysis.issues,
            errors: Vec::new(),
        }
    }

    /// Dry-run three-stage pipelines over the files of a recording.
    ///
    /// Resolves embedded workflows, job presets, processor contracts, destination
    /// placeholders, and server tool availability without creating any jobs or
    /// touching files on disk. With `failing`, every run of that step goes
    /// wrong before it changes any file.
    pub async fn preview_pipelines(
        &self,
        stages: PreviewStagesInput,
        session_files: &PreviewSessionFiles,
        ctx: &PreviewContext,
        failing: Option<&StepRef>,
    ) -> PipelinePreview {
        let mut missing_tools: Vec<Tool> = Vec::new();
        let has_steps =
            |dag: &Option<DagPipelineDefinition>| dag.as_ref().is_some_and(|dag| !dag.is_empty());
        let session = has_steps(&stages.session);
        let paired = has_steps(&stages.paired) || session;
        let mut resolved = Vec::with_capacity(3);
        for (stage, feeds_later_stage, dag) in [
            (Stage::Segment, paired, stages.segment),
            (Stage::Paired, session, stages.paired),
            (Stage::Session, false, stages.session),
        ] {
            resolved.push(
                self.resolve_stage_for_preview(stage, feeds_later_stage, dag, &mut missing_tools)
                    .await,
            );
        }
        simulate_resolved(resolved, session_files, ctx, failing, missing_tools)
    }
}
