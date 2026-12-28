//! What a settled DAG hands to the stage after it.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;

use srec_core::CoreError;
use srec_core::domain::processor::{FileKind, Removal};
use srec_core::utils::fs::path_dedup_key;
use srec_sqlite::models::{
    DagExecutionDbModel, DagExecutionStatus, DagPipelineDefinition, DagStep,
    DagStepExecutionDbModel, DagStepStatus,
};
use tracing::warn;

use super::{DagCompletionInfo, DagScheduler, StageOutputs};
use crate::job_queue::job_inputs;
use crate::{PipelineError as Error, PipelineResult as Result};

/// The step executions of one DAG by the id of their step.
pub(super) type Executions<'a> = HashMap<&'a str, &'a DagStepExecutionDbModel>;

pub(super) fn executions_by_step(executions: &[DagStepExecutionDbModel]) -> Executions<'_> {
    executions
        .iter()
        .map(|execution| (execution.step_id.as_str(), execution))
        .collect()
}

/// The stored outputs of `steps` in the given order, each path once. The order
/// matters to steps such as a merge, and `get_steps_by_dag` promises none.
pub(super) fn collect_outputs<'a>(
    steps: impl IntoIterator<Item = &'a DagStep>,
    executions: &Executions<'_>,
) -> StageOutputs {
    let mut seen = HashSet::<String>::new();
    let mut collected = StageOutputs {
        paths: Vec::new(),
        complete: true,
    };
    for step in steps {
        let Some(execution) = executions.get(step.id.as_str()) else {
            collected.complete = false;
            continue;
        };
        if execution
            .outputs
            .as_deref()
            .is_some_and(|raw| serde_json::from_str::<Vec<String>>(raw).is_err())
        {
            collected.complete = false;
        }
        for output in execution.get_outputs() {
            if seen.insert(path_dedup_key(&output)) {
                collected.paths.push(output);
            }
        }
    }
    collected
}

/// Whether nothing is stored at `path` any more. A path that cannot be checked
/// counts as there, so that the step that needs it reports why.
async fn is_gone(path: &str) -> bool {
    match tokio::fs::metadata(path).await {
        Ok(_) => false,
        Err(error) if error.kind() == ErrorKind::NotFound => true,
        Err(error) => {
            warn!(%path, %error, "Could not check a pipeline file; treating it as there");
            false
        }
    }
}

async fn any_gone(paths: &[String]) -> bool {
    for path in paths {
        if is_gone(path).await {
            return true;
        }
    }
    false
}

impl DagScheduler {
    /// The files a settled DAG hands to the next stage.
    ///
    /// A completed DAG hands on the outputs of its output steps
    /// ([`DagPipelineDefinition::output_steps`]). A leaf step's file is handed
    /// on even if it is gone, so that the step that needs it fails visibly.
    /// It is left out when another step deleted or moved it on purpose, and so
    /// is one that only steps before others hand on, as those others may have.
    ///
    /// For a DAG that failed or was cancelled, the next stage goes back to the
    /// files the DAG started from, and nothing is returned here. Once one of
    /// those is gone, what the finished steps left takes their place.
    pub(crate) async fn stage_outputs(&self, dag: &DagExecutionDbModel) -> Result<StageOutputs> {
        let definition = dag
            .get_dag_definition()
            .ok_or_else(|| Error::validation("Failed to parse DAG definition"))?;
        let executions = self.dag_repository.get_steps_by_dag(&dag.id).await?;
        let executions = executions_by_step(&executions);

        let mut outputs = if dag.get_status() == Some(DagExecutionStatus::Completed) {
            let mut outputs = collect_outputs(definition.output_steps(), &executions);
            let last: HashSet<String> = collect_outputs(definition.leaf_steps(), &executions)
                .paths
                .iter()
                .map(|path| path_dedup_key(path))
                .collect();
            let mut taken = None;
            let mut paths = Vec::with_capacity(outputs.paths.len());
            for path in outputs.paths {
                if is_gone(&path).await {
                    let key = path_dedup_key(&path);
                    if !last.contains(&key) {
                        continue;
                    }
                    let taken = match &mut taken {
                        Some(taken) => taken,
                        None => taken.insert(self.taken_inputs(&definition, &executions).await?),
                    };
                    if taken.contains(&key) {
                        continue;
                    }
                }
                paths.push(path);
            }
            outputs.paths = paths;
            return Ok(outputs);
        } else {
            let started_from = self.root_inputs(&definition, &executions).await?;
            if !any_gone(&started_from).await {
                return Ok(StageOutputs {
                    paths: Vec::new(),
                    complete: true,
                });
            }
            collect_outputs(unconsumed_steps(&definition, &executions), &executions)
        };
        let mut paths = Vec::with_capacity(outputs.paths.len());
        for path in outputs.paths {
            if !is_gone(&path).await {
                paths.push(path);
            }
        }
        outputs.paths = paths;
        Ok(outputs)
    }

    /// The files that finished steps received to delete or move away, by
    /// [`path_dedup_key`].
    async fn taken_inputs(
        &self,
        definition: &DagPipelineDefinition,
        executions: &Executions<'_>,
    ) -> Result<HashSet<String>> {
        let mut taken = HashSet::new();
        for step in &definition.steps {
            let Some(flow) = self
                .processor_of(&step.step)
                .map(|(processor, config)| processor.file_flow(config))
            else {
                continue;
            };
            let job_id = executions
                .get(step.id.as_str())
                .filter(|execution| execution.get_status() == Some(DagStepStatus::Completed))
                .and_then(|execution| execution.job_id.as_deref());
            let (Some(job_id), true) = (job_id, flow.removes != Removal::Never) else {
                continue;
            };
            taken.extend(
                self.inputs_of_job(job_id)
                    .await?
                    .iter()
                    .flatten()
                    .filter(|path| flow.removes_kind(FileKind::of_path(path)))
                    .map(|path| path_dedup_key(path)),
            );
        }
        Ok(taken)
    }

    /// The files the job received, or `None` once it has been removed.
    async fn inputs_of_job(&self, job_id: &str) -> Result<Option<Vec<String>>> {
        match self.job_repository.get_job(job_id).await {
            Ok(job) => Ok(Some(job_inputs(job.input.as_deref()))),
            Err(srec_sqlite::DbError::Core(CoreError::NotFound { .. })) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// The files the DAG started from. None are known once the jobs of its
    /// root steps have been removed.
    async fn root_inputs(
        &self,
        definition: &DagPipelineDefinition,
        executions: &Executions<'_>,
    ) -> Result<Vec<String>> {
        for step in definition.root_steps() {
            let Some(job_id) = executions
                .get(step.id.as_str())
                .and_then(|execution| execution.job_id.as_deref())
            else {
                continue;
            };
            if let Some(inputs) = self.inputs_of_job(job_id).await? {
                return Ok(inputs);
            }
        }
        Ok(Vec::new())
    }

    /// Terminal notifications share one best-effort projection of the files.
    pub(super) async fn completion_info(
        &self,
        dag: &DagExecutionDbModel,
    ) -> Option<DagCompletionInfo> {
        let status = dag.get_status()?;
        if !status.is_terminal() {
            return None;
        }
        let outputs = match self.stage_outputs(dag).await {
            Ok(outputs) => outputs.paths,
            Err(error) => {
                warn!(
                    dag_id = %dag.id,
                    %error,
                    "Failed to collect DAG outputs; reporting completion without them"
                );
                Vec::new()
            }
        };
        Some(DagCompletionInfo {
            dag_id: dag.id.clone(),
            streamer_id: dag.streamer_id.clone(),
            session_id: dag.session_id.clone(),
            succeeded: status == DagExecutionStatus::Completed,
            outputs,
        })
    }
}

/// The finished steps whose files the DAG has not replaced: the next stage
/// receives them anyway, or a step that was to use them did not finish.
fn unconsumed_steps<'a>(
    definition: &'a DagPipelineDefinition,
    executions: &Executions<'_>,
) -> Vec<&'a DagStep> {
    let is_done = |id: &str| executions.get(id).is_some_and(|step| step.is_done());
    let outputs: HashSet<&str> = definition
        .output_steps()
        .iter()
        .map(|step| step.id.as_str())
        .collect();
    definition
        .steps
        .iter()
        .filter(|step| is_done(&step.id))
        .filter(|step| {
            outputs.contains(step.id.as_str())
                || definition
                    .steps
                    .iter()
                    .any(|next| next.depends_on.contains(&step.id) && !is_done(&next.id))
        })
        .collect()
}
