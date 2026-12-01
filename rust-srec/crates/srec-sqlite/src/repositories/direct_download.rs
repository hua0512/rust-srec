//! Repository for one-shot direct FLV / HLS (M3U8) download tasks.

use async_trait::async_trait;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

use crate::DbResult as Result;
use crate::WritePool;
use crate::models::direct_download::{
    DirectDownloadDbModel, DirectDownloadFilters, DirectDownloadStatsDb,
};
use crate::repositories::literal_substring_pattern;
use crate::retry::retry_on_sqlite_busy;
use crate::time::now_ms;
use srec_core::CoreError;

const GET_BY_ID_SQL: &str = r#"
    SELECT id, name, url, requested_format, detected_format, is_live, status,
        headers_json, proxy_route, proxy_id, engine_id, engine_type,
        output_dir, output_filename, output_format,
        max_segment_duration_secs, max_segment_size_bytes,
        pipeline_preset_id, pipeline_dag_id,
        output_paths_json, bytes_downloaded, duration_secs, segments_completed,
        error_message, created_at, started_at, completed_at, updated_at
    FROM direct_downloads
    WHERE id = ?
"#;

const SELECT_LIST_PREFIX: &str = r#"
    SELECT id, name, url, requested_format, detected_format, is_live, status,
        headers_json, proxy_route, proxy_id, engine_id, engine_type,
        output_dir, output_filename, output_format,
        max_segment_duration_secs, max_segment_size_bytes,
        pipeline_preset_id, pipeline_dag_id,
        output_paths_json, bytes_downloaded, duration_secs, segments_completed,
        error_message, created_at, started_at, completed_at, updated_at
    FROM direct_downloads
"#;

/// Storage operations for [`DirectDownloadDbModel`].
#[async_trait]
pub trait DirectDownloadRepository: Send + Sync {
    async fn create(&self, row: &DirectDownloadDbModel) -> Result<()>;

    async fn get(&self, id: &str) -> Result<DirectDownloadDbModel>;

    async fn list(
        &self,
        filters: &DirectDownloadFilters,
        limit: u32,
        offset: u32,
    ) -> Result<(Vec<DirectDownloadDbModel>, u64)>;

    async fn stats(&self) -> Result<DirectDownloadStatsDb>;

    async fn mark_downloading(
        &self,
        id: &str,
        detected_format: &str,
        is_live: Option<bool>,
        engine_type: &str,
        started_at: i64,
    ) -> Result<()>;

    async fn update_progress(
        &self,
        id: &str,
        bytes_downloaded: i64,
        duration_secs: f64,
        segments_completed: i32,
        output_paths_json: &str,
    ) -> Result<()>;

    #[expect(clippy::too_many_arguments)]
    async fn mark_terminal(
        &self,
        id: &str,
        status: &str,
        is_live: Option<bool>,
        bytes_downloaded: i64,
        duration_secs: f64,
        segments_completed: i32,
        output_paths_json: &str,
        error_message: Option<&str>,
        completed_at: i64,
    ) -> Result<()>;

    async fn set_pipeline_dag_id(&self, id: &str, dag_id: &str) -> Result<()>;

    #[expect(clippy::too_many_arguments)]
    async fn reset_for_retry(
        &self,
        id: &str,
        url: &str,
        requested_format: &str,
        headers_json: Option<&str>,
        proxy_route: &str,
        proxy_id: Option<&str>,
        engine_id: Option<&str>,
    ) -> Result<DirectDownloadDbModel>;

    async fn delete(&self, id: &str) -> Result<()>;

    async fn recover_interrupted_on_startup(&self) -> Result<u64>;
}

/// SQLite-backed implementation of [`DirectDownloadRepository`].
pub struct SqlxDirectDownloadRepository {
    pool: SqlitePool,
    write_pool: WritePool,
}

impl SqlxDirectDownloadRepository {
    pub fn new(pool: SqlitePool, write_pool: WritePool) -> Self {
        Self { pool, write_pool }
    }
}

fn push_filters(
    builder: &mut QueryBuilder<Sqlite>,
    filters: &DirectDownloadFilters,
    pattern: &Option<String>,
) {
    let mut has_where = false;
    if let Some(status) = filters.status {
        builder.push(" WHERE status = ");
        builder.push_bind(status.as_str());
        has_where = true;
    }
    if let Some(pat) = pattern {
        builder.push(if has_where { " AND " } else { " WHERE " });
        builder.push("(name LIKE ");
        builder.push_bind(pat.clone());
        builder.push(r" ESCAPE '\' OR url LIKE ");
        builder.push_bind(pat.clone());
        builder.push(r" ESCAPE '\' OR id LIKE ");
        builder.push_bind(pat.clone());
        builder.push(r" ESCAPE '\')");
    }
}

#[async_trait]
impl DirectDownloadRepository for SqlxDirectDownloadRepository {
    async fn create(&self, row: &DirectDownloadDbModel) -> Result<()> {
        let row = row.clone();
        retry_on_sqlite_busy("create_direct_download", || {
            let row = row.clone();
            async move {
                sqlx::query(
                    r#"
                    INSERT INTO direct_downloads (
                        id, name, url, requested_format, detected_format, is_live, status,
                        headers_json, proxy_route, proxy_id, engine_id, engine_type,
                        output_dir, output_filename, output_format,
                        max_segment_duration_secs, max_segment_size_bytes,
                        pipeline_preset_id, pipeline_dag_id,
                        output_paths_json, bytes_downloaded, duration_secs, segments_completed,
                        error_message, created_at, started_at, completed_at, updated_at
                    ) VALUES (
                        ?, ?, ?, ?, ?, ?, ?,
                        ?, ?, ?, ?, ?,
                        ?, ?, ?,
                        ?, ?,
                        ?, ?,
                        ?, ?, ?, ?,
                        ?, ?, ?, ?, ?
                    )
                    "#,
                )
                .bind(&row.id)
                .bind(&row.name)
                .bind(&row.url)
                .bind(&row.requested_format)
                .bind(&row.detected_format)
                .bind(row.is_live)
                .bind(&row.status)
                .bind(&row.headers_json)
                .bind(&row.proxy_route)
                .bind(&row.proxy_id)
                .bind(&row.engine_id)
                .bind(&row.engine_type)
                .bind(&row.output_dir)
                .bind(&row.output_filename)
                .bind(&row.output_format)
                .bind(row.max_segment_duration_secs)
                .bind(row.max_segment_size_bytes)
                .bind(&row.pipeline_preset_id)
                .bind(&row.pipeline_dag_id)
                .bind(&row.output_paths_json)
                .bind(row.bytes_downloaded)
                .bind(row.duration_secs)
                .bind(row.segments_completed)
                .bind(&row.error_message)
                .bind(row.created_at)
                .bind(row.started_at)
                .bind(row.completed_at)
                .bind(row.updated_at)
                .execute(&self.write_pool)
                .await?;
                Ok(())
            }
        })
        .await
    }

    async fn get(&self, id: &str) -> Result<DirectDownloadDbModel> {
        sqlx::query_as::<_, DirectDownloadDbModel>(GET_BY_ID_SQL)
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| CoreError::not_found("direct_download", id).into())
    }

    async fn list(
        &self,
        filters: &DirectDownloadFilters,
        limit: u32,
        offset: u32,
    ) -> Result<(Vec<DirectDownloadDbModel>, u64)> {
        let pattern = filters
            .search
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(literal_substring_pattern);

        let mut count_qb = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM direct_downloads");
        push_filters(&mut count_qb, filters, &pattern);
        let total: i64 = count_qb.build_query_scalar().fetch_one(&self.pool).await?;

        let mut list_qb = QueryBuilder::<Sqlite>::new(SELECT_LIST_PREFIX);
        push_filters(&mut list_qb, filters, &pattern);
        list_qb.push(" ORDER BY created_at DESC, id DESC LIMIT ");
        list_qb.push_bind(limit as i64);
        list_qb.push(" OFFSET ");
        list_qb.push_bind(offset as i64);

        let items = list_qb
            .build_query_as::<DirectDownloadDbModel>()
            .fetch_all(&self.pool)
            .await?;

        Ok((items, total.max(0) as u64))
    }

    async fn stats(&self) -> Result<DirectDownloadStatsDb> {
        let rows: Vec<(String, i64)> =
            sqlx::query_as("SELECT status, COUNT(*) FROM direct_downloads GROUP BY status")
                .fetch_all(&self.pool)
                .await?;

        let mut stats = DirectDownloadStatsDb::default();
        for (status, count) in rows {
            let count = count.max(0) as u64;
            stats.total += count;
            match status.as_str() {
                "PENDING" => stats.pending = count,
                "DOWNLOADING" => stats.downloading = count,
                "COMPLETED" => stats.completed = count,
                "FAILED" => stats.failed = count,
                "CANCELLED" => stats.cancelled = count,
                _ => {}
            }
        }
        Ok(stats)
    }

    async fn mark_downloading(
        &self,
        id: &str,
        detected_format: &str,
        is_live: Option<bool>,
        engine_type: &str,
        started_at: i64,
    ) -> Result<()> {
        let is_live_int = is_live.map(i64::from);
        retry_on_sqlite_busy("mark_direct_download_downloading", || async {
            sqlx::query(
                r#"
                UPDATE direct_downloads
                SET status = 'DOWNLOADING',
                    detected_format = ?,
                    is_live = ?,
                    engine_type = ?,
                    started_at = ?,
                    error_message = NULL,
                    updated_at = ?
                WHERE id = ? AND status = 'PENDING'
                "#,
            )
            .bind(detected_format)
            .bind(is_live_int)
            .bind(engine_type)
            .bind(started_at)
            .bind(started_at)
            .bind(id)
            .execute(&self.write_pool)
            .await?;
            Ok(())
        })
        .await
    }

    async fn update_progress(
        &self,
        id: &str,
        bytes_downloaded: i64,
        duration_secs: f64,
        segments_completed: i32,
        output_paths_json: &str,
    ) -> Result<()> {
        let updated_at = now_ms();
        retry_on_sqlite_busy("update_direct_download_progress", || async {
            sqlx::query(
                r#"
                UPDATE direct_downloads
                SET bytes_downloaded = ?,
                    duration_secs = ?,
                    segments_completed = ?,
                    output_paths_json = ?,
                    updated_at = ?
                WHERE id = ? AND status IN ('PENDING', 'DOWNLOADING')
                "#,
            )
            .bind(bytes_downloaded)
            .bind(duration_secs)
            .bind(segments_completed)
            .bind(output_paths_json)
            .bind(updated_at)
            .bind(id)
            .execute(&self.write_pool)
            .await?;
            Ok(())
        })
        .await
    }

    async fn mark_terminal(
        &self,
        id: &str,
        status: &str,
        is_live: Option<bool>,
        bytes_downloaded: i64,
        duration_secs: f64,
        segments_completed: i32,
        output_paths_json: &str,
        error_message: Option<&str>,
        completed_at: i64,
    ) -> Result<()> {
        let is_live_int = is_live.map(i64::from);
        retry_on_sqlite_busy("mark_direct_download_terminal", || async {
            sqlx::query(
                r#"
                UPDATE direct_downloads
                SET status = ?,
                    is_live = COALESCE(?, is_live),
                    bytes_downloaded = ?,
                    duration_secs = ?,
                    segments_completed = ?,
                    output_paths_json = ?,
                    error_message = ?,
                    completed_at = ?,
                    updated_at = ?
                WHERE id = ? AND status IN ('PENDING', 'DOWNLOADING')
                "#,
            )
            .bind(status)
            .bind(is_live_int)
            .bind(bytes_downloaded)
            .bind(duration_secs)
            .bind(segments_completed)
            .bind(output_paths_json)
            .bind(error_message)
            .bind(completed_at)
            .bind(completed_at)
            .bind(id)
            .execute(&self.write_pool)
            .await?;
            Ok(())
        })
        .await
    }

    async fn set_pipeline_dag_id(&self, id: &str, dag_id: &str) -> Result<()> {
        let updated_at = now_ms();
        retry_on_sqlite_busy("set_direct_download_dag_id", || async {
            sqlx::query(
                "UPDATE direct_downloads SET pipeline_dag_id = ?, updated_at = ? WHERE id = ?",
            )
            .bind(dag_id)
            .bind(updated_at)
            .bind(id)
            .execute(&self.write_pool)
            .await?;
            Ok(())
        })
        .await
    }

    async fn reset_for_retry(
        &self,
        id: &str,
        url: &str,
        requested_format: &str,
        headers_json: Option<&str>,
        proxy_route: &str,
        proxy_id: Option<&str>,
        engine_id: Option<&str>,
    ) -> Result<DirectDownloadDbModel> {
        let updated_at = now_ms();
        let affected = retry_on_sqlite_busy("reset_direct_download_for_retry", || async {
            let result = sqlx::query(
                r#"
                UPDATE direct_downloads
                SET url = ?,
                    requested_format = ?,
                    detected_format = NULL,
                    is_live = NULL,
                    status = 'PENDING',
                    headers_json = ?,
                    proxy_route = ?,
                    proxy_id = ?,
                    engine_id = ?,
                    engine_type = NULL,
                    pipeline_dag_id = NULL,
                    output_paths_json = '[]',
                    bytes_downloaded = 0,
                    duration_secs = 0.0,
                    segments_completed = 0,
                    error_message = NULL,
                    started_at = NULL,
                    completed_at = NULL,
                    updated_at = ?
                WHERE id = ? AND status IN ('FAILED', 'CANCELLED')
                "#,
            )
            .bind(url)
            .bind(requested_format)
            .bind(headers_json)
            .bind(proxy_route)
            .bind(proxy_id)
            .bind(engine_id)
            .bind(updated_at)
            .bind(id)
            .execute(&self.write_pool)
            .await?;
            Ok::<u64, crate::DbError>(result.rows_affected())
        })
        .await?;

        if affected == 0 {
            let existing = self.get(id).await?;
            return Err(CoreError::conflict(format!(
                "Direct download '{}' cannot be retried while in status {}",
                id, existing.status
            ))
            .into());
        }

        self.get(id).await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let affected = retry_on_sqlite_busy("delete_direct_download", || async {
            let result = sqlx::query(
                "DELETE FROM direct_downloads WHERE id = ? AND status NOT IN ('PENDING', 'DOWNLOADING')",
            )
            .bind(id)
            .execute(&self.write_pool)
            .await?;
            Ok::<u64, crate::DbError>(result.rows_affected())
        })
        .await?;

        if affected == 0 {
            // Distinguish active-row conflict from a missing row.
            let _ = self.get(id).await?;
            return Err(CoreError::conflict(
                "Cancel the active direct download before deleting it",
            )
            .into());
        }
        Ok(())
    }

    async fn recover_interrupted_on_startup(&self) -> Result<u64> {
        let now = now_ms();
        retry_on_sqlite_busy("recover_interrupted_direct_downloads", || async {
            let result = sqlx::query(
                r#"
                UPDATE direct_downloads
                SET status = 'FAILED',
                    error_message = COALESCE(error_message, 'Interrupted by server restart'),
                    completed_at = ?,
                    updated_at = ?
                WHERE status IN ('PENDING', 'DOWNLOADING')
                "#,
            )
            .bind(now)
            .bind(now)
            .execute(&self.write_pool)
            .await?;
            Ok(result.rows_affected())
        })
        .await
    }
}
