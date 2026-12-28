//! Stage-fit, settings and data-routing checks for a resolved workflow
//! definition.
//!
//! The checks compare each step's [`ProcessorContract`] with the kinds of
//! file that can reach it: a root step gets what its stage delivers, and every
//! other step gets what its parents hand on, as their [`FileFlow`] says. They
//! only warn or inform; DAG creation never refuses a definition because of them.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use srec_core::domain::processor::{
    FileFlow, FileKind, MadeFrom, Needs, ProcessorContract, Produces, Removal, SkipReason, Stage,
    StepDestination, Tool, WrittenFile, expand_placeholders_at,
};
use srec_sqlite::models::job::{DagPipelineDefinition, PipelineStep};

use crate::processors::{ConfigProblem, Processor, ProcessorType};

/// What a validation issue is about. Clients key their localised text on it
/// and fall back to the issue's English `message` for codes they do not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationIssueCode {
    /// The step cannot do its work at this stage.
    StageMismatch,
    /// None of the kinds the step works on can reach it.
    InputKindUnavailable,
    /// An upload gets only derived files (thumbnails, subtitles, archives)
    /// and never the recording's video.
    UploadReceivesDerivativeOnly,
    /// Every step before it hands nothing on.
    ReceivesNothing,
    /// At the segment stage, a root step passes over some of the files the
    /// pipeline also runs for.
    SkipsOtherKind,
    /// A program the step runs is not installed.
    ToolNotFound,
    /// The step removes files while one that need not be done by then still
    /// reads them.
    DeletesWhileRead,
    /// The step needs a file that one not sure to run before it makes.
    NeededFileNotAwaited,
    /// A `strm` step's link has a date in it that can differ from the one in
    /// the folder the upload writes to.
    LinkDateMismatch,
    /// The step's settings cannot be read, so its job will fail.
    SettingsInvalid,
    /// The step's settings cannot be read, so it runs with the defaults.
    SettingsIgnored,
    /// A setting the step cannot work without is missing.
    SettingMissing,
    /// The step makes a video, but the stage hands only other files to the
    /// next one.
    VideoNotHandedOn,
    /// The stage takes the recording in and hands only files made from it to
    /// the next one.
    RecordingNotHandedOn,
    /// The step also sends its files to the next stage, but a step after it
    /// deletes or moves them away.
    HandedOnFileRemoved,
    /// The step deletes or moves files away even when the optional upload or
    /// copy before it failed.
    RemovesAfterFailedCopy,
    /// Another step gives its outputs the same names and replaces them.
    OutputNameClash,
}

/// Whether an issue counts as a warning or is a muted note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueSeverity {
    Warning,
    Info,
}

/// The values a client needs to describe or fix an issue. Empty fields are
/// left out of the JSON.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationIssueParams {
    /// Where to move a step that does not fit its stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_stage: Option<Stage>,
    /// The file kinds the issue is about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<FileKind>,
    /// The missing program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<Tool>,
    /// The other steps the issue is about: those whose outputs the step
    /// receives, the steps that read the files it removes for
    /// `deletes_while_read`, the step that removes the files for
    /// `handed_on_file_removed`, the optional step for
    /// `removes_after_failed_copy`, the step that makes the file for
    /// `needed_file_not_awaited`, and the clashing step for
    /// `output_name_clash`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upstream: Vec<String>,
    /// The name of the missing setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setting: Option<String>,
    /// Why the settings cannot be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// A problem found in a workflow definition that does not stop it from
/// running.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationIssue {
    pub code: ValidationIssueCode,
    pub severity: IssueSeverity,
    /// The step of the submitted definition the issue is about. A step inside
    /// an embedded workflow is reported as the workflow step that embeds it.
    pub step_id: Option<String>,
    pub params: ValidationIssueParams,
    /// English description, for API clients without their own text.
    pub message: String,
}

impl ValidationIssue {
    pub(super) fn warning(
        code: ValidationIssueCode,
        step_id: &str,
        params: ValidationIssueParams,
        message: String,
    ) -> Self {
        Self {
            code,
            severity: IssueSeverity::Warning,
            step_id: Some(step_id.to_owned()),
            params,
            message,
        }
    }
}

/// What the processor behind a resolved step says about it, with the step's
/// config applied.
#[derive(Debug, Clone)]
pub(crate) struct StepProcessor {
    /// The processor's own name, whichever of its job types the step uses.
    pub name: &'static str,
    pub contract: ProcessorContract,
    /// The kinds it works on; empty means any.
    pub accepts: Vec<FileKind>,
    /// Whether it does its work even when it receives no files.
    pub runs_without_inputs: bool,
    /// Whether it uploads to a remote (rclone, Rship, a netdisk).
    pub uploads: bool,
    pub flow: FileFlow,
    pub written: Option<WrittenFile>,
    pub destination: Option<StepDestination>,
    /// Why it passes over a file of a kind it does not work on.
    skip_reasons: HashMap<FileKind, SkipReason>,
    pub config_problem: Option<ConfigProblem>,
}

impl StepProcessor {
    pub(super) fn of(processor: &dyn Processor, config: &serde_json::Value) -> Self {
        Self {
            name: canonical_name(processor),
            contract: processor.contract(),
            accepts: processor.accepted_kinds(config),
            runs_without_inputs: processor.runs_without_inputs(config),
            uploads: processor.processor_type() == ProcessorType::Upload,
            flow: processor.file_flow(config),
            written: processor.written_file(config),
            destination: processor.destination(config),
            skip_reasons: FileKind::ALL
                .into_iter()
                .map(|kind| (kind, processor.skip_reason(kind)))
                .collect(),
            config_problem: processor.config_problem(config),
        }
    }

    /// Whether it can use a file of `kind`.
    pub(super) fn accepts_kind(&self, kind: FileKind) -> bool {
        self.accepts.is_empty() || self.accepts.contains(&kind)
    }

    pub(super) fn skip_reason(&self, kind: FileKind) -> SkipReason {
        self.skip_reasons
            .get(&kind)
            .copied()
            .unwrap_or(SkipReason::WrongKind)
    }

    /// What it adds to the name of the file it makes another from, or the path it
    /// writes to instead.
    fn output_ending(&self) -> Option<String> {
        let written = self.written.as_ref()?;
        Some(match (&written.path, &written.ext) {
            (Some(path), _) => path.clone(),
            (None, Some(ext)) => format!("…{}.{ext}", written.suffix),
            (None, None) => format!("…{}", written.suffix),
        })
    }

    /// Whether the steps after it get files it made or copied, rather than the
    /// ones it received.
    pub(super) fn writes_files(&self) -> bool {
        self.written.is_some()
            || self
                .destination
                .as_ref()
                .is_some_and(|destination| destination.hands_on_copies)
    }

    /// Whether it puts copies of its inputs somewhere else.
    fn copies_away(&self) -> bool {
        self.destination
            .as_ref()
            .is_some_and(|destination| destination.remote || destination.hands_on_copies)
    }
}

/// A processor's first job type is its name; the rest are aliases.
pub(super) fn canonical_name(processor: &dyn Processor) -> &'static str {
    processor
        .job_types()
        .first()
        .copied()
        .unwrap_or_else(|| processor.name())
}

/// The links between a definition's steps, by their position in its step list.
pub(super) struct StepGraph {
    pub parents: Vec<Vec<usize>>,
    pub dependents: Vec<Vec<usize>>,
    /// Every step, each after all of its parents.
    pub order: Vec<usize>,
}

impl StepGraph {
    pub(super) fn of(dag: &DagPipelineDefinition) -> Self {
        Self::new(
            dag.steps
                .iter()
                .map(|step| (step.id.as_str(), step.depends_on.as_slice())),
        )
    }

    /// Build the graph of `steps`, given as their ids and dependencies. A
    /// dependency on a step that is not listed is left out.
    pub(super) fn new<'a>(steps: impl Iterator<Item = (&'a str, &'a [String])>) -> Self {
        let steps: Vec<(&str, &[String])> = steps.collect();
        let index: HashMap<&str, usize> = steps
            .iter()
            .enumerate()
            .map(|(i, (id, _))| (*id, i))
            .collect();
        let parents: Vec<Vec<usize>> = steps
            .iter()
            .map(|(_, depends_on)| {
                depends_on
                    .iter()
                    .filter_map(|parent| index.get(parent.as_str()).copied())
                    .collect()
            })
            .collect();
        let mut dependents = vec![Vec::new(); steps.len()];
        for (i, parents) in parents.iter().enumerate() {
            for &parent in parents {
                dependents[parent].push(i);
            }
        }
        let mut remaining: Vec<usize> = parents.iter().map(Vec::len).collect();
        let mut order: Vec<usize> = (0..steps.len()).filter(|&i| remaining[i] == 0).collect();
        let mut head = 0;
        while head < order.len() {
            let node = order[head];
            head += 1;
            for &child in &dependents[node] {
                remaining[child] -= 1;
                if remaining[child] == 0 {
                    order.push(child);
                }
            }
        }
        Self {
            parents,
            dependents,
            order,
        }
    }

    /// Every step that finishes before step `i` may start.
    pub(super) fn ancestors(&self, i: usize) -> HashSet<usize> {
        let mut ancestors = HashSet::new();
        let mut queue = self.parents[i].clone();
        while let Some(current) = queue.pop() {
            if ancestors.insert(current) {
                queue.extend(&self.parents[current]);
            }
        }
        ancestors
    }
}

type Kinds = BTreeSet<FileKind>;

/// The kinds a step hands on when it receives `received`.
fn output_kinds(processor: &StepProcessor, received: &Kinds) -> Kinds {
    let flow = &processor.flow;
    let accepted: Kinds = received
        .iter()
        .copied()
        .filter(|kind| processor.accepts_kind(*kind))
        .collect();
    let mut out = Kinds::new();
    if !accepted.is_empty() {
        match flow.produces {
            Produces::SameKind | Produces::Passthrough => out.extend(&accepted),
            Produces::Kinds(kinds) => out.extend(kinds),
            Produces::Nothing => {}
            Produces::Unknown => out.extend(FileKind::ALL),
        }
    }
    if flow.passes_on_skipped {
        out.extend(received.difference(&accepted));
    }
    if flow.passes_inputs {
        out.extend(
            received
                .iter()
                .filter(|&&kind| flow.withholds != Some(kind)),
        );
    }
    out
}

fn kind_list(kinds: &[FileKind]) -> String {
    kinds
        .iter()
        .map(|kind| kind.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn quoted(ids: &[String]) -> String {
    ids.iter()
        .map(|id| format!("'{id}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Maps a step of the resolved definition back to the step of the submitted
/// one it came from. Workflow expansion names an embedded step
/// `{workflow_step}__{inner}`, so a step that was not submitted belongs to
/// the longest submitted id that prefixes it that way.
pub(super) struct SubmittedIds(Vec<String>);

impl SubmittedIds {
    pub(super) fn new(submitted: &DagPipelineDefinition) -> Self {
        Self(submitted.steps.iter().map(|step| step.id.clone()).collect())
    }

    pub(super) fn of(&self, resolved_id: &str) -> String {
        if self.0.iter().any(|id| id == resolved_id) {
            return resolved_id.to_owned();
        }
        self.0
            .iter()
            .filter(|id| {
                resolved_id
                    .strip_prefix(id.as_str())
                    .is_some_and(|rest| rest.starts_with("__"))
            })
            .max_by_key(|id| id.len())
            .cloned()
            .unwrap_or_else(|| resolved_id.to_owned())
    }
}

/// The stages every checked step fits, in [`Stage::ALL`] order.
pub(super) fn compatible_stages(processors: &[StepProcessor]) -> Vec<Stage> {
    Stage::ALL
        .into_iter()
        .filter(|stage| {
            processors
                .iter()
                .all(|p| !p.contract.checked || p.contract.fits(*stage))
        })
        .collect()
}

/// Whether `template` expands differently at two times that share no field.
fn has_time_tokens(template: &str) -> bool {
    let at = |timestamp_ms| {
        expand_placeholders_at(template, "", "", None, None, None, Some(timestamp_ms))
    };
    at(0) != at(1_700_000_000_000)
}

/// Warn about each `strm` step whose dated link no upload in `dag` is sure to
/// match. Every step's job is created at its own time, so two steps expand
/// their time tokens alike only when both use the session's start.
fn link_date_issues(
    dag: &DagPipelineDefinition,
    processors: &[StepProcessor],
    ids: &SubmittedIds,
) -> Vec<ValidationIssue> {
    let text = |config: &serde_json::Value, key: &str| {
        config
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let mut dated_uploads = Vec::new();
    let mut dated_links = Vec::new();
    for (step, processor) in dag.steps.iter().zip(processors) {
        let PipelineStep::Inline { config, .. } = &step.step else {
            continue;
        };
        let anchor = text(config, "time_anchor");
        if processor.name == "strm" {
            if text(config, "content").is_some_and(|content| has_time_tokens(&content)) {
                let from_start = anchor.is_none_or(|anchor| anchor == "session_start");
                dated_links.push((&step.id, from_start));
            }
        } else if processor.uploads
            && processor
                .destination
                .as_ref()
                .and_then(|destination| destination.template.as_deref())
                .is_some_and(has_time_tokens)
        {
            let from_start = anchor.is_some_and(|anchor| anchor == "session_start");
            dated_uploads.push((step.id.clone(), from_start));
        }
    }
    if dated_uploads.is_empty() {
        return Vec::new();
    }
    let upload_from_start = dated_uploads.iter().any(|(_, from_start)| *from_start);
    let uploads: Vec<String> = dated_uploads.into_iter().map(|(id, _)| id).collect();
    dated_links
        .into_iter()
        .filter(|(_, from_start)| !(*from_start && upload_from_start))
        .map(|(id, _)| {
            ValidationIssue::warning(
                ValidationIssueCode::LinkDateMismatch,
                &ids.of(id),
                ValidationIssueParams::default(),
                format!(
                    "Step '{id}' can write a link with a different date than the folder of {}; set time_anchor to session_start on both steps",
                    quoted(&uploads)
                ),
            )
        })
        .collect()
}

/// Where a definition runs, as far as its caller knows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DagPlacement {
    pub stage: Option<Stage>,
    /// Whether a later stage has steps that use what this one hands on.
    pub feeds_later_stage: Option<bool>,
}

impl From<Option<Stage>> for DagPlacement {
    fn from(stage: Option<Stage>) -> Self {
        Self {
            stage,
            feeds_later_stage: None,
        }
    }
}

/// The kinds of file that reach and leave every step.
struct KindFlow {
    received: Vec<Kinds>,
    outputs: Vec<Kinds>,
    /// Steps that are not checked or follow one, which could receive anything.
    exempt: Vec<bool>,
}

impl KindFlow {
    /// Follow `arrivals` through the steps, with the step at `failed` failing
    /// and the workflow going on without it.
    fn trace(
        graph: &StepGraph,
        processors: &[StepProcessor],
        arrivals: &Kinds,
        failed: Option<usize>,
    ) -> Self {
        let mut flow = Self {
            received: vec![Kinds::new(); processors.len()],
            outputs: vec![Kinds::new(); processors.len()],
            exempt: vec![false; processors.len()],
        };
        for &i in &graph.order {
            let parents = &graph.parents[i];
            let processor = &processors[i];
            let received: Kinds = if parents.is_empty() {
                arrivals.clone()
            } else {
                parents
                    .iter()
                    .flat_map(|&parent| flow.outputs[parent].iter().copied())
                    .collect()
            };
            flow.exempt[i] =
                !processor.contract.checked || parents.iter().any(|&parent| flow.exempt[parent]);
            flow.outputs[i] = if failed == Some(i) {
                if processor.flow.hands_on_inputs_after_failure() {
                    received.clone()
                } else {
                    Kinds::new()
                }
            } else if flow.exempt[i] {
                FileKind::ALL.into_iter().collect()
            } else {
                output_kinds(processor, &received)
            };
            flow.received[i] = received;
        }
        flow
    }
}

/// The steps that get files of `kinds` that `first` receive: those, and the
/// dependents of every step among them that hands such a file on unchanged.
fn receivers(
    graph: &StepGraph,
    processors: &[StepProcessor],
    first: &[usize],
    kinds: &Kinds,
) -> Vec<usize> {
    let mut found = BTreeSet::new();
    let mut queue = first.to_vec();
    while let Some(step) = queue.pop() {
        if !found.insert(step) {
            continue;
        }
        let flow = &processors[step].flow;
        let unchanged = |kind: &FileKind| {
            let accepted = processors[step].accepts_kind(*kind);
            if accepted && flow.removes_kind(*kind) {
                return false;
            }
            (flow.passes_inputs && flow.withholds != Some(*kind))
                || if accepted {
                    flow.produces == Produces::Passthrough
                } else {
                    flow.passes_on_skipped
                }
        };
        if kinds.iter().any(unchanged) {
            queue.extend(&graph.dependents[step]);
        }
    }
    found.into_iter().collect()
}

/// Whether the step takes files of one of `kinds` away.
fn removes_any(processor: &StepProcessor, kinds: &Kinds) -> bool {
    processor.flow.removes == Removal::Always
        && kinds.iter().any(|kind| processor.accepts_kind(*kind))
}

/// The settings of each step that its job cannot use.
fn settings_issues(
    dag: &DagPipelineDefinition,
    processors: &[StepProcessor],
    ids: &SubmittedIds,
) -> Vec<ValidationIssue> {
    dag.steps
        .iter()
        .zip(processors)
        .filter_map(|(step, processor)| {
            let (code, params, message) = match processor.config_problem.clone()? {
                ConfigProblem::Invalid(detail) => (
                    ValidationIssueCode::SettingsInvalid,
                    ValidationIssueParams {
                        detail: Some(detail.clone()),
                        ..Default::default()
                    },
                    format!(
                        "Step '{}' will fail: its settings cannot be read ({detail})",
                        step.id
                    ),
                ),
                ConfigProblem::Ignored(detail) => (
                    ValidationIssueCode::SettingsIgnored,
                    ValidationIssueParams {
                        detail: Some(detail.clone()),
                        ..Default::default()
                    },
                    format!(
                        "Step '{}' runs with the default settings: its own cannot be read ({detail})",
                        step.id
                    ),
                ),
                ConfigProblem::Missing(setting) => (
                    ValidationIssueCode::SettingMissing,
                    ValidationIssueParams {
                        setting: Some(setting.to_owned()),
                        ..Default::default()
                    },
                    format!("Step '{}' will fail: it has no '{setting}'", step.id),
                ),
            };
            Some(ValidationIssue::warning(
                code,
                &ids.of(&step.id),
                params,
                message,
            ))
        })
        .collect()
}

/// Warn about steps that read the same files and give their outputs the same
/// names, so the one that finishes last replaces the other's.
fn output_name_issues(
    dag: &DagPipelineDefinition,
    graph: &StepGraph,
    processors: &[StepProcessor],
    ids: &SubmittedIds,
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    for (i, processor) in processors.iter().enumerate() {
        let Some(ending) = processor.output_ending() else {
            continue;
        };
        let clashing = (0..i).find(|&other| {
            processors[other].output_ending().as_ref() == Some(&ending)
                && if graph.parents[i].is_empty() {
                    graph.parents[other].is_empty()
                } else {
                    graph.parents[i]
                        .iter()
                        .any(|parent| graph.parents[other].contains(parent))
                }
        });
        if let Some(other) = clashing {
            issues.push(ValidationIssue::warning(
                ValidationIssueCode::OutputNameClash,
                &ids.of(&dag.steps[i].id),
                ValidationIssueParams {
                    upstream: vec![ids.of(&dag.steps[other].id)],
                    ..Default::default()
                },
                format!(
                    "Steps '{}' and '{}' name their files alike ('{ending}'), so one replaces the other's",
                    dag.steps[other].id, dag.steps[i].id
                ),
            ));
        }
    }
    issues
}

/// Warn about a step that works on each file together with another, such as a
/// burn-in with subtitles, when a step not ordered before it makes the other.
/// At a stage it does not fit, waiting would not help either.
fn needed_file_issues(
    dag: &DagPipelineDefinition,
    graph: &StepGraph,
    processors: &[StepProcessor],
    stage: Option<Stage>,
    flow: &KindFlow,
    ids: &SubmittedIds,
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    for (i, processor) in processors.iter().enumerate() {
        let Some(MadeFrom::EachWith(partner)) =
            processor.written.as_ref().map(|written| written.made_from)
        else {
            continue;
        };
        let kind = FileKind::of_extension(partner.ext);
        let fits = stage.is_none_or(|stage| processor.contract.fits(stage));
        if !fits || flow.exempt[i] || flow.received[i].contains(&kind) {
            continue;
        }
        let ancestors = graph.ancestors(i);
        let maker = (0..processors.len()).find(|&other| {
            let makes = matches!(processors[other].flow.produces, Produces::Kinds(kinds) if kinds.contains(&kind));
            makes && other != i && !ancestors.contains(&other)
        });
        if let Some(maker) = maker {
            let (step, maker) = (&dag.steps[i].id, &dag.steps[maker].id);
            issues.push(ValidationIssue::warning(
                ValidationIssueCode::NeededFileNotAwaited,
                &ids.of(step),
                ValidationIssueParams {
                    kinds: vec![kind],
                    upstream: other_ids(ids, step, [maker]),
                    ..Default::default()
                },
                format!(
                    "Step '{step}' needs the {} files that '{maker}' makes but does not wait for them; make it depend on '{maker}'",
                    kind.as_str()
                ),
            ));
        }
    }
    issues
}

/// Warn about a step that removes a file while one not ordered before it reads
/// the same file. This is about files that a step in between hands on
/// unchanged; steps with a parent in common are checked with the definition.
fn removal_race_issues(
    dag: &DagPipelineDefinition,
    graph: &StepGraph,
    processors: &[StepProcessor],
    arrivals: &Kinds,
    flow: &KindFlow,
    ids: &SubmittedIds,
) -> Vec<ValidationIssue> {
    let roots: Vec<usize> = (0..processors.len())
        .filter(|&i| graph.parents[i].is_empty())
        .collect();
    let handed_on = std::iter::once((&roots, arrivals)).chain(
        (0..processors.len())
            .filter(|&i| !flow.exempt[i])
            .map(|i| (&graph.dependents[i], &flow.outputs[i])),
    );
    // Who gets each group of files, one kind at a time.
    let groups: Vec<(FileKind, Vec<usize>)> = handed_on
        .flat_map(|(first, kinds)| {
            kinds.iter().map(|&kind| {
                let getters = receivers(graph, processors, first, &Kinds::from([kind]));
                (kind, getters)
            })
        })
        .collect();

    let mut issues = Vec::new();
    for (remover, processor) in processors.iter().enumerate() {
        if flow.exempt[remover] || processor.flow.removes == Removal::Never {
            continue;
        }
        let ancestors = graph.ancestors(remover);
        let shares_parent = |other: usize| {
            let (own, others) = (&graph.parents[remover], &graph.parents[other]);
            (own.is_empty() && others.is_empty())
                || own.iter().any(|parent| others.contains(parent))
        };
        let readers: BTreeSet<usize> = groups
            .iter()
            .filter(|(kind, getters)| {
                processor.accepts_kind(*kind)
                    && processor.flow.removes_kind(*kind)
                    && getters.contains(&remover)
            })
            .flat_map(|(kind, getters)| {
                getters
                    .iter()
                    .copied()
                    .filter(|&other| processors[other].accepts_kind(*kind))
            })
            .filter(|&other| {
                other != remover
                    && !flow.exempt[other]
                    && !ancestors.contains(&other)
                    && !shares_parent(other)
            })
            .collect();
        if readers.is_empty() {
            continue;
        }
        let step_id = &dag.steps[remover].id;
        let readers: Vec<String> = readers
            .into_iter()
            .map(|reader| dag.steps[reader].id.clone())
            .collect();
        let names = quoted(&readers);
        issues.push(ValidationIssue::warning(
            ValidationIssueCode::DeletesWhileRead,
            &ids.of(step_id),
            ValidationIssueParams {
                upstream: other_ids(ids, step_id, &readers),
                ..Default::default()
            },
            format!(
                "Step '{step_id}' removes files that {names} may still need; make it depend on {names}"
            ),
        ));
    }
    issues
}

/// Warn about a step that deletes or moves files an optional upload or copy
/// before it was to save, when it gets them even after that step failed.
fn failed_copy_issues(
    dag: &DagPipelineDefinition,
    graph: &StepGraph,
    processors: &[StepProcessor],
    arrivals: &Kinds,
    normal: &KindFlow,
    ids: &SubmittedIds,
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    for (copy, step) in dag.steps.iter().enumerate() {
        if !step.continue_on_failure || !processors[copy].copies_away() {
            continue;
        }
        let failed = KindFlow::trace(graph, processors, arrivals, Some(copy));
        for (remover, processor) in processors.iter().enumerate() {
            let still_received: Kinds = failed.received[remover]
                .intersection(&normal.received[copy])
                .copied()
                .collect();
            if !failed.exempt[remover]
                && removes_any(processor, &still_received)
                && graph.ancestors(remover).contains(&copy)
            {
                let remover = &dag.steps[remover].id;
                issues.push(ValidationIssue::warning(
                    ValidationIssueCode::RemovesAfterFailedCopy,
                    &ids.of(remover),
                    ValidationIssueParams {
                        upstream: vec![ids.of(&step.id)],
                        ..Default::default()
                    },
                    format!(
                        "Step '{remover}' removes files even when '{}' failed to save them; let it take its files from '{}' alone, or do not let that step fail quietly",
                        step.id, step.id
                    ),
                ));
            }
        }
    }
    issues
}

/// Check what `dag` hands to the stage after it: a video that stays behind,
/// and files sent on that a later step takes away.
fn handover_issues(
    dag: &DagPipelineDefinition,
    graph: &StepGraph,
    processors: &[StepProcessor],
    placement: DagPlacement,
    flow: &KindFlow,
    ids: &SubmittedIds,
) -> Vec<ValidationIssue> {
    let Some(stage @ (Stage::Segment | Stage::Paired)) = placement.stage else {
        return Vec::new();
    };
    let severity = match placement.feeds_later_stage {
        Some(false) => return Vec::new(),
        Some(true) => IssueSeverity::Warning,
        // Nothing may be waiting for these files.
        None => IssueSeverity::Info,
    };
    let step_id = |i: usize| dag.steps[i].id.as_str();
    let is_output: Vec<bool> = (0..dag.steps.len())
        .map(|i| graph.dependents[i].is_empty() || dag.steps[i].pass_to_next_stage)
        .collect();
    let mut issues = Vec::new();

    for i in 0..dag.steps.len() {
        if !dag.steps[i].pass_to_next_stage || flow.exempt[i] {
            continue;
        }
        let remover = receivers(graph, processors, &graph.dependents[i], &flow.outputs[i])
            .into_iter()
            .find(|&step| {
                let processor = &processors[step];
                processor.flow.removes != Removal::Never
                    && flow.outputs[i]
                        .iter()
                        .any(|kind| processor.accepts_kind(*kind))
            });
        if let Some(remover) = remover {
            issues.push(ValidationIssue {
                code: ValidationIssueCode::HandedOnFileRemoved,
                severity,
                step_id: Some(ids.of(step_id(i))),
                params: ValidationIssueParams {
                    upstream: vec![ids.of(step_id(remover))],
                    ..Default::default()
                },
                message: format!(
                    "Step '{}' also sends its files to the next stage, but '{}' removes them first",
                    step_id(i),
                    step_id(remover)
                ),
            });
        }
    }

    let handed_on: Kinds = (0..dag.steps.len())
        .filter(|&i| is_output[i])
        .flat_map(|i| flow.outputs[i].iter().copied())
        .collect();
    let has_video = |i: usize| flow.outputs[i].contains(&FileKind::Video);
    if handed_on.is_empty() || handed_on.contains(&FileKind::Video) {
        return issues;
    }
    let handed_on: Vec<FileKind> = handed_on.into_iter().collect();
    let video = Kinds::from([FileKind::Video]);

    // Whether a video the step hands on was made in this stage.
    let mut makes_video = vec![false; dag.steps.len()];
    for &i in &graph.order {
        let new = match processors[i].flow.produces {
            Produces::SameKind => true,
            Produces::Kinds(kinds) => kinds.contains(&FileKind::Video),
            Produces::Passthrough | Produces::Nothing | Produces::Unknown => false,
        };
        makes_video[i] =
            has_video(i) && (new || graph.parents[i].iter().any(|&parent| makes_video[parent]));
    }
    let mut takes_video = false;
    for i in 0..dag.steps.len() {
        if graph.parents[i].is_empty() && removes_any(&processors[i], &video) {
            takes_video = true;
        }
        // A stage after the paired one has the recording already.
        if !has_video(i)
            || (stage == Stage::Paired && !makes_video[i])
            || graph.dependents[i].iter().any(|&next| has_video(next))
        {
            continue;
        }
        takes_video = true;
        let removed = receivers(graph, processors, &graph.dependents[i], &video)
            .into_iter()
            .any(|step| removes_any(&processors[step], &video));
        if !removed {
            issues.push(ValidationIssue {
                code: ValidationIssueCode::VideoNotHandedOn,
                severity,
                step_id: Some(ids.of(step_id(i))),
                params: ValidationIssueParams {
                    kinds: handed_on.clone(),
                    ..Default::default()
                },
                message: format!(
                    "The video of step '{}' does not reach the next stage, which gets only {} files; turn on pass_to_next_stage for the step to send it too",
                    step_id(i),
                    kind_list(&handed_on)
                ),
            });
        }
    }
    if stage == Stage::Segment
        && !takes_video
        && let Some(last) = (0..dag.steps.len()).rev().find(|&i| is_output[i])
    {
        issues.push(ValidationIssue {
            code: ValidationIssueCode::RecordingNotHandedOn,
            severity,
            step_id: Some(ids.of(step_id(last))),
            params: ValidationIssueParams {
                kinds: handed_on.clone(),
                ..Default::default()
            },
            message: format!(
                "The recording does not reach the next stage, which gets only the {} files made here",
                kind_list(&handed_on)
            ),
        });
    }
    issues
}

/// Check how files flow through `dag` at `placement` (every kind arrives when
/// its stage is not known). `dag` has been resolved to inline steps, whose
/// processors are `processors`, and passed the structural checks, so it has no
/// cycles and every dependency exists.
pub(super) fn lint(
    dag: &DagPipelineDefinition,
    processors: &[StepProcessor],
    placement: DagPlacement,
    ids: &SubmittedIds,
) -> Vec<ValidationIssue> {
    let stage = placement.stage;
    let arrivals: Kinds = match stage {
        Some(stage) => stage.arrival_kinds().iter().copied().collect(),
        None => FileKind::ALL.into_iter().collect(),
    };
    let graph = StepGraph::of(dag);
    let flow = KindFlow::trace(&graph, processors, &arrivals, None);
    let hands_on_nothing = |i: usize| {
        let flow = &processors[i].flow;
        flow.produces == Produces::Nothing && !flow.passes_inputs
    };

    let mut issues = settings_issues(dag, processors, ids);
    for &i in &graph.order {
        let step = &dag.steps[i];
        let StepProcessor {
            contract,
            accepts,
            uploads,
            ..
        } = &processors[i];
        let parents = &graph.parents[i];
        let received = &flow.received[i];

        let step_id = ids.of(&step.id);
        if let Some(stage) = stage
            && let Some(suggested) = contract.suggested_stage(stage)
        {
            let needs = match contract.needs {
                Needs::AllParts => "all parts of the stream together",
                _ => "a video together with its chat",
            };
            issues.push(ValidationIssue::warning(
                ValidationIssueCode::StageMismatch,
                &step_id,
                ValidationIssueParams {
                    suggested_stage: Some(suggested),
                    kinds: accepts.clone(),
                    ..Default::default()
                },
                format!(
                    "Step '{}' needs {needs}, which a {} pipeline never delivers; it can run in the {} pipeline",
                    step.id,
                    stage.as_str(),
                    suggested.as_str()
                ),
            ));
        }
        if stage == Some(Stage::Segment) && parents.is_empty() {
            let skipped = contract.skips_at_segment_with(accepts);
            // A step that can use none of the files gets a warning below.
            if !skipped.is_empty()
                && received
                    .iter()
                    .any(|kind| processors[i].accepts_kind(*kind))
            {
                issues.push(ValidationIssue {
                    code: ValidationIssueCode::SkipsOtherKind,
                    severity: IssueSeverity::Info,
                    step_id: Some(step_id.clone()),
                    params: ValidationIssueParams {
                        kinds: skipped.clone(),
                        ..Default::default()
                    },
                    message: format!(
                        "Step '{}' skips {} files, which this pipeline also runs for",
                        step.id,
                        kind_list(&skipped)
                    ),
                });
            }
        }
        // A command may use any file, unless its step is set to some kinds.
        let uses_anything = !contract.checked && accepts.is_empty();
        if uses_anything || parents.iter().any(|&parent| flow.exempt[parent]) {
            continue;
        }

        let upstream = other_ids(ids, &step.id, &step.depends_on);
        if !parents.is_empty() && parents.iter().all(|&p| hands_on_nothing(p)) {
            issues.push(ValidationIssue::warning(
                ValidationIssueCode::ReceivesNothing,
                &step_id,
                ValidationIssueParams {
                    upstream,
                    ..Default::default()
                },
                format!(
                    "Step '{}' receives no files: {} hand nothing on",
                    step.id,
                    quoted(&step.depends_on)
                ),
            ));
            continue;
        }
        // Nothing arrives because an earlier step already gets nothing; that
        // step carries the warning.
        if received.is_empty() {
            continue;
        }
        if !received
            .iter()
            .any(|kind| processors[i].accepts_kind(*kind))
        {
            let from = if parents.is_empty() {
                "the pipeline's inputs".to_owned()
            } else {
                format!("the outputs of {}", quoted(&step.depends_on))
            };
            issues.push(ValidationIssue::warning(
                ValidationIssueCode::InputKindUnavailable,
                &step_id,
                ValidationIssueParams {
                    kinds: accepts.clone(),
                    upstream,
                    ..Default::default()
                },
                format!(
                    "Step '{}' works on {} files, but {} contain none",
                    step.id,
                    kind_list(accepts),
                    from
                ),
            ));
            continue;
        }
        let media = |kind: &FileKind| matches!(kind, FileKind::Video | FileKind::Audio);
        if *uploads && arrivals.contains(&FileKind::Video) && !received.iter().any(media) {
            let derived: Vec<FileKind> = received
                .iter()
                .copied()
                .filter(|kind| {
                    matches!(
                        kind,
                        FileKind::Image | FileKind::Subtitle | FileKind::Archive
                    )
                })
                .collect();
            if !derived.is_empty() {
                issues.push(ValidationIssue::warning(
                    ValidationIssueCode::UploadReceivesDerivativeOnly,
                    &step_id,
                    ValidationIssueParams {
                        kinds: derived.clone(),
                        upstream,
                        ..Default::default()
                    },
                    format!(
                        "Step '{}' uploads only {} files; the recording's video never reaches it",
                        step.id,
                        kind_list(&derived)
                    ),
                ));
            }
        }
    }
    issues.extend(link_date_issues(dag, processors, ids));
    issues.extend(output_name_issues(dag, &graph, processors, ids));
    issues.extend(needed_file_issues(
        dag, &graph, processors, stage, &flow, ids,
    ));
    issues.extend(removal_race_issues(
        dag, &graph, processors, &arrivals, &flow, ids,
    ));
    issues.extend(failed_copy_issues(
        dag, &graph, processors, &arrivals, &flow, ids,
    ));
    issues.extend(handover_issues(
        dag, &graph, processors, placement, &flow, ids,
    ));
    issues
}

/// The submitted steps that `others` came from, without the one `step` did.
fn other_ids<'a>(
    ids: &SubmittedIds,
    step: &str,
    others: impl IntoIterator<Item = &'a String>,
) -> Vec<String> {
    let own = ids.of(step);
    let mut found: Vec<String> = Vec::new();
    for other in others {
        let id = ids.of(other);
        if id != own && !found.contains(&id) {
            found.push(id);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::built_in_processors;
    use serde_json::{Value, json};
    use srec_sqlite::models::job::DagStep;

    fn processors_of(dag: &DagPipelineDefinition) -> Vec<StepProcessor> {
        let registered = built_in_processors(60, None);
        dag.steps
            .iter()
            .map(|step| {
                let PipelineStep::Inline { processor, config } = &step.step else {
                    panic!("only inline steps are used here");
                };
                let runner = registered
                    .iter()
                    .find(|runner| runner.can_process(processor))
                    .unwrap();
                StepProcessor::of(runner.as_ref(), config)
            })
            .collect()
    }

    fn step(id: &str, processor: &str, config: Value, depends_on: &[&str]) -> DagStep {
        DagStep::with_dependencies(
            id,
            PipelineStep::inline(processor, config),
            depends_on.iter().map(|&id| id.to_owned()).collect(),
        )
    }

    /// The findings among `codes`, as `(code, step, other steps)`.
    fn findings(
        steps: Vec<DagStep>,
        placement: DagPlacement,
        codes: &[ValidationIssueCode],
    ) -> Vec<(ValidationIssueCode, String, Vec<String>)> {
        let dag = DagPipelineDefinition::new("test", steps);
        lint(
            &dag,
            &processors_of(&dag),
            placement,
            &SubmittedIds::new(&dag),
        )
        .into_iter()
        .filter(|issue| codes.contains(&issue.code))
        .map(|issue| {
            (
                issue.code,
                issue.step_id.unwrap_or_default(),
                issue.params.upstream,
            )
        })
        .collect()
    }

    /// The frontend checks its own simulation against the same cases, so the
    /// editor and the server agree on what every processor does with files.
    #[test]
    fn processors_hand_on_and_remove_files_as_the_shared_cases_say() {
        #[derive(Deserialize)]
        struct Case {
            processor: String,
            config: Value,
            received: Vec<FileKind>,
            hands_on: Vec<FileKind>,
            removes: bool,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/step_file_flow.json"
        ))
        .unwrap();
        for case in &cases {
            let dag = DagPipelineDefinition::new(
                "case",
                vec![step("step", &case.processor, case.config.clone(), &[])],
            );
            let processor = processors_of(&dag).remove(0);
            let label = format!("{} {}", case.processor, case.config);
            assert_eq!(processor.config_problem, None, "{label}");
            assert_eq!(
                output_kinds(&processor, &case.received.iter().copied().collect()),
                case.hands_on.iter().copied().collect::<Kinds>(),
                "{label}"
            );
            assert_eq!(
                processor.flow.removes != Removal::Never,
                case.removes,
                "{label}"
            );
        }
        for processor in built_in_processors(60, None) {
            for name in processor.job_types() {
                assert!(
                    cases.iter().any(|case| case.processor == name),
                    "no case covers '{name}'"
                );
            }
        }
    }

    #[test]
    fn a_video_that_stays_behind_is_reported_where_it_can_be_sent_on() {
        use ValidationIssueCode::{HandedOnFileRemoved, RecordingNotHandedOn, VideoNotHandedOn};
        let codes = [HandedOnFileRemoved, RecordingNotHandedOn, VideoNotHandedOn];
        let remux = || step("remux", "remux", json!({}), &[]);
        let thumb = |parent: &str| step("thumb", "thumbnail", json!({}), &[parent]);
        let lone_thumb = || step("thumb", "thumbnail", json!({}), &[]);
        let burn = |config: Value| step("burn", "ass_burnin", config, &[]);
        let clean = || step("clean", "delete", json!({}), &["thumb"]);
        let tag = || {
            step(
                "tag",
                "metadata",
                json!({ "remove_input_on_success": true }),
                &["remux"],
            )
        };
        let moved = |parents: &[&str]| {
            step(
                "move",
                "rclone",
                json!({ "operation": "move", "destination_root": "r:/" }),
                parents,
            )
        };
        let (segment, paired) = (Stage::Segment, Stage::Paired);
        let cases = vec![
            // The converted video ends at a thumbnail.
            (
                segment,
                vec![remux(), thumb("remux")],
                vec![(VideoNotHandedOn, "remux", vec![])],
            ),
            (
                segment,
                vec![remux().passing_to_next_stage(), thumb("remux")],
                vec![],
            ),
            // A second branch, or the step itself, hands the video on.
            (segment, vec![remux(), thumb("remux"), tag()], vec![]),
            (segment, vec![remux()], vec![]),
            // Moving the video away is what the workflow is for.
            (
                segment,
                vec![remux(), thumb("remux"), moved(&["remux", "thumb"])],
                vec![],
            ),
            (segment, vec![moved(&[])], vec![]),
            // Only the picture is deleted.
            (segment, vec![remux(), thumb("remux"), clean()], vec![]),
            // No step made a video that could be sent on.
            (
                segment,
                vec![lone_thumb()],
                vec![(RecordingNotHandedOn, "thumb", vec![])],
            ),
            // The stage after a paired one already has the recording.
            (paired, vec![lone_thumb()], vec![]),
            (
                paired,
                vec![burn(json!({ "passthrough_inputs": false })), thumb("burn")],
                vec![(VideoNotHandedOn, "burn", vec![])],
            ),
            (
                segment,
                vec![remux().passing_to_next_stage(), tag()],
                vec![(HandedOnFileRemoved, "remux", vec!["tag"])],
            ),
            (Stage::Session, vec![remux(), thumb("remux")], vec![]),
        ];
        for (stage, steps, expected) in cases {
            let label = format!(
                "{stage:?} {:?}",
                steps.iter().map(|s| &s.id).collect::<Vec<_>>()
            );
            let expected: Vec<_> = expected
                .into_iter()
                .map(|(code, id, other): (_, &str, Vec<&str>)| {
                    (
                        code,
                        id.to_owned(),
                        other.into_iter().map(str::to_owned).collect(),
                    )
                })
                .collect();
            assert_eq!(
                findings(steps.clone(), Some(stage).into(), &codes),
                expected,
                "{label}"
            );
            let unused = DagPlacement {
                stage: Some(stage),
                feeds_later_stage: Some(false),
            };
            assert_eq!(
                findings(steps, unused, &codes),
                [],
                "{label}, nothing follows"
            );
        }
    }

    #[test]
    fn a_step_that_removes_files_after_a_failed_optional_copy_is_reported() {
        let code = ValidationIssueCode::RemovesAfterFailedCopy;
        let remux = || step("remux", "remux", json!({}), &[]);
        let upload = || {
            step(
                "upload",
                "rclone",
                json!({ "destination_root": "r:/" }),
                &["remux"],
            )
        };
        let pack = || step("pack", "compression", json!({}), &["remux"]);
        let delete = |parents: &[&str]| step("delete", "delete", json!({}), parents);
        for (steps, reported) in [
            // The delete gets nothing from the failed upload.
            (
                vec![
                    remux(),
                    upload().continuing_on_failure(),
                    delete(&["upload"]),
                ],
                false,
            ),
            (
                vec![
                    remux(),
                    upload().continuing_on_failure(),
                    delete(&["remux", "upload"]),
                ],
                true,
            ),
            // A failed upload that stops the workflow stops the delete too.
            (vec![remux(), upload(), delete(&["remux", "upload"])], false),
            // Only the archive, which was not to be uploaded, is deleted.
            (
                vec![
                    remux(),
                    pack(),
                    upload().continuing_on_failure(),
                    delete(&["pack", "upload"]),
                ],
                false,
            ),
        ] {
            let expected = if reported {
                vec![(code, "delete".to_owned(), vec!["upload".to_owned()])]
            } else {
                Vec::new()
            };
            assert_eq!(
                findings(steps, Some(Stage::Segment).into(), &[code]),
                expected
            );
        }
    }

    #[test]
    fn a_removal_that_races_a_reader_behind_another_step_is_reported() {
        let code = ValidationIssueCode::DeletesWhileRead;
        let burn = || step("burn", "ass_burnin", json!({}), &[]);
        let burn_after = |parent: &str| step("burn", "ass_burnin", json!({}), &[parent]);
        let thumb = |parents: &[&str]| step("thumb", "thumbnail", json!({}), parents);
        let upload = |parents: &[&str]| {
            step(
                "upload",
                "rclone",
                json!({ "destination_root": "r:/", "operation": "move" }),
                parents,
            )
        };
        for (steps, reported) in [
            // The burn-in hands the recording on, which the upload takes away.
            (vec![burn(), thumb(&["burn"]), upload(&[])], true),
            (vec![burn(), thumb(&["burn"]), upload(&["thumb"])], false),
            // What comes after the upload gets the file that is left, if any.
            (
                vec![upload(&[]), burn_after("upload"), thumb(&["burn"])],
                false,
            ),
            // The remuxed copy is another file.
            (
                vec![
                    step("remux", "remux", json!({}), &[]),
                    thumb(&["remux"]),
                    upload(&[]),
                ],
                false,
            ),
            // Only chat is handed on, which the upload does not get.
            (
                vec![
                    step("remux", "remux", json!({}), &[]),
                    thumb(&["remux"]),
                    step("probe", "metadata", json!({}), &["thumb"]),
                    upload(&["remux"]),
                ],
                false,
            ),
        ] {
            let names: Vec<String> = steps.iter().map(|step| step.id.clone()).collect();
            let found = findings(steps, Some(Stage::Paired).into(), &[code]);
            let expected = if reported {
                vec![(code, "upload".to_owned(), vec!["thumb".to_owned()])]
            } else {
                Vec::new()
            };
            assert_eq!(found, expected, "{names:?}");
        }
    }

    #[test]
    fn a_burn_in_that_does_not_wait_for_its_subtitles_is_reported() {
        let code = ValidationIssueCode::NeededFileNotAwaited;
        let subtitles = || step("subtitles", "danmaku_factory", json!({}), &[]);
        let burn = |parents: &[&str]| step("burn", "ass_burnin", json!({}), parents);
        let missed = || vec![(code, "burn".to_owned(), vec!["subtitles".to_owned()])];
        for (steps, expected) in [
            (vec![subtitles(), burn(&[])], missed()),
            (vec![subtitles(), burn(&["subtitles"])], Vec::new()),
            // Subtitles from an earlier stage lie next to the video.
            (vec![burn(&[])], Vec::new()),
        ] {
            assert_eq!(
                findings(steps, Some(Stage::Paired).into(), &[code]),
                expected
            );
        }
        // Here it never gets a video with its chat, whatever it waits for.
        let steps = vec![subtitles(), burn(&[])];
        assert_eq!(findings(steps, Some(Stage::Segment).into(), &[code]), []);
    }

    #[test]
    fn settings_a_job_cannot_use_and_clashing_names_are_reported() {
        use ValidationIssueCode::{
            OutputNameClash, SettingMissing, SettingsIgnored, SettingsInvalid,
        };
        let codes = [
            OutputNameClash,
            SettingMissing,
            SettingsIgnored,
            SettingsInvalid,
        ];
        let thumb = |id: &str, config| step(id, "thumbnail", config, &[]);
        let expected = |code, id: &str, other: &[&str]| {
            (
                code,
                id.to_owned(),
                other.iter().map(|&id| id.to_owned()).collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            findings(
                vec![
                    step("remux", "remux", json!({ "crf": "high" }), &[]),
                    step("upload", "rclone", json!({}), &["remux"]),
                    step("copy", "copy_move", json!({}), &["remux"]),
                    step("notify", "execute", json!({ "command": 1 }), &["remux"]),
                    thumb("early", json!({ "timestamp_secs": 10 })),
                    thumb("late", json!({ "timestamp_secs": 60 })),
                    thumb(
                        "last",
                        json!({ "timestamp_secs": 90, "filename_suffix": "_90s" })
                    ),
                ],
                None.into(),
                &codes,
            ),
            [
                expected(SettingsIgnored, "remux", &[]),
                expected(SettingMissing, "upload", &[]),
                expected(SettingMissing, "copy", &[]),
                expected(SettingsInvalid, "notify", &[]),
                expected(OutputNameClash, "late", &["early"]),
            ]
        );
    }
}
