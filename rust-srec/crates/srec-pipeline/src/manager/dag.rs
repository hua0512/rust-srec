use super::lint;
use super::*;
use crate::manifest::ManifestScope;
use jiff::Timestamp;
use srec_core::CoreError;
use srec_core::domain::session::SessionPipelineNotes;
use std::collections::HashSet;

/// The coordinator entity a finished DAG settles.
enum CompletionTarget {
    Segment {
        session_id: String,
        /// Needed only to apply a success.
        streamer_id: Option<String>,
        segment_index: u32,
        source: SourceType,
    },
    Paired {
        session_id: String,
        segment_index: u32,
    },
}

impl CompletionTarget {
    fn session_id(&self) -> &str {
        match self {
            Self::Segment { session_id, .. } | Self::Paired { session_id, .. } => session_id,
        }
    }
}

/// Track `ctx` under the DAG id once it is assigned, and untrack it if
/// publication rolls back, so a completion can find the context it settles.
fn track_dag_context<C>(contexts: &Arc<DashMap<String, C>>, ctx: C) -> BeforeRootJobsHook
where
    C: std::fmt::Debug + Send + Sync + 'static,
{
    let contexts = Arc::clone(contexts);
    Box::new(move |dag_id: &str| {
        debug!(dag_id = %dag_id, context = ?ctx, "Tracking DAG completion context");
        contexts.insert(dag_id.to_string(), ctx);
        let dag_id = dag_id.to_string();
        Box::new(move || {
            let _ = contexts.remove(&dag_id);
        }) as PublicationRollback
    })
}

impl PipelineManager {
    pub(super) async fn handle_dag_completion(&self, completion: DagCompletionInfo) {
        let session_id = completion.session_id.clone();
        self.apply_dag_completion(completion).await;
        if let Some(session_id) = session_id {
            self.record_session_pipeline_settlement(&session_id).await;
        }
    }

    async fn apply_dag_completion(&self, completion: DagCompletionInfo) {
        let dag_id = completion.dag_id.clone();

        debug!(
            dag_id = %completion.dag_id,
            streamer_id = ?completion.streamer_id,
            session_id = ?completion.session_id,
            succeeded = completion.succeeded,
            leaf_outputs = %completion.leaf_outputs.len(),
            "DAG completion received"
        );

        if self
            .handled_dag_completions
            .insert(dag_id.clone(), std::time::Instant::now())
            .is_some()
        {
            trace!(dag_id = %dag_id, "Ignoring duplicate DAG completion");
            return;
        }

        let handled = match self.completion_target(&completion).await {
            Some(target) => {
                self.emit_completion(
                    &dag_id,
                    target,
                    completion.succeeded,
                    completion.leaf_outputs,
                )
                .await
            }
            None => false,
        };
        if handled {
            return;
        }

        // Forgetting an unapplied completion lets a later delivery of it retry.
        let _ = self.handled_dag_completions.remove(&dag_id);
        debug!(
            dag_id = %dag_id,
            "Ignoring DAG completion without segment context"
        );
    }

    /// Resolve what a completion settles: the context tracked when the DAG was
    /// created, or, once that is gone (restart or TTL cleanup), the DAG row's
    /// segment metadata.
    async fn completion_target(&self, completion: &DagCompletionInfo) -> Option<CompletionTarget> {
        let target = if let Some((_, ctx)) = self.dag_segment_contexts.remove(&completion.dag_id) {
            CompletionTarget::Segment {
                session_id: ctx.session_id,
                streamer_id: Some(ctx.streamer_id),
                segment_index: ctx.segment_index,
                source: ctx.source,
            }
        } else if let Some((_, ctx)) = self.paired_dag_contexts.remove(&completion.dag_id) {
            CompletionTarget::Paired {
                session_id: ctx.session_id,
                segment_index: ctx.segment_index,
            }
        } else {
            return self.completion_target_from_dag_row(completion).await;
        };

        if let Some(session_id) = completion.session_id.as_deref()
            && session_id != target.session_id()
        {
            warn!(
                dag_id = %completion.dag_id,
                completion_session_id = %session_id,
                context_session_id = %target.session_id(),
                "DAG completion session_id mismatch"
            );
        }
        Some(target)
    }

    async fn completion_target_from_dag_row(
        &self,
        completion: &DagCompletionInfo,
    ) -> Option<CompletionTarget> {
        let session_id = completion.session_id.as_deref()?;

        let Some(repo) = &self.dag_repository else {
            trace!(
                dag_id = %completion.dag_id,
                session_id = %session_id,
                "DAG repository not configured; cannot recover completion context"
            );
            return None;
        };

        let dag = match repo.get_dag(&completion.dag_id).await {
            Ok(dag) => dag,
            Err(e) => {
                warn!(
                    dag_id = %completion.dag_id,
                    error = %e,
                    "Failed to load DAG execution for completion recovery"
                );
                return None;
            }
        };

        if let Some(db_session_id) = dag.session_id.as_deref()
            && db_session_id != session_id
        {
            warn!(
                dag_id = %completion.dag_id,
                completion_session_id = %session_id,
                db_session_id = %db_session_id,
                "DAG completion session_id mismatch (db vs completion)"
            );
        }

        let Some(segment_source) = dag.get_segment_source() else {
            trace!(
                dag_id = %completion.dag_id,
                session_id = %session_id,
                segment_source = ?dag.segment_source,
                "DAG completion has no coordination segment metadata; ignoring"
            );
            return None;
        };

        let session_id = session_id.to_string();
        let source = match segment_source {
            DagSegmentSource::Video => SourceType::Video,
            DagSegmentSource::Danmu => SourceType::Danmu,
            DagSegmentSource::Paired => {
                return Some(CompletionTarget::Paired {
                    session_id,
                    segment_index: super::recovery::dag_segment_index(&dag)?,
                });
            }
            DagSegmentSource::SessionComplete => {
                trace!(
                    dag_id = %completion.dag_id,
                    session_id = %session_id,
                    "Session-complete DAG completion has no segment to settle; ignoring"
                );
                return None;
            }
        };
        let segment_index = super::recovery::dag_segment_index(&dag)?;
        Some(CompletionTarget::Segment {
            session_id,
            streamer_id: dag.streamer_id.or_else(|| completion.streamer_id.clone()),
            segment_index,
            source,
        })
    }

    /// Apply a resolved completion to the coordinator and run the resulting
    /// commands. Returns false, leaving the completion unapplied, only when a
    /// successful segment DAG has no streamer to attribute its outputs to; a
    /// failure needs no streamer and is always applied.
    async fn emit_completion(
        &self,
        dag_id: &str,
        target: CompletionTarget,
        succeeded: bool,
        leaf_outputs: Vec<String>,
    ) -> bool {
        let event = match target {
            CompletionTarget::Segment {
                session_id,
                streamer_id,
                segment_index,
                source,
            } => {
                if succeeded {
                    let Some(streamer_id) = streamer_id else {
                        warn!(
                            dag_id = %dag_id,
                            session_id = %session_id,
                            segment_index = %segment_index,
                            source = ?source,
                            "Missing streamer_id for recovered segment DAG completion"
                        );
                        return false;
                    };
                    let outputs: Vec<PathBuf> =
                        leaf_outputs.into_iter().map(PathBuf::from).collect();
                    debug!(
                        dag_id = %dag_id,
                        session_id = %session_id,
                        streamer_id = %streamer_id,
                        segment_index = %segment_index,
                        source = ?source,
                        leaf_outputs = %outputs.len(),
                        "Processing successful segment DAG completion"
                    );
                    PipelineCoordinationEvent::SegmentDagCompleted {
                        session_id,
                        streamer_id,
                        segment_index,
                        source,
                        outputs,
                    }
                } else {
                    warn!(
                        dag_id = %dag_id,
                        session_id = %session_id,
                        streamer_id = ?streamer_id,
                        segment_index = %segment_index,
                        source = ?source,
                        "Segment DAG failed"
                    );
                    PipelineCoordinationEvent::SegmentDagFailed {
                        session_id,
                        segment_index,
                        source,
                    }
                }
            }
            CompletionTarget::Paired {
                session_id,
                segment_index,
            } => {
                if succeeded {
                    trace!(
                        dag_id = %dag_id,
                        session_id = %session_id,
                        segment_index = %segment_index,
                        leaf_outputs = %leaf_outputs.len(),
                        "Paired-segment DAG completed"
                    );
                    PipelineCoordinationEvent::PairedDagCompleted {
                        session_id,
                        segment_index,
                        outputs: leaf_outputs.into_iter().map(PathBuf::from).collect(),
                    }
                } else {
                    trace!(dag_id = %dag_id, session_id = %session_id, "Paired-segment DAG failed");
                    PipelineCoordinationEvent::PairedDagFailed {
                        session_id,
                        segment_index,
                    }
                }
            }
        };

        let commands = self.pipeline_coordinator.apply_event(event);
        self.execute_pipeline_commands(commands).await;
        true
    }

    /// Record that `session_id` needs no further session-complete dispatch, so
    /// `list_ended_sessions_pending_pipeline_recovery` stops offering it to startup recovery.
    ///
    /// Logged rather than propagated: the DAG this marks is already durable, and the
    /// `segment_source = 'session_complete'` check in that query keeps a failed write from
    /// producing a duplicate run.
    pub(super) async fn mark_session_complete_dispatched(&self, session_id: &str) -> bool {
        let Some(port) = self.session_port.as_ref() else {
            return false;
        };
        if let Err(e) = port.mark_session_complete_dispatched(session_id).await {
            warn!(
                session_id = %session_id,
                error = %e,
                "Failed to mark session-complete pipeline as dispatched"
            );
            return false;
        }
        true
    }

    /// The end consumer records an explicit skip when no final work is needed.
    /// A failed creation stays owed, and a publication records its own receipt.
    pub(super) async fn record_session_pipeline_settlement(&self, session_id: &str) -> bool {
        if let Some(outstanding) = self.pipeline_coordinator.session_outstanding(session_id)
            && outstanding.end_processed
            && outstanding.is_idle()
        {
            return self.mark_session_complete_dispatched(session_id).await;
        }
        true
    }

    pub(super) async fn run_session_complete_pipeline(
        &self,
        outputs: SessionOutputs,
        pipeline_def: DagPipelineDefinition,
    ) -> bool {
        let mut complete = true;
        debug!(
            session_id = %outputs.session_id,
            streamer_id = %outputs.streamer_id,
            pipeline_name = %pipeline_def.name,
            pipeline_steps = %pipeline_def.steps.len(),
            "Entered run_session_complete_pipeline"
        );

        let mut segments = outputs.manifest_segments();
        super::inputs::settle_paired_segments(&mut segments, &outputs.paired_outputs).await;
        let (input_paths, manifest) = super::inputs::build_pipeline_inputs(
            &outputs.session_id,
            &outputs.streamer_id,
            ManifestScope::Session,
            segments,
        );

        let skip_reason = if pipeline_def.is_empty() {
            Some("no steps configured")
        } else if input_paths.is_empty() {
            Some("the paired-segment pipelines left no files")
        } else {
            None
        };
        if let Some(reason) = skip_reason {
            info!(
                session_id = %outputs.session_id,
                reason,
                "Skipping session-complete pipeline"
            );
            complete &= self
                .mark_session_complete_dispatched(&outputs.session_id)
                .await;
            let _ = self.pipeline_coordinator.apply_event(
                PipelineCoordinationEvent::SessionCompleteDagStarted {
                    session_id: outputs.session_id,
                    streamer_id: outputs.streamer_id,
                },
            );
            return complete;
        }

        info!(
            session_id = %outputs.session_id,
            streamer_id = %outputs.streamer_id,
            inputs = %input_paths.len(),
            "Triggering session-complete pipeline"
        );

        match self
            .create_dag_pipeline_internal(
                &outputs.session_id,
                &outputs.streamer_id,
                input_paths,
                pipeline_def,
                None,
                Some(DagExecutionMetadata {
                    segment_index: None,
                    segment_source: Some(DagSegmentSource::SessionComplete),
                    manifest: Some(manifest),
                }),
            )
            .await
        {
            Ok(_) => {
                complete &= self
                    .mark_session_complete_dispatched(&outputs.session_id)
                    .await;
                let _ = self.pipeline_coordinator.apply_event(
                    PipelineCoordinationEvent::SessionCompleteDagStarted {
                        session_id: outputs.session_id,
                        streamer_id: outputs.streamer_id,
                    },
                );
            }
            Err(e) => {
                complete = false;
                tracing::error!(
                    "Failed to create session-complete pipeline for session {}: {}",
                    outputs.session_id,
                    e
                );
                let _ = self.pipeline_coordinator.apply_event(
                    PipelineCoordinationEvent::SessionCompleteDagCreationFailed {
                        session_id: outputs.session_id,
                    },
                );
            }
        }
        complete
    }

    #[cfg(test)]
    pub(super) async fn run_paired_segment_pipeline(
        &self,
        outputs: PairedSegmentOutputs,
        pipeline_def: DagPipelineDefinition,
    ) -> Vec<PipelineCommand> {
        self.run_paired_segment_pipeline_with_status(outputs, pipeline_def)
            .await
            .0
    }

    async fn run_paired_segment_pipeline_with_status(
        &self,
        outputs: PairedSegmentOutputs,
        pipeline_def: DagPipelineDefinition,
    ) -> (Vec<PipelineCommand>, bool) {
        let mut complete = true;
        // Skip if pipeline has no steps configured
        if pipeline_def.is_empty() {
            debug!(
                session_id = %outputs.session_id,
                segment_index = %outputs.segment_index,
                "Skipping paired-segment pipeline: no steps configured"
            );
            return (Vec::new(), true);
        }

        let (input_paths, manifest) = super::inputs::build_pipeline_inputs(
            &outputs.session_id,
            &outputs.streamer_id,
            ManifestScope::Segment {
                index: outputs.segment_index,
            },
            vec![outputs.manifest_segment()],
        );

        info!(
            session_id = %outputs.session_id,
            streamer_id = %outputs.streamer_id,
            segment_index = %outputs.segment_index,
            inputs = %input_paths.len(),
            "Triggering paired-segment pipeline"
        );

        let start_commands =
            self.pipeline_coordinator
                .apply_event(PipelineCoordinationEvent::PairedDagStarted {
                    session_id: outputs.session_id.clone(),
                    streamer_id: outputs.streamer_id.clone(),
                    segment_index: outputs.segment_index,
                });
        if !start_commands.is_empty() {
            complete = false;
            warn!(
                session_id = %outputs.session_id,
                segment_index = %outputs.segment_index,
                commands = %start_commands.len(),
                "Ignoring unexpected commands from paired DAG start event"
            );
        }

        let before_root_jobs = Some(track_dag_context(
            &self.paired_dag_contexts,
            PairedDagContext {
                session_id: outputs.session_id.clone(),
                streamer_id: outputs.streamer_id.clone(),
                segment_index: outputs.segment_index,
                created_at: std::time::Instant::now(),
            },
        ));

        if let Err(e) = self
            .create_dag_pipeline_internal(
                &outputs.session_id,
                &outputs.streamer_id,
                input_paths,
                pipeline_def,
                before_root_jobs,
                Some(DagExecutionMetadata {
                    segment_index: Some(outputs.segment_index),
                    segment_source: Some(DagSegmentSource::Paired),
                    manifest: Some(manifest),
                }),
            )
            .await
        {
            tracing::error!(
                "Failed to create paired-segment pipeline for session {} segment {}: {}",
                outputs.session_id,
                outputs.segment_index,
                e
            );
            return (
                self.pipeline_coordinator
                    .apply_event(PipelineCoordinationEvent::PairedDagFailed {
                        session_id: outputs.session_id.clone(),
                        segment_index: outputs.segment_index,
                    }),
                false,
            );
        }

        (Vec::new(), complete)
    }

    /// Resolve both display fields from one streamer snapshot. Missing optional
    /// metadata does not prevent publication of an otherwise valid DAG.
    async fn lookup_streamer_metadata(
        &self,
        streamer_id: &str,
    ) -> (Option<String>, Option<String>) {
        let Some(port) = self.session_port.as_ref() else {
            return (None, None);
        };
        match port.get_streamer_meta(streamer_id).await {
            Ok(Some(meta)) => (Some(meta.name), meta.platform),
            Ok(None) => (None, None),
            Err(error) => {
                debug!(streamer_id, %error, "Failed to look up streamer metadata");
                (None, None)
            }
        }
    }

    /// Look up session metadata from the session port.
    /// Returns the most recent title and the session start time.
    pub(super) async fn lookup_session_meta(
        &self,
        session_id: &str,
    ) -> (Option<String>, Option<Timestamp>) {
        let Some(port) = self.session_port.as_ref() else {
            return (None, None);
        };

        match port.get_session_meta(session_id).await {
            Ok(Some(meta)) => (meta.title, Some(meta.started_at)),
            Ok(None) => (None, None),
            Err(e) => {
                debug!(
                    session_id = %session_id,
                    error = %e,
                    "Failed to look up session title"
                );
                (None, None)
            }
        }
    }

    /// Create a DAG pipeline with fan-in/fan-out support.
    ///
    /// Unlike sequential pipelines, DAG pipelines support:
    /// - Fan-out: One step can trigger multiple downstream steps
    /// - Fan-in: Multiple steps can merge their outputs before a downstream step
    /// - Fail-fast: Any step failure cancels all pending/running jobs in the DAG
    ///
    /// Returns the DAG ID and root job IDs for tracking.
    pub async fn create_dag_pipeline(
        &self,
        session_id: &str,
        streamer_id: &str,
        input_paths: Vec<String>,
        dag_definition: DagPipelineDefinition,
    ) -> Result<DagCreationResult> {
        self.create_dag_pipeline_internal(
            session_id,
            streamer_id,
            input_paths,
            dag_definition,
            None,
            None,
        )
        .await
    }

    /// Cancel a DAG execution.
    ///
    /// This also notifies the paired/session coordinators so session-complete orchestration
    /// can't get stuck waiting for a cancelled DAG to finish.
    pub async fn cancel_dag(&self, dag_id: &str) -> Result<u64> {
        let dag_scheduler = self.dag_scheduler.as_ref().ok_or_else(|| {
            crate::PipelineError::validation(
                "DAG scheduler not configured. Call with_dag_repository() first.",
            )
        })?;

        let update = dag_scheduler.cancel_dag_with_completion(dag_id).await?;
        if let Some(completion) = update.completion {
            self.handle_dag_completion(completion).await;
        }

        Ok(update.cancelled_count)
    }

    /// Delete a DAG execution together with its steps and jobs.
    ///
    /// A DAG that has not reached a terminal state is cancelled through [`Self::cancel_dag`]
    /// first, so the pipeline coordinator is told the DAG is over before
    /// `DagScheduler::delete_dag` removes the rows it would otherwise keep waiting on.
    pub async fn delete_dag(&self, dag_id: &str) -> Result<()> {
        let dag_scheduler = self.dag_scheduler.as_ref().ok_or_else(|| {
            crate::PipelineError::validation(
                "DAG scheduler not configured. Call with_dag_repository() first.",
            )
        })?;

        let dag = dag_scheduler.get_dag_status(dag_id).await?;
        if !dag.get_status().is_some_and(|status| status.is_terminal())
            && let Err(cancel_error) = self.cancel_dag(dag_id).await
        {
            // A DAG that became terminal between the two calls needs no stand-down. Any other
            // failure means jobs may still be running, and removing their rows would strand
            // them, so the delete does not proceed.
            let dag = dag_scheduler.get_dag_status(dag_id).await?;
            if !dag.get_status().is_some_and(|status| status.is_terminal()) {
                return Err(cancel_error);
            }
        }

        dag_scheduler.delete_dag(dag_id).await
    }

    pub(super) async fn execute_pipeline_commands(&self, commands: Vec<PipelineCommand>) {
        self.execute_pipeline_commands_with_status(commands).await;
    }

    pub(super) async fn execute_pipeline_commands_with_status(
        &self,
        commands: Vec<PipelineCommand>,
    ) -> bool {
        let mut complete = true;
        let mut pending = std::collections::VecDeque::from(commands);
        while let Some(command) = pending.pop_front() {
            match command {
                PipelineCommand::CreateSegmentDag {
                    session_id,
                    streamer_id,
                    segment_index,
                    source,
                    input_path,
                    pipeline,
                } => {
                    let (commands, succeeded) = self
                        .run_segment_pipeline_with_status(
                            session_id,
                            streamer_id,
                            segment_index,
                            source,
                            input_path,
                            pipeline,
                        )
                        .await;
                    pending.extend(commands);
                    complete &= succeeded;
                }
                PipelineCommand::CreatePairedSegmentDag { outputs, pipeline } => {
                    let (commands, succeeded) = self
                        .run_paired_segment_pipeline_with_status(outputs, pipeline)
                        .await;
                    pending.extend(commands);
                    complete &= succeeded;
                }
                PipelineCommand::CreateSessionCompleteDag { outputs, pipeline } => {
                    complete &= self.run_session_complete_pipeline(outputs, pipeline).await;
                }
                PipelineCommand::RecordSessionPipelineNotes { session_id, notes } => {
                    self.record_session_pipeline_notes(&session_id, &notes)
                        .await;
                }
            }
        }
        complete
    }

    /// Store `notes` on the session. They only explain what post-processing
    /// skipped, so a failure is logged and nothing else waits on it.
    async fn record_session_pipeline_notes(&self, session_id: &str, notes: &SessionPipelineNotes) {
        let Some(port) = &self.session_port else {
            return;
        };
        if let Err(error) = port.record_session_pipeline_notes(session_id, notes).await {
            warn!(session_id = %session_id, %error, "Failed to store session pipeline notes");
        }
    }

    #[cfg(test)]
    pub(super) async fn run_segment_pipeline(
        &self,
        session_id: String,
        streamer_id: String,
        segment_index: u32,
        source: SourceType,
        input_path: PathBuf,
        pipeline_def: DagPipelineDefinition,
    ) -> Vec<PipelineCommand> {
        self.run_segment_pipeline_with_status(
            session_id,
            streamer_id,
            segment_index,
            source,
            input_path,
            pipeline_def,
        )
        .await
        .0
    }

    async fn run_segment_pipeline_with_status(
        &self,
        session_id: String,
        streamer_id: String,
        segment_index: u32,
        source: SourceType,
        input_path: PathBuf,
        pipeline_def: DagPipelineDefinition,
    ) -> (Vec<PipelineCommand>, bool) {
        if pipeline_def.is_empty() {
            return (Vec::new(), true);
        }

        let start_commands =
            self.pipeline_coordinator
                .apply_event(PipelineCoordinationEvent::SegmentDagStarted {
                    session_id: session_id.clone(),
                    streamer_id: streamer_id.clone(),
                    segment_index,
                    source,
                });
        if !start_commands.is_empty() {
            warn!(
                session_id = %session_id,
                segment_index = %segment_index,
                source = ?source,
                commands = %start_commands.len(),
                "Ignoring unexpected commands from segment DAG start event"
            );
        }

        let before_root_jobs = Some(track_dag_context(
            &self.dag_segment_contexts,
            SegmentDagContext {
                session_id: session_id.clone(),
                streamer_id: streamer_id.clone(),
                segment_index,
                source,
                created_at: std::time::Instant::now(),
            },
        ));

        if let Err(e) = self
            .create_dag_pipeline_internal(
                &session_id,
                &streamer_id,
                vec![input_path.to_string_lossy().to_string()],
                pipeline_def,
                before_root_jobs,
                Some(DagExecutionMetadata {
                    segment_index: Some(segment_index),
                    segment_source: Some(source.segment_source()),
                    manifest: None,
                }),
            )
            .await
        {
            tracing::error!(
                "Failed to create {:?} segment pipeline for session {} segment {}: {}",
                source,
                session_id,
                segment_index,
                e
            );
            return (
                self.pipeline_coordinator.apply_event(
                    PipelineCoordinationEvent::SegmentDagFailed {
                        session_id,
                        segment_index,
                        source,
                    },
                ),
                false,
            );
        }

        (Vec::new(), start_commands.is_empty())
    }

    /// A manifest in `metadata` is stored on the DAG row and reaches every step
    /// job; only the paired-segment and session-complete runners supply one.
    /// Check a definition as [`Self::create_dag_pipeline`] would, without
    /// creating anything: workflows are expanded, presets resolved, and the
    /// structural, processor and sibling checks run on the result. Whatever
    /// creation would refuse is an error; option-driven deletion beside a
    /// reader is a warning. A repository failure is returned as `Err`.
    ///
    /// Once the definition resolves, it is also checked against `stage` for
    /// steps that do not fit it or that no file of a kind they use can reach;
    /// without a stage every kind of file is assumed to arrive. Those findings
    /// are only issues: creation runs such a definition and leaves its steps
    /// to skip what they cannot use.
    ///
    /// Missing external tools are reported as `tool_not_found` issues.
    pub async fn analyze_dag_definition(
        &self,
        dag_definition: DagPipelineDefinition,
        stage: Option<Stage>,
    ) -> Result<DagAnalysis> {
        self.analyze(dag_definition, stage, true).await
    }

    /// [`Self::analyze_dag_definition`] without looking for external tools, so
    /// no `tool_not_found` issue is reported and no tool is searched on disk.
    /// For callers that need only the errors, the stage-fit issues or the
    /// compatible stages.
    pub async fn analyze_dag_definition_without_tools(
        &self,
        dag_definition: DagPipelineDefinition,
        stage: Option<Stage>,
    ) -> Result<DagAnalysis> {
        self.analyze(dag_definition, stage, false).await
    }

    async fn analyze(
        &self,
        dag_definition: DagPipelineDefinition,
        stage: Option<Stage>,
        check_tools: bool,
    ) -> Result<DagAnalysis> {
        fn record(result: Result<()>, errors: &mut Vec<String>) -> Result<()> {
            match result {
                Ok(()) => Ok(()),
                Err(crate::PipelineError::Core(CoreError::Validation(message))) => {
                    errors.push(message);
                    Ok(())
                }
                Err(error) => Err(error),
            }
        }

        let mut analysis = DagAnalysis::default();
        let ids = lint::SubmittedIds::new(&dag_definition);
        let mut resolved = match self.expand_workflows_in_dag(dag_definition).await {
            Ok(expanded) => expanded,
            Err(crate::PipelineError::Core(CoreError::Validation(message))) => {
                analysis.errors.push(message);
                return Ok(analysis);
            }
            Err(error) => return Err(error),
        };
        for dag_step in &mut resolved.steps {
            match self.resolve_dag_step(&dag_step.step).await {
                Ok(step) => dag_step.step = step,
                Err(crate::PipelineError::Core(CoreError::Validation(message))) => {
                    analysis.errors.push(message)
                }
                Err(error) => return Err(error),
            }
        }
        if !analysis.errors.is_empty() {
            return Ok(analysis);
        }
        record(
            resolved.validate().map_err(Into::into),
            &mut analysis.errors,
        )?;
        record(
            self.validate_step_processors(&resolved),
            &mut analysis.errors,
        )?;
        record(validate_consuming_steps(&resolved), &mut analysis.errors)?;
        if !analysis.errors.is_empty() {
            return Ok(analysis);
        }
        for (consumer, readers, message) in consuming_step_warnings(&resolved) {
            let step_id = ids.of(consumer);
            let mut upstream = Vec::new();
            for reader in readers {
                let id = ids.of(reader);
                if id != step_id && !upstream.contains(&id) {
                    upstream.push(id);
                }
            }
            analysis.issues.push(lint::ValidationIssue::warning(
                lint::ValidationIssueCode::DeletesWhileRead,
                &step_id,
                lint::ValidationIssueParams {
                    upstream,
                    ..Default::default()
                },
                message,
            ));
        }
        let lookup = |job_type: &str| self.step_processor(job_type);
        analysis
            .issues
            .extend(lint::lint(&resolved, stage, &lookup, &ids));
        if check_tools {
            analysis
                .issues
                .extend(self.missing_tool_issues(&resolved, &ids).await);
        }
        // Multiple steps inside one embedded workflow map back to the same
        // workflow step id; collapse identical findings on that step.
        let mut unique_issues: Vec<lint::ValidationIssue> =
            Vec::with_capacity(analysis.issues.len());
        for issue in analysis.issues {
            if !unique_issues.iter().any(|existing| {
                existing.code == issue.code
                    && existing.step_id == issue.step_id
                    && existing.params == issue.params
            }) {
                unique_issues.push(issue);
            }
        }
        analysis.issues = unique_issues;
        analysis.compatible_stages = lint::compatible_stages(&resolved, &lookup);
        analysis.warnings = analysis
            .issues
            .iter()
            .filter(|issue| issue.severity == lint::IssueSeverity::Warning)
            .map(|issue| issue.message.clone())
            .collect();
        Ok(analysis)
    }

    pub(super) async fn create_dag_pipeline_internal(
        &self,
        session_id: &str,
        streamer_id: &str,
        input_paths: Vec<String>,
        dag_definition: DagPipelineDefinition,
        before_root_jobs: Option<BeforeRootJobsHook>,
        metadata: Option<DagExecutionMetadata>,
    ) -> Result<DagCreationResult> {
        let dag_scheduler = self.dag_scheduler.as_ref().ok_or_else(|| {
            crate::PipelineError::validation(
                "DAG scheduler not configured. Call with_dag_repository() first.",
            )
        })?;

        // First, expand any workflow steps in the DAG
        let expanded_dag = self.expand_workflows_in_dag(dag_definition).await?;

        // Resolve all steps in the DAG before creation (Presets -> Inline)
        let mut resolved_dag = expanded_dag;
        for dag_step in &mut resolved_dag.steps {
            let resolved = self.resolve_dag_step(&dag_step.step).await?;
            dag_step.step = resolved;
        }
        self.validate_step_processors(&resolved_dag)?;
        validate_consuming_steps(&resolved_dag)?;
        for (_, _, warning) in consuming_step_warnings(&resolved_dag) {
            warn!(session_id = %session_id, streamer_id = %streamer_id, "{warning}");
        }

        // Look up metadata for placeholder support
        let (streamer_name, platform) = self.lookup_streamer_metadata(streamer_id).await;
        let (session_title, session_start) = self.lookup_session_meta(session_id).await;

        // Delegate to DAG scheduler
        let result = dag_scheduler
            .create_dag_pipeline_with_hook(
                resolved_dag,
                &input_paths,
                DagRunContext {
                    streamer_id: Some(streamer_id.to_string()),
                    session_id: Some(session_id.to_string()),
                    streamer_name: streamer_name.clone(),
                    session_title: session_title.clone(),
                    platform: platform.clone(),
                    session_start,
                    manifest: None,
                },
                metadata,
                before_root_jobs,
            )
            .await?;

        info!(
            "Created DAG pipeline {} with {} steps ({} root jobs) for session {}, streamer {}, streamer name {}, session title {}",
            result.dag_id,
            result.total_steps,
            result.root_job_ids.len(),
            session_id,
            streamer_id,
            streamer_name.as_deref().unwrap_or_default(),
            session_title.unwrap_or_default(),
        );

        // Emit events for root jobs
        for job_id in &result.root_job_ids {
            let _ = self.event_tx.send(PipelineEvent::JobEnqueued {
                job_id: job_id.clone(),
                job_type: "dag_step".to_string(),
                streamer_id: streamer_id.to_string(),
                session_id: (!session_id.is_empty()).then(|| session_id.to_string()),
                streamer_name: streamer_name.clone(),
            });
        }

        // Check queue depth
        self.check_queue_depth();

        Ok(result)
    }

    /// Expand workflow steps in a DAG definition.
    ///
    /// For each step that is a `Workflow`, this method:
    /// 1. Looks up the workflow by name from the pipeline preset repository
    /// 2. Gets the workflow's `dag_definition` (its internal DAG structure)
    /// 3. Expands the workflow's steps into the parent DAG with prefixed IDs
    /// 4. Wires up dependencies correctly:
    ///    - Workflow's root steps inherit the original workflow step's `depends_on`
    ///    - Steps that depended on the workflow step now depend on the workflow's leaf steps
    ///
    /// This process is applied until no workflow steps remain (handles nested workflows).
    pub(super) async fn expand_workflows_in_dag(
        &self,
        mut dag: DagPipelineDefinition,
    ) -> Result<DagPipelineDefinition> {
        // Keep expanding until no workflow steps remain (handles nested workflows)
        let mut iteration = 0;
        const MAX_ITERATIONS: usize = 10; // Prevent infinite loops from circular workflow references

        loop {
            iteration += 1;
            if iteration > MAX_ITERATIONS {
                return Err(crate::PipelineError::validation(
                    "Maximum workflow expansion depth exceeded. Check for circular workflow references.",
                ));
            }

            // Find workflow steps that need expansion
            let workflow_steps: Vec<(usize, String)> = dag
                .steps
                .iter()
                .enumerate()
                .filter_map(|(idx, step)| {
                    if let PipelineStep::Workflow { name } = &step.step {
                        Some((idx, name.clone()))
                    } else {
                        None
                    }
                })
                .collect();

            if workflow_steps.is_empty() {
                break; // No more workflows to expand
            }

            // Process each workflow step
            for (workflow_step_idx, workflow_name) in workflow_steps.into_iter().rev() {
                // Process in reverse to maintain index validity.
                let workflow_step = &dag.steps[workflow_step_idx];
                let workflow_step_id = workflow_step.id.clone();
                let workflow_step_deps = workflow_step.depends_on.clone();

                // Look up the workflow
                let workflow_dag = self.lookup_workflow(&workflow_name).await?;

                // Find workflow's root and leaf steps
                let root_step_ids: HashSet<String> = workflow_dag
                    .root_steps()
                    .iter()
                    .map(|s| s.id.clone())
                    .collect();

                // Create a prefix to avoid ID collisions
                let prefix = format!("{}__", workflow_step_id);

                // Build expanded steps with prefixed IDs
                let expanded_steps: Vec<DagStep> = workflow_dag
                    .steps
                    .iter()
                    .map(|s| {
                        let new_id = format!("{}{}", prefix, s.id);
                        let new_deps: Vec<String> = if root_step_ids.contains(&s.id) {
                            // Root steps inherit the original workflow step's dependencies
                            workflow_step_deps.clone()
                        } else {
                            // Internal steps get prefixed dependencies
                            s.depends_on
                                .iter()
                                .map(|d| format!("{}{}", prefix, d))
                                .collect()
                        };
                        DagStep {
                            id: new_id,
                            step: s.step.clone(),
                            depends_on: new_deps,
                            retry: s.retry.clone(),
                            timeout_secs: s.timeout_secs,
                        }
                    })
                    .collect();

                // Find steps that depend on the workflow step and update their dependencies.
                //
                // Taken in `leaf_steps()` order, which follows the workflow definition:
                // `DagRepository::complete_step_and_check_dependents` merges a step's inputs
                // in `depends_on` order, so the order recorded here decides the input order a
                // fan-in step downstream of this workflow receives.
                let prefixed_leaf_ids: Vec<String> = workflow_dag
                    .leaf_steps()
                    .iter()
                    .map(|s| format!("{}{}", prefix, s.id))
                    .collect();

                for step in &mut dag.steps {
                    if step.depends_on.contains(&workflow_step_id) {
                        // Remove the workflow step ID and add the workflow's leaf step IDs
                        step.depends_on.retain(|d| d != &workflow_step_id);
                        step.depends_on.extend(prefixed_leaf_ids.clone());
                    }
                }

                // Remove the workflow step and insert the expanded steps
                dag.steps.remove(workflow_step_idx);
                dag.steps
                    .splice(workflow_step_idx..workflow_step_idx, expanded_steps);
            }
        }

        Ok(dag)
    }

    /// Look up a workflow by name and return its DAG definition.
    pub(super) async fn lookup_workflow(&self, name: &str) -> Result<DagPipelineDefinition> {
        let repo = self.pipeline_preset_repo.as_ref().ok_or_else(|| {
            crate::PipelineError::validation(format!(
                "No pipeline preset repository, cannot expand workflow '{}'",
                name
            ))
        })?;

        let workflow = repo
            .get_pipeline_preset_by_name(name)
            .await
            .map_err(|e| crate::PipelineError::database(e.to_string()))?
            .ok_or_else(|| {
                crate::PipelineError::validation(format!("Workflow '{}' not found", name))
            })?;

        // Get the DAG definition from the workflow
        let dag_def = workflow.get_dag_definition().ok_or_else(|| {
            crate::PipelineError::validation(format!(
                "Workflow '{}' does not have a DAG definition. Only DAG-based workflows can be embedded.",
                name
            ))
        })?;

        Ok(dag_def)
    }

    /// Resolve a DAG step's PipelineStep to an Inline step.
    pub(super) async fn resolve_dag_step(&self, step: &PipelineStep) -> Result<PipelineStep> {
        match step {
            PipelineStep::Preset { name } => {
                if let Some(repo) = &self.preset_repo {
                    match repo.get_preset_by_name(name).await {
                        Ok(Some(preset)) => {
                            let config = if !preset.config.is_empty() {
                                serde_json::from_str(&preset.config)
                                    .map_err(|error| crate::PipelineError::validation(format!(
                                        "Invalid JSON in job preset '{name}': {:?} at line {}, column {}",
                                        error.classify(), error.line(), error.column(),
                                    )))?
                            } else {
                                serde_json::Value::Null
                            };
                            Ok(PipelineStep::Inline {
                                processor: preset.processor,
                                config,
                            })
                        }
                        Ok(None) => {
                            // Fallback: assume name is processor
                            Ok(PipelineStep::Inline {
                                processor: name.clone(),
                                config: serde_json::Value::Null,
                            })
                        }
                        Err(e) => Err(crate::PipelineError::database(e.to_string())),
                    }
                } else {
                    // No repo, fallback
                    Ok(PipelineStep::Inline {
                        processor: name.clone(),
                        config: serde_json::Value::Null,
                    })
                }
            }
            PipelineStep::Workflow { name } => {
                // Workflows should be expanded before DAG creation
                Err(crate::PipelineError::validation(format!(
                    "Workflow '{}' should be resolved before DAG creation. \
                     Expand workflows into individual DAG steps.",
                    name
                )))
            }
            PipelineStep::Inline { .. } => Ok(step.clone()),
        }
    }

    /// Job types accepted by at least one processor in `self.processors`.
    ///
    /// `start_with_dag_scheduler` hands each pool only its own processors' `job_types()`, and
    /// `JobQueue::dequeue` uses that list as a claim filter. A job whose type is outside this
    /// set is therefore never claimed by any pool.
    pub(super) fn supported_job_types(&self) -> HashSet<&'static str> {
        self.processors
            .iter()
            .flat_map(|processor| processor.job_types())
            .collect()
    }

    /// Every registered processor with its contract, in registration order.
    /// A processor's first job type is its name and the rest are aliases.
    pub fn registered_processors(&self) -> Vec<RegisteredProcessor> {
        self.processors
            .iter()
            .map(|processor| {
                let mut job_types = processor.job_types().into_iter();
                let name = job_types.next().unwrap_or_else(|| processor.name());
                RegisteredProcessor {
                    name,
                    aliases: job_types.collect(),
                    contract: processor.contract(),
                }
            })
            .collect()
    }

    /// External tools required by `dag` and which of them are missing on this
    /// machine, reusing the TTL-cached command probe used by DAG validation.
    pub async fn inspect_dag_tools(
        &self,
        dag: DagPipelineDefinition,
    ) -> Result<(
        Vec<srec_core::domain::processor::Tool>,
        Vec<srec_core::domain::processor::Tool>,
    )> {
        let mut resolved = self.expand_workflows_in_dag(dag).await?;
        for dag_step in &mut resolved.steps {
            dag_step.step = self.resolve_dag_step(&dag_step.step).await?;
        }
        let wanted = self.collect_dag_tool_commands(&resolved);
        self.ensure_tool_commands_checked(wanted.iter().map(|(_, _, cmd)| cmd.clone()).collect())
            .await;
        let now = std::time::Instant::now();
        let mut required = Vec::new();
        let mut missing = Vec::new();
        for (_, tool, command) in wanted {
            if !required.contains(&tool) {
                required.push(tool);
            }
            let found = self
                .tool_checks
                .get(&command)
                .filter(|entry| now.duration_since(entry.0) < TOOL_CHECK_TTL)
                .map(|entry| entry.1);
            if found == Some(false) && !missing.contains(&tool) {
                missing.push(tool);
            }
        }
        Ok((required, missing))
    }

    fn collect_dag_tool_commands<'a>(
        &self,
        dag: &'a DagPipelineDefinition,
    ) -> Vec<(&'a str, srec_core::domain::processor::Tool, String)> {
        let mut wanted = Vec::new();
        for step in &dag.steps {
            let PipelineStep::Inline { processor, config } = &step.step else {
                continue;
            };
            let Some(runner) = self.processors.iter().find(|p| p.can_process(processor)) else {
                continue;
            };
            let config = (!config.is_null()).then(|| config.to_string());
            for &tool in runner.contract().tools {
                if let Some(command) = runner.tool_command(tool, config.as_deref()) {
                    wanted.push((step.id.as_str(), tool, command));
                }
            }
        }
        wanted
    }

    async fn ensure_tool_commands_checked(&self, commands: Vec<String>) {
        let now = std::time::Instant::now();
        let mut unchecked: Vec<String> = commands
            .into_iter()
            .filter(|command| {
                self.tool_checks
                    .get(command)
                    .filter(|entry| now.duration_since(entry.0) < TOOL_CHECK_TTL)
                    .is_none()
            })
            .collect();
        unchecked.sort_unstable();
        unchecked.dedup();
        if unchecked.is_empty() {
            return;
        }
        let checked = tokio::task::spawn_blocking(move || {
            unchecked
                .into_iter()
                .map(|command| {
                    let found = srec_core::utils::tools::is_runnable(&command);
                    (command, found)
                })
                .collect::<Vec<_>>()
        })
        .await;
        match checked {
            Ok(checked) => {
                self.tool_checks
                    .retain(|_, (at, _)| now.duration_since(*at) < TOOL_CHECK_TTL);
                for (command, found) in checked {
                    self.tool_checks.insert(command, (now, found));
                }
            }
            Err(error) => warn!(%error, "Checking pipeline tool commands failed"),
        }
    }

    async fn missing_tool_issues(
        &self,
        dag: &DagPipelineDefinition,
        ids: &lint::SubmittedIds,
    ) -> Vec<lint::ValidationIssue> {
        let wanted = self.collect_dag_tool_commands(dag);
        self.ensure_tool_commands_checked(wanted.iter().map(|(_, _, cmd)| cmd.clone()).collect())
            .await;

        let now = std::time::Instant::now();
        let fresh = |command: &str| {
            self.tool_checks
                .get(command)
                .filter(|entry| now.duration_since(entry.0) < TOOL_CHECK_TTL)
                .map(|entry| entry.1)
        };

        wanted
            .into_iter()
            .filter(|(_, _, command)| fresh(command) == Some(false))
            .map(|(step_id, tool, command)| {
                lint::ValidationIssue::warning(
                    lint::ValidationIssueCode::ToolNotFound,
                    &ids.of(step_id),
                    lint::ValidationIssueParams {
                        tool: Some(tool),
                        ..Default::default()
                    },
                    format!(
                        "Step '{step_id}' runs {}, but '{command}' was not found",
                        tool.as_str()
                    ),
                )
            })
            .collect()
    }

    /// The processor that runs `job_type`, as the definition checks need it.
    pub(super) fn step_processor(&self, job_type: &str) -> Option<lint::StepProcessor> {
        self.processors
            .iter()
            .find(|processor| processor.can_process(job_type))
            .map(|processor| lint::StepProcessor {
                contract: processor.contract(),
                uploads: processor.processor_type() == ProcessorType::Upload,
            })
    }

    /// Reject a resolved DAG definition that names a processor no pool can run.
    ///
    /// Such a step's job would be enqueued and never claimed, holding its step in PROCESSING
    /// and its DAG out of a terminal state forever — which also blocks the session-complete
    /// gating in `PipelineCoordinator`. Callers pass a definition whose steps
    /// `resolve_dag_step` has already turned into `PipelineStep::Inline`.
    pub(super) fn validate_step_processors(&self, dag: &DagPipelineDefinition) -> Result<()> {
        let supported = self.supported_job_types();

        let unknown: Vec<String> = dag
            .steps
            .iter()
            .filter_map(|dag_step| match &dag_step.step {
                PipelineStep::Inline { processor, .. }
                    if !supported.contains(processor.as_str()) =>
                {
                    Some(format!("'{}' (step '{}')", processor, dag_step.id))
                }
                _ => None,
            })
            .collect();

        if unknown.is_empty() {
            return Ok(());
        }

        let mut known: Vec<&str> = supported.into_iter().collect();
        known.sort_unstable();

        Err(crate::PipelineError::validation(format!(
            "Pipeline references unknown processor(s): {}. Available processors: {}",
            unknown.join(", "),
            known.join(", ")
        )))
    }
}

/// How long a tool command found or missing by validation is trusted before
/// it is looked up again; installing a tool shows up within this time.
const TOOL_CHECK_TTL: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether a resolved step removes the files it receives: a `delete`, an rclone
/// or copy/move step in `move` mode, or a Baidu Netdisk upload that deletes its
/// local files. A `Preset` or `Workflow` step is never reported; callers pass
/// definitions that `resolve_dag_step` and `expand_workflows_in_dag` have
/// already turned into `PipelineStep::Inline`.
fn consumes_inputs(step: &PipelineStep) -> bool {
    let PipelineStep::Inline { processor, config } = step else {
        return false;
    };
    let flag = |key: &str| config.get(key).and_then(serde_json::Value::as_bool) == Some(true);
    let operation_is_move = || {
        config
            .get("operation")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|operation| operation.eq_ignore_ascii_case("move"))
    };
    match processor.as_str() {
        "delete" | "cleanup" => true,
        "rclone" | "rship" | "upload" | "copy_move" => operation_is_move(),
        "baidupcs" | "aliyunpan" | "clouddrive2" => flag("remove_source_after_upload"),
        _ => false,
    }
}

/// Whether a resolved step deletes its sources through a processor option once
/// it has succeeded, and which option does it: `remux`, `merge`, and `metadata`
/// with `remove_input_on_success`, `ass_burnin` deleting its source videos or
/// subtitles, `danmaku_factory` deleting its source XML.
fn removes_inputs_on_success(step: &PipelineStep) -> Option<&'static str> {
    let PipelineStep::Inline { processor, config } = step else {
        return None;
    };
    let flag = |key: &'static str| {
        (config.get(key).and_then(serde_json::Value::as_bool) == Some(true)).then_some(key)
    };
    match processor.as_str() {
        "remux" | "merge" | "concat" | "join" | "metadata" => flag("remove_input_on_success"),
        "ass_burnin" => {
            flag("delete_source_videos_on_success").or_else(|| flag("delete_source_ass_on_success"))
        }
        "danmaku_factory" => flag("delete_source_xml_on_success"),
        _ => None,
    }
}

/// Steps that read the same files as `consumer` without being ordered before
/// it: they share a parent with it (root steps share the pipeline's inputs) and
/// are not among its ancestors, so fan-out may run them at the same time.
fn concurrent_readers<'a>(
    dag: &'a DagPipelineDefinition,
    consumer: &srec_sqlite::models::DagStep,
) -> Vec<&'a str> {
    // Every step that finishes before `consumer` may start is an ancestor of it.
    let mut ancestors = HashSet::new();
    let mut queue: Vec<String> = consumer.depends_on.clone();
    while let Some(current) = queue.pop() {
        if ancestors.contains(&current) {
            continue;
        }
        if let Some(upstream) = dag.get_step(&current) {
            queue.extend(upstream.depends_on.iter().cloned());
        }
        ancestors.insert(current);
    }
    let shares_parent = |other: &srec_sqlite::models::DagStep| {
        if consumer.depends_on.is_empty() {
            other.depends_on.is_empty()
        } else {
            other
                .depends_on
                .iter()
                .any(|parent| consumer.depends_on.contains(parent))
        }
    };
    dag.steps
        .iter()
        .filter(|other| other.id != consumer.id)
        .filter(|other| shares_parent(other))
        .filter(|other| !ancestors.contains(other.id.as_str()))
        .map(|other| other.id.as_str())
        .collect()
}

/// What `consumer` receives: the pipeline's inputs for a root step, otherwise
/// the outputs of its parents.
fn shared_files_description(consumer: &srec_sqlite::models::DagStep) -> String {
    if consumer.depends_on.is_empty() {
        "the pipeline's inputs".to_string()
    } else {
        format!("the outputs of {}", quoted_list(&consumer.depends_on))
    }
}

fn quoted_list<S: AsRef<str>>(ids: &[S]) -> String {
    ids.iter()
        .map(|id| format!("'{}'", id.as_ref()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn those_steps(count: usize) -> &'static str {
    if count == 1 {
        "that step"
    } else {
        "those steps"
    }
}

/// Reject a step that removes its inputs while a sibling still reads them.
///
/// Fan-out hands the same output paths to every dependent of a step, and those
/// dependents run concurrently. A `delete` or `move` next to a `thumbnail` on
/// the same parent therefore races the thumbnail for the file. The consuming
/// step must depend, directly or through other steps, on every other step that
/// reads the same outputs; root steps read the pipeline's inputs and count as
/// sharing one parent.
fn validate_consuming_steps(dag: &DagPipelineDefinition) -> Result<()> {
    for consumer in dag.steps.iter().filter(|step| consumes_inputs(&step.step)) {
        let readers = concurrent_readers(dag, consumer);
        if readers.is_empty() {
            continue;
        }
        return Err(crate::PipelineError::validation(format!(
            "Step '{}' removes {} while {} still read them; make '{}' depend on {} so it runs after them",
            consumer.id,
            shared_files_description(consumer),
            quoted_list(&readers),
            consumer.id,
            those_steps(readers.len())
        )));
    }
    Ok(())
}

/// Warn about a step that deletes its sources through a processor option while
/// a sibling still reads them. Unlike an explicit `delete` or `move` this is
/// not rejected: the files go only after the step itself has succeeded, so a
/// sibling that finishes first is unaffected and the outcome depends on
/// scheduling rather than being wrong every time.
/// Each warning comes with the id of the consuming step and the ids of the
/// concurrent readers.
fn consuming_step_warnings(dag: &DagPipelineDefinition) -> Vec<(&str, Vec<&str>, String)> {
    dag.steps
        .iter()
        .filter_map(|consumer| {
            let option = removes_inputs_on_success(&consumer.step)?;
            let readers = concurrent_readers(dag, consumer);
            (!readers.is_empty()).then(|| {
                let message = format!(
                    "Step '{}' deletes {} once it succeeds ({}) while {} still read them; whichever finishes first decides whether the other finds its files. Make '{}' depend on {} or turn the option off",
                    consumer.id,
                    shared_files_description(consumer),
                    option,
                    quoted_list(&readers),
                    consumer.id,
                    those_steps(readers.len())
                );
                (consumer.id.as_str(), readers, message)
            })
        })
        .collect()
}
