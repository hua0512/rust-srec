use std::collections::{HashMap, HashSet};

use axum::{Json, extract::State, http::StatusCode};

use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::{ApiJson, ApiPath, ApiQuery};
use crate::api::models::PaginationParams;
use crate::database::models::{Pagination, PipelineStep};
use crate::database::repositories::preset::{StepRef, users_for_step};
use crate::pipeline::DagPlacement;
use srec_core::domain::processor::Stage;

use super::{
    CreatePipelinePresetRequest, LintReportEntry, LintReportResponse, PipelinePresetFilterParams,
    PipelinePresetListResponse, PipelinePresetResponse, PresetPreviewJob, PresetPreviewResponse,
    PresetRouteState, UpdatePipelinePresetRequest, topological_sort,
};

async fn workflow_response(
    state: &PresetRouteState,
    preset: crate::database::models::PipelinePreset,
) -> ApiResult<PipelinePresetResponse> {
    let used_by = state
        .queries
        .step_users(StepRef::Workflow, &preset.id, &preset.name)
        .await?;
    Ok(PipelinePresetResponse::with_stages(preset, &state.pipeline_manager, used_by).await)
}

#[utoipa::path(
    get,
    path = "/api/pipeline/presets",
    tag = "pipeline",
    params(PipelinePresetFilterParams, PaginationParams),
    responses(
        (status = 200, description = "List of pipeline presets", body = PipelinePresetListResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_pipeline_presets(
    State(state): State<PresetRouteState>,
    ApiQuery(filters): ApiQuery<PipelinePresetFilterParams>,
    ApiQuery(pagination): ApiQuery<PaginationParams>,
) -> ApiResult<Json<PipelinePresetListResponse>> {
    let db_filters = crate::api::queries::PipelinePresetFilters {
        search: filters.search,
    };

    let effective_limit = pagination.effective_limit();
    let db_pagination = Pagination::new(effective_limit, pagination.offset);

    let (presets, total) = state
        .queries
        .list_pipeline_presets_filtered(&db_filters, &db_pagination)
        .await?;

    let users_by_name = if presets.is_empty() {
        HashMap::new()
    } else {
        state.queries.step_users_by_name(StepRef::Workflow).await?
    };

    let mut response_presets = Vec::with_capacity(presets.len());
    for preset in presets {
        let used_by = users_for_step(&users_by_name, StepRef::Workflow, &preset.id, &preset.name);
        response_presets.push(
            PipelinePresetResponse::with_stages(preset, &state.pipeline_manager, used_by).await,
        );
    }

    Ok(Json(PipelinePresetListResponse {
        presets: response_presets,
        total,
        limit: effective_limit,
        offset: pagination.offset,
    }))
}

#[utoipa::path(
    get,
    path = "/api/pipeline/presets/{id}",
    tag = "pipeline",
    params(("id" = String, Path, description = "Preset ID")),
    responses(
        (status = 200, description = "Pipeline preset", body = PipelinePresetResponse),
        (status = 404, description = "Preset not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_pipeline_preset_by_id(
    State(state): State<PresetRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<PipelinePresetResponse>> {
    let preset_repo = &state.pipeline_preset_repository;

    let preset = preset_repo
        .get_pipeline_preset(&id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Pipeline preset {} not found", id)))?;

    Ok(Json(workflow_response(&state, preset).await?))
}

#[utoipa::path(
    post,
    path = "/api/pipeline/presets",
    tag = "pipeline",
    request_body = CreatePipelinePresetRequest,
    responses(
        (status = 201, description = "Preset created", body = PipelinePresetResponse),
        (status = 400, description = "Invalid request", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_pipeline_preset(
    State(state): State<PresetRouteState>,
    ApiJson(payload): ApiJson<CreatePipelinePresetRequest>,
) -> ApiResult<(StatusCode, Json<PipelinePresetResponse>)> {
    let preset_repo = &state.pipeline_preset_repository;

    // Validate DAG has at least one step
    if payload.dag.steps.is_empty() {
        return Err(ApiError::bad_request(
            "DAG pipeline preset must have at least one step",
        ));
    }
    reject_unrunnable_definition(&state.pipeline_manager, &payload.dag).await?;

    // Create DAG preset
    let mut preset = crate::database::models::PipelinePreset::new(payload.name, payload.dag);
    if let Some(desc) = payload.description {
        preset = preset.with_description(desc);
    }

    preset_repo.create_pipeline_preset(&preset).await?;

    Ok((
        StatusCode::CREATED,
        Json(workflow_response(&state, preset).await?),
    ))
}

#[utoipa::path(
    put,
    path = "/api/pipeline/presets/{id}",
    tag = "pipeline",
    params(("id" = String, Path, description = "Preset ID")),
    request_body = UpdatePipelinePresetRequest,
    responses(
        (status = 200, description = "Preset updated", body = PipelinePresetResponse),
        (status = 404, description = "Preset not found", body = crate::api::error::ApiErrorResponse),
        (status = 409, description = "PRESET_IN_USE: a renamed workflow is still referenced by a stored pipeline", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_pipeline_preset(
    State(state): State<PresetRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiJson(payload): ApiJson<UpdatePipelinePresetRequest>,
) -> ApiResult<Json<PipelinePresetResponse>> {
    let preset_repo = &state.pipeline_preset_repository;

    // Check if preset exists
    let existing = preset_repo
        .get_pipeline_preset(&id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Pipeline preset {} not found", id)))?;

    // Validate DAG has at least one step
    if payload.dag.steps.is_empty() {
        return Err(ApiError::bad_request(
            "DAG pipeline preset must have at least one step",
        ));
    }
    reject_unrunnable_definition(&state.pipeline_manager, &payload.dag).await?;

    let dag_json = serde_json::to_string(&payload.dag)
        .map_err(|e| ApiError::bad_request(format!("Invalid DAG definition: {}", e)))?;

    let preset = crate::database::models::PipelinePreset {
        id: id.clone(),
        name: payload.name,
        description: payload.description,
        dag_definition: Some(dag_json),
        pipeline_type: Some("dag".to_string()),
        created_at: existing.created_at,
        updated_at: jiff::Timestamp::now(),
    };

    preset_repo.update_pipeline_preset(&preset).await?;

    Ok(Json(workflow_response(&state, preset).await?))
}

/// Refuse to store a workflow that DAG creation would refuse to run: a
/// missing preset or workflow, an unknown processor, a structural fault, or a
/// delete racing a sibling. Reported when the workflow is saved rather than
/// when the next recording finishes and its post-processing silently does not
/// start. Warnings are left to the validate endpoint, which the editor calls
/// before saving.
async fn reject_unrunnable_definition(
    pipeline_manager: &crate::pipeline::PipelineManager,
    dag: &crate::database::models::job::DagPipelineDefinition,
) -> ApiResult<()> {
    let analysis = pipeline_manager
        .analyze_dag_definition_without_tools(dag.clone(), None)
        .await?;
    if analysis.errors.is_empty() {
        return Ok(());
    }
    Err(ApiError::validation(analysis.errors.join("; ")))
}

#[utoipa::path(
    delete,
    path = "/api/pipeline/presets/{id}",
    tag = "pipeline",
    params(("id" = String, Path, description = "Preset ID")),
    responses(
        (status = 200, description = "Preset deleted"),
        (status = 409, description = "PRESET_IN_USE: a stored pipeline references the preset by name", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn delete_pipeline_preset(
    State(state): State<PresetRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<()>> {
    let preset_repo = &state.pipeline_preset_repository;

    preset_repo.delete_pipeline_preset(&id).await?;

    Ok(Json(()))
}

#[utoipa::path(
    get,
    path = "/api/pipeline/presets/{id}/preview",
    tag = "pipeline",
    params(("id" = String, Path, description = "Preset ID")),
    responses(
        (status = 200, description = "Preset preview", body = PresetPreviewResponse),
        (status = 404, description = "Preset not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn preview_pipeline_preset(
    State(state): State<PresetRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<PresetPreviewResponse>> {
    let preset_repo = &state.pipeline_preset_repository;

    let preset = preset_repo
        .get_pipeline_preset(&id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Pipeline preset {} not found", id)))?;

    let dag = preset
        .get_dag_definition()
        .ok_or_else(|| ApiError::internal("Pipeline preset has no DAG definition"))?;

    // Build dependency map for finding leaf steps; borrows step ids from
    // `dag`, which outlives every use below.
    let mut has_dependents: HashSet<&str> = HashSet::new();
    for step in &dag.steps {
        for dep in &step.depends_on {
            has_dependents.insert(dep.as_str());
        }
    }

    // Build preview jobs
    let jobs: Vec<PresetPreviewJob> = dag
        .steps
        .iter()
        .map(|step| {
            let processor = match &step.step {
                PipelineStep::Preset { name } => name.clone(),
                PipelineStep::Workflow { name } => format!("workflow:{}", name),
                PipelineStep::Inline { processor, .. } => processor.clone(),
            };
            let is_root = step.depends_on.is_empty();
            let is_leaf = !has_dependents.contains(step.id.as_str());

            PresetPreviewJob {
                step_id: step.id.clone(),
                processor,
                depends_on: step.depends_on.clone(),
                is_root,
                is_leaf,
            }
        })
        .collect();

    // Compute topological order
    let execution_order = topological_sort(&dag);

    Ok(Json(PresetPreviewResponse {
        preset_id: preset.id,
        preset_name: preset.name,
        jobs,
        execution_order,
    }))
}

// ============================================================================
// DAG Status, Graph, Retry, and Validation Handlers
// ============================================================================

#[utoipa::path(
    get,
    path = "/api/pipeline/lint-report",
    tag = "pipeline",
    responses(
        (status = 200, description = "Stored pipelines with post-processing warnings", body = LintReportResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_lint_report(
    State(state): State<PresetRouteState>,
) -> ApiResult<Json<LintReportResponse>> {
    let mut entries = Vec::new();
    let pipelines = state.queries.list_stored_pipelines().await?;
    let with_session_steps: HashSet<_> = pipelines
        .iter()
        .filter(|stored| stored.stage == Some(Stage::Session))
        .map(|stored| stored.config_key())
        .collect();
    for stored in pipelines {
        let placement = DagPlacement {
            stage: stored.stage,
            // A stage left empty here may be inherited from another layer, so
            // whether it has steps is not known.
            feeds_later_stage: with_session_steps
                .contains(&stored.config_key())
                .then_some(true),
        };
        // Missing tools are left to the step and the stage banner: on a
        // machine without one, every built-in workflow using it would be
        // listed here.
        let analysis = match state
            .pipeline_manager
            .analyze_dag_definition_without_tools(stored.dag, placement)
            .await
        {
            Ok(analysis) => analysis,
            Err(error) => {
                tracing::warn!(
                    scope_kind = ?stored.scope_kind,
                    scope_id = %stored.scope_id,
                    stage = ?stored.stage,
                    error = %error,
                    "Could not check a stored pipeline for the lint report"
                );
                continue;
            }
        };
        let issues: Vec<_> = analysis
            .issues
            .into_iter()
            .filter(|issue| issue.severity == crate::pipeline::IssueSeverity::Warning)
            // A workflow is a template until a stage uses it, such as the
            // built-in one that moves files to a folder only the user can name.
            .filter(|issue| {
                stored.stage.is_some()
                    || issue.code != crate::pipeline::ValidationIssueCode::SettingMissing
            })
            .collect();
        if !issues.is_empty() {
            entries.push(LintReportEntry {
                scope_kind: stored.scope_kind,
                scope_id: stored.scope_id,
                scope_name: stored.scope_name,
                stage: stored.stage,
                platform: stored.platform,
                issues,
            });
        }
    }
    Ok(Json(LintReportResponse { entries }))
}
