//! Telegram Bot API notification channel.
//!
//! Sends structured rich notifications via the Telegram Bot API using explicit
//! UTF-16 `entities` (never raw markup parsing, so dynamic text is always
//! literal). Supports:
//! - Layered card, compact, and plain styles with click-to-copy `code` fields,
//!   quotes, and `expandable_blockquote` collapsible diagnostics
//! - SSRF-safe live stream cover photo uploads (`sendPhoto`) with automatic
//!   fallback to `sendMessage`
//! - Stateful per-session live cards edited in place across stream, recording,
//!   segment, pipeline, and offline events (`editMessageText` /
//!   `editMessageCaption`), with threaded reply alerts for failures
//! - Forum topic routing (`message_thread_id` + per-category `topic_routes`)
//! - Priority-based silent delivery (`disable_notification`)
//! - Inline URL action buttons (`inline_keyboard`)

mod entities;
mod live_card;
mod media;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use dashmap::DashMap;
use parking_lot::RwLock;
use reqwest::Method;
use reqwest::header::CONTENT_TYPE;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use srec_sqlite::models::TelegramSessionCardDbModel;
use srec_sqlite::repositories::NotificationRepository;
use tracing::{debug, warn};

use self::entities::{
    TELEGRAM_CAPTION_LIMIT, TELEGRAM_MESSAGE_LIMIT, build_inline_keyboard, render_event_message,
};
use self::live_card::SessionCardState;
use self::media::{SendPhotoFields, build_send_photo_multipart, fetch_cover_image};
use super::http::{DEFAULT_TIMEOUT, DeliveryRoute, HttpDelivery, TelegramApiOutcome};
use super::{NotificationChannel, send_direct};
use crate::NotifyResult as Result;
use crate::events::{
    NotificationEvent, NotificationEventCategory, NotificationPriority, RenderContext,
    RenderedEvent,
};

const TELEGRAM_API_BASE: &str = "https://api.telegram.org";
const CARD_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const CARD_PRUNE_INTERVAL_MS: i64 = 60 * 60 * 1000;
const MAX_IN_MEMORY_CARDS: usize = 256;
/// Maximum time a fast in-memory download event waits for a concurrent durable
/// `StreamOnline` outbox event to create the initial session live card (cover
/// photo and stream topic) before creating a fallback card itself.
const STREAM_ONLINE_HANDOFF_TIMEOUT: Duration = Duration::from_secs(2);
/// Cap concurrent handoff waiters well below `NotificationService`'s channel
/// send limit so a burst of starting sessions cannot starve `StreamOnline`.
const MAX_STREAM_ONLINE_HANDOFF_WAITERS: usize = 4;

/// Bot API origins that replace [`TELEGRAM_API_BASE`], by bot token.
static API_BASE_OVERRIDES: RwLock<BTreeMap<String, String>> = RwLock::new(BTreeMap::new());

/// Send the messages of the bot with `bot_token` to `api_base` (an origin such
/// as `http://127.0.0.1:8080`) instead of the public Bot API, so end-to-end
/// tests can point a channel at a local fake server. Keyed by token so tests
/// sharing a process each keep their own server.
#[doc(hidden)]
pub fn override_telegram_api_base(bot_token: &str, api_base: &str) {
    API_BASE_OVERRIDES.write().insert(
        bot_token.to_owned(),
        api_base.trim_end_matches('/').to_owned(),
    );
}

/// Visual layout preset for Telegram messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelegramMessageStyle {
    /// Layered card with structured fields, quotes, collapsible details, and hashtags.
    #[default]
    Card,
    /// Dense 2–3 line summary for high-volume chats.
    Compact,
    /// Unformatted plain text without Telegram entities.
    Plain,
}

/// Optional per-category Forum topic overrides (`message_thread_id`) within one
/// Telegram supergroup chat.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramTopicRoutes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<i64>,
}

/// Telegram channel configuration.
#[derive(Clone, Serialize, Deserialize)]
pub struct TelegramConfig {
    /// Stable channel instance identifier (recommended).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Optional display name for this channel instance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether the channel is enabled.
    pub enabled: bool,
    /// Telegram Bot API token.
    pub bot_token: String,
    /// Target chat ID (user, group, or channel).
    pub chat_id: String,
    /// Legacy formatting selector (`HTML`, `Markdown`, `MarkdownV2`, or empty for plain text).
    /// Formatted modes always use explicit UTF-16 Telegram entities so dynamic content stays literal.
    #[serde(default = "default_parse_mode")]
    pub parse_mode: String,
    /// Optional explicit visual style preset (`card`, `compact`, `plain`).
    /// When omitted, non-empty `parse_mode` resolves to `Card` and empty `parse_mode` to `Plain`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<TelegramMessageStyle>,
    /// Minimum priority level to send (default: Normal).
    #[serde(default)]
    pub min_priority: NotificationPriority,
    /// Language for the rendered title and body; `None` follows the process-wide locale.
    /// See [`NotificationEvent::title_in`] for locale fallback.
    #[serde(default)]
    pub locale: Option<String>,
    /// Default Forum topic thread ID when no per-category route matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_thread_id: Option<i64>,
    /// Per-category Forum topic overrides.
    #[serde(default)]
    pub topic_routes: TelegramTopicRoutes,
    /// Events strictly below this priority are delivered with `disable_notification: true`.
    /// Defaults to `Some(Normal)` (Low-priority events are delivered silently).
    #[serde(default = "default_silent_below_priority")]
    pub silent_below_priority: Option<NotificationPriority>,
    /// Disable automatic web page link previews on text messages (default: true).
    #[serde(default = "default_true")]
    pub disable_link_preview: bool,
    /// Fetch and upload live stream cover photos via `sendPhoto` (default: true).
    #[serde(default = "default_true")]
    pub send_cover_photo: bool,
    /// Collapse per-session stream/download/pipeline events into one in-place edited card (default: true).
    #[serde(default = "default_true")]
    pub session_live_card: bool,
    /// Attach inline URL buttons (`Open stream` / `View in rust-srec`) when eligible URLs exist (default: true).
    #[serde(default = "default_true")]
    pub show_action_buttons: bool,
}

impl std::fmt::Debug for TelegramConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelegramConfig")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("enabled", &self.enabled)
            .field("bot_token", &"[REDACTED]")
            .field("chat_id", &"[REDACTED]")
            .field("parse_mode", &self.parse_mode)
            .field("style", &self.style)
            .field("min_priority", &self.min_priority)
            .field("locale", &self.locale)
            .field("message_thread_id", &self.message_thread_id)
            .field("topic_routes", &self.topic_routes)
            .field("silent_below_priority", &self.silent_below_priority)
            .field("disable_link_preview", &self.disable_link_preview)
            .field("send_cover_photo", &self.send_cover_photo)
            .field("session_live_card", &self.session_live_card)
            .field("show_action_buttons", &self.show_action_buttons)
            .finish()
    }
}

fn default_parse_mode() -> String {
    "HTML".to_string()
}

fn default_true() -> bool {
    true
}

fn default_silent_below_priority() -> Option<NotificationPriority> {
    Some(NotificationPriority::Normal)
}

impl Default for TelegramConfig {
    fn default() -> Self {
        Self {
            id: None,
            name: None,
            enabled: false,
            bot_token: String::new(),
            chat_id: String::new(),
            parse_mode: default_parse_mode(),
            style: None,
            min_priority: NotificationPriority::Normal,
            locale: None,
            message_thread_id: None,
            topic_routes: TelegramTopicRoutes::default(),
            silent_below_priority: default_silent_below_priority(),
            disable_link_preview: true,
            send_cover_photo: true,
            session_live_card: true,
            show_action_buttons: true,
        }
    }
}

#[derive(Debug, Clone)]
struct StoredCard {
    chat_id: String,
    message_id: i64,
    message_thread_id: Option<i64>,
    has_photo: bool,
    state: SessionCardState,
}

enum PhotoSendOutcome {
    Sent(Option<i64>),
    Fallback,
}

struct PhotoSendRequest<'a> {
    cover_url: &'a str,
    streamer_url: Option<&'a str>,
    caption: &'a str,
    caption_entities: &'a [Value],
    message_thread_id: Option<i64>,
    disable_notification: bool,
    reply_markup: Option<&'a Value>,
}

/// Telegram notification channel.
pub struct TelegramChannel {
    config: TelegramConfig,
    http: HttpDelivery,
    channel_id: Option<String>,
    repo: Option<Arc<dyn NotificationRepository>>,
    session_locks: DashMap<String, Arc<tokio::sync::Mutex<()>>>,
    session_card_ready: DashMap<String, Arc<tokio::sync::Notify>>,
    handoff_waiters: tokio::sync::Semaphore,
    expect_stream_online_card: bool,
    memory_cards: DashMap<String, StoredCard>,
    last_prune_ms: AtomicI64,
}

impl TelegramChannel {
    /// Create a new Telegram channel.
    pub fn new(config: TelegramConfig, route: DeliveryRoute) -> Self {
        Self {
            config,
            http: HttpDelivery::new("telegram", DEFAULT_TIMEOUT, route),
            channel_id: None,
            repo: None,
            session_locks: DashMap::new(),
            session_card_ready: DashMap::new(),
            handoff_waiters: tokio::sync::Semaphore::new(MAX_STREAM_ONLINE_HANDOFF_WAITERS),
            expect_stream_online_card: false,
            memory_cards: DashMap::new(),
            last_prune_ms: AtomicI64::new(0),
        }
    }

    /// Attach SQLite persistence for live session card tracking and target policy lookup.
    pub fn with_persistence(
        mut self,
        channel_id: String,
        repo: Arc<dyn NotificationRepository>,
    ) -> Self {
        self.channel_id = Some(channel_id);
        self.repo = Some(repo);
        self
    }

    /// Enable brief handoff waiting so fast in-memory download progress events
    /// let a concurrent durable `StreamOnline` event create the initial session
    /// card (with cover photo and stream topic) first.
    pub fn with_stream_online_handoff(mut self, enabled: bool) -> Self {
        self.expect_stream_online_card = enabled;
        self
    }

    fn effective_style(&self) -> Result<TelegramMessageStyle> {
        let parse_mode = self.config.parse_mode.as_str();
        let plain_by_parse_mode = if parse_mode.is_empty() {
            true
        } else if ["HTML", "Markdown", "MarkdownV2"]
            .iter()
            .any(|mode| parse_mode.eq_ignore_ascii_case(mode))
        {
            false
        } else {
            return Err(crate::NotifyError::config(
                "Unsupported Telegram parse mode; expected HTML, Markdown, MarkdownV2, or empty",
            ));
        };
        Ok(self.config.style.unwrap_or(if plain_by_parse_mode {
            TelegramMessageStyle::Plain
        } else {
            TelegramMessageStyle::Card
        }))
    }

    fn resolve_topic_id(&self, event: &NotificationEvent) -> Option<i64> {
        let routed = match event.category() {
            NotificationEventCategory::Stream => self.config.topic_routes.stream,
            NotificationEventCategory::Download => self.config.topic_routes.download,
            NotificationEventCategory::Pipeline => self.config.topic_routes.pipeline,
            NotificationEventCategory::System => self.config.topic_routes.system,
        };
        routed.or(self.config.message_thread_id)
    }

    fn is_silent(&self, priority: NotificationPriority) -> bool {
        self.config
            .silent_below_priority
            .is_some_and(|threshold| priority < threshold)
    }

    fn api_url(&self, method: &str) -> String {
        let token = &self.config.bot_token;
        let overrides = API_BASE_OVERRIDES.read();
        let api_base = overrides
            .get(token)
            .map_or(TELEGRAM_API_BASE, String::as_str);
        format!("{api_base}/bot{token}/{method}")
    }

    fn session_lock(&self, session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        if self.session_locks.len() > MAX_IN_MEMORY_CARDS {
            self.session_locks
                .retain(|_, lock| Arc::strong_count(lock) > 1);
        }
        self.session_locks
            .entry(session_id.to_owned())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    fn session_card_notifier(&self, session_id: &str) -> Arc<tokio::sync::Notify> {
        if self.session_card_ready.len() > MAX_IN_MEMORY_CARDS {
            self.session_card_ready
                .retain(|_, notifier| Arc::strong_count(notifier) > 1);
        }
        self.session_card_ready
            .entry(session_id.to_owned())
            .or_insert_with(|| Arc::new(tokio::sync::Notify::new()))
            .clone()
    }

    fn should_wait_for_stream_online(&self, event: &NotificationEvent) -> bool {
        self.expect_stream_online_card
            && matches!(
                event,
                NotificationEvent::DownloadStarted { .. }
                    | NotificationEvent::SegmentStarted { .. }
                    | NotificationEvent::SegmentCompleted { .. }
                    | NotificationEvent::DownloadCompleted { .. }
            )
    }

    /// Build a standalone `sendMessage` JSON payload for `event`.
    #[cfg(test)]
    fn build_payload(&self, event: &NotificationEvent) -> Result<Value> {
        let locale = self
            .config
            .locale
            .clone()
            .unwrap_or_else(crate::i18n::current_locale);
        let rendered = RenderedEvent::new(event, &locale);
        self.build_standalone_payload(event, &rendered, None, None)
    }

    fn build_standalone_payload(
        &self,
        event: &NotificationEvent,
        rendered: &RenderedEvent,
        reply_to_message_id: Option<i64>,
        override_thread_id: Option<Option<i64>>,
    ) -> Result<Value> {
        let style = self.effective_style()?;
        let (text, entities) = render_event_message(rendered, style, TELEGRAM_MESSAGE_LIMIT);
        let thread_id = override_thread_id.unwrap_or_else(|| self.resolve_topic_id(event));
        let silent = self.is_silent(event.priority());
        let reply_markup = self
            .config
            .show_action_buttons
            .then(|| build_inline_keyboard(&rendered.actions))
            .flatten();

        Ok(self.assemble_send_message_payload(
            text,
            entities,
            thread_id,
            silent,
            reply_markup,
            reply_to_message_id,
        ))
    }

    fn assemble_send_message_payload(
        &self,
        text: String,
        entities: Vec<Value>,
        message_thread_id: Option<i64>,
        disable_notification: bool,
        reply_markup: Option<Value>,
        reply_to_message_id: Option<i64>,
    ) -> Value {
        let mut payload = json!({
            "chat_id": self.config.chat_id,
            "text": text,
        });
        if !entities.is_empty() {
            payload["entities"] = json!(entities);
        }
        if let Some(thread_id) = message_thread_id {
            payload["message_thread_id"] = json!(thread_id);
        }
        if disable_notification {
            payload["disable_notification"] = json!(true);
        }
        if self.config.disable_link_preview {
            payload["link_preview_options"] = json!({ "is_disabled": true });
        }
        if let Some(markup) = reply_markup {
            payload["reply_markup"] = markup;
        }
        if let Some(reply_id) = reply_to_message_id {
            payload["reply_parameters"] = json!({
                "message_id": reply_id,
                "allow_sending_without_reply": true,
            });
        }
        payload
    }

    fn assemble_edit_payload(
        &self,
        message_id: i64,
        has_photo: bool,
        text: String,
        entities: Vec<Value>,
        reply_markup: Option<Value>,
    ) -> (&'static str, Value) {
        if has_photo {
            let mut payload = json!({
                "chat_id": self.config.chat_id,
                "message_id": message_id,
                "caption": text,
            });
            if !entities.is_empty() {
                payload["caption_entities"] = json!(entities);
            }
            if let Some(markup) = reply_markup {
                payload["reply_markup"] = markup;
            }
            ("editMessageCaption", payload)
        } else {
            let mut payload = json!({
                "chat_id": self.config.chat_id,
                "message_id": message_id,
                "text": text,
            });
            if !entities.is_empty() {
                payload["entities"] = json!(entities);
            }
            if self.config.disable_link_preview {
                payload["link_preview_options"] = json!({ "is_disabled": true });
            }
            if let Some(markup) = reply_markup {
                payload["reply_markup"] = markup;
            }
            ("editMessageText", payload)
        }
    }

    async fn post_json(&self, method: &str, payload: &Value) -> Result<TelegramApiOutcome> {
        let url = self.api_url(method);
        let request = self.http.request(Method::POST, &url).await?.json(payload);
        self.http.send_telegram(request).await
    }

    async fn try_send_photo(&self, req: PhotoSendRequest<'_>) -> PhotoSendOutcome {
        let Ok(proxy_target) = self.http.resolve_proxy_target().await else {
            return PhotoSendOutcome::Fallback;
        };
        let allow_private = match self.repo.as_ref() {
            Some(repo) => repo.get_allow_private_targets().await.unwrap_or(false),
            None => false,
        };
        let Some(image) = fetch_cover_image(
            req.cover_url,
            req.streamer_url,
            &proxy_target,
            allow_private,
        )
        .await
        else {
            return PhotoSendOutcome::Fallback;
        };
        let (content_type, body) = build_send_photo_multipart(&SendPhotoFields {
            chat_id: &self.config.chat_id,
            message_thread_id: req.message_thread_id,
            caption: req.caption,
            caption_entities: req.caption_entities,
            disable_notification: req.disable_notification,
            reply_markup: req.reply_markup,
            image: &image,
        });
        let url = self.api_url("sendPhoto");
        let Ok(request) = self.http.request(Method::POST, &url).await else {
            return PhotoSendOutcome::Fallback;
        };
        let request = request.header(CONTENT_TYPE, content_type).body(body);
        match self.http.send_telegram(request).await {
            Ok(TelegramApiOutcome::Ok { message_id }) => PhotoSendOutcome::Sent(message_id),
            Ok(_) => PhotoSendOutcome::Fallback,
            Err(error) => {
                debug!(
                    %error,
                    "Telegram sendPhoto failed; falling back to text message"
                );
                PhotoSendOutcome::Fallback
            }
        }
    }

    async fn load_card(&self, session_id: &str) -> Option<StoredCard> {
        if let (Some(channel_id), Some(repo)) = (self.channel_id.as_deref(), self.repo.as_ref()) {
            match repo.get_telegram_session_card(channel_id, session_id).await {
                Ok(Some(row)) => {
                    if let Ok(state) = serde_json::from_str::<SessionCardState>(&row.state_json) {
                        return Some(StoredCard {
                            chat_id: row.chat_id,
                            message_id: row.message_id,
                            message_thread_id: row.message_thread_id,
                            has_photo: row.has_photo,
                            state,
                        });
                    }
                }
                Ok(None) => return None,
                Err(error) => {
                    warn!(%error, "Failed to load Telegram live card state");
                }
            }
            return None;
        }
        self.memory_cards.get(session_id).map(|v| v.clone())
    }

    async fn save_card(&self, session_id: &str, card: &StoredCard) {
        let now_ms = jiff::Timestamp::now().as_millisecond();
        if let (Some(channel_id), Some(repo)) = (self.channel_id.as_deref(), self.repo.as_ref()) {
            let Ok(state_json) = serde_json::to_string(&card.state) else {
                return;
            };
            let row = TelegramSessionCardDbModel {
                channel_id: channel_id.to_owned(),
                session_id: session_id.to_owned(),
                chat_id: card.chat_id.clone(),
                message_id: card.message_id,
                message_thread_id: card.message_thread_id,
                has_photo: card.has_photo,
                state_json,
                updated_at: now_ms,
            };
            if let Err(error) = repo.upsert_telegram_session_card(&row).await {
                warn!(%error, "Failed to persist Telegram live card state");
            }
            let last_prune = self.last_prune_ms.load(Ordering::Relaxed);
            if now_ms.saturating_sub(last_prune) >= CARD_PRUNE_INTERVAL_MS
                && self
                    .last_prune_ms
                    .compare_exchange(last_prune, now_ms, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
            {
                let _ = repo
                    .prune_telegram_session_cards(now_ms.saturating_sub(CARD_RETENTION_MS))
                    .await;
            }
            return;
        }
        if self.memory_cards.len() >= MAX_IN_MEMORY_CARDS
            && let Some(oldest_key) = self
                .memory_cards
                .iter()
                .min_by_key(|entry| entry.value().state.updated_at)
                .map(|entry| entry.key().clone())
        {
            self.memory_cards.remove(&oldest_key);
        }
        self.memory_cards
            .insert(session_id.to_owned(), card.clone());
    }

    async fn delete_card(&self, session_id: &str) {
        if let (Some(channel_id), Some(repo)) = (self.channel_id.as_deref(), self.repo.as_ref()) {
            let _ = repo
                .delete_telegram_session_card(channel_id, session_id)
                .await;
        }
        self.memory_cards.remove(session_id);
    }

    async fn deliver_live_card(
        &self,
        session_id: &str,
        event: &NotificationEvent,
        rendered: &RenderedEvent,
    ) -> Result<()> {
        let style = self.effective_style()?;
        let context = RenderContext {
            public_url: rendered.public_url.clone(),
        };
        let lock = self.session_lock(session_id);
        let mut guard = lock.lock().await;

        let mut existing = self
            .load_card(session_id)
            .await
            .filter(|c| c.chat_id == self.config.chat_id);

        if existing.is_none()
            && self.should_wait_for_stream_online(event)
            && let Ok(handoff_permit) = self.handoff_waiters.try_acquire()
        {
            let ready = self.session_card_notifier(session_id);
            let notified = ready.notified();
            tokio::pin!(notified);
            // Register the waiter before releasing `session_lock` so a concurrent
            // `StreamOnline` cannot save the card and notify between unlock and await.
            notified.as_mut().enable();
            drop(guard);

            let _ = tokio::time::timeout(STREAM_ONLINE_HANDOFF_TIMEOUT, notified).await;
            drop(handoff_permit);

            guard = lock.lock().await;
            existing = self
                .load_card(session_id)
                .await
                .filter(|c| c.chat_id == self.config.chat_id);
        }
        let _guard = guard;
        let mut state = existing
            .as_ref()
            .map(|c| c.state.clone())
            .unwrap_or_else(|| SessionCardState::from_event(session_id, event));
        let plan = state.apply(event);

        let mut active_card: Option<StoredCard> = None;

        // Try editing the existing session message in place first.
        if let Some(mut card) = existing {
            let limit = if card.has_photo {
                TELEGRAM_CAPTION_LIMIT
            } else {
                TELEGRAM_MESSAGE_LIMIT
            };
            let (text, entities, reply_markup) = state.render(
                &rendered.locale,
                style,
                &context,
                self.config.show_action_buttons,
                limit,
            );
            let (method, payload) = self.assemble_edit_payload(
                card.message_id,
                card.has_photo,
                text,
                entities,
                reply_markup,
            );
            match self.post_json(method, &payload).await? {
                TelegramApiOutcome::Ok { .. } | TelegramApiOutcome::NotModified => {
                    card.state = state.clone();
                    self.save_card(session_id, &card).await;
                    active_card = Some(card);
                }
                TelegramApiOutcome::MessageUneditable => {
                    self.delete_card(session_id).await;
                }
            }
        }

        // If an alert arrives with no existing live card (e.g. channel only subscribes to
        // high-priority alerts, or the previous card was deleted), send a single standalone alert
        // rather than inventing a fresh session card plus a second reply.
        if active_card.is_none() && plan.send_threaded_alert {
            return self.deliver_standalone(event, rendered).await;
        }

        // No editable card yet (first event for this session, or previous message deleted).
        if active_card.is_none() {
            let thread_id = self.resolve_topic_id(event);
            let silent = self.is_silent(event.priority());
            let mut sent_photo = false;
            let mut sent_message_id: Option<i64> = None;

            if plan.try_cover_photo
                && self.config.send_cover_photo
                && let Some(cover_url) = state.cover_url.as_deref()
            {
                let (caption, caption_entities, reply_markup) = state.render(
                    &rendered.locale,
                    style,
                    &context,
                    self.config.show_action_buttons,
                    TELEGRAM_CAPTION_LIMIT,
                );
                if let PhotoSendOutcome::Sent(mid) = self
                    .try_send_photo(PhotoSendRequest {
                        cover_url,
                        streamer_url: state.streamer_url.as_deref(),
                        caption: &caption,
                        caption_entities: &caption_entities,
                        message_thread_id: thread_id,
                        disable_notification: silent,
                        reply_markup: reply_markup.as_ref(),
                    })
                    .await
                {
                    sent_photo = true;
                    sent_message_id = mid;
                }
            }

            if !sent_photo {
                let (text, entities, reply_markup) = state.render(
                    &rendered.locale,
                    style,
                    &context,
                    self.config.show_action_buttons,
                    TELEGRAM_MESSAGE_LIMIT,
                );
                let payload = self.assemble_send_message_payload(
                    text,
                    entities,
                    thread_id,
                    silent,
                    reply_markup,
                    None,
                );
                if let TelegramApiOutcome::Ok { message_id } =
                    self.post_json("sendMessage", &payload).await?
                {
                    sent_message_id = message_id;
                }
            }

            if let Some(message_id) = sent_message_id {
                let card = StoredCard {
                    chat_id: self.config.chat_id.clone(),
                    message_id,
                    message_thread_id: thread_id,
                    has_photo: sent_photo,
                    state,
                };
                self.save_card(session_id, &card).await;
                if let Some((_, notifier)) = self.session_card_ready.remove(session_id) {
                    notifier.notify_waiters();
                }
                active_card = Some(card);
            }
        }

        // Failure and chat-link events also post a threaded reply underneath the live card so they ring clearly.
        if plan.send_threaded_alert {
            let reply_id = active_card.as_ref().map(|c| c.message_id);
            let card_thread = active_card.as_ref().map(|c| c.message_thread_id);
            let payload = self.build_standalone_payload(event, rendered, reply_id, card_thread)?;
            let _ = self.post_json("sendMessage", &payload).await?;
        }

        Ok(())
    }

    async fn deliver_standalone(
        &self,
        event: &NotificationEvent,
        rendered: &RenderedEvent,
    ) -> Result<()> {
        let style = self.effective_style()?;
        let thread_id = self.resolve_topic_id(event);
        let silent = self.is_silent(event.priority());
        let reply_markup = self
            .config
            .show_action_buttons
            .then(|| build_inline_keyboard(&rendered.actions))
            .flatten();

        if self.config.send_cover_photo
            && let Some(cover_url) = event.cover_url()
        {
            let (caption, caption_entities) =
                render_event_message(rendered, style, TELEGRAM_CAPTION_LIMIT);
            if matches!(
                self.try_send_photo(PhotoSendRequest {
                    cover_url,
                    streamer_url: event.streamer_url(),
                    caption: &caption,
                    caption_entities: &caption_entities,
                    message_thread_id: thread_id,
                    disable_notification: silent,
                    reply_markup: reply_markup.as_ref(),
                })
                .await,
                PhotoSendOutcome::Sent(_)
            ) {
                return Ok(());
            }
        }

        let payload = self.build_standalone_payload(event, rendered, None, None)?;
        let _ = self.post_json("sendMessage", &payload).await?;
        Ok(())
    }
}

#[async_trait]
impl NotificationChannel for TelegramChannel {
    fn channel_type(&self) -> &'static str {
        "telegram"
    }

    fn is_enabled(&self) -> bool {
        self.config.enabled && !self.config.bot_token.is_empty() && !self.config.chat_id.is_empty()
    }

    fn locale(&self) -> Option<&str> {
        self.config.locale.as_deref()
    }

    fn min_priority(&self) -> NotificationPriority {
        self.config.min_priority
    }

    async fn send(&self, event: &NotificationEvent) -> Result<()> {
        send_direct(self, event).await
    }

    async fn send_rendered(
        &self,
        event: &NotificationEvent,
        rendered: &RenderedEvent,
    ) -> Result<()> {
        if !self.is_enabled() {
            return Ok(());
        }

        if self.config.session_live_card
            && let Some(session_id) = event.session_id()
        {
            self.deliver_live_card(session_id, event, rendered).await?;
        } else {
            self.deliver_standalone(event, rendered).await?;
        }

        debug!("Telegram notification sent: {}", event.event_type());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::telegram::entities::{TRUNCATION_SUFFIX, truncate_message};
    use srec_core::CoreError;

    fn channel(mode: &str, locale: &str) -> TelegramChannel {
        TelegramChannel::new(
            TelegramConfig {
                parse_mode: mode.to_string(),
                locale: Some(locale.to_string()),
                ..Default::default()
            },
            crate::channels::DeliveryRoute::environment(),
        )
    }

    fn event(name: &str, title: &str) -> NotificationEvent {
        NotificationEvent::StreamOnline {
            streamer_id: "streamer".to_string(),
            streamer_name: name.to_string(),
            title: title.to_string(),
            category: Some("Games".to_string()),
            timestamp: jiff::Timestamp::now(),
            session_id: None,
            streamer_url: Some("https://live.example.com/room".to_string()),
            platform: Some("twitch".to_string()),
            cover_url: None,
        }
    }

    fn entity_text(payload: &Value, index: usize) -> String {
        let units: Vec<_> = payload["text"].as_str().unwrap().encode_utf16().collect();
        let entity = &payload["entities"][index];
        let offset = entity["offset"].as_u64().unwrap() as usize;
        let length = entity["length"].as_u64().unwrap() as usize;
        assert!(length > 0);
        String::from_utf16(&units[offset..offset + length])
            .expect("entity spans complete characters")
    }

    /// Every supported mode name, in any case, gives the same literal text
    /// with UTF-16 entities and no `parse_mode`; the empty mode gives the
    /// same text without entities; an unknown mode fails locally without
    /// echoing the configured value.
    #[test]
    fn parse_modes_send_literal_text_with_utf16_entities_or_fail_locally() {
        let special = "编😀 _*[]()~`>#+-=|{}.!\\ <b>&quot;";
        let event = event(special, special);
        for locale in ["en", "zh-CN"] {
            let baseline = channel("HTML", locale).build_payload(&event).unwrap();
            let plain = channel("", locale).build_payload(&event).unwrap();
            assert_eq!(plain["text"], baseline["text"]);
            assert!(plain.get("entities").is_none());
            assert!(plain.get("parse_mode").is_none());
            let error = channel("private-mode-value", locale)
                .build_payload(&event)
                .unwrap_err();
            assert!(matches!(
                error,
                crate::NotifyError::Core(CoreError::Configuration(_))
            ));
            assert!(!error.to_string().contains("private-mode-value"));
            for mode in [
                "HTML",
                "html",
                "Markdown",
                "markdown",
                "MarkdownV2",
                "markdownv2",
            ] {
                let payload = channel(mode, locale).build_payload(&event).unwrap();
                assert_eq!(payload, baseline);
                assert!(
                    payload.get("parse_mode").is_none(),
                    "text must never be parsed as markup"
                );
                let text = payload["text"].as_str().unwrap();
                assert!(text.contains(special));
                assert!(
                    !text.starts_with("🔔 🔴"),
                    "must not prepend duplicate priority emoji: {text}"
                );
                let entities = payload["entities"].as_array().unwrap();
                assert!(!entities.is_empty());
                for idx in 0..entities.len() {
                    assert!(!entity_text(&payload, idx).is_empty());
                }
                assert!(
                    payload["reply_markup"]["inline_keyboard"][0][0]["url"]
                        == "https://live.example.com/room"
                );
            }
        }
    }

    #[test]
    fn long_titles_and_bodies_clip_entities_before_truncation_marker() {
        let long = "😀中文<&_*[]\\".repeat(1000);
        for event in [event(&long, "short body"), event("short name", &long)] {
            let payload = channel("HTML", "en").build_payload(&event).unwrap();
            let text = payload["text"].as_str().unwrap();
            assert!(text.encode_utf16().count() <= TELEGRAM_MESSAGE_LIMIT);
            assert!(text.ends_with(TRUNCATION_SUFFIX));
            let retained_units = text
                .strip_suffix(TRUNCATION_SUFFIX)
                .unwrap()
                .encode_utf16()
                .count();
            for (index, entity) in payload["entities"].as_array().unwrap().iter().enumerate() {
                let end = entity["offset"].as_u64().unwrap() + entity["length"].as_u64().unwrap();
                assert!(end as usize <= retained_units);
                assert!(!entity_text(&payload, index).is_empty());
            }
        }
    }

    #[test]
    fn long_details_collapse_into_expandable_blockquote() {
        let ch = channel("HTML", "zh-CN");
        let gpu = NotificationEvent::GpuUnavailable {
            error_kind: "nvml_unknown_error".into(),
            message: "NVML failed".into(),
            timestamp: jiff::Timestamp::now(),
        };
        let payload = ch.build_payload(&gpu).unwrap();
        let has_expandable = payload["entities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "expandable_blockquote");
        assert!(has_expandable, "long GPU guidance should collapse");
    }

    #[test]
    fn truncation_preserves_utf8_scalars_and_handles_small_budgets() {
        assert_eq!(truncate_message("hello", 5), ("hello".to_string(), 5));
        assert_eq!(truncate_message("😀中", 3), ("😀中".to_string(), 3));
        for budget in 0..40 {
            let (text, retained) = truncate_message(&"😀e\u{301}中文<&_*\\".repeat(20), budget);
            assert!(text.encode_utf16().count() <= budget);
            assert!(retained <= text.encode_utf16().count());
            assert!(String::from_utf16(&text.encode_utf16().collect::<Vec<_>>()).is_ok());
        }
        let (text, retained) = truncate_message(&"😀".repeat(3000), TELEGRAM_MESSAGE_LIMIT);
        assert!(text.ends_with(TRUNCATION_SUFFIX));
        assert_eq!(retained % 2, 0, "no surrogate pair is split");
    }

    #[tokio::test]
    async fn download_started_waits_for_concurrent_stream_online_card_handoff() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let recorded = Arc::new(tokio::sync::Mutex::new(Vec::<(String, Value)>::new()));
        let recorded_srv = recorded.clone();
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut expected_len = None;
                let mut header_end = None;
                loop {
                    let n = socket.read(&mut chunk).await.unwrap();
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if header_end.is_none()
                        && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let headers = String::from_utf8_lossy(&buf[..pos]);
                        for line in headers.lines() {
                            if let Some((name, val)) = line.split_once(':')
                                && name.eq_ignore_ascii_case("content-length")
                            {
                                expected_len = val.trim().parse::<usize>().ok();
                            }
                        }
                    }
                    if let (Some(h_end), Some(len)) = (header_end, expected_len)
                        && buf.len() >= h_end + len
                    {
                        break;
                    }
                }
                let h_end = header_end.unwrap_or(buf.len());
                let req_line = String::from_utf8_lossy(&buf[..h_end])
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                let path = req_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned();
                let body: Value = serde_json::from_slice(&buf[h_end..]).unwrap_or(Value::Null);
                recorded_srv.lock().await.push((path, body));

                let resp_body = r#"{"ok":true,"result":{"message_id":42,"chat":{"id":-100123}}}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            }
        });

        let bot_token = "9999:unit-handoff-race-token";
        override_telegram_api_base(bot_token, &format!("http://{addr}"));
        let ch = Arc::new(
            TelegramChannel::new(
                TelegramConfig {
                    enabled: true,
                    bot_token: bot_token.to_string(),
                    chat_id: "-100123".to_string(),
                    min_priority: NotificationPriority::Low,
                    locale: Some("en".to_string()),
                    session_live_card: true,
                    send_cover_photo: false,
                    topic_routes: TelegramTopicRoutes {
                        stream: Some(10),
                        download: Some(20),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                crate::channels::DeliveryRoute::Fixed(
                    srec_core::domain::proxy::ProxyTarget::Direct,
                ),
            )
            .with_stream_online_handoff(true),
        );

        let started = NotificationEvent::DownloadStarted {
            streamer_id: "s1".into(),
            streamer_name: "Ace".into(),
            session_id: "sess-race".into(),
            timestamp: jiff::Timestamp::now(),
        };
        let online = NotificationEvent::StreamOnline {
            streamer_id: "s1".into(),
            streamer_name: "Ace".into(),
            title: "Live now".into(),
            category: Some("Games".into()),
            timestamp: jiff::Timestamp::now(),
            session_id: Some("sess-race".into()),
            streamer_url: None,
            platform: Some("twitch".into()),
            cover_url: None,
        };

        let ch_dl = ch.clone();
        let dl_task = tokio::spawn(async move { ch_dl.send(&started).await });
        tokio::time::sleep(Duration::from_millis(30)).await;
        ch.send(&online).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), dl_task)
            .await
            .expect("download task finishes promptly")
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .expect("mock Bot API receives both requests")
            .unwrap();

        let calls = recorded.lock().await;
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert!(calls[0].0.ends_with("/sendMessage"), "{calls:?}");
        assert_eq!(calls[0].1["message_thread_id"], 10);
        assert!(calls[1].0.ends_with("/editMessageText"), "{calls:?}");
        assert_eq!(calls[1].1["message_id"], 42);
    }
}
