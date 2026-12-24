use sqlx::{SqlitePool, migrate::Migrator, sqlite::SqlitePoolOptions};

const VERSION: i64 = 20261224130000;
static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Upgrades a database on which `edit` ran, and returns the first step of
/// "Merge Parts".
async fn upgraded_step(edit: &'static str) -> (SqlitePool, serde_json::Value) {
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
    let definition: String = sqlx::query_scalar(
        "SELECT dag_definition FROM pipeline_presets WHERE id = 'pipeline-recipe-merge-mp4'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let definition: serde_json::Value = serde_json::from_str(&definition).unwrap();
    (pool, definition["steps"][0]["step"].clone())
}

#[tokio::test]
async fn upgrade_makes_the_untouched_merge_recipe_write_mp4() {
    let (_, step) = upgraded_step("SELECT 1").await;
    assert_eq!(step["processor"], "merge");
    assert_eq!(step["config"]["format"], "mp4");
}

#[tokio::test]
async fn upgrade_keeps_an_edited_merge_preset_and_a_pending_deletion() {
    let preset = serde_json::json!({ "type": "preset", "name": "merge" });
    let (_, step) =
        upgraded_step(r#"UPDATE job_presets SET config = '{"format":"mkv"}' WHERE name = 'merge'"#)
            .await;
    assert_eq!(step, preset);

    let (pool, step) = upgraded_step(
        "INSERT INTO retirement_config_deletions(kind, config_id)
         VALUES ('pipeline_preset', 'pipeline-recipe-merge-mp4')",
    )
    .await;
    assert_eq!(step, preset);
    let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM retirement_config_deletions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(pending, 1);
}
