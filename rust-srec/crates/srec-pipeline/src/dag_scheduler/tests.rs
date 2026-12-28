use std::collections::HashMap;

use super::handover::{collect_outputs, executions_by_step};
use super::*;
use crate::JobFailureOutcome;
use crate::job_queue::{AttemptToken, parse_job_state};
use srec_core::CoreError;
use srec_sqlite::models::{DagExecutionStatus, DagStepStatus, JobDbModel};

#[tokio::test]
async fn completion_reuses_atomic_snapshots_and_keeps_guarded_downstream_publication() {
    use crate::repositories::{SqlxDagRepository, SqlxJobRepository};
    use srec_sqlite::test_support::SqlTrace;
    let pool = setup_test_pool().await;
    let dags = Arc::new(SqlxDagRepository::new(pool.clone(), pool.clone()));
    let jobs = Arc::new(SqlxJobRepository::new(pool.clone(), pool.clone()));
    let queue = Arc::new(JobQueue::with_repository(Default::default(), jobs.clone()));
    let scheduler = DagScheduler::new(queue, dags.clone(), jobs.clone());
    let created = scheduler
        .create_dag_pipeline(
            two_step_pipeline("atomic snapshots"),
            &["input.flv".to_owned()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let steps = dags.get_steps_by_dag(&created.dag_id).await.unwrap();
    let first = steps.iter().find(|step| step.step_id == "A").unwrap();
    let trace = SqlTrace::install(&pool).await;
    let update = scheduler
        .on_job_completed(
            &first.id,
            &["first.mp4".to_owned()],
            Some("Streamer"),
            Some("Title"),
            Some("twitch"),
            None,
        )
        .await
        .unwrap();
    assert_eq!(update.new_job_ids.len(), 1);
    assert!(update.completion.is_none());
    // One row fetch decides readiness inside the transaction, and one point
    // read of the step's job decides its outcome; the only other read is the
    // DAG reload for the completion check.
    let statements = trace.statements();
    assert_eq!(
        statements
            .iter()
            .filter(|sql| sql.starts_with("SELECT "))
            .count(),
        3,
        "{statements:?}"
    );
    assert_eq!(
        statements
            .iter()
            .filter(|sql| sql.starts_with("SELECT * FROM dag_execution WHERE id ="))
            .count(),
        1
    );
    assert!(
        !statements
            .iter()
            .any(|sql| sql.starts_with("SELECT * FROM dag_step_execution WHERE id ="))
    );
    assert!(statements.iter().any(|sql| {
        sql.starts_with("UPDATE dag_step_execution SET status = 'PROCESSING'")
            && sql.contains("AND job_id IS NULL")
            && sql.contains("SELECT status FROM dag_execution")
    }));
    let replay = scheduler
        .on_job_completed(&first.id, &["wrong.mp4".to_owned()], None, None, None, None)
        .await
        .unwrap();
    assert!(replay.new_job_ids.is_empty());
    assert_eq!(
        dags.get_dag(&created.dag_id).await.unwrap().completed_steps,
        1
    );
    let downstream = jobs.get_job(&update.new_job_ids[0]).await.unwrap();
    let state: serde_json::Value = serde_json::from_str(&downstream.state).unwrap();
    assert_eq!(state["streamer_name"], "Streamer");
    assert_eq!(state["session_title"], "Title");
    assert_eq!(state["platform"], "twitch");
    let second = downstream.dag_step_execution_id.unwrap();
    for output in ["final.mp4", "duplicate-must-not-replace.mp4"] {
        let update = scheduler
            .on_job_completed(&second, &[output.to_owned()], None, None, None, None)
            .await
            .unwrap();
        let completion = update.completion.unwrap();
        assert!(completion.succeeded);
        assert_eq!(completion.dag_id, created.dag_id);
        assert_eq!(completion.outputs, vec!["final.mp4"]);
    }
    assert_eq!(
        dags.get_dag(&created.dag_id).await.unwrap().completed_steps,
        2
    );
    pool.close().await;
}

use crate::JobQueue;
use crate::repositories::dag::DagRepository;
use crate::repositories::job::JobRepository;
use srec_sqlite::models::dag::DagStepExecutionDbModel;
use srec_sqlite::models::{DagPipelineDefinition, DagStep, JobStatus, PipelineStep};
use std::sync::Arc;

/// A migrated in-memory database on one connection, which `run_migrations` restores
/// from srec-sqlite's migration template instead of replaying every migration.
async fn setup_test_pool() -> sqlx::SqlitePool {
    let pool = srec_sqlite::init_pool_with_size("sqlite::memory:", 1)
        .await
        .unwrap();
    srec_sqlite::run_migrations(&pool).await.unwrap();
    pool
}

/// Leaf outputs come in definition order whatever the row order, each path once; a
/// missing or unreadable leaf marks the collection incomplete without losing the
/// valid outputs.
#[test]
fn leaf_collection_is_ordered_deduped_and_reports_incomplete_data() {
    // Graph: A -> B, A -> C (leaves are B, C), rows given C then B.
    let def = DagPipelineDefinition::new(
        "test",
        vec![
            DagStep::new("A", PipelineStep::inline("noop", serde_json::json!({}))),
            DagStep::with_dependencies(
                "B",
                PipelineStep::inline("noop", serde_json::json!({})),
                vec!["A".to_string()],
            ),
            DagStep::with_dependencies(
                "C",
                PipelineStep::inline("noop", serde_json::json!({})),
                vec!["A".to_string()],
            ),
        ],
    );
    let mut exec_b = DagStepExecutionDbModel::new("dag1", "B", &["A".to_string()]);
    exec_b.set_outputs(&["x".to_string(), "y".to_string()]);
    let mut exec_c = DagStepExecutionDbModel::new("dag1", "C", &["A".to_string()]);
    exec_c.set_outputs(&["y".to_string(), "z".to_string()]);
    let executions = [exec_c, exec_b];
    let collected = collect_outputs(def.output_steps(), &executions_by_step(&executions));
    assert!(collected.complete);
    assert_eq!(collected.paths, vec!["x", "y", "z"]);

    let definition = DagPipelineDefinition::new(
        "leaves",
        vec![
            DagStep::new(
                "missing",
                PipelineStep::inline("remux", serde_json::json!({})),
            ),
            DagStep::new(
                "corrupt",
                PipelineStep::inline("remux", serde_json::json!({})),
            ),
            DagStep::new("good", PipelineStep::inline("remux", serde_json::json!({}))),
        ],
    );
    let mut corrupt = DagStepExecutionDbModel::new("dag", "corrupt", &[]);
    corrupt.outputs = Some("not JSON".to_owned());
    let mut good = DagStepExecutionDbModel::new("dag", "good", &[]);
    good.set_outputs(&[
        "A.mp4".to_owned(),
        "a.mp4".to_owned(),
        "last.mp4".to_owned(),
    ]);
    let executions = [good, corrupt];
    let collected = collect_outputs(definition.output_steps(), &executions_by_step(&executions));
    assert!(!collected.complete);
    // Windows and the default macOS file systems fold case, so the two
    // spellings are one file there (see `utils::fs::path_dedup_key`).
    assert_eq!(
        collected.paths,
        if cfg!(any(windows, target_os = "macos")) {
            vec!["A.mp4", "last.mp4"]
        } else {
            vec!["A.mp4", "a.mp4", "last.mp4"]
        }
    );
}

/// Deleting a DAG removes job rows outright, so a job a worker is still running has to be
/// told to stop and everything the queue holds for it has to go with the rows.
#[tokio::test]
async fn test_delete_dag_stands_down_active_jobs() {
    let pool = setup_test_pool().await;
    let dag_repo = Arc::new(crate::repositories::dag::SqlxDagRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let job_repo = Arc::new(crate::repositories::job::SqlxJobRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let job_queue = Arc::new(JobQueue::with_repository(
        Default::default(),
        job_repo.clone(),
    ));
    let scheduler = DagScheduler::new(job_queue.clone(), dag_repo, job_repo.clone());
    let dag_def = DagPipelineDefinition::new(
        "delete stands down jobs",
        vec![DagStep::new(
            "A",
            PipelineStep::inline("noop", serde_json::json!({})),
        )],
    );

    let created = scheduler
        .create_dag_pipeline(
            dag_def,
            &["/input.flv".to_string()],
            DagRunContext::default(),
        )
        .await
        .unwrap();

    // Stands in for a worker claiming the job: dequeue is what registers its token.
    let (claimed, token) = job_queue
        .dequeue(None)
        .await
        .unwrap()
        .expect("the root job is claimable");
    assert_eq!(claimed.id, created.root_job_ids[0]);
    assert!(!token.is_cancelled());
    assert_eq!(job_queue.depth(), 1);

    scheduler.delete_dag(&created.dag_id).await.unwrap();

    assert!(
        token.is_cancelled(),
        "a worker inside Processor::process must be told the job is gone"
    );
    assert_eq!(
        job_queue.depth(),
        0,
        "the deleted job still counted as queued"
    );
    assert!(job_queue.get_job(&claimed.id).await.unwrap().is_none());
    assert!(job_queue.attempt_token(&claimed.id).is_none());
    assert!(job_repo.get_job(&claimed.id).await.is_err());
}

/// Every path that materializes a step job — publication, completion of a
/// dependency, retry fan-out and startup recovery — must copy the DAG row's
/// manifest into the job so the processor can pair videos with danmu, and
/// give it the session's placeholder metadata. Retry fan-out has no session
/// context of its own, so it recovers the metadata from a sibling's job.
#[tokio::test]
async fn job_metadata_and_manifest_reach_jobs_created_by_every_materialization_path() {
    use crate::manifest::{ManifestScope, ManifestSegment, PipelineInputManifest};
    let pool = setup_test_pool().await;
    let dag_repo = Arc::new(crate::repositories::dag::SqlxDagRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let job_repo = Arc::new(crate::repositories::job::SqlxJobRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let scheduler = DagScheduler::new(
        Arc::new(JobQueue::with_repository(
            Default::default(),
            job_repo.clone(),
        )),
        dag_repo.clone(),
        job_repo.clone(),
    );
    let manifest = PipelineInputManifest::new(
        "session-1",
        "streamer-1",
        ManifestScope::Segment { index: 4 },
        vec![ManifestSegment {
            segment_index: 4,
            video: vec!["/rec/4.mp4".to_string()],
            danmu: vec!["/rec/4.xml".to_string()],
            paired: Vec::new(),
        }],
    );
    let manifest_value = serde_json::to_value(&manifest).unwrap();
    let state_manifest = |job: &JobDbModel| -> serde_json::Value {
        let state: serde_json::Value = serde_json::from_str(&job.state).unwrap();
        state["manifest"].clone()
    };
    let session_start = jiff::fmt::temporal::DateTimeParser::new()
        .parse_timestamp("2024-01-01T23:30:00Z")
        .unwrap();
    let session_start_ms = |job: &JobDbModel| -> Option<i64> {
        let state: serde_json::Value = serde_json::from_str(&job.state).unwrap();
        state["session_start_ms"].as_i64()
    };

    let created = scheduler
        .create_dag_pipeline_with_hook(
            two_step_pipeline("manifest propagation"),
            &["/rec/4.mp4".to_string(), "/rec/4.xml".to_string()],
            DagRunContext {
                streamer_id: Some("streamer-1".to_string()),
                session_id: Some("session-1".to_string()),
                streamer_name: Some("Streamer".to_string()),
                session_start: Some(session_start),
                ..DagRunContext::default()
            },
            Some(DagExecutionMetadata {
                segment_index: Some(4),
                segment_source: Some(DagSegmentSource::Paired),
                manifest: Some(manifest.clone()),
            }),
            None,
        )
        .await
        .unwrap();

    let dag = dag_repo.get_dag(&created.dag_id).await.unwrap();
    assert_eq!(
        input_manifest(&dag).as_deref(),
        Some(&manifest),
        "publication stores the manifest on the DAG row"
    );
    let root = job_repo.get_job(&created.root_job_ids[0]).await.unwrap();
    assert_eq!(state_manifest(&root), manifest_value, "root job");
    let parsed = parse_job_state(&root.state);
    assert_eq!(parsed.manifest.as_deref(), Some(&manifest));
    assert_eq!(parsed.streamer_name.as_deref(), Some("Streamer"));
    assert_eq!(
        session_start_ms(&root),
        Some(session_start.as_millisecond())
    );

    // Completion of A creates B from the DAG row, not from A's job state.
    let update = scheduler
        .on_job_completed(
            root.dag_step_execution_id.as_deref().unwrap(),
            &["/rec/4.mp4".to_string(), "/rec/4.ass".to_string()],
            None,
            None,
            None,
            Some(session_start),
        )
        .await
        .unwrap();
    assert_eq!(update.new_job_ids.len(), 1);
    let downstream = job_repo.get_job(&update.new_job_ids[0]).await.unwrap();
    assert_eq!(state_manifest(&downstream), manifest_value, "completion");
    assert_eq!(
        session_start_ms(&downstream),
        Some(session_start.as_millisecond()),
        "completion"
    );

    // Retry fan-out: B is BLOCKED again without a job row.
    let step_b = dag_repo
        .get_step(downstream.dag_step_execution_id.as_deref().unwrap())
        .await
        .unwrap();
    sqlx::query("UPDATE dag_step_execution SET status = 'BLOCKED', job_id = NULL WHERE id = ?")
        .bind(&step_b.id)
        .execute(&pool)
        .await
        .unwrap();
    let retried = scheduler
        .enqueue_now_ready_steps(&created.dag_id)
        .await
        .unwrap()
        .new_job_ids;
    assert_eq!(retried.len(), 1);
    let retried_job = job_repo.get_job(&retried[0]).await.unwrap();
    assert_eq!(
        state_manifest(&retried_job),
        manifest_value,
        "retry fan-out"
    );
    assert_eq!(
        parse_job_state(&retried_job.state).streamer_name.as_deref(),
        Some("Streamer"),
        "retry fan-out"
    );
    assert_eq!(
        session_start_ms(&retried_job),
        Some(session_start.as_millisecond()),
        "retry fan-out"
    );

    // Startup recovery materializes a PENDING step through the same row once
    // no live job references the step any more.
    sqlx::query("UPDATE job SET status = 'CANCELLED' WHERE dag_step_execution_id = ?")
        .bind(&step_b.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE dag_step_execution SET status = 'PENDING', job_id = NULL WHERE id = ?")
        .bind(&step_b.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(scheduler.recover_dag_jobs().await.unwrap(), 1);
    let recovered_step = dag_repo.get_step(&step_b.id).await.unwrap();
    let recovered_job = job_repo
        .get_job(recovered_step.job_id.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(state_manifest(&recovered_job), manifest_value, "recovery");

    // A DAG without a manifest yields jobs without one.
    let plain = scheduler
        .create_dag_pipeline(
            two_step_pipeline("no manifest"),
            &["/input.flv".to_string()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let plain_root = job_repo.get_job(&plain.root_job_ids[0]).await.unwrap();
    assert!(parse_job_state(&plain_root.state).manifest.is_none());
    assert!(input_manifest(&dag_repo.get_dag(&plain.dag_id).await.unwrap()).is_none());
}

/// Retry fan-out and startup recovery decide readiness from rows a live
/// completion may have advanced in between; a step that already has a job
/// is skipped instead of failing the whole DAG.
#[tokio::test]
async fn already_materialized_step_does_not_fail_the_dag() {
    let pool = setup_test_pool().await;
    let dag_repo = Arc::new(crate::repositories::dag::SqlxDagRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let job_repo = Arc::new(crate::repositories::job::SqlxJobRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let scheduler = DagScheduler::new(
        Arc::new(JobQueue::with_repository(
            Default::default(),
            job_repo.clone(),
        )),
        dag_repo.clone(),
        job_repo.clone(),
    );
    let created = scheduler
        .create_dag_pipeline(
            two_step_pipeline("materialization race"),
            &["/input.flv".to_string()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let steps = dag_repo.get_steps_by_dag(&created.dag_id).await.unwrap();
    let step_a = steps.iter().find(|step| step.step_id == "A").unwrap();
    let step_b = steps.iter().find(|step| step.step_id == "B").unwrap();
    // Another materialization attached a job to B before this completion
    // got to it.
    let mut elsewhere = JobDbModel::new_pipeline_step("noop", "[]", "[]", 0, None, None);
    elsewhere.pipeline_id = Some(created.dag_id.clone());
    elsewhere.dag_step_execution_id = Some(step_b.id.clone());
    job_repo.create_job(&elsewhere).await.unwrap();
    sqlx::query("UPDATE dag_step_execution SET job_id = ? WHERE id = ?")
        .bind(&elsewhere.id)
        .bind(&step_b.id)
        .execute(&pool)
        .await
        .unwrap();

    let update = scheduler
        .on_job_completed(&step_a.id, &["/a.mp4".to_string()], None, None, None, None)
        .await
        .unwrap();
    assert!(update.new_job_ids.is_empty());
    assert!(update.completion.is_none());
    let dag = dag_repo.get_dag(&created.dag_id).await.unwrap();
    assert_eq!(dag.get_status(), Some(DagExecutionStatus::Processing));
    assert_eq!(dag.error, None);
    assert_eq!(
        dag_repo.get_step(&step_b.id).await.unwrap().job_id,
        Some(elsewhere.id)
    );
}

/// The update of a failure that reached the workflow.
#[track_caller]
fn failed(outcome: StepFailureOutcome) -> DagJobFailedUpdate {
    match outcome {
        StepFailureOutcome::Failed(update) => update,
        other => panic!("expected the workflow to take the failure, got {other:?}"),
    }
}

fn two_step_pipeline(name: &str) -> DagPipelineDefinition {
    noop_pipeline(name, &[("A", &[]), ("B", &["A"])])
}

/// `noop` steps wired as given: `(id, dependencies)`.
fn noop_pipeline(name: &str, steps: &[(&str, &[&str])]) -> DagPipelineDefinition {
    DagPipelineDefinition::new(
        name,
        steps
            .iter()
            .map(|(id, depends_on)| {
                DagStep::with_dependencies(
                    *id,
                    PipelineStep::inline("noop", serde_json::json!({})),
                    depends_on.iter().map(|dep| dep.to_string()).collect(),
                )
            })
            .collect(),
    )
}

/// `"<step>=<status>"` for every step of a DAG, in step-id order.
async fn step_statuses(
    dag_repo: &crate::repositories::dag::SqlxDagRepository,
    dag_id: &str,
) -> Vec<String> {
    let mut statuses: Vec<String> = dag_repo
        .get_steps_by_dag(dag_id)
        .await
        .unwrap()
        .into_iter()
        .map(|step| format!("{}={}", step.step_id, step.status))
        .collect();
    statuses.sort();
    statuses
}

async fn complete(
    scheduler: &DagScheduler,
    step_execution_id: &str,
    outputs: &[&str],
) -> DagJobCompletedUpdate {
    let outputs: Vec<String> = outputs.iter().map(|output| output.to_string()).collect();
    scheduler
        .on_job_completed(step_execution_id, &outputs, None, None, None, None)
        .await
        .unwrap()
}

/// Startup recovery reconciles each crash point of a completion exactly once:
/// a jobless PENDING step gets its job with the upstream outputs as input, a
/// COMPLETED job linked only from the job side is adopted instead of
/// duplicated, and a PROCESSING step whose job completed advances with the
/// job's durable outputs and materializes its dependent. A second pass does
/// nothing.
#[tokio::test]
async fn startup_recovery_reconciles_each_interrupted_completion_once() {
    let pool = setup_test_pool().await;
    let dag_repo = Arc::new(crate::repositories::dag::SqlxDagRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let job_repo = Arc::new(crate::repositories::job::SqlxJobRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let scheduler = DagScheduler::new(
        Arc::new(JobQueue::with_repository(
            Default::default(),
            job_repo.clone(),
        )),
        dag_repo.clone(),
        job_repo.clone(),
    );
    let step_of = |steps: &[DagStepExecutionDbModel], id: &str| {
        steps
            .iter()
            .find(|step| step.step_id == id)
            .unwrap()
            .clone()
    };

    // The completion of A was persisted, but B's job was never created.
    let pending_intent = scheduler
        .create_dag_pipeline(
            two_step_pipeline("recover pending intent"),
            &["/input.flv".to_string()],
            DagRunContext {
                streamer_name: Some("Streamer".to_string()),
                session_title: Some("Title".to_string()),
                ..DagRunContext::default()
            },
        )
        .await
        .unwrap();
    let steps = scheduler
        .get_dag_steps(&pending_intent.dag_id)
        .await
        .unwrap();
    let ready = dag_repo
        .complete_step_and_check_dependents(
            &step_of(&steps, "A").id,
            &["/a.mp4".to_string(), "/shared.xml".to_string()],
        )
        .await
        .unwrap()
        .ready_steps;
    assert_eq!(ready.len(), 1);
    let pending = dag_repo.get_step(&ready[0].step.id).await.unwrap();
    assert_eq!(pending.get_status(), Some(DagStepStatus::Pending));
    assert!(pending.job_id.is_none());

    // B's job was created and completed, but the step never learned of it.
    let reverse_definition = two_step_pipeline("recover reverse link");
    let reverse_link = scheduler
        .create_dag_pipeline(
            reverse_definition.clone(),
            &["/input.flv".to_string()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let steps = scheduler.get_dag_steps(&reverse_link.dag_id).await.unwrap();
    let reverse_b = step_of(&steps, "B");
    dag_repo
        .complete_step_and_check_dependents(&step_of(&steps, "A").id, &["/a.mp4".to_string()])
        .await
        .unwrap();
    let (mut orphan, _) = DagScheduler::build_step_job(
        &reverse_link.dag_id,
        &reverse_b.id,
        reverse_definition.get_step("B").unwrap(),
        vec!["/a.mp4".to_string()],
        &DagRunContext::default(),
    )
    .unwrap();
    orphan.status = JobStatus::Completed.as_str().to_string();
    orphan.set_outputs(&["/b.mp4".to_string()]);
    orphan.completed_at = Some(srec_sqlite::time::now_ms());
    job_repo.create_job(&orphan).await.unwrap();

    // A's job completed, but its step is still PROCESSING.
    let completed_job = scheduler
        .create_dag_pipeline(
            two_step_pipeline("recover completed job"),
            &["/input.flv".to_string()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    sqlx::query("UPDATE job SET status = 'COMPLETED', outputs = ?, completed_at = ? WHERE id = ?")
        .bind(r#"["/durable.mp4"]"#)
        .bind(srec_sqlite::time::now_ms())
        .bind(&completed_job.root_job_ids[0])
        .execute(&pool)
        .await
        .unwrap();

    // One job each for the pending intent and the completed job's dependent.
    assert_eq!(scheduler.recover_dag_jobs().await.unwrap(), 2);
    assert_eq!(scheduler.recover_dag_jobs().await.unwrap(), 0);
    for created in [&pending_intent, &reverse_link, &completed_job] {
        assert_eq!(
            job_repo
                .get_jobs_by_pipeline(&created.dag_id)
                .await
                .unwrap()
                .len(),
            2,
            "{}",
            created.dag_id
        );
    }

    let recovered = dag_repo.get_step(&pending.id).await.unwrap();
    assert_eq!(recovered.get_status(), Some(DagStepStatus::Processing));
    let recovered_job = job_repo
        .get_job(recovered.job_id.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Vec<String>>(recovered_job.input.as_deref().unwrap()).unwrap(),
        vec!["/a.mp4".to_string(), "/shared.xml".to_string()]
    );
    let state: serde_json::Value = serde_json::from_str(&recovered_job.state).unwrap();
    assert_eq!(
        state.get("streamer_name").and_then(|value| value.as_str()),
        Some("Streamer")
    );

    assert_eq!(
        dag_repo.get_step(&reverse_b.id).await.unwrap().get_status(),
        Some(DagStepStatus::Completed)
    );

    let steps = scheduler
        .get_dag_steps(&completed_job.dag_id)
        .await
        .unwrap();
    let step_a = step_of(&steps, "A");
    let step_b = step_of(&steps, "B");
    assert_eq!(step_a.get_status(), Some(DagStepStatus::Completed));
    assert_eq!(step_a.get_outputs(), vec!["/durable.mp4".to_string()]);
    assert_eq!(step_b.get_status(), Some(DagStepStatus::Processing));
    assert!(step_b.job_id.is_some());
    let dag = dag_repo.get_dag(&completed_job.dag_id).await.unwrap();
    assert_eq!(dag.completed_steps, 1);
    assert_eq!(dag.failed_steps, 0);
}

#[tokio::test]
async fn late_failure_cannot_flip_completed_step_or_dag() {
    let pool = setup_test_pool().await;
    let dag_repo = Arc::new(crate::repositories::dag::SqlxDagRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let job_repo = Arc::new(crate::repositories::job::SqlxJobRepository::new(
        pool.clone(),
        pool,
    ));
    let scheduler = DagScheduler::new(
        Arc::new(JobQueue::with_repository(
            Default::default(),
            job_repo.clone(),
        )),
        dag_repo.clone(),
        job_repo,
    );
    let created = scheduler
        .create_dag_pipeline(
            DagPipelineDefinition::new(
                "terminal failure guard",
                vec![DagStep::new("A", PipelineStep::preset("noop"))],
            ),
            &["/input.flv".to_string()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let step = scheduler
        .get_dag_steps(&created.dag_id)
        .await
        .unwrap()
        .remove(0);
    scheduler
        .on_job_completed(
            &step.id,
            &["/output.mp4".to_string()],
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap();

    let outcome = scheduler
        .on_job_failed(&step.id, "late failure")
        .await
        .unwrap();
    assert!(matches!(outcome, StepFailureOutcome::Ignored));
    assert_eq!(
        dag_repo.get_step(&step.id).await.unwrap().get_status(),
        Some(DagStepStatus::Completed)
    );
    let dag = dag_repo.get_dag(&created.dag_id).await.unwrap();
    assert_eq!(dag.get_status(), Some(DagExecutionStatus::Completed));
    assert_eq!(dag.completed_steps, 1);
    assert_eq!(dag.failed_steps, 0);
}

/// A→{B,C}→D where B fails while C runs. Only D, which depends on B, is
/// cancelled; C keeps its job and finishes; the DAG stays PROCESSING with
/// the error recorded until C settles, and then fails exactly once.
#[tokio::test]
async fn failed_step_cancels_only_its_dependents_and_the_dag_settles_after_siblings() {
    let pool = setup_test_pool().await;
    let dag_repo = Arc::new(crate::repositories::dag::SqlxDagRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let job_repo = Arc::new(crate::repositories::job::SqlxJobRepository::new(
        pool.clone(),
        pool,
    ));
    let scheduler = DagScheduler::new(
        Arc::new(JobQueue::with_repository(
            Default::default(),
            job_repo.clone(),
        )),
        dag_repo.clone(),
        job_repo.clone(),
    );
    let created = scheduler
        .create_dag_pipeline(
            noop_pipeline(
                "diamond",
                &[("A", &[]), ("B", &["A"]), ("C", &["A"]), ("D", &["B", "C"])],
            ),
            &["/input.flv".to_string()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let steps = scheduler.get_dag_steps(&created.dag_id).await.unwrap();
    let step_id = |id: &str| {
        steps
            .iter()
            .find(|step| step.step_id == id)
            .unwrap()
            .id
            .clone()
    };

    let update = complete(&scheduler, &step_id("A"), &["/a.mp4"]).await;
    assert_eq!(update.new_job_ids.len(), 2, "B and C fan out");
    assert!(update.completion.is_none());
    assert_eq!(
        scheduler.recover_dag_jobs().await.unwrap(),
        0,
        "D waits on running steps and is not a recovery candidate"
    );

    let update = failed(
        scheduler
            .on_job_failed(&step_id("B"), "boom")
            .await
            .unwrap(),
    );
    assert_eq!(update.cancelled_count, 0, "D had no job to cancel");
    assert!(update.completion.is_none(), "C is still running");
    let dag = dag_repo.get_dag(&created.dag_id).await.unwrap();
    assert_eq!(dag.get_status(), Some(DagExecutionStatus::Processing));
    assert_eq!(dag.error.as_deref(), Some("Step 'B' failed: boom"));
    assert_eq!(dag.failed_steps, 1);
    assert!(dag.completed_at.is_none());
    assert_eq!(
        step_statuses(&dag_repo, &created.dag_id).await,
        ["A=COMPLETED", "B=FAILED", "C=PROCESSING", "D=CANCELLED"]
    );
    let step_c = dag_repo.get_step(&step_id("C")).await.unwrap();
    let job_c = job_repo
        .get_job(step_c.job_id.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(
        job_c.status, "PENDING",
        "the independent branch keeps its job"
    );

    // A late completion for the cancelled dependent changes nothing.
    let update = complete(&scheduler, &step_id("D"), &["/late.mp4"]).await;
    assert!(update.new_job_ids.is_empty());
    assert!(update.completion.is_none());
    let step_d = dag_repo.get_step(&step_id("D")).await.unwrap();
    assert_eq!(step_d.get_status(), Some(DagStepStatus::Cancelled));
    assert!(step_d.get_outputs().is_empty());
    assert_eq!(
        dag_repo
            .get_dag(&created.dag_id)
            .await
            .unwrap()
            .completed_steps,
        1
    );

    // The last active step finalizes the DAG; the cancelled dependent is
    // not materialized.
    let update = complete(&scheduler, &step_id("C"), &["/c.mp4"]).await;
    assert!(update.new_job_ids.is_empty());
    let completion = update.completion.expect("C settles the DAG");
    assert!(!completion.succeeded);
    let dag = dag_repo.get_dag(&created.dag_id).await.unwrap();
    assert_eq!(dag.get_status(), Some(DagExecutionStatus::Failed));
    assert!(dag.completed_at.is_some());
    assert_eq!(dag.completed_steps, 2);
    assert_eq!(dag.failed_steps, 1);
    assert_eq!(dag.error.as_deref(), Some("Step 'B' failed: boom"));
    assert_eq!(
        step_statuses(&dag_repo, &created.dag_id).await,
        ["A=COMPLETED", "B=FAILED", "C=COMPLETED", "D=CANCELLED"]
    );
    assert_eq!(
        job_repo
            .get_jobs_by_pipeline(&created.dag_id)
            .await
            .unwrap()
            .len(),
        3,
        "D never got a job"
    );
}

/// A→B→C where the root fails: nothing else is active, so B and C are
/// cancelled and the DAG fails in the same call. A repeated failure report
/// for the settled step is ignored.
#[tokio::test]
async fn plan_step_retry_follows_the_step_policy_and_stops_when_spent() {
    use srec_sqlite::models::StepRetryPolicy;

    let pool = setup_test_pool().await;
    let dag_repo = Arc::new(crate::repositories::dag::SqlxDagRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let job_repo = Arc::new(crate::repositories::job::SqlxJobRepository::new(
        pool.clone(),
        pool,
    ));
    let scheduler = DagScheduler::new(
        Arc::new(JobQueue::with_repository(
            Default::default(),
            job_repo.clone(),
        )),
        dag_repo.clone(),
        job_repo.clone(),
    );
    let created = scheduler
        .create_dag_pipeline(
            DagPipelineDefinition::new(
                "retry policy",
                vec![
                    DagStep::new("A", PipelineStep::inline("noop", serde_json::json!({})))
                        .with_retry(StepRetryPolicy {
                            max_attempts: 3,
                            backoff_secs: 10,
                        })
                        .with_timeout_secs(600),
                    DagStep::new("B", PipelineStep::inline("noop", serde_json::json!({}))),
                ],
            ),
            &["/input.flv".to_string()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let steps = scheduler.get_dag_steps(&created.dag_id).await.unwrap();
    let step_id = |id: &str| {
        steps
            .iter()
            .find(|step| step.step_id == id)
            .unwrap()
            .id
            .clone()
    };
    let job_of = |id: &str| {
        steps
            .iter()
            .find(|step| step.step_id == id)
            .unwrap()
            .job_id
            .clone()
            .unwrap()
    };

    let before = Timestamp::now();
    let first = scheduler
        .plan_step_retry(&step_id("A"), 0)
        .await
        .unwrap()
        .expect("first retry");
    assert_eq!((first.next_attempt, first.max_attempts), (2, 3));
    let wait = first.retry_after.duration_since(before);
    assert!(
        wait >= jiff::SignedDuration::from_secs(10) && wait < jiff::SignedDuration::from_secs(12),
        "{wait}"
    );
    let second = scheduler
        .plan_step_retry(&step_id("A"), 1)
        .await
        .unwrap()
        .expect("second retry");
    assert_eq!(second.next_attempt, 3);
    assert!(second.retry_after.duration_since(before) >= jiff::SignedDuration::from_secs(20));
    assert!(
        scheduler
            .plan_step_retry(&step_id("A"), 2)
            .await
            .unwrap()
            .is_none(),
        "budget spent"
    );
    assert!(
        scheduler
            .plan_step_retry(&step_id("B"), 0)
            .await
            .unwrap()
            .is_none(),
        "no policy"
    );
    assert_eq!(
        scheduler
            .step_retry_state(&step_id("A"), &job_of("A"))
            .await
            .unwrap(),
        StepRetryState {
            max_attempts: Some(3),
            awaits_job: true
        }
    );
    assert_eq!(
        scheduler
            .step_retry_state(&step_id("B"), &job_of("B"))
            .await
            .unwrap()
            .max_attempts,
        None
    );

    let job_a = job_repo.get_job(&job_of("A")).await.unwrap();
    assert_eq!(
        crate::job_queue::parse_job_state(&job_a.state).timeout_secs,
        Some(600)
    );
    let job_b = job_repo.get_job(&job_of("B")).await.unwrap();
    assert_eq!(
        crate::job_queue::parse_job_state(&job_b.state).timeout_secs,
        None
    );

    assert!(
        scheduler
            .step_awaits_job(&step_id("A"), &job_of("A"))
            .await
            .unwrap()
    );
    assert!(
        !scheduler
            .step_awaits_job(&step_id("A"), "another-job")
            .await
            .unwrap()
    );
    assert!(
        !scheduler
            .step_awaits_job("missing-step", &job_of("A"))
            .await
            .unwrap()
    );

    // A step that failed for good plans nothing and awaits nothing.
    scheduler
        .on_job_failed(&step_id("A"), "boom")
        .await
        .unwrap();
    assert!(
        scheduler
            .plan_step_retry(&step_id("A"), 0)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !scheduler
            .step_awaits_job(&step_id("A"), &job_of("A"))
            .await
            .unwrap()
    );
}

/// The worker's failure entry point. A retryable failure with budget left
/// is recorded on the job row together with its retry time and leaves the
/// step PROCESSING; once the budget is spent it reaches the workflow. A
/// kind that cannot succeed again and a job row that could not be written
/// fail the step instead; a report for a settled step is ignored.
#[tokio::test]
async fn job_attempt_failure_is_retried_or_applied_by_kind_budget_and_persistence() {
    use crate::repositories::JobRepository as _;
    use srec_sqlite::models::StepRetryPolicy;

    let pool = setup_test_pool().await;
    let dag_repo = Arc::new(crate::repositories::dag::SqlxDagRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let job_repo = Arc::new(crate::repositories::job::SqlxJobRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let queue = Arc::new(JobQueue::with_repository(
        Default::default(),
        job_repo.clone(),
    ));
    let scheduler = DagScheduler::new(queue.clone(), dag_repo.clone(), job_repo.clone());
    let retrying = |id: &str| {
        DagStep::new(id, PipelineStep::inline("noop", serde_json::json!({}))).with_retry(
            StepRetryPolicy {
                max_attempts: 2,
                backoff_secs: 30,
            },
        )
    };
    let created = scheduler
        .create_dag_pipeline(
            DagPipelineDefinition::new(
                "attempt failures",
                vec![
                    retrying("A"),
                    retrying("B"),
                    retrying("E"),
                    retrying("F"),
                    DagStep::with_dependencies(
                        "D",
                        PipelineStep::inline("noop", serde_json::json!({})),
                        vec!["A".to_string()],
                    ),
                ],
            ),
            &["/input.flv".to_string()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let steps = scheduler.get_dag_steps(&created.dag_id).await.unwrap();
    let step_id = |id: &str| {
        steps
            .iter()
            .find(|step| step.step_id == id)
            .unwrap()
            .id
            .clone()
    };
    let job_of = |id: &str| {
        steps
            .iter()
            .find(|step| step.step_id == id)
            .unwrap()
            .job_id
            .clone()
            .unwrap()
    };
    let mut claims = HashMap::new();
    while let Some((job, claim)) = queue.dequeue(None).await.unwrap() {
        claims.insert(job.id, claim);
    }
    let record = |job_id: String, claim: AttemptToken| {
        let queue = queue.clone();
        let job_repo = job_repo.clone();
        move |planned: Option<PlannedRetry>| async move {
            let retry_after = planned.map(|planned| planned.retry_after);
            let recorded = queue
                .fail_attempt_with_step_info(
                    &job_id,
                    &claim,
                    "boom",
                    retry_after,
                    Some("noop"),
                    &[],
                    None,
                    || {},
                )
                .await;
            // The failure write itself carries the planned retry, so a
            // reader or a restart right after it never sees one without
            // the other.
            if matches!(recorded, Ok(JobFailureOutcome::Transitioned)) {
                assert_eq!(
                    job_repo.get_job(&job_id).await.unwrap().retry_after,
                    retry_after.map(|retry_after| retry_after.as_millisecond())
                );
            }
            recorded
        }
    };
    fn attempt(job_id: &str, retry_count: i32, kind: StepFailureKind) -> FailedStepAttempt<'_> {
        FailedStepAttempt {
            job_id,
            retry_count,
            error: "boom",
            kind,
        }
    }

    // A: budget left, so the attempt is recorded and a retry scheduled.
    let job_a = job_of("A");
    let outcome = scheduler
        .on_job_attempt_failed(
            &step_id("A"),
            attempt(&job_a, 0, StepFailureKind::ProcessorError),
            record(job_a.clone(), claims[&job_a].clone()),
        )
        .await
        .unwrap();
    let StepFailureOutcome::Retried(planned) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!((planned.next_attempt, planned.max_attempts), (2, 2));
    let row = job_repo.get_job(&job_a).await.unwrap();
    assert_eq!(row.status, JobStatus::Failed.as_str());
    assert_eq!(row.retry_after, Some(planned.retry_after.as_millisecond()));
    assert_eq!(
        step_statuses(&dag_repo, &created.dag_id).await,
        [
            "A=PROCESSING",
            "B=PROCESSING",
            "D=BLOCKED",
            "E=PROCESSING",
            "F=PROCESSING"
        ]
    );
    assert!(
        dag_repo
            .get_dag(&created.dag_id)
            .await
            .unwrap()
            .error
            .is_none()
    );

    // The sweeper re-queues A; its next failure spends the budget and
    // reaches the workflow: D is cancelled while the siblings keep running.
    queue.retry_job(&job_a).await.unwrap();
    let (_, retried_claim) = queue.dequeue(None).await.unwrap().unwrap();
    let outcome = scheduler
        .on_job_attempt_failed(
            &step_id("A"),
            attempt(&job_a, 1, StepFailureKind::ProcessorError),
            record(job_a.clone(), retried_claim),
        )
        .await
        .unwrap();
    let StepFailureOutcome::Failed(update) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(update.cancelled_count, 0, "D had no job");
    assert!(update.completion.is_none(), "siblings still run");
    let row = job_repo.get_job(&job_a).await.unwrap();
    assert!(row.retry_after.is_none());
    let dag = dag_repo.get_dag(&created.dag_id).await.unwrap();
    assert_eq!(dag.get_status(), Some(DagExecutionStatus::Processing));
    assert_eq!(dag.error.as_deref(), Some("Step 'A' failed: boom"));

    // B: the kind rules out another attempt, budget or not.
    let job_b = job_of("B");
    let outcome = scheduler
        .on_job_attempt_failed(
            &step_id("B"),
            attempt(&job_b, 0, StepFailureKind::NonRetryable),
            record(job_b.clone(), claims[&job_b].clone()),
        )
        .await
        .unwrap();
    assert!(
        matches!(outcome, StepFailureOutcome::Failed(_)),
        "{outcome:?}"
    );
    let row = job_repo.get_job(&job_b).await.unwrap();
    assert!(row.retry_after.is_none());
    // A repeated report for the settled step changes nothing.
    let outcome = scheduler
        .on_job_attempt_failed(
            &step_id("B"),
            attempt(&job_b, 0, StepFailureKind::ProcessorError),
            record(job_b.clone(), claims[&job_b].clone()),
        )
        .await
        .unwrap();
    assert!(
        matches!(outcome, StepFailureOutcome::Ignored),
        "{outcome:?}"
    );

    // E: an unrecorded failure cannot settle the step. Its owner can retry persistence.
    let job_e = job_of("E");
    let error = scheduler
        .on_job_attempt_failed(
            &step_id("E"),
            attempt(&job_e, 0, StepFailureKind::ProcessorError),
            |_planned| async { Err(Error::database("disk full")) },
        )
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Core(CoreError::Database(_))));
    assert_eq!(
        dag_repo.get_step(&step_id("E")).await.unwrap().get_status(),
        Some(DagStepStatus::Processing)
    );
    assert_eq!(
        job_repo.get_job(&job_e).await.unwrap().get_status(),
        Some(JobStatus::Processing)
    );
    let outcome = scheduler
        .on_job_attempt_failed(
            &step_id("E"),
            attempt(&job_e, 0, StepFailureKind::ExecutionStart),
            record(job_e.clone(), claims[&job_e].clone()),
        )
        .await
        .unwrap();
    assert!(matches!(outcome, StepFailureOutcome::Failed(_)));

    // F: the processor never ran; the last active step settles the DAG.
    let job_f = job_of("F");
    let outcome = scheduler
        .on_job_attempt_failed(
            &step_id("F"),
            attempt(&job_f, 0, StepFailureKind::ExecutionStart),
            record(job_f.clone(), claims[&job_f].clone()),
        )
        .await
        .unwrap();
    let StepFailureOutcome::Failed(update) = outcome else {
        panic!("{outcome:?}");
    };
    let completion = update.completion.expect("no step is left active");
    assert!(!completion.succeeded);
    assert_eq!(
        step_statuses(&dag_repo, &created.dag_id).await,
        [
            "A=FAILED",
            "B=FAILED",
            "D=CANCELLED",
            "E=FAILED",
            "F=FAILED"
        ]
    );
    let dag = dag_repo.get_dag(&created.dag_id).await.unwrap();
    assert_eq!(dag.get_status(), Some(DagExecutionStatus::Failed));
    assert_eq!(dag.error.as_deref(), Some("Step 'A' failed: boom"));
    assert_eq!(dag.failed_steps, 4);
}

#[tokio::test]
async fn recovery_settles_active_jobs_of_terminal_workflows_before_claiming() {
    use crate::repositories::{SqlxDagRepository, SqlxJobRepository};

    for initial_job_status in ["PENDING", "PROCESSING"] {
        for (dag_status, step_status, expected) in [
            ("FAILED", "FAILED", JobStatus::Failed),
            ("FAILED", "PROCESSING", JobStatus::Failed),
            ("CANCELLED", "CANCELLED", JobStatus::Cancelled),
            ("COMPLETED", "COMPLETED", JobStatus::Cancelled),
            ("PROCESSING", "FAILED", JobStatus::Failed),
            ("PROCESSING", "CANCELLED", JobStatus::Cancelled),
        ] {
            let pool = setup_test_pool().await;
            let jobs = Arc::new(SqlxJobRepository::new(pool.clone(), pool.clone()));
            let dags = Arc::new(SqlxDagRepository::new(pool.clone(), pool.clone()));
            let queue = Arc::new(JobQueue::with_repository(Default::default(), jobs.clone()));
            let scheduler = DagScheduler::new(queue.clone(), dags.clone(), jobs.clone());
            let created = scheduler
                .create_dag_pipeline(
                    DagPipelineDefinition::new(
                        "stale active job",
                        vec![DagStep::new(
                            "A",
                            PipelineStep::inline("remux", serde_json::json!({})),
                        )],
                    ),
                    &["input.flv".into()],
                    DagRunContext::default(),
                )
                .await
                .unwrap();
            let (job, _) = queue.dequeue(None).await.unwrap().unwrap();
            let step_id = job.dag_step_execution_id.as_deref().unwrap();
            // Model rows left by the old failure path or an interrupted cancellation.
            sqlx::query("UPDATE job SET status = ? WHERE id = ?")
                .bind(initial_job_status)
                .bind(&job.id)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("UPDATE dag_step_execution SET status = ? WHERE id = ?")
                .bind(step_status)
                .bind(step_id)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("UPDATE dag_execution SET status = ? WHERE id = ?")
                .bind(dag_status)
                .bind(&created.dag_id)
                .execute(&pool)
                .await
                .unwrap();
            assert!(jobs.claim_next_pending_job(None).await.unwrap().is_none());
            assert!(
                jobs.claim_next_pending_job(Some(&["remux".to_owned()]))
                    .await
                    .unwrap()
                    .is_none()
            );
            scheduler.recover_dag_jobs().await.unwrap();
            assert_eq!(queue.recover_jobs().await.unwrap(), 0);
            let stored = jobs.get_job(&job.id).await.unwrap();
            assert_eq!(stored.get_status(), Some(expected));
            assert!(stored.completed_at.is_some());
            assert!(stored.retry_after.is_none());
            assert_eq!(queue.depth(), 0);
            assert!(queue.attempt_token(&job.id).is_none());
            assert!(queue.dequeue(None).await.unwrap().is_none());
            assert_eq!(
                queue.recover_jobs().await.unwrap(),
                0,
                "recovery is idempotent"
            );
            if dag_status == "FAILED" && step_status == "FAILED" {
                // Repair also makes an explicit workflow retry possible again.
                scheduler.retry_dag(&created.dag_id, || {}).await.unwrap();
                assert_eq!(queue.dequeue(None).await.unwrap().unwrap().0.id, job.id);
            }
            queue.stop_progress_aggregator().await;
        }
    }
}

#[tokio::test]
async fn cancelled_attempt_does_not_schedule_retry_or_apply_step_failure() {
    use crate::repositories::{SqlxDagRepository, SqlxJobRepository};
    use srec_sqlite::models::StepRetryPolicy;
    use srec_sqlite::test_support::SqlTrace;

    let pool = setup_test_pool().await;
    let dags = Arc::new(SqlxDagRepository::new(pool.clone(), pool.clone()));
    let jobs = Arc::new(SqlxJobRepository::new(pool.clone(), pool.clone()));
    let queue = Arc::new(JobQueue::with_repository(Default::default(), jobs.clone()));
    let scheduler = DagScheduler::new(queue.clone(), dags.clone(), jobs.clone());
    let created = scheduler
        .create_dag_pipeline(
            DagPipelineDefinition::new(
                "cancel race",
                vec![
                    DagStep::new("A", PipelineStep::inline("noop", serde_json::json!({})))
                        .with_retry(StepRetryPolicy {
                            max_attempts: 2,
                            backoff_secs: 1,
                        }),
                ],
            ),
            &["input.flv".into()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let (job, claim) = queue.dequeue(None).await.unwrap().unwrap();
    let trace = std::sync::Mutex::new(None);
    let outcome = scheduler
        .on_job_attempt_failed(
            job.dag_step_execution_id.as_deref().unwrap(),
            FailedStepAttempt {
                job_id: &job.id,
                retry_count: 0,
                error: "late failure",
                kind: StepFailureKind::ProcessorError,
            },
            |planned| {
                let scheduler = &scheduler;
                let queue = &queue;
                let pool = &pool;
                let trace = &trace;
                let job_id = &job.id;
                let claim = &claim;
                let dag_id = &created.dag_id;
                async move {
                    // Cancellation wins after retry planning but before the failure is recorded.
                    scheduler.cancel_dag(dag_id).await.unwrap();
                    let observer = SqlTrace::install(pool).await;
                    *trace.lock().unwrap() = Some(observer);
                    queue
                        .fail_attempt_with_step_info(
                            job_id,
                            claim,
                            "late failure",
                            planned.map(|planned| planned.retry_after),
                            Some("noop"),
                            &[],
                            None,
                            || {},
                        )
                        .await
                }
            },
        )
        .await
        .unwrap();
    assert!(matches!(outcome, StepFailureOutcome::Ignored));
    let statements = trace.lock().unwrap().take().unwrap().statements();
    assert!(
        !statements
            .iter()
            .any(|sql| sql.contains("UPDATE dag_step_execution")),
        "{statements:?}"
    );
    let stored = jobs.get_job(&job.id).await.unwrap();
    assert_eq!(stored.get_status(), Some(JobStatus::Cancelled));
    assert!(stored.retry_after.is_none());
    assert_eq!(
        dags.get_dag(&created.dag_id).await.unwrap().get_status(),
        Some(DagExecutionStatus::Cancelled)
    );
    assert_eq!(queue.depth(), 0);
    assert!(queue.attempt_token(&job.id).is_none());
    queue.stop_progress_aggregator().await;
}

#[tokio::test]
async fn failed_attempt_observability_errors_preserve_retry_and_cleanup() {
    use crate::repositories::JobRepository as _;
    use srec_sqlite::models::StepRetryPolicy;

    for fault in [
        "CREATE TRIGGER fail_observability BEFORE INSERT ON job_execution_logs
         BEGIN SELECT RAISE(ABORT, 'log write failed'); END",
        "CREATE TRIGGER fail_observability BEFORE UPDATE OF execution_info ON job
         BEGIN SELECT RAISE(ABORT, 'summary write failed'); END",
    ] {
        let pool = setup_test_pool().await;
        let dag_repo = Arc::new(crate::repositories::dag::SqlxDagRepository::new(
            pool.clone(),
            pool.clone(),
        ));
        let job_repo = Arc::new(crate::repositories::job::SqlxJobRepository::new(
            pool.clone(),
            pool.clone(),
        ));
        let queue = Arc::new(JobQueue::with_repository(
            Default::default(),
            job_repo.clone(),
        ));
        let scheduler = DagScheduler::new(queue.clone(), dag_repo.clone(), job_repo.clone());
        let created = scheduler
            .create_dag_pipeline(
                DagPipelineDefinition::new(
                    "retry despite observability failure",
                    vec![
                        DagStep::new(
                            "upload",
                            PipelineStep::inline("rclone", serde_json::json!({})),
                        )
                        .with_retry(StepRetryPolicy {
                            max_attempts: 2,
                            backoff_secs: 30,
                        }),
                    ],
                ),
                &["/input.flv".to_string()],
                DagRunContext::default(),
            )
            .await
            .unwrap();
        let (job, claim) = queue.dequeue(None).await.unwrap().unwrap();
        assert_eq!(queue.depth(), 1);
        assert!(queue.attempt_token(&job.id).is_some());
        sqlx::query(fault).execute(&pool).await.unwrap();

        let outcome = scheduler
            .on_job_attempt_failed(
                job.dag_step_execution_id.as_deref().unwrap(),
                FailedStepAttempt {
                    job_id: &job.id,
                    retry_count: 0,
                    error: "upload failed",
                    kind: StepFailureKind::ProcessorError,
                },
                |planned| {
                    let queue = &queue;
                    let job_id = &job.id;
                    let claim = &claim;
                    async move {
                        queue
                            .fail_attempt_with_step_info(
                                job_id,
                                claim,
                                "upload failed",
                                planned.map(|planned| planned.retry_after),
                                Some("rclone"),
                                &[],
                                None,
                                || {},
                            )
                            .await
                    }
                },
            )
            .await
            .unwrap();
        let StepFailureOutcome::Retried(planned) = outcome else {
            panic!("observability failure suppressed retry: {outcome:?}");
        };
        let stored = job_repo.get_job(&job.id).await.unwrap();
        assert_eq!(stored.get_status(), Some(JobStatus::Failed));
        assert_eq!(
            stored.retry_after,
            Some(planned.retry_after.as_millisecond())
        );
        assert_eq!(queue.depth(), 0);
        assert!(queue.attempt_token(&job.id).is_none());
        assert_eq!(
            step_statuses(&dag_repo, &created.dag_id).await,
            ["upload=PROCESSING"]
        );
        assert_eq!(
            dag_repo
                .get_dag(&created.dag_id)
                .await
                .unwrap()
                .get_status(),
            Some(DagExecutionStatus::Processing)
        );
        queue.stop_progress_aggregator().await;
    }
}

/// The worker's completion entry point fails a workflow it cannot advance
/// from the result, so the DAG settles and the worker still receives a
/// completion to forward.
#[tokio::test]
async fn job_attempt_completion_fails_the_dag_it_cannot_advance() {
    let pool = setup_test_pool().await;
    let dag_repo = Arc::new(crate::repositories::dag::SqlxDagRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let job_repo = Arc::new(crate::repositories::job::SqlxJobRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let scheduler = DagScheduler::new(
        Arc::new(JobQueue::with_repository(
            Default::default(),
            job_repo.clone(),
        )),
        dag_repo.clone(),
        job_repo.clone(),
    );
    let created = scheduler
        .create_dag_pipeline(
            two_step_pipeline("unreadable definition"),
            &["/input.flv".to_string()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let steps = scheduler.get_dag_steps(&created.dag_id).await.unwrap();
    let step_a = steps.iter().find(|step| step.step_id == "A").unwrap();
    // Fan-out to B needs the definition; make it unreadable.
    sqlx::query("UPDATE dag_execution SET dag_definition = '{' WHERE id = ?")
        .bind(&created.dag_id)
        .execute(&pool)
        .await
        .unwrap();

    let update = scheduler
        .on_job_attempt_completed(&step_a.id, &["/a.mp4".to_string()], None, None, None, None)
        .await
        .unwrap();
    assert!(update.new_job_ids.is_empty());
    let completion = update.completion.expect("the failure settles the DAG");
    assert!(!completion.succeeded);
    assert_eq!(completion.dag_id, created.dag_id);
    let dag = dag_repo.get_dag(&created.dag_id).await.unwrap();
    assert_eq!(dag.get_status(), Some(DagExecutionStatus::Failed));
    assert!(
        dag.error
            .as_deref()
            .unwrap()
            .starts_with("DAG scheduler error: "),
        "{:?}",
        dag.error
    );
    assert_eq!(
        step_statuses(&dag_repo, &created.dag_id).await,
        ["A=COMPLETED", "B=CANCELLED"],
        "the step's own completion stands; the dependent it could not reach is cancelled"
    );
}

/// `retry_dag` runs `after_reset` once the rows are reset and before any
/// job is restarted; a rejected retry never runs it and leaves the rows
/// alone; a retry that breaks down after the reset has run it, re-fails
/// the DAG and hands back that failure's completion.
#[tokio::test]
async fn retry_dag_runs_the_reset_hook_between_reset_and_restart() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let pool = setup_test_pool().await;
    let dag_repo = Arc::new(crate::repositories::dag::SqlxDagRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let job_repo = Arc::new(crate::repositories::job::SqlxJobRepository::new(
        pool.clone(),
        pool.clone(),
    ));
    let queue = Arc::new(JobQueue::with_repository(
        Default::default(),
        job_repo.clone(),
    ));
    let scheduler = DagScheduler::new(queue.clone(), dag_repo.clone(), job_repo.clone());
    let failed_chain = |name: &str| {
        let scheduler = &scheduler;
        let job_repo = &job_repo;
        let name = name.to_string();
        async move {
            let created = scheduler
                .create_dag_pipeline(
                    noop_pipeline(&name, &[("A", &[]), ("B", &["A"])]),
                    &["/input.flv".to_string()],
                    DagRunContext::default(),
                )
                .await
                .unwrap();
            let root = scheduler
                .get_dag_steps(&created.dag_id)
                .await
                .unwrap()
                .into_iter()
                .find(|step| step.step_id == "A")
                .unwrap();
            crate::repositories::JobRepository::mark_job_failed(
                job_repo.as_ref(),
                &created.root_job_ids[0],
                "boom",
                None,
            )
            .await
            .unwrap();
            // Nothing else is active, so the failure settles the DAG in the same call.
            let update = failed(scheduler.on_job_failed(&root.id, "boom").await.unwrap());
            assert!(
                update
                    .completion
                    .is_some_and(|completion| !completion.succeeded)
            );
            created
        }
    };

    // Rejected before any row changes: the DAG is still running.
    let running = scheduler
        .create_dag_pipeline(
            noop_pipeline("running", &[("A", &[])]),
            &["/input.flv".to_string()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let hook_calls = AtomicUsize::new(0);
    let error = scheduler
        .retry_dag(&running.dag_id, || {
            hook_calls.fetch_add(1, Ordering::SeqCst);
        })
        .await
        .unwrap_err();
    assert!(
        matches!(&error, DagRetryError::Rejected(Error::Core(CoreError::Validation(message))) if message.contains("not in FAILED or CANCELLED")),
        "{error:?}"
    );
    assert_eq!(hook_calls.load(Ordering::SeqCst), 0);

    // Retried: the hook sees the reset rows before the restart re-queues A.
    let created = failed_chain("retried").await;
    let depth_before = queue.depth();
    let depth_at_hook = AtomicUsize::new(usize::MAX);
    let update = scheduler
        .retry_dag(&created.dag_id, || {
            hook_calls.fetch_add(1, Ordering::SeqCst);
            depth_at_hook.store(queue.depth(), Ordering::SeqCst);
        })
        .await
        .unwrap();
    assert_eq!(hook_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        depth_at_hook.load(Ordering::SeqCst),
        depth_before,
        "nothing re-queued yet"
    );
    assert_eq!(
        queue.depth(),
        depth_before + 1,
        "A was re-queued after the hook"
    );
    assert_eq!(
        (
            update.retryable_steps,
            update.retried_steps,
            update.reconciled_steps
        ),
        (2, 2, 0)
    );
    assert_eq!(update.job_ids, vec![created.root_job_ids[0].clone()]);
    assert_eq!(update.restarted_jobs.len(), 1);
    assert_eq!(update.restarted_jobs[0].id, created.root_job_ids[0]);
    assert!(update.completions.is_empty());
    assert_eq!(
        step_statuses(&dag_repo, &created.dag_id).await,
        ["A=PROCESSING", "B=BLOCKED"]
    );
    assert_eq!(
        job_repo
            .get_job(&created.root_job_ids[0])
            .await
            .unwrap()
            .status,
        JobStatus::Pending.as_str()
    );

    // Refailed: the reset took effect, then fan-out could not read the definition.
    let created = failed_chain("refailed").await;
    sqlx::query("UPDATE dag_execution SET dag_definition = '{' WHERE id = ?")
        .bind(&created.dag_id)
        .execute(&pool)
        .await
        .unwrap();
    let error = scheduler
        .retry_dag(&created.dag_id, || {
            hook_calls.fetch_add(1, Ordering::SeqCst);
        })
        .await
        .unwrap_err();
    assert_eq!(hook_calls.load(Ordering::SeqCst), 2);
    let DagRetryError::Refailed { error, completion } = error else {
        panic!("{error:?}");
    };
    assert!(error.to_string().contains("DAG definition"), "{error}");
    let completion = completion.expect("the re-failed DAG settles");
    assert!(!completion.succeeded);
    assert_eq!(completion.dag_id, created.dag_id);
    let dag = dag_repo.get_dag(&created.dag_id).await.unwrap();
    assert_eq!(dag.get_status(), Some(DagExecutionStatus::Failed));
    assert!(
        dag.error.as_deref().unwrap().starts_with("Retry failed:"),
        "{:?}",
        dag.error
    );
    assert_eq!(
        step_statuses(&dag_repo, &created.dag_id).await,
        ["A=CANCELLED", "B=CANCELLED"],
        "no step is left PROCESSING"
    );
    // Failing a DAG that is already terminal changes nothing and yields no
    // completion, so the earlier outcome is not replayed to the coordinator.
    assert!(
        scheduler
            .fail_dag(&created.dag_id, "again")
            .await
            .unwrap()
            .is_none()
    );
    let refailed = dag_repo.get_dag(&created.dag_id).await.unwrap();
    assert_eq!(refailed.get_status(), Some(DagExecutionStatus::Failed));
    assert_eq!(refailed.error, dag.error);
    assert_eq!(
        job_repo
            .get_job(&created.root_job_ids[0])
            .await
            .unwrap()
            .status,
        JobStatus::Failed.as_str(),
        "the job was never restarted"
    );
}

/// A scheduler that knows the built-in processors, over a fresh database.
async fn scheduler_with_processors() -> (
    DagScheduler,
    Arc<crate::repositories::SqlxDagRepository>,
    Arc<crate::repositories::SqlxJobRepository>,
    sqlx::SqlitePool,
) {
    use crate::repositories::{SqlxDagRepository, SqlxJobRepository};
    let pool = setup_test_pool().await;
    let dags = Arc::new(SqlxDagRepository::new(pool.clone(), pool.clone()));
    let jobs = Arc::new(SqlxJobRepository::new(pool.clone(), pool.clone()));
    let queue = Arc::new(JobQueue::with_repository(Default::default(), jobs.clone()));
    let scheduler = DagScheduler::new(queue, dags.clone(), jobs.clone())
        .with_processors(crate::manager::built_in_processors(60, None));
    (scheduler, dags, jobs, pool)
}

fn processor_step(id: &str, processor: &str, depends_on: &[&str]) -> DagStep {
    DagStep::with_dependencies(
        id,
        PipelineStep::inline(processor, serde_json::Value::Null),
        depends_on.iter().map(|&id| id.to_owned()).collect(),
    )
}

/// The step executions of a DAG by step id.
async fn steps_by_id(
    dags: &crate::repositories::SqlxDagRepository,
    dag_id: &str,
) -> HashMap<String, DagStepExecutionDbModel> {
    let steps = dags.get_steps_by_dag(dag_id).await.unwrap();
    steps
        .into_iter()
        .map(|step| (step.step_id.clone(), step))
        .collect()
}

/// A failed conversion hands on the file it was given and a failed upload
/// hands on nothing, so the delete after it removes nothing. The workflow
/// completes, still counting both failures.
#[tokio::test]
async fn optional_steps_fail_without_stopping_the_workflow() {
    let (scheduler, dags, jobs, _pool) = scheduler_with_processors().await;
    let created = scheduler
        .create_dag_pipeline(
            DagPipelineDefinition::new(
                "optional",
                vec![
                    processor_step("remux", "remux", &[]).continuing_on_failure(),
                    processor_step("upload", "rclone", &["remux"]).continuing_on_failure(),
                    processor_step("delete", "delete", &["upload"]),
                    processor_step("thumb", "thumbnail", &["remux"]),
                ],
            ),
            &["/rec/a.flv".to_owned()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let steps = steps_by_id(&dags, &created.dag_id).await;
    let remux_job = steps["remux"].job_id.as_deref().unwrap();
    assert_eq!(jobs.get_job(remux_job).await.unwrap().config, "{}");

    let outcome = scheduler
        .on_job_failed(&steps["remux"].id, "bad codec")
        .await
        .unwrap();
    let StepFailureOutcome::Continued(update) = outcome else {
        panic!("the workflow goes on, got {outcome:?}");
    };
    assert_eq!(update.new_job_ids.len(), 2);
    for job_id in &update.new_job_ids {
        assert_eq!(
            jobs.get_job(job_id).await.unwrap().input.as_deref(),
            Some(r#"["/rec/a.flv"]"#)
        );
    }

    let outcome = scheduler
        .on_job_failed(&steps["upload"].id, "remote is full")
        .await
        .unwrap();
    assert!(
        matches!(&outcome, StepFailureOutcome::Continued(update) if update.new_job_ids.is_empty()),
        "{outcome:?}"
    );
    let update = complete(&scheduler, &steps["thumb"].id, &["/rec/a.jpg"]).await;
    let completion = update.completion.unwrap();
    assert!(completion.succeeded);
    assert_eq!(completion.outputs, ["/rec/a.jpg"]);

    let dag = dags.get_dag(&created.dag_id).await.unwrap();
    assert_eq!(dag.get_status(), Some(DagExecutionStatus::Completed));
    assert_eq!((dag.completed_steps, dag.failed_steps), (2, 2));
    assert_eq!(dag.error, None);
    let steps = steps_by_id(&dags, &created.dag_id).await;
    assert!(steps["delete"].job_id.is_none(), "nothing was deleted");
}

/// Startup recovery and a retry both take a failed optional step as done: they
/// start the step after it, with the files it handed on, and not the failed
/// step itself.
#[tokio::test]
async fn recovery_and_retry_go_on_after_a_failed_optional_step() {
    let (scheduler, dags, jobs, pool) = scheduler_with_processors().await;
    let created = scheduler
        .create_dag_pipeline(
            DagPipelineDefinition::new(
                "optional",
                vec![
                    processor_step("remux", "remux", &[]).continuing_on_failure(),
                    processor_step("thumb", "thumbnail", &["remux"]),
                ],
            ),
            &["/rec/a.flv".to_owned()],
            DagRunContext::default(),
        )
        .await
        .unwrap();
    let steps = steps_by_id(&dags, &created.dag_id).await;
    let remux_job = steps["remux"].job_id.as_deref().unwrap();
    jobs.mark_job_failed(remux_job, "bad codec", None)
        .await
        .unwrap();
    scheduler
        .on_job_failed(&steps["remux"].id, "bad codec")
        .await
        .unwrap();

    // A restart between the failure and the next step's job.
    sqlx::query(
        "UPDATE dag_step_execution SET status = 'BLOCKED', job_id = NULL WHERE step_id = 'thumb'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("DELETE FROM job WHERE job_type = 'thumbnail'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(scheduler.recover_dag_jobs().await.unwrap(), 1);
    let steps = steps_by_id(&dags, &created.dag_id).await;
    let thumb_job = steps["thumb"].job_id.as_deref().unwrap();
    assert_eq!(
        jobs.get_job(thumb_job).await.unwrap().input.as_deref(),
        Some(r#"["/rec/a.flv"]"#)
    );

    jobs.mark_job_failed(thumb_job, "no frames", None)
        .await
        .unwrap();
    failed(
        scheduler
            .on_job_failed(&steps["thumb"].id, "no frames")
            .await
            .unwrap(),
    );
    let retried = scheduler.retry_dag(&created.dag_id, || {}).await.unwrap();
    assert_eq!(retried.job_ids, [thumb_job]);
    assert_eq!(
        step_statuses(&dags, &created.dag_id).await,
        ["remux=FAILED", "thumb=PROCESSING"]
    );
    let update = complete(&scheduler, &steps["thumb"].id, &["/rec/a.jpg"]).await;
    assert!(update.completion.unwrap().succeeded);
    let dag = dags.get_dag(&created.dag_id).await.unwrap();
    assert_eq!((dag.completed_steps, dag.failed_steps), (1, 1));
}

/// A completed DAG hands on its last steps' files and those of the steps set
/// to pass theirs on, unless a later step took them away. A failed one hands
/// on what its finished steps left, but only once its source is gone.
#[tokio::test]
async fn a_settled_dag_hands_on_the_files_that_are_left() {
    let (scheduler, dags, _jobs, _pool) = scheduler_with_processors().await;
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let source = path("a.flv");
    for name in ["a.flv", "a.mp4", "a.jpg"] {
        std::fs::write(path(name), name).unwrap();
    }
    let start = |remux: DagStep| {
        let definition = DagPipelineDefinition::new(
            "stage",
            vec![
                remux,
                processor_step("thumb", "thumbnail", &["remux"]),
                processor_step("tag", "metadata", &["remux"]),
                processor_step("clean", "delete", &["thumb", "tag"]),
            ],
        );
        let (scheduler, dags, source) = (&scheduler, &dags, &source);
        async move {
            let created = scheduler
                .create_dag_pipeline(
                    definition,
                    std::slice::from_ref(source),
                    DagRunContext::default(),
                )
                .await
                .unwrap();
            steps_by_id(dags, &created.dag_id).await
        }
    };

    for (gone, handed_on) in [("nothing", vec![path("a.mp4")]), ("a.mp4", Vec::new())] {
        let steps = start(processor_step("remux", "remux", &[]).passing_to_next_stage()).await;
        complete(&scheduler, &steps["remux"].id, &[&path("a.mp4")]).await;
        complete(&scheduler, &steps["thumb"].id, &[&path("a.jpg")]).await;
        complete(&scheduler, &steps["tag"].id, &[&path("a_meta.mp4")]).await;
        let _ = std::fs::remove_file(path(gone));
        let update = complete(&scheduler, &steps["clean"].id, &[]).await;
        assert_eq!(update.completion.unwrap().outputs, handed_on, "{gone} gone");
    }

    std::fs::write(path("a.mp4"), "remuxed").unwrap();
    for (gone, handed_on) in [
        ("nothing", Vec::new()),
        ("a.flv", vec![path("a.mp4"), path("a.jpg")]),
    ] {
        let steps = start(processor_step("remux", "remux", &[])).await;
        complete(&scheduler, &steps["remux"].id, &[&path("a.mp4")]).await;
        complete(&scheduler, &steps["thumb"].id, &[&path("a.jpg")]).await;
        let _ = std::fs::remove_file(path(gone));
        let update = failed(
            scheduler
                .on_job_failed(&steps["tag"].id, "disk is full")
                .await
                .unwrap(),
        );
        let completion = update.completion.unwrap();
        assert!(!completion.succeeded);
        assert_eq!(completion.outputs, handed_on, "{gone} gone");
    }

    // A last step passes on the chat file that the other one uploads and
    // deletes. A file no step takes away is still handed on once gone, so the
    // step that needs it says so.
    for name in ["a.flv", "a.xml"] {
        std::fs::write(path(name), name).unwrap();
    }
    for (gone, handed_on) in [
        ("nothing", vec![path("a.jpg"), path("a.xml")]),
        ("a.xml", vec![path("a.jpg")]),
        ("a.jpg", vec![path("a.jpg")]),
    ] {
        let created = scheduler
            .create_dag_pipeline(
                DagPipelineDefinition::new(
                    "stage",
                    vec![
                        processor_step("thumb", "thumbnail", &[]),
                        DagStep::new(
                            "upload",
                            PipelineStep::inline(
                                "rclone",
                                serde_json::json!({ "operation": "move" }),
                            ),
                        ),
                    ],
                ),
                &[path("a.flv"), path("a.xml")],
                DagRunContext::default(),
            )
            .await
            .unwrap();
        let steps = steps_by_id(&dags, &created.dag_id).await;
        complete(
            &scheduler,
            &steps["thumb"].id,
            &[&path("a.jpg"), &path("a.xml")],
        )
        .await;
        let _ = std::fs::remove_file(path(gone));
        let update = complete(&scheduler, &steps["upload"].id, &[]).await;
        assert_eq!(update.completion.unwrap().outputs, handed_on, "{gone} gone");
    }
}
