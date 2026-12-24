//! Dry-run post-processing simulation against a past session's recorded files.
//!
//! Resolves workflows, presets, processor acceptance rules, destination
//! placeholders, and local cleanup behaviour across all three lifecycle stages
//! without creating jobs or touching files on disk.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use srec_core::domain::processor::{
    FileKind, PartVideo, Produces, SkipReason, Stage, Tool, expand_placeholders_at,
};
use srec_sqlite::models::job::{DagPipelineDefinition, PipelineStep};

use crate::manifest::{ManifestScope, ManifestSegment, PipelineInputManifest};

use super::PipelineManager;
use super::lint::{self, StepProcessor, ValidationIssue, ValidationIssueCode};

/// A recorded file from a past session fed into the dry-run simulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewFile {
    pub path: String,
    pub kind: FileKind,
    /// Lowercase extension without a leading dot (e.g. `"flv"`, `"xml"`).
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

/// Metadata used to expand destination placeholders and evaluate Stage 2 readiness.
#[derive(Debug, Clone)]
pub struct PreviewContext {
    pub streamer_id: String,
    pub session_id: String,
    pub streamer_name: Option<String>,
    pub session_title: Option<String>,
    pub platform: Option<String>,
    pub session_start_ms: Option<i64>,
    pub record_danmu: bool,
    pub danmu_unsupported: bool,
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

/// Dry-run simulation result for one step in a stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepPreview {
    pub id: String,
    pub processor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset_name: Option<String>,
    pub run_count: usize,
    pub skip_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skips: Vec<StepSkipSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    pub removes_local: bool,
    pub uncertain: bool,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<ValidationIssue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

/// Count of simulated local files sharing one kind and format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileBucketSummary {
    pub kind: FileKind,
    pub format: String,
    pub count: usize,
}

/// Count of simulated files sent to one expanded remote or folder destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadPreviewSummary {
    pub destination: String,
    pub count: usize,
}

/// Full three-stage dry-run preview against a past recording session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelinePreview {
    pub stages: Vec<StagePreview>,
    pub kept_local: Vec<FileBucketSummary>,
    pub uploaded: Vec<UploadPreviewSummary>,
    pub removed_local: Vec<FileBucketSummary>,
    pub missing_tools: Vec<Tool>,
    pub has_uncertain_steps: bool,
}

/// One resolved step ready for pure dry-run simulation.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedPreviewStep {
    pub id: String,
    pub processor: String,
    pub preset_name: Option<String>,
    pub config: serde_json::Value,
    pub depends_on: Vec<String>,
    pub info: StepProcessor,
}

#[derive(Debug, Clone)]
struct SimFile {
    stem: String,
    kind: FileKind,
    ext: String,
    removed: bool,
    /// True for copies/moves placed outside the recording directory (`copy_move` destination),
    /// so downstream steps can read or delete them without double-counting recording-folder totals.
    external: bool,
}

#[derive(Default)]
struct FilePool {
    files: Vec<SimFile>,
}

impl FilePool {
    fn insert(&mut self, stem: impl Into<String>, kind: FileKind, ext: impl Into<String>) -> usize {
        self.insert_with_scope(stem, kind, ext, false)
    }

    fn insert_external(
        &mut self,
        stem: impl Into<String>,
        kind: FileKind,
        ext: impl Into<String>,
    ) -> usize {
        self.insert_with_scope(stem, kind, ext, true)
    }

    fn insert_with_scope(
        &mut self,
        stem: impl Into<String>,
        kind: FileKind,
        ext: impl Into<String>,
        external: bool,
    ) -> usize {
        let id = self.files.len();
        self.files.push(SimFile {
            stem: stem.into(),
            kind,
            ext: ext.into(),
            removed: false,
            external,
        });
        id
    }

    fn get(&self, id: usize) -> &SimFile {
        &self.files[id]
    }

    /// A path unique to `id` that keeps the file's name, for the manifest.
    fn path(&self, id: usize) -> String {
        let file = &self.files[id];
        format!("/{id}/{}.{}", file.stem, file.ext)
    }

    fn mark_removed(&mut self, id: usize) {
        if let Some(file) = self.files.get_mut(id) {
            file.removed = true;
        }
    }

    fn summarize(&self, removed_flag: bool) -> Vec<FileBucketSummary> {
        let mut counts: BTreeMap<(FileKind, String), usize> = BTreeMap::new();
        for file in &self.files {
            if !file.external && file.removed == removed_flag {
                *counts.entry((file.kind, file.ext.clone())).or_insert(0) += 1;
            }
        }
        counts
            .into_iter()
            .map(|((kind, format), count)| FileBucketSummary {
                kind,
                format,
                count,
            })
            .collect()
    }
}

#[derive(Default)]
struct StepAccumulator {
    run_count: usize,
    skip_count: usize,
    skips: BTreeMap<(SkipReason, Option<String>), usize>,
    destination: Option<String>,
    removes_local: bool,
    uncertain: bool,
}

impl StepAccumulator {
    fn record_skip(&mut self, reason: SkipReason, detail: Option<String>, count: usize) {
        if count == 0 {
            return;
        }
        self.skip_count += count;
        *self.skips.entry((reason, detail)).or_insert(0) += count;
    }

    fn finish(self, step: &ResolvedPreviewStep) -> StepPreview {
        let skips = self
            .skips
            .into_iter()
            .map(|((reason, detail), count)| StepSkipSummary {
                reason,
                detail,
                count,
            })
            .collect();
        StepPreview {
            id: step.id.clone(),
            processor: step.processor.clone(),
            preset_name: step.preset_name.clone(),
            run_count: self.run_count,
            skip_count: self.skip_count,
            skips,
            destination: self.destination,
            removes_local: self.removes_local,
            uncertain: self.uncertain,
        }
    }
}

fn stem_of(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned())
}

fn config_bool(config: &serde_json::Value, key: &str) -> Option<bool> {
    config.get(key).and_then(serde_json::Value::as_bool)
}

fn config_str<'a>(config: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    config
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

const METADATA_SUPPORTED_EXTENSIONS: &[&str] = &[
    "mp4", "m4a", "m4v", "mkv", "webm", "mov", "flv", "avi", "mp3", "ogg", "opus", "flac",
];

fn canonical_processor(name: &str) -> &str {
    match name {
        "transcode" | "convert" => "remux",
        "upload" => "rclone",
        "concat" | "join" => "merge",
        "danmu_to_ass" | "danmu" => "danmaku_factory",
        "burn_ass" | "burn_subtitles" => "ass_burnin",
        "extract_audio" => "audio_extract",
        "embed_metadata" => "metadata",
        "copy" | "move" => "copy_move",
        "compress" | "archive" | "zip" => "compression",
        "cleanup" => "delete",
        other => other,
    }
}

fn normalized_stem(stem: &str) -> String {
    let lower = stem.to_ascii_lowercase();
    lower.strip_suffix("_danmaku").unwrap_or(&lower).to_owned()
}

/// Elide inline rclone connection-string credentials (`remote,token=...:path` -> `remote,…:path`).
fn redact_rclone_destination(destination: &str) -> String {
    let backend_prefix = usize::from(destination.starts_with(':'));
    let Some(delim_rel) = destination[backend_prefix..].find([',', ':']) else {
        return destination.to_owned();
    };
    let name_end = backend_prefix + delim_rel;
    let name = &destination[backend_prefix..name_end];
    if name.is_empty()
        || name.contains(['/', '\\'])
        || (cfg!(windows) && backend_prefix == 0 && name.len() == 1)
    {
        return destination.to_owned();
    }
    // Plain `remote:path` without connection-string parameters needs no redaction.
    if destination.as_bytes()[name_end] != b',' {
        return destination.to_owned();
    }
    let bytes = destination.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = name_end;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => {
                if bytes.get(i + 1) == Some(&q) {
                    i += 2;
                    continue;
                }
                quote = None;
            }
            Some(_) => {}
            None if b == b':' => {
                let prefix = &destination[..name_end];
                let path = &destination[i + 1..];
                return format!("{prefix},…:{path}");
            }
            None if (b == b'"' || b == b'\'')
                && matches!(bytes.get(i.saturating_sub(1)), Some(b'=')) =>
            {
                quote = Some(b);
            }
            None => {}
        }
        i += 1;
    }
    destination.to_owned()
}

fn expand_destination(template: &str, ctx: &PreviewContext) -> String {
    expand_placeholders_at(
        template,
        &ctx.streamer_id,
        &ctx.session_id,
        ctx.streamer_name.as_deref(),
        ctx.session_title.as_deref(),
        ctx.platform.as_deref(),
        ctx.session_start_ms,
    )
}

/// The folder or remote path a step sends files to, as configured.
pub(super) fn destination_template(processor: &str, config: &serde_json::Value) -> Option<String> {
    match canonical_processor(processor) {
        "rclone" => {
            if let Some(root) = config_str(config, "destination_root") {
                Some(root.to_owned())
            } else {
                let remote = config_str(config, "remote");
                let path = config_str(config, "remote_path");
                match (remote, path) {
                    (Some(r), Some(p)) => Some(format!("{r}{p}")),
                    (Some(r), None) => Some(r.to_owned()),
                    (None, Some(p)) => Some(p.to_owned()),
                    (None, None) => None,
                }
            }
        }
        "rship" | "baidupcs" | "aliyunpan" | "clouddrive2" => {
            config_str(config, "destination_root").map(str::to_owned)
        }
        "copy_move" | "strm" => config_str(config, "destination").map(str::to_owned),
        _ => None,
    }
}

fn step_destination(
    processor: &str,
    config: &serde_json::Value,
    ctx: &PreviewContext,
) -> Option<String> {
    let raw = destination_template(processor, config)?;
    let expanded = expand_destination(&raw, ctx);
    Some(if canonical_processor(processor) == "rclone" {
        redact_rclone_destination(&expanded)
    } else {
        expanded
    })
}

fn step_removes_local(processor: &str, config: &serde_json::Value) -> bool {
    match canonical_processor(processor) {
        "delete" => true,
        "copy_move" | "rclone" | "rship" => {
            config_str(config, "operation").is_some_and(|op| op.eq_ignore_ascii_case("move"))
        }
        "baidupcs" | "aliyunpan" | "clouddrive2" => {
            config_bool(config, "remove_source_after_upload") == Some(true)
        }
        "remux" | "merge" | "metadata" => {
            config_bool(config, "remove_input_on_success") == Some(true)
        }
        "danmaku_factory" => config_bool(config, "delete_source_xml_on_success") == Some(true),
        "ass_burnin" => {
            config_bool(config, "delete_source_videos_on_success") == Some(true)
                || config_bool(config, "delete_source_ass_on_success") == Some(true)
        }
        _ => false,
    }
}

/// For a netdisk uploader, whether it uploads a file again that the remote
/// already holds; `None` for every other processor.
fn netdisk_replaces_files(processor: &str, config: &serde_json::Value) -> Option<bool> {
    let policy = config_str(config, "policy");
    match canonical_processor(processor) {
        "baidupcs" => Some(policy == Some("overwrite")),
        "aliyunpan" => Some(matches!(policy, Some("overwrite" | "auto_rename"))),
        // It skips a file of the same name and size under every policy.
        "clouddrive2" => Some(false),
        _ => None,
    }
}

fn topo_order(steps: &[ResolvedPreviewStep]) -> Vec<usize> {
    let index: HashMap<&str, usize> = steps
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id.as_str(), i))
        .collect();
    let mut in_degree: Vec<usize> = vec![0; steps.len()];
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); steps.len()];
    for (i, step) in steps.iter().enumerate() {
        for dep in &step.depends_on {
            if let Some(&p) = index.get(dep.as_str()) {
                dependents[p].push(i);
                in_degree[i] += 1;
            }
        }
    }
    let mut order: Vec<usize> = (0..steps.len()).filter(|&i| in_degree[i] == 0).collect();
    let mut head = 0;
    while head < order.len() {
        let node = order[head];
        head += 1;
        for &child in &dependents[node] {
            in_degree[child] -= 1;
            if in_degree[child] == 0 {
                order.push(child);
            }
        }
    }
    order
}

impl StagePreview {
    fn empty(stage: Stage, issues: Vec<ValidationIssue>, errors: Vec<String>) -> Self {
        Self {
            stage,
            configured: !errors.is_empty(),
            invocations: 0,
            disabled_reason: None,
            steps: Vec::new(),
            issues,
            errors,
        }
    }
}

/// Simulation state shared across all three lifecycle stages.
struct Simulator<'a> {
    pool: FilePool,
    uploads: BTreeMap<String, usize>,
    /// Files each netdisk destination holds already.
    netdisk_copies: HashSet<(String, usize)>,
    /// Set for the session stage, where it decides which videos `merge` joins.
    manifest: Option<PipelineInputManifest>,
    ctx: &'a PreviewContext,
}

/// Precomputed execution order and lookup tables for one stage's DAG.
struct StagePlan<'a> {
    steps: &'a [ResolvedPreviewStep],
    order: Vec<usize>,
    index: HashMap<&'a str, usize>,
    has_dependents: Vec<bool>,
}

impl<'a> StagePlan<'a> {
    fn new(steps: &'a [ResolvedPreviewStep]) -> Self {
        let order = topo_order(steps);
        let index: HashMap<&str, usize> = steps
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.as_str(), i))
            .collect();
        let mut has_dependents = vec![false; steps.len()];
        for step in steps {
            for dep in &step.depends_on {
                if let Some(&p) = index.get(dep.as_str()) {
                    has_dependents[p] = true;
                }
            }
        }
        Self {
            steps,
            order,
            index,
            has_dependents,
        }
    }
}

impl<'a> Simulator<'a> {
    fn new(ctx: &'a PreviewContext) -> Self {
        Self {
            pool: FilePool::default(),
            uploads: BTreeMap::new(),
            netdisk_copies: HashSet::new(),
            manifest: None,
            ctx,
        }
    }

    fn collect_step_inputs(
        &self,
        step: &ResolvedPreviewStep,
        plan: &StagePlan<'_>,
        root_inputs: &[usize],
        step_outputs: &[Vec<usize>],
    ) -> Vec<usize> {
        let mut received = Vec::new();
        let mut seen = HashSet::new();
        if step.depends_on.is_empty() {
            for &fid in root_inputs {
                if !self.pool.get(fid).removed && seen.insert(fid) {
                    received.push(fid);
                }
            }
        } else {
            for dep in &step.depends_on {
                if let Some(&p) = plan.index.get(dep.as_str()) {
                    for &fid in &step_outputs[p] {
                        if !self.pool.get(fid).removed && seen.insert(fid) {
                            received.push(fid);
                        }
                    }
                }
            }
        }
        received
    }

    /// Simulate one DAG invocation over `root_inputs`, returning the DAG's deduplicated
    /// live leaf outputs (matching `DagScheduler::collect_leaf_outputs`).
    fn run_invocation(
        &mut self,
        plan: &StagePlan<'_>,
        root_inputs: &[usize],
        accumulators: &mut [StepAccumulator],
    ) -> Vec<usize> {
        let mut step_outputs: Vec<Vec<usize>> = vec![Vec::new(); plan.steps.len()];

        for &i in &plan.order {
            let step = &plan.steps[i];
            let acc = &mut accumulators[i];
            let proc_name = canonical_processor(&step.processor);
            let contract = step.info.contract;
            let effective = lint::effective_produces(&step.processor, &step.config, &contract);

            let received = self.collect_step_inputs(step, plan, root_inputs, &step_outputs);

            // Opaque custom commands (`execute`) still run with empty inputs after `delete` or move.
            if !contract.checked {
                acc.uncertain = true;
                acc.run_count += received.len().max(1);
                step_outputs[i] = received;
                continue;
            }

            if received.is_empty() {
                acc.record_skip(SkipReason::NoInputs, None, 1);
                continue;
            }

            let (accepted, unaccepted): (Vec<usize>, Vec<usize>) = received
                .iter()
                .copied()
                .partition(|&fid| contract.accepts_kind(self.pool.get(fid).kind));

            // Suppress sibling WrongKind skips on multi-file bundles (`passthrough_inputs`,
            // or `merge` when at least one video is present), matching processor reporting.
            let suppress_sibling_skips =
                (effective.passes_inputs || proc_name == "merge") && !accepted.is_empty();
            // `strm` copies these kinds beside its link files when asked to.
            let copies_companions =
                proc_name == "strm" && config_bool(&step.config, "copy_companions") == Some(true);
            if !suppress_sibling_skips {
                for &fid in &unaccepted {
                    let kind = self.pool.get(fid).kind;
                    if copies_companions
                        && matches!(kind, FileKind::Image | FileKind::Chat | FileKind::Subtitle)
                    {
                        acc.run_count += 1;
                        continue;
                    }
                    let reason = if matches!(proc_name, "thumbnail" | "audio_extract")
                        && kind == FileKind::Image
                    {
                        SkipReason::AlreadyImage
                    } else {
                        SkipReason::WrongKind
                    };
                    let detail =
                        (reason == SkipReason::WrongKind).then(|| kind.as_str().to_owned());
                    acc.record_skip(reason, detail, 1);
                }
            }

            if proc_name == "ass_burnin" {
                step_outputs[i] =
                    self.apply_ass_burnin(step, &received, &accepted, effective.passes_inputs, acc);
                continue;
            }

            let mut produced =
                self.apply_processor(proc_name, step, &accepted, effective.produces, acc);

            let passes_skipped = effective.passes_on_skipped
                && !(proc_name == "merge"
                    && config_bool(&step.config, "passthrough_non_video") == Some(false));
            if passes_skipped {
                for &fid in &unaccepted {
                    if !self.pool.get(fid).removed && !produced.contains(&fid) {
                        produced.push(fid);
                    }
                }
            }
            if effective.passes_inputs {
                for &fid in &received {
                    if !self.pool.get(fid).removed && !produced.contains(&fid) {
                        produced.push(fid);
                    }
                }
            }

            step_outputs[i] = produced;
        }

        let mut leaf_outputs = Vec::new();
        let mut seen_leaf = HashSet::new();
        for &i in &plan.order {
            if plan.has_dependents[i] {
                continue;
            }
            for &fid in &step_outputs[i] {
                if !self.pool.get(fid).removed && seen_leaf.insert(fid) {
                    leaf_outputs.push(fid);
                }
            }
        }
        leaf_outputs
    }

    fn apply_processor(
        &mut self,
        proc_name: &str,
        step: &ResolvedPreviewStep,
        accepted: &[usize],
        produces: Produces,
        acc: &mut StepAccumulator,
    ) -> Vec<usize> {
        let mut produced = Vec::new();
        match proc_name {
            "remux" => {
                let out_ext = config_str(&step.config, "format")
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_else(|| "mp4".to_owned());
                let remove_input =
                    config_bool(&step.config, "remove_input_on_success") == Some(true);
                for &fid in accepted {
                    acc.run_count += 1;
                    let src = self.pool.get(fid).clone();
                    let out_kind = if src.kind == FileKind::Audio {
                        FileKind::Audio
                    } else {
                        FileKind::Video
                    };
                    produced.push(self.pool.insert(src.stem, out_kind, out_ext.clone()));
                    if remove_input {
                        self.pool.mark_removed(fid);
                    }
                }
            }
            "merge" => {
                let video_ids = self.joined_videos(accepted);
                if video_ids.len() == 1 {
                    acc.record_skip(SkipReason::SingleInput, None, 1);
                    produced.push(video_ids[0]);
                } else if video_ids.len() > 1 {
                    acc.run_count += video_ids.len();
                    let first_ext = self.pool.get(video_ids[0]).ext.clone();
                    let out_ext = config_str(&step.config, "format")
                        .map(str::to_ascii_lowercase)
                        .unwrap_or_else(|| {
                            if first_ext.is_empty() {
                                "mp4".to_owned()
                            } else {
                                first_ext
                            }
                        });
                    produced.push(self.pool.insert("merged", FileKind::Video, out_ext));
                    if config_bool(&step.config, "remove_input_on_success") == Some(true) {
                        for &fid in &video_ids {
                            self.pool.mark_removed(fid);
                        }
                    }
                }
            }
            "thumbnail" => {
                for &fid in accepted {
                    acc.run_count += 1;
                    let stem = self.pool.get(fid).stem.clone();
                    produced.push(self.pool.insert(stem, FileKind::Image, "jpg"));
                }
            }
            "audio_extract" => {
                let out_ext = match config_str(&step.config, "format")
                    .map(str::to_ascii_lowercase)
                    .as_deref()
                {
                    Some("aac") => "m4a".to_owned(),
                    Some(other) => other.to_owned(),
                    None => "mka".to_owned(),
                };
                for &fid in accepted {
                    acc.run_count += 1;
                    let stem = self.pool.get(fid).stem.clone();
                    produced.push(self.pool.insert(stem, FileKind::Audio, out_ext.clone()));
                }
            }
            "danmaku_factory" => {
                let delete_xml =
                    config_bool(&step.config, "delete_source_xml_on_success") == Some(true);
                for &fid in accepted {
                    acc.run_count += 1;
                    let stem = self.pool.get(fid).stem.clone();
                    produced.push(self.pool.insert(stem, FileKind::Subtitle, "ass"));
                    if delete_xml {
                        self.pool.mark_removed(fid);
                    }
                }
            }
            "compression" if !accepted.is_empty() => {
                let out_ext = match config_str(&step.config, "format")
                    .map(str::to_ascii_lowercase)
                    .as_deref()
                {
                    Some("targz") => "tar.gz".to_owned(),
                    Some(other) => other.to_owned(),
                    None => "zip".to_owned(),
                };
                acc.run_count += accepted.len();
                produced.push(self.pool.insert("archive", FileKind::Archive, out_ext));
            }
            "metadata" => {
                let remove_input =
                    config_bool(&step.config, "remove_input_on_success") == Some(true);
                for &fid in accepted {
                    let src = self.pool.get(fid).clone();
                    if !METADATA_SUPPORTED_EXTENSIONS.contains(&src.ext.as_str()) {
                        acc.record_skip(SkipReason::UnsupportedFormat, Some(src.ext), 1);
                        produced.push(fid);
                        continue;
                    }
                    acc.run_count += 1;
                    produced.push(self.pool.insert(
                        format!("{}_meta", src.stem),
                        src.kind,
                        src.ext,
                    ));
                    if remove_input {
                        self.pool.mark_removed(fid);
                    }
                }
            }
            "rclone" | "rship" | "baidupcs" | "aliyunpan" | "clouddrive2"
                if !accepted.is_empty() =>
            {
                let dest = step_destination(proc_name, &step.config, self.ctx)
                    .unwrap_or_else(|| proc_name.to_owned());
                let mut sent = accepted.to_vec();
                if let Some(replaces) = netdisk_replaces_files(proc_name, &step.config) {
                    // The remote skips a file it already holds, and the source of
                    // a skipped file is never removed.
                    sent.retain(|&fid| {
                        let new = self.netdisk_copies.insert((dest.clone(), fid));
                        if !new && !replaces {
                            acc.record_skip(SkipReason::UnchangedOnRemote, None, 1);
                            produced.push(fid);
                        }
                        new || replaces
                    });
                }
                acc.run_count += sent.len();
                *self.uploads.entry(dest.clone()).or_insert(0) += sent.len();
                acc.destination = Some(dest);
                if step_removes_local(proc_name, &step.config) {
                    for &fid in &sent {
                        self.pool.mark_removed(fid);
                    }
                } else {
                    produced.extend(sent);
                }
            }
            "copy_move" if !accepted.is_empty() => {
                acc.run_count += accepted.len();
                if let Some(dest) = step_destination(proc_name, &step.config, self.ctx) {
                    *self.uploads.entry(dest.clone()).or_insert(0) += accepted.len();
                    acc.destination = Some(dest);
                }
                let is_move = step_removes_local(proc_name, &step.config);
                for &fid in accepted {
                    let src = self.pool.get(fid).clone();
                    if is_move {
                        self.pool.mark_removed(fid);
                    }
                    // Output a distinct external file entry for the destination path so downstream
                    // steps operate on the copied/moved file without double-counting recording files.
                    produced.push(self.pool.insert_external(src.stem, src.kind, src.ext));
                }
            }
            "delete" => {
                let keeps_paired =
                    config_bool(&step.config, "include_paired_outputs") != Some(true);
                let paired: HashSet<&str> = self
                    .manifest
                    .iter()
                    .filter(|_| keeps_paired)
                    .flat_map(PipelineInputManifest::paired_inputs)
                    .collect();
                for &fid in accepted {
                    if paired.contains(self.pool.path(fid).as_str()) {
                        acc.record_skip(SkipReason::KeptPairedOutput, None, 1);
                    } else {
                        acc.run_count += 1;
                        self.pool.mark_removed(fid);
                    }
                }
            }
            _ if !accepted.is_empty() => {
                acc.run_count += accepted.len();
                if produces != Produces::Nothing {
                    produced.extend_from_slice(accepted);
                }
            }
            _ => {}
        }
        produced
    }

    /// The videos of `accepted` a merge joins, in order.
    fn joined_videos(&self, accepted: &[usize]) -> Vec<usize> {
        let videos: Vec<usize> = accepted
            .iter()
            .copied()
            .filter(|&fid| self.pool.get(fid).kind == FileKind::Video)
            .collect();
        let Some(manifest) = &self.manifest else {
            return videos;
        };
        let ids: HashMap<String, usize> = videos
            .iter()
            .map(|&fid| (self.pool.path(fid), fid))
            .collect();
        manifest
            .merge_parts(
                videos.iter().map(|&fid| self.pool.path(fid)).collect(),
                PartVideo::Paired,
            )
            .joined
            .iter()
            .filter_map(|path| ids.get(path).copied())
            .collect()
    }

    /// The outputs in `outputs` that still exist.
    fn live(&self, outputs: Option<&Vec<usize>>) -> Vec<usize> {
        outputs
            .into_iter()
            .flatten()
            .copied()
            .filter(|&fid| !self.pool.get(fid).removed)
            .collect()
    }

    fn apply_ass_burnin(
        &mut self,
        step: &ResolvedPreviewStep,
        received: &[usize],
        accepted: &[usize],
        passes_inputs: bool,
        acc: &mut StepAccumulator,
    ) -> Vec<usize> {
        let subtitles: Vec<usize> = received
            .iter()
            .copied()
            .filter(|&fid| self.pool.get(fid).kind == FileKind::Subtitle)
            .collect();
        let mut used_subs = HashSet::new();
        let configured_ext =
            config_str(&step.config, "output_extension").map(str::to_ascii_lowercase);
        let delete_videos =
            config_bool(&step.config, "delete_source_videos_on_success") == Some(true);
        let delete_ass = config_bool(&step.config, "delete_source_ass_on_success") == Some(true);
        let exclude_ass = config_bool(&step.config, "exclude_ass_from_passthrough") == Some(true);

        let mut produced = Vec::new();
        for &fid in accepted {
            let src = self.pool.get(fid).clone();
            let norm_stem = normalized_stem(&src.stem);
            let matched = subtitles
                .iter()
                .copied()
                .find(|&sid| {
                    !used_subs.contains(&sid)
                        && normalized_stem(&self.pool.get(sid).stem) == norm_stem
                })
                .or_else(|| {
                    subtitles
                        .iter()
                        .copied()
                        .find(|&sid| !used_subs.contains(&sid))
                });
            if let Some(sid) = matched {
                used_subs.insert(sid);
                acc.run_count += 1;
                let out_ext = configured_ext.clone().unwrap_or_else(|| {
                    if src.ext.is_empty() {
                        "mp4".to_owned()
                    } else {
                        src.ext.clone()
                    }
                });
                produced.push(self.pool.insert(
                    format!("{}_burnin", src.stem),
                    FileKind::Video,
                    out_ext,
                ));
                if delete_videos {
                    self.pool.mark_removed(fid);
                }
                if delete_ass {
                    self.pool.mark_removed(sid);
                }
            } else {
                acc.record_skip(SkipReason::NoMatchingSubtitle, None, 1);
                produced.push(fid);
            }
        }

        if passes_inputs {
            for &fid in received {
                if self.pool.get(fid).removed {
                    continue;
                }
                if exclude_ass && self.pool.get(fid).kind == FileKind::Subtitle {
                    continue;
                }
                if !produced.contains(&fid) {
                    produced.push(fid);
                }
            }
        }
        produced
    }
}

type ResolvedStageTuple = (
    Stage,
    Option<Vec<ResolvedPreviewStep>>,
    Vec<ValidationIssue>,
    Vec<String>,
);

/// Pure, synchronous dry-run simulator operating on pre-resolved stage DAGs.
pub(crate) fn simulate_resolved(
    resolved_stages: [ResolvedStageTuple; 3],
    session: &PreviewSessionFiles,
    ctx: &PreviewContext,
    missing_tools: Vec<Tool>,
) -> PipelinePreview {
    let mut sim = Simulator::new(ctx);

    let mut video_ids_by_path: HashMap<String, usize> = HashMap::new();
    let mut chat_ids_by_path: HashMap<String, usize> = HashMap::new();
    let mut video_root_ids: Vec<usize> = Vec::new();
    let mut segment_roots: Vec<usize> = Vec::new();
    let mut final_outputs_by_root: HashMap<usize, Vec<usize>> = HashMap::new();

    for video in &session.videos {
        let id = sim
            .pool
            .insert(stem_of(&video.path), video.kind, video.ext.clone());
        video_ids_by_path.insert(video.path.clone(), id);
        video_root_ids.push(id);
        segment_roots.push(id);
        final_outputs_by_root.insert(id, vec![id]);
    }
    for chat in &session.chats {
        let id = sim
            .pool
            .insert(stem_of(&chat.path), chat.kind, chat.ext.clone());
        chat_ids_by_path.insert(chat.path.clone(), id);
        segment_roots.push(id);
        final_outputs_by_root.insert(id, vec![id]);
    }
    for audio in &session.audios {
        let id = sim
            .pool
            .insert(stem_of(&audio.path), audio.kind, audio.ext.clone());
        segment_roots.push(id);
        final_outputs_by_root.insert(id, vec![id]);
    }

    let mut paired_root_ids: Vec<(usize, usize)> = Vec::new();
    for (video, chat) in &session.pairs {
        let vid = *video_ids_by_path
            .entry(video.path.clone())
            .or_insert_with(|| {
                let id = sim
                    .pool
                    .insert(stem_of(&video.path), video.kind, video.ext.clone());
                video_root_ids.push(id);
                final_outputs_by_root.insert(id, vec![id]);
                id
            });
        let cid = *chat_ids_by_path
            .entry(chat.path.clone())
            .or_insert_with(|| {
                let id = sim
                    .pool
                    .insert(stem_of(&chat.path), chat.kind, chat.ext.clone());
                final_outputs_by_root.insert(id, vec![id]);
                id
            });
        paired_root_ids.push((vid, cid));
    }

    let mut stage_previews = Vec::with_capacity(3);
    let mut has_uncertain_steps = false;
    // Whether any video side reached the end of Stage 1 with outputs. Stage 3 never starts without
    // one, whatever Stage 2 does afterwards (matching `SessionPipelineState::has_video_output`).
    let mut has_video_output = true;
    let mut paired_outputs_by_video: HashMap<usize, Vec<usize>> = HashMap::new();

    for (stage, maybe_steps, issues, errors) in resolved_stages {
        let Some(steps) = maybe_steps.filter(|s| !s.is_empty()) else {
            stage_previews.push(StagePreview::empty(stage, issues, errors));
            continue;
        };

        let plan = StagePlan::new(&steps);
        let mut accumulators: Vec<StepAccumulator> = steps
            .iter()
            .map(|s| StepAccumulator {
                destination: step_destination(&s.processor, &s.config, ctx),
                removes_local: step_removes_local(&s.processor, &s.config),
                uncertain: !s.info.contract.checked,
                ..Default::default()
            })
            .collect();

        if stage == Stage::Paired {
            let disabled = if ctx.danmu_unsupported {
                Some(StageDisabledReason::PlatformUnsupported)
            } else if !ctx.record_danmu {
                Some(StageDisabledReason::RecordDanmuOff)
            } else if paired_root_ids.is_empty() {
                Some(StageDisabledReason::NoChatFiles)
            } else {
                None
            };
            if let Some(reason) = disabled {
                let idle_steps = plan
                    .order
                    .iter()
                    .map(|&i| std::mem::take(&mut accumulators[i]).finish(&steps[i]))
                    .collect();
                stage_previews.push(StagePreview {
                    stage,
                    configured: true,
                    invocations: 0,
                    disabled_reason: Some(reason),
                    steps: idle_steps,
                    issues,
                    errors,
                });
                continue;
            }
        }

        let invocations = match stage {
            Stage::Segment => {
                // Record Stage 1's leaf outputs per root file, matching `PipelineCoordinator`.
                for &fid in &segment_roots {
                    let leaf_outputs = sim.run_invocation(&plan, &[fid], &mut accumulators);
                    final_outputs_by_root.insert(fid, leaf_outputs);
                }
                has_video_output = video_root_ids.is_empty()
                    || video_root_ids
                        .iter()
                        .any(|vid| !sim.live(final_outputs_by_root.get(vid)).is_empty());
                segment_roots.len()
            }
            Stage::Paired => {
                // Stage 2 triggers only for pairs whose video AND chat sides both still have
                // live leaf outputs from Stage 1 (matching `SessionState::try_trigger_paired`).
                let mut count = 0;
                for &(vid, cid) in &paired_root_ids {
                    let v_outs = sim.live(final_outputs_by_root.get(&vid));
                    let c_outs = sim.live(final_outputs_by_root.get(&cid));
                    if v_outs.is_empty() || c_outs.is_empty() {
                        continue;
                    }
                    let mut pair_inputs = Vec::with_capacity(v_outs.len() + c_outs.len());
                    let mut seen = HashSet::new();
                    for id in v_outs.into_iter().chain(c_outs) {
                        if seen.insert(id) {
                            pair_inputs.push(id);
                        }
                    }
                    let leaf_outputs = sim.run_invocation(&plan, &pair_inputs, &mut accumulators);
                    paired_outputs_by_video.insert(vid, leaf_outputs);
                    count += 1;
                }
                count
            }
            Stage::Session => {
                // Stage 3 receives what Stages 1 and 2 left of every part (matching
                // `SessionOutputs` and `settle_paired_segments`).
                let mut batch = Vec::new();
                let mut seen = HashSet::new();
                if has_video_output {
                    for root_id in &segment_roots {
                        for id in sim.live(final_outputs_by_root.get(root_id)) {
                            if seen.insert(id) {
                                batch.push(id);
                            }
                        }
                    }
                    let mut segments = Vec::with_capacity(video_root_ids.len());
                    for (vid, index) in video_root_ids.iter().zip(0..) {
                        let own = sim.live(final_outputs_by_root.get(vid));
                        let mut made = sim.live(paired_outputs_by_video.get(vid));
                        made.retain(|&id| {
                            let file = sim.pool.get(id);
                            let copies_a_live_file = file.external
                                && batch.iter().any(|&other| {
                                    let other = sim.pool.get(other);
                                    other.stem == file.stem && other.ext == file.ext
                                });
                            !copies_a_live_file && seen.insert(id)
                        });
                        segments.push(ManifestSegment {
                            segment_index: index,
                            video: own.iter().map(|&id| sim.pool.path(id)).collect(),
                            danmu: Vec::new(),
                            paired: made.iter().map(|&id| sim.pool.path(id)).collect(),
                        });
                        batch.extend(made);
                    }
                    sim.manifest = Some(PipelineInputManifest::new(
                        ctx.session_id.as_str(),
                        ctx.streamer_id.as_str(),
                        ManifestScope::Session,
                        segments,
                    ));
                }
                if batch.is_empty() {
                    0
                } else {
                    sim.run_invocation(&plan, &batch, &mut accumulators);
                    1
                }
            }
        };

        let mut finished_steps = Vec::with_capacity(plan.order.len());
        for i in plan.order {
            let acc = std::mem::take(&mut accumulators[i]);
            if acc.uncertain {
                has_uncertain_steps = true;
            }
            finished_steps.push(acc.finish(&steps[i]));
        }

        stage_previews.push(StagePreview {
            stage,
            configured: true,
            invocations,
            disabled_reason: None,
            steps: finished_steps,
            issues,
            errors,
        });
    }

    PipelinePreview {
        stages: stage_previews,
        kept_local: sim.pool.summarize(false),
        uploaded: sim
            .uploads
            .into_iter()
            .map(|(destination, count)| UploadPreviewSummary { destination, count })
            .collect(),
        removed_local: sim.pool.summarize(true),
        missing_tools,
        has_uncertain_steps,
    }
}

impl PipelineManager {
    async fn resolve_stage_for_preview(
        &self,
        stage: Stage,
        maybe_dag: Option<DagPipelineDefinition>,
        missing_tools: &mut Vec<Tool>,
    ) -> ResolvedStageTuple {
        let Some(dag) = maybe_dag.filter(|d| !d.steps.is_empty()) else {
            return (stage, None, Vec::new(), Vec::new());
        };

        let analysis = match self.analyze_dag_definition(dag.clone(), Some(stage)).await {
            Ok(a) => a,
            Err(error) => {
                return (stage, None, Vec::new(), vec![error.to_string()]);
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
            return (stage, None, analysis.issues, analysis.errors);
        }

        let expanded = match self.expand_workflows_in_dag(dag).await {
            Ok(expanded) => expanded,
            Err(error) => {
                return (stage, None, analysis.issues, vec![error.to_string()]);
            }
        };

        let mut resolved_steps = Vec::with_capacity(expanded.steps.len());
        let mut resolve_errors = Vec::new();
        for step in expanded.steps {
            let preset_name = match &step.step {
                PipelineStep::Preset { name } | PipelineStep::Workflow { name } => {
                    Some(name.clone())
                }
                PipelineStep::Inline { .. } => None,
            };
            match self.resolve_dag_step(&step.step).await {
                Ok(PipelineStep::Inline { processor, config }) => {
                    if let Some(info) = self.step_processor(&processor) {
                        resolved_steps.push(ResolvedPreviewStep {
                            id: step.id,
                            processor,
                            preset_name,
                            config,
                            depends_on: step.depends_on,
                            info,
                        });
                    } else {
                        resolve_errors.push(format!("Unknown processor '{processor}'"));
                    }
                }
                Ok(_) => {
                    resolve_errors.push(format!("Step '{}' did not resolve to an action", step.id));
                }
                Err(error) => resolve_errors.push(error.to_string()),
            }
        }

        if !resolve_errors.is_empty() {
            (stage, None, analysis.issues, resolve_errors)
        } else {
            (stage, Some(resolved_steps), analysis.issues, Vec::new())
        }
    }

    /// Dry-run three-stage pipelines against real recorded files from a past session.
    ///
    /// Resolves embedded workflows, job presets, processor contracts, destination
    /// placeholders, and server tool availability without creating any jobs or
    /// touching files on disk.
    pub async fn preview_pipelines(
        &self,
        stages: PreviewStagesInput,
        session: &PreviewSessionFiles,
        ctx: &PreviewContext,
    ) -> PipelinePreview {
        let mut missing_tools: Vec<Tool> = Vec::new();
        let s1 = self
            .resolve_stage_for_preview(Stage::Segment, stages.segment, &mut missing_tools)
            .await;
        let s2 = self
            .resolve_stage_for_preview(Stage::Paired, stages.paired, &mut missing_tools)
            .await;
        let s3 = self
            .resolve_stage_for_preview(Stage::Session, stages.session, &mut missing_tools)
            .await;
        simulate_resolved([s1, s2, s3], session, ctx, missing_tools)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use srec_core::domain::processor::{Needs, ProcessorContract};

    const REMUX: StepProcessor = StepProcessor {
        contract: ProcessorContract {
            accepts: &[FileKind::Video, FileKind::Audio],
            needs: Needs::Single,
            produces: Produces::SameKind,
            passes_on_skipped: true,
            tools: &[Tool::Ffmpeg],
            checked: true,
        },
        uploads: false,
    };
    const THUMBNAIL: StepProcessor = StepProcessor {
        contract: ProcessorContract {
            accepts: &[FileKind::Video],
            needs: Needs::Single,
            produces: Produces::Kinds(&[FileKind::Image]),
            passes_on_skipped: true,
            tools: &[Tool::Ffmpeg],
            checked: true,
        },
        uploads: false,
    };
    const DANMU: StepProcessor = StepProcessor {
        contract: ProcessorContract {
            accepts: &[FileKind::Chat],
            needs: Needs::Single,
            produces: Produces::Kinds(&[FileKind::Subtitle]),
            passes_on_skipped: false,
            tools: &[Tool::DanmakuFactory],
            checked: true,
        },
        uploads: false,
    };
    const BURN: StepProcessor = StepProcessor {
        contract: ProcessorContract {
            accepts: &[FileKind::Video],
            needs: Needs::VideoWithChat,
            produces: Produces::SameKind,
            passes_on_skipped: false,
            tools: &[Tool::Ffmpeg],
            checked: true,
        },
        uploads: false,
    };
    const MERGE: StepProcessor = StepProcessor {
        contract: ProcessorContract {
            accepts: &[FileKind::Video],
            needs: Needs::AllParts,
            produces: Produces::SameKind,
            passes_on_skipped: true,
            tools: &[Tool::Ffmpeg],
            checked: true,
        },
        uploads: false,
    };
    const RCLONE: StepProcessor = StepProcessor {
        contract: ProcessorContract {
            accepts: &[],
            needs: Needs::Single,
            produces: Produces::Passthrough,
            passes_on_skipped: false,
            tools: &[Tool::Rclone],
            checked: true,
        },
        uploads: true,
    };
    const DELETE: StepProcessor = StepProcessor {
        contract: ProcessorContract {
            accepts: &[],
            needs: Needs::Single,
            produces: Produces::Nothing,
            passes_on_skipped: false,
            tools: &[],
            checked: true,
        },
        uploads: false,
    };

    fn sample_session(n: usize) -> PreviewSessionFiles {
        let mut videos = Vec::new();
        let mut chats = Vec::new();
        let mut pairs = Vec::new();
        for i in 0..n {
            let v = PreviewFile::from_path(format!("/rec/part_{i}.flv"));
            let c = PreviewFile::from_path(format!("/rec/part_{i}.xml"));
            pairs.push((v.clone(), c.clone()));
            videos.push(v);
            chats.push(c);
        }
        PreviewSessionFiles {
            videos,
            chats,
            audios: Vec::new(),
            pairs,
        }
    }

    fn sample_ctx(record_danmu: bool) -> PreviewContext {
        PreviewContext {
            streamer_id: "s-1".to_owned(),
            session_id: "sess-1".to_owned(),
            streamer_name: Some("StreamerA".to_owned()),
            session_title: Some("Evening Stream".to_owned()),
            platform: Some("bilibili".to_owned()),
            session_start_ms: Some(1_764_277_440_000), // 2025-11-27T21:04:00Z
            record_danmu,
            danmu_unsupported: false,
        }
    }

    #[test]
    fn a_netdisk_upload_keeps_files_that_an_earlier_one_sent_there() {
        let upload =
            |id: &str, config: serde_json::Value, depends_on: &[&str]| ResolvedPreviewStep {
                id: id.to_owned(),
                processor: "baidupcs".to_owned(),
                preset_name: None,
                config,
                depends_on: depends_on.iter().map(|&dep| dep.to_owned()).collect(),
                info: RCLONE,
            };
        let second_upload = |second: serde_json::Value| {
            let steps = vec![
                upload("first", json!({ "destination_root": "/rec" }), &[]),
                upload("second", second, &["first"]),
            ];
            let result = simulate_resolved(
                [
                    (Stage::Segment, None, vec![], vec![]),
                    (Stage::Paired, None, vec![], vec![]),
                    (Stage::Session, Some(steps), vec![], vec![]),
                ],
                &sample_session(2),
                &sample_ctx(false),
                vec![],
            );
            let removed: usize = result.removed_local.iter().map(|files| files.count).sum();
            (result.stages[2].steps[1].skip_count, removed)
        };

        assert_eq!(
            second_upload(
                json!({ "destination_root": "/rec", "remove_source_after_upload": true })
            ),
            (4, 0)
        );
        assert_eq!(
            second_upload(json!({
                "destination_root": "/rec",
                "remove_source_after_upload": true,
                "policy": "overwrite",
            })),
            (0, 4)
        );
        assert_eq!(
            second_upload(
                json!({ "destination_root": "/old", "remove_source_after_upload": true })
            ),
            (0, 4)
        );
    }

    #[test]
    fn simulates_three_stage_remux_burn_upload_and_delete_accurately() {
        let seg_steps = vec![
            ResolvedPreviewStep {
                id: "remux".to_owned(),
                processor: "remux".to_owned(),
                preset_name: Some("remux".to_owned()),
                config: json!({ "format": "mp4", "remove_input_on_success": true }),
                depends_on: vec![],
                info: REMUX,
            },
            ResolvedPreviewStep {
                id: "thumb".to_owned(),
                processor: "thumbnail".to_owned(),
                preset_name: Some("thumbnail".to_owned()),
                config: json!({}),
                depends_on: vec!["remux".to_owned()],
                info: THUMBNAIL,
            },
            ResolvedPreviewStep {
                id: "meta".to_owned(),
                processor: "metadata".to_owned(),
                preset_name: None,
                config: json!({ "remove_input_on_success": true }),
                depends_on: vec!["remux".to_owned()],
                info: StepProcessor {
                    contract: ProcessorContract {
                        accepts: &[FileKind::Video, FileKind::Audio],
                        needs: Needs::Single,
                        produces: Produces::SameKind,
                        passes_on_skipped: true,
                        tools: &[Tool::Ffmpeg],
                        checked: true,
                    },
                    uploads: false,
                },
            },
        ];
        let paired_steps = vec![
            ResolvedPreviewStep {
                id: "danmu".to_owned(),
                processor: "danmaku_factory".to_owned(),
                preset_name: Some("danmu_to_ass".to_owned()),
                config: json!({ "passthrough_inputs": true, "delete_source_xml_on_success": true }),
                depends_on: vec![],
                info: DANMU,
            },
            ResolvedPreviewStep {
                id: "burn".to_owned(),
                processor: "ass_burnin".to_owned(),
                preset_name: Some("ass_burnin".to_owned()),
                config: json!({ "output_extension": "mp4", "delete_source_ass_on_success": true }),
                depends_on: vec!["danmu".to_owned()],
                info: BURN,
            },
        ];
        let session_steps = vec![
            ResolvedPreviewStep {
                id: "upload".to_owned(),
                processor: "rclone".to_owned(),
                preset_name: Some("upload".to_owned()),
                config: json!({ "operation": "copy", "destination_root": "gdrive:/rec/{streamer}/%Y-%m" }),
                depends_on: vec![],
                info: RCLONE,
            },
            ResolvedPreviewStep {
                id: "delete".to_owned(),
                processor: "delete".to_owned(),
                preset_name: Some("delete_source".to_owned()),
                config: json!({}),
                depends_on: vec!["upload".to_owned()],
                info: DELETE,
            },
        ];

        // 3 video parts + 3 chat files.
        // Stage 1: remux_clean deletes .flv -> produces .mp4; meta deletes .mp4 -> produces _meta.mp4;
        // thumb produces .jpg (both meta and thumb are leaves -> Stage 1 leaf outputs per video = [_meta.mp4, .jpg]).
        // Stage 2: receives ([_meta.mp4, .jpg], [.xml]) pairs -> danmu deletes .xml -> burn produces _burnin.mp4 and deletes .ass.
        // Stage 3: receives Stage 1's live leaf outputs (3 _meta.mp4 + 3 .jpg; .xml was deleted by Stage 2) and the
        // 3 _burnin.mp4 from Stage 2, uploads all 9 and deletes the 6 that Stage 2 did not make.
        let result = simulate_resolved(
            [
                (Stage::Segment, Some(seg_steps), vec![], vec![]),
                (Stage::Paired, Some(paired_steps), vec![], vec![]),
                (Stage::Session, Some(session_steps), vec![], vec![]),
            ],
            &sample_session(3),
            &sample_ctx(true),
            vec![],
        );

        // Stage 1: 6 invocations (3 video + 3 chat); remux runs 3 and skips 3 chats.
        assert_eq!(result.stages[0].invocations, 6);
        assert_eq!(result.stages[0].steps[0].run_count, 3);
        assert_eq!(result.stages[0].steps[0].skip_count, 3);
        assert_eq!(
            result.stages[0].steps[0].skips,
            vec![StepSkipSummary {
                reason: SkipReason::WrongKind,
                detail: Some("chat".to_owned()),
                count: 3,
            }]
        );

        // Stage 2: 3 pairs; danmu & burn each run 3 with 0 skips.
        assert_eq!(result.stages[1].invocations, 3);
        assert_eq!(result.stages[1].steps[0].run_count, 3);
        assert_eq!(result.stages[1].steps[1].run_count, 3);
        assert_eq!(result.stages[1].steps[1].skip_count, 0);

        // Stage 3: Stage 1's surviving leaf outputs and Stage 2's burned videos.
        assert_eq!(result.stages[2].invocations, 1);
        assert_eq!(result.stages[2].steps[0].run_count, 9);
        assert_eq!(
            result.stages[2].steps[0].destination.as_deref(),
            Some("gdrive:/rec/StreamerA/2025-11")
        );
        assert_eq!(result.stages[2].steps[1].run_count, 6);
        assert_eq!(
            result.stages[2].steps[1].skips,
            vec![StepSkipSummary {
                reason: SkipReason::KeptPairedOutput,
                detail: None,
                count: 3,
            }]
        );
        assert_eq!(
            result.kept_local,
            vec![FileBucketSummary {
                kind: FileKind::Video,
                format: "mp4".to_owned(),
                count: 3,
            }]
        );
        assert_eq!(
            result.uploaded,
            vec![UploadPreviewSummary {
                destination: "gdrive:/rec/StreamerA/2025-11".to_owned(),
                count: 9,
            }]
        );
    }

    #[test]
    fn the_session_stage_gets_what_the_paired_stage_made_and_merges_each_part_once() {
        let step =
            |id: &str, processor: &str, config, depends_on: &[&str], info| ResolvedPreviewStep {
                id: id.to_owned(),
                processor: processor.to_owned(),
                preset_name: None,
                config,
                depends_on: depends_on.iter().map(|id| (*id).to_owned()).collect(),
                info,
            };
        let paired_steps = vec![
            step("danmu", "danmaku_factory", json!({}), &[], DANMU),
            step(
                "burn",
                "ass_burnin",
                json!({ "passthrough_inputs": false }),
                &["danmu"],
                BURN,
            ),
        ];
        let session_steps = vec![
            step(
                "merge",
                "merge",
                json!({ "remove_input_on_success": true }),
                &[],
                MERGE,
            ),
            step(
                "upload",
                "rclone",
                json!({ "operation": "move", "destination_root": "gdrive:/rec" }),
                &["merge"],
                RCLONE,
            ),
        ];
        // The third part has no chat, so it reaches the merge as recorded.
        let mut session = sample_session(3);
        session.pairs.truncate(2);
        session.chats.truncate(2);

        let result = simulate_resolved(
            [
                (Stage::Segment, None, vec![], vec![]),
                (Stage::Paired, Some(paired_steps), vec![], vec![]),
                (Stage::Session, Some(session_steps), vec![], vec![]),
            ],
            &session,
            &sample_ctx(true),
            vec![],
        );

        assert_eq!(result.stages[1].invocations, 2);
        assert_eq!(result.stages[2].steps[0].run_count, 3);
        // The merged video and both chat files.
        assert_eq!(result.uploaded[0].count, 3);
        let videos = |buckets: &[FileBucketSummary]| -> Vec<(String, usize)> {
            buckets
                .iter()
                .filter(|bucket| bucket.kind == FileKind::Video)
                .map(|bucket| (bucket.format.clone(), bucket.count))
                .collect()
        };
        // The two recordings that were burned were not joined, so they stay.
        assert_eq!(videos(&result.kept_local), [("flv".to_owned(), 2)]);
    }

    #[test]
    fn handles_single_input_merge_copy_move_chaining_execute_after_delete_and_rclone_redaction() {
        const COPY_MOVE: StepProcessor = StepProcessor {
            contract: ProcessorContract {
                accepts: &[],
                needs: Needs::Single,
                produces: Produces::Passthrough,
                passes_on_skipped: false,
                tools: &[],
                checked: true,
            },
            uploads: false,
        };
        const EXECUTE: StepProcessor = StepProcessor {
            contract: ProcessorContract {
                accepts: &[],
                needs: Needs::Single,
                produces: Produces::Unknown,
                passes_on_skipped: false,
                tools: &[],
                checked: false,
            },
            uploads: false,
        };

        // Stage 1: remux (keep .flv) via alias `transcode` -> Stage 3 receives ONLY the 1 .mp4 leaf,
        // NOT both .flv and .mp4, so `merge` accurately skips with `SingleInput`.
        // Then `copy_move (move)` moves it to `/archive` and hands the moved file to `rclone`
        // (with inline credentials redacted), followed by `cleanup` (`delete` alias) and `execute`
        // which still runs with 0 inputs.
        let seg_steps = vec![ResolvedPreviewStep {
            id: "conv".to_owned(),
            processor: "transcode".to_owned(),
            preset_name: None,
            config: json!({ "format": "mp4" }),
            depends_on: vec![],
            info: REMUX,
        }];
        let session_steps = vec![
            ResolvedPreviewStep {
                id: "merge".to_owned(),
                processor: "merge".to_owned(),
                preset_name: Some("merge".to_owned()),
                config: json!({ "format": "mp4", "passthrough_non_video": false }),
                depends_on: vec![],
                info: MERGE,
            },
            ResolvedPreviewStep {
                id: "archive".to_owned(),
                processor: "copy_move".to_owned(),
                preset_name: None,
                config: json!({ "operation": "move", "destination": "/archive/{streamer}" }),
                depends_on: vec!["merge".to_owned()],
                info: COPY_MOVE,
            },
            ResolvedPreviewStep {
                id: "upload".to_owned(),
                processor: "rclone".to_owned(),
                preset_name: None,
                config: json!({
                    "operation": "copy",
                    "destination_root": "drive,token=secret123:/rec/{streamer}"
                }),
                depends_on: vec!["archive".to_owned()],
                info: RCLONE,
            },
            ResolvedPreviewStep {
                id: "clean".to_owned(),
                processor: "cleanup".to_owned(),
                preset_name: None,
                config: json!({}),
                depends_on: vec!["upload".to_owned()],
                info: DELETE,
            },
            ResolvedPreviewStep {
                id: "notify".to_owned(),
                processor: "execute".to_owned(),
                preset_name: None,
                config: json!({ "command": "echo done" }),
                depends_on: vec!["clean".to_owned()],
                info: EXECUTE,
            },
        ];

        let result = simulate_resolved(
            [
                (Stage::Segment, Some(seg_steps), vec![], vec![]),
                (Stage::Paired, None, vec![], vec![]),
                (Stage::Session, Some(session_steps), vec![], vec![]),
            ],
            &sample_session(1),
            &sample_ctx(false),
            vec![],
        );

        let steps = &result.stages[2].steps;
        // 1 video leaf -> merge skips with SingleInput (doesn't double-count kept .flv).
        assert_eq!(steps[0].run_count, 0);
        assert_eq!(steps[0].skip_count, 1);
        assert_eq!(steps[0].skips[0].reason, SkipReason::SingleInput);
        // `copy_move (move)` moves 1 mp4 to `/archive/StreamerA` and chains into `rclone`.
        assert_eq!(steps[1].run_count, 1);
        assert_eq!(steps[2].run_count, 1);
        assert_eq!(
            steps[2].destination.as_deref(),
            Some("drive,…:/rec/StreamerA")
        );
        // `cleanup` alias deletes the external copy; `execute` still runs even with 0 inputs.
        assert_eq!(steps[3].run_count, 1);
        assert_eq!(steps[4].run_count, 1);
        assert!(steps[4].uncertain);
        assert!(result.has_uncertain_steps);
        // Original .flv and .xml stay locally kept; the remuxed .mp4 was moved out of recording dir.
        assert_eq!(
            result.removed_local,
            vec![FileBucketSummary {
                kind: FileKind::Video,
                format: "mp4".to_owned(),
                count: 1,
            }]
        );
    }
}
