//! Job Preset repository.

mod writes;
pub use writes::{import_job_preset, import_pipeline_preset, import_pipeline_recipe};

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::DbResult as Result;
use crate::models::JobPreset;
use async_trait::async_trait;
use sqlx::SqlitePool;
use srec_core::CoreError;
pub use srec_core::domain::step_routes::summarize_users;
use srec_core::domain::step_routes::{Layout, pipeline_steps_mut};
pub use srec_core::domain::step_routes::{PresetChange, StepRef, StepUser, StepUserKind};

fn step_ref_table(step: StepRef) -> &'static str {
    super::config_retirement::RetiredConfigKind::from(step).table()
}

/// Which stored pipelines count as users of a step.
#[derive(Clone, Copy)]
pub enum Owners {
    /// Every stored pipeline. Streamers and definitions being removed still
    /// run the pipelines owed to their last session; their labels say so.
    All,
    /// Pipelines that stay once removals settle. Owners being removed are
    /// left out: retirement keeps definitions for them until they finish
    /// (`config_retirement::delete_or_defer`).
    Kept,
}

fn is_self_reference(step: StepRef, id: &str, user: &StepUser) -> bool {
    matches!(step, StepRef::Workflow) && user.kind == StepUserKind::Workflow && user.id == id
}

fn referenced_step_name(step_value: &serde_json::Value, step: StepRef) -> Option<&str> {
    (step_value.get("type").and_then(serde_json::Value::as_str) == Some(step.tag()))
        .then(|| step_value.get("name").and_then(serde_json::Value::as_str))
        .flatten()
}

async fn recipe_workflow_refs(
    conn: &mut sqlx::SqliteConnection,
) -> std::result::Result<Vec<(StepUser, [Option<String>; 3])>, sqlx::Error> {
    type Row = (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, name, segment_workflow, paired_workflow, session_workflow \
         FROM pipeline_recipes ORDER BY name, id",
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, seg, paired, session)| {
            (
                StepUser {
                    kind: StepUserKind::Recipe,
                    id,
                    name,
                    removing: false,
                },
                [seg, paired, session],
            )
        })
        .collect())
}

/// The stored pipeline owners that name the `step` definition `id` called
/// `name`. A workflow does not count as its own user.
pub async fn step_users(
    conn: &mut sqlx::SqliteConnection,
    step: StepRef,
    id: &str,
    name: &str,
    owners: Owners,
) -> std::result::Result<Vec<StepUser>, sqlx::Error> {
    let mut users: Vec<StepUser> = pipeline_owners(conn, owners)
        .await?
        .into_iter()
        .filter(|owner| !is_self_reference(step, id, &owner.user))
        .filter_map(|mut owner| {
            owner
                .documents
                .iter_mut()
                .any(|(layout, document)| {
                    pipeline_steps_mut(document, *layout)
                        .into_iter()
                        .any(|step_value| referenced_step_name(step_value, step) == Some(name))
                })
                .then_some(owner.user)
        })
        .collect();
    if matches!(step, StepRef::Workflow) {
        for (user, stages) in recipe_workflow_refs(conn).await? {
            if stages.iter().flatten().any(|wf| wf == name) {
                users.push(user);
            }
        }
    }
    Ok(users)
}

/// Every referenced `step` name mapped to the stored pipeline owners that name
/// it, scanned in a single pass. Use [`users_for_step`] to read one entry with
/// workflow self-references excluded.
pub async fn step_users_by_name(
    conn: &mut sqlx::SqliteConnection,
    step: StepRef,
    owners: Owners,
) -> std::result::Result<HashMap<String, Vec<StepUser>>, sqlx::Error> {
    let mut by_name: HashMap<String, Vec<StepUser>> = HashMap::new();
    for mut owner in pipeline_owners(conn, owners).await? {
        let mut names = HashSet::new();
        for (layout, document) in &mut owner.documents {
            for step_value in pipeline_steps_mut(document, *layout) {
                if let Some(name) = referenced_step_name(step_value, step) {
                    names.insert(name.to_owned());
                }
            }
        }
        for name in names {
            by_name.entry(name).or_default().push(owner.user.clone());
        }
    }
    if matches!(step, StepRef::Workflow) {
        for (user, stages) in recipe_workflow_refs(conn).await? {
            let names: HashSet<String> = stages.into_iter().flatten().collect();
            for name in names {
                by_name.entry(name).or_default().push(user.clone());
            }
        }
    }
    Ok(by_name)
}

/// Look up the users of one `step` definition from a map built by
/// [`step_users_by_name`], excluding a workflow from counting as its own user.
pub fn users_for_step(
    by_name: &HashMap<String, Vec<StepUser>>,
    step: StepRef,
    id: &str,
    name: &str,
) -> Vec<StepUser> {
    by_name
        .get(name)
        .map(|users| {
            users
                .iter()
                .filter(|user| !is_self_reference(step, id, user))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// A stored configuration that keeps pipelines, with its documents that
/// hold them.
pub struct PipelineOwner {
    pub user: StepUser,
    pub documents: Vec<(Layout, serde_json::Value)>,
}

/// Every stored pipeline owner `owners` covers, ordered by kind, then name.
/// A document that is not JSON holds no steps.
pub async fn pipeline_owners(
    conn: &mut sqlx::SqliteConnection,
    owners: Owners,
) -> std::result::Result<Vec<PipelineOwner>, sqlx::Error> {
    const TEMPLATE_REMOVING: &str = "EXISTS(SELECT 1 FROM retirement_config_deletions r WHERE r.kind = 'template' AND r.config_id = template_config.id)";
    const WORKFLOW_REMOVING: &str = "EXISTS(SELECT 1 FROM retirement_config_deletions r WHERE r.kind = 'pipeline_preset' AND r.config_id = pipeline_presets.id)";
    const STREAMER_REMOVING: &str = "deleted_at IS NOT NULL";
    let kept = |removing: &str| match owners {
        Owners::All => "1".to_owned(),
        Owners::Kept => format!("NOT {removing}"),
    };
    let query = format!(
        "SELECT 'global', '', '', 0, pipeline, session_complete_pipeline, paired_segment_pipeline, NULL FROM global_config \
         UNION ALL SELECT 'platform', id, platform_name, 0, pipeline, session_complete_pipeline, paired_segment_pipeline, NULL FROM platform_config \
         UNION ALL SELECT 'template', id, name, {TEMPLATE_REMOVING}, pipeline, session_complete_pipeline, paired_segment_pipeline, platform_overrides FROM template_config WHERE {kept_template} \
         UNION ALL SELECT 'streamer', id, name, {STREAMER_REMOVING}, streamer_specific_config, NULL, NULL, NULL FROM streamers WHERE {kept_streamer} \
         UNION ALL SELECT 'workflow', id, name, {WORKFLOW_REMOVING}, dag_definition, NULL, NULL, NULL FROM pipeline_presets WHERE {kept_workflow} \
         ORDER BY 1, 3, 2",
        kept_template = kept(TEMPLATE_REMOVING),
        kept_streamer = kept(STREAMER_REMOVING),
        kept_workflow = kept(WORKFLOW_REMOVING),
    );
    type Row = (
        String,
        String,
        String,
        bool,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(query))
        .fetch_all(conn)
        .await?;
    rows.into_iter()
        .map(|(raw_kind, id, name, removing, a, b, c, d)| {
            let kind = StepUserKind::parse(&raw_kind).ok_or_else(|| {
                sqlx::Error::Decode(format!("unknown step user kind: {raw_kind:?}").into())
            })?;
            // The first column is a streamer's config or a pipeline; a
            // template's fourth holds its platform overrides.
            let first = match kind {
                StepUserKind::Streamer => Layout::Config,
                _ => Layout::Pipeline,
            };
            let layouts = [first, Layout::Pipeline, Layout::Pipeline, Layout::Overrides];
            Ok(PipelineOwner {
                user: StepUser {
                    kind,
                    id,
                    name,
                    removing,
                },
                documents: layouts
                    .into_iter()
                    .zip([a, b, c, d])
                    .filter_map(|(layout, text)| Some((layout, serde_json::from_str(&text?).ok()?)))
                    .collect(),
            })
        })
        .collect()
}

/// Fail with [`CoreError::PresetInUse`] if a stored pipeline names the
/// `step` definition `id` called `name`.
async fn ensure_unused(
    conn: &mut sqlx::SqliteConnection,
    step: StepRef,
    id: &str,
    name: &str,
    change: PresetChange,
) -> Result<()> {
    let users = step_users(conn, step, id, name, Owners::All).await?;
    if users.is_empty() {
        return Ok(());
    }
    Err(crate::DbError::Core(CoreError::PresetInUse {
        change,
        kind: step,
        name: name.to_string(),
        users,
    }))
}

async fn stored_name(
    conn: &mut sqlx::SqliteConnection,
    step: StepRef,
    id: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT name FROM {} WHERE id = ?",
        step_ref_table(step)
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?)
}

/// Delete the `step` definition `id` unless a stored pipeline names it.
/// The check and the delete share one immediate write transaction.
async fn delete_unused(write_pool: &SqlitePool, step: StepRef, id: &str) -> Result<()> {
    let mut tx = crate::begin_immediate(write_pool).await?;
    let Some(name) = stored_name(&mut tx, step, id).await? else {
        return Ok(());
    };
    ensure_unused(&mut tx, step, id, &name, PresetChange::Delete).await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DELETE FROM {} WHERE id = ?",
        step_ref_table(step)
    )))
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Fail with [`CoreError::PresetInUse`] if renaming the `step` definition
/// `id` to `new_name` would leave a stored pipeline naming nothing.
async fn ensure_rename_allowed(
    conn: &mut sqlx::SqliteConnection,
    step: StepRef,
    id: &str,
    new_name: &str,
) -> Result<()> {
    match stored_name(conn, step, id).await? {
        Some(name) if name != new_name => {
            ensure_unused(conn, step, id, &name, PresetChange::Rename).await
        }
        _ => Ok(()),
    }
}

/// Repository for managing job presets.
#[async_trait]
pub trait JobPresetRepository: Send + Sync {
    /// Get a preset by ID.
    async fn get_preset(&self, id: &str) -> Result<Option<JobPreset>>;

    /// Get a preset by name.
    async fn get_preset_by_name(&self, name: &str) -> Result<Option<JobPreset>>;

    /// Check if a preset name exists (optionally excluding a specific ID).
    async fn name_exists(&self, name: &str, exclude_id: Option<&str>) -> Result<bool>;

    /// List all presets.
    async fn list_presets(&self) -> Result<Vec<JobPreset>>;

    /// List presets filtered by category.
    async fn list_presets_by_category(&self, category: Option<&str>) -> Result<Vec<JobPreset>>;

    /// List all unique categories.
    async fn list_categories(&self) -> Result<Vec<String>>;

    /// Create a new preset.
    async fn create_preset(&self, preset: &JobPreset) -> Result<()>;

    /// Update an existing preset. Fails with [`CoreError::PresetInUse`]
    /// when it renames a preset a stored pipeline references by name.
    async fn update_preset(&self, preset: &JobPreset) -> Result<()>;

    /// Delete a preset. Fails with [`CoreError::PresetInUse`] while a
    /// stored pipeline references it by name.
    async fn delete_preset(&self, id: &str) -> Result<()>;
}

/// SQLite implementation of JobPresetRepository.
pub struct SqliteJobPresetRepository {
    pool: Arc<SqlitePool>,
    write_pool: Arc<SqlitePool>,
}

impl SqliteJobPresetRepository {
    /// Create a new SqliteJobPresetRepository.
    pub fn new(pool: Arc<SqlitePool>, write_pool: Arc<SqlitePool>) -> Self {
        Self { pool, write_pool }
    }
}

#[async_trait]
impl JobPresetRepository for SqliteJobPresetRepository {
    async fn get_preset(&self, id: &str) -> Result<Option<JobPreset>> {
        let preset = sqlx::query_as::<_, JobPreset>(
            r#"
            SELECT * FROM job_presets WHERE id = $1
            "#,
        )
        .bind(id)
        .fetch_optional(&*self.pool)
        .await?;

        Ok(preset)
    }

    async fn get_preset_by_name(&self, name: &str) -> Result<Option<JobPreset>> {
        let preset = sqlx::query_as::<_, JobPreset>(
            r#"
            SELECT * FROM job_presets WHERE name = $1
            "#,
        )
        .bind(name)
        .fetch_optional(&*self.pool)
        .await?;

        Ok(preset)
    }

    async fn name_exists(&self, name: &str, exclude_id: Option<&str>) -> Result<bool> {
        let count: (i64,) = if let Some(id) = exclude_id {
            sqlx::query_as(
                r#"
                SELECT COUNT(*) FROM job_presets WHERE name = $1 AND id != $2
                "#,
            )
            .bind(name)
            .bind(id)
            .fetch_one(&*self.pool)
            .await?
        } else {
            sqlx::query_as(
                r#"
                SELECT COUNT(*) FROM job_presets WHERE name = $1
                "#,
            )
            .bind(name)
            .fetch_one(&*self.pool)
            .await?
        };

        Ok(count.0 > 0)
    }

    async fn list_presets(&self) -> Result<Vec<JobPreset>> {
        let presets = sqlx::query_as::<_, JobPreset>(
            r#"
            SELECT * FROM job_presets ORDER BY name
            "#,
        )
        .fetch_all(&*self.pool)
        .await?;

        Ok(presets)
    }

    async fn list_presets_by_category(&self, category: Option<&str>) -> Result<Vec<JobPreset>> {
        let presets = if let Some(cat) = category {
            sqlx::query_as::<_, JobPreset>(
                r#"
                SELECT * FROM job_presets WHERE category = $1 ORDER BY name
                "#,
            )
            .bind(cat)
            .fetch_all(&*self.pool)
            .await?
        } else {
            sqlx::query_as::<_, JobPreset>(
                r#"
                SELECT * FROM job_presets ORDER BY name
                "#,
            )
            .fetch_all(&*self.pool)
            .await?
        };

        Ok(presets)
    }

    async fn list_categories(&self) -> Result<Vec<String>> {
        let categories: Vec<(String,)> = sqlx::query_as(
            r#"
            SELECT DISTINCT category FROM job_presets WHERE category IS NOT NULL ORDER BY category
            "#,
        )
        .fetch_all(&*self.pool)
        .await?;

        Ok(categories.into_iter().map(|(c,)| c).collect())
    }

    async fn create_preset(&self, preset: &JobPreset) -> Result<()> {
        writes::write_job_preset(
            &mut *self.write_pool.acquire().await?,
            preset,
            super::row_write::WriteMode::Insert,
            preset.updated_at.as_millisecond(),
        )
        .await?;

        Ok(())
    }

    async fn update_preset(&self, preset: &JobPreset) -> Result<()> {
        let updated_at = crate::time::now_ms();
        let mut tx = crate::begin_immediate(&self.write_pool).await?;
        ensure_rename_allowed(&mut tx, StepRef::JobPreset, &preset.id, &preset.name).await?;
        writes::write_job_preset(
            &mut tx,
            preset,
            super::row_write::WriteMode::Update,
            updated_at,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn delete_preset(&self, id: &str) -> Result<()> {
        delete_unused(&self.write_pool, StepRef::JobPreset, id).await
    }
}

// ============================================================================
// Pipeline Preset Repository
// ============================================================================

use crate::models::PipelinePreset;

/// Repository for managing pipeline presets (workflow sequences).
#[async_trait]
pub trait PipelinePresetRepository: Send + Sync {
    /// List all pipeline presets.
    async fn list_pipeline_presets(&self) -> Result<Vec<PipelinePreset>>;

    /// Get a pipeline preset by ID.
    async fn get_pipeline_preset(&self, id: &str) -> Result<Option<PipelinePreset>>;

    /// Get a pipeline preset by name.
    async fn get_pipeline_preset_by_name(&self, name: &str) -> Result<Option<PipelinePreset>>;

    /// Create a new pipeline preset.
    async fn create_pipeline_preset(&self, preset: &PipelinePreset) -> Result<()>;

    /// Update an existing pipeline preset. Fails with
    /// [`CoreError::PresetInUse`] when it renames a workflow a stored
    /// pipeline references by name.
    async fn update_pipeline_preset(&self, preset: &PipelinePreset) -> Result<()>;

    /// Delete a pipeline preset. Fails with [`CoreError::PresetInUse`]
    /// while a stored pipeline references it by name.
    async fn delete_pipeline_preset(&self, id: &str) -> Result<()>;
}

/// SQLite implementation of PipelinePresetRepository.
pub struct SqlitePipelinePresetRepository {
    pool: Arc<SqlitePool>,
    write_pool: Arc<SqlitePool>,
}

impl SqlitePipelinePresetRepository {
    /// Create a new SqlitePipelinePresetRepository.
    pub fn new(pool: Arc<SqlitePool>, write_pool: Arc<SqlitePool>) -> Self {
        Self { pool, write_pool }
    }
}

#[async_trait]
impl PipelinePresetRepository for SqlitePipelinePresetRepository {
    async fn list_pipeline_presets(&self) -> Result<Vec<PipelinePreset>> {
        let presets = sqlx::query_as::<_, PipelinePreset>(
            r#"
            SELECT * FROM pipeline_presets ORDER BY name
            "#,
        )
        .fetch_all(&*self.pool)
        .await?;

        Ok(presets)
    }

    async fn get_pipeline_preset(&self, id: &str) -> Result<Option<PipelinePreset>> {
        let preset = sqlx::query_as::<_, PipelinePreset>(
            r#"
            SELECT * FROM pipeline_presets WHERE id = $1
            "#,
        )
        .bind(id)
        .fetch_optional(&*self.pool)
        .await?;

        Ok(preset)
    }

    async fn get_pipeline_preset_by_name(&self, name: &str) -> Result<Option<PipelinePreset>> {
        let preset = sqlx::query_as::<_, PipelinePreset>(
            r#"
            SELECT * FROM pipeline_presets WHERE name = $1
            "#,
        )
        .bind(name)
        .fetch_optional(&*self.pool)
        .await?;

        Ok(preset)
    }

    async fn create_pipeline_preset(&self, preset: &PipelinePreset) -> Result<()> {
        writes::write_pipeline_preset(
            &mut *self.write_pool.acquire().await?,
            preset,
            super::row_write::WriteMode::Insert,
            preset.updated_at.as_millisecond(),
        )
        .await?;

        Ok(())
    }

    async fn update_pipeline_preset(&self, preset: &PipelinePreset) -> Result<()> {
        let updated_at = crate::time::now_ms();
        let mut tx = crate::begin_immediate(&self.write_pool).await?;
        ensure_rename_allowed(&mut tx, StepRef::Workflow, &preset.id, &preset.name).await?;
        writes::write_pipeline_preset(
            &mut tx,
            preset,
            super::row_write::WriteMode::Update,
            updated_at,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn delete_pipeline_preset(&self, id: &str) -> Result<()> {
        delete_unused(&self.write_pool, StepRef::Workflow, id).await
    }
}

// ============================================================================
// Pipeline Recipe Repository
// ============================================================================

use crate::models::PipelineRecipe;

/// Deduplicated configuration owners (streamers, templates, platforms, global)
/// referencing any of a recipe's stage workflows.
pub fn users_for_recipe(
    workflow_users_by_name: &HashMap<String, Vec<StepUser>>,
    recipe: &PipelineRecipe,
) -> Vec<StepUser> {
    let mut seen: HashSet<(StepUserKind, String)> = HashSet::new();
    let mut users = Vec::new();
    for wf_name in recipe.workflow_names() {
        if let Some(wf_users) = workflow_users_by_name.get(wf_name) {
            for user in wf_users {
                // Only configuration scopes count as recipe adopters; other workflows
                // and recipes referencing a shared stage workflow do not.
                if matches!(user.kind, StepUserKind::Workflow | StepUserKind::Recipe) {
                    continue;
                }
                if seen.insert((user.kind, user.id.clone())) {
                    users.push(user.clone());
                }
            }
        }
    }
    users
}

/// Repository for managing pipeline recipes (multi-stage outcome bundles).
#[async_trait]
pub trait PipelineRecipeRepository: Send + Sync {
    /// List all pipeline recipes ordered by name.
    async fn list_recipes(&self) -> Result<Vec<PipelineRecipe>>;

    /// Get a pipeline recipe by ID.
    async fn get_recipe(&self, id: &str) -> Result<Option<PipelineRecipe>>;

    /// Get a pipeline recipe by name.
    async fn get_recipe_by_name(&self, name: &str) -> Result<Option<PipelineRecipe>>;

    /// Create a new pipeline recipe.
    async fn create_recipe(&self, recipe: &PipelineRecipe) -> Result<()>;

    /// Update an existing pipeline recipe.
    async fn update_recipe(&self, recipe: &PipelineRecipe) -> Result<()>;

    /// Delete a pipeline recipe by ID.
    async fn delete_recipe(&self, id: &str) -> Result<()>;
}

/// SQLite implementation of [`PipelineRecipeRepository`].
pub struct SqlitePipelineRecipeRepository {
    pool: Arc<SqlitePool>,
    write_pool: Arc<SqlitePool>,
}

impl SqlitePipelineRecipeRepository {
    /// Create a new `SqlitePipelineRecipeRepository`.
    pub fn new(pool: Arc<SqlitePool>, write_pool: Arc<SqlitePool>) -> Self {
        Self { pool, write_pool }
    }
}

#[async_trait]
impl PipelineRecipeRepository for SqlitePipelineRecipeRepository {
    async fn list_recipes(&self) -> Result<Vec<PipelineRecipe>> {
        let recipes =
            sqlx::query_as::<_, PipelineRecipe>("SELECT * FROM pipeline_recipes ORDER BY name")
                .fetch_all(&*self.pool)
                .await?;
        Ok(recipes)
    }

    async fn get_recipe(&self, id: &str) -> Result<Option<PipelineRecipe>> {
        let recipe =
            sqlx::query_as::<_, PipelineRecipe>("SELECT * FROM pipeline_recipes WHERE id = $1")
                .bind(id)
                .fetch_optional(&*self.pool)
                .await?;
        Ok(recipe)
    }

    async fn get_recipe_by_name(&self, name: &str) -> Result<Option<PipelineRecipe>> {
        let recipe =
            sqlx::query_as::<_, PipelineRecipe>("SELECT * FROM pipeline_recipes WHERE name = $1")
                .bind(name)
                .fetch_optional(&*self.pool)
                .await?;
        Ok(recipe)
    }

    async fn create_recipe(&self, recipe: &PipelineRecipe) -> Result<()> {
        let mut tx = crate::begin_immediate(&self.write_pool).await?;
        writes::write_pipeline_recipe(
            &mut tx,
            recipe,
            super::row_write::WriteMode::Insert,
            recipe.updated_at.as_millisecond(),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn update_recipe(&self, recipe: &PipelineRecipe) -> Result<()> {
        let mut tx = crate::begin_immediate(&self.write_pool).await?;
        writes::write_pipeline_recipe(
            &mut tx,
            recipe,
            super::row_write::WriteMode::Update,
            recipe.updated_at.as_millisecond(),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn delete_recipe(&self, id: &str) -> Result<()> {
        let result = sqlx::query("DELETE FROM pipeline_recipes WHERE id = $1")
            .bind(id)
            .execute(&*self.write_pool)
            .await?;
        if result.rows_affected() == 0 {
            return Err(crate::DbError::not_found("Pipeline recipe", id));
        }
        Ok(())
    }
}
