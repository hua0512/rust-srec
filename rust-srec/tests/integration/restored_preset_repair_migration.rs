use std::collections::BTreeMap;

use serde_json::Value;
use sqlx::{SqlitePool, migrate::Migrator, sqlite::SqlitePoolOptions};

/// The first migration that replaced shipped values.
const FIRST_REPAIR: i64 = 20261224130000;
const VERSION: i64 = 20261228140000;
static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn migrated_before(version: i64) -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let earlier = MIGRATOR
        .iter()
        .filter(|migration| migration.version < version)
        .cloned()
        .collect::<Vec<_>>();
    Migrator::with_migrations(earlier).run(&pool).await.unwrap();
    pool
}

async fn rows(pool: &SqlitePool, query: &'static str) -> BTreeMap<String, String> {
    sqlx::query_as::<_, (String, String)>(query)
        .fetch_all(pool)
        .await
        .unwrap()
        .into_iter()
        .collect()
}

/// Every preset and workflow by content, and the burn-in workflow of each
/// recipe.
async fn stored(pool: &SqlitePool) -> BTreeMap<String, Value> {
    let documents = rows(
        pool,
        "SELECT id, config FROM job_presets
         UNION ALL SELECT id, dag_definition FROM pipeline_presets",
    )
    .await
    .into_iter()
    .map(|(id, raw)| (id, serde_json::from_str(&raw).unwrap_or(Value::Null)));
    let recipes = rows(
        pool,
        "SELECT id, COALESCE(paired_workflow, '') FROM pipeline_recipes",
    )
    .await
    .into_iter()
    .map(|(id, workflow)| (id, Value::String(workflow)));
    documents.chain(recipes).collect()
}

/// Writes every preset and workflow the way a restored backup does, with its
/// keys in alphabetical order.
async fn restore_backup(pool: &SqlitePool) {
    for (read, write) in [
        (
            "SELECT id, config FROM job_presets",
            "UPDATE job_presets SET config = ? WHERE id = ?",
        ),
        (
            "SELECT id, dag_definition FROM pipeline_presets",
            "UPDATE pipeline_presets SET dag_definition = ? WHERE id = ?",
        ),
    ] {
        for (id, raw) in rows(pool, read).await {
            let sorted = serde_json::from_str::<Value>(&raw).unwrap().to_string();
            sqlx::query(write)
                .bind(sorted)
                .bind(id)
                .execute(pool)
                .await
                .unwrap();
        }
    }
}

#[tokio::test]
async fn upgrade_leaves_a_restored_database_with_the_presets_of_any_other() {
    let untouched = migrated_before(FIRST_REPAIR).await;
    MIGRATOR.run(&untouched).await.unwrap();
    let expected = stored(&untouched).await;

    for edit in [
        "SELECT 1",
        // What the first versions shipped.
        r#"UPDATE job_presets
           SET config = '{"args":["-i","{input}","-c","copy","{output}"],"command":"ffmpeg","timeout_secs":3600,"working_dir":null}'
           WHERE id = 'preset-default-custom-ffmpeg'"#,
    ] {
        let restored = migrated_before(FIRST_REPAIR).await;
        sqlx::raw_sql(edit).execute(&restored).await.unwrap();
        restore_backup(&restored).await;
        MIGRATOR.run(&restored).await.unwrap();
        for (id, value) in stored(&restored).await {
            assert_eq!(value, expected[&id], "{id}");
        }
    }
}

#[tokio::test]
async fn upgrade_keeps_what_somebody_edited_or_is_deleting() {
    // The shipped values again, each with one difference.
    let pool = migrated_before(VERSION).await;
    sqlx::raw_sql(
        r#"UPDATE job_presets SET config = '{"operation":"copy","remote":"remote:","remote_path":"/uploads/{streamer}/{date}","delete_after":false,"bandwidth_limit":"1M"}'
           WHERE id = 'preset-default-upload';
           UPDATE job_presets SET config = '{"title":"{title}","artist":"{streamer}","date":"{date}"}'
           WHERE id = 'preset-default-metadata';
           UPDATE job_presets SET config = 'broken' WHERE id = 'preset-default-upload-delete';
           UPDATE job_presets SET config = '{"command":"echo {input}","scan_extension":"mp4"}'
           WHERE id = 'preset-default-execute';
           UPDATE job_presets SET config = '{"command":"ffmpeg -i \"{input}\" -c copy \"{output}\""}'
           WHERE id = 'preset-default-custom-ffmpeg';
           INSERT INTO retirement_config_deletions(kind, config_id)
           VALUES ('job_preset', 'preset-default-custom-ffmpeg');
           UPDATE job_presets SET config = json_set(config, '$.crf', 18) WHERE name = 'compress_fast';
           UPDATE pipeline_presets SET dag_definition = '{"name":"Archive to Cloud","steps":[{"id":"compress","step":{"type":"preset","name":"compress_fast"},"depends_on":[]},{"id":"upload","step":{"type":"preset","name":"upload"},"depends_on":["compress"]},{"id":"delete","step":{"type":"preset","name":"delete_source"},"depends_on":["upload"]}]}'
           WHERE id = 'pipeline-archive';
           UPDATE pipeline_presets SET dag_definition = '{"name":"Merge Parts","steps":[{"id":"merge","step":{"type":"preset","name":"mine"},"depends_on":[]}]}'
           WHERE id = 'pipeline-recipe-merge-mp4';"#,
    )
    .execute(&pool)
    .await
    .unwrap();
    let before = stored(&pool).await;

    MIGRATOR.run(&pool).await.unwrap();

    assert_eq!(stored(&pool).await, before);
    let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM retirement_config_deletions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(pending, 1);
}
