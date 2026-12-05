//! Email notification channel using SMTP.

use async_trait::async_trait;
use lettre::message::{Mailbox, MultiPart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde::{Deserialize, Serialize};
use tokio::sync::OnceCell;
use tracing::debug;

use super::{NotificationChannel, send_direct};
use crate::NotifyResult as Result;
use crate::events::{NotificationEvent, NotificationPriority, RenderedEvent, render_progress_bar};

/// Email channel configuration.
#[derive(Clone, Serialize, Deserialize)]
pub struct EmailConfig {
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
    /// SMTP server host.
    pub smtp_host: String,
    /// SMTP server port.
    pub smtp_port: u16,
    /// SMTP username.
    pub smtp_username: Option<String>,
    /// SMTP password.
    pub smtp_password: Option<String>,
    /// Use TLS.
    pub use_tls: bool,
    /// Sender email address.
    pub from_address: String,
    /// Recipient email addresses.
    pub to_addresses: Vec<String>,
    /// Minimum priority level to send (default: High).
    #[serde(default = "default_email_priority")]
    pub min_priority: NotificationPriority,
    /// Language for the rendered title and body; `None` follows the process-wide locale.
    /// See [`NotificationEvent::title_in`] for locale fallback.
    #[serde(default)]
    pub locale: Option<String>,
}

impl std::fmt::Debug for EmailConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmailConfig")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("enabled", &self.enabled)
            .field("smtp_host", &self.smtp_host)
            .field("smtp_port", &self.smtp_port)
            .field(
                "smtp_username",
                &self.smtp_username.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "smtp_password",
                &self.smtp_password.as_ref().map(|_| "[REDACTED]"),
            )
            .field("use_tls", &self.use_tls)
            .field("from_address", &"[REDACTED]")
            .field("recipient_count", &self.to_addresses.len())
            .field("min_priority", &self.min_priority)
            .field("locale", &self.locale)
            .finish()
    }
}

fn default_email_priority() -> NotificationPriority {
    NotificationPriority::High
}

impl Default for EmailConfig {
    fn default() -> Self {
        Self {
            id: None,
            name: None,
            enabled: false,
            smtp_host: "localhost".to_string(),
            smtp_port: 587,
            smtp_username: None,
            smtp_password: None,
            use_tls: true,
            from_address: String::new(),
            to_addresses: Vec::new(),
            min_priority: NotificationPriority::High,
            locale: None,
        }
    }
}

/// Email notification channel.
pub struct EmailChannel {
    config: EmailConfig,
    // Each immutable channel owns its pool; admitted deliveries retain that
    // channel even when a configuration reload publishes a replacement.
    transport: OnceCell<AsyncSmtpTransport<Tokio1Executor>>,
}

impl EmailChannel {
    /// Create a new Email channel.
    pub fn new(config: EmailConfig) -> Self {
        Self {
            config,
            transport: OnceCell::new(),
        }
    }

    /// Build the email subject.
    fn build_subject(&self, rendered: &RenderedEvent) -> String {
        match &rendered.severity_badge {
            Some(badge) => format!(
                "[rust-srec · {badge}] {} {}",
                rendered.icon, rendered.heading
            ),
            None => format!("[rust-srec] {} {}", rendered.icon, rendered.heading),
        }
    }

    /// Build the email body (plain text).
    fn build_body_text(&self, rendered: &RenderedEvent) -> String {
        let mut lines = vec![format!("{} {}", rendered.icon, rendered.heading)];
        if let Some(summary) = &rendered.summary
            && !summary.trim().is_empty()
        {
            lines.push(String::new());
            lines.push(summary.trim().to_owned());
        }
        if let Some(progress) = &rendered.progress {
            lines.push(String::new());
            lines.push(format!(
                "{}: {} {}",
                progress.label,
                render_progress_bar(progress.ratio, 10),
                progress.caption
            ));
        }
        if !rendered.fields.is_empty() {
            lines.push(String::new());
            for field in &rendered.fields {
                lines.push(format!("{}: {}", field.label, field.value));
            }
        }
        if let Some(details) = &rendered.details
            && !details.body.trim().is_empty()
        {
            lines.push(String::new());
            lines.push(format!("--- {} ---", details.label));
            lines.push(details.body.trim().to_owned());
        }
        if !rendered.actions.is_empty() {
            lines.push(String::new());
            for action in &rendered.actions {
                lines.push(format!("{}: {}", action.label, action.url));
            }
        }
        lines.push(String::new());
        lines.push(format!(
            "{} · {} · {}",
            rendered.priority_label, rendered.event_label, rendered.formatted_datetime
        ));
        lines.join("\n")
    }

    /// Build the email body (HTML).
    fn build_body_html(&self, rendered: &RenderedEvent) -> String {
        let accent = rendered.tone.css_color();
        let heading = escape_html(&format!("{} {}", rendered.icon, rendered.heading));
        let badge_html = rendered
            .severity_badge
            .as_deref()
            .map(|badge| {
                format!(
                    r#"<span style="display:inline-block;margin-left:8px;padding:2px 8px;border-radius:999px;background:{accent};color:#ffffff;font-size:12px;font-weight:600;vertical-align:middle;">{}</span>"#,
                    escape_html(badge)
                )
            })
            .unwrap_or_default();

        let summary_html = rendered
            .summary
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                format!(
                    r#"<div style="margin:16px 0;padding:12px 14px;border-left:3px solid {accent};background:#f8fafc;border-radius:0 6px 6px 0;color:#0f172a;font-size:14px;line-height:1.5;white-space:pre-wrap;">{}</div>"#,
                    escape_html(s)
                )
            })
            .unwrap_or_default();

        let progress_html = rendered
            .progress
            .as_ref()
            .map(|p| {
                let pct = ((p.ratio.clamp(0.0, 1.0)) * 100.0).round() as u8;
                format!(
                    r#"<div style="margin:16px 0;">
                        <div style="font-size:12px;color:#475569;margin-bottom:6px;font-weight:600;">{} · <span style="font-family:ui-monospace,SFMono-Regular,Menlo,monospace;">{}</span></div>
                        <div style="height:8px;width:100%;background:#e2e8f0;border-radius:999px;overflow:hidden;">
                            <div style="height:8px;width:{pct}%;background:{accent};border-radius:999px;"></div>
                        </div>
                    </div>"#,
                    escape_html(&p.label),
                    escape_html(&p.caption)
                )
            })
            .unwrap_or_default();

        let fields_html = if rendered.fields.is_empty() {
            String::new()
        } else {
            let mut rows = String::new();
            for field in &rendered.fields {
                let value_html = if field.code {
                    format!(
                        r#"<code style="font-family:ui-monospace,SFMono-Regular,Menlo,monospace;background:#f1f5f9;padding:2px 6px;border-radius:4px;font-size:12px;color:#0f172a;word-break:break-all;">{}</code>"#,
                        escape_html(&field.value)
                    )
                } else {
                    escape_html(&field.value)
                };
                rows.push_str(&format!(
                    r#"<tr><td style="padding:6px 12px 6px 0;color:#64748b;font-size:13px;white-space:nowrap;vertical-align:top;">{}</td><td style="padding:6px 0;color:#0f172a;font-size:13px;vertical-align:top;">{value_html}</td></tr>"#,
                    escape_html(&field.label)
                ));
            }
            format!(
                r#"<table role="presentation" style="width:100%;border-collapse:collapse;margin:14px 0;">{rows}</table>"#
            )
        };

        let details_html = rendered
            .details
            .as_ref()
            .filter(|d| !d.body.trim().is_empty())
            .map(|d| {
                let font = if d.monospace {
                    "font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;"
                } else {
                    "font-size:13px;"
                };
                let body_trimmed = d.body.trim();
                let is_long = body_trimmed.contains('\n') || body_trimmed.chars().count() > 240;
                if is_long {
                    format!(
                        r#"<details style="margin:16px 0;border:1px solid #e2e8f0;border-radius:8px;overflow:hidden;">
                            <summary style="padding:8px 12px;background:#f8fafc;font-size:12px;font-weight:600;color:#334155;cursor:pointer;">{}</summary>
                            <div style="padding:12px;background:#ffffff;border-top:1px solid #e2e8f0;color:#1e293b;line-height:1.55;white-space:pre-wrap;word-break:break-word;{font}">{}</div>
                        </details>"#,
                        escape_html(&d.label),
                        escape_html(body_trimmed)
                    )
                } else {
                    format!(
                        r#"<div style="margin:16px 0;border:1px solid #e2e8f0;border-radius:8px;overflow:hidden;">
                            <div style="padding:8px 12px;background:#f8fafc;border-bottom:1px solid #e2e8f0;font-size:12px;font-weight:600;color:#334155;">{}</div>
                            <div style="padding:12px;background:#ffffff;color:#1e293b;line-height:1.55;white-space:pre-wrap;word-break:break-word;{font}">{}</div>
                        </div>"#,
                        escape_html(&d.label),
                        escape_html(body_trimmed)
                    )
                }
            })
            .unwrap_or_default();

        let actions_html = if rendered.actions.is_empty() {
            String::new()
        } else {
            let mut buttons = String::new();
            for (idx, action) in rendered.actions.iter().enumerate() {
                let (bg, fg, border) = if idx == 0 {
                    (accent, "#ffffff", accent)
                } else {
                    ("#ffffff", "#0f172a", "#cbd5e1")
                };
                buttons.push_str(&format!(
                    r#"<a href="{}" style="display:inline-block;margin-right:8px;margin-top:8px;padding:8px 14px;border-radius:6px;background:{bg};color:{fg};border:1px solid {border};text-decoration:none;font-size:13px;font-weight:600;">{}</a>"#,
                    escape_html(&action.url),
                    escape_html(&action.label)
                ));
            }
            format!(r#"<div style="margin:12px 0 4px;">{buttons}</div>"#)
        };

        let footer = escape_html(&format!(
            "{} · {} · {}",
            rendered.priority_label, rendered.event_label, rendered.formatted_datetime
        ));

        format!(
            r#"<!DOCTYPE html>
<html>
<body style="margin:0;padding:24px;background:#f1f5f9;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;color:#0f172a;">
  <div style="max-width:600px;margin:0 auto;background:#ffffff;border-radius:12px;border:1px solid #e2e8f0;overflow:hidden;box-shadow:0 1px 3px rgba(15,23,42,0.06);">
    <div style="height:4px;background:{accent};"></div>
    <div style="padding:20px 24px;">
      <h2 style="margin:0;font-size:18px;line-height:1.35;color:#0f172a;">{heading}{badge_html}</h2>
      {summary_html}
      {progress_html}
      {fields_html}
      {details_html}
      {actions_html}
    </div>
    <div style="padding:12px 24px;background:#f8fafc;border-top:1px solid #e2e8f0;color:#64748b;font-size:12px;">
      rust-srec · {footer}
    </div>
  </div>
</body>
</html>"#
        )
    }

    fn build_rendered_message(
        &self,
        _event: &NotificationEvent,
        rendered: &RenderedEvent,
    ) -> Result<Message> {
        let from = parse_mailbox(&self.config.from_address, "sender")?;
        let mut builder = Message::builder()
            .from(from)
            .subject(self.build_subject(rendered));

        for address in &self.config.to_addresses {
            builder = builder.to(parse_mailbox(address, "recipient")?);
        }

        builder
            .multipart(MultiPart::alternative_plain_html(
                self.build_body_text(rendered),
                self.build_body_html(rendered),
            ))
            .map_err(|error| crate::NotifyError::config(format!("Invalid email message: {error}")))
    }

    fn build_transport(&self) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
        let host = self.config.smtp_host.trim();
        if host.is_empty() {
            return Err(crate::NotifyError::config("SMTP host cannot be empty"));
        }

        let mut builder = if self.config.use_tls {
            if self.config.smtp_port == 465 {
                AsyncSmtpTransport::<Tokio1Executor>::relay(host)
            } else {
                AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)
            }
            .map_err(|error| {
                crate::NotifyError::config(format!("Invalid SMTP TLS configuration: {error}"))
            })?
        } else {
            AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)
        };

        builder = builder.port(self.config.smtp_port);
        match (&self.config.smtp_username, &self.config.smtp_password) {
            (Some(username), Some(password))
                if !username.trim().is_empty() && !password.is_empty() =>
            {
                builder = builder.credentials(Credentials::new(
                    username.trim().to_string(),
                    password.clone(),
                ));
            }
            (None, None) => {}
            (Some(username), None) if username.trim().is_empty() => {}
            (None, Some(password)) if password.is_empty() => {}
            _ => {
                return Err(crate::NotifyError::config(
                    "SMTP username and password must either both be configured or both be absent",
                ));
            }
        }

        Ok(builder.build())
    }
}

#[async_trait]
impl NotificationChannel for EmailChannel {
    fn channel_type(&self) -> &'static str {
        "email"
    }

    fn is_enabled(&self) -> bool {
        self.config.enabled
            && !self.config.smtp_host.is_empty()
            && !self.config.from_address.is_empty()
            && !self.config.to_addresses.is_empty()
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

        let message = self.build_rendered_message(event, rendered)?;
        let transport = self
            .transport
            .get_or_try_init(|| async { self.build_transport() })
            .await?;
        transport.send(message).await.map_err(|error| {
            crate::NotifyError::other(format!("Email delivery via SMTP failed: {error}"))
        })?;

        debug!(
            event_type = event.event_type(),
            "Email notification delivered"
        );
        Ok(())
    }
}

fn parse_mailbox(address: &str, kind: &str) -> Result<Mailbox> {
    address.trim().parse().map_err(|error| {
        crate::NotifyError::config(format!("Invalid email {kind} address '{address}': {error}"))
    })
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
