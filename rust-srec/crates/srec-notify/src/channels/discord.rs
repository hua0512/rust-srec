//! Discord webhook notification channel.
//!
//! Implements Discord's recommended rate limit handling:
//! - No hardcoded rate limits
//! - Parses response headers (X-RateLimit-*)
//! - Retries on 429 responses respecting Retry-After header

use async_trait::async_trait;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::debug;

use super::http::{DEFAULT_TIMEOUT, DeliveryRoute, HttpDelivery, RetryPolicy};
use super::{NotificationChannel, send_direct};
use crate::NotifyResult as Result;
use crate::events::presentation::{format_markdown_code_block, format_markdown_inline_code};
use crate::events::{NotificationEvent, NotificationPriority, RenderedEvent, render_progress_bar};
use srec_core::utils::text::truncate_chars;

/// Discord channel configuration.
#[derive(Clone, Serialize, Deserialize)]
pub struct DiscordConfig {
    /// Stable channel instance identifier (recommended).
    ///
    /// When provided, this is used to derive the runtime channel key so reordering the config
    /// does not reset circuit breaker history.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Optional display name for this channel instance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether the channel is enabled.
    pub enabled: bool,
    /// Discord webhook URL.
    pub webhook_url: String,
    /// Optional username for the webhook.
    pub username: Option<String>,
    /// Optional avatar URL for the webhook.
    pub avatar_url: Option<String>,
    /// Minimum priority level to send (default: Normal).
    #[serde(default)]
    pub min_priority: NotificationPriority,
    /// Language for the rendered title and body; `None` follows the process-wide locale.
    /// See [`NotificationEvent::title_in`] for locale fallback.
    #[serde(default)]
    pub locale: Option<String>,
}

impl std::fmt::Debug for DiscordConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscordConfig")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("enabled", &self.enabled)
            .field("webhook_url", &"[REDACTED]")
            .field("username", &self.username)
            .field(
                "avatar_url",
                &self.avatar_url.as_ref().map(|_| "[REDACTED]"),
            )
            .field("min_priority", &self.min_priority)
            .field("locale", &self.locale)
            .finish()
    }
}

impl Default for DiscordConfig {
    fn default() -> Self {
        Self {
            id: None,
            name: None,
            enabled: false,
            webhook_url: String::new(),
            username: Some("rust-srec".to_string()),
            avatar_url: None,
            min_priority: NotificationPriority::Normal,
            locale: None,
        }
    }
}

/// Discord notification channel.
pub struct DiscordChannel {
    config: DiscordConfig,
    http: HttpDelivery,
}

impl DiscordChannel {
    /// Create a new Discord channel.
    pub fn new(config: DiscordConfig, route: DeliveryRoute) -> Self {
        Self {
            config,
            http: HttpDelivery::new("discord", DEFAULT_TIMEOUT, route),
        }
    }

    fn build_rendered_payload(
        &self,
        event: &NotificationEvent,
        rendered: &RenderedEvent,
    ) -> serde_json::Value {
        let mut title = format!("{} {}", rendered.icon, rendered.heading);
        if let Some(badge) = &rendered.severity_badge {
            title.push_str(&format!(" · {badge}"));
        }

        let mut desc_parts: Vec<String> = Vec::new();
        if let Some(summary) = &rendered.summary
            && !summary.trim().is_empty()
        {
            desc_parts.push(summary.trim().to_owned());
        }
        if let Some(progress) = &rendered.progress {
            desc_parts.push(format!(
                "**{}**\n{} `{}`",
                progress.label,
                render_progress_bar(progress.ratio, 10),
                progress.caption
            ));
        }
        if let Some(details) = &rendered.details
            && !details.body.trim().is_empty()
        {
            let body = truncate_chars(details.body.trim(), 1500);
            if details.monospace {
                desc_parts.push(format!(
                    "**{}**\n{}",
                    details.label,
                    format_markdown_code_block(&body)
                ));
            } else {
                desc_parts.push(format!("**{}**\n{body}", details.label));
            }
        }
        if !rendered.actions.is_empty() {
            let links: Vec<String> = rendered
                .actions
                .iter()
                .map(|a| format!("[{}](<{}>)", a.label, a.url))
                .collect();
            desc_parts.push(links.join(" · "));
        }

        let fields: Vec<serde_json::Value> = rendered
            .fields
            .iter()
            .filter(|f| !f.label.trim().is_empty() && !f.value.trim().is_empty())
            .take(25)
            .map(|f| {
                let value = if f.code {
                    format_markdown_inline_code(&truncate_chars(&f.value, 900))
                } else {
                    truncate_chars(&f.value, 900)
                };
                json!({
                    "name": f.label,
                    "value": value,
                    "inline": f.inline,
                })
            })
            .collect();

        let mut embed = json!({
            "title": truncate_chars(&title, 256),
            "color": rendered.tone.color_hex(),
            "timestamp": event.timestamp().to_string(),
            "footer": {
                "text": format!("{} · {}", rendered.priority_label, rendered.event_label)
            }
        });

        if !desc_parts.is_empty() {
            embed["description"] = json!(truncate_chars(&desc_parts.join("\n\n"), 4096));
        }
        if !fields.is_empty() {
            embed["fields"] = json!(fields);
        }
        if let Some(url) = rendered.primary_url() {
            embed["url"] = json!(url);
        }
        if let Some(cover) = event.cover_url().filter(|u| u.starts_with("https://")) {
            embed["image"] = json!({ "url": cover });
        }

        let mut payload = json!({
            "embeds": [embed]
        });

        if let Some(username) = &self.config.username {
            payload["username"] = json!(username);
        }
        if let Some(avatar_url) = &self.config.avatar_url {
            payload["avatar_url"] = json!(avatar_url);
        }

        payload
    }

    async fn send_with_retry(&self, payload: &serde_json::Value) -> Result<()> {
        let request = self
            .http
            .request(Method::POST, &self.config.webhook_url)
            .await?
            .json(payload);
        self.http.send(request, RetryPolicy::Discord).await
    }
}

#[async_trait]
impl NotificationChannel for DiscordChannel {
    fn channel_type(&self) -> &'static str {
        "discord"
    }

    fn is_enabled(&self) -> bool {
        self.config.enabled && !self.config.webhook_url.is_empty()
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

        let payload = self.build_rendered_payload(event, rendered);
        self.send_with_retry(&payload).await?;

        debug!("Discord notification sent: {}", event.event_type());
        Ok(())
    }
}
