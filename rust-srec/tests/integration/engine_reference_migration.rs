use sqlx::{SqlitePool, migrate::Migrator, sqlite::SqlitePoolOptions};

const VERSION: i64 = 20261224120000;
static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn previous_schema() -> SqlitePool {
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
    // `mesio` is also an engine type, and `other-id` is another engine's id.
    sqlx::raw_sql(
        "INSERT INTO engine_configuration(id, name, engine_type, config) VALUES
            ('custom-id', 'Custom engine', 'FFMPEG', '{}'),
            ('type-id', 'mesio', 'FFMPEG', '{}'),
            ('other-id', 'Other engine', 'FFMPEG', '{}'),
            ('shadow-id', 'other-id', 'FFMPEG', '{}');",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool
}

async fn text(pool: &SqlitePool, query: &'static str) -> String {
    sqlx::query_scalar(query).fetch_one(pool).await.unwrap()
}

#[tokio::test]
async fn upgrade_replaces_engine_names_with_ids_in_every_setting() {
    let pool = previous_schema().await;
    sqlx::raw_sql(
        r#"UPDATE global_config SET default_download_engine = 'Custom engine';
        UPDATE platform_config SET download_engine = 'Custom engine' WHERE id = 'platform-huya';
        INSERT INTO template_config(id, name, download_engine, created_at, updated_at)
            VALUES ('kept', 'Kept', 'Custom engine', 1, 1), ('retiring', 'Retiring', 'Custom engine', 1, 1);
        INSERT INTO retirement_config_deletions(kind, config_id) VALUES ('template', 'retiring');
        INSERT INTO streamers(id, name, url, platform_config_id, state, priority, streamer_specific_config) VALUES
            ('named', 'Named', 'https://example.com/1', 'platform-huya', 'NOT_LIVE', 'NORMAL',
             '{"download_engine":"Custom engine","output_folder":"/rec"}'),
            ('malformed', 'Malformed', 'https://example.com/2', 'platform-huya', 'NOT_LIVE', 'NORMAL', '{oops');"#,
    )
    .execute(&pool)
    .await
    .unwrap();

    MIGRATOR.run(&pool).await.unwrap();

    assert_eq!(
        text(&pool, "SELECT default_download_engine FROM global_config").await,
        "custom-id"
    );
    assert_eq!(
        text(
            &pool,
            "SELECT download_engine FROM platform_config WHERE id = 'platform-huya'"
        )
        .await,
        "custom-id"
    );
    assert_eq!(
        text(
            &pool,
            "SELECT download_engine FROM template_config WHERE id = 'kept'"
        )
        .await,
        "custom-id"
    );
    let streamer: serde_json::Value = serde_json::from_str(
        &text(
            &pool,
            "SELECT streamer_specific_config FROM streamers WHERE id = 'named'",
        )
        .await,
    )
    .unwrap();
    assert_eq!(
        streamer,
        serde_json::json!({ "download_engine": "custom-id", "output_folder": "/rec" })
    );
    assert_eq!(
        text(
            &pool,
            "SELECT streamer_specific_config FROM streamers WHERE id = 'malformed'"
        )
        .await,
        "{oops"
    );
    assert_eq!(
        text(
            &pool,
            "SELECT config_id FROM retirement_config_deletions WHERE kind = 'template'"
        )
        .await,
        "retiring",
        "a template being removed stays scheduled for removal"
    );
}

#[tokio::test]
async fn upgrade_keeps_ids_types_and_references_that_match_nothing() {
    let pool = previous_schema().await;
    let references = ["other-id", "mesio", "MESIO", "default-ffmpeg", "deleted-id"];
    for reference in references {
        sqlx::query(
            "INSERT INTO template_config(id, name, download_engine, created_at, updated_at)
             VALUES (?1, ?1, ?1, 1, 1)",
        )
        .bind(reference)
        .execute(&pool)
        .await
        .unwrap();
    }
    MIGRATOR.run(&pool).await.unwrap();
    let changed: Vec<String> = sqlx::query_scalar(
        "SELECT id || ' became ' || download_engine FROM template_config
         WHERE download_engine IS NOT id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(changed.is_empty(), "{changed:?}");
}
