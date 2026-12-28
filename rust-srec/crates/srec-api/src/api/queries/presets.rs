//! Filtered job preset and pipeline preset listing queries.

use std::collections::HashMap;

use sqlx::{QueryBuilder, Sqlite};
use srec_core::domain::processor::Stage;
use srec_core::domain::step_routes::{
    PAIRED_SEGMENT_PIPELINE_FIELD, PIPELINE_FIELD, SESSION_COMPLETE_PIPELINE_FIELD, StepRef,
    StepUser,
};

use crate::Result;
use crate::database::models::job::DagPipelineDefinition;
use crate::database::models::{JobPreset, Pagination, PipelinePreset, PipelineRecipe};
use crate::database::repositories::literal_substring_pattern;
use crate::database::repositories::preset::{Owners, step_users, step_users_by_name};

use super::ApiQueries;

/// Filter parameters for job presets.
#[derive(Debug, Clone, Default)]
pub struct JobPresetFilters {
    /// Filter by category.
    pub category: Option<String>,
    /// Filter by processor type.
    pub processor: Option<String>,
    /// Exact preset name. `job_presets.name` is UNIQUE, so this matches at most one row —
    /// the same identity `get_preset_by_name` resolves a `PipelineStep::Preset` by.
    pub name: Option<String>,
    /// Search query (substring of name or description).
    pub search: Option<String>,
}

/// Filter parameters for pipeline presets.
#[derive(Debug, Clone, Default)]
pub struct PipelinePresetFilters {
    /// Search query (matches name or description).
    pub search: Option<String>,
}

/// Filter parameters for pipeline recipes.
#[derive(Debug, Clone, Default)]
pub struct PipelineRecipeFilters {
    /// Search query (matches name or description).
    pub search: Option<String>,
}

/// The kind of stored configuration a pipeline belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PipelineScopeKind {
    Global,
    Platform,
    Template,
    Streamer,
    Workflow,
}

/// One stored pipeline with where it is kept and the stage it runs at;
/// `stage` is `None` for a workflow, which can run at any stage.
#[derive(Debug, Clone)]
pub struct StoredPipeline {
    pub scope_kind: PipelineScopeKind,
    pub scope_id: String,
    pub scope_name: String,
    pub stage: Option<Stage>,
    /// The platform of a template's per-platform override pipeline.
    pub platform: Option<String>,
    pub dag: DagPipelineDefinition,
}

impl StoredPipeline {
    /// The stored configuration that holds this pipeline, along with those of
    /// its other stages.
    pub fn config_key(&self) -> (PipelineScopeKind, String, Option<String>) {
        (
            self.scope_kind,
            self.scope_id.clone(),
            self.platform.clone(),
        )
    }
}

/// The stages of the pipeline keys of a streamer config or a template
/// platform override, and of the matching configuration columns.
const STAGE_FIELDS: [(&str, Stage); 3] = [
    (PIPELINE_FIELD, Stage::Segment),
    (PAIRED_SEGMENT_PIPELINE_FIELD, Stage::Paired),
    (SESSION_COMPLETE_PIPELINE_FIELD, Stage::Session),
];

/// `value` as a pipeline with at least one step. Anything else, such as a
/// malformed document, holds nothing to check.
fn pipeline_with_steps(value: serde_json::Value) -> Option<DagPipelineDefinition> {
    serde_json::from_value::<DagPipelineDefinition>(value)
        .ok()
        .filter(|dag| !dag.steps.is_empty())
}

/// Collects the pipelines of one stored configuration.
struct StoredPipelines<'a> {
    pipelines: &'a mut Vec<StoredPipeline>,
    id: &'a str,
    /// Set while collecting a template's override for this platform.
    platform: Option<&'a str>,
}

impl StoredPipelines<'_> {
    fn push(
        &mut self,
        scope_kind: PipelineScopeKind,
        scope_name: String,
        stage: Option<Stage>,
        value: serde_json::Value,
    ) {
        if let Some(dag) = pipeline_with_steps(value) {
            self.pipelines.push(StoredPipeline {
                scope_kind,
                scope_id: self.id.to_owned(),
                scope_name,
                stage,
                platform: self.platform.map(str::to_owned),
                dag,
            });
        }
    }

    /// The pipelines of a config keyed like a streamer's, under the stage
    /// fields.
    fn push_fields(
        &mut self,
        scope_kind: PipelineScopeKind,
        scope_name: &str,
        config: &serde_json::Value,
    ) {
        for (field, stage) in STAGE_FIELDS {
            if let Some(value) = config.get(field) {
                self.push(
                    scope_kind,
                    scope_name.to_owned(),
                    Some(stage),
                    value.clone(),
                );
            }
        }
    }
}

/// Append each optional job preset predicate with its bound value.
fn push_job_preset_filters(query: &mut QueryBuilder<Sqlite>, filters: &JobPresetFilters) {
    let mut separator = " WHERE ";
    let mut next_separator = || std::mem::replace(&mut separator, " AND ");

    if let Some(category) = &filters.category {
        query
            .push(next_separator())
            .push("category = ")
            .push_bind(category);
    }
    if let Some(processor) = &filters.processor {
        query
            .push(next_separator())
            .push("processor = ")
            .push_bind(processor);
    }
    if let Some(name) = &filters.name {
        query.push(next_separator()).push("name = ").push_bind(name);
    }
    push_search_filter(query, next_separator(), filters.search.as_deref());
}

/// Append a literal substring match on name or description when `search` is set.
fn push_search_filter(query: &mut QueryBuilder<Sqlite>, separator: &str, search: Option<&str>) {
    let Some(search) = search else {
        return;
    };
    let pattern = literal_substring_pattern(search);
    query
        .push(separator)
        .push("(name LIKE ")
        .push_bind(pattern.clone())
        .push(r" ESCAPE '\' OR description LIKE ")
        .push_bind(pattern)
        .push(r" ESCAPE '\')");
}

impl ApiQueries {
    /// List job presets with filtering, searching, and pagination.
    pub async fn list_presets_filtered(
        &self,
        filters: &JobPresetFilters,
        pagination: &Pagination,
    ) -> Result<(Vec<JobPreset>, u64)> {
        let mut count_query = QueryBuilder::new("SELECT COUNT(*) FROM job_presets");
        push_job_preset_filters(&mut count_query, filters);
        let total = count_query
            .build_query_scalar::<i64>()
            .fetch_one(&self.pool)
            .await? as u64;

        let mut data_query = QueryBuilder::new("SELECT * FROM job_presets");
        push_job_preset_filters(&mut data_query, filters);
        data_query
            .push(" ORDER BY name LIMIT ")
            .push_bind(pagination.limit as i64)
            .push(" OFFSET ")
            .push_bind(pagination.offset as i64);
        let presets = data_query
            .build_query_as::<JobPreset>()
            .fetch_all(&self.pool)
            .await?;

        Ok((presets, total))
    }

    /// List pipeline presets with filtering, searching, and pagination.
    pub async fn list_pipeline_presets_filtered(
        &self,
        filters: &PipelinePresetFilters,
        pagination: &Pagination,
    ) -> Result<(Vec<PipelinePreset>, u64)> {
        let mut count_query = QueryBuilder::new("SELECT COUNT(*) FROM pipeline_presets");
        push_search_filter(&mut count_query, " WHERE ", filters.search.as_deref());
        let total = count_query
            .build_query_scalar::<i64>()
            .fetch_one(&self.pool)
            .await? as u64;

        let mut data_query = QueryBuilder::new("SELECT * FROM pipeline_presets");
        push_search_filter(&mut data_query, " WHERE ", filters.search.as_deref());
        data_query
            .push(" ORDER BY name LIMIT ")
            .push_bind(pagination.limit as i64)
            .push(" OFFSET ")
            .push_bind(pagination.offset as i64);
        let presets = data_query
            .build_query_as::<PipelinePreset>()
            .fetch_all(&self.pool)
            .await?;

        Ok((presets, total))
    }

    /// List pipeline recipes with filtering, searching, and pagination.
    pub async fn list_pipeline_recipes_filtered(
        &self,
        filters: &PipelineRecipeFilters,
        pagination: &Pagination,
    ) -> Result<(Vec<PipelineRecipe>, u64)> {
        let mut count_query = QueryBuilder::new("SELECT COUNT(*) FROM pipeline_recipes");
        push_search_filter(&mut count_query, " WHERE ", filters.search.as_deref());
        let total = count_query
            .build_query_scalar::<i64>()
            .fetch_one(&self.pool)
            .await? as u64;

        let mut data_query = QueryBuilder::new("SELECT * FROM pipeline_recipes");
        push_search_filter(&mut data_query, " WHERE ", filters.search.as_deref());
        data_query
            .push(" ORDER BY name LIMIT ")
            .push_bind(pagination.limit as i64)
            .push(" OFFSET ")
            .push_bind(pagination.offset as i64);
        let recipes = data_query
            .build_query_as::<PipelineRecipe>()
            .fetch_all(&self.pool)
            .await?;

        Ok((recipes, total))
    }

    /// Stored pipeline owners referencing every preset or workflow name, in
    /// one pass. Includes owners being removed, matching `PRESET_IN_USE`.
    pub async fn step_users_by_name(
        &self,
        step: StepRef,
    ) -> Result<HashMap<String, Vec<StepUser>>> {
        let mut conn = self.pool.acquire().await?;
        Ok(step_users_by_name(&mut conn, step, Owners::All).await?)
    }

    /// Stored pipeline owners referencing one preset or workflow.
    pub async fn step_users(&self, step: StepRef, id: &str, name: &str) -> Result<Vec<StepUser>> {
        let mut conn = self.pool.acquire().await?;
        Ok(step_users(&mut conn, step, id, name, Owners::All).await?)
    }

    /// Every stored pipeline: the three pipeline slots of the global,
    /// platform and template configs, a template's per-platform overrides
    /// (named `template (platform)`), a streamer's own slots, and every
    /// workflow. Streamers, templates and workflows being removed are left
    /// out, as are empty pipelines.
    pub async fn list_stored_pipelines(&self) -> Result<Vec<StoredPipeline>> {
        type Row = (
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT 'global', id, 'Global', pipeline, paired_segment_pipeline, session_complete_pipeline, NULL FROM global_config \
             UNION ALL SELECT 'platform', id, platform_name, pipeline, paired_segment_pipeline, session_complete_pipeline, NULL FROM platform_config \
             UNION ALL SELECT 'template', id, name, pipeline, paired_segment_pipeline, session_complete_pipeline, platform_overrides FROM template_config \
                 WHERE NOT EXISTS(SELECT 1 FROM retirement_config_deletions r WHERE r.kind = 'template' AND r.config_id = template_config.id) \
             UNION ALL SELECT 'streamer', id, name, NULL, NULL, NULL, streamer_specific_config FROM streamers WHERE deleted_at IS NULL \
             UNION ALL SELECT 'workflow', id, name, dag_definition, NULL, NULL, NULL FROM pipeline_presets \
                 WHERE NOT EXISTS(SELECT 1 FROM retirement_config_deletions r WHERE r.kind = 'pipeline_preset' AND r.config_id = pipeline_presets.id) \
             ORDER BY 1, 3, 2",
        )
        .fetch_all(&self.pool)
        .await?;

        let parse = |text: Option<String>| {
            text.and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        };
        let mut pipelines = Vec::new();
        for (kind, id, name, segment, paired, session, nested) in rows {
            let mut stored = StoredPipelines {
                pipelines: &mut pipelines,
                id: &id,
                platform: None,
            };
            match kind.as_str() {
                "workflow" => {
                    if let Some(value) = parse(segment) {
                        stored.push(PipelineScopeKind::Workflow, name, None, value);
                    }
                }
                "streamer" => {
                    if let Some(config) = parse(nested) {
                        stored.push_fields(PipelineScopeKind::Streamer, &name, &config);
                    }
                }
                _ => {
                    let scope_kind = match kind.as_str() {
                        "global" => PipelineScopeKind::Global,
                        "platform" => PipelineScopeKind::Platform,
                        _ => PipelineScopeKind::Template,
                    };
                    let columns = [segment, paired, session];
                    for ((_, stage), column) in STAGE_FIELDS.into_iter().zip(columns) {
                        if let Some(value) = parse(column) {
                            stored.push(scope_kind, name.clone(), Some(stage), value);
                        }
                    }
                    if let Some(serde_json::Value::Object(platforms)) = parse(nested) {
                        for (platform, config) in &platforms {
                            let scope_name = format!("{name} ({platform})");
                            StoredPipelines {
                                pipelines: &mut *stored.pipelines,
                                id: &id,
                                platform: Some(platform),
                            }
                            .push_fields(
                                scope_kind,
                                &scope_name,
                                config,
                            );
                        }
                    }
                }
            }
        }
        Ok(pipelines)
    }
}
