use serde_json::{Value, json};
use sqlx::{SqlitePool, migrate::Migrator, sqlite::SqlitePoolOptions};

const VERSION: i64 = 20261227120000;
static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Upgrades a database on which `edit` ran.
async fn upgraded(edit: &'static str) -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let previous = Migrator::with_migrations(
        MIGRATOR
            .iter()
            .filter(|migration| migration.version < VERSION)
            .cloned()
            .collect::<Vec<_>>(),
    );
    previous.run(&pool).await.unwrap();
    sqlx::raw_sql(edit).execute(&pool).await.unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    pool
}

async fn stored(pool: &SqlitePool, query: &'static str, id: &str) -> Value {
    let raw: String = sqlx::query_scalar(query)
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    serde_json::from_str(&raw).unwrap()
}

async fn preset(pool: &SqlitePool, id: &str) -> Value {
    stored(pool, "SELECT config FROM job_presets WHERE id = ?", id).await
}

async fn workflow_steps(pool: &SqlitePool, id: &str) -> Vec<Value> {
    let query = "SELECT dag_definition FROM pipeline_presets WHERE id = ?";
    let definition = stored(pool, query, id).await;
    definition["steps"].as_array().unwrap().clone()
}

#[tokio::test]
async fn upgrade_repairs_the_shipped_presets_and_workflows() {
    let pool = upgraded("SELECT 1").await;

    let destination = json!("remote:/uploads/{streamer}/%Y-%m-%d");
    for (id, operation) in [
        ("preset-default-upload", "copy"),
        ("preset-default-upload-delete", "move"),
    ] {
        let config = preset(&pool, id).await;
        assert_eq!(config["destination_root"], destination, "{id}");
        assert_eq!(config["operation"], operation, "{id}");
    }
    assert_eq!(
        preset(&pool, "preset-default-metadata").await["date"],
        "%Y-%m-%d"
    );

    let archive = workflow_steps(&pool, "pipeline-archive").await;
    assert_eq!(
        archive[0]["step"]["config"]["remove_input_on_success"],
        true
    );
    let suffixes: Vec<Value> = workflow_steps(&pool, "pipeline-preview-gallery")
        .await
        .iter()
        .map(|step| step["step"]["config"]["filename_suffix"].clone())
        .collect();
    assert_eq!(suffixes, ["_10s", "_30s", "_60s", "_120s"]);
}

#[tokio::test]
async fn upgrade_keeps_edited_presets_and_workflows_and_pending_deletions() {
    let pool = upgraded(
        r#"UPDATE job_presets SET config = '{"destination_root":"mine:/"}'
           WHERE id = 'preset-default-upload';
           UPDATE job_presets SET config = '{"video_codec":"h265"}' WHERE name = 'compress_fast';
           UPDATE pipeline_presets SET dag_definition = '{"name":"Mine","steps":[]}'
           WHERE id = 'pipeline-preview-gallery';
           INSERT INTO retirement_config_deletions(kind, config_id)
           VALUES ('job_preset', 'preset-default-upload-delete');"#,
    )
    .await;

    assert_eq!(
        preset(&pool, "preset-default-upload").await,
        json!({ "destination_root": "mine:/" })
    );
    assert_eq!(
        workflow_steps(&pool, "pipeline-archive").await[0]["step"],
        json!({ "type": "preset", "name": "compress_fast" })
    );
    assert!(
        workflow_steps(&pool, "pipeline-preview-gallery")
            .await
            .is_empty()
    );
    let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM retirement_config_deletions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(pending, 1);
}
