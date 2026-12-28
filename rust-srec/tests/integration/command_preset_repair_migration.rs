use sqlx::{SqlitePool, migrate::Migrator, sqlite::SqlitePoolOptions};

const VERSION: i64 = 20261228120000;
static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn command_presets(pool: &SqlitePool) -> Vec<(String, String)> {
    sqlx::query_as("SELECT name, config FROM job_presets WHERE processor = 'execute' ORDER BY name")
        .fetch_all(pool)
        .await
        .unwrap()
}

/// The commands could not run as they were shipped, but one that the user
/// wrote or is about to delete is theirs.
#[tokio::test]
async fn upgrade_repairs_the_command_presets_that_nobody_changed() {
    let shipped = [
        (
            "custom_ffmpeg",
            r#"{"program":"ffmpeg","args":["-nostdin","-y","-i","{input}","-c","copy","{input}.mkv"],"input_kinds":["video"]}"#,
        ),
        (
            "execute",
            r#"{"command":"echo Replace this with your own command"}"#,
        ),
    ];
    let edited = [
        ("custom_ffmpeg", r#"{"command":"mine"}"#),
        ("execute", r#"{"command":"echo {input}"}"#),
    ];
    for (edit, expected) in [
        ("SELECT 1", shipped),
        (
            r#"UPDATE job_presets SET config = '{"command":"mine"}' WHERE name = 'custom_ffmpeg';
               INSERT INTO retirement_config_deletions(kind, config_id)
               VALUES ('job_preset', 'preset-default-execute');"#,
            edited,
        ),
    ] {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        let earlier = MIGRATOR
            .iter()
            .filter(|migration| migration.version < VERSION)
            .cloned()
            .collect::<Vec<_>>();
        Migrator::with_migrations(earlier).run(&pool).await.unwrap();
        sqlx::raw_sql(edit).execute(&pool).await.unwrap();
        MIGRATOR.run(&pool).await.unwrap();
        assert_eq!(
            command_presets(&pool).await,
            expected.map(|(name, config)| (name.to_owned(), config.to_owned()))
        );
    }
}
