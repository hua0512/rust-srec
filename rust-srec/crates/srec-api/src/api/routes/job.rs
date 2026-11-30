//! Job preset management routes.
//!
//! This module provides REST API endpoints for managing job presets,
//! which are reusable configurations for individual pipeline processors.
//!
//! # Endpoints
//!
//! | Method | Path | Description |
//! |--------|------|-------------|
//! | GET | `/api/job/presets` | List job presets with optional category filter |
//! | GET | `/api/job/presets/{id}` | Get a single job preset by ID |
//! | POST | `/api/job/presets` | Create a new job preset |
//! | PUT | `/api/job/presets/{id}` | Update a job preset |
//! | DELETE | `/api/job/presets/{id}` | Delete a job preset |
//! | POST | `/api/job/presets/{id}/clone` | Clone a job preset |

use std::collections::HashMap;

use axum::{
    Json, Router,
    extract::{FromRef, State},
    http::StatusCode,
    routing::{get, post},
};

use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::{ApiJson, ApiPath, ApiQuery};
use crate::api::models::PaginationParams;
use crate::api::server::AppState;
use crate::database::repositories::preset::{StepRef, StepUser, users_for_step};

#[derive(Clone)]
pub struct JobPresetRouteState {
    queries: crate::api::queries::ApiQueries,
    pipeline_manager: std::sync::Arc<crate::pipeline::PipelineManager>,
}

impl FromRef<AppState> for JobPresetRouteState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            queries: state.queries.clone(),
            pipeline_manager: state.pipeline_manager.clone(),
        }
    }
}

/// Create the job router.
///
/// # Routes
///
/// - `GET /presets` - List job presets with optional category filter
/// - `GET /presets/{id}` - Get a single job preset by ID
/// - `POST /presets` - Create a new job preset
/// - `PUT /presets/{id}` - Update a job preset
/// - `DELETE /presets/{id}` - Delete a job preset
/// - `POST /presets/{id}/clone` - Clone a job preset
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/presets", get(list_presets).post(create_preset))
        .route(
            "/presets/{id}",
            get(get_preset).put(update_preset).delete(delete_preset),
        )
        .route("/presets/{id}/clone", post(clone_preset))
}

/// Request body for creating a new job preset.
#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct CreatePresetRequest {
    /// Unique ID for the preset.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Optional description.
    pub description: Option<String>,
    /// Category for organizing presets (e.g., "remux", "compression", "thumbnail").
    pub category: Option<String>,
    /// Processor type (e.g., "remux", "upload").
    pub processor: String,
    /// Processor-specific configuration (JSON string).
    pub config: String,
}

/// Request body for updating a job preset.
#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct UpdatePresetRequest {
    /// Human-readable name.
    pub name: String,
    /// Optional description.
    pub description: Option<String>,
    /// Category for organizing presets.
    pub category: Option<String>,
    /// Processor type.
    pub processor: String,
    /// Processor-specific configuration.
    pub config: String,
}

/// Request body for cloning a job preset.
#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct ClonePresetRequest {
    /// New name for the cloned preset.
    pub new_name: String,
}

/// Query parameters for filtering presets.
#[derive(Debug, Clone, serde::Deserialize, Default, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PresetFilterParams {
    /// Filter by category.
    pub category: Option<String>,
    /// Filter by processor type.
    pub processor: Option<String>,
    /// Exact preset name. Returns at most one preset (`job_presets.name` is UNIQUE); use this
    /// to resolve a preset a pipeline step references by name.
    pub name: Option<String>,
    /// Literal substring of name or description; ASCII case-insensitive.
    pub search: Option<String>,
}

/// Response for a single job preset with the stored pipelines that reference it.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct JobPresetResponse {
    /// Unique identifier (UUID).
    pub id: String,
    /// Unique name of the preset (e.g., "hq_remux", "fast_upload").
    pub name: String,
    /// Optional description of what this preset does.
    pub description: Option<String>,
    /// Category for organizing presets (e.g., "remux", "compression", "thumbnail").
    pub category: Option<String>,
    /// Processor type this preset applies to (e.g., "remux", "upload").
    pub processor: String,
    /// JSON blob for the processor configuration.
    pub config: String,
    /// Stored pipelines (workflows, streamers, templates, platforms, global)
    /// that currently reference this preset by name.
    #[schema(value_type = Vec<crate::api::schemas::StepUser>)]
    pub used_by: Vec<StepUser>,
    /// Creation timestamp.
    pub created_at: jiff::Timestamp,
    /// Last update timestamp.
    pub updated_at: jiff::Timestamp,
}

impl JobPresetResponse {
    fn from_model(preset: crate::database::models::JobPreset, used_by: Vec<StepUser>) -> Self {
        Self {
            id: preset.id,
            name: preset.name,
            description: preset.description,
            category: preset.category,
            processor: preset.processor,
            config: preset.config,
            used_by,
            created_at: preset.created_at,
            updated_at: preset.updated_at,
        }
    }
}

async fn preset_response(
    state: &JobPresetRouteState,
    preset: crate::database::models::JobPreset,
) -> ApiResult<JobPresetResponse> {
    let used_by = state
        .queries
        .step_users(StepRef::JobPreset, &preset.id, &preset.name)
        .await?;
    Ok(JobPresetResponse::from_model(preset, used_by))
}

/// Response for preset list with categories and pagination.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct PresetListResponse {
    /// List of presets.
    pub presets: Vec<JobPresetResponse>,
    /// Available categories.
    pub categories: Vec<String>,
    /// Total number of presets matching the filter.
    pub total: u64,
    /// Number of items returned.
    pub limit: u32,
    /// Number of items skipped.
    pub offset: u32,
}

#[utoipa::path(
    get,
    path = "/api/job/presets",
    tag = "job",
    params(PresetFilterParams, PaginationParams),
    responses(
        (status = 200, description = "List of job presets", body = PresetListResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_presets(
    State(state): State<JobPresetRouteState>,
    ApiQuery(filters): ApiQuery<PresetFilterParams>,
    ApiQuery(pagination): ApiQuery<PaginationParams>,
) -> ApiResult<Json<PresetListResponse>> {
    let pipeline_manager = &state.pipeline_manager;

    let db_filters = crate::api::queries::JobPresetFilters {
        category: filters.category,
        processor: filters.processor,
        name: filters.name,
        search: filters.search,
    };

    let effective_limit = pagination.effective_limit();
    let db_pagination =
        crate::database::models::Pagination::new(effective_limit, pagination.offset);

    let (presets, total) = state
        .queries
        .list_presets_filtered(&db_filters, &db_pagination)
        .await?;

    let users_by_name = if presets.is_empty() {
        HashMap::new()
    } else {
        state.queries.step_users_by_name(StepRef::JobPreset).await?
    };

    let presets = presets
        .into_iter()
        .map(|preset| {
            let used_by =
                users_for_step(&users_by_name, StepRef::JobPreset, &preset.id, &preset.name);
            JobPresetResponse::from_model(preset, used_by)
        })
        .collect();

    let categories = pipeline_manager.list_preset_categories().await?;

    Ok(Json(PresetListResponse {
        presets,
        categories,
        total,
        limit: effective_limit,
        offset: pagination.offset,
    }))
}

#[utoipa::path(
    get,
    path = "/api/job/presets/{id}",
    tag = "job",
    params(("id" = String, Path, description = "Preset ID")),
    responses(
        (status = 200, description = "Job preset", body = JobPresetResponse),
        (status = 404, description = "Preset not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_preset(
    State(state): State<JobPresetRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<JobPresetResponse>> {
    let pipeline_manager = &state.pipeline_manager;

    let preset = pipeline_manager
        .get_preset(&id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Job preset {} not found", id)))?;

    Ok(Json(preset_response(&state, preset).await?))
}

#[utoipa::path(
    post,
    path = "/api/job/presets",
    tag = "job",
    request_body = CreatePresetRequest,
    responses(
        (status = 201, description = "Preset created", body = JobPresetResponse),
        (status = 409, description = "Preset name already exists", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_preset(
    State(state): State<JobPresetRouteState>,
    ApiJson(payload): ApiJson<CreatePresetRequest>,
) -> ApiResult<(StatusCode, Json<JobPresetResponse>)> {
    let pipeline_manager = &state.pipeline_manager;

    let preset = crate::database::models::JobPreset {
        id: payload.id,
        name: payload.name,
        description: payload.description,
        category: payload.category,
        processor: payload.processor,
        config: payload.config,
        created_at: jiff::Timestamp::now(),
        updated_at: jiff::Timestamp::now(),
    };

    // Validate the preset
    preset
        .validate()
        .map_err(|e| ApiError::bad_request(e.to_string()))?;

    // Check for duplicate name
    if pipeline_manager.name_exists(&preset.name, None).await? {
        return Err(ApiError::conflict(format!(
            "A preset with name '{}' already exists",
            preset.name
        )));
    }

    pipeline_manager.create_preset(&preset).await?;

    Ok((
        StatusCode::CREATED,
        Json(preset_response(&state, preset).await?),
    ))
}

#[utoipa::path(
    put,
    path = "/api/job/presets/{id}",
    tag = "job",
    params(("id" = String, Path, description = "Preset ID")),
    request_body = UpdatePresetRequest,
    responses(
        (status = 200, description = "Preset updated", body = JobPresetResponse),
        (status = 404, description = "Preset not found", body = crate::api::error::ApiErrorResponse),
        (status = 409, description = "CONFLICT: the name is taken; PRESET_IN_USE: a renamed preset is still referenced by a stored pipeline", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_preset(
    State(state): State<JobPresetRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiJson(payload): ApiJson<UpdatePresetRequest>,
) -> ApiResult<Json<JobPresetResponse>> {
    let pipeline_manager = &state.pipeline_manager;

    // Check if preset exists
    let existing = pipeline_manager
        .get_preset(&id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Job preset {} not found", id)))?;

    let preset = crate::database::models::JobPreset {
        id: id.clone(),
        name: payload.name,
        description: payload.description,
        category: payload.category,
        processor: payload.processor,
        config: payload.config,
        created_at: existing.created_at, // Preserve original creation time
        updated_at: jiff::Timestamp::now(),
    };

    // Validate the preset
    preset
        .validate()
        .map_err(|e| ApiError::bad_request(e.to_string()))?;

    // Check for duplicate name (excluding current preset)
    if pipeline_manager
        .name_exists(&preset.name, Some(&id))
        .await?
    {
        return Err(ApiError::conflict(format!(
            "A preset with name '{}' already exists",
            preset.name
        )));
    }

    pipeline_manager.update_preset(&preset).await?;

    Ok(Json(preset_response(&state, preset).await?))
}

#[utoipa::path(
    delete,
    path = "/api/job/presets/{id}",
    tag = "job",
    params(("id" = String, Path, description = "Preset ID")),
    responses(
        (status = 200, description = "Preset deleted"),
        (status = 409, description = "PRESET_IN_USE: a stored pipeline references the preset by name", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn delete_preset(
    State(state): State<JobPresetRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<()>> {
    let pipeline_manager = &state.pipeline_manager;

    pipeline_manager.delete_preset(&id).await?;
    Ok(Json(()))
}

#[utoipa::path(
    post,
    path = "/api/job/presets/{id}/clone",
    tag = "job",
    params(("id" = String, Path, description = "Preset ID to clone")),
    request_body = ClonePresetRequest,
    responses(
        (status = 201, description = "Preset cloned", body = JobPresetResponse),
        (status = 404, description = "Preset not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn clone_preset(
    State(state): State<JobPresetRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiJson(payload): ApiJson<ClonePresetRequest>,
) -> ApiResult<(StatusCode, Json<JobPresetResponse>)> {
    let pipeline_manager = &state.pipeline_manager;

    let cloned = pipeline_manager.clone_preset(&id, payload.new_name).await?;

    Ok((
        StatusCode::CREATED,
        Json(preset_response(&state, cloned).await?),
    ))
}
