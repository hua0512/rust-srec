//! Notification repository.

mod writes;
pub use writes::ChannelPatch;
pub use writes::{
    SubscriptionInsert, delete_channel_dead_letters, delete_channel_row,
    delete_channel_telegram_cards, delete_subscriptions, import_channel, insert_subscription,
};

use std::collections::HashMap;

use async_trait::async_trait;
use sqlx::SqlitePool;

use crate::models::{
    NotificationChannelDbModel, NotificationDeadLetterDbModel, NotificationEventLogDbModel,
    TelegramSessionCardDbModel,
};
use crate::{DbError as Error, DbResult as Result};

/// Notification repository trait.
#[async_trait]
pub trait NotificationRepository: Send + Sync {
    // Channels
    async fn get_channel(&self, id: &str) -> Result<NotificationChannelDbModel>;
    async fn list_channels(&self) -> Result<Vec<NotificationChannelDbModel>>;
    async fn create_channel(&self, channel: &NotificationChannelDbModel) -> Result<()>;
    async fn update_channel(&self, channel: &NotificationChannelDbModel) -> Result<()>;
    /// Applies `patch` to the channel `id` in one write transaction and
    /// returns it as stored.
    async fn patch_channel(
        &self,
        id: &str,
        patch: ChannelPatch,
    ) -> Result<NotificationChannelDbModel>;
    async fn delete_channel(&self, id: &str) -> Result<()>;

    // Subscriptions
    async fn get_subscriptions_for_channel(&self, channel_id: &str) -> Result<Vec<String>>;
    /// Group subscriptions by channel, retaining event-name order within each channel.
    /// An absent map entry represents a channel with no subscriptions.
    async fn get_subscriptions_for_channels(
        &self,
        channel_ids: &[String],
    ) -> Result<HashMap<String, Vec<String>>> {
        let mut subscriptions = HashMap::new();
        for id in channel_ids {
            subscriptions.insert(id.clone(), self.get_subscriptions_for_channel(id).await?);
        }
        Ok(subscriptions)
    }
    async fn subscribe(&self, channel_id: &str, event_name: &str) -> Result<()>;
    async fn unsubscribe(&self, channel_id: &str, event_name: &str) -> Result<()>;
    /// Atomically replace all event subscriptions of `channel_id`.
    async fn replace_subscriptions(&self, channel_id: &str, events: &[String]) -> Result<()> {
        self.get_channel(channel_id).await?;
        for existing in self.get_subscriptions_for_channel(channel_id).await? {
            self.unsubscribe(channel_id, &existing).await?;
        }
        for event in events {
            self.subscribe(channel_id, event).await?;
        }
        Ok(())
    }

    /// Resolve a persisted `users.id` row to associate with Web Push
    /// subscriptions when API authentication is disabled (`AUTH_DISABLED=true`).
    async fn default_web_push_user_id(&self) -> Result<Option<String>> {
        Ok(Some(
            "default-admin-00000000-0000-0000-0000-000000000001".to_string(),
        ))
    }

    // Dead Letter Queue
    async fn add_to_dead_letter(&self, entry: &NotificationDeadLetterDbModel) -> Result<()>;
    async fn list_dead_letters(
        &self,
        channel_id: Option<&str>,
        limit: i32,
    ) -> Result<Vec<NotificationDeadLetterDbModel>>;

    // Event log
    /// Insert `entry` unless an entry with its `id` exists; returns whether it
    /// was inserted. Callers that may replay a notification give it a stable id.
    async fn add_event_log(&self, entry: &NotificationEventLogDbModel) -> Result<bool>;

    // Telegram live session cards
    async fn get_telegram_session_card(
        &self,
        _channel_id: &str,
        _session_id: &str,
    ) -> Result<Option<TelegramSessionCardDbModel>> {
        Ok(None)
    }

    async fn upsert_telegram_session_card(&self, _card: &TelegramSessionCardDbModel) -> Result<()> {
        Ok(())
    }

    async fn delete_telegram_session_card(
        &self,
        _channel_id: &str,
        _session_id: &str,
    ) -> Result<()> {
        Ok(())
    }

    async fn prune_telegram_session_cards(&self, _older_than_ms: i64) -> Result<u64> {
        Ok(0)
    }

    // Global presentation / egress settings read on demand by notification delivery.
    async fn get_global_public_url(&self) -> Result<Option<String>> {
        Ok(None)
    }

    async fn get_allow_private_targets(&self) -> Result<bool> {
        Ok(false)
    }
}

/// SQLx implementation of NotificationRepository.
pub struct SqlxNotificationRepository {
    pool: SqlitePool,
    write_pool: SqlitePool,
}

impl SqlxNotificationRepository {
    pub fn new(pool: SqlitePool, write_pool: SqlitePool) -> Self {
        Self { pool, write_pool }
    }
}

#[async_trait]
impl NotificationRepository for SqlxNotificationRepository {
    async fn get_subscriptions_for_channels(
        &self,
        channel_ids: &[String],
    ) -> Result<HashMap<String, Vec<String>>> {
        let mut subscriptions: HashMap<String, Vec<String>> = HashMap::new();
        let ids = super::unique_lookup_ids(channel_ids);
        for (id, event) in super::fetch_in_chunks::<(String, String)>(
            &self.pool,
            "SELECT channel_id, event_name FROM notification_subscription WHERE channel_id IN (",
            &ids,
            ") ORDER BY channel_id, event_name",
        )
        .await?
        {
            subscriptions.entry(id).or_default().push(event);
        }
        Ok(subscriptions)
    }

    async fn get_channel(&self, id: &str) -> Result<NotificationChannelDbModel> {
        sqlx::query_as::<_, NotificationChannelDbModel>(
            "SELECT * FROM notification_channel WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| Error::not_found("NotificationChannel", id))
    }

    async fn list_channels(&self) -> Result<Vec<NotificationChannelDbModel>> {
        let channels = sqlx::query_as::<_, NotificationChannelDbModel>(
            "SELECT * FROM notification_channel ORDER BY name",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(channels)
    }

    async fn create_channel(&self, channel: &NotificationChannelDbModel) -> Result<()> {
        writes::write_channel(
            &mut *self.write_pool.acquire().await?,
            channel,
            super::row_write::WriteMode::Insert,
            writes::RouteWrite::Write,
        )
        .await
    }

    async fn update_channel(&self, channel: &NotificationChannelDbModel) -> Result<()> {
        writes::write_channel(
            &mut *self.write_pool.acquire().await?,
            channel,
            super::row_write::WriteMode::Update,
            writes::RouteWrite::Write,
        )
        .await
    }

    async fn patch_channel(
        &self,
        id: &str,
        patch: ChannelPatch,
    ) -> Result<NotificationChannelDbModel> {
        let mut tx = crate::begin_immediate(&self.write_pool).await?;
        let channel = writes::patch_channel(&mut tx, id, patch).await?;
        tx.commit().await?;
        Ok(channel)
    }

    async fn delete_channel(&self, id: &str) -> Result<()> {
        crate::retry::retry_on_sqlite_busy("delete_notification_channel", || async {
            let mut tx = crate::begin_immediate(&self.write_pool).await?;
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM notification_channel WHERE id = ?)",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if !exists {
                return Err(Error::not_found("NotificationChannel", id));
            }
            writes::delete_subscriptions(&mut tx, id).await?;
            writes::delete_channel_dead_letters(&mut tx, id).await?;
            writes::delete_channel_telegram_cards(&mut tx, id).await?;
            writes::delete_channel_row(&mut tx, id).await?;
            tx.commit().await?;
            Ok(())
        })
        .await
    }

    async fn replace_subscriptions(&self, channel_id: &str, events: &[String]) -> Result<()> {
        crate::retry::retry_on_sqlite_busy("replace_notification_subscriptions", || async {
            let mut tx = crate::begin_immediate(&self.write_pool).await?;
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM notification_channel WHERE id = ?)",
            )
            .bind(channel_id)
            .fetch_one(&mut *tx)
            .await?;
            if !exists {
                return Err(Error::not_found("NotificationChannel", channel_id));
            }
            writes::delete_subscriptions(&mut tx, channel_id).await?;
            for event in events {
                writes::insert_subscription(
                    &mut tx,
                    channel_id,
                    event,
                    writes::SubscriptionInsert::IgnoreDuplicate,
                )
                .await?;
            }
            tx.commit().await?;
            Ok(())
        })
        .await
    }

    async fn default_web_push_user_id(&self) -> Result<Option<String>> {
        let user_id: Option<String> = sqlx::query_scalar(
            "SELECT id FROM users \
             ORDER BY \
                 CASE \
                     WHEN id = 'default-admin-00000000-0000-0000-0000-000000000001' THEN 0 \
                     WHEN is_active = 1 AND roles LIKE '%\"admin\"%' THEN 1 \
                     ELSE 2 \
                 END, \
                 created_at ASC \
             LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        Ok(user_id)
    }

    async fn get_subscriptions_for_channel(&self, channel_id: &str) -> Result<Vec<String>> {
        let subs: Vec<(String,)> = sqlx::query_as(
            "SELECT event_name FROM notification_subscription WHERE channel_id = ? ORDER BY event_name",
        )
        .bind(channel_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(subs.into_iter().map(|(e,)| e).collect())
    }

    async fn subscribe(&self, channel_id: &str, event_name: &str) -> Result<()> {
        writes::insert_subscription(
            &mut *self.write_pool.acquire().await?,
            channel_id,
            event_name,
            writes::SubscriptionInsert::IgnoreDuplicate,
        )
        .await?;
        Ok(())
    }

    async fn unsubscribe(&self, channel_id: &str, event_name: &str) -> Result<()> {
        sqlx::query(
            "DELETE FROM notification_subscription WHERE channel_id = ? AND event_name = ?",
        )
        .bind(channel_id)
        .bind(event_name)
        .execute(&self.write_pool)
        .await?;
        Ok(())
    }

    async fn add_to_dead_letter(&self, entry: &NotificationDeadLetterDbModel) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO notification_dead_letter (
                id, channel_id, event_name, event_payload, error_message,
                retry_count, first_attempt_at, last_attempt_at, created_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&entry.id)
        .bind(&entry.channel_id)
        .bind(&entry.event_name)
        .bind(&entry.event_payload)
        .bind(&entry.error_message)
        .bind(entry.retry_count)
        .bind(entry.first_attempt_at)
        .bind(entry.last_attempt_at)
        .bind(entry.created_at)
        .execute(&self.write_pool)
        .await?;
        Ok(())
    }

    async fn list_dead_letters(
        &self,
        channel_id: Option<&str>,
        limit: i32,
    ) -> Result<Vec<NotificationDeadLetterDbModel>> {
        let entries = if let Some(cid) = channel_id {
            sqlx::query_as::<_, NotificationDeadLetterDbModel>(
                "SELECT * FROM notification_dead_letter WHERE channel_id = ? ORDER BY created_at DESC LIMIT ?",
            )
            .bind(cid)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, NotificationDeadLetterDbModel>(
                "SELECT * FROM notification_dead_letter ORDER BY created_at DESC LIMIT ?",
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        };
        Ok(entries)
    }

    async fn add_event_log(&self, entry: &NotificationEventLogDbModel) -> Result<bool> {
        // Resolve the foreign-key column against `streamers` atomically so
        // replaying an event after a streamer row is physically deleted stores
        // NULL in the FK column while preserving the original IDs in `payload`.
        // Only a duplicate `id` is ignored; any other constraint still fails.
        let inserted = sqlx::query(
            r#"
            INSERT INTO notification_event_log (
                id, event_type, priority, payload, streamer_id, created_at
            ) VALUES (
                ?, ?, ?, ?,
                (SELECT id FROM streamers WHERE id = ?),
                ?
            )
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(&entry.id)
        .bind(&entry.event_type)
        .bind(entry.priority)
        .bind(&entry.payload)
        .bind(&entry.streamer_id)
        .bind(entry.created_at)
        .execute(&self.write_pool)
        .await?
        .rows_affected()
            > 0;
        Ok(inserted)
    }

    async fn get_telegram_session_card(
        &self,
        channel_id: &str,
        session_id: &str,
    ) -> Result<Option<TelegramSessionCardDbModel>> {
        let card = sqlx::query_as::<_, TelegramSessionCardDbModel>(
            "SELECT * FROM telegram_session_cards WHERE channel_id = ? AND session_id = ? LIMIT 1",
        )
        .bind(channel_id)
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(card)
    }

    async fn upsert_telegram_session_card(&self, card: &TelegramSessionCardDbModel) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO telegram_session_cards (
                channel_id, session_id, chat_id, message_id, message_thread_id,
                has_photo, state_json, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(channel_id, session_id) DO UPDATE SET
                chat_id = excluded.chat_id,
                message_id = excluded.message_id,
                message_thread_id = excluded.message_thread_id,
                has_photo = excluded.has_photo,
                state_json = excluded.state_json,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(&card.channel_id)
        .bind(&card.session_id)
        .bind(&card.chat_id)
        .bind(card.message_id)
        .bind(card.message_thread_id)
        .bind(card.has_photo)
        .bind(&card.state_json)
        .bind(card.updated_at)
        .execute(&self.write_pool)
        .await?;
        Ok(())
    }

    async fn delete_telegram_session_card(&self, channel_id: &str, session_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM telegram_session_cards WHERE channel_id = ? AND session_id = ?")
            .bind(channel_id)
            .bind(session_id)
            .execute(&self.write_pool)
            .await?;
        Ok(())
    }

    async fn prune_telegram_session_cards(&self, older_than_ms: i64) -> Result<u64> {
        let deleted = sqlx::query("DELETE FROM telegram_session_cards WHERE updated_at < ?")
            .bind(older_than_ms)
            .execute(&self.write_pool)
            .await?
            .rows_affected();
        Ok(deleted)
    }

    async fn get_global_public_url(&self) -> Result<Option<String>> {
        let value =
            sqlx::query_scalar::<_, Option<String>>("SELECT public_url FROM global_config LIMIT 1")
                .fetch_optional(&self.pool)
                .await?
                .flatten();
        Ok(value)
    }

    async fn get_allow_private_targets(&self) -> Result<bool> {
        let allow = sqlx::query_scalar::<_, bool>(
            "SELECT stream_proxy_allow_private_targets FROM global_config LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?
        .unwrap_or(false);
        Ok(allow)
    }
}
