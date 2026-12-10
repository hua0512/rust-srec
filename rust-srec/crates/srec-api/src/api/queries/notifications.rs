//! Filtered notification event log queries.

use sqlx::QueryBuilder;

use crate::Result;
use crate::database::models::NotificationEventLogDbModel;
use crate::database::repositories::literal_substring_pattern;

use super::ApiQueries;

fn parse_priority_min(priority: &str) -> i32 {
    // Accept both integer (new format) and string (legacy format).
    if let Ok(int_val) = priority.parse::<i32>() {
        return int_val;
    }
    match priority.trim() {
        s if s.eq_ignore_ascii_case("low") => 2,
        s if s.eq_ignore_ascii_case("normal") => 5,
        s if s.eq_ignore_ascii_case("high") => 8,
        s if s.eq_ignore_ascii_case("critical") => 10,
        _ => 2,
    }
}

fn push_event_log_from_and_filters(
    query: &mut QueryBuilder<sqlx::Sqlite>,
    event_type: Option<&str>,
    streamer_id: Option<&str>,
    search_pattern: Option<&str>,
    priority_min: Option<i32>,
) {
    query.push(" FROM notification_event_log nel");
    if search_pattern.is_some() {
        query.push(" LEFT JOIN streamers s ON nel.streamer_id = s.id");
    }
    let mut separator = " WHERE ";
    let mut next_separator = || std::mem::replace(&mut separator, " AND ");

    if let Some(pattern) = search_pattern {
        query
            .push(next_separator())
            .push("(LOWER(s.name) LIKE LOWER(")
            .push_bind(pattern)
            .push(r") ESCAPE '\' OR LOWER(nel.payload) LIKE LOWER(")
            .push_bind(pattern)
            .push(r") ESCAPE '\')");
    }
    if let Some(event_type) = event_type {
        query
            .push(next_separator())
            .push("nel.event_type = ")
            .push_bind(event_type);
    }
    if let Some(streamer_id) = streamer_id {
        query
            .push(next_separator())
            .push("nel.streamer_id = ")
            .push_bind(streamer_id);
    }
    if let Some(priority_value) = priority_min {
        query
            .push(next_separator())
            .push("nel.priority >= ")
            .push_bind(priority_value);
    }
}

impl ApiQueries {
    /// List notification event logs with optional filtering and pagination.
    ///
    /// Returns `(entries, total_count)`.
    pub async fn list_event_logs(
        &self,
        event_type: Option<&str>,
        streamer_id: Option<&str>,
        search: Option<&str>,
        priority: Option<&str>,
        offset: i32,
        limit: i32,
    ) -> Result<(Vec<NotificationEventLogDbModel>, u64)> {
        let limit = limit.clamp(1, 1000);
        let offset = offset.max(0);
        let search_pattern = search.map(literal_substring_pattern);
        let priority_min = priority.map(parse_priority_min);

        let mut data_query = QueryBuilder::new("SELECT nel.*");
        push_event_log_from_and_filters(
            &mut data_query,
            event_type,
            streamer_id,
            search_pattern.as_deref(),
            priority_min,
        );
        data_query
            .push(" ORDER BY nel.created_at DESC LIMIT ")
            .push_bind(limit)
            .push(" OFFSET ")
            .push_bind(offset);

        let entries = data_query
            .build_query_as::<NotificationEventLogDbModel>()
            .fetch_all(&self.pool)
            .await?;

        // A short page at offset 0 or a non-empty trailing page already pins
        // the exact total without a second COUNT(*) round-trip. An empty page
        // past offset 0 still counts so callers can clamp back to the last page.
        let total = if entries.len() < limit as usize && (offset == 0 || !entries.is_empty()) {
            offset as u64 + entries.len() as u64
        } else {
            let mut count_query = QueryBuilder::new("SELECT COUNT(*)");
            push_event_log_from_and_filters(
                &mut count_query,
                event_type,
                streamer_id,
                search_pattern.as_deref(),
                priority_min,
            );
            count_query
                .build_query_scalar::<i64>()
                .fetch_one(&self.pool)
                .await?
                .cast_unsigned()
        };

        Ok((entries, total))
    }
}
