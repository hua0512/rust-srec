//! Database module for rust-srec.
//!
//! This module provides the persistence layer using SQLite with sqlx.
//! It includes connection pool management, models, and repositories.

pub mod committed_writer;
pub mod error;
pub mod filter_store;
pub mod models;
pub mod repositories;
pub mod retry;
pub mod time;
pub use committed_writer::CommittedWriter;
pub use error::{DbError, DbResult};

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

use std::str::FromStr;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Connection, Pool, Row, Sqlite};

/// Database connection pool type alias.
pub type DbPool = Pool<Sqlite>;

/// Serialized write pool type alias (max_connections=1).
pub type WritePool = Pool<Sqlite>;

/// Default connection pool size.
const DEFAULT_POOL_SIZE: u32 = 10;

/// Default busy timeout in milliseconds.
const DEFAULT_BUSY_TIMEOUT_MS: u64 = 30_000;

/// Suggested private page-cache budget for one read pool plus its serialized writer.
/// SQLite's negative cache_size is measured in KiB, not pages. Reserve writer capacity
/// independently so callers opening the pools separately observe the same total budget.
const PAGE_CACHE_BUDGET_KIB: u32 = 64 * 1024;
const WRITE_PAGE_CACHE_KIB: u32 = 8 * 1024;

fn read_page_cache_kib(max_connections: u32) -> Result<u32, sqlx::Error> {
    (PAGE_CACHE_BUDGET_KIB - WRITE_PAGE_CACHE_KIB)
        .checked_div(max_connections)
        .ok_or_else(|| {
            sqlx::Error::Configuration("Read pool must allow at least one connection".into())
        })
}

/// Default WAL auto-checkpoint threshold in pages.
/// With a typical 4KB page size, 1000 pages is ~4MB.
const DEFAULT_WAL_AUTOCHECKPOINT_PAGES: i32 = 1000;

/// Limit WAL size growth (bytes).
const DEFAULT_JOURNAL_SIZE_LIMIT_BYTES: i64 = 64 * 1024 * 1024; // 64MB

async fn apply_per_connection_pragmas(
    conn: &mut sqlx::SqliteConnection,
    cache_kib: u32,
) -> Result<(), sqlx::Error> {
    // Ensure WAL auto-checkpoint is enabled to avoid unbounded WAL growth.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "PRAGMA wal_autocheckpoint = {}",
        DEFAULT_WAL_AUTOCHECKPOINT_PAGES
    )))
    .execute(&mut *conn)
    .await?;

    // Cap WAL/journal size growth to reduce disk usage under write-heavy workloads.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "PRAGMA journal_size_limit = {}",
        DEFAULT_JOURNAL_SIZE_LIMIT_BYTES
    )))
    .execute(&mut *conn)
    .await?;

    // Divide the reader allowance by its configured limit; never multiply the budget
    // when the pool opens additional connections. SQLite treats this as a suggestion.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "PRAGMA cache_size = -{}",
        cache_kib
    )))
    .execute(&mut *conn)
    .await?;

    // Keep memory-mapped I/O disabled so every connection reads through the
    // budgeted SQLite page cache rather than mapping the full database file
    // (including historical statistics payloads) into the process resident set.
    sqlx::query("PRAGMA mmap_size = 0")
        .execute(&mut *conn)
        .await?;

    // Set temp store to memory
    sqlx::query("PRAGMA temp_store = MEMORY")
        .execute(&mut *conn)
        .await?;

    Ok(())
}

async fn ensure_wal_mode(pool: &DbPool, pool_name: &str) -> Result<(), sqlx::Error> {
    let mut conn = pool.acquire().await?;
    let row = sqlx::query("PRAGMA journal_mode")
        .fetch_one(&mut *conn)
        .await?;
    let mode: String = row.get(0);
    if mode != "wal" && mode != "memory" {
        tracing::warn!(
            "{}_journal_mode was '{}', expected 'wal'; re-setting",
            pool_name,
            mode
        );
        sqlx::query("PRAGMA journal_mode = WAL")
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

fn sqlite_connect_options(database_url: &str) -> Result<SqliteConnectOptions, sqlx::Error> {
    Ok(SqliteConnectOptions::from_str(database_url)?
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_millis(DEFAULT_BUSY_TIMEOUT_MS))
        .foreign_keys(true)
        .create_if_missing(true))
}

async fn establish_wal_mode(database_url: &str) -> Result<(), sqlx::Error> {
    let options = sqlite_connect_options(database_url)?.journal_mode(SqliteJournalMode::Wal);
    let connection = sqlx::SqliteConnection::connect_with(&options).await?;
    connection.close().await
}

/// Compute a sensible default read pool size based on available CPU cores.
///
/// SQLite readers don't benefit much beyond ~10 connections, and on low-core
/// machines (e.g. 2-core desktop) a smaller pool avoids unnecessary overhead.
pub fn default_read_pool_size() -> u32 {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(2);
    (cores * 2).min(DEFAULT_POOL_SIZE)
}

async fn open_pool_with_size(
    database_url: &str,
    max_connections: u32,
) -> Result<DbPool, sqlx::Error> {
    let cache_kib = read_page_cache_kib(max_connections)?;
    let connect_options = sqlite_connect_options(database_url)?;

    let pool = SqlitePoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(30))
        .after_connect(move |conn, _meta| {
            Box::pin(async move { apply_per_connection_pragmas(&mut *conn, cache_kib).await })
        })
        .connect_with(connect_options)
        .await?;

    ensure_wal_mode(&pool, "read_pool").await?;

    tracing::info!(
        "Database pool initialized with WAL mode, {} max connections",
        max_connections
    );

    Ok(pool)
}

/// Initialize the database connection pool with WAL mode and performance optimizations.
///
/// # Arguments
/// * `database_url` - SQLite database URL (e.g., "sqlite:srec.db?mode=rwc")
/// * `max_connections` - Maximum number of connections sharing the 56 MiB read-cache allowance
///
/// # Returns
/// A configured SQLite connection pool.
pub async fn init_pool_with_size(
    database_url: &str,
    max_connections: u32,
) -> Result<DbPool, sqlx::Error> {
    establish_wal_mode(database_url).await?;
    open_pool_with_size(database_url, max_connections).await
}

/// Initialize the database connection pool with default size.
pub async fn init_pool(database_url: &str) -> Result<DbPool, sqlx::Error> {
    init_pool_with_size(database_url, default_read_pool_size()).await
}

/// Open a single-connection pool for migrations and first-run initialization.
///
/// Close this pool before opening the runtime pools: connections opened before
/// schema changes can retain stale SQLite/SQLx column metadata for `SELECT *`.
pub async fn init_migration_pool(database_url: &str) -> Result<DbPool, sqlx::Error> {
    init_pool_with_size(database_url, 1).await
}

/// Initialize a serialized write pool with `max_connections = 1`.
///
/// All write operations that use `BEGIN IMMEDIATE` should go through this pool
/// to eliminate write contention at the source — only one connection ever attempts
/// to acquire the SQLite write lock.
///
/// # Configuration
/// - Max connections: 1 (serializes writes)
/// - Acquire timeout: 60s (writes queue through a single connection)
/// - 8 MiB suggested page cache, reserved from the combined 64 MiB budget
/// - Same WAL configuration as the read pool
///
/// # Arguments
/// * `database_url` - SQLite database URL (same as the read pool)
///
/// # Returns
/// A configured SQLite connection pool with a single connection.
pub async fn init_write_pool(database_url: &str) -> Result<WritePool, sqlx::Error> {
    establish_wal_mode(database_url).await?;
    open_write_pool(database_url).await
}

async fn open_write_pool(database_url: &str) -> Result<WritePool, sqlx::Error> {
    let connect_options = sqlite_connect_options(database_url)?;

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(60))
        .after_connect(|conn, _meta| {
            Box::pin(
                async move { apply_per_connection_pragmas(&mut *conn, WRITE_PAGE_CACHE_KIB).await },
            )
        })
        .connect_with(connect_options)
        .await?;

    ensure_wal_mode(&pool, "write_pool").await?;

    // Run a passive WAL checkpoint on startup to catch up any frames from a
    // previous crash without blocking readers (unlike TRUNCATE used in maintenance).
    {
        let mut conn = pool.acquire().await?;
        let row: (i32, i32, i32) = sqlx::query_as("PRAGMA wal_checkpoint(PASSIVE)")
            .fetch_one(&mut *conn)
            .await?;
        tracing::info!(
            "Write pool startup WAL checkpoint: busy={}, checkpointed={}, total={}",
            row.0,
            row.1,
            row.2
        );
    }

    tracing::info!("Write pool initialized with 1 max connection (serialized writes)");

    Ok(pool)
}

/// Initialize the read and write pools in the order required by SQLite.
///
/// Entering WAL mode requires an exclusive lock that SQLite's busy timeout cannot wait for.
/// A short-lived connection establishes the persistent mode before either pool opens the database.
pub async fn init_database_pools(database_url: &str) -> Result<(DbPool, WritePool), sqlx::Error> {
    establish_wal_mode(database_url).await?;
    let pool = open_pool_with_size(database_url, default_read_pool_size()).await?;
    let write_pool = match open_write_pool(database_url).await {
        Ok(pool) => pool,
        Err(error) => {
            pool.close().await;
            return Err(error);
        }
    };
    Ok((pool, write_pool))
}

/// A pending schema migration, counted while a database is updated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MigrationStep {
    /// Starts at 1.
    pub step: usize,
    pub steps: usize,
}

/// Apply SQLite schema migrations.
///
/// Startup paths that also run application-level data conversions use
/// `services::legacy_upgrade::run_migrations`.
pub async fn run_migrations(pool: &DbPool) -> crate::DbResult<()> {
    run_migrations_reporting(pool, |_| {}).await
}

/// [`run_migrations`], calling `on_step` before each migration of a database
/// that already has some. Creating a new one is not reported.
pub async fn run_migrations_reporting(
    pool: &DbPool,
    mut on_step: impl FnMut(MigrationStep),
) -> crate::DbResult<()> {
    #[cfg(any(test, feature = "test-support"))]
    let publish_template = match test_migration_template::try_restore_or_check_fresh(pool).await {
        test_migration_template::Lookup::Restored => return Ok(()),
        test_migration_template::Lookup::FreshEmpty => true,
        test_migration_template::Lookup::Ineligible => false,
    };

    tracing::info!("Running database migrations...");

    prepare_fresh_database(pool).await?;
    let migrator = sqlx::migrate!("../../migrations");
    let pending = pending_updates(pool, &migrator).await?;
    for (index, version) in pending.iter().enumerate() {
        on_step(MigrationStep {
            step: index + 1,
            steps: pending.len(),
        });
        migrator
            .run_to(*version, pool)
            .await
            .map_err(sqlx::Error::from)?;
    }
    // Creates a new database. An existing one is up to date by now, and this
    // checks that its migrations are the known ones.
    migrator.run(pool).await.map_err(sqlx::Error::from)?;

    #[cfg(any(test, feature = "test-support"))]
    if publish_template {
        test_migration_template::try_publish(pool).await;
    }

    tracing::info!("Database migrations completed");
    Ok(())
}

/// Versions of the migrations an existing database still needs, in order. Empty
/// for a new database.
async fn pending_updates(
    pool: &DbPool,
    migrator: &sqlx::migrate::Migrator,
) -> Result<Vec<i64>, sqlx::Error> {
    let migrated: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema \
         WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await?;
    if !migrated {
        return Ok(Vec::new());
    }
    let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations")
        .fetch_all(pool)
        .await?;
    if applied.is_empty() {
        return Ok(Vec::new());
    }
    Ok(migrator
        .iter()
        .map(|migration| migration.version)
        .filter(|version| !applied.contains(version))
        .collect())
}

/// The recordings folder stored in the database file at `path`, for when the
/// backend cannot open it.
pub async fn stored_output_folder(path: &std::path::Path) -> Result<Option<String>, sqlx::Error> {
    let options = SqliteConnectOptions::new().filename(path).read_only(true);
    match read_output_folder(&options).await {
        // Reading the write-ahead log needs a new file next to it, which a full
        // disk has no room for. The database file alone needs nothing, and at
        // worst holds an older value.
        Err(_) => read_output_folder(&options.immutable(true)).await,
        folder => folder,
    }
}

async fn read_output_folder(options: &SqliteConnectOptions) -> Result<Option<String>, sqlx::Error> {
    let mut connection = sqlx::SqliteConnection::connect_with(options).await?;
    let folder = sqlx::query_scalar("SELECT output_folder FROM global_config LIMIT 1")
        .fetch_optional(&mut connection)
        .await;
    connection.close().await?;
    folder
}

/// Caches a serialized image of a freshly migrated in-memory SQLite database on
/// disk so unit tests running in separate nextest processes do not replay every
/// migration from scratch. Keyed by the test binary's size and modification
/// time so any rebuild invalidates the template automatically.
#[cfg(any(test, feature = "test-support"))]
mod test_migration_template {
    use std::io::Write as _;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, UNIX_EPOCH};

    use sqlx::sqlite::SqliteOwnedBuf;

    use super::{DbPool, apply_per_connection_pragmas, read_page_cache_kib};

    pub(super) enum Lookup {
        Restored,
        FreshEmpty,
        Ineligible,
    }

    fn template_paths() -> Option<(PathBuf, PathBuf)> {
        let exe = std::env::current_exe().ok()?;
        let binary = std::fs::metadata(&exe).ok()?;
        let built = binary.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        // Place templates next to the test binary under target/ so they stay
        // scoped to this build directory and current user rather than shared /tmp.
        let dir = exe.parent()?.join("rust-srec-unit-db-templates");
        let file = dir.join(format!("{}-{}.db", binary.len(), built.as_nanos()));
        Some((dir, file))
    }

    async fn is_single_connection_empty_memory_db(
        pool: &DbPool,
        conn: &mut sqlx::SqliteConnection,
    ) -> bool {
        if pool.options().get_max_connections() != 1 {
            return false;
        }
        let main_file: Option<String> =
            sqlx::query_scalar("SELECT file FROM pragma_database_list WHERE name = 'main'")
                .persistent(false)
                .fetch_optional(&mut *conn)
                .await
                .ok()
                .flatten();
        if !matches!(main_file.as_deref(), Some("")) {
            return false;
        }
        let table_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_schema \
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )
        .persistent(false)
        .fetch_one(&mut *conn)
        .await
        .unwrap_or(-1);
        table_count == 0
    }

    pub(super) async fn try_restore_or_check_fresh(pool: &DbPool) -> Lookup {
        let Some((_, template)) = template_paths() else {
            return Lookup::Ineligible;
        };
        let Ok(mut conn) = pool.acquire().await else {
            return Lookup::Ineligible;
        };
        if !is_single_connection_empty_memory_db(pool, &mut conn).await {
            return Lookup::Ineligible;
        }
        let Ok(bytes) = std::fs::read(&template) else {
            return Lookup::FreshEmpty;
        };
        if bytes.is_empty() {
            return Lookup::FreshEmpty;
        }
        let Ok(buf) = SqliteOwnedBuf::try_from(bytes.as_slice()) else {
            return Lookup::FreshEmpty;
        };
        if conn.deserialize(None, buf, false).await.is_err() {
            return Lookup::FreshEmpty;
        }
        // `sqlite3_deserialize` replaces the `main` pager, resetting database-level
        // PRAGMAs such as `cache_size`, `synchronous`, and `journal_size_limit`.
        let Ok(cache_kib) = read_page_cache_kib(1) else {
            return Lookup::FreshEmpty;
        };
        if apply_per_connection_pragmas(&mut conn, cache_kib)
            .await
            .is_err()
            || sqlx::query("PRAGMA synchronous = NORMAL")
                .persistent(false)
                .execute(&mut *conn)
                .await
                .is_err()
        {
            return Lookup::FreshEmpty;
        }
        Lookup::Restored
    }

    pub(super) async fn try_publish(pool: &DbPool) {
        let Some((dir, template)) = template_paths() else {
            return;
        };
        if template.exists() || pool.options().get_max_connections() != 1 {
            return;
        }
        let Ok(mut conn) = pool.acquire().await else {
            return;
        };
        let Ok(buf) = conn.serialize(None).await else {
            return;
        };
        publish_bytes(&dir, &template, &buf);
    }

    fn publish_bytes(dir: &Path, template: &Path, bytes: &[u8]) {
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        let Ok(mut staged) = tempfile::NamedTempFile::new_in(dir) else {
            return;
        };
        if staged.as_file_mut().write_all(bytes).is_err()
            || staged.as_file_mut().flush().is_err()
            || staged.persist(template).is_err()
        {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let stale = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|modified| {
                    modified
                        .elapsed()
                        .is_ok_and(|age| age > Duration::from_secs(24 * 60 * 60))
                });
            if stale {
                std::fs::remove_file(entry.path()).ok();
            }
        }
    }
}

/// Runs a data conversion its migration left owed by installing the `marker`
/// table. `stash` holds old values a later migration moved out of dropped
/// columns for the conversion to read; it is removed with the marker, or on
/// its own when nothing was owed. The conversion and the removals commit
/// together, so an interrupted start retries the whole conversion. `None`
/// when nothing was owed.
pub async fn run_marked_conversion<T, E>(
    pool: &DbPool,
    marker: &'static str,
    stash: &'static str,
    convert: impl AsyncFnOnce(&mut sqlx::SqliteConnection) -> Result<T, E>,
) -> Result<Option<T>, E>
where
    E: From<sqlx::Error>,
{
    let mut tx = begin_immediate(pool).await?;
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?)",
    )
    .bind(marker)
    .fetch_one(&mut *tx)
    .await?;
    let converted = if pending {
        let converted = convert(&mut tx).await?;
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP TABLE {marker}")))
            .execute(&mut *tx)
            .await?;
        Some(converted)
    } else {
        None
    };
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP TABLE IF EXISTS {stash}")))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(converted)
}

/// Prepare SQLite before migrations or bootstrap state create the first table.
pub async fn prepare_fresh_database(pool: &DbPool) -> Result<(), sqlx::Error> {
    // auto_vacuum must be selected before the first table is created. Existing
    // databases are converted by the guarded maintenance-window VACUUM path.
    {
        let mut connection = pool.acquire().await?;
        let (table_count,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM sqlite_schema \
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )
        .fetch_one(&mut *connection)
        .await?;
        if table_count == 0 {
            sqlx::query("PRAGMA auto_vacuum = INCREMENTAL")
                .execute(&mut *connection)
                .await?;
            sqlx::query("VACUUM").execute(&mut *connection).await?;
        }
    }

    Ok(())
}

pub async fn begin_immediate(pool: &WritePool) -> Result<ImmediateTransaction, sqlx::Error> {
    pool.begin_with("BEGIN IMMEDIATE").await
}

/// An immediate SQLite transaction backed by SQLx's transaction lifecycle.
///
/// `BEGIN IMMEDIATE` acquires the write reservation at transaction start, and
/// SQLx queues a rollback before returning a dropped transaction to the pool.
pub type ImmediateTransaction = sqlx::Transaction<'static, Sqlite>;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_pool_connection_observes_the_combined_cache_budget_and_disabled_mmap() {
        let directory = tempfile::tempdir().unwrap();
        for (read_limit, expected_read_kib) in [(1, 57344_i64), (4, 14336), (10, 5734)] {
            let url = format!(
                "sqlite:{}?mode=rwc",
                directory
                    .path()
                    .join(format!("cache-{read_limit}.db"))
                    .to_string_lossy()
            );
            let read = init_pool_with_size(&url, read_limit).await.unwrap();
            let write = init_write_pool(&url).await.unwrap();
            let mut connections = Vec::new();
            for _ in 0..read_limit {
                let mut conn = read.acquire().await.unwrap();
                let cache: i64 = sqlx::query_scalar("PRAGMA cache_size")
                    .fetch_one(&mut *conn)
                    .await
                    .unwrap();
                let mmap: i64 = sqlx::query_scalar("PRAGMA mmap_size")
                    .fetch_one(&mut *conn)
                    .await
                    .unwrap();
                assert_eq!(cache, -expected_read_kib);
                assert_eq!(mmap, 0);
                connections.push(conn);
            }
            let cache: i64 = sqlx::query_scalar("PRAGMA cache_size")
                .fetch_one(&write)
                .await
                .unwrap();
            let mmap: i64 = sqlx::query_scalar("PRAGMA mmap_size")
                .fetch_one(&write)
                .await
                .unwrap();
            assert_eq!(cache, -8192);
            assert_eq!(mmap, 0);
            assert!(i64::from(read_limit) * expected_read_kib - cache <= 65536);
            // A replacement connection must receive the same share, not a per-connection default.
            connections.pop().unwrap().close().await.unwrap();
            let mut replacement = read.acquire().await.unwrap();
            let cache: i64 = sqlx::query_scalar("PRAGMA cache_size")
                .fetch_one(&mut *replacement)
                .await
                .unwrap();
            assert_eq!(cache, -expected_read_kib);
            drop(replacement);
            drop(connections);
            read.close().await;
            write.close().await;
        }

        let url = format!(
            "sqlite:{}?mode=rwc",
            directory.path().join("paired.db").to_string_lossy()
        );
        let (read, write) = init_database_pools(&url).await.unwrap();
        let cache: i64 = sqlx::query_scalar("PRAGMA cache_size")
            .fetch_one(&read)
            .await
            .unwrap();
        assert_eq!(
            cache,
            -i64::from(read_page_cache_kib(default_read_pool_size()).unwrap())
        );
        let cache: i64 = sqlx::query_scalar("PRAGMA cache_size")
            .fetch_one(&write)
            .await
            .unwrap();
        assert_eq!(cache, -8192);
        read.close().await;
        write.close().await;
    }

    #[tokio::test]
    async fn fresh_file_database_pools_initialize_reliably() {
        let directory = tempfile::tempdir().unwrap();

        for attempt in 0..32 {
            let path = directory.path().join(format!("fresh-{attempt}.db"));
            let url = format!("sqlite:{}?mode=rwc", path.to_string_lossy());
            let (pool, write_pool) = init_database_pools(&url).await.unwrap();

            let read_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
                .fetch_one(&pool)
                .await
                .unwrap();
            let write_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
                .fetch_one(&write_pool)
                .await
                .unwrap();

            assert_eq!(read_mode, "wal");
            assert_eq!(write_mode, "wal");

            pool.close().await;
            write_pool.close().await;
        }
    }

    /// A pool migrated up to, excluding, `version`, plus the full migrator to
    /// apply the rest. Panics unless at least one migration remains, or when
    /// the embedded migrations differ from the files in `migrations/`.
    async fn pool_migrated_before(version: i64) -> (DbPool, sqlx::migrate::Migrator) {
        let pool = init_pool_with_size("sqlite::memory:", 1).await.unwrap();
        let full = sqlx::migrate!("../../migrations");
        let migrations_dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations");
        let migration_files = std::fs::read_dir(migrations_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "sql"))
            .count();
        assert_eq!(
            full.migrations.len(),
            migration_files,
            "the build embeds a different migration set than {migrations_dir}"
        );
        let mut prefix = sqlx::migrate!("../../migrations");
        prefix.migrations = full
            .migrations
            .iter()
            .filter(|migration| migration.version < version)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        assert!(
            prefix.migrations.len() < full.migrations.len(),
            "{version} must sit before at least one migration"
        );
        prefix.run(&pool).await.unwrap();
        (pool, full)
    }

    #[tokio::test]
    async fn single_pass_workflow_migration_adds_one_preset_and_yields_to_conflicts() {
        use crate::models::{DagPipelineDefinition, PipelineStep};

        const NEW_PRESET_ID: &str = "pipeline-full-single-pass";
        const NEW_PRESET_NAME: &str = "Full Processing (Single Pass)";
        const MIGRATION_VERSION: i64 = 20_261_016_120_000;
        const SAVED_DAG: &str = r#"{"name":"Customized Full Processing","steps":[{"id":"metadata","step":{"type":"inline","processor":"metadata","config":{"title":"{title}","artist":"Custom artist"}},"depends_on":[]}]}"#;

        // Every case starts from one image of the database migrated up to,
        // excluding, the workflow migration, and then applies only through
        // `MIGRATION_VERSION` so later migrations that seed additional built-in
        // workflows do not pollute this migration's assertion.
        let (prefix, mut target) = pool_migrated_before(MIGRATION_VERSION).await;
        target.migrations = target
            .migrations
            .iter()
            .filter(|migration| migration.version <= MIGRATION_VERSION)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        let image = prefix
            .acquire()
            .await
            .unwrap()
            .serialize(None)
            .await
            .unwrap();
        prefix.close().await;

        for conflict in [
            None,
            Some((NEW_PRESET_ID, "My workflow")),
            Some(("custom-id", NEW_PRESET_NAME)),
        ] {
            let pool = init_pool_with_size("sqlite::memory:", 1).await.unwrap();
            pool.acquire()
                .await
                .unwrap()
                .deserialize(
                    None,
                    sqlx::sqlite::SqliteOwnedBuf::try_from(&*image).unwrap(),
                    false,
                )
                .await
                .unwrap();

            sqlx::query(
                "UPDATE pipeline_presets SET dag_definition = ? WHERE id = 'pipeline-full'",
            )
            .bind(SAVED_DAG)
            .execute(&pool)
            .await
            .unwrap();
            if let Some((id, name)) = conflict {
                sqlx::query(
                    "INSERT INTO pipeline_presets (id, name, dag_definition) VALUES (?, ?, ?)",
                )
                .bind(id)
                .bind(name)
                .bind(SAVED_DAG)
                .execute(&pool)
                .await
                .unwrap();
            }

            let before: Vec<(String, String, Option<String>)> =
                sqlx::query_as("SELECT id, name, dag_definition FROM pipeline_presets ORDER BY id")
                    .fetch_all(&pool)
                    .await
                    .unwrap();

            target.run(&pool).await.unwrap();

            let mut after: Vec<(String, String, Option<String>)> =
                sqlx::query_as("SELECT id, name, dag_definition FROM pipeline_presets ORDER BY id")
                    .fetch_all(&pool)
                    .await
                    .unwrap();
            if conflict.is_none() {
                let added =
                    after.remove(after.iter().position(|row| row.0 == NEW_PRESET_ID).unwrap());
                assert_eq!(added.1, NEW_PRESET_NAME);
                let dag: DagPipelineDefinition =
                    serde_json::from_str(added.2.as_deref().unwrap()).unwrap();
                dag.validate().unwrap();
                assert_eq!(
                    dag.steps
                        .iter()
                        .map(|step| step.id.as_str())
                        .collect::<Vec<_>>(),
                    ["remux", "thumbnail", "upload"]
                );
                assert_eq!(
                    dag.steps[0].step,
                    PipelineStep::inline(
                        "remux",
                        serde_json::json!({
                            "video_codec": "copy",
                            "audio_codec": "copy",
                            "format": "mp4",
                            "faststart": true,
                            "overwrite": true,
                            "include_recording_metadata": true,
                            "metadata": [],
                        })
                    )
                );
                assert!(dag.steps[0].depends_on.is_empty());
                assert_eq!(dag.steps[1].step, PipelineStep::preset("thumbnail"));
                assert_eq!(dag.steps[1].depends_on, ["remux"]);
                assert_eq!(dag.steps[2].step, PipelineStep::preset("upload"));
                assert_eq!(dag.steps[2].depends_on, ["remux", "thumbnail"]);
            }
            assert_eq!(after, before, "existing workflows changed for {conflict:?}");
        }
    }

    /// A create-copy-drop-rename on `live_sessions` deletes every
    /// `media_outputs`, `danmu_statistics`, `session_segments`,
    /// `session_events` and `danmu_aggregator_state` row in the database unless
    /// foreign keys are genuinely off, and every other migration test starts
    /// from an empty database, where that is invisible. Populate the schema as
    /// it stands immediately before the rebuild, then apply the rest and assert
    /// nothing was lost.
    ///
    /// Any future `live_sessions` rebuild inherits this guard: raise
    /// `FIXTURE_BEFORE` to the new version so the fixture lands ahead of it.
    #[tokio::test]
    async fn live_sessions_rebuild_preserves_every_cascade_child() {
        /// Fixture is inserted just before this version, so the rebuild that
        /// follows has real rows to move.
        const FIXTURE_BEFORE: i64 = 20_260_903_000_000;

        let (pool, full) = pool_migrated_before(FIXTURE_BEFORE).await;

        // `platform-twitch` is seeded by the initial schema migration.
        for statement in [
            "INSERT INTO streamers (id, name, url, platform_config_id, state, priority, \
             created_at, updated_at) \
             VALUES ('str-1', 'Alice', 'https://example.com/alice', 'platform-twitch', \
             'LIVE', 'NORMAL', 1700000000000, 1700000000000)",
            "INSERT INTO live_sessions (id, streamer_id, start_time, end_time, titles, \
             total_size_bytes, session_complete_dispatched) VALUES \
             ('sess-ended', 'str-1', 1700000100000, 1700003700000, '[]', 5000, 1), \
             ('sess-active', 'str-1', 1700010000000, NULL, '[]', 1500, 0)",
            "INSERT INTO media_outputs (id, session_id, file_path, file_type, size_bytes, \
             created_at) VALUES \
             ('mo-1', 'sess-ended', '/rec/1.mp4', 'VIDEO', 4000, 1700003600000), \
             ('mo-2', 'sess-ended', '/rec/1.jpg', 'THUMBNAIL', 1000, 1700003610000), \
             ('mo-3', 'sess-active', '/rec/2.mp4', 'VIDEO', 1500, 1700010500000)",
            "INSERT INTO session_segments (id, session_id, segment_index, file_path, \
             duration_secs, size_bytes, persisted_at) VALUES \
             ('seg-1', 'sess-ended', 0, '/rec/1.mp4', 3600.0, 5000, 1700003600000), \
             ('seg-2', 'sess-active', 0, '/rec/2.mp4', 500.0, 1500, 1700010500000)",
            "INSERT INTO danmu_statistics (id, session_id, total_danmus) \
             VALUES ('ds-1', 'sess-ended', 1200)",
            "INSERT INTO danmu_aggregator_state (session_id, version, updated_at, state) \
             VALUES ('sess-active', 1, 1700010500000, X'0102')",
            "INSERT INTO session_events (session_id, streamer_id, kind, occurred_at, payload) \
             VALUES ('sess-ended', 'str-1', 'session_started', 1700000100000, NULL), \
             ('sess-ended', 'str-1', 'session_ended', 1700003700000, NULL), \
             ('sess-active', 'str-1', 'session_started', 1700010000000, NULL)",
        ] {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }

        let counts = |pool: DbPool| async move {
            let mut out = Vec::new();
            for table in [
                "live_sessions",
                "media_outputs",
                "session_segments",
                "danmu_statistics",
                "danmu_aggregator_state",
                "session_events",
            ] {
                let count: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                    "SELECT COUNT(*) FROM {table}"
                )))
                .fetch_one(&pool)
                .await
                .unwrap();
                out.push((table, count));
            }
            out
        };

        let before = counts(pool.clone()).await;
        assert_eq!(
            before,
            vec![
                ("live_sessions", 2),
                ("media_outputs", 3),
                ("session_segments", 2),
                ("danmu_statistics", 1),
                ("danmu_aggregator_state", 1),
                ("session_events", 3),
            ]
        );

        // Already-applied versions are skipped, so this runs only the rebuild
        // and anything after it.
        full.run(&pool).await.unwrap();

        assert_eq!(counts(pool.clone()).await, before, "the rebuild lost rows");

        let violations: Vec<String> = sqlx::query_scalar(
            "SELECT \"table\" || ' rowid=' || COALESCE(CAST(rowid AS TEXT), 'null') \
             FROM pragma_foreign_key_check",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert!(violations.is_empty(), "foreign_key_check: {violations:?}");

        let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(integrity, "ok");

        // The rebuild that made `streamer_id` nullable must reinstate every
        // index the dropped table carried plus `trg_live_session_orphan_ends`;
        // `DROP TABLE` removes both.
        for (kind, name) in [
            ("index", "live_sessions_one_active_per_streamer"),
            ("index", "idx_live_session_streamer_id"),
            ("index", "idx_live_session_streamer_time"),
            ("index", "idx_live_sessions_empty_ended"),
            ("index", "idx_live_sessions_start_time"),
            ("trigger", "trg_live_session_orphan_ends"),
        ] {
            let found: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM sqlite_master \
                 WHERE type = ? AND name = ? AND tbl_name = 'live_sessions'",
            )
            .bind(kind)
            .bind(name)
            .fetch_one(&pool)
            .await
            .unwrap();
            assert_eq!(found, 1, "missing {kind} {name}");
        }

        // The backfill reaches rows that predate the column.
        let names: Vec<Option<String>> =
            sqlx::query_scalar("SELECT streamer_name FROM live_sessions ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(
            names,
            vec![Some("Alice".to_string()), Some("Alice".to_string())]
        );
    }
}
