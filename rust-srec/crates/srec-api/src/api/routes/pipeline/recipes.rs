use std::collections::HashMap;

use axum::{Json, extract::State, http::StatusCode};
use srec_core::domain::processor::{FileKind, Stage, Tool};

use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::{ApiJson, ApiPath, ApiQuery};
use crate::api::models::PaginationParams;
use crate::database::models::job::DagPipelineDefinition;
use crate::database::models::{Pagination, PipelinePreset, PipelineRecipe};
use crate::database::repositories::preset::{StepRef, StepUser, users_for_recipe};
use crate::pipeline::{
    PreviewContext, PreviewSessionFiles, PreviewStagesInput, StagePreview, TracedFile,
};

use super::RecipeRouteState;
use super::preview::{PreviewFileBucketResponse, PreviewUploadSummaryResponse};

/// Request body for creating a pipeline recipe.
#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct CreatePipelineRecipeRequest {
    /// Human-readable outcome name (e.g., "Burn Chat & Upload").
    pub name: String,
    /// Optional plain-language description.
    pub description: Option<String>,
    /// Workflow name in `pipeline_presets` for Stage 1 (every part).
    pub segment_workflow: Option<String>,
    /// Workflow name in `pipeline_presets` for Stage 2 (part + chat ready).
    pub paired_workflow: Option<String>,
    /// Workflow name in `pipeline_presets` for Stage 3 (stream ended).
    pub session_workflow: Option<String>,
    /// Whether this recipe needs Record Danmu enabled. Defaults to `true` when
    /// `paired_workflow` is set.
    pub requires_danmu: Option<bool>,
}

/// Request body for updating a pipeline recipe.
#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct UpdatePipelineRecipeRequest {
    /// Human-readable outcome name.
    pub name: String,
    /// Optional plain-language description.
    pub description: Option<String>,
    /// Workflow name in `pipeline_presets` for Stage 1 (every part).
    pub segment_workflow: Option<String>,
    /// Workflow name in `pipeline_presets` for Stage 2 (part + chat ready).
    pub paired_workflow: Option<String>,
    /// Workflow name in `pipeline_presets` for Stage 3 (stream ended).
    pub session_workflow: Option<String>,
    /// Whether this recipe needs Record Danmu enabled. Defaults to `true` when
    /// `paired_workflow` is set.
    pub requires_danmu: Option<bool>,
}

/// Query parameters for filtering pipeline recipes.
#[derive(Debug, Clone, serde::Deserialize, Default, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PipelineRecipeFilterParams {
    /// Literal substring of name or description; ASCII case-insensitive.
    pub search: Option<String>,
}

/// What a workflow hands on of the video it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum HandedOnVideo {
    /// A video it made.
    New,
    /// The video as it was.
    Unchanged,
    /// No video.
    None,
}

/// What one stage of a recipe does with the video.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct RecipeStageVideoResponse {
    #[schema(value_type = crate::api::schemas::Stage)]
    pub stage: Stage,
    pub hands_on: HandedOnVideo,
}

/// What a recipe makes of a sample stream of two parts, recorded with chat when
/// the recipe needs it.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct RecipeOutcomeResponse {
    /// Files left in the recording folder.
    pub kept_local: Vec<PreviewFileBucketResponse>,
    pub uploaded: Vec<PreviewUploadSummaryResponse>,
    pub removed_local: Vec<PreviewFileBucketResponse>,
    pub has_uncertain_steps: bool,
    /// One entry for each stage the recipe uses.
    pub videos: Vec<RecipeStageVideoResponse>,
}

/// Response for a single pipeline recipe with its resolved stage DAGs,
/// required/missing external tools, and current configuration adopters.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PipelineRecipeResponse {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub segment_workflow: Option<String>,
    pub paired_workflow: Option<String>,
    pub session_workflow: Option<String>,
    /// Resolved DAG for `segment_workflow`, if configured.
    #[schema(value_type = Option<crate::api::schemas::DagPipelineDefinition>)]
    pub segment_dag: Option<DagPipelineDefinition>,
    /// Resolved DAG for `paired_workflow`, if configured.
    #[schema(value_type = Option<crate::api::schemas::DagPipelineDefinition>)]
    pub paired_dag: Option<DagPipelineDefinition>,
    /// Resolved DAG for `session_workflow`, if configured.
    #[schema(value_type = Option<crate::api::schemas::DagPipelineDefinition>)]
    pub session_dag: Option<DagPipelineDefinition>,
    /// Stages populated by this recipe, in lifecycle order.
    #[schema(value_type = Vec<crate::api::schemas::Stage>)]
    pub stages: Vec<Stage>,
    /// Whether this recipe needs Record Danmu enabled to produce its full outcome.
    pub requires_danmu: bool,
    /// External tools needed across the recipe's stage workflows.
    #[schema(value_type = Vec<crate::api::schemas::Tool>)]
    pub required_tools: Vec<Tool>,
    /// Subset of `required_tools` not currently found on the server.
    #[schema(value_type = Vec<crate::api::schemas::Tool>)]
    pub missing_tools: Vec<Tool>,
    /// Configuration scopes (global, platform, template, streamer) referencing
    /// any of this recipe's stage workflows.
    #[schema(value_type = Vec<crate::api::schemas::StepUser>)]
    pub used_by: Vec<StepUser>,
    /// Absent while one of its workflows is missing or has errors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<RecipeOutcomeResponse>,
    pub created_at: jiff::Timestamp,
    pub updated_at: jiff::Timestamp,
}

/// Paginated response for listing pipeline recipes.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PipelineRecipeListResponse {
    pub recipes: Vec<PipelineRecipeResponse>,
    pub total: u64,
    pub limit: u32,
    pub offset: u32,
}

fn normalize_opt(value: Option<String>) -> Option<String> {
    value.and_then(|v| {
        let trimmed = v.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

/// The parts of the sample stream, enough for a merge to have something to
/// join.
const SAMPLE_PARTS: usize = 2;

async fn recipe_outcome(
    pipeline_manager: &crate::pipeline::PipelineManager,
    stages: PreviewStagesInput,
    with_chat: bool,
) -> Option<RecipeOutcomeResponse> {
    let preview = pipeline_manager
        .preview_pipelines(
            stages,
            &PreviewSessionFiles::sample(SAMPLE_PARTS, with_chat),
            &PreviewContext::sample(with_chat),
            None,
        )
        .await;
    if preview.stages.iter().any(|stage| !stage.errors.is_empty()) {
        return None;
    }
    let videos = preview
        .stages
        .iter()
        .filter(|stage| stage.configured)
        .map(|stage| RecipeStageVideoResponse {
            stage: stage.stage,
            hands_on: handed_on_video(stage, &preview.files),
        })
        .collect();
    Some(RecipeOutcomeResponse {
        videos,
        kept_local: preview.kept_local.into_iter().map(Into::into).collect(),
        uploaded: preview.uploaded.into_iter().map(Into::into).collect(),
        removed_local: preview.removed_local.into_iter().map(Into::into).collect(),
        has_uncertain_steps: preview.has_uncertain_steps,
    })
}

fn handed_on_video(stage: &StagePreview, files: &[TracedFile]) -> HandedOnVideo {
    let mut found = HandedOnVideo::None;
    for file in stage.handed_on.iter().filter_map(|&id| files.get(id)) {
        if file.kind != FileKind::Video {
            continue;
        }
        let made_here = file
            .made_by
            .as_ref()
            .is_some_and(|step| step.stage == stage.stage);
        if made_here && file.copy_of.is_none() {
            return HandedOnVideo::New;
        }
        found = HandedOnVideo::Unchanged;
    }
    found
}

async fn build_recipe_response(
    recipe: PipelineRecipe,
    workflows_by_name: &HashMap<String, PipelinePreset>,
    workflow_users_by_name: &HashMap<String, Vec<StepUser>>,
    pipeline_manager: &crate::pipeline::PipelineManager,
    tool_cache: &mut HashMap<String, (Vec<Tool>, Vec<Tool>)>,
) -> PipelineRecipeResponse {
    let lookup_dag = |name: Option<&str>| -> Option<DagPipelineDefinition> {
        name.and_then(|wf_name| workflows_by_name.get(wf_name))
            .and_then(PipelinePreset::get_dag_definition)
    };

    let segment_dag = lookup_dag(recipe.segment_workflow.as_deref());
    let paired_dag = lookup_dag(recipe.paired_workflow.as_deref());
    let session_dag = lookup_dag(recipe.session_workflow.as_deref());

    let mut stages = Vec::with_capacity(3);
    if recipe.segment_workflow.is_some() {
        stages.push(Stage::Segment);
    }
    if recipe.paired_workflow.is_some() {
        stages.push(Stage::Paired);
    }
    if recipe.session_workflow.is_some() {
        stages.push(Stage::Session);
    }

    let mut required_tools = Vec::new();
    let mut missing_tools = Vec::new();
    for (wf_name, dag) in [
        (recipe.segment_workflow.as_deref(), &segment_dag),
        (recipe.paired_workflow.as_deref(), &paired_dag),
        (recipe.session_workflow.as_deref(), &session_dag),
    ] {
        let (Some(wf_name), Some(dag)) = (wf_name, dag) else {
            continue;
        };
        let tools = if let Some(cached) = tool_cache.get(wf_name) {
            cached.clone()
        } else {
            match pipeline_manager.inspect_dag_tools(dag.clone()).await {
                Ok(inspected) => {
                    tool_cache.insert(wf_name.to_owned(), inspected.clone());
                    inspected
                }
                Err(error) => {
                    tracing::warn!(
                        recipe_id = %recipe.id,
                        workflow = wf_name,
                        error = %error,
                        "Could not inspect external tools for pipeline recipe"
                    );
                    continue;
                }
            }
        };
        for tool in tools.0 {
            if !required_tools.contains(&tool) {
                required_tools.push(tool);
            }
        }
        for tool in tools.1 {
            if !missing_tools.contains(&tool) {
                missing_tools.push(tool);
            }
        }
    }

    let used_by = users_for_recipe(workflow_users_by_name, &recipe);
    // A workflow that is not there leaves the recipe without that stage, whose
    // outcome would then be wrong.
    let complete = [
        (&recipe.segment_workflow, &segment_dag),
        (&recipe.paired_workflow, &paired_dag),
        (&recipe.session_workflow, &session_dag),
    ]
    .iter()
    .all(|(name, dag)| name.is_none() || dag.is_some());
    let outcome = if complete {
        let stages = PreviewStagesInput {
            segment: segment_dag.clone(),
            paired: paired_dag.clone(),
            session: session_dag.clone(),
        };
        recipe_outcome(pipeline_manager, stages, recipe.requires_danmu).await
    } else {
        None
    };

    PipelineRecipeResponse {
        id: recipe.id,
        name: recipe.name,
        description: recipe.description,
        segment_workflow: recipe.segment_workflow,
        paired_workflow: recipe.paired_workflow,
        session_workflow: recipe.session_workflow,
        segment_dag,
        paired_dag,
        session_dag,
        stages,
        requires_danmu: recipe.requires_danmu,
        required_tools,
        missing_tools,
        used_by,
        outcome,
        created_at: recipe.created_at,
        updated_at: recipe.updated_at,
    }
}

async fn load_workflows_map(
    state: &RecipeRouteState,
) -> ApiResult<HashMap<String, PipelinePreset>> {
    let workflows = state
        .pipeline_preset_repository
        .list_pipeline_presets()
        .await?;
    Ok(workflows
        .into_iter()
        .map(|wf| (wf.name.clone(), wf))
        .collect())
}

#[utoipa::path(
    get,
    path = "/api/pipeline/recipes",
    tag = "pipeline",
    params(PipelineRecipeFilterParams, PaginationParams),
    responses(
        (status = 200, description = "List of pipeline recipes", body = PipelineRecipeListResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_pipeline_recipes(
    State(state): State<RecipeRouteState>,
    ApiQuery(filters): ApiQuery<PipelineRecipeFilterParams>,
    ApiQuery(pagination): ApiQuery<PaginationParams>,
) -> ApiResult<Json<PipelineRecipeListResponse>> {
    let db_filters = crate::api::queries::PipelineRecipeFilters {
        search: filters.search,
    };
    let effective_limit = pagination.effective_limit();
    let db_pagination = Pagination::new(effective_limit, pagination.offset);

    let (recipes, total) = state
        .queries
        .list_pipeline_recipes_filtered(&db_filters, &db_pagination)
        .await?;

    if recipes.is_empty() {
        return Ok(Json(PipelineRecipeListResponse {
            recipes: Vec::new(),
            total,
            limit: effective_limit,
            offset: pagination.offset,
        }));
    }

    let workflows_by_name = load_workflows_map(&state).await?;
    let workflow_users_by_name = state.queries.step_users_by_name(StepRef::Workflow).await?;
    let mut tool_cache = HashMap::new();

    let mut responses = Vec::with_capacity(recipes.len());
    for recipe in recipes {
        responses.push(
            build_recipe_response(
                recipe,
                &workflows_by_name,
                &workflow_users_by_name,
                &state.pipeline_manager,
                &mut tool_cache,
            )
            .await,
        );
    }

    Ok(Json(PipelineRecipeListResponse {
        recipes: responses,
        total,
        limit: effective_limit,
        offset: pagination.offset,
    }))
}

#[utoipa::path(
    get,
    path = "/api/pipeline/recipes/{id}",
    tag = "pipeline",
    params(("id" = String, Path, description = "Recipe ID")),
    responses(
        (status = 200, description = "Pipeline recipe", body = PipelineRecipeResponse),
        (status = 404, description = "Recipe not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_pipeline_recipe_by_id(
    State(state): State<RecipeRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<PipelineRecipeResponse>> {
    let recipe = state
        .pipeline_recipe_repository
        .get_recipe(&id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Pipeline recipe {id} not found")))?;

    let workflows_by_name = load_workflows_map(&state).await?;
    let workflow_users_by_name = state.queries.step_users_by_name(StepRef::Workflow).await?;
    let mut tool_cache = HashMap::new();

    Ok(Json(
        build_recipe_response(
            recipe,
            &workflows_by_name,
            &workflow_users_by_name,
            &state.pipeline_manager,
            &mut tool_cache,
        )
        .await,
    ))
}

#[utoipa::path(
    post,
    path = "/api/pipeline/recipes",
    tag = "pipeline",
    request_body = CreatePipelineRecipeRequest,
    responses(
        (status = 201, description = "Recipe created", body = PipelineRecipeResponse),
        (status = 409, description = "Recipe name already exists", body = crate::api::error::ApiErrorResponse),
        (status = 422, description = "Invalid recipe or missing workflow", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_pipeline_recipe(
    State(state): State<RecipeRouteState>,
    ApiJson(payload): ApiJson<CreatePipelineRecipeRequest>,
) -> ApiResult<(StatusCode, Json<PipelineRecipeResponse>)> {
    let segment = normalize_opt(payload.segment_workflow);
    let paired = normalize_opt(payload.paired_workflow);
    let session = normalize_opt(payload.session_workflow);
    let requires_danmu = paired.is_some() || payload.requires_danmu.unwrap_or(false);

    let mut recipe = PipelineRecipe::new(payload.name.trim(), segment, paired, session)
        .with_requires_danmu(requires_danmu);
    if let Some(description) = normalize_opt(payload.description) {
        recipe = recipe.with_description(description);
    }

    state
        .pipeline_recipe_repository
        .create_recipe(&recipe)
        .await?;

    let workflows_by_name = load_workflows_map(&state).await?;
    let workflow_users_by_name = state.queries.step_users_by_name(StepRef::Workflow).await?;
    let mut tool_cache = HashMap::new();

    Ok((
        StatusCode::CREATED,
        Json(
            build_recipe_response(
                recipe,
                &workflows_by_name,
                &workflow_users_by_name,
                &state.pipeline_manager,
                &mut tool_cache,
            )
            .await,
        ),
    ))
}

#[utoipa::path(
    put,
    path = "/api/pipeline/recipes/{id}",
    tag = "pipeline",
    params(("id" = String, Path, description = "Recipe ID")),
    request_body = UpdatePipelineRecipeRequest,
    responses(
        (status = 200, description = "Recipe updated", body = PipelineRecipeResponse),
        (status = 404, description = "Recipe not found", body = crate::api::error::ApiErrorResponse),
        (status = 409, description = "Recipe name already exists", body = crate::api::error::ApiErrorResponse),
        (status = 422, description = "Invalid recipe or missing workflow", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_pipeline_recipe(
    State(state): State<RecipeRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiJson(payload): ApiJson<UpdatePipelineRecipeRequest>,
) -> ApiResult<Json<PipelineRecipeResponse>> {
    let existing = state
        .pipeline_recipe_repository
        .get_recipe(&id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Pipeline recipe {id} not found")))?;

    let segment = normalize_opt(payload.segment_workflow);
    let paired = normalize_opt(payload.paired_workflow);
    let session = normalize_opt(payload.session_workflow);
    let requires_danmu = paired.is_some() || payload.requires_danmu.unwrap_or(false);

    let updated = PipelineRecipe {
        id,
        name: payload.name.trim().to_owned(),
        description: normalize_opt(payload.description),
        segment_workflow: segment,
        paired_workflow: paired,
        session_workflow: session,
        requires_danmu,
        created_at: existing.created_at,
        updated_at: crate::database::time::ms_to_datetime(crate::database::time::now_ms()),
    };

    state
        .pipeline_recipe_repository
        .update_recipe(&updated)
        .await?;

    let workflows_by_name = load_workflows_map(&state).await?;
    let workflow_users_by_name = state.queries.step_users_by_name(StepRef::Workflow).await?;
    let mut tool_cache = HashMap::new();

    Ok(Json(
        build_recipe_response(
            updated,
            &workflows_by_name,
            &workflow_users_by_name,
            &state.pipeline_manager,
            &mut tool_cache,
        )
        .await,
    ))
}

#[utoipa::path(
    delete,
    path = "/api/pipeline/recipes/{id}",
    tag = "pipeline",
    params(("id" = String, Path, description = "Recipe ID")),
    responses(
        (status = 200, description = "Recipe deleted"),
        (status = 404, description = "Recipe not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn delete_pipeline_recipe(
    State(state): State<RecipeRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<()>> {
    state.pipeline_recipe_repository.delete_recipe(&id).await?;
    Ok(Json(()))
}
