//! What the desktop app shows while it updates a database.

use rust_srec::database::{MigrationStep, init_pool_with_size, run_migrations_reporting};

#[tokio::test]
async fn only_the_update_of_an_existing_database_counts_its_steps() {
    let migrator = sqlx::migrate!("./migrations");
    let versions: Vec<i64> = migrator
        .iter()
        .filter(|migration| migration.migration_type.is_up_migration())
        .map(|migration| migration.version)
        .collect();
    let steps = 5;
    let pool = init_pool_with_size("sqlite::memory:", 1).await.unwrap();
    migrator
        .run_to(versions[versions.len() - 1 - steps], &pool)
        .await
        .unwrap();

    let mut reported = Vec::new();
    run_migrations_reporting(&pool, |step| reported.push(step))
        .await
        .unwrap();
    assert_eq!(
        reported,
        (1..=steps)
            .map(|step| MigrationStep { step, steps })
            .collect::<Vec<_>>()
    );

    let new_pool = init_pool_with_size("sqlite::memory:", 1).await.unwrap();
    for pool in [&pool, &new_pool] {
        run_migrations_reporting(pool, |step| panic!("reported {step:?}"))
            .await
            .unwrap();
    }
}
