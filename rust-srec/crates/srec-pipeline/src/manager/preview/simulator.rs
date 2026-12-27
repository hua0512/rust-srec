//! Follows files through resolved stages without touching the disk.
//!
//! Nothing here knows a processor by name. What a step works on, writes, sends
//! away and removes comes from its processor's own description
//! ([`StepProcessor`]), and what a failure stops follows the DAG scheduler.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use srec_core::domain::processor::{
    FileKind, MadeFrom, PartVideo, Produces, Removal, SkipReason, Stage, StepDestination, Tool,
    VideoRole, WrittenFile, expand_placeholders_at,
};

use super::super::lint::{StepGraph, StepProcessor, ValidationIssue};
use super::{
    DestinationKind, FileBucketSummary, PipelinePreview, PreviewContext, PreviewFile,
    PreviewSessionFiles, SkippedFile, StageDisabledReason, StagePreview, StepFiles, StepPreview,
    StepRef, StepSkipSummary, TracedFile, UploadPreviewSummary,
};
use crate::manifest::{ManifestScope, ManifestSegment, PipelineInputManifest};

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
}

impl FilePool {
    fn insert(&mut self, file: SimFile) -> usize {
        self.files.push(file);
        self.files.len() - 1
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

    /// A path unique to `id` that keeps the file's name, for the manifest.
    fn path(&self, id: usize) -> String {
        format!("/{id}/{}", self.files[id].name())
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
    failed: bool,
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
            failed: self.failed,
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

/// The path files go to, with its placeholders filled in for a real recording.
fn destination_path(destination: &StepDestination, ctx: &PreviewContext) -> Option<String> {
    let template = destination.template.as_deref()?;
    let path = if ctx.expand_placeholders {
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
    };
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

/// One run of a stage.
struct StageRun {
    /// What the next stage receives.
    outputs: Vec<usize>,
    failed: bool,
}

/// Simulation state shared across all three lifecycle stages.
struct Simulator<'a> {
    pool: FilePool,
    /// How many files went to each remote, and how many link files to each
    /// folder of them.
    sent: BTreeMap<Destination, usize>,
    /// Files each destination that skips known files holds already.
    copies_there: HashSet<(Destination, usize)>,
    /// The file each input got from the steps that name their outputs by it and
    /// one ending; such steps replace each other's files.
    named_outputs: HashMap<(usize, String), usize>,
    /// Set for the session stage, where it decides which videos are joined.
    manifest: Option<PipelineInputManifest>,
    ctx: &'a PreviewContext,
    failing: Option<&'a StepRef>,
}

impl<'a> Simulator<'a> {
    fn new(ctx: &'a PreviewContext, failing: Option<&'a StepRef>) -> Self {
        Self {
            pool: FilePool::default(),
            sent: BTreeMap::new(),
            copies_there: HashSet::new(),
            named_outputs: HashMap::new(),
            manifest: None,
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
                && (!step.info.contract.checked
                    || received
                        .iter()
                        .any(|&id| step.info.contract.accepts_kind(self.pool.get(id).kind)));
            step_outputs[i] = if !fails {
                self.run_step(plan, step, received, acc)
            } else {
                acc.failed = true;
                if !step.continue_on_failure {
                    settled[i] = Settled::Failed;
                    Vec::new()
                } else if step.info.flow.hands_on_inputs_after_failure() {
                    received
                } else {
                    Vec::new()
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
        received: Vec<usize>,
        acc: &mut StepAccumulator,
    ) -> Vec<usize> {
        let info = &step.info;
        let flow = info.flow;

        // Opaque custom commands (`execute`) still run with empty inputs after `delete` or move.
        if !info.contract.checked {
            acc.run_count += received.len().max(1);
            return received;
        }
        if received.is_empty() {
            acc.skip(SkipReason::NoInputs, None, None);
            return Vec::new();
        }

        let (accepted, unaccepted): (Vec<usize>, Vec<usize>) = received
            .iter()
            .copied()
            .partition(|&id| info.contract.accepts_kind(self.pool.get(id).kind));

        // A step that hands everything on, or joins videos, does not report the
        // files that merely came along with the ones it works on.
        let joins_parts = info
            .written
            .as_ref()
            .is_some_and(|written| written.made_from == MadeFrom::Parts);
        if accepted.is_empty() || !(flow.passes_inputs || joins_parts) {
            let companions = info
                .destination
                .as_ref()
                .map_or(&[][..], |destination| destination.companions);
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

        let by = plan.step_ref(step);
        let mut handed_on = if accepted.is_empty() {
            Vec::new()
        } else if let Some(written) = &info.written {
            self.write_files(info, written, &received, &accepted, &by, acc)
        } else if let Some(destination) = &info.destination {
            self.send_files(info, destination, &accepted, &by, acc)
        } else {
            self.take_files(info, &accepted, &by, acc)
        };

        if flow.passes_on_skipped {
            handed_on.extend(unaccepted);
        }
        if flow.passes_inputs {
            handed_on.extend(
                received
                    .iter()
                    .filter(|&&id| flow.withholds != Some(self.pool.get(id).kind)),
            );
        }
        self.pool.live(&handed_on)
    }

    fn remove(&mut self, id: usize, by: &StepRef, acc: &mut StepAccumulator) {
        self.pool.files[id].removed_by = Some(by.clone());
        acc.files.removed.push(id);
    }

    /// Write `written` from the file `source`, or replace the one an earlier
    /// step gave the same name.
    fn write_from(
        &mut self,
        info: &StepProcessor,
        written: &WrittenFile,
        source: usize,
        by: &StepRef,
        acc: &mut StepAccumulator,
    ) -> usize {
        let key = info
            .output_name_ending
            .clone()
            .map(|ending| (source, ending));
        if let Some(&replaced) = key.as_ref().and_then(|key| self.named_outputs.get(key)) {
            acc.files.written.push(replaced);
            return replaced;
        }
        let from = self.pool.get(source);
        let kind = written.kind.unwrap_or(from.kind);
        let role = match (written.role, from.role) {
            // Another version of a merged or burned video still is one.
            (VideoRole::Converted, Some(role @ (VideoRole::Merged | VideoRole::Burned))) => role,
            (role, _) => role,
        };
        let id = self.pool.insert(SimFile {
            stem: format!("{}{}", from.stem, written.suffix),
            kind,
            ext: written.ext.clone().unwrap_or_else(|| from.ext.clone()),
            role: (kind == FileKind::Video).then_some(role),
            made_by: Some(by.clone()),
            copy_of: None,
            removed_by: None,
            copied_to: None,
            folder: from.folder.clone(),
        });
        if let Some(key) = key {
            self.named_outputs.insert(key, id);
        }
        acc.files.written.push(id);
        id
    }

    fn write_files(
        &mut self,
        info: &StepProcessor,
        written: &WrittenFile,
        received: &[usize],
        accepted: &[usize],
        by: &StepRef,
        acc: &mut StepAccumulator,
    ) -> Vec<usize> {
        let mut handed_on = Vec::new();
        let mut used = Vec::new();
        match written.made_from {
            MadeFrom::Each => {
                for &id in accepted {
                    let ext = &self.pool.get(id).ext;
                    if !ext.is_empty()
                        && !written.from_exts.is_empty()
                        && !written.from_exts.contains(&ext.as_str())
                    {
                        acc.skip(SkipReason::UnsupportedFormat, Some(ext.clone()), Some(id));
                        handed_on.push(id);
                        continue;
                    }
                    acc.run_count += 1;
                    handed_on.push(self.write_from(info, written, id, by, acc));
                    used.push(id);
                }
            }
            MadeFrom::EachWith(partner) => {
                let mut partners: Vec<usize> = received
                    .iter()
                    .copied()
                    .filter(|&id| self.pool.get(id).kind == partner)
                    .collect();
                for &id in accepted {
                    let stem = normalized_stem(&self.pool.get(id).stem);
                    let own = partners
                        .iter()
                        .position(|&other| normalized_stem(&self.pool.get(other).stem) == stem)
                        .or((!partners.is_empty()).then_some(0));
                    let Some(own) = own else {
                        acc.skip(SkipReason::NoMatchingSubtitle, None, Some(id));
                        handed_on.push(id);
                        continue;
                    };
                    acc.run_count += 1;
                    handed_on.push(self.write_from(info, written, id, by, acc));
                    used.extend([id, partners.remove(own)]);
                }
            }
            MadeFrom::Parts => {
                let videos = self.joined_videos(accepted);
                match videos.as_slice() {
                    [] => {}
                    [only] => {
                        acc.skip(SkipReason::SingleInput, None, Some(*only));
                        handed_on.push(*only);
                    }
                    [first, ..] => {
                        acc.run_count += videos.len();
                        handed_on.push(self.write_from(info, written, *first, by, acc));
                        used = videos;
                    }
                }
            }
            MadeFrom::All => {
                acc.run_count += accepted.len();
                handed_on.push(self.write_from(info, written, accepted[0], by, acc));
                used.extend(accepted);
            }
        }
        for id in used {
            if info.flow.removes_kind(self.pool.get(id).kind) {
                self.remove(id, by, acc);
            }
        }
        handed_on
    }

    fn send_files(
        &mut self,
        info: &StepProcessor,
        destination: &StepDestination,
        accepted: &[usize],
        by: &StepRef,
        acc: &mut StepAccumulator,
    ) -> Vec<usize> {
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
        let mut handed_on = Vec::new();
        let mut sent = 0;
        for &id in accepted {
            if destination.skips_present && !self.copies_there.insert((place.clone(), id)) {
                acc.skip(SkipReason::UnchangedOnRemote, None, Some(id));
                handed_on.push(id);
                continue;
            }
            sent += 1;
            let file = &mut self.pool.files[id];
            // A copy on a remote says more than one in a folder.
            if place.kind != DestinationKind::Links
                && file.copied_to != Some(DestinationKind::Remote)
            {
                file.copied_to = Some(place.kind);
            }
            if destination.hands_on_copies {
                let copy = SimFile {
                    made_by: Some(by.clone()),
                    copy_of: Some(id),
                    copied_to: None,
                    folder: Some(place.clone()),
                    ..file.clone()
                };
                let copy = self.pool.insert(copy);
                acc.files.written.push(copy);
                handed_on.push(copy);
            } else {
                handed_on.push(id);
            }
            if removes {
                self.remove(id, by, acc);
            }
        }
        acc.run_count += sent;
        // What is in a folder is known from the files themselves in the end,
        // since later steps may change it.
        if sent > 0 && !destination.hands_on_copies {
            *self.sent.entry(place).or_insert(0) += sent;
        }
        handed_on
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
            if kept.contains(&self.pool.path(id)) {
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
        let ids: HashMap<String, usize> =
            videos.iter().map(|&id| (self.pool.path(id), id)).collect();
        manifest
            .merge_parts(
                videos.iter().map(|&id| self.pool.path(id)).collect(),
                PartVideo::Paired,
            )
            .joined
            .iter()
            .filter_map(|path| ids.get(path).copied())
            .collect()
    }
}

/// The recorded files of a session as the stages receive them.
struct Recording {
    /// Every video, chat and audio file, each a run of its own in
    /// [`Stage::Segment`].
    roots: Vec<usize>,
    videos: Vec<usize>,
    pairs: Vec<(usize, usize)>,
    /// What each file has become by the time a later stage starts.
    current: HashMap<usize, Vec<usize>>,
    /// What [`Stage::Paired`] made of each video.
    made_with_chat: HashMap<usize, Vec<usize>>,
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
        let videos = roots[..session.videos.len()].to_vec();
        let id_of = |file: &PreviewFile| ids_by_path.get(file.path.as_str()).copied();
        let pairs = session
            .pairs
            .iter()
            .filter_map(|(video, chat)| Some((id_of(video)?, id_of(chat)?)))
            .collect();
        Self {
            current: roots.iter().map(|&id| (id, vec![id])).collect(),
            roots,
            videos,
            pairs,
            made_with_chat: HashMap::new(),
            has_video: true,
        }
    }

    fn current(&self, pool: &FilePool, root: usize) -> Vec<usize> {
        self.current
            .get(&root)
            .map(|files| pool.live(files))
            .unwrap_or_default()
    }

    /// Everything Stage 3 receives, and which part each video belongs to
    /// (matching `SessionOutputs` and `settle_paired_segments`).
    fn session_inputs(&self, pool: &FilePool) -> (Vec<usize>, Vec<ManifestSegment>) {
        let all: Vec<usize> = self
            .roots
            .iter()
            .flat_map(|&root| self.current(pool, root))
            .collect();
        let mut batch = pool.live(&all);
        let mut seen: HashSet<usize> = batch.iter().copied().collect();
        let mut segments = Vec::with_capacity(self.videos.len());
        for (&video, segment_index) in self.videos.iter().zip(0..) {
            let mut made = self
                .made_with_chat
                .get(&video)
                .map(|files| pool.live(files))
                .unwrap_or_default();
            made.retain(|&id| {
                let file = pool.get(id);
                let copies_a_live_file = file.folder.is_some()
                    && batch.iter().any(|&other| {
                        let other = pool.get(other);
                        other.stem == file.stem && other.ext == file.ext
                    });
                !copies_a_live_file && seen.insert(id)
            });
            segments.push(ManifestSegment {
                segment_index,
                video: self
                    .current(pool, video)
                    .iter()
                    .map(|&id| pool.path(id))
                    .collect(),
                danmu: Vec::new(),
                paired: made.iter().map(|&id| pool.path(id)).collect(),
            });
            batch.extend(made);
        }
        (batch, segments)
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
        } else if recording.pairs.is_empty() {
            Some(StageDisabledReason::NoChatFiles)
        } else {
            None
        };

        let mut handed_on: Vec<usize> = Vec::new();
        let invocations = match stage {
            _ if disabled_reason.is_some() => 0,
            Stage::Segment => {
                for &root in &recording.roots {
                    let run = sim.run_stage(&plan, &[root], &mut accumulators);
                    let outputs = if run.failed && run.outputs.is_empty() {
                        vec![root]
                    } else {
                        run.outputs
                    };
                    handed_on.extend(&outputs);
                    recording.current.insert(root, outputs);
                }
                recording.has_video = recording.videos.is_empty()
                    || recording
                        .videos
                        .iter()
                        .any(|&video| !recording.current(&sim.pool, video).is_empty());
                recording.roots.len()
            }
            Stage::Paired => {
                // Only a pair whose video and chat both still have files runs
                // (matching `SessionState::try_trigger_paired`).
                let mut count = 0;
                for &(video, chat) in &recording.pairs {
                    let mut inputs = recording.current(&sim.pool, video);
                    let of_chat = recording.current(&sim.pool, chat);
                    if inputs.is_empty() || of_chat.is_empty() {
                        continue;
                    }
                    inputs.extend(of_chat);
                    let run = sim.run_stage(&plan, &inputs, &mut accumulators);
                    handed_on.extend(&run.outputs);
                    recording.made_with_chat.insert(video, run.outputs);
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
                    sim.manifest = Some(PipelineInputManifest::new(
                        ctx.session_id.as_str(),
                        ctx.streamer_id.as_str(),
                        ManifestScope::Session,
                        segments,
                    ));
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
    let mut destinations = sim.sent;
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
