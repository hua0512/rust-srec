use sqlx::{SqlitePool, migrate::Migrator, sqlite::SqlitePoolOptions};

const VERSION: i64 = 20261201210000;
static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn check_delay(pool: &SqlitePool, id: &str) -> Option<i64> {
    sqlx::query_scalar("SELECT streamer_check_delay_ms FROM platform_config WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn upgrade_migrates_and_sanitizes_platform_fetch_delay_ms() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    Migrator::with_migrations(
        MIGRATOR
            .iter()
            .filter(|migration| migration.version < VERSION)
            .cloned()
            .collect::<Vec<_>>(),
    )
    .run(&pool)
    .await
    .unwrap();

    sqlx::raw_sql(
        r#"
        UPDATE platform_config SET fetch_delay_ms = 45000, download_delay_ms = 5000 WHERE id = 'platform-huya';
        UPDATE platform_config SET fetch_delay_ms = 500 WHERE id = 'platform-twitch';
        UPDATE platform_config SET fetch_delay_ms = 0 WHERE id = 'platform-douyin';
        UPDATE platform_config SET fetch_delay_ms = -10 WHERE id = 'platform-douyu';
        UPDATE platform_config SET fetch_delay_ms = 9999999999 WHERE id = 'platform-bilibili';
        UPDATE platform_config SET fetch_delay_ms = NULL WHERE id = 'platform-bigo';
        "#,
    )
    .execute(&pool)
    .await
    .unwrap();

    MIGRATOR.run(&pool).await.unwrap();

    assert_eq!(check_delay(&pool, "platform-huya").await, Some(45_000));
    assert_eq!(check_delay(&pool, "platform-twitch").await, Some(1_000));
    assert_eq!(check_delay(&pool, "platform-douyin").await, None);
    assert_eq!(check_delay(&pool, "platform-douyu").await, None);
    assert_eq!(
        check_delay(&pool, "platform-bilibili").await,
        Some(rust_srec::config::MAX_CHECK_DELAY_MS as i64)
    );
    assert_eq!(check_delay(&pool, "platform-bigo").await, None);

    let columns: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('platform_config')")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(!columns.iter().any(|c| c == "fetch_delay_ms"));
    assert!(!columns.iter().any(|c| c == "download_delay_ms"));
    assert!(columns.iter().any(|c| c == "streamer_check_delay_ms"));
}
