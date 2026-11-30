use super::super::proxies::{StepDocument, require_step_routes};
use super::super::row_write::{Mutation, RowWrite, WriteMode};
use crate::models::{JobPreset, PipelinePreset, PipelineRecipe};

pub async fn write_job_preset(
    connection: &mut sqlx::SqliteConnection,
    model: &JobPreset,
    mode: WriteMode,
    updated_at: i64,
) -> crate::DbResult<()> {
    require_step_routes(
        connection,
        &[StepDocument::PresetConfig {
            processor: &model.processor,
            config: &model.config,
        }],
    )
    .await?;
    let mutation = match mode {
        WriteMode::Insert => Mutation::Insert,
        WriteMode::Update => Mutation::Update,
        WriteMode::Import => Mutation::Upsert,
    };
    let mut row = RowWrite::new("job_presets", mutation, &model.id)?;
    row.field("name", &model.name, true)?;
    row.field("description", &model.description, true)?;
    row.field("category", &model.category, true)?;
    row.field("processor", &model.processor, true)?;
    row.field("config", &model.config, true)?;
    row.field("created_at", model.created_at.as_millisecond(), false)?;
    row.field("updated_at", updated_at, true)?;
    row.execute(connection).await.map_err(|error| {
        if super::super::is_sqlite_unique_violation(&error) {
            crate::DbError::conflict(format!(
                "A job preset with name '{}' already exists",
                model.name
            ))
        } else if matches!(
            &error,
            sqlx::Error::Database(db_err) if db_err.code().as_deref() == Some("1555")
        ) {
            crate::DbError::conflict(format!(
                "A job preset with id '{}' already exists",
                model.id
            ))
        } else {
            error.into()
        }
    })
}

pub async fn import_job_preset(
    connection: &mut sqlx::SqliteConnection,
    model: &JobPreset,
) -> crate::DbResult<()> {
    write_job_preset(
        connection,
        model,
        WriteMode::Import,
        model.updated_at.as_millisecond(),
    )
    .await
}

pub async fn write_pipeline_preset(
    connection: &mut sqlx::SqliteConnection,
    model: &PipelinePreset,
    mode: WriteMode,
    updated_at: i64,
) -> crate::DbResult<()> {
    require_step_routes(
        connection,
        &[StepDocument::Pipelines(
            srec_core::domain::step_routes::Layout::Pipeline,
            model.dag_definition.as_deref(),
        )],
    )
    .await?;
    let mutation = match mode {
        WriteMode::Insert => Mutation::Insert,
        WriteMode::Update => Mutation::Update,
        WriteMode::Import => Mutation::Upsert,
    };
    let mut row = RowWrite::new("pipeline_presets", mutation, &model.id)?;
    row.field("name", &model.name, true)?;
    row.field("description", &model.description, true)?;
    row.field("dag_definition", &model.dag_definition, true)?;
    row.field("pipeline_type", &model.pipeline_type, true)?;
    row.field("created_at", model.created_at.as_millisecond(), false)?;
    row.field("updated_at", updated_at, true)?;
    row.execute(connection).await.map_err(|error| {
        if super::super::is_sqlite_unique_violation(&error) {
            crate::DbError::conflict(format!(
                "A pipeline preset with name '{}' already exists",
                model.name
            ))
        } else {
            error.into()
        }
    })
}

pub async fn import_pipeline_preset(
    connection: &mut sqlx::SqliteConnection,
    model: &PipelinePreset,
) -> crate::DbResult<()> {
    write_pipeline_preset(
        connection,
        model,
        WriteMode::Import,
        model.updated_at.as_millisecond(),
    )
    .await
}

pub async fn write_pipeline_recipe(
    connection: &mut sqlx::SqliteConnection,
    model: &PipelineRecipe,
    mode: WriteMode,
    updated_at: i64,
) -> crate::DbResult<()> {
    model.validate()?;
    if matches!(mode, WriteMode::Update) {
        let row_exists: Option<String> =
            sqlx::query_scalar("SELECT id FROM pipeline_recipes WHERE id = ?")
                .bind(&model.id)
                .fetch_optional(&mut *connection)
                .await?;
        if row_exists.is_none() {
            return Err(crate::DbError::not_found("Pipeline recipe", &model.id));
        }
    }
    for workflow_name in model.workflow_names() {
        let exists: Option<String> =
            sqlx::query_scalar("SELECT id FROM pipeline_presets WHERE name = ?")
                .bind(workflow_name)
                .fetch_optional(&mut *connection)
                .await?;
        if exists.is_none() {
            return Err(crate::DbError::validation(format!(
                "Referenced workflow '{workflow_name}' does not exist"
            )));
        }
    }
    let mutation = match mode {
        WriteMode::Insert => Mutation::Insert,
        WriteMode::Update => Mutation::Update,
        WriteMode::Import => Mutation::Upsert,
    };
    let mut row = RowWrite::new("pipeline_recipes", mutation, &model.id)?;
    row.field("name", &model.name, true)?;
    row.field("description", &model.description, true)?;
    row.field("segment_workflow", &model.segment_workflow, true)?;
    row.field("paired_workflow", &model.paired_workflow, true)?;
    row.field("session_workflow", &model.session_workflow, true)?;
    row.field("requires_danmu", model.requires_danmu, true)?;
    row.field("created_at", model.created_at.as_millisecond(), false)?;
    row.field("updated_at", updated_at, true)?;
    row.execute(connection).await.map_err(|error| {
        if super::super::is_sqlite_unique_violation(&error) {
            crate::DbError::conflict(format!(
                "A pipeline recipe with name '{}' already exists",
                model.name
            ))
        } else {
            error.into()
        }
    })
}

pub async fn import_pipeline_recipe(
    connection: &mut sqlx::SqliteConnection,
    model: &PipelineRecipe,
) -> crate::DbResult<()> {
    write_pipeline_recipe(
        connection,
        model,
        WriteMode::Import,
        model.updated_at.as_millisecond(),
    )
    .await
}
