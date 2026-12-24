//! Stage-fit and data-routing checks for a resolved workflow definition.
//!
//! The checks compare each step's [`ProcessorContract`] with the kinds of
//! file that can reach it: a root step gets what its stage delivers, and every
//! other step gets what its parents hand on. They only warn or inform; DAG
//! creation never refuses a definition because of them.

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use srec_core::domain::processor::{
    FileKind, Needs, ProcessorContract, Produces, Stage, Tool, expand_placeholders_at,
};
use srec_sqlite::models::job::{DagPipelineDefinition, PipelineStep};

use super::preview::destination_template;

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
    /// The step deletes its sources through an option while a sibling still
    /// reads them.
    DeletesWhileRead,
    /// A `strm` step's link has a date in it that can differ from the one in
    /// the folder the upload writes to.
    LinkDateMismatch,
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
    /// The steps whose outputs the step receives, or sibling steps reading the
    /// same inputs concurrently for `deletes_while_read`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upstream: Vec<String>,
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

/// The processor behind a resolved step, as the checks need it.
#[derive(Debug, Clone, Copy)]
pub(super) struct StepProcessor {
    pub contract: ProcessorContract,
    /// Whether it uploads to a remote (rclone, Rship, Baidu Netdisk).
    pub uploads: bool,
}

/// What a step hands on once its config options are applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct EffectiveProduces {
    pub produces: Produces,
    /// Whether every file it received also goes downstream
    /// (`passthrough_inputs` of `danmaku_factory` and `ass_burnin`).
    pub passes_inputs: bool,
    /// Whether unaccepted kinds pass through unchanged (`passthrough_non_video`
    /// of `merge`, else `contract.passes_on_skipped`).
    pub passes_on_skipped: bool,
}

/// `contract.produces` with the step's config applied: uploads in `move`
/// mode and a Baidu Netdisk upload that removes its sources hand nothing on,
/// `passthrough_inputs` (on by default) hands the received files on, and
/// `merge`'s `passthrough_non_video` controls whether non-video files continue
/// downstream.
pub(super) fn effective_produces(
    processor: &str,
    config: &serde_json::Value,
    contract: &ProcessorContract,
) -> EffectiveProduces {
    let flag = |key: &str| config.get(key).and_then(serde_json::Value::as_bool);
    let operation_is_move = || {
        config
            .get("operation")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|operation| operation.eq_ignore_ascii_case("move"))
    };
    let produces = match processor {
        "rclone" | "upload" | "rship" if operation_is_move() => Produces::Nothing,
        "baidupcs" | "aliyunpan" | "clouddrive2"
            if flag("remove_source_after_upload") == Some(true) =>
        {
            Produces::Nothing
        }
        _ => contract.produces,
    };
    let passes_inputs = match processor {
        "danmaku_factory" | "danmu_to_ass" | "danmu" | "ass_burnin" | "burn_ass"
        | "burn_subtitles" => flag("passthrough_inputs").unwrap_or(true),
        _ => false,
    };
    let passes_on_skipped = match processor {
        "merge" | "concat" | "join" => flag("passthrough_non_video").unwrap_or(true),
        _ => contract.passes_on_skipped,
    };
    EffectiveProduces {
        produces,
        passes_inputs,
        passes_on_skipped,
    }
}

type Kinds = BTreeSet<FileKind>;

/// The kinds a step hands on when it receives `received`.
fn output_kinds(
    contract: &ProcessorContract,
    effective: EffectiveProduces,
    received: &Kinds,
) -> Kinds {
    let accepted: Kinds = received
        .iter()
        .copied()
        .filter(|kind| contract.accepts_kind(*kind))
        .collect();
    let mut out = Kinds::new();
    if !accepted.is_empty() {
        match effective.produces {
            Produces::SameKind | Produces::Passthrough => out.extend(&accepted),
            Produces::Kinds(kinds) => out.extend(kinds),
            Produces::Nothing => {}
            Produces::Unknown => out.extend(FileKind::ALL),
        }
    }
    if effective.passes_on_skipped {
        out.extend(received.difference(&accepted));
    }
    if effective.passes_inputs {
        out.extend(received);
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

/// The stages every checked step of `dag` fits, in [`Stage::ALL`] order.
pub(super) fn compatible_stages(
    dag: &DagPipelineDefinition,
    lookup: &dyn Fn(&str) -> Option<StepProcessor>,
) -> Vec<Stage> {
    Stage::ALL
        .into_iter()
        .filter(|stage| {
            dag.steps.iter().all(|step| match &step.step {
                PipelineStep::Inline { processor, .. } => {
                    lookup(processor).is_none_or(|p| !p.contract.checked || p.contract.fits(*stage))
                }
                _ => true,
            })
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
    lookup: &dyn Fn(&str) -> Option<StepProcessor>,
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
    for step in &dag.steps {
        let PipelineStep::Inline { processor, config } = &step.step else {
            continue;
        };
        let anchor = text(config, "time_anchor");
        if processor == "strm" {
            if text(config, "content").is_some_and(|content| has_time_tokens(&content)) {
                let from_start = anchor.is_none_or(|anchor| anchor == "session_start");
                dated_links.push((&step.id, from_start));
            }
        } else if lookup(processor).is_some_and(|found| found.uploads)
            && destination_template(processor, config).is_some_and(|root| has_time_tokens(&root))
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

/// Check how files flow through `dag` at `stage` (every kind arrives when no
/// stage is given). `dag` has been resolved to inline steps and passed the
/// structural checks, so it has no cycles and every dependency exists.
pub(super) fn lint(
    dag: &DagPipelineDefinition,
    stage: Option<Stage>,
    lookup: &dyn Fn(&str) -> Option<StepProcessor>,
    ids: &SubmittedIds,
) -> Vec<ValidationIssue> {
    let arrivals: Kinds = match stage {
        Some(stage) => stage.arrival_kinds().iter().copied().collect(),
        None => FileKind::ALL.into_iter().collect(),
    };
    let index: HashMap<&str, usize> = dag
        .steps
        .iter()
        .enumerate()
        .map(|(i, step)| (step.id.as_str(), i))
        .collect();

    // Kahn order, so a step is visited after all of its parents.
    let mut remaining: Vec<usize> = dag.steps.iter().map(|s| s.depends_on.len()).collect();
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); dag.steps.len()];
    for (i, step) in dag.steps.iter().enumerate() {
        for parent in &step.depends_on {
            if let Some(&p) = index.get(parent.as_str()) {
                dependents[p].push(i);
            }
        }
    }
    let mut order: Vec<usize> = (0..dag.steps.len())
        .filter(|&i| remaining[i] == 0)
        .collect();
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

    let mut outputs: Vec<Kinds> = vec![Kinds::new(); dag.steps.len()];
    let mut hands_on_nothing = vec![false; dag.steps.len()];
    // A step that is not checked, or follows one, could receive anything.
    let mut exempt = vec![false; dag.steps.len()];
    let mut issues = Vec::new();

    for i in order {
        let step = &dag.steps[i];
        let PipelineStep::Inline { processor, config } = &step.step else {
            continue;
        };
        let Some(found) = lookup(processor) else {
            continue;
        };
        let contract = found.contract;
        let effective = effective_produces(processor, config, &contract);
        let parents: Vec<usize> = step
            .depends_on
            .iter()
            .filter_map(|parent| index.get(parent.as_str()).copied())
            .collect();
        let received: Kinds = if parents.is_empty() {
            arrivals.clone()
        } else {
            parents.iter().flat_map(|&p| outputs[p].clone()).collect()
        };
        exempt[i] = !contract.checked || parents.iter().any(|&p| exempt[p]);
        hands_on_nothing[i] = effective.produces == Produces::Nothing && !effective.passes_inputs;
        outputs[i] = output_kinds(&contract, effective, &received);
        if exempt[i] {
            outputs[i] = FileKind::ALL.into_iter().collect();
        }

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
                    kinds: contract.accepts.to_vec(),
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
            let skipped = contract.skips_at_segment();
            if !skipped.is_empty() {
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
        if exempt[i] {
            continue;
        }

        let upstream: Vec<String> = {
            let mut upstream: Vec<String> = Vec::new();
            for parent in &step.depends_on {
                let id = ids.of(parent);
                if id != step_id && !upstream.contains(&id) {
                    upstream.push(id);
                }
            }
            upstream
        };
        if !parents.is_empty() && parents.iter().all(|&p| hands_on_nothing[p]) {
            issues.push(ValidationIssue::warning(
                ValidationIssueCode::ReceivesNothing,
                &step_id,
                ValidationIssueParams {
                    upstream: upstream.clone(),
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
        if !contract.accepts.is_empty() && !received.iter().any(|k| contract.accepts_kind(*k)) {
            let from = if parents.is_empty() {
                "the pipeline's inputs".to_owned()
            } else {
                format!("the outputs of {}", quoted(&step.depends_on))
            };
            issues.push(ValidationIssue::warning(
                ValidationIssueCode::InputKindUnavailable,
                &step_id,
                ValidationIssueParams {
                    kinds: contract.accepts.to_vec(),
                    upstream,
                    ..Default::default()
                },
                format!(
                    "Step '{}' works on {} files, but {} contain none",
                    step.id,
                    kind_list(contract.accepts),
                    from
                ),
            ));
            continue;
        }
        let media = |kind: &FileKind| matches!(kind, FileKind::Video | FileKind::Audio);
        if found.uploads && arrivals.contains(&FileKind::Video) && !received.iter().any(media) {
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
    issues.extend(link_date_issues(dag, lookup, ids));
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use srec_core::domain::processor::Needs;

    const PASSES_ON: ProcessorContract = ProcessorContract {
        accepts: &[FileKind::Chat],
        needs: Needs::Single,
        produces: Produces::Kinds(&[FileKind::Subtitle]),
        passes_on_skipped: false,
        tools: &[],
        checked: true,
    };

    #[test]
    fn effective_produces_applies_move_removal_and_passthrough_options() {
        let upload = ProcessorContract {
            accepts: &[],
            produces: Produces::Passthrough,
            ..PASSES_ON
        };
        let merge = ProcessorContract {
            accepts: &[FileKind::Video],
            needs: Needs::AllParts,
            produces: Produces::SameKind,
            passes_on_skipped: true,
            ..PASSES_ON
        };
        let cases = [
            (
                "rclone",
                json!({ "operation": "Move" }),
                &upload,
                Produces::Nothing,
                false,
                false,
            ),
            // copy_move hands on the moved paths.
            (
                "copy_move",
                json!({ "operation": "move" }),
                &upload,
                Produces::Passthrough,
                false,
                false,
            ),
            (
                "baidupcs",
                json!({ "remove_source_after_upload": true }),
                &upload,
                Produces::Nothing,
                false,
                false,
            ),
            (
                "baidupcs",
                json!({}),
                &upload,
                Produces::Passthrough,
                false,
                false,
            ),
            (
                "aliyunpan",
                json!({ "remove_source_after_upload": true }),
                &upload,
                Produces::Nothing,
                false,
                false,
            ),
            (
                "clouddrive2",
                json!({ "remove_source_after_upload": true }),
                &upload,
                Produces::Nothing,
                false,
                false,
            ),
            (
                "burn_ass",
                json!({ "passthrough_inputs": true }),
                &PASSES_ON,
                PASSES_ON.produces,
                true,
                false,
            ),
            (
                "concat",
                json!({ "passthrough_non_video": false }),
                &merge,
                Produces::SameKind,
                false,
                false,
            ),
        ];
        for (processor, config, contract, produces, passes_inputs, passes_on_skipped) in cases {
            assert_eq!(
                effective_produces(processor, &config, contract),
                EffectiveProduces {
                    produces,
                    passes_inputs,
                    passes_on_skipped,
                },
                "{processor} {config}"
            );
        }
    }
}
