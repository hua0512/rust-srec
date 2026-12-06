//! `streamer_check_history` table access.
//!
//! Append-only ring buffer of monitor poll outcomes. The background writer
//! task feeds rows here best-effort — a failed insert logs and is dropped,
//! never propagated, because diagnostic telemetry must not block the polling
//! hot path.
//!
//! The retention trim runs in the same statement batch as the insert so the
//! per-streamer row count converges to `KEEP_PER_STREAMER` even under
//! restarts, without needing a separate maintenance job.

use async_trait::async_trait;
use sqlx::SqlitePool;

use crate::DbResult as Result;
use crate::WritePool;
use crate::models::StreamerCheckHistoryDbModel;
use crate::retry::retry_on_sqlite_busy;

/// Per-streamer retention cap. The writer trims to this many most-recent
/// rows on every insert. The API caps `?limit=` at the same value, so a
/// request that asks for everything sees exactly what's persisted.
///
/// Keeps additional context beyond the API's default 60-row page while
/// bounding the storage used by each streamer.
pub const KEEP_PER_STREAMER: i64 = 200;

const INSERT_SQL: &str = r#"
    INSERT INTO streamer_check_history (
        streamer_id,
        checked_at,
        duration_ms,
        outcome,
        fatal_kind,
        filter_reason,
        error_message,
        streams_extracted,
        stream_selected,
        streams_extracted_json,
        title,
        category,
        viewer_count,
        source,
        unrecordable_reason,
        unrecordable_until
    )
    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
"#;

/// Trim to the most-recent `KEEP_PER_STREAMER` rows for a given streamer.
///
/// The covering index supplies the recent order, and only the IDs beyond the
/// retention cap are sent to DELETE.
///
/// Run after every insert so the steady-state row count is bounded without
/// needing a periodic maintenance task.
const TRIM_SQL: &str = r#"
    DELETE FROM streamer_check_history
    WHERE id IN (
          SELECT id FROM streamer_check_history
          WHERE streamer_id = ?1
          ORDER BY checked_at DESC, id DESC
          LIMIT -1 OFFSET ?2
      )
"#;

const LIST_RECENT_SQL: &str = r#"
    SELECT id, streamer_id, checked_at, duration_ms, outcome,
           fatal_kind, filter_reason, error_message,
           streams_extracted, stream_selected, streams_extracted_json,
           title, category, viewer_count, source,
           unrecordable_reason, unrecordable_until
    FROM streamer_check_history
    WHERE streamer_id = ?
    ORDER BY checked_at DESC, id DESC
    LIMIT ?
"#;

/// Repository for the check-history table.
///
/// Reads serve the API (`GET /api/streamers/:id/check-history`); writes are
/// best-effort and called only from the writer task.
#[async_trait]
pub trait StreamerCheckHistoryRepository: Send + Sync {
    /// Insert one row and trim the streamer's history to
    /// [`KEEP_PER_STREAMER`] in the same logical write. Best-effort: the
    /// caller wraps this and logs on failure rather than propagating, because
    /// the diagnostic strip must never block the lifecycle's polling loop.
    async fn insert(&self, row: &StreamerCheckHistoryDbModel) -> Result<()>;

    /// Most-recent `limit` rows for a streamer, newest first. The handler
    /// reverses to oldest-first before returning to the client so the UI
    /// renders left → right = past → now without re-sorting.
    async fn list_recent(
        &self,
        streamer_id: &str,
        limit: i64,
    ) -> Result<Vec<StreamerCheckHistoryDbModel>>;
}

/// Sqlx implementation backed by separate read / write pools (matches the
/// pattern used by [`crate::repositories::SqlxSessionEventRepository`]).
pub struct SqlxStreamerCheckHistoryRepository {
    pool: SqlitePool,
    write_pool: WritePool,
}

impl SqlxStreamerCheckHistoryRepository {
    pub fn new(pool: SqlitePool, write_pool: WritePool) -> Self {
        Self { pool, write_pool }
    }
}

#[async_trait]
impl StreamerCheckHistoryRepository for SqlxStreamerCheckHistoryRepository {
    async fn insert(&self, row: &StreamerCheckHistoryDbModel) -> Result<()> {
        retry_on_sqlite_busy("insert_streamer_check_history", || async {
            // Use a tx so the insert + trim are atomic — otherwise a reader
            // snapping in between would briefly see KEEP_PER_STREAMER+1 rows.
            let mut tx = self.write_pool.begin().await?;
            sqlx::query(INSERT_SQL)
                .bind(&row.streamer_id)
                .bind(row.checked_at)
                .bind(row.duration_ms)
                .bind(&row.outcome)
                .bind(row.fatal_kind.as_deref())
                .bind(row.filter_reason.as_deref())
                .bind(row.error_message.as_deref())
                .bind(row.streams_extracted)
                .bind(row.stream_selected.as_deref())
                .bind(row.streams_extracted_json.as_deref())
                .bind(row.title.as_deref())
                .bind(row.category.as_deref())
                .bind(row.viewer_count)
                .bind(&row.source)
                .bind(row.unrecordable_reason.as_deref())
                .bind(row.unrecordable_until)
                .execute(&mut *tx)
                .await?;
            sqlx::query(TRIM_SQL)
                .bind(&row.streamer_id)
                .bind(KEEP_PER_STREAMER)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            Ok(())
        })
        .await
    }

    async fn list_recent(
        &self,
        streamer_id: &str,
        limit: i64,
    ) -> Result<Vec<StreamerCheckHistoryDbModel>> {
        // Server-side guard: even if the handler forgets to clamp, never let
        // a single query pull unbounded rows.
        let clamped = limit.clamp(1, KEEP_PER_STREAMER);
        let rows = sqlx::query_as::<_, StreamerCheckHistoryDbModel>(LIST_RECENT_SQL)
            .bind(streamer_id)
            .bind(clamped)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::StreamerDbModel;
    use crate::models::streamer_check_history::outcome;
    use crate::repositories::{SqlxStreamerRepository, StreamerRepository as _};
    use crate::{init_pool_with_size, run_migrations};
    use sqlx::SqlitePool;

    async fn setup_pool() -> SqlitePool {
        let pool = init_pool_with_size("sqlite::memory:", 1).await.unwrap();
        run_migrations(&pool).await.unwrap();
        create_streamer(&pool, "s1", "Alice").await;
        pool
    }

    async fn create_streamer(pool: &SqlitePool, id: &str, name: &str) {
        let mut streamer =
            StreamerDbModel::new(name, format!("https://example.com/{id}"), "platform-twitch");
        streamer.id = id.to_string();
        SqlxStreamerRepository::new(pool.clone(), pool.clone())
            .create_streamer(&streamer)
            .await
            .unwrap();
    }

    fn row(outcome_str: &str, checked_at: i64) -> StreamerCheckHistoryDbModel {
        StreamerCheckHistoryDbModel {
            id: 0,
            streamer_id: "s1".to_string(),
            checked_at,
            duration_ms: 42,
            outcome: outcome_str.to_string(),
            fatal_kind: None,
            filter_reason: None,
            error_message: None,
            streams_extracted: 0,
            stream_selected: None,
            streams_extracted_json: None,
            title: None,
            category: None,
            viewer_count: None,
            source: "individual".to_string(),
            unrecordable_reason: None,
            unrecordable_until: None,
        }
    }

    #[tokio::test]
    async fn insert_trims_to_keep_per_streamer() {
        let pool = setup_pool().await;
        let repo = SqlxStreamerCheckHistoryRepository::new(pool.clone(), pool.clone());

        // Seed KEEP_PER_STREAMER + 4 untrimmed rows (checked_at 0..), then
        // insert one more; the trim should converge to exactly
        // KEEP_PER_STREAMER, keeping the most-recent ones.
        let total = KEEP_PER_STREAMER + 5;
        sqlx::query(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i + 1 < ?) \
             INSERT INTO streamer_check_history (streamer_id, checked_at, duration_ms, outcome) \
             SELECT 's1', i, 42, 'live' FROM n",
        )
        .bind(total - 1)
        .execute(&pool)
        .await
        .unwrap();
        repo.insert(&row(outcome::LIVE, total - 1)).await.unwrap();

        // Count the stored rows directly: `list_recent` clamps its limit to
        // KEEP_PER_STREAMER, so it cannot show rows the trim missed.
        let (count, oldest): (i64, i64) = sqlx::query_as(
            "SELECT COUNT(*), MIN(checked_at) FROM streamer_check_history \
             WHERE streamer_id = 's1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            count, KEEP_PER_STREAMER,
            "writer must trim to KEEP_PER_STREAMER on insert"
        );
        // The five oldest rows (checked_at 0..5) must be gone.
        assert_eq!(
            oldest,
            total - KEEP_PER_STREAMER,
            "the oldest 5 rows must have been trimmed"
        );
        let rows = repo
            .list_recent("s1", KEEP_PER_STREAMER + 50)
            .await
            .unwrap();
        assert_eq!(rows.len() as i64, KEEP_PER_STREAMER);
        // Newest first.
        assert_eq!(rows[0].checked_at, total - 1);
        assert_eq!(rows.last().unwrap().checked_at, total - KEEP_PER_STREAMER);
    }
}
