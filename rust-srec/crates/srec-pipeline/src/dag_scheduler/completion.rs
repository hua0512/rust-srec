//! DAG step completion, failure propagation, retry planning, and cancellation.

use std::future::Future;

use jiff::Timestamp;
use tracing::{debug, error, info, warn};

use super::{
    DagCompletionInfo, DagJobCompletedUpdate, DagJobFailedUpdate, DagScheduler, FailedStepAttempt,
    PlannedRetry, StepFailureOutcome, StepRetryState,
};
use crate::JobFailureOutcome;
use crate::job_queue::{JobStateMeta, job_inputs, parse_job_state};
use crate::{PipelineError as Error, PipelineResult as Result};
use srec_core::CoreError;
use srec_sqlite::models::{DagExecutionDbModel, DagStepExecutionDbModel, ReadyStep};

impl DagScheduler {
    pub(super) async fn fail_dag_internal(
        &self,
        dag_id: &str,
        error: &str,
    ) -> Result<Option<DagCompletionInfo>> {
        let cancelled = self
            .dag_repository
            .fail_dag_and_cancel_steps(dag_id, error)
            .await?;
        for job_id in &cancelled {
            if let Err(cancel_error) = self.job_queue.cancel_job(job_id).await {
                warn!(
                    job_id,
                    error = %cancel_error,
                    "Failed to cancel job while failing DAG"
                );
            }
        }

        let dag = self.dag_repository.get_dag(dag_id).await?;
        Ok(self.completion_info(&dag).await)
    }

    /// Fail a DAG that is not terminal, cancelling its remaining steps and jobs.
    /// Returns the completion to forward when the DAG became terminal through
    /// this call; a DAG that was already terminal is left as it is and yields
    /// no completion, so its earlier outcome is not replayed.
    pub async fn fail_dag(&self, dag_id: &str, error: &str) -> Result<Option<DagCompletionInfo>> {
        let dag = self.dag_repository.get_dag(dag_id).await?;
        if dag.get_status().is_some_and(|status| status.is_terminal()) {
            return Ok(None);
        }
        self.fail_dag_internal(dag_id, error).await
    }

    /// Fail the DAG of a step whose workflow cannot advance.
    async fn fail_dag_for_step(
        &self,
        dag_step_execution_id: &str,
        error: &str,
    ) -> Result<Option<DagCompletionInfo>> {
        let step = self.dag_repository.get_step(dag_step_execution_id).await?;
        self.fail_dag_internal(&step.dag_id, error).await
    }

    /// Advance the workflow after a step's job completed: the worker's entry
    /// point for a job outcome, wrapping [`Self::on_job_completed`]. When the
    /// workflow cannot advance from the result, it is failed with that error
    /// so it settles instead of waiting for a completion that will not come
    /// again; the returned update then carries the failure's completion.
    pub async fn on_job_attempt_completed(
        &self,
        dag_step_execution_id: &str,
        outputs: &[String],
        streamer_name: Option<&str>,
        session_title: Option<&str>,
        platform: Option<&str>,
        session_start: Option<Timestamp>,
    ) -> Result<DagJobCompletedUpdate> {
        match self
            .on_job_completed(
                dag_step_execution_id,
                outputs,
                streamer_name,
                session_title,
                platform,
                session_start,
            )
            .await
        {
            Ok(update) => Ok(update),
            Err(error) => {
                error!(
                    dag_step_execution_id,
                    %error,
                    "Failed to advance the workflow after a step completed; failing it"
                );
                let completion = self
                    .fail_dag_for_step(
                        dag_step_execution_id,
                        &format!("DAG scheduler error: {error}"),
                    )
                    .await?;
                Ok(DagJobCompletedUpdate {
                    new_job_ids: Vec::new(),
                    completion,
                })
            }
        }
    }

    /// Apply a failed attempt of a step's job to its workflow: the worker's
    /// entry point for a job outcome.
    ///
    /// Decides first whether the step's retry policy grants another attempt,
    /// then has `persist_failure` record the attempt on the job row in one
    /// write: the error together with the planned retry, if any, so neither a
    /// reader nor a restart sees the failure without its retry. With the row
    /// recorded, a planned retry is left to the manager's sweeper and the step
    /// stays PROCESSING; otherwise the failure reaches the step and its
    /// dependents through [`Self::on_job_failed`].
    /// A job failure that could not be persisted leaves the step active: the worker
    /// retains ownership until persistence succeeds or shutdown interrupts it.
    pub async fn on_job_attempt_failed<F, Fut>(
        &self,
        dag_step_execution_id: &str,
        attempt: FailedStepAttempt<'_>,
        persist_failure: F,
    ) -> Result<StepFailureOutcome>
    where
        F: FnOnce(Option<PlannedRetry>) -> Fut,
        Fut: Future<Output = Result<JobFailureOutcome>>,
    {
        let planned = if attempt.kind.retryable() {
            self.plan_step_retry(dag_step_execution_id, attempt.retry_count)
                .await
                .unwrap_or_else(|error| {
                    warn!(
                        job_id = %attempt.job_id,
                        %error,
                        "Could not plan a step retry; failing the step"
                    );
                    None
                })
        } else {
            None
        };

        let recorded = persist_failure(planned).await?;
        if recorded == JobFailureOutcome::Unchanged {
            return Ok(StepFailureOutcome::Ignored);
        }
        if let Some(planned) = planned {
            info!(
                job_id = %attempt.job_id,
                dag_step_execution_id,
                next_attempt = planned.next_attempt,
                max_attempts = planned.max_attempts,
                retry_after = %planned.retry_after,
                "Step failed; automatic retry scheduled"
            );
            return Ok(StepFailureOutcome::Retried(planned));
        }

        self.on_job_failed(dag_step_execution_id, attempt.error)
            .await
    }

    /// Handle job completion for a DAG step.
    ///
    /// This:
    /// 1. Marks the step as completed with outputs
    /// 2. Checks if any dependent steps are now ready (all deps complete)
    /// 3. Creates jobs for ready steps with merged inputs (fan-in)
    /// 4. Checks if the DAG is complete
    ///
    /// Returns the IDs of newly created jobs.
    pub async fn on_job_completed(
        &self,
        dag_step_execution_id: &str,
        outputs: &[String],
        streamer_name: Option<&str>,
        session_title: Option<&str>,
        platform: Option<&str>,
        session_start: Option<Timestamp>,
    ) -> Result<DagJobCompletedUpdate> {
        let streamer_name = streamer_name.map(ToString::to_string);
        let session_title = session_title.map(ToString::to_string);
        let platform = platform.map(ToString::to_string);

        let crate::repositories::StepCompletion {
            step,
            dag,
            ready_steps,
        } = self
            .dag_repository
            .complete_step_and_check_dependents(dag_step_execution_id, outputs)
            .await?;
        info!(
            dag_id = %step.dag_id,
            step_id = %step.step_id,
            outputs_count = %outputs.len(),
            "DAG step completed"
        );

        let meta = JobStateMeta {
            streamer_name,
            session_title,
            platform,
            session_start,
            manifest: None,
            timeout_secs: None,
            has_step_retry: None,
            enqueued_at_ms: None,
        };
        self.advance_after(&step, dag, ready_steps, &meta).await
    }

    /// Create the jobs of the steps that `step`, now done, made ready, and
    /// report the DAG if nothing in it is left to run.
    async fn advance_after(
        &self,
        step: &DagStepExecutionDbModel,
        dag: DagExecutionDbModel,
        ready_steps: Vec<ReadyStep>,
        meta: &JobStateMeta,
    ) -> Result<DagJobCompletedUpdate> {
        let mut new_job_ids = Vec::new();

        if !ready_steps.is_empty() {
            // Definition and metadata come from the same transaction as readiness.
            let dag_def = dag
                .get_dag_definition()
                .ok_or_else(|| Error::validation("Failed to parse DAG definition"))?;

            match self
                .materialize_ready_steps(dag, &dag_def, ready_steps, meta)
                .await
            {
                Ok((job_ids, _)) => new_job_ids = job_ids,
                Err((job_ids, e)) => {
                    let err_msg = format!("Failed to create downstream DAG job: {}", e);
                    warn!(
                        dag_id = %step.dag_id,
                        error = %err_msg,
                        "Failing DAG due to scheduler error"
                    );
                    let completion = self.fail_dag_internal(&step.dag_id, &err_msg).await?;
                    return Ok(DagJobCompletedUpdate {
                        new_job_ids: job_ids,
                        completion,
                    });
                }
            }
        } else {
            debug!(
                dag_id = %step.dag_id,
                step_id = %step.step_id,
                "No dependent steps are ready yet"
            );
        }

        // Check if DAG reached a terminal state.
        let updated_dag = self.dag_repository.get_dag(&step.dag_id).await?;
        Ok(DagJobCompletedUpdate {
            new_job_ids,
            completion: self.completion_info(&updated_dag).await,
        })
    }

    /// Handle job failure for a DAG step.
    ///
    /// Fail-fast is scoped to the failed step's descendants:
    /// 1. Marks the step as failed and records the error on the DAG
    /// 2. Cancels the steps that depend on it, directly or indirectly
    /// 3. Signals cancellation for the cancelled steps' jobs
    /// 4. Finalizes the DAG as FAILED once no step is active; independent
    ///    branches keep running and the last one to settle finalizes it
    ///
    /// A step with `continue_on_failure` stops nothing: it is marked as failed
    /// and the steps after it go on with what it still hands on.
    ///
    /// The outcome carries the completion when the DAG became terminal through
    /// this failure. A failure reported for a step that has already settled
    /// changes nothing and is ignored.
    pub async fn on_job_failed(
        &self,
        dag_step_execution_id: &str,
        error: &str,
    ) -> Result<StepFailureOutcome> {
        let step = self.dag_repository.get_step(dag_step_execution_id).await?;
        if let Some((handed_on, meta)) = self.handed_on_after_failure(&step).await? {
            return self
                .continue_after_failure(&step, &handed_on, &meta, error)
                .await;
        }

        let failure_error = format!("Step '{}' failed: {}", step.step_id, error);
        let Some(processing_job_ids) = self
            .dag_repository
            .fail_step_and_cancel_dag(dag_step_execution_id, &failure_error)
            .await?
        else {
            debug!(
                dag_id = %step.dag_id,
                step_id = %step.step_id,
                "Ignoring failure for terminal DAG step"
            );
            return Ok(StepFailureOutcome::Ignored);
        };

        error!(
            dag_id = %step.dag_id,
            step_id = %step.step_id,
            error = %error,
            "DAG step failed; cancelling the steps that depend on it"
        );

        // Cancel the jobs of the cancelled dependents.
        let mut cancelled_count = 0u64;
        for job_id in &processing_job_ids {
            if let Err(e) = self.job_queue.cancel_job(job_id).await {
                warn!(
                    job_id = %job_id,
                    error = %e,
                    "Failed to cancel processing job"
                );
            } else {
                cancelled_count += 1;
            }
        }

        let updated_dag = match self.dag_repository.get_dag(&step.dag_id).await {
            Ok(dag) => Some(dag),
            Err(error) => {
                warn!(dag_id = %step.dag_id, %error, "Failed to reload failed DAG");
                None
            }
        };
        let completion = match &updated_dag {
            Some(dag) => self.completion_info(dag).await,
            None => None,
        };
        if completion.is_some() {
            info!(
                dag_id = %step.dag_id,
                cancelled_jobs = %cancelled_count,
                "DAG failed; no step is still running"
            );
        } else {
            info!(
                dag_id = %step.dag_id,
                cancelled_jobs = %cancelled_count,
                "DAG step failed; independent branches keep running until they settle"
            );
        }

        Ok(StepFailureOutcome::Failed(DagJobFailedUpdate {
            cancelled_count,
            completion,
        }))
    }

    /// What the failed `step` hands on when its workflow goes on without it,
    /// and the metadata of its job; `None` when the failure stops the steps
    /// after it. A step whose job is gone is such a one, as the files it was
    /// given are not known.
    async fn handed_on_after_failure(
        &self,
        step: &DagStepExecutionDbModel,
    ) -> Result<Option<(Vec<String>, JobStateMeta)>> {
        let dag = self.dag_repository.get_dag(&step.dag_id).await?;
        let Some(definition) = dag.get_dag_definition() else {
            return Ok(None);
        };
        let Some(dag_step) = definition
            .get_step(&step.step_id)
            .filter(|dag_step| dag_step.continue_on_failure)
        else {
            return Ok(None);
        };
        let Some(job_id) = step.job_id.as_deref() else {
            return Ok(None);
        };
        let job = self.job_repository.get_job(job_id).await?;
        let hands_on_inputs =
            self.processor_of(&dag_step.step)
                .is_some_and(|(processor, config)| {
                    processor.file_flow(config).hands_on_inputs_after_failure()
                });
        let handed_on = if hands_on_inputs {
            job_inputs(job.input.as_deref())
        } else {
            Vec::new()
        };
        Ok(Some((handed_on, parse_job_state(&job.state))))
    }

    async fn continue_after_failure(
        &self,
        step: &DagStepExecutionDbModel,
        handed_on: &[String],
        meta: &JobStateMeta,
        error: &str,
    ) -> Result<StepFailureOutcome> {
        let Some(crate::repositories::StepCompletion {
            step,
            dag,
            ready_steps,
        }) = self
            .dag_repository
            .fail_step_and_continue(&step.id, handed_on)
            .await?
        else {
            debug!(
                dag_id = %step.dag_id,
                step_id = %step.step_id,
                "Ignoring failure for terminal DAG step"
            );
            return Ok(StepFailureOutcome::Ignored);
        };
        warn!(
            dag_id = %step.dag_id,
            step_id = %step.step_id,
            handed_on = handed_on.len(),
            %error,
            "Optional DAG step failed; the workflow goes on"
        );
        Ok(StepFailureOutcome::Continued(
            self.advance_after(&step, dag, ready_steps, meta).await?,
        ))
    }

    /// Whether the failed job of `dag_step_execution_id` gets another attempt
    /// under its step's retry policy, and when. `retry_count` is the number of
    /// retries the job has already had. `None` when the step has no policy,
    /// the budget is spent, or the step or its DAG is no longer active, in
    /// which case the failure is applied to the workflow as usual.
    pub async fn plan_step_retry(
        &self,
        dag_step_execution_id: &str,
        retry_count: i32,
    ) -> Result<Option<PlannedRetry>> {
        let step = self.dag_repository.get_step(dag_step_execution_id).await?;
        if step.get_status() != Some(srec_sqlite::models::DagStepStatus::Processing) {
            return Ok(None);
        }
        let dag = self.dag_repository.get_dag(&step.dag_id).await?;
        if dag.get_status().is_some_and(|status| status.is_terminal()) {
            return Ok(None);
        }
        let Some(policy) = dag
            .get_dag_definition()
            .and_then(|definition| definition.get_step(&step.step_id)?.retry.clone())
        else {
            return Ok(None);
        };
        let attempts_made = u32::try_from(retry_count)
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        if attempts_made >= policy.max_attempts {
            return Ok(None);
        }
        let next_attempt = attempts_made.saturating_add(1);
        let wait = jiff::SignedDuration::try_from(policy.backoff_before(next_attempt))
            .unwrap_or_else(|_| {
                jiff::SignedDuration::from_secs(
                    srec_sqlite::models::StepRetryPolicy::MAX_BACKOFF_SECS as i64,
                )
            });
        Ok(Some(PlannedRetry {
            retry_after: Timestamp::now() + wait,
            next_attempt,
            max_attempts: policy.max_attempts,
        }))
    }

    /// Whether `job_id` is still the attempt `dag_step_execution_id` is waiting
    /// on in a DAG that has not settled, so a scheduled retry of it is still
    /// wanted. A step that was cancelled, failed by recovery or deleted in the
    /// meantime answers `false`.
    pub async fn step_awaits_job(&self, dag_step_execution_id: &str, job_id: &str) -> Result<bool> {
        Ok(self
            .step_retry_state(dag_step_execution_id, job_id)
            .await?
            .awaits_job)
    }

    /// The retry budget of step `dag_step_execution_id` and whether it still
    /// awaits `job_id`, as [`Self::step_awaits_job`] decides.
    pub async fn step_retry_state(
        &self,
        dag_step_execution_id: &str,
        job_id: &str,
    ) -> Result<StepRetryState> {
        let step = match self.dag_repository.get_step(dag_step_execution_id).await {
            Ok(step) => step,
            Err(srec_sqlite::DbError::Core(CoreError::NotFound { .. })) => {
                return Ok(StepRetryState::default());
            }
            Err(error) => return Err(error.into()),
        };
        let dag = match self.dag_repository.get_dag(&step.dag_id).await {
            Ok(dag) => dag,
            Err(srec_sqlite::DbError::Core(CoreError::NotFound { .. })) => {
                return Ok(StepRetryState::default());
            }
            Err(error) => return Err(error.into()),
        };
        let max_attempts = dag
            .get_dag_definition()
            .and_then(|definition| definition.get_step(&step.step_id)?.retry.clone())
            .map(|policy| policy.max_attempts);
        Ok(StepRetryState {
            max_attempts,
            awaits_job: step.awaits_job(job_id, dag.get_status()),
        })
    }

    /// Cancel a DAG execution.
    ///
    /// The update counts the running steps the cancel stopped, a step whose job
    /// waits for an automatic retry included: such a FAILED job cannot be
    /// cancelled itself, but cancelling its step drops the retry.
    pub async fn cancel_dag_with_completion(&self, dag_id: &str) -> Result<DagJobFailedUpdate> {
        let dag = self.dag_repository.get_dag(dag_id).await?;

        if dag.get_status().map(|s| s.is_terminal()).unwrap_or(false) {
            return Err(Error::DagAlreadyTerminal {
                dag_id: dag_id.to_string(),
            });
        }

        let cancelled = self
            .dag_repository
            .cancel_dag_and_cancel_steps(dag_id, "Cancelled by user")
            .await?;

        for job_id in &cancelled {
            match self.job_queue.cancel_job(job_id).await {
                // A job that already settled, such as one waiting for its
                // retry, has nothing left to stop.
                Ok(_) | Err(Error::Core(CoreError::InvalidStateTransition { .. })) => {}
                Err(error) => warn!(dag_id, %job_id, %error, "Failed to cancel a step job"),
            }
        }

        let updated_dag = match self.dag_repository.get_dag(dag_id).await {
            Ok(dag) => Some(dag),
            Err(error) => {
                warn!(dag_id, %error, "Failed to reload cancelled DAG");
                None
            }
        };
        let completion = match updated_dag {
            Some(dag) => self.completion_info(&dag).await,
            None => None,
        };

        Ok(DagJobFailedUpdate {
            cancelled_count: cancelled.len() as u64,
            completion,
        })
    }

    /// Cancel a DAG execution.
    pub async fn cancel_dag(&self, dag_id: &str) -> Result<u64> {
        Ok(self
            .cancel_dag_with_completion(dag_id)
            .await?
            .cancelled_count)
    }
}
