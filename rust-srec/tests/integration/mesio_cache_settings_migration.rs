use serde_json::{Value, json};
use sqlx::{SqlitePool, migrate::Migrator, sqlite::SqlitePoolOptions};

const VERSION: i64 = 20261206120000;
static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn config(pool: &SqlitePool, id: &str) -> String {
    sqlx::query_scalar("SELECT config FROM engine_configuration WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn upgrade_drops_cache_settings_and_the_custom_variant_policy() {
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

    let rewritten = [
        (
            "key-ttl-without-group",
            r#"{"fix_hls":true,"hls":{"cache_config":{"playlist_ttl_ms":60000,"decryption_key_ttl_ms":5000}}}"#,
            json!({"fix_hls": true, "hls": {"decryption_config": {"key_cache_ttl_ms": 5000}}}),
        ),
        (
            "key-ttl-with-null-group",
            r#"{"hls":{"decryption_config":null,"cache_config":{"decryption_key_ttl_ms":5000}}}"#,
            json!({"hls": {"decryption_config": {"key_cache_ttl_ms": 5000}}}),
        ),
        (
            "key-ttl-into-group",
            r#"{"hls":{"decryption_config":{"offload_decryption_to_cpu_pool":false},"cache_config":{"decryption_key_ttl_ms":5000}}}"#,
            json!({"hls": {"decryption_config": {
                "offload_decryption_to_cpu_pool": false,
                "key_cache_ttl_ms": 5000
            }}}),
        ),
        (
            "key-ttl-already-set",
            r#"{"hls":{"decryption_config":{"key_cache_ttl_ms":90000},"cache_config":{"decryption_key_ttl_ms":5000},"processor_config":{"processed_segment_ttl_ms":1}}}"#,
            json!({"hls": {"decryption_config": {"key_cache_ttl_ms": 90000}}}),
        ),
        (
            "processor-group-only",
            r#"{"hls":{"processor_config":{"processed_segment_ttl_ms":1},"fetcher_config":{"max_segment_retries":2}}}"#,
            json!({"hls": {"fetcher_config": {"max_segment_retries": 2}}}),
        ),
        (
            "custom-policy",
            r#"{"hls":{"playlist_config":{"live_refresh_interval_ms":500,"variant_selection_policy":{"type":"custom","value":"1080p"}}}}"#,
            json!({"hls": {"playlist_config": {
                "live_refresh_interval_ms": 500,
                "variant_selection_policy": {"type": "highest_bitrate"}
            }}}),
        ),
    ];
    let untouched = [
        (
            "other-policy",
            "MESIO",
            r#"{"fix_flv": false, "hls": {"playlist_config": {"variant_selection_policy": {"type": "lowest_bitrate"}}}}"#,
        ),
        ("malformed", "MESIO", "{malformed"),
        (
            "ffmpeg",
            "FFMPEG",
            r#"{"hls":{"cache_config":{"decryption_key_ttl_ms":5000}}}"#,
        ),
    ];
    let inserts = rewritten
        .iter()
        .map(|(id, config, _)| (*id, "MESIO", *config))
        .chain(untouched);
    for (id, engine_type, config) in inserts {
        sqlx::query(
            "INSERT INTO engine_configuration(id, name, engine_type, config) VALUES(?, ?, ?, ?)",
        )
        .bind(id)
        .bind(id)
        .bind(engine_type)
        .bind(config)
        .execute(&pool)
        .await
        .unwrap();
    }

    MIGRATOR.run(&pool).await.unwrap();

    let parsed = |text: String| serde_json::from_str::<Value>(&text).unwrap();
    for (id, _, expected) in &rewritten {
        assert_eq!(&parsed(config(&pool, id).await), expected, "{id}");
    }
    for (id, _, original) in &untouched {
        assert_eq!(&config(&pool, id).await, original, "{id} changed");
    }
}
