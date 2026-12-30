//! Follows files through resolved stages without touching the disk.
//!
//! Nothing here knows a processor by name. What a step works on, writes, sends
//! away and removes comes from its processor's own description
//! ([`StepProcessor`]), and what a failure stops follows the DAG scheduler.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use srec_core::domain::processor::{
    FileKind, MadeFrom, PartVideo, Partner, Produces, Removal, SegmentWorkflow, SkipReason, Stage,
    StepDestination, Tool, VideoRole, WrittenFile, expand_placeholders_at, parts_of_danmu,
};
use srec_core::utils::fs::path_dedup_key;

use super::super::lint::{StepGraph, StepProcessor, ValidationIssue};
use super::{
    DestinationKind, FailureReason, FileBucketSummary, PipelinePreview, PreviewContext,
    PreviewFile, PreviewSessionFiles, SkippedFile, StageDisabledReason, StagePreview, StepFailure,
    StepFiles, StepPreview, StepRef, StepSkipSummary, TracedFile, UploadPreviewSummary,
};
use crate::manifest::{FailedSegment, ManifestScope, ManifestSegment, PipelineInputManifest};

/// One resolved step of a stage.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedPreviewStep {
    pub id: String,
    /// The step of the submitted definition it came from.
    pub submitted_id: String,
    pub processor: String,
    pub preset_name: Option<String>,
    pub depends_on: Vec<String>,
    pub pass_to_next_stage: bool,
    pub continue_on_failure: bool,
    pub info: StepProcessor,
}

/// One stage as it was resolved; `steps` is `None` when it has none that can
/// run.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedStage {
    pub stage: Stage,
    pub steps: Option<Vec<ResolvedPreviewStep>>,
    pub issues: Vec<ValidationIssue>,
    pub errors: Vec<String>,
}

/// A place outside the recording folder.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Destination {
    kind: DestinationKind,
    processor: String,
    path: Option<String>,
}

#[derive(Debug, Clone)]
struct SimFile {
    /// The path of the folder it lies in; empty when it is not known.
    dir: String,
    stem: String,
    kind: FileKind,
    /// Lowercase; empty when it is not known.
    ext: String,
    role: Option<VideoRole>,
    made_by: Option<StepRef>,
    copy_of: Option<usize>,
    removed_by: Option<StepRef>,
    copied_to: Option<DestinationKind>,
    /// The folder it lies in, when that is not the recording folder.
    folder: Option<Destination>,
}

impl SimFile {
    fn recorded(file: &PreviewFile) -> Self {
        Self {
            dir: folder_of(&file.path),
            stem: stem_of(&file.path),
            kind: file.kind,
            ext: file.ext.clone(),
            role: (file.kind == FileKind::Video).then_some(VideoRole::Original),
            made_by: None,
            copy_of: None,
            removed_by: None,
            copied_to: None,
            folder: None,
        }
    }

    fn name(&self) -> String {
        if self.ext.is_empty() {
            self.stem.clone()
        } else {
            format!("{}.{}", self.stem, self.ext)
        }
    }

    fn path(&self) -> String {
        if self.dir.is_empty() {
            self.name()
        } else {
            format!("{}/{}", self.dir, self.name())
        }
    }

    fn trace(self) -> TracedFile {
        TracedFile {
            name: self.name(),
            kind: self.kind,
            format: self.ext,
            role: self.role,
            made_by: self.made_by,
            copy_of: self.copy_of,
            removed_by: self.removed_by,
            copied_to: self.copied_to,
            elsewhere: self.folder.is_some(),
        }
    }
}

#[derive(Default)]
struct FilePool {
    files: Vec<SimFile>,
    /// The file each path was last given to, by [`path_dedup_key`].
    by_path: HashMap<String, usize>,
}

impl FilePool {
    fn insert(&mut self, file: SimFile) -> usize {
        let id = self.files.len();
        self.by_path.insert(path_dedup_key(&file.path()), id);
        self.files.push(file);
        id
    }

    /// The file that lies at `path` now.
    fn at(&self, path: &str) -> Option<usize> {
        self.by_path
            .get(&path_dedup_key(path))
            .copied()
            .filter(|&id| self.is_live(id))
    }

    fn get(&self, id: usize) -> &SimFile {
        &self.files[id]
    }

    fn is_live(&self, id: usize) -> bool {
        self.files[id].removed_by.is_none()
    }

    /// The files of `ids` that still exist, each once.
    fn live(&self, ids: &[usize]) -> Vec<usize> {
        let mut seen = HashSet::new();
        ids.iter()
            .copied()
            .filter(|&id| self.is_live(id) && seen.insert(id))
            .collect()
    }

    fn paths(&self, ids: &[usize]) -> Vec<String> {
        ids.iter().map(|&id| self.files[id].path()).collect()
    }

    /// The first name that two of `ids` have.
    fn shared_name(&self, ids: impl IntoIterator<Item = usize>) -> Option<String> {
        let mut seen = HashSet::new();
        ids.into_iter()
            .map(|id| self.files[id].name())
            .find(|name| !seen.insert(path_dedup_key(name)))
    }

    /// The files of the recording folder that are left, or that were removed.
    fn summarize(&self, removed: bool) -> Vec<FileBucketSummary> {
        let mut counts: BTreeMap<_, usize> = BTreeMap::new();
        for file in &self.files {
            if file.folder.is_none() && file.removed_by.is_some() == removed {
                let copied_to = file.copied_to.filter(|_| removed);
                *counts
                    .entry((file.kind, file.role, copied_to, file.ext.clone()))
                    .or_insert(0) += 1;
            }
        }
        counts
            .into_iter()
            .map(
                |((kind, role, copied_to, format), count)| FileBucketSummary {
                    kind,
                    format,
                    role,
                    copied_to,
                    count,
                },
            )
            .collect()
    }
}

/// What one step did over all runs of its stage.
#[derive(Default)]
struct StepAccumulator {
    run_count: usize,
    skip_count: usize,
    skips: BTreeMap<(SkipReason, Option<String>), usize>,
    files: StepFiles,
    failure: Option<StepFailure>,
    stopped: bool,
}

impl StepAccumulator {
    fn skip(&mut self, reason: SkipReason, detail: Option<String>, file: Option<usize>) {
        self.skip_count += 1;
        *self.skips.entry((reason, detail.clone())).or_insert(0) += 1;
        if let Some(file) = file {
            self.files.skipped.push(SkippedFile {
                file,
                reason,
                detail,
            });
        }
    }

    fn finish(mut self, step: &ResolvedPreviewStep, ctx: &PreviewContext) -> StepPreview {
        for list in [
            &mut self.files.received,
            &mut self.files.written,
            &mut self.files.handed_on,
            &mut self.files.removed,
        ] {
            let mut seen = HashSet::new();
            list.retain(|&id| seen.insert(id));
        }
        let info = &step.info;
        StepPreview {
            id: step.id.clone(),
            submitted_id: step.submitted_id.clone(),
            depends_on: step.depends_on.clone(),
            processor: step.processor.clone(),
            preset_name: step.preset_name.clone(),
            run_count: self.run_count,
            skip_count: self.skip_count,
            skips: self
                .skips
                .into_iter()
                .map(|((reason, detail), count)| StepSkipSummary {
                    reason,
                    detail,
                    count,
                })
                .collect(),
            destination: info
                .destination
                .as_ref()
                .and_then(|destination| destination_path(destination, ctx)),
            sends_to_remote: info
                .destination
                .as_ref()
                .is_some_and(|destination| destination.remote),
            removes_local: info.flow.removes != Removal::Never,
            uncertain: !info.contract.checked,
            outputs_unknown: info.flow.produces == Produces::Unknown,
            continue_on_failure: step.continue_on_failure,
            failure: self.failure,
            stopped: self.stopped,
            files: self.files,
        }
    }
}

fn stem_of(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned())
}

/// The folder of `path` with forward slashes, which every path in the
/// simulation has, so that two of them can be compared.
fn folder_of(path: &str) -> String {
    let path = path.replace('\\', "/");
    path.rsplit_once('/')
        .map(|(folder, _)| folder.trim_end_matches('/').to_owned())
        .unwrap_or_default()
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

/// `template` with its placeholders filled in for a real recording.
fn expand(template: &str, ctx: &PreviewContext) -> String {
    if ctx.expand_placeholders {
        expand_placeholders_at(
            template,
            &ctx.streamer_id,
            &ctx.session_id,
            ctx.streamer_name.as_deref(),
            ctx.session_title.as_deref(),
            ctx.platform.as_deref(),
            ctx.session_start_ms,
        )
    } else {
        template.to_owned()
    }
}

/// The path files go to, without the credentials it may hold.
fn destination_path(destination: &StepDestination, ctx: &PreviewContext) -> Option<String> {
    let path = expand(destination.template.as_deref()?, ctx);
    Some(if destination.may_hold_credentials {
        redact_rclone_destination(&path)
    } else {
        path
    })
}

/// One stage's steps with the links between them.
struct StagePlan<'a> {
    stage: Stage,
    steps: &'a [ResolvedPreviewStep],
    graph: StepGraph,
}

impl<'a> StagePlan<'a> {
    fn new(stage: Stage, steps: &'a [ResolvedPreviewStep]) -> Self {
        let graph = StepGraph::new(
            steps
                .iter()
                .map(|step| (step.id.as_str(), step.depends_on.as_slice())),
        );
        Self {
            stage,
            steps,
            graph,
        }
    }

    fn step_ref(&self, step: &ResolvedPreviewStep) -> StepRef {
        StepRef {
            stage: self.stage,
            step_id: step.id.clone(),
        }
    }

    /// Whether the next stage receives what step `i` hands on.
    fn is_output(&self, i: usize) -> bool {
        self.graph.dependents[i].is_empty() || self.steps[i].pass_to_next_stage
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Settled {
    /// It finished, or failed without stopping the steps after it.
    Done,
    Failed,
    /// It never ran, because a step before it failed.
    Stopped,
}

/// What becomes of a file a step works on.
enum Planned {
    /// The first file, along with any others, is made into the second.
    Write(usize, SimFile),
    Skip(usize, SkipReason, Option<String>),
}

/// What one run of a step that writes files is going to do.
#[derive(Default)]
struct WritePlan {
    files: Vec<Planned>,
    run_count: usize,
    /// The files the written ones are made from.
    sources: Vec<usize>,
    /// The chat file that goes with a merged video, and the ones it is made
    /// from.
    joined_chat: Option<(SimFile, Vec<usize>)>,
}

/// One run of a stage.
struct StageRun {
    /// What the next stage receives.
    outputs: Vec<usize>,
    failed: bool,
}

/// Simulation state shared across all three lifecycle stages.
struct Simulator<'a> {
    pool: FilePool,
    /// The names of the files that went to each remote, and of those that have
    /// a link file in each folder of them.
    sent: BTreeMap<Destination, BTreeSet<String>>,
    /// Files each destination that skips known files holds already.
    copies_there: HashSet<(Destination, usize)>,
    /// Which part each file belongs to. Only the first stage has none.
    manifest: Option<PipelineInputManifest>,
    /// The files no step may remove, because a workflow of their part failed
    /// (matching `ProcessorContext::keeps_source`).
    kept_sources: HashSet<usize>,
    ctx: &'a PreviewContext,
    failing: Option<&'a StepRef>,
}

impl<'a> Simulator<'a> {
    fn new(ctx: &'a PreviewContext, failing: Option<&'a StepRef>) -> Self {
        Self {
            pool: FilePool::default(),
            sent: BTreeMap::new(),
            copies_there: HashSet::new(),
            manifest: None,
            kept_sources: HashSet::new(),
            ctx,
            failing,
        }
    }

    /// Simulate one run of a stage over `root_inputs`.
    fn run_stage(
        &mut self,
        plan: &StagePlan<'_>,
        root_inputs: &[usize],
        accumulators: &mut [StepAccumulator],
    ) -> StageRun {
        let mut step_outputs: Vec<Vec<usize>> = vec![Vec::new(); plan.steps.len()];
        let mut settled = vec![Settled::Done; plan.steps.len()];

        for &i in &plan.graph.order {
            let step = &plan.steps[i];
            let parents = &plan.graph.parents[i];
            let acc = &mut accumulators[i];
            if parents.iter().any(|&p| settled[p] != Settled::Done) {
                settled[i] = Settled::Stopped;
                acc.stopped = true;
                continue;
            }

            let received = if parents.is_empty() {
                self.pool.live(root_inputs)
            } else {
                let handed_on: Vec<usize> = parents
                    .iter()
                    .flat_map(|&parent| step_outputs[parent].iter().copied())
                    .collect();
                self.pool.live(&handed_on)
            };
            acc.files.received.extend(&received);

            // Only a run with something to do can fail at it.
            let fails = self
                .failing
                .is_some_and(|failing| failing.stage == plan.stage && failing.step_id == step.id)
                && ((received.is_empty() && step.info.runs_without_inputs)
                    || received
                        .iter()
                        .any(|&id| step.info.accepts_kind(self.pool.get(id).kind)));
            let ran = if fails {
                Err(StepFailure::assumed())
            } else {
                self.run_step(plan, step, &received, acc)
            };
            step_outputs[i] = match ran {
                Ok(handed_on) => handed_on,
                Err(failure) => {
                    acc.failure.get_or_insert(failure);
                    if !step.continue_on_failure {
                        settled[i] = Settled::Failed;
                        Vec::new()
                    } else if step.info.flow.hands_on_inputs_after_failure() {
                        self.pool.live(&received)
                    } else {
                        Vec::new()
                    }
                }
            };
            accumulators[i].files.handed_on.extend(&step_outputs[i]);
        }

        let failed = settled.contains(&Settled::Failed);
        // After a failure the next stage goes back to the files this one
        // started from, unless one of them is gone (`DagScheduler::stage_outputs`).
        if failed && root_inputs.iter().all(|&id| self.pool.is_live(id)) {
            return StageRun {
                outputs: Vec::new(),
                failed,
            };
        }
        let outputs: Vec<usize> = (0..plan.steps.len())
            .filter(|&i| {
                settled[i] == Settled::Done
                    && (plan.is_output(i)
                        || plan.graph.dependents[i]
                            .iter()
                            .any(|&next| settled[next] != Settled::Done))
            })
            .flat_map(|i| step_outputs[i].iter().copied())
            .collect();
        StageRun {
            outputs: self.pool.live(&outputs),
            failed,
        }
    }

    /// Simulate one step over `received` and return what it hands on.
    fn run_step(
        &mut self,
        plan: &StagePlan<'_>,
        step: &ResolvedPreviewStep,
        received: &[usize],
        acc: &mut StepAccumulator,
    ) -> Result<Vec<usize>, StepFailure> {
        let info = &step.info;
        let flow = info.flow;

        if received.is_empty() {
            if info.runs_without_inputs {
                acc.run_count += 1;
            } else {
                acc.skip(SkipReason::NoInputs, None, None);
            }
            return Ok(Vec::new());
        }

        let (accepted, unaccepted): (Vec<usize>, Vec<usize>) = received
            .iter()
            .copied()
            .partition(|&id| info.accepts_kind(self.pool.get(id).kind));

        let by = plan.step_ref(step);
        let companions = info
            .destination
            .as_ref()
            .map_or(&[][..], |destination| destination.companions);
        let mut joined_chat = None;
        let made = if accepted.is_empty() {
            Vec::new()
        } else if let Some(written) = &info.written {
            let mut writes = self.plan_files(info, written, received, &accepted)?;
            if let Some((file, sources)) = writes.joined_chat.take() {
                joined_chat = Some((self.write_file(file, &by), sources.clone()));
                writes.sources.extend(sources);
            }
            let made = self.write_files(info, writes, &by, acc);
            acc.files
                .written
                .extend(joined_chat.iter().map(|(chat, _)| chat));
            made
        } else if let Some(destination) = &info.destination {
            let accompanying: Vec<usize> = unaccepted
                .iter()
                .copied()
                .filter(|&id| companions.contains(&self.pool.get(id).kind))
                .collect();
            self.send_files(info, destination, &accepted, &accompanying, &by, acc)?
        } else {
            let left = self.take_files(info, &accepted, &by, acc);
            left.into_iter().map(|id| (id, id)).collect()
        };

        // A step that hands everything on, or joins videos, does not report the
        // files that merely came along with the ones it works on.
        let joins_parts = info
            .written
            .as_ref()
            .is_some_and(|written| written.made_from == MadeFrom::Parts);
        if accepted.is_empty() || !(flow.passes_inputs || joins_parts) {
            for &id in &unaccepted {
                let kind = self.pool.get(id).kind;
                if companions.contains(&kind) {
                    acc.run_count += 1;
                    continue;
                }
                let reason = info.skip_reason(kind);
                let detail = (reason == SkipReason::WrongKind).then(|| kind.as_str().to_owned());
                acc.skip(reason, detail, Some(id));
            }
        }

        // The first file can name or lead what a later step makes, so the order
        // is that of the real outputs.
        let mut handed_on: Vec<usize> = Vec::with_capacity(received.len() + made.len());
        if flow.passes_inputs {
            handed_on.extend(
                received
                    .iter()
                    .filter(|&&id| flow.withholds != Some(self.pool.get(id).kind)),
            );
        }
        if flow.passes_on_skipped && !joins_parts {
            for &id in received {
                if unaccepted.contains(&id) {
                    handed_on.push(id);
                }
                handed_on.extend(
                    made.iter()
                        .filter(|(from, _)| *from == id)
                        .map(|(_, to)| to),
                );
            }
        } else {
            handed_on.extend(made.iter().map(|(_, to)| to));
            if flow.passes_on_skipped {
                let (chat, replaced) = joined_chat.unzip();
                let replaced = replaced.unwrap_or_default();
                handed_on.extend(chat);
                handed_on.extend(unaccepted.iter().filter(|id| !replaced.contains(id)));
            }
        }
        Ok(self.pool.live(&handed_on))
    }

    /// Remove `id`, unless it has to stay.
    fn remove(&mut self, id: usize, by: &StepRef, acc: &mut StepAccumulator) {
        if self.kept_sources.contains(&id) {
            return;
        }
        self.pool.files[id].removed_by = Some(by.clone());
        acc.files.removed.push(id);
    }

    /// The file a step makes from `source`, without writing it.
    fn made_from(
        &self,
        info: &StepProcessor,
        written: &WrittenFile,
        source: usize,
        suffix: &str,
    ) -> SimFile {
        let from = self.pool.get(source);
        // Later steps go by the extension.
        let kind = match written.ext.as_deref().map(FileKind::of_extension) {
            Some(kind) if kind != FileKind::Other => kind,
            _ => written.kind.unwrap_or(from.kind),
        };
        let role = match (written.role, from.role) {
            // Another version of a merged or burned video still is one.
            (VideoRole::Converted, Some(role @ (VideoRole::Merged | VideoRole::Burned))) => role,
            (role, _) => role,
        };
        let mut file = SimFile {
            dir: from.dir.clone(),
            stem: format!("{}{suffix}", from.stem),
            kind,
            ext: written.ext.clone().unwrap_or_else(|| from.ext.clone()),
            role: (kind == FileKind::Video).then_some(role),
            made_by: None,
            copy_of: None,
            removed_by: None,
            copied_to: None,
            folder: from.folder.clone(),
        };
        if let Some(path) = &written.path {
            let path = expand(path, self.ctx);
            let named = PreviewFile::from_path(path.as_str());
            file.stem = stem_of(&path);
            file.ext = named.ext;
            let dir = folder_of(&path);
            if path_dedup_key(&dir) != path_dedup_key(&file.dir) {
                file.folder = Some(Destination {
                    kind: DestinationKind::Folder,
                    processor: info.name.to_owned(),
                    path: Some(dir.clone()),
                });
                file.dir = dir;
            }
        } else if !written.suffix_in_place.is_empty() && file.path() == from.path() {
            file.stem = format!("{}{}", from.stem, written.suffix_in_place);
        }
        file
    }

    /// The file that goes with `id`, found by the rules of [`Partner`].
    fn partner_of(&self, id: usize, partner: &Partner, received: &[usize]) -> Option<usize> {
        let beside_danmu = self
            .manifest
            .as_ref()
            .filter(|_| partner.beside_danmu)
            .map(|manifest| manifest.made_from_danmu_of(&self.pool.get(id).path(), partner.ext))
            .unwrap_or_default();
        let there: Vec<usize> = beside_danmu
            .iter()
            .filter_map(|path| self.pool.at(path))
            .collect();
        let named = |stem: String| {
            received.iter().copied().rfind(|&other| {
                let other = self.pool.get(other);
                other.ext == partner.ext && other.stem.to_lowercase() == stem
            })
        };
        let stem = self.pool.get(id).stem.to_lowercase();
        there
            .iter()
            .copied()
            .find(|other| received.contains(other))
            .or_else(|| named(stem.clone()))
            .or_else(|| named(format!("{stem}_danmaku")))
            .or_else(|| there.first().copied())
    }

    /// What a step that writes files does with `accepted`, or why it fails, in
    /// which case it leaves nothing behind.
    fn plan_files(
        &self,
        info: &StepProcessor,
        written: &WrittenFile,
        received: &[usize],
        accepted: &[usize],
    ) -> Result<WritePlan, StepFailure> {
        let mut plan = WritePlan::default();
        let write = |source: usize, suffix: &str| {
            Planned::Write(source, self.made_from(info, written, source, suffix))
        };
        match &written.made_from {
            MadeFrom::Each => {
                for &id in accepted {
                    let ext = &self.pool.get(id).ext;
                    if !ext.is_empty()
                        && !written.from_exts.is_empty()
                        && !written.from_exts.contains(&ext.as_str())
                    {
                        plan.files.push(Planned::Skip(
                            id,
                            SkipReason::UnsupportedFormat,
                            Some(ext.clone()),
                        ));
                        continue;
                    }
                    plan.run_count += 1;
                    plan.files.push(write(id, &written.suffix));
                    plan.sources.push(id);
                }
            }
            MadeFrom::EachWith(partner) => {
                for &id in accepted {
                    let Some(other) = self.partner_of(id, partner, received) else {
                        if partner.required {
                            return Err(StepFailure::new(
                                FailureReason::NoMatchingSubtitle,
                                self.pool.get(id).name(),
                            ));
                        }
                        plan.files
                            .push(Planned::Skip(id, SkipReason::NoMatchingSubtitle, None));
                        continue;
                    };
                    if plan.sources.contains(&other) {
                        plan.files
                            .push(Planned::Skip(id, SkipReason::SubtitleAlreadyUsed, None));
                        continue;
                    }
                    plan.run_count += 1;
                    plan.files.push(write(id, &written.suffix));
                    plan.sources.extend([id, other]);
                }
            }
            MadeFrom::Parts => {
                let videos = self.joined_videos(accepted);
                match videos.as_slice() {
                    [] => {}
                    [only] => {
                        plan.files
                            .push(Planned::Skip(*only, SkipReason::SingleInput, None));
                    }
                    [first, ..] => {
                        plan.run_count += videos.len();
                        let video = self.made_from(info, written, *first, &written.suffix);
                        if written.joins_danmu {
                            plan.joined_chat = self.joined_chat(written, &video, &videos, received);
                        }
                        plan.files.push(Planned::Write(*first, video));
                        plan.sources = videos;
                    }
                }
            }
            MadeFrom::All => {
                if written.distinct_sources
                    && let Some(name) = self.pool.shared_name(accepted.iter().copied())
                {
                    return Err(StepFailure::new(FailureReason::SameName, name));
                }
                let first = self.pool.get(accepted[0]);
                let keeps_ending = written.keeps_companion_ending
                    && accepted.len() == 1
                    && first.kind != FileKind::Video
                    && !first.ext.is_empty();
                let suffix = if keeps_ending {
                    format!(".{}", first.ext)
                } else {
                    written.suffix.clone()
                };
                plan.run_count += accepted.len();
                plan.files.push(write(accepted[0], &suffix));
                plan.sources.extend(accepted);
            }
        }

        let inputs: HashSet<String> = received
            .iter()
            .map(|&id| path_dedup_key(&self.pool.get(id).path()))
            .collect();
        let mut outputs = HashSet::new();
        for planned in &plan.files {
            let Planned::Write(_, file) = planned else {
                continue;
            };
            let path = path_dedup_key(&file.path());
            let reason = if inputs.contains(&path) {
                FailureReason::ReplacesInput
            } else if !written.overwrites && self.pool.at(&path).is_some() {
                FailureReason::AlreadyThere
            } else if !outputs.insert(path) {
                FailureReason::SameName
            } else {
                continue;
            };
            return Err(StepFailure::new(reason, file.name()));
        }
        Ok(plan)
    }

    /// Write the planned files. Each file to hand on comes after the one it was
    /// made from.
    fn write_files(
        &mut self,
        info: &StepProcessor,
        plan: WritePlan,
        by: &StepRef,
        acc: &mut StepAccumulator,
    ) -> Vec<(usize, usize)> {
        let mut handed_on = Vec::with_capacity(plan.files.len());
        for planned in plan.files {
            handed_on.push(match planned {
                Planned::Write(source, file) => {
                    let id = self.write_file(file, by);
                    acc.files.written.push(id);
                    (source, id)
                }
                Planned::Skip(id, reason, detail) => {
                    acc.skip(reason, detail, Some(id));
                    (id, id)
                }
            });
        }
        acc.run_count += plan.run_count;
        for id in plan.sources {
            if info.flow.removes_kind(self.pool.get(id).kind) {
                self.remove(id, by, acc);
            }
        }
        handed_on
    }

    fn write_file(&mut self, file: SimFile, by: &StepRef) -> usize {
        self.pool.at(&file.path()).unwrap_or_else(|| {
            self.pool.insert(SimFile {
                made_by: Some(by.clone()),
                ..file
            })
        })
    }

    /// The chat file that a merge writes for `video`, and the ones among
    /// `received` it is made from. It has the name of the video, unless that is
    /// the name of a part's chat file.
    fn joined_chat(
        &self,
        written: &WrittenFile,
        video: &SimFile,
        parts: &[usize],
        received: &[usize],
    ) -> Option<(SimFile, Vec<usize>)> {
        let chats: Vec<usize> = received
            .iter()
            .copied()
            .filter(|&id| self.pool.get(id).kind == FileKind::Chat)
            .collect();
        let sources: Vec<usize> = parts_of_danmu(
            self.manifest.as_ref(),
            &self.pool.paths(parts),
            &self.pool.paths(&chats),
        )
        .into_iter()
        .zip(&chats)
        .filter_map(|(part, &chat)| part.map(|_| chat))
        .collect();
        if sources.is_empty() {
            return None;
        }
        let mut chat = SimFile {
            kind: FileKind::Chat,
            ext: "xml".to_owned(),
            role: None,
            ..video.clone()
        };
        let path = path_dedup_key(&chat.path());
        let recorded = self
            .manifest
            .iter()
            .flat_map(PipelineInputManifest::danmu_inputs)
            .map(path_dedup_key);
        if self
            .pool
            .paths(&chats)
            .iter()
            .map(|path| path_dedup_key(path))
            .chain(recorded)
            .any(|taken| taken == path)
        {
            chat.stem.push_str("_merged");
        }
        let replaces = self.pool.at(&chat.path()).is_some();
        (written.overwrites || !replaces).then_some((chat, sources))
    }

    /// Send `accepted` to `destination`, along with the files `accompanying`
    /// them. The files that can be sent are, even when the step fails. Each file
    /// to hand on comes after the one it is a copy of.
    fn send_files(
        &mut self,
        info: &StepProcessor,
        destination: &StepDestination,
        accepted: &[usize],
        accompanying: &[usize],
        by: &StepRef,
        acc: &mut StepAccumulator,
    ) -> Result<Vec<(usize, usize)>, StepFailure> {
        let removes = info.flow.removes != Removal::Never;
        let place = Destination {
            kind: match destination {
                StepDestination { remote: true, .. } => DestinationKind::Remote,
                StepDestination {
                    hands_on_copies: true,
                    ..
                } => DestinationKind::Folder,
                _ => DestinationKind::Links,
            },
            processor: info.name.to_owned(),
            path: destination_path(destination, self.ctx),
        };
        let (excluded, sending): (Vec<usize>, Vec<usize>) = accepted.iter().partition(|&&id| {
            let file = self.pool.get(id);
            destination.excluded.as_ref().is_some_and(|excluded| {
                excluded.is_match(&file.path()) || excluded.is_match(&file.name())
            })
        });
        // A move into a folder leaves such a file where it is, while an upload
        // sends it without removing it.
        let stays =
            |id: usize| removes && destination.hands_on_copies && self.kept_sources.contains(&id);
        let staying: HashSet<usize> = sending.iter().copied().filter(|&id| stays(id)).collect();
        if destination.distinct_names
            && let Some(name) = self.pool.shared_name(
                sending
                    .iter()
                    .chain(accompanying)
                    .copied()
                    .filter(|id| !staying.contains(id)),
            )
        {
            return Err(StepFailure::new(FailureReason::SameName, name));
        }
        for id in excluded {
            acc.skip(SkipReason::ExcludedByFilter, None, Some(id));
        }

        // Without a path, it is a place of its own all the same.
        let dir = match &place.path {
            Some(path) => folder_of(&format!("{path}/")),
            None => "?".to_owned(),
        };
        let mut handed_on = Vec::new();
        let mut failure = None;
        for id in sending {
            if staying.contains(&id) {
                acc.skip(SkipReason::KeptFailedSegment, None, Some(id));
                handed_on.push((id, id));
                continue;
            }
            let file = self.pool.get(id);
            let name = file.name();
            if destination.skips_present && !self.copies_there.insert((place.clone(), id)) {
                acc.skip(SkipReason::UnchangedOnRemote, None, Some(id));
                handed_on.push((id, id));
                continue;
            }
            let mut copy = None;
            if destination.hands_on_copies {
                let new = SimFile {
                    dir: dir.clone(),
                    made_by: Some(by.clone()),
                    copy_of: Some(id),
                    copied_to: None,
                    folder: Some(place.clone()),
                    ..file.clone()
                };
                let there = self.pool.at(&new.path());
                if there.is_some() && !destination.overwrites {
                    failure.get_or_insert(StepFailure::new(FailureReason::AlreadyThere, name));
                    continue;
                }
                copy = Some(there.unwrap_or_else(|| self.pool.insert(new)));
            }
            acc.run_count += 1;
            // What is in a folder is known from the files themselves in the
            // end, since later steps may change it.
            if copy.is_none() {
                self.sent.entry(place.clone()).or_default().insert(name);
            }
            // A copy on a remote says more than one in a folder.
            let file = &mut self.pool.files[id];
            if place.kind != DestinationKind::Links
                && copy != Some(id)
                && file.copied_to != Some(DestinationKind::Remote)
            {
                file.copied_to = Some(place.kind);
            }
            acc.files.written.extend(copy);
            handed_on.push((id, copy.unwrap_or(id)));
            if removes && copy != Some(id) {
                self.remove(id, by, acc);
            }
        }
        failure.map_or(Ok(handed_on), Err)
    }

    /// A step that neither writes nor sends files: it hands them on, or takes
    /// them away.
    fn take_files(
        &mut self,
        info: &StepProcessor,
        accepted: &[usize],
        by: &StepRef,
        acc: &mut StepAccumulator,
    ) -> Vec<usize> {
        if info.flow.removes == Removal::Never {
            acc.run_count += accepted.len();
            return if info.flow.produces == Produces::Nothing {
                Vec::new()
            } else {
                accepted.to_vec()
            };
        }
        let kept: HashSet<String> = self
            .manifest
            .iter()
            .filter(|_| info.flow.keeps_paired)
            .flat_map(PipelineInputManifest::paired_inputs)
            .map(str::to_owned)
            .collect();
        for &id in accepted {
            if self.kept_sources.contains(&id) {
                acc.skip(SkipReason::KeptFailedSegment, None, Some(id));
            } else if kept.contains(&self.pool.get(id).path()) {
                acc.skip(SkipReason::KeptPairedOutput, None, Some(id));
            } else {
                acc.run_count += 1;
                self.remove(id, by, acc);
            }
        }
        Vec::new()
    }

    /// The videos of `accepted` a merge joins, in order.
    fn joined_videos(&self, accepted: &[usize]) -> Vec<usize> {
        let videos: Vec<usize> = accepted
            .iter()
            .copied()
            .filter(|&id| self.pool.get(id).kind == FileKind::Video)
            .collect();
        let Some(manifest) = &self.manifest else {
            return videos;
        };
        manifest
            .merge_parts(self.pool.paths(&videos), PartVideo::Paired)
            .joined
            .iter()
            .filter_map(|path| self.pool.at(path))
            .collect()
    }
}

/// One recorded part of a session.
struct Part {
    /// Its video, or its audio when it has no video.
    media: Option<usize>,
    chat: Option<usize>,
}

/// The recorded files of a session as the stages receive them.
struct Recording {
    /// Every video, chat and audio file, each a run of its own in
    /// [`Stage::Segment`].
    roots: Vec<usize>,
    videos: Vec<usize>,
    parts: Vec<Part>,
    /// What each file has become by the time a later stage starts.
    current: HashMap<usize, Vec<usize>>,
    /// What [`Stage::Paired`] made of each part, by its position.
    made_with_chat: HashMap<usize, Vec<usize>>,
    /// The workflows of each part that failed, by its position.
    failed: BTreeMap<usize, Vec<SegmentWorkflow>>,
    /// Whether [`Stage::Segment`] left a video. [`Stage::Session`] never starts
    /// without one, whatever [`Stage::Paired`] does with it (matching
    /// `SessionPipelineState::has_video_output`).
    has_video: bool,
}

impl Recording {
    fn new(pool: &mut FilePool, session: &PreviewSessionFiles) -> Self {
        let mut ids_by_path: HashMap<&str, usize> = HashMap::new();
        let mut roots = Vec::new();
        for file in session
            .videos
            .iter()
            .chain(&session.chats)
            .chain(&session.audios)
        {
            let id = pool.insert(SimFile::recorded(file));
            ids_by_path.insert(&file.path, id);
            roots.push(id);
        }
        let id_of = |file: &PreviewFile| ids_by_path.get(file.path.as_str()).copied();
        let chat_of: HashMap<usize, usize> = session
            .pairs
            .iter()
            .filter_map(|(video, chat)| Some((id_of(video)?, id_of(chat)?)))
            .collect();
        let (videos, others) = roots.split_at(session.videos.len());
        let (chats, audios) = others.split_at(session.chats.len());
        let mut parts: Vec<Part> = videos
            .iter()
            .chain(audios)
            .map(|&media| Part {
                media: Some(media),
                chat: chat_of.get(&media).copied(),
            })
            .collect();
        let paired: HashSet<usize> = chat_of.into_values().collect();
        parts.extend(
            chats
                .iter()
                .filter(|chat| !paired.contains(chat))
                .map(|&chat| Part {
                    media: None,
                    chat: Some(chat),
                }),
        );
        Self {
            videos: videos.to_vec(),
            parts,
            current: roots.iter().map(|&id| (id, vec![id])).collect(),
            roots,
            made_with_chat: HashMap::new(),
            failed: BTreeMap::new(),
            has_video: true,
        }
    }

    fn current(&self, pool: &FilePool, root: Option<usize>) -> Vec<usize> {
        root.and_then(|root| self.current.get(&root))
            .map(|files| pool.live(files))
            .unwrap_or_default()
    }

    /// Note that the first stage failed for `root`.
    fn fail_root(&mut self, root: usize) {
        for (i, part) in self.parts.iter().enumerate() {
            let workflow = if part.media == Some(root) {
                SegmentWorkflow::Video
            } else if part.chat == Some(root) {
                SegmentWorkflow::Danmu
            } else {
                continue;
            };
            self.failed.entry(i).or_default().push(workflow);
        }
    }

    /// Everything Stage 3 receives, and which part each file belongs to
    /// (matching `build_pipeline_inputs` and `settle_paired_segments`).
    fn session_inputs(&self, pool: &FilePool) -> (Vec<usize>, Vec<ManifestSegment>) {
        let (mut media, mut chats) = (Vec::new(), Vec::new());
        let (mut made_videos, mut made_others) = (Vec::new(), Vec::new());
        let mut segments = Vec::with_capacity(self.parts.len());
        for ((i, part), segment_index) in self.parts.iter().enumerate().zip(0..) {
            let video = self.current(pool, part.media);
            let danmu = self.current(pool, part.chat);
            let paired: Vec<usize> = self
                .made_with_chat
                .get(&i)
                .map(|files| pool.live(files))
                .unwrap_or_default()
                .into_iter()
                .filter(|&id| {
                    // Another file of that name is a copy of it.
                    let name = pool.get(id).name();
                    !video
                        .iter()
                        .chain(&danmu)
                        .any(|&other| pool.get(other).name() == name)
                })
                .collect();
            segments.push(ManifestSegment {
                segment_index,
                video: pool.paths(&video),
                danmu: pool.paths(&danmu),
                paired: pool.paths(&paired),
            });
            media.extend(video);
            chats.extend(danmu);
            for id in paired {
                if pool.get(id).kind == FileKind::Video {
                    made_videos.push(id);
                } else {
                    made_others.push(id);
                }
            }
        }
        for files in [made_videos, chats, made_others] {
            media.extend(files);
        }
        (pool.live(&media), segments)
    }
}

/// Run every stage over the files of `session`, with every run of the step
/// `failing` going wrong before it changes any file.
pub(crate) fn simulate_resolved(
    resolved_stages: Vec<ResolvedStage>,
    session: &PreviewSessionFiles,
    ctx: &PreviewContext,
    failing: Option<&StepRef>,
    missing_tools: Vec<Tool>,
) -> PipelinePreview {
    let mut sim = Simulator::new(ctx, failing);
    let mut recording = Recording::new(&mut sim.pool, session);
    let mut stages = Vec::with_capacity(3);

    for resolved in resolved_stages {
        let ResolvedStage {
            stage,
            steps,
            issues,
            errors,
        } = resolved;
        let Some(steps) = steps.filter(|steps| !steps.is_empty()) else {
            stages.push(StagePreview::empty(stage, issues, errors));
            continue;
        };
        let plan = StagePlan::new(stage, &steps);
        let mut accumulators: Vec<StepAccumulator> = Vec::new();
        accumulators.resize_with(steps.len(), StepAccumulator::default);

        let disabled_reason = if stage != Stage::Paired {
            None
        } else if ctx.danmu_unsupported {
            Some(StageDisabledReason::PlatformUnsupported)
        } else if !ctx.record_danmu {
            Some(StageDisabledReason::RecordDanmuOff)
        } else if !recording
            .parts
            .iter()
            .any(|part| part.media.is_some() && part.chat.is_some())
        {
            Some(StageDisabledReason::NoChatFiles)
        } else {
            None
        };

        let mut handed_on: Vec<usize> = Vec::new();
        let invocations = match stage {
            _ if disabled_reason.is_some() => 0,
            Stage::Segment => {
                let mut failed = Vec::new();
                for &root in &recording.roots {
                    let run = sim.run_stage(&plan, &[root], &mut accumulators);
                    if run.failed {
                        failed.push(root);
                    }
                    let outputs = if run.failed && run.outputs.is_empty() {
                        vec![root]
                    } else {
                        run.outputs
                    };
                    handed_on.extend(&outputs);
                    recording.current.insert(root, outputs);
                }
                for root in failed {
                    recording.fail_root(root);
                }
                recording.has_video = recording.videos.is_empty()
                    || recording
                        .videos
                        .iter()
                        .any(|&video| !recording.current(&sim.pool, Some(video)).is_empty());
                recording.roots.len()
            }
            Stage::Paired => {
                // Only a pair whose video and chat both still have files runs
                // (matching `SessionState::try_trigger_paired`).
                let mut count = 0;
                for ((i, part), index) in recording.parts.iter().enumerate().zip(0..) {
                    let mut inputs = recording.current(&sim.pool, part.media);
                    let of_chat = recording.current(&sim.pool, part.chat);
                    if inputs.is_empty() || of_chat.is_empty() {
                        continue;
                    }
                    sim.manifest = Some(PipelineInputManifest::new(
                        ctx.session_id.as_str(),
                        ctx.streamer_id.as_str(),
                        ManifestScope::Segment { index },
                        vec![ManifestSegment {
                            segment_index: index,
                            video: sim.pool.paths(&inputs),
                            danmu: sim.pool.paths(&of_chat),
                            paired: Vec::new(),
                        }],
                    ));
                    inputs.extend(of_chat);
                    let run = sim.run_stage(&plan, &inputs, &mut accumulators);
                    if run.failed {
                        let failed = recording.failed.entry(i).or_default();
                        failed.push(SegmentWorkflow::Paired);
                    }
                    handed_on.extend(&run.outputs);
                    recording.made_with_chat.insert(i, run.outputs);
                    count += 1;
                }
                count
            }
            Stage::Session => {
                let (inputs, segments) = if recording.has_video {
                    recording.session_inputs(&sim.pool)
                } else {
                    Default::default()
                };
                if inputs.is_empty() {
                    0
                } else {
                    let mut manifest = PipelineInputManifest::new(
                        ctx.session_id.as_str(),
                        ctx.streamer_id.as_str(),
                        ManifestScope::Session,
                        segments,
                    );
                    manifest.failed_segments = (0..)
                        .zip(0..recording.parts.len())
                        .filter_map(|(segment_index, i)| {
                            Some(FailedSegment {
                                segment_index,
                                workflows: recording.failed.remove(&i)?,
                            })
                        })
                        .collect();
                    sim.kept_sources = manifest
                        .failed_segment_files()
                        .filter_map(|(path, _)| sim.pool.at(path))
                        .collect();
                    sim.manifest = Some(manifest);
                    handed_on = sim.run_stage(&plan, &inputs, &mut accumulators).outputs;
                    1
                }
            }
        };

        let mut finished: Vec<Option<StepAccumulator>> =
            accumulators.into_iter().map(Some).collect();
        stages.push(StagePreview {
            stage,
            configured: true,
            invocations,
            disabled_reason,
            steps: plan
                .graph
                .order
                .iter()
                .filter_map(|&i| Some(finished[i].take()?.finish(&steps[i], ctx)))
                .collect(),
            handed_on: sim.pool.live(&handed_on),
            issues,
            errors,
        });
    }

    let has_uncertain_steps = stages
        .iter()
        .filter(|stage| stage.disabled_reason.is_none())
        .flat_map(|stage| &stage.steps)
        .any(|step| step.uncertain);
    let mut destinations: BTreeMap<Destination, usize> = sim
        .sent
        .into_iter()
        .map(|(place, names)| (place, names.len()))
        .collect();
    for file in &sim.pool.files {
        if let (Some(folder), None) = (&file.folder, &file.removed_by) {
            *destinations.entry(folder.clone()).or_insert(0) += 1;
        }
    }
    PipelinePreview {
        stages,
        kept_local: sim.pool.summarize(false),
        uploaded: destinations
            .into_iter()
            .map(|(place, count)| UploadPreviewSummary {
                kind: place.kind,
                processor: place.processor,
                destination: place.path,
                count,
            })
            .collect(),
        removed_local: sim.pool.summarize(true),
        files: sim.pool.files.into_iter().map(SimFile::trace).collect(),
        missing_tools,
        has_uncertain_steps,
    }
}
