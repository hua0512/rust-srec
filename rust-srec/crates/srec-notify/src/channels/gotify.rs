//! Gotify notification channel.
//!
//! Sends messages via the Gotify REST API (`POST /message?token=<app_token>`).

use async_trait::async_trait;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::debug;

use super::http::{DeliveryRoute, HttpDelivery, RetryPolicy};
use super::{NotificationChannel, send_direct};
use crate::NotifyResult as Result;
use crate::events::presentation::{format_markdown_code_block, format_markdown_inline_code};
use crate::events::{NotificationEvent, NotificationPriority, RenderedEvent, render_progress_bar};

/// Gotify channel configuration.
#[derive(Clone, Serialize, Deserialize)]
pub struct GotifyConfig {
    /// Stable channel instance identifier (recommended).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Optional display name for this channel instance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether the channel is enabled.
    pub enabled: bool,
    /// Gotify server base URL (e.g. `https://gotify.example.com`).
    pub server_url: String,
    /// Gotify application token.
    pub app_token: String,
    /// Minimum priority level to send (default: Normal).
    #[serde(default)]
    pub min_priority: NotificationPriority,
    /// Language for the rendered title and body; `None` follows the process-wide locale.
    /// See [`NotificationEvent::title_in`] for locale fallback.
    #[serde(default)]
    pub locale: Option<String>,
    /// Request timeout in seconds.
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
}

impl std::fmt::Debug for GotifyConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GotifyConfig")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("enabled", &self.enabled)
            .field("server_url", &"[REDACTED]")
            .field("app_token", &"[REDACTED]")
            .field("min_priority", &self.min_priority)
            .field("locale", &self.locale)
            .field("timeout_secs", &self.timeout_secs)
            .finish()
    }
}

fn default_timeout() -> u64 {
    30
}

impl Default for GotifyConfig {
    fn default() -> Self {
        Self {
            id: None,
            name: None,
            enabled: false,
            server_url: String::new(),
            app_token: String::new(),
            min_priority: NotificationPriority::Normal,
            locale: None,
            timeout_secs: default_timeout(),
        }
    }
}

/// Gotify notification channel.
pub struct GotifyChannel {
    config: GotifyConfig,
    http: HttpDelivery,
    /// Pre-computed message endpoint (without token query param).
    message_url: String,
}

impl GotifyChannel {
    /// Create a new Gotify channel.
    pub fn new(config: GotifyConfig, route: DeliveryRoute) -> Self {
        let message_url = format!("{}/message", config.server_url.trim_end_matches('/'));
        let http = HttpDelivery::new(
            "gotify",
            std::time::Duration::from_secs(config.timeout_secs),
            route,
        );
        Self {
            config,
            http,
            message_url,
        }
    }

    fn build_rendered_payload(
        &self,
        event: &NotificationEvent,
        rendered: &RenderedEvent,
    ) -> serde_json::Value {
        let title = match &rendered.severity_badge {
            Some(badge) => format!("{} {} · {badge}", rendered.icon, rendered.heading),
            None => format!("{} {}", rendered.icon, rendered.heading),
        };

        let mut sections: Vec<String> = Vec::new();
        if let Some(summary) = &rendered.summary
            && !summary.trim().is_empty()
        {
            sections.push(format!("> {}", summary.trim().replace('\n', "\n> ")));
        }
        if let Some(progress) = &rendered.progress {
            sections.push(format!(
                "**{}**\n{} `{}`",
                progress.label,
                render_progress_bar(progress.ratio, 10),
                progress.caption
            ));
        }
        if !rendered.fields.is_empty() {
            let rows: Vec<String> = rendered
                .fields
                .iter()
                .map(|f| {
                    if f.code {
                        format!(
                            "- **{}**: {}",
                            f.label,
                            format_markdown_inline_code(&f.value)
                        )
                    } else {
                        format!("- **{}**: {}", f.label, f.value)
                    }
                })
                .collect();
            sections.push(rows.join("\n"));
        }
        if let Some(details) = &rendered.details
            && !details.body.trim().is_empty()
        {
            if details.monospace {
                sections.push(format!(
                    "**{}**\n{}",
                    details.label,
                    format_markdown_code_block(details.body.trim())
                ));
            } else {
                sections.push(format!("**{}**\n\n{}", details.label, details.body.trim()));
            }
        }
        if !rendered.actions.is_empty() {
            let links: Vec<String> = rendered
                .actions
                .iter()
                .map(|a| format!("[{}](<{}>)", a.label, a.url))
                .collect();
            sections.push(links.join(" · "));
        }
        sections.push(format!(
            "*{} · {} · {}*",
            rendered.formatted_time, rendered.event_label, rendered.priority_label
        ));

        let mut extras = json!({
            "client::display": {
                "contentType": "text/markdown"
            }
        });
        if let Some(url) = rendered.primary_url() {
            extras["client::notification"] = json!({
                "click": { "url": url }
            });
        }

        json!({
            "title": title,
            "message": sections.join("\n\n"),
            "priority": event.priority().as_int(),
            "extras": extras,
        })
    }
}

#[async_trait]
impl NotificationChannel for GotifyChannel {
    fn channel_type(&self) -> &'static str {
        "gotify"
    }

    fn is_enabled(&self) -> bool {
        self.config.enabled
            && !self.config.server_url.is_empty()
            && !self.config.app_token.is_empty()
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

        let request = self
            .http
            .request(Method::POST, &self.message_url)
            .await?
            .query(&[("token", &self.config.app_token)])
            .json(&payload);
        self.http.send(request, RetryPolicy::None).await?;

        debug!("Gotify notification sent: {}", event.event_type());
        Ok(())
    }
}
