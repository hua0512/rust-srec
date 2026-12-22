//! Channel-agnostic structured notification view model.
//!
//! Translates a [`NotificationEvent`] plus optional runtime [`RenderContext`]
//! into clean, structured metadata (single semantic icon, accent tone, heading,
//! highlight summary, progress bar, key-value fields, collapsible details,
//! localized footer metadata, local-timezone timestamps, and deep-link actions)
//! so Telegram, Discord, Email, and Gotify can render rich native layouts
//! without duplicating event matching logic.

use jiff::Timestamp;
use jiff::tz::TimeZone;

use srec_core::domain::credential::{CredentialEvent, UnavailableReason};
use srec_core::utils::text::{format_bytes, format_duration};
use srec_core::utils::url::normalize_public_url;

use super::render::{credential_scope_text, throttled_route, unavailable_reason_key};
use super::{BigoNotificationProblem, NotificationEvent, NotificationPriority};
use crate::i18n::t_str_in;

/// Semantic visual accent shared by rich notification channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventTone {
    Live,
    Success,
    Info,
    Warning,
    Critical,
    Neutral,
}

impl EventTone {
    /// RGB hex color for embeds and HTML cards.
    pub fn color_hex(self) -> u32 {
        match self {
            Self::Live => 0xef4444,
            Self::Success => 0x22c55e,
            Self::Info => 0x3b82f6,
            Self::Warning => 0xf59e0b,
            Self::Critical => 0xdc2626,
            Self::Neutral => 0x64748b,
        }
    }

    /// CSS `#rrggbb` color string.
    pub fn css_color(self) -> &'static str {
        match self {
            Self::Live => "#ef4444",
            Self::Success => "#22c55e",
            Self::Info => "#3b82f6",
            Self::Warning => "#f59e0b",
            Self::Critical => "#dc2626",
            Self::Neutral => "#64748b",
        }
    }
}

/// Target category for an interactive notification link/button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    StreamRoom,
    Session,
    Job,
    Streamer,
    Health,
    Settings,
    Presets,
    Console,
}

/// Format a long identifier (such as a 36-char UUID) as `#<first 8 chars>` so
/// mobile cards and footers stay on a single line, while keeping already-short
/// identifiers intact.
pub fn short_id(id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.chars().count() > 12 {
        let prefix: String = trimmed.chars().take(8).collect();
        format!("#{prefix}")
    } else {
        trimmed.to_owned()
    }
}

/// Structured key-value metadata row inside a rendered notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedField {
    pub label: String,
    pub value: String,
    /// Render value in monospace / copyable inline code when supported.
    pub code: bool,
    /// Hint for compact two-column layouts (Discord embed fields, Email table).
    pub inline: bool,
}

/// Optional long-form diagnostic or guidance section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedDetail {
    pub label: String,
    pub body: String,
    /// True for raw diagnostic output / stack traces; false for localized prose
    /// that may contain inline `` `code` `` spans.
    pub monospace: bool,
}

/// Optional threshold / capacity bar rendered for resource and queue alerts.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderedProgress {
    pub label: String,
    /// Clamped 0.0..=1.0 fill ratio.
    pub ratio: f64,
    pub caption: String,
}

impl Eq for RenderedProgress {}

/// Deep-link action button/link attached to a notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedAction {
    pub label: String,
    pub url: String,
    pub kind: ActionKind,
}

/// Runtime context shared across channels during a delivery pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenderContext {
    /// Normalized public Web UI base URL without trailing slash.
    pub public_url: Option<String>,
}

impl RenderContext {
    /// Resolve from an optional database setting, falling back to
    /// `RUST_SREC_PUBLIC_URL` when unset or blank.
    pub fn from_public_url(db_public_url: Option<&str>) -> Self {
        let env_url = std::env::var("RUST_SREC_PUBLIC_URL").ok();
        let raw = db_public_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| env_url.as_deref().map(str::trim).filter(|s| !s.is_empty()));
        let public_url = raw.and_then(|value| normalize_public_url(value).ok().flatten());
        Self { public_url }
    }

    pub fn console_url(&self, path: &str) -> Option<String> {
        let base = self.public_url.as_deref()?;
        let suffix = path.trim_start_matches('/');
        Some(format!("{base}/{suffix}"))
    }
}

/// Structured presentation fields carried by [`super::RenderedEvent`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EventPresentation {
    pub icon: &'static str,
    pub tone: EventTone,
    pub heading: String,
    pub severity_badge: Option<String>,
    pub summary: Option<String>,
    pub progress: Option<RenderedProgress>,
    pub fields: Vec<RenderedField>,
    pub details: Option<RenderedDetail>,
    pub priority_label: String,
    pub event_label: String,
    pub hashtag: &'static str,
    pub formatted_time: String,
    pub formatted_datetime: String,
    pub actions: Vec<RenderedAction>,
}

/// Format `timestamp` as `HH:MM:SS` in the process/system timezone (`TZ`).
pub fn format_local_time(timestamp: Timestamp) -> String {
    let zoned = timestamp.to_zoned_datetime(TimeZone::system());
    zoned.strftime("%H:%M:%S").to_string()
}

/// Format `timestamp` as `YYYY-MM-DD HH:MM:SS <offset/tz>` in the process/system timezone (`TZ`).
pub fn format_local_datetime(timestamp: Timestamp) -> String {
    let tz = TimeZone::system();
    let zoned = timestamp.to_zoned_datetime(tz);
    let offset = zoned.offset();
    if offset.seconds() == 0 {
        format!("{} UTC", zoned.strftime("%Y-%m-%d %H:%M:%S"))
    } else {
        let total_mins = offset.seconds() / 60;
        let sign = if total_mins >= 0 { '+' } else { '-' };
        let abs_mins = total_mins.unsigned_abs();
        let hours = abs_mins / 60;
        let mins = abs_mins % 60;
        format!(
            "{} {sign}{hours:02}:{mins:02}",
            zoned.strftime("%Y-%m-%d %H:%M:%S")
        )
    }
}

/// Render a clean 10-cell Unicode progress bar for a ratio clamped to `0.0..=1.0`.
pub fn render_progress_bar(ratio: f64, width: usize) -> String {
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = ((clamped * width as f64).round() as usize).min(width);
    let empty = width.saturating_sub(filled);
    format!("{}{}", "▰".repeat(filled), "▱".repeat(empty))
}

fn field(label: String, value: impl Into<String>, code: bool, inline: bool) -> RenderedField {
    RenderedField {
        label,
        value: value.into(),
        code,
        inline,
    }
}

/// Strip one leading emoji + variation selector + whitespace prefix from an
/// existing localized title so channels can place the single semantic icon
/// consistently without duplicating it.
fn strip_leading_icon(title: &str) -> String {
    let mut chars = title.chars().peekable();
    let Some(first) = chars.peek().copied() else {
        return String::new();
    };
    if first.is_ascii() {
        return title.trim().to_owned();
    }
    // Skip non-ASCII leading symbol cluster (emoji + variation selectors / ZWJ).
    let mut byte_idx = 0;
    let mut saw_space = false;
    for (idx, ch) in title.char_indices() {
        if idx == 0 {
            byte_idx = idx + ch.len_utf8();
            continue;
        }
        if matches!(ch, '\u{fe0e}' | '\u{fe0f}' | '\u{200d}' | '\u{20e3}') {
            byte_idx = idx + ch.len_utf8();
            continue;
        }
        if ch.is_whitespace() {
            byte_idx = idx + ch.len_utf8();
            saw_space = true;
            break;
        }
        break;
    }
    if saw_space {
        title[byte_idx..].trim().to_owned()
    } else {
        title.trim().to_owned()
    }
}

pub fn localized_priority_label(priority: NotificationPriority, locale: &str) -> String {
    let key = match priority {
        NotificationPriority::Low => "notification.priority.low",
        NotificationPriority::Normal => "notification.priority.normal",
        NotificationPriority::High => "notification.priority.high",
        NotificationPriority::Critical => "notification.priority.critical",
    };
    t_str_in!(locale, key)
}

pub fn localized_event_label(event_type: &str, locale: &str) -> String {
    let key = match event_type {
        "stream_online" => "notification.event_label.stream_online",
        "stream_offline" => "notification.event_label.stream_offline",
        "download_started" => "notification.event_label.download_started",
        "download_completed" => "notification.event_label.download_completed",
        "download_error" => "notification.event_label.download_error",
        "segment_started" => "notification.event_label.segment_started",
        "segment_completed" => "notification.event_label.segment_completed",
        "download_cancelled" => "notification.event_label.download_cancelled",
        "download_rejected" => "notification.event_label.download_rejected",
        "danmu_disconnected" => "notification.event_label.danmu_disconnected",
        "danmu_reconnected" => "notification.event_label.danmu_reconnected",
        "pipeline_started" => "notification.event_label.pipeline_started",
        "pipeline_completed" => "notification.event_label.pipeline_completed",
        "pipeline_failed" => "notification.event_label.pipeline_failed",
        "pipeline_cancelled" => "notification.event_label.pipeline_cancelled",
        "fatal_error" => "notification.event_label.fatal_error",
        "streamer_checks_failing" => "notification.event_label.streamer_checks_failing",
        "streamer_checks_restored" => "notification.event_label.streamer_checks_restored",
        "out_of_space" => "notification.event_label.out_of_space",
        "output_path_inaccessible" => "notification.event_label.output_path_inaccessible",
        "gpu_unavailable" => "notification.event_label.gpu_unavailable",
        "pipeline_queue_warning" => "notification.event_label.pipeline_queue_warning",
        "pipeline_queue_critical" => "notification.event_label.pipeline_queue_critical",
        "system_startup" => "notification.event_label.system_startup",
        "system_shutdown" => "notification.event_label.system_shutdown",
        "platform_throttled" => "notification.event_label.platform_throttled",
        "bigo_notifications_failing" => "notification.event_label.bigo_notifications_failing",
        "bigo_notifications_restored" => "notification.event_label.bigo_notifications_restored",
        "credential_refreshed" => "notification.event_label.credential_refreshed",
        "credential_refresh_failed" => "notification.event_label.credential_refresh_failed",
        "credential_invalid" => "notification.event_label.credential_invalid",
        "credential_unavailable" => "notification.event_label.credential_unavailable",
        "credential_expiring" => "notification.event_label.credential_expiring",
        "credential_session_save_failed" => {
            "notification.event_label.credential_session_save_failed"
        }
        "baidupcs_relogin_failed" => "notification.event_label.baidupcs_relogin_failed",
        other => return other.to_owned(),
    };
    t_str_in!(locale, key)
}

fn event_icon_and_tone(event: &NotificationEvent) -> (&'static str, EventTone) {
    match event {
        NotificationEvent::StreamOnline { .. } => ("🔴", EventTone::Live),
        NotificationEvent::StreamOffline { .. } => ("⚫", EventTone::Neutral),
        NotificationEvent::DownloadStarted { .. } => ("⬇️", EventTone::Info),
        NotificationEvent::DownloadCompleted { .. } => ("✅", EventTone::Success),
        NotificationEvent::DownloadError { recoverable, .. } => {
            if *recoverable {
                ("⚠️", EventTone::Warning)
            } else {
                ("❌", EventTone::Critical)
            }
        }
        NotificationEvent::SegmentStarted { .. } => ("📼", EventTone::Info),
        NotificationEvent::SegmentCompleted { .. } => ("✅", EventTone::Success),
        NotificationEvent::DownloadCancelled { .. } => ("⏹️", EventTone::Neutral),
        NotificationEvent::DownloadRejected { .. } => ("🚫", EventTone::Warning),
        NotificationEvent::DanmuDisconnected { .. } => ("⚠️", EventTone::Warning),
        NotificationEvent::DanmuReconnected { .. } => ("✅", EventTone::Success),
        NotificationEvent::PipelineStarted { .. } => ("⚙️", EventTone::Info),
        NotificationEvent::PipelineCompleted { .. } => ("✅", EventTone::Success),
        NotificationEvent::PipelineFailed { .. } => ("❌", EventTone::Warning),
        NotificationEvent::PipelineCancelled { .. } => ("⚪", EventTone::Neutral),
        NotificationEvent::FatalError { .. } => ("🚨", EventTone::Critical),
        NotificationEvent::StreamerChecksFailing { .. } => ("⚠️", EventTone::Warning),
        NotificationEvent::StreamerChecksRestored { .. } => ("✅", EventTone::Success),
        NotificationEvent::OutOfSpace { .. } => ("💾", EventTone::Critical),
        NotificationEvent::OutputPathInaccessible { .. } => ("💾", EventTone::Critical),
        NotificationEvent::GpuUnavailable { .. } => ("🎮", EventTone::Critical),
        NotificationEvent::PipelineQueueWarning { .. } => ("⚠️", EventTone::Warning),
        NotificationEvent::PipelineQueueCritical { .. } => ("🚨", EventTone::Critical),
        NotificationEvent::SystemStartup { .. } => ("🚀", EventTone::Info),
        NotificationEvent::SystemShutdown { .. } => ("🛑", EventTone::Neutral),
        NotificationEvent::PlatformThrottled { .. } => ("⏳", EventTone::Warning),
        NotificationEvent::BigoNotificationsFailing { .. } => ("🔕", EventTone::Warning),
        NotificationEvent::BigoNotificationsRestored { .. } => ("🔔", EventTone::Success),
        NotificationEvent::Credential { event } => match event {
            CredentialEvent::Refreshed { .. } => ("🔐", EventTone::Success),
            CredentialEvent::Invalid { .. }
            | CredentialEvent::RefreshFailed {
                requires_relogin: true,
                ..
            } => ("🔐", EventTone::Critical),
            CredentialEvent::Unavailable { .. }
            | CredentialEvent::RefreshFailed {
                requires_relogin: false,
                ..
            }
            | CredentialEvent::ExpiringSoon { .. }
            | CredentialEvent::SessionSaveFailed { .. } => ("🔐", EventTone::Warning),
        },
        NotificationEvent::BaiduPcsReloginFailed { .. } => ("🔐", EventTone::Warning),
    }
}

fn console_action_kind(path: &str) -> ActionKind {
    if path.starts_with("/sessions") {
        ActionKind::Session
    } else if path.starts_with("/pipeline/presets") {
        ActionKind::Presets
    } else if path.starts_with("/pipeline") {
        ActionKind::Job
    } else if path.starts_with("/streamers") {
        ActionKind::Streamer
    } else if path.starts_with("/system") {
        ActionKind::Health
    } else if path.starts_with("/config") {
        ActionKind::Settings
    } else {
        ActionKind::Console
    }
}

fn push_console_action(
    actions: &mut Vec<RenderedAction>,
    ctx: &RenderContext,
    locale: &str,
    label_key: &str,
    path: &str,
) {
    if let Some(url) = ctx.console_url(path) {
        actions.push(RenderedAction {
            label: t_str_in!(locale, label_key),
            url,
            kind: console_action_kind(path),
        });
    }
}

fn push_stream_action(actions: &mut Vec<RenderedAction>, locale: &str, streamer_url: Option<&str>) {
    if let Some(url) = streamer_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|raw| url::Url::parse(raw).ok())
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
    {
        actions.push(RenderedAction {
            label: t_str_in!(locale, "notification.actions.open_stream"),
            url: url.to_string(),
            kind: ActionKind::StreamRoom,
        });
    }
}

/// Format an inline Markdown code span using a delimiter longer than any
/// backtick run inside `value`, preventing backtick breakout.
pub(crate) fn format_markdown_inline_code(value: &str) -> String {
    let max_run = longest_backtick_run(value);
    let fence = "`".repeat(max_run + 1);
    let needs_pad = value.starts_with('`') || value.ends_with('`') || value.starts_with(' ');
    if needs_pad {
        format!("{fence} {value} {fence}")
    } else {
        format!("{fence}{value}{fence}")
    }
}

/// Format a fenced Markdown code block using at least 3 backticks and always
/// longer than any backtick run inside `body`.
pub(crate) fn format_markdown_code_block(body: &str) -> String {
    let max_run = longest_backtick_run(body);
    let fence = "`".repeat(max_run.max(2) + 1);
    format!("{fence}\n{body}\n{fence}")
}

fn longest_backtick_run(input: &str) -> usize {
    let mut best = 0usize;
    let mut current = 0usize;
    for ch in input.chars() {
        if ch == '`' {
            current += 1;
            best = best.max(current);
        } else {
            current = 0;
        }
    }
    best
}

fn should_render_as_detail(text: &str) -> bool {
    text.contains('\n') || text.chars().count() > 140
}

pub(crate) fn build_presentation(
    event: &NotificationEvent,
    locale: &str,
    title: &str,
    description: &str,
    ctx: &RenderContext,
) -> EventPresentation {
    let (icon, tone) = event_icon_and_tone(event);
    let heading = strip_leading_icon(title);
    let priority = event.priority();
    let priority_label = localized_priority_label(priority, locale);
    let severity_badge = matches!(
        priority,
        NotificationPriority::High | NotificationPriority::Critical
    )
    .then(|| priority_label.clone());
    let event_type = event.event_type();
    let event_label = localized_event_label(event_type, locale);
    let timestamp = event.timestamp();
    let formatted_time = format_local_time(timestamp);
    let formatted_datetime = format_local_datetime(timestamp);

    let mut summary: Option<String> = None;
    let mut progress: Option<RenderedProgress> = None;
    let mut fields: Vec<RenderedField> = Vec::new();
    let mut details: Option<RenderedDetail> = None;
    let mut actions: Vec<RenderedAction> = Vec::new();

    match event {
        NotificationEvent::StreamOnline {
            streamer_id,
            title: stream_title,
            category,
            session_id,
            streamer_url,
            platform,
            ..
        } => {
            if !stream_title.trim().is_empty() {
                summary = Some(stream_title.clone());
            }
            if let Some(platform) = platform.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.platform"),
                    platform,
                    false,
                    true,
                ));
            }
            if let Some(category) = category.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.category"),
                    category,
                    false,
                    true,
                ));
            }
            if let Some(sid) = session_id.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.session"),
                    short_id(sid),
                    true,
                    false,
                ));
                push_stream_action(&mut actions, locale, streamer_url.as_deref());
                push_console_action(
                    &mut actions,
                    ctx,
                    locale,
                    "notification.actions.view_session",
                    &format!("/sessions/{sid}"),
                );
            } else {
                push_stream_action(&mut actions, locale, streamer_url.as_deref());
                push_console_action(
                    &mut actions,
                    ctx,
                    locale,
                    "notification.actions.view_streamer",
                    &format!("/streamers/{streamer_id}/edit"),
                );
            }
        }
        NotificationEvent::StreamOffline {
            streamer_id,
            duration_secs,
            session_id,
            platform,
            ..
        } => {
            if let Some(secs) = duration_secs {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.duration"),
                    format_duration(*secs),
                    true,
                    true,
                ));
            } else {
                summary = Some(description.to_owned());
            }
            if let Some(platform) = platform.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.platform"),
                    platform,
                    false,
                    true,
                ));
            }
            if let Some(sid) = session_id.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.session"),
                    short_id(sid),
                    true,
                    false,
                ));
                push_console_action(
                    &mut actions,
                    ctx,
                    locale,
                    "notification.actions.view_session",
                    &format!("/sessions/{sid}"),
                );
            } else {
                push_console_action(
                    &mut actions,
                    ctx,
                    locale,
                    "notification.actions.view_streamer",
                    &format!("/streamers/{streamer_id}/edit"),
                );
            }
        }
        NotificationEvent::DownloadStarted { session_id, .. } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.session"),
                short_id(session_id),
                true,
                false,
            ));
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_session",
                &format!("/sessions/{session_id}"),
            );
        }
        NotificationEvent::DownloadCompleted {
            session_id,
            file_size_bytes,
            duration_secs,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.size"),
                format_bytes(*file_size_bytes),
                true,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.duration"),
                format_duration(*duration_secs),
                true,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.session"),
                short_id(session_id),
                true,
                false,
            ));
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_session",
                &format!("/sessions/{session_id}"),
            );
        }
        NotificationEvent::DownloadError {
            streamer_id,
            error_message,
            recoverable,
            session_id,
            ..
        } => {
            let status_key = if *recoverable {
                "notification.status_values.will_retry"
            } else {
                "notification.status_values.unrecoverable"
            };
            fields.push(field(
                t_str_in!(locale, "notification.fields.status"),
                t_str_in!(locale, status_key),
                false,
                true,
            ));
            if let Some(sid) = session_id.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.session"),
                    short_id(sid),
                    true,
                    true,
                ));
                push_console_action(
                    &mut actions,
                    ctx,
                    locale,
                    "notification.actions.view_session",
                    &format!("/sessions/{sid}"),
                );
            } else {
                push_console_action(
                    &mut actions,
                    ctx,
                    locale,
                    "notification.actions.view_streamer",
                    &format!("/streamers/{streamer_id}/edit"),
                );
            }
            if should_render_as_detail(error_message) {
                details = Some(RenderedDetail {
                    label: t_str_in!(locale, "notification.details.error_details"),
                    body: error_message.clone(),
                    monospace: true,
                });
            } else {
                summary = Some(error_message.clone());
            }
        }
        NotificationEvent::SegmentStarted {
            session_id,
            segment_path,
            segment_index,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.segment"),
                format!("#{segment_index}"),
                true,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.session"),
                short_id(session_id),
                true,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.path"),
                segment_path,
                true,
                false,
            ));
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_session",
                &format!("/sessions/{session_id}"),
            );
        }
        NotificationEvent::SegmentCompleted {
            session_id,
            segment_path,
            segment_index,
            size_bytes,
            duration_secs,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.segment"),
                format!("#{segment_index}"),
                true,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.size"),
                format_bytes(*size_bytes),
                true,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.duration"),
                format_duration(*duration_secs),
                true,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.path"),
                segment_path,
                true,
                false,
            ));
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_session",
                &format!("/sessions/{session_id}"),
            );
        }
        NotificationEvent::DownloadCancelled { session_id, .. } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.session"),
                short_id(session_id),
                true,
                false,
            ));
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_session",
                &format!("/sessions/{session_id}"),
            );
        }
        NotificationEvent::DownloadRejected {
            session_id, reason, ..
        } => {
            summary = Some(reason.clone());
            fields.push(field(
                t_str_in!(locale, "notification.fields.session"),
                short_id(session_id),
                true,
                false,
            ));
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_session",
                &format!("/sessions/{session_id}"),
            );
        }
        NotificationEvent::PipelineStarted {
            job_id,
            job_type,
            session_id,
            streamer_name,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.job"),
                job_type,
                true,
                true,
            ));
            if let Some(name) = streamer_name.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.streamer"),
                    name,
                    false,
                    true,
                ));
            }
            fields.push(field(
                t_str_in!(locale, "notification.fields.job_id"),
                short_id(job_id),
                true,
                false,
            ));
            if let Some(sid) = session_id.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.session"),
                    short_id(sid),
                    true,
                    false,
                ));
            }
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_job",
                &format!("/pipeline/jobs/{job_id}"),
            );
        }
        NotificationEvent::PipelineCompleted {
            job_id,
            job_type,
            output_path,
            duration_secs,
            session_id,
            streamer_name,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.job"),
                job_type,
                true,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.duration"),
                format_duration(*duration_secs),
                true,
                true,
            ));
            if let Some(name) = streamer_name.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.streamer"),
                    name,
                    false,
                    true,
                ));
            }
            if let Some(path) = output_path.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.output"),
                    path,
                    true,
                    false,
                ));
            }
            fields.push(field(
                t_str_in!(locale, "notification.fields.job_id"),
                short_id(job_id),
                true,
                false,
            ));
            if let Some(sid) = session_id.as_deref().filter(|s| !s.is_empty()) {
                push_console_action(
                    &mut actions,
                    ctx,
                    locale,
                    "notification.actions.view_session",
                    &format!("/sessions/{sid}"),
                );
            }
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_job",
                &format!("/pipeline/jobs/{job_id}"),
            );
        }
        NotificationEvent::PipelineFailed {
            job_id,
            job_type,
            error_message,
            session_id,
            streamer_name,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.job"),
                job_type,
                true,
                true,
            ));
            if let Some(name) = streamer_name.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.streamer"),
                    name,
                    false,
                    true,
                ));
            }
            fields.push(field(
                t_str_in!(locale, "notification.fields.job_id"),
                short_id(job_id),
                true,
                false,
            ));
            if let Some(sid) = session_id.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.session"),
                    short_id(sid),
                    true,
                    false,
                ));
            }
            if should_render_as_detail(error_message) {
                details = Some(RenderedDetail {
                    label: t_str_in!(locale, "notification.details.error_details"),
                    body: error_message.clone(),
                    monospace: true,
                });
            } else {
                summary = Some(error_message.clone());
            }
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_job",
                &format!("/pipeline/jobs/{job_id}"),
            );
        }
        NotificationEvent::PipelineCancelled {
            job_id,
            job_type,
            pipeline_id,
            streamer_name,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.job"),
                job_type,
                true,
                true,
            ));
            if let Some(name) = streamer_name.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.streamer"),
                    name,
                    false,
                    true,
                ));
            }
            fields.push(field(
                t_str_in!(locale, "notification.fields.job_id"),
                short_id(job_id),
                true,
                false,
            ));
            if let Some(pid) = pipeline_id.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.pipeline"),
                    pid,
                    true,
                    false,
                ));
            }
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_job",
                &format!("/pipeline/jobs/{job_id}"),
            );
        }
        NotificationEvent::FatalError {
            streamer_id,
            error_type,
            message,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.error_type"),
                error_type,
                true,
                true,
            ));
            if should_render_as_detail(message) {
                details = Some(RenderedDetail {
                    label: t_str_in!(locale, "notification.details.error_details"),
                    body: message.clone(),
                    monospace: true,
                });
            } else {
                summary = Some(message.clone());
            }
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_streamer",
                &format!("/streamers/{streamer_id}/edit"),
            );
        }
        NotificationEvent::StreamerChecksFailing {
            streamer_id,
            platform,
            last_error,
            consecutive_errors,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.platform"),
                platform,
                false,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.failures"),
                consecutive_errors.to_string(),
                true,
                true,
            ));
            details = Some(RenderedDetail {
                label: t_str_in!(locale, "notification.details.error_details"),
                body: last_error.clone(),
                monospace: true,
            });
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_streamer",
                &format!("/streamers/{streamer_id}/edit"),
            );
        }
        NotificationEvent::DanmuDisconnected { session_id, .. }
        | NotificationEvent::DanmuReconnected { session_id, .. } => {
            summary = Some(description.to_owned());
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_session",
                &format!("/sessions/{session_id}"),
            );
        }
        NotificationEvent::StreamerChecksRestored { streamer_id, .. } => {
            summary = Some(description.to_owned());
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_streamer",
                &format!("/streamers/{streamer_id}/edit"),
            );
        }
        NotificationEvent::OutOfSpace {
            path,
            available_bytes,
            threshold_bytes,
            ..
        } => {
            let ratio = if *threshold_bytes > 0 {
                (*available_bytes as f64 / *threshold_bytes as f64).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let available = format_bytes(*available_bytes);
            let threshold = format_bytes(*threshold_bytes);
            let pct = (ratio * 100.0).round() as u32;
            progress = Some(RenderedProgress {
                label: t_str_in!(locale, "notification.progress.disk_free"),
                ratio,
                caption: format!("{pct}% · {available} / {threshold}"),
            });
            fields.push(field(
                t_str_in!(locale, "notification.fields.path"),
                path,
                true,
                false,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.available"),
                available,
                true,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.threshold"),
                threshold,
                true,
                true,
            ));
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_health",
                "/system/health",
            );
        }
        NotificationEvent::OutputPathInaccessible {
            path, error_kind, ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.path"),
                path,
                true,
                false,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.error_type"),
                error_kind,
                true,
                true,
            ));
            details = Some(RenderedDetail {
                label: t_str_in!(locale, "notification.details.guidance"),
                body: description.to_owned(),
                monospace: false,
            });
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_health",
                "/system/health",
            );
        }
        NotificationEvent::GpuUnavailable { error_kind, .. } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.error_type"),
                error_kind,
                true,
                true,
            ));
            details = Some(RenderedDetail {
                label: t_str_in!(locale, "notification.details.probe_details"),
                body: description.to_owned(),
                monospace: false,
            });
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_health",
                "/system/health",
            );
        }
        NotificationEvent::PipelineQueueWarning {
            queue_depth,
            threshold,
            ..
        }
        | NotificationEvent::PipelineQueueCritical {
            queue_depth,
            threshold,
            ..
        } => {
            let ratio = if *threshold > 0 {
                (*queue_depth as f64 / *threshold as f64).clamp(0.0, 1.0)
            } else {
                1.0
            };
            progress = Some(RenderedProgress {
                label: t_str_in!(locale, "notification.progress.queue_depth"),
                ratio,
                caption: format!("{queue_depth} / {threshold}"),
            });
            fields.push(field(
                t_str_in!(locale, "notification.fields.queue_depth"),
                queue_depth.to_string(),
                true,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.threshold"),
                threshold.to_string(),
                true,
                true,
            ));
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_jobs",
                "/pipeline/jobs",
            );
        }
        NotificationEvent::SystemStartup { version, .. } => {
            summary = Some(description.to_owned());
            fields.push(field(
                t_str_in!(locale, "notification.fields.version"),
                format!("v{version}"),
                true,
                true,
            ));
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_health",
                "/system/health",
            );
        }
        NotificationEvent::SystemShutdown { reason, .. } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.reason"),
                reason,
                false,
                false,
            ));
        }
        NotificationEvent::PlatformThrottled {
            platform,
            route,
            proxy_name,
            retry_at,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.platform"),
                platform,
                false,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.connection"),
                throttled_route(locale, route, proxy_name.as_deref()),
                false,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.resume_at"),
                format_local_datetime(*retry_at),
                true,
                false,
            ));
            details = Some(RenderedDetail {
                label: t_str_in!(locale, "notification.details.guidance"),
                body: description.to_owned(),
                monospace: false,
            });
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_credentials",
                "/config/platforms",
            );
        }
        NotificationEvent::BigoNotificationsFailing {
            problem, message, ..
        } => {
            if let Some(err) = message.as_deref().filter(|s| !s.is_empty()) {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.error"),
                    err,
                    true,
                    false,
                ));
            }
            let key = match problem {
                BigoNotificationProblem::NotArriving => {
                    "notification.bigo_notifications_failing.description.not_arriving"
                }
                BigoNotificationProblem::Disconnected => {
                    "notification.bigo_notifications_failing.description.disconnected"
                }
            };
            details = Some(RenderedDetail {
                label: t_str_in!(locale, "notification.details.guidance"),
                body: t_str_in!(locale, key),
                monospace: false,
            });
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_credentials",
                "/config/platforms",
            );
        }
        NotificationEvent::BigoNotificationsRestored { .. } => {
            summary = Some(description.to_owned());
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_credentials",
                "/config/platforms",
            );
        }
        NotificationEvent::Credential { event } => {
            build_credential_presentation(event, locale, &mut summary, &mut fields, &mut details);
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_credentials",
                "/config/platforms",
            );
        }
        NotificationEvent::BaiduPcsReloginFailed {
            config_dir,
            message,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.config_dir"),
                config_dir,
                true,
                true,
            ));
            details = Some(RenderedDetail {
                label: t_str_in!(locale, "notification.details.output_tail"),
                body: message.clone(),
                monospace: true,
            });
            push_console_action(
                &mut actions,
                ctx,
                locale,
                "notification.actions.view_presets",
                "/pipeline/presets",
            );
        }
    }

    EventPresentation {
        icon,
        tone,
        heading,
        severity_badge,
        summary,
        progress,
        fields,
        details,
        priority_label,
        event_label,
        hashtag: event_type,
        formatted_time,
        formatted_datetime,
        actions,
    }
}

fn build_credential_presentation(
    event: &CredentialEvent,
    locale: &str,
    summary: &mut Option<String>,
    fields: &mut Vec<RenderedField>,
    details: &mut Option<RenderedDetail>,
) {
    let scope_text = credential_scope_text(event, locale);
    match event {
        CredentialEvent::Unavailable {
            platform,
            reason_code,
            ..
        } => {
            let reason = t_str_in!(locale, unavailable_reason_key(*reason_code));
            fields.push(field(
                t_str_in!(locale, "notification.fields.platform"),
                platform,
                false,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.scope"),
                scope_text,
                false,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.reason"),
                reason,
                false,
                false,
            ));
            if *reason_code == UnavailableReason::LoginRequired {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.action"),
                    t_str_in!(locale, "notification.status_values.manual_relogin"),
                    false,
                    false,
                ));
            }
        }
        CredentialEvent::Refreshed { platform, .. } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.platform"),
                platform,
                false,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.scope"),
                scope_text,
                false,
                true,
            ));
        }
        CredentialEvent::RefreshFailed {
            platform,
            error,
            requires_relogin,
            failure_count,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.platform"),
                platform,
                false,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.failures"),
                failure_count.to_string(),
                true,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.scope"),
                scope_text,
                false,
                false,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.status"),
                t_str_in!(
                    locale,
                    if *requires_relogin {
                        "notification.status_values.manual_relogin"
                    } else {
                        "notification.status_values.retrying"
                    }
                ),
                false,
                false,
            ));
            if should_render_as_detail(error) {
                *details = Some(RenderedDetail {
                    label: t_str_in!(locale, "notification.details.error_details"),
                    body: error.clone(),
                    monospace: true,
                });
            } else {
                *summary = Some(error.clone());
            }
        }
        CredentialEvent::Invalid {
            platform,
            reason,
            error_code,
            ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.platform"),
                platform,
                false,
                true,
            ));
            if let Some(code) = error_code {
                fields.push(field(
                    t_str_in!(locale, "notification.fields.error_code"),
                    code.to_string(),
                    true,
                    true,
                ));
            }
            fields.push(field(
                t_str_in!(locale, "notification.fields.scope"),
                scope_text,
                false,
                false,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.action"),
                t_str_in!(locale, "notification.status_values.manual_relogin"),
                false,
                false,
            ));
            if should_render_as_detail(reason) {
                *details = Some(RenderedDetail {
                    label: t_str_in!(locale, "notification.details.error_details"),
                    body: reason.clone(),
                    monospace: true,
                });
            } else {
                *summary = Some(reason.clone());
            }
        }
        CredentialEvent::ExpiringSoon {
            platform,
            days_remaining,
            expires_at,
            ..
        } => {
            let expires_str = expires_at.strftime("%Y-%m-%d").to_string();
            fields.push(field(
                t_str_in!(locale, "notification.fields.platform"),
                platform,
                false,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.expires_at"),
                t_str_in!(
                    locale,
                    "notification.status_values.expires_in_days",
                    days = days_remaining.to_string().as_str(),
                    expires_at = expires_str.as_str(),
                ),
                false,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.scope"),
                scope_text,
                false,
                false,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.action"),
                t_str_in!(locale, "notification.status_values.refresh_soon"),
                false,
                false,
            ));
        }
        CredentialEvent::SessionSaveFailed {
            platform, error, ..
        } => {
            fields.push(field(
                t_str_in!(locale, "notification.fields.platform"),
                platform,
                false,
                true,
            ));
            fields.push(field(
                t_str_in!(locale, "notification.fields.scope"),
                scope_text,
                false,
                false,
            ));
            *details = Some(RenderedDetail {
                label: t_str_in!(locale, "notification.details.error_details"),
                body: error.clone(),
                monospace: true,
            });
        }
    }
}
