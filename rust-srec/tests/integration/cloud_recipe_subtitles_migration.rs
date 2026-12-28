use serde_json::Value;
use sqlx::{SqlitePool, migrate::Migrator, sqlite::SqlitePoolOptions};

const VERSION: i64 = 20261228130000;
static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn upgraded(edit: &'static str) -> SqlitePool {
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
    pool
}

async fn paired_workflow(pool: &SqlitePool) -> String {
    sqlx::query_scalar(
        "SELECT paired_workflow FROM pipeline_recipes WHERE id = 'recipe-burn-and-cloud'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

/// The recipe's own burn-in step deletes the subtitles, and works with the
/// settings of the preset it replaces, here an edited one.
#[tokio::test]
async fn upgrade_gives_the_recipe_a_burn_in_that_deletes_its_subtitles() {
    let pool = upgraded(
        "UPDATE job_presets SET config = json_set(config, '$.crf', 18) WHERE name = 'ass_burnin'",
    )
    .await;

    let workflow = paired_workflow(&pool).await;
    let definition: String =
        sqlx::query_scalar("SELECT dag_definition FROM pipeline_presets WHERE name = ?")
            .bind(&workflow)
            .fetch_one(&pool)
            .await
            .unwrap();
    let mut definition: Value = serde_json::from_str(&definition).unwrap();
    assert_eq!(definition["name"], workflow);
    let mut burn_in = definition["steps"][1]["step"].take();
    assert_eq!(burn_in["processor"], "ass_burnin");
    assert_eq!(burn_in["config"]["delete_source_ass_on_success"], true);

    burn_in["config"]["delete_source_ass_on_success"] = false.into();
    let preset: String =
        sqlx::query_scalar("SELECT config FROM job_presets WHERE name = 'ass_burnin'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        burn_in["config"],
        serde_json::from_str::<Value>(&preset).unwrap()
    );
}

/// What somebody changed is theirs, and a workflow of theirs may already have
/// the new one's name.
#[tokio::test]
async fn upgrade_keeps_a_recipe_whose_parts_somebody_changed() {
    for (edit, expected) in [
        (
            "UPDATE pipeline_recipes SET paired_workflow = 'Mine' WHERE id = 'recipe-burn-and-cloud'",
            "Mine",
        ),
        (
            r#"UPDATE pipeline_presets SET dag_definition = '{"name":"Burn Chat into Video","steps":[]}'
               WHERE id = 'pipeline-recipe-burn-chat'"#,
            "Burn Chat into Video",
        ),
        (
            r#"INSERT INTO pipeline_presets (id, name, dag_definition)
               VALUES ('mine', 'Burn Chat and Clean Up', '{"name":"Mine","steps":[]}')"#,
            "Burn Chat into Video",
        ),
        (
            "UPDATE job_presets SET config = 'broken' WHERE name = 'ass_burnin'",
            "Burn Chat into Video",
        ),
    ] {
        let pool = upgraded(edit).await;
        assert_eq!(paired_workflow(&pool).await, expected, "{edit}");
    }
}
