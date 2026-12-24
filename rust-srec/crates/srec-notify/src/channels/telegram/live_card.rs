//! Stateful per-session Telegram live card model and renderer.
//!
//! Collapses the lifecycle events of a single live session (`stream_online`,
//! `download_started`, `segment_*`, `download_completed`, `pipeline_*`,
//! `stream_offline`) into one in-place edited Telegram message per channel,
//! while still allowing failure events to post threaded reply alerts.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use srec_core::utils::text::{format_bytes, format_duration};

use super::TelegramMessageStyle;
use super::entities::{TelegramMessageBuilder, build_inline_keyboard};
use crate::events::{
    ActionKind, NotificationEvent, RenderContext, RenderedAction, format_local_time, short_id,
};
use crate::i18n::t_str_in;

const MAX_TIMELINE_STEPS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SessionCardPhase {
    Live,
    Recording,
    Recorded,
    Processing,
    Archived,
    Ended,
    Cancelled,
}

impl SessionCardPhase {
    fn icon(self) -> &'static str {
        match self {
            Self::Live | Self::Recording => "🔴",
            Self::Recorded | Self::Archived => "✅",
            Self::Processing => "⚙️",
            Self::Ended => "⚫",
            Self::Cancelled => "⏹️",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::Live => "notification.live_card.phase.live",
            Self::Recording => "notification.live_card.phase.recording",
            Self::Recorded => "notification.live_card.phase.recorded",
            Self::Processing => "notification.live_card.phase.processing",
            Self::Archived => "notification.live_card.phase.archived",
            Self::Ended => "notification.live_card.phase.ended",
            Self::Cancelled => "notification.live_card.phase.cancelled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PipelineStepState {
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl PipelineStepState {
    fn icon(self) -> &'static str {
        match self {
            Self::Running => "⏳",
            Self::Completed => "✓",
            Self::Failed => "✕",
            Self::Cancelled => "○",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PipelineStepSummary {
    pub job_id: String,
    pub job_type: String,
    pub state: PipelineStepState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
}

/// Accumulated state for one live recording session's Telegram card.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SessionCardState {
    pub session_id: String,
    pub streamer_id: String,
    pub streamer_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streamer_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    pub phase: SessionCardPhase,
    pub started_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<Timestamp>,
    #[serde(default)]
    pub segment_count: u32,
    #[serde(default)]
    pub downloaded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_duration_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_duration_secs: Option<f64>,
    #[serde(default)]
    pub pipeline_steps: Vec<PipelineStepSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_issue: Option<String>,
    #[serde(default)]
    pub last_event_type: String,
    pub updated_at: Timestamp,
}

/// Side effect requested after applying an event to [`SessionCardState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LiveCardUpdatePlan {
    /// Whether creating a brand-new card for this event may try `sendPhoto`.
    pub try_cover_photo: bool,
    /// Whether a separate threaded reply alert should also be sent under the card.
    pub send_threaded_alert: bool,
}

impl SessionCardState {
    pub(super) fn from_event(session_id: &str, event: &NotificationEvent) -> Self {
        let now = event.timestamp();
        let (streamer_id, streamer_name) = match event {
            NotificationEvent::StreamOnline {
                streamer_id,
                streamer_name,
                ..
            }
            | NotificationEvent::StreamOffline {
                streamer_id,
                streamer_name,
                ..
            }
            | NotificationEvent::DownloadStarted {
                streamer_id,
                streamer_name,
                ..
            }
            | NotificationEvent::DownloadCompleted {
                streamer_id,
                streamer_name,
                ..
            }
            | NotificationEvent::DownloadError {
                streamer_id,
                streamer_name,
                ..
            }
            | NotificationEvent::SegmentStarted {
                streamer_id,
                streamer_name,
                ..
            }
            | NotificationEvent::SegmentCompleted {
                streamer_id,
                streamer_name,
                ..
            }
            | NotificationEvent::DownloadCancelled {
                streamer_id,
                streamer_name,
                ..
            }
            | NotificationEvent::DownloadRejected {
                streamer_id,
                streamer_name,
                ..
            } => (streamer_id.clone(), streamer_name.clone()),
            NotificationEvent::PipelineStarted {
                streamer_id,
                streamer_name,
                ..
            } => (
                streamer_id.clone(),
                streamer_name.clone().unwrap_or_else(|| streamer_id.clone()),
            ),
            NotificationEvent::PipelineCompleted { streamer_name, .. }
            | NotificationEvent::PipelineFailed { streamer_name, .. }
            | NotificationEvent::PipelineCancelled { streamer_name, .. } => (
                String::new(),
                streamer_name
                    .clone()
                    .unwrap_or_else(|| session_id.to_owned()),
            ),
            _ => (String::new(), session_id.to_owned()),
        };

        let initial_phase = match event {
            NotificationEvent::DownloadStarted { .. }
            | NotificationEvent::SegmentStarted { .. }
            | NotificationEvent::SegmentCompleted { .. } => SessionCardPhase::Recording,
            NotificationEvent::DownloadCompleted { .. } => SessionCardPhase::Recorded,
            NotificationEvent::DownloadCancelled { .. }
            | NotificationEvent::PipelineCancelled { .. } => SessionCardPhase::Cancelled,
            NotificationEvent::PipelineStarted { .. } => SessionCardPhase::Processing,
            NotificationEvent::PipelineCompleted { .. } => SessionCardPhase::Archived,
            NotificationEvent::StreamOffline { .. } => SessionCardPhase::Ended,
            _ => SessionCardPhase::Live,
        };

        Self {
            session_id: session_id.to_owned(),
            streamer_id,
            streamer_name,
            title: None,
            category: None,
            platform: None,
            streamer_url: None,
            cover_url: None,
            phase: initial_phase,
            started_at: now,
            ended_at: None,
            segment_count: 0,
            downloaded: false,
            recorded_bytes: None,
            recorded_duration_secs: None,
            stream_duration_secs: None,
            pipeline_steps: Vec::new(),
            latest_issue: None,
            last_event_type: event.event_type().to_owned(),
            updated_at: now,
        }
    }

    /// Merge `event` into the accumulated session snapshot and return how the
    /// Telegram channel should deliver it.
    pub(super) fn apply(&mut self, event: &NotificationEvent) -> LiveCardUpdatePlan {
        self.updated_at = event.timestamp();
        self.last_event_type = event.event_type().to_owned();

        let mut try_cover_photo = false;
        let mut send_threaded_alert = false;

        match event {
            NotificationEvent::StreamOnline {
                streamer_id,
                streamer_name,
                title,
                category,
                streamer_url,
                platform,
                cover_url,
                timestamp,
                ..
            } => {
                self.streamer_id = streamer_id.clone();
                self.streamer_name = streamer_name.clone();
                if !title.trim().is_empty() {
                    self.title = Some(title.clone());
                }
                if category.is_some() {
                    self.category = category.clone();
                }
                if streamer_url.is_some() {
                    self.streamer_url = streamer_url.clone();
                }
                if platform.is_some() {
                    self.platform = platform.clone();
                }
                if cover_url.is_some() {
                    self.cover_url = cover_url.clone();
                }
                if matches!(self.phase, SessionCardPhase::Live | SessionCardPhase::Ended) {
                    self.phase = SessionCardPhase::Live;
                }
                self.ended_at = None;
                self.started_at = self.started_at.min(*timestamp);
                try_cover_photo = self.cover_url.is_some();
            }
            NotificationEvent::DownloadStarted {
                streamer_id,
                streamer_name,
                ..
            } => {
                self.streamer_id = streamer_id.clone();
                self.streamer_name = streamer_name.clone();
                self.phase = SessionCardPhase::Recording;
                self.latest_issue = None;
            }
            NotificationEvent::SegmentStarted {
                streamer_id,
                streamer_name,
                segment_index,
                ..
            } => {
                self.streamer_id = streamer_id.clone();
                self.streamer_name = streamer_name.clone();
                self.phase = SessionCardPhase::Recording;
                self.segment_count = self.segment_count.max(segment_index.saturating_add(1));
            }
            NotificationEvent::SegmentCompleted {
                streamer_id,
                streamer_name,
                segment_index,
                size_bytes,
                duration_secs,
                ..
            } => {
                self.streamer_id = streamer_id.clone();
                self.streamer_name = streamer_name.clone();
                if self.phase == SessionCardPhase::Live {
                    self.phase = SessionCardPhase::Recording;
                }
                self.segment_count = self.segment_count.max(segment_index.saturating_add(1));
                self.recorded_bytes =
                    Some(self.recorded_bytes.unwrap_or(0).saturating_add(*size_bytes));
                self.recorded_duration_secs =
                    Some(self.recorded_duration_secs.unwrap_or(0.0) + *duration_secs);
            }
            NotificationEvent::DownloadCompleted {
                streamer_id,
                streamer_name,
                file_size_bytes,
                duration_secs,
                ..
            } => {
                self.streamer_id = streamer_id.clone();
                self.streamer_name = streamer_name.clone();
                self.downloaded = true;
                self.recorded_bytes = Some(*file_size_bytes);
                self.recorded_duration_secs = Some(*duration_secs);
                self.latest_issue = None;
                if self.has_running_pipeline() {
                    self.phase = SessionCardPhase::Processing;
                } else if self.ended_at.is_some() || !self.pipeline_steps.is_empty() {
                    self.phase = SessionCardPhase::Archived;
                } else {
                    self.phase = SessionCardPhase::Recorded;
                }
            }
            NotificationEvent::DownloadCancelled {
                streamer_id,
                streamer_name,
                ..
            } => {
                self.streamer_id = streamer_id.clone();
                self.streamer_name = streamer_name.clone();
                self.phase = SessionCardPhase::Cancelled;
            }
            NotificationEvent::DownloadRejected {
                streamer_id,
                streamer_name,
                reason,
                ..
            } => {
                self.streamer_id = streamer_id.clone();
                self.streamer_name = streamer_name.clone();
                self.latest_issue = Some(first_line_snippet(reason, 120));
                send_threaded_alert = true;
            }
            NotificationEvent::DownloadError {
                streamer_id,
                streamer_name,
                error_message,
                ..
            } => {
                self.streamer_id = streamer_id.clone();
                self.streamer_name = streamer_name.clone();
                self.latest_issue = Some(first_line_snippet(error_message, 120));
                send_threaded_alert = true;
            }
            // The card shows the video's state, which a chat outage does not change.
            NotificationEvent::DanmuDisconnected { .. }
            | NotificationEvent::DanmuReconnected { .. } => {
                send_threaded_alert = true;
            }
            NotificationEvent::PipelineStarted {
                job_id,
                job_type,
                streamer_name,
                ..
            } => {
                if let Some(name) = streamer_name.as_deref().filter(|s| !s.is_empty()) {
                    self.streamer_name = name.to_owned();
                }
                self.upsert_pipeline_step(job_id, job_type, PipelineStepState::Running, None);
                if self.downloaded || self.ended_at.is_some() {
                    self.phase = SessionCardPhase::Processing;
                }
            }
            NotificationEvent::PipelineCompleted {
                job_id,
                job_type,
                duration_secs,
                streamer_name,
                ..
            } => {
                if let Some(name) = streamer_name.as_deref().filter(|s| !s.is_empty()) {
                    self.streamer_name = name.to_owned();
                }
                self.upsert_pipeline_step(
                    job_id,
                    job_type,
                    PipelineStepState::Completed,
                    Some(*duration_secs),
                );
                if !self.has_running_pipeline() && (self.downloaded || self.ended_at.is_some()) {
                    self.phase = SessionCardPhase::Archived;
                }
            }
            NotificationEvent::PipelineFailed {
                job_id,
                job_type,
                error_message,
                streamer_name,
                ..
            } => {
                if let Some(name) = streamer_name.as_deref().filter(|s| !s.is_empty()) {
                    self.streamer_name = name.to_owned();
                }
                self.upsert_pipeline_step(job_id, job_type, PipelineStepState::Failed, None);
                self.latest_issue = Some(format!(
                    "{job_type}: {}",
                    first_line_snippet(error_message, 100)
                ));
                send_threaded_alert = true;
            }
            NotificationEvent::PipelineCancelled {
                job_id,
                job_type,
                streamer_name,
                ..
            } => {
                if let Some(name) = streamer_name.as_deref().filter(|s| !s.is_empty()) {
                    self.streamer_name = name.to_owned();
                }
                self.upsert_pipeline_step(job_id, job_type, PipelineStepState::Cancelled, None);
            }
            NotificationEvent::StreamOffline {
                streamer_id,
                streamer_name,
                duration_secs,
                streamer_url,
                platform,
                timestamp,
                ..
            } => {
                self.streamer_id = streamer_id.clone();
                self.streamer_name = streamer_name.clone();
                if streamer_url.is_some() {
                    self.streamer_url = streamer_url.clone();
                }
                if platform.is_some() {
                    self.platform = platform.clone();
                }
                self.ended_at = Some(*timestamp);
                if duration_secs.is_some() {
                    self.stream_duration_secs = *duration_secs;
                }
                if self.has_running_pipeline() {
                    self.phase = SessionCardPhase::Processing;
                } else if self.downloaded {
                    self.phase = SessionCardPhase::Archived;
                } else if self.phase != SessionCardPhase::Cancelled {
                    self.phase = SessionCardPhase::Ended;
                }
            }
            _ => {}
        }

        LiveCardUpdatePlan {
            try_cover_photo,
            send_threaded_alert,
        }
    }

    fn has_running_pipeline(&self) -> bool {
        self.pipeline_steps
            .iter()
            .any(|s| s.state == PipelineStepState::Running)
    }

    fn upsert_pipeline_step(
        &mut self,
        job_id: &str,
        job_type: &str,
        state: PipelineStepState,
        duration_secs: Option<f64>,
    ) {
        if let Some(existing) = self.pipeline_steps.iter_mut().find(|s| s.job_id == job_id) {
            existing.state = state;
            if duration_secs.is_some() {
                existing.duration_secs = duration_secs;
            }
            return;
        }
        if self.pipeline_steps.len() >= MAX_TIMELINE_STEPS {
            self.pipeline_steps.remove(0);
        }
        self.pipeline_steps.push(PipelineStepSummary {
            job_id: job_id.to_owned(),
            job_type: job_type.to_owned(),
            state,
            duration_secs,
        });
    }

    /// Render the session card text, entities, and optional inline keyboard.
    pub(super) fn render(
        &self,
        locale: &str,
        style: TelegramMessageStyle,
        context: &RenderContext,
        show_action_buttons: bool,
        limit: usize,
    ) -> (String, Vec<Value>, Option<Value>) {
        let include_entities = style != TelegramMessageStyle::Plain;
        let phase_label = t_str_in!(locale, self.phase.label_key());

        let mut b = TelegramMessageBuilder::new();
        b.push_str(self.phase.icon());
        b.push_str(" ");
        b.push_bold(&self.streamer_name);
        b.push_str(" · ");
        b.push_bold(&phase_label);

        if style == TelegramMessageStyle::Compact {
            if let Some(title) = self.title.as_deref().filter(|s| !s.trim().is_empty()) {
                b.push_str("\n");
                b.push_str(title.trim());
            }
            let mut stats = Vec::new();
            if let Some(dur) = self.effective_duration() {
                stats.push(format_duration(dur));
            }
            if let Some(bytes) = self.recorded_bytes {
                stats.push(format_bytes(bytes));
            }
            if self.segment_count > 0 {
                stats.push(format!("#{}", self.segment_count));
            }
            if !stats.is_empty() {
                b.push_str("\n");
                b.push_code(&stats.join(" · "));
            }
        } else {
            // Quote block with stream title + platform/category subtitle.
            let has_title = self.title.as_deref().is_some_and(|s| !s.trim().is_empty());
            let mut sub_parts = Vec::new();
            if let Some(cat) = self.category.as_deref().filter(|s| !s.trim().is_empty()) {
                sub_parts.push(cat.trim());
            }
            if let Some(plat) = self.platform.as_deref().filter(|s| !s.trim().is_empty()) {
                sub_parts.push(plat.trim());
            }
            if has_title || !sub_parts.is_empty() {
                b.push_str("\n\n");
                b.push_blockquote(|q| {
                    if let Some(title) = self.title.as_deref().filter(|s| !s.trim().is_empty()) {
                        q.push_bold(title.trim());
                        if !sub_parts.is_empty() {
                            q.push_str("\n");
                        }
                    }
                    if !sub_parts.is_empty() {
                        q.push_str(&sub_parts.join(" · "));
                    }
                });
            }

            let colon = if locale.starts_with("zh") {
                "："
            } else {
                ": "
            };

            // Compact stat chips row (only rendered once recording/size/segment
            // data exists so initial Live cards do not repeat the footer time).
            let mut stat_chips: Vec<(&'static str, String)> = Vec::new();
            if let Some(dur) = self.effective_duration() {
                stat_chips.push(("⏱", format_duration(dur)));
            }
            if let Some(bytes) = self.recorded_bytes {
                stat_chips.push(("📦", format_bytes(bytes)));
            }
            if self.segment_count > 0 {
                let count = self.segment_count.to_string();
                stat_chips.push((
                    "🎞",
                    t_str_in!(
                        locale,
                        "notification.live_card.segment_unit",
                        count = count.as_str()
                    ),
                ));
            }

            let has_timeline = self.downloaded || !self.pipeline_steps.is_empty();
            let has_meta_block =
                !stat_chips.is_empty() || has_timeline || self.latest_issue.is_some();

            if has_meta_block {
                b.push_str("\n\n");
                let mut wrote_line = false;

                if !stat_chips.is_empty() {
                    for (idx, (icon, val)) in stat_chips.iter().enumerate() {
                        if idx > 0 {
                            b.push_str("  ·  ");
                        }
                        b.push_str(icon);
                        b.push_str(" ");
                        b.push_code(val);
                    }
                    wrote_line = true;
                }

                if has_timeline {
                    if wrote_line {
                        b.push_str("\n");
                    }
                    b.push_str("⚙️ ");
                    b.push_bold(&t_str_in!(locale, "notification.live_card.timeline"));
                    b.push_str(colon);
                    let mut chips = Vec::new();
                    if self.downloaded {
                        chips.push(format!(
                            "✓ {}",
                            t_str_in!(locale, "notification.live_card.recording_step")
                        ));
                    }
                    for step in &self.pipeline_steps {
                        chips.push(format!("{} {}", step.state.icon(), step.job_type));
                    }
                    b.push_code(&chips.join(" · "));
                    wrote_line = true;
                }

                if let Some(issue) = &self.latest_issue {
                    if wrote_line {
                        b.push_str("\n");
                    }
                    b.push_str("⚠️ ");
                    b.push_bold(&t_str_in!(locale, "notification.live_card.latest_issue"));
                    b.push_str(colon);
                    b.push_str(issue);
                }
            }
        }

        // Single-line mobile-friendly footer with short ID.
        b.push_str("\n\n");
        b.push_code(&format_local_time(self.updated_at));
        b.push_str(" · ");
        b.push_code(&short_id(&self.session_id));
        b.push_str(" · #");
        b.push_str(&self.last_event_type);

        let (text, entities) = b.finish(limit, include_entities);

        let reply_markup = if show_action_buttons {
            let mut actions = Vec::new();
            if matches!(
                self.phase,
                SessionCardPhase::Live | SessionCardPhase::Recording
            ) && let Some(url) = self
                .streamer_url
                .as_deref()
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
            if let Some(url) = context.console_url(&format!("/sessions/{}", self.session_id)) {
                actions.push(RenderedAction {
                    label: t_str_in!(locale, "notification.actions.view_session"),
                    url,
                    kind: ActionKind::Session,
                });
            }
            build_inline_keyboard(&actions)
        } else {
            None
        };

        (text, entities, reply_markup)
    }

    fn effective_duration(&self) -> Option<f64> {
        self.recorded_duration_secs.or(self.stream_duration_secs)
    }
}

fn first_line_snippet(input: &str, max_chars: usize) -> String {
    let line = input.lines().next().unwrap_or("").trim();
    if line.chars().count() <= max_chars {
        line.to_owned()
    } else {
        let truncated: String = line.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{truncated}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_card_progresses_across_lifecycle_and_requests_threaded_alert_on_error() {
        let t0 = Timestamp::from_millisecond(1_735_000_000_000).unwrap();
        let online = NotificationEvent::StreamOnline {
            streamer_id: "s1".into(),
            streamer_name: "Alice".into(),
            title: "Speedrun".into(),
            category: Some("Games".into()),
            timestamp: t0,
            session_id: Some("sess-1".into()),
            streamer_url: Some("https://live.example.com/alice".into()),
            platform: Some("twitch".into()),
            cover_url: Some("https://cdn.example.com/cover.jpg".into()),
        };
        let mut state = SessionCardState::from_event("sess-1", &online);
        let p0 = state.apply(&online);
        assert!(p0.try_cover_photo);
        assert!(!p0.send_threaded_alert);
        assert_eq!(state.phase, SessionCardPhase::Live);

        let dl_start = NotificationEvent::DownloadStarted {
            streamer_id: "s1".into(),
            streamer_name: "Alice".into(),
            session_id: "sess-1".into(),
            timestamp: Timestamp::from_millisecond(1_735_000_005_000).unwrap(),
        };
        assert!(!state.apply(&dl_start).send_threaded_alert);
        assert_eq!(state.phase, SessionCardPhase::Recording);

        let dl_err = NotificationEvent::DownloadError {
            streamer_id: "s1".into(),
            streamer_name: "Alice".into(),
            error_message: "403 Forbidden\nstack detail".into(),
            recoverable: false,
            timestamp: Timestamp::from_millisecond(1_735_000_010_000).unwrap(),
            session_id: Some("sess-1".into()),
        };
        let p_err = state.apply(&dl_err);
        assert!(p_err.send_threaded_alert);
        assert_eq!(state.latest_issue.as_deref(), Some("403 Forbidden"));

        for chat_event in [
            NotificationEvent::DanmuDisconnected {
                streamer_id: "s1".into(),
                streamer_name: "Alice".into(),
                session_id: "sess-1".into(),
                downtime_secs: 300,
                timestamp: Timestamp::from_millisecond(1_735_000_400_000).unwrap(),
            },
            NotificationEvent::DanmuReconnected {
                streamer_id: "s1".into(),
                streamer_name: "Alice".into(),
                session_id: "sess-1".into(),
                downtime_secs: 420,
                timestamp: Timestamp::from_millisecond(1_735_000_550_000).unwrap(),
            },
        ] {
            assert!(state.apply(&chat_event).send_threaded_alert);
            assert_eq!(state.phase, SessionCardPhase::Recording);
        }

        let dl_done = NotificationEvent::DownloadCompleted {
            streamer_id: "s1".into(),
            streamer_name: "Alice".into(),
            session_id: "sess-1".into(),
            file_size_bytes: 512 * 1024 * 1024,
            duration_secs: 1800.0,
            timestamp: Timestamp::from_millisecond(1_735_001_800_000).unwrap(),
        };
        state.apply(&dl_done);
        assert_eq!(state.phase, SessionCardPhase::Recorded);
        assert!(state.latest_issue.is_none());

        let pipe_start = NotificationEvent::PipelineStarted {
            job_id: "j1".into(),
            job_type: "remux".into(),
            streamer_id: "s1".into(),
            timestamp: Timestamp::from_millisecond(1_735_001_805_000).unwrap(),
            session_id: Some("sess-1".into()),
            streamer_name: Some("Alice".into()),
        };
        state.apply(&pipe_start);
        assert_eq!(state.phase, SessionCardPhase::Processing);

        let pipe_done = NotificationEvent::PipelineCompleted {
            job_id: "j1".into(),
            job_type: "remux".into(),
            output_path: Some("/rec/out.mp4".into()),
            duration_secs: 12.0,
            timestamp: Timestamp::from_millisecond(1_735_001_817_000).unwrap(),
            session_id: Some("sess-1".into()),
            streamer_name: Some("Alice".into()),
        };
        state.apply(&pipe_done);
        assert_eq!(state.phase, SessionCardPhase::Archived);

        let ctx = RenderContext {
            public_url: Some("https://srec.example.com".into()),
        };
        let (text, entities, markup) =
            state.render("en", TelegramMessageStyle::Card, &ctx, true, 4096);
        assert!(text.contains("Alice"));
        assert!(text.contains("✓ remux"));
        assert!(!entities.is_empty());
        // Once archived, "Open stream" button is dropped while "View recording" remains.
        let buttons = markup.unwrap()["inline_keyboard"][0]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(buttons.len(), 1);
        assert_eq!(
            buttons[0]["url"],
            "https://srec.example.com/sessions/sess-1"
        );
    }

    #[test]
    fn card_initialized_mid_session_starts_in_matching_phase() {
        let now = Timestamp::now();
        let pipe = NotificationEvent::PipelineStarted {
            job_id: "j1".into(),
            job_type: "upload".into(),
            streamer_id: "s1".into(),
            timestamp: now,
            session_id: Some("sess-2".into()),
            streamer_name: Some("Bob".into()),
        };
        let mut state = SessionCardState::from_event("sess-2", &pipe);
        state.apply(&pipe);
        assert_eq!(state.phase, SessionCardPhase::Processing);
    }
}
