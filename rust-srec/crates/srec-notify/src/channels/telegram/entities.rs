//! UTF-16 Telegram entity builder and message layout renderers.
//!
//! Telegram Bot API accepts literal text plus an explicit `entities` (or
//! `caption_entities`) array whose offsets and lengths are measured in UTF-16
//! code units. Building messages this way ensures dynamic content (streamer
//! names, live titles, file paths, raw error output) never needs markup
//! escaping and can never trigger `can't parse entities` errors.

use serde_json::{Value, json};
use srec_core::utils::url::is_telegram_button_url;

use super::TelegramMessageStyle;
use crate::events::{ActionKind, RenderedAction, RenderedEvent, render_progress_bar};

/// Text budget in UTF-16 units for `sendMessage` / `editMessageText`.
pub(super) const TELEGRAM_MESSAGE_LIMIT: usize = 4096;
/// Caption budget in UTF-16 units for `sendPhoto` / `editMessageCaption`.
pub(super) const TELEGRAM_CAPTION_LIMIT: usize = 1024;
pub(super) const TRUNCATION_SUFFIX: &str = "\n\n[truncated]";

#[derive(Debug, Clone)]
struct EntitySpan {
    kind: &'static str,
    offset: usize,
    length: usize,
}

/// Incrementally builds literal text alongside UTF-16 entity spans.
#[derive(Default)]
pub(super) struct TelegramMessageBuilder {
    text: String,
    utf16_len: usize,
    entities: Vec<EntitySpan>,
}

impl TelegramMessageBuilder {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn push_str(&mut self, s: &str) {
        self.text.push_str(s);
        self.utf16_len += s.encode_utf16().count();
    }

    pub(super) fn push_entity(&mut self, kind: &'static str, s: &str) {
        let offset = self.utf16_len;
        self.push_str(s);
        let length = self.utf16_len - offset;
        if length > 0 {
            self.entities.push(EntitySpan {
                kind,
                offset,
                length,
            });
        }
    }

    pub(super) fn push_bold(&mut self, s: &str) {
        self.push_entity("bold", s);
    }

    pub(super) fn push_italic(&mut self, s: &str) {
        self.push_entity("italic", s);
    }

    pub(super) fn push_code(&mut self, s: &str) {
        self.push_entity("code", s);
    }

    pub(super) fn push_wrapped(&mut self, kind: &'static str, f: impl FnOnce(&mut Self)) {
        let offset = self.utf16_len;
        let insert_idx = self.entities.len();
        f(self);
        let length = self.utf16_len - offset;
        if length > 0 {
            self.entities.insert(
                insert_idx,
                EntitySpan {
                    kind,
                    offset,
                    length,
                },
            );
        }
    }

    pub(super) fn push_blockquote(&mut self, f: impl FnOnce(&mut Self)) {
        self.push_wrapped("blockquote", f);
    }

    pub(super) fn push_expandable_blockquote(&mut self, f: impl FnOnce(&mut Self)) {
        self.push_wrapped("expandable_blockquote", f);
    }

    /// Render trusted localized prose that uses inline `` `code` `` spans into
    /// literal text plus `code` entities. Never call on untrusted dynamic values.
    pub(super) fn push_backtick_prose(&mut self, prose: &str) {
        let mut rest = prose;
        while let Some(start) = rest.find('`') {
            self.push_str(&rest[..start]);
            let after_start = &rest[start + 1..];
            if let Some(end) = after_start.find('`') {
                let code = &after_start[..end];
                if code.is_empty() {
                    self.push_str("``");
                } else {
                    self.push_code(code);
                }
                rest = &after_start[end + 1..];
            } else {
                self.push_str(&rest[start..]);
                return;
            }
        }
        self.push_str(rest);
    }

    /// Finalize within `limit` UTF-16 units, clipping entity spans cleanly on
    /// Unicode scalar boundaries and excluding the truncation suffix.
    pub(super) fn finish(self, limit: usize, include_entities: bool) -> (String, Vec<Value>) {
        let (text, retained_units) = truncate_message(&self.text, limit);
        if !include_entities {
            return (text, Vec::new());
        }
        let entities = self
            .entities
            .into_iter()
            .filter_map(|span| {
                let end = (span.offset + span.length).min(retained_units);
                if end > span.offset {
                    Some(json!({
                        "type": span.kind,
                        "offset": span.offset,
                        "length": end - span.offset,
                    }))
                } else {
                    None
                }
            })
            .collect();
        (text, entities)
    }
}

/// Render a standalone notification event in the requested Telegram style.
pub(super) fn render_event_message(
    rendered: &RenderedEvent,
    style: TelegramMessageStyle,
    limit: usize,
) -> (String, Vec<Value>) {
    match style {
        TelegramMessageStyle::Card => render_card(rendered, limit, true),
        TelegramMessageStyle::Compact => render_compact(rendered, limit, true),
        TelegramMessageStyle::Plain => render_card(rendered, limit, false),
    }
}

fn render_card(
    rendered: &RenderedEvent,
    limit: usize,
    include_entities: bool,
) -> (String, Vec<Value>) {
    let mut b = TelegramMessageBuilder::new();

    // Header: single semantic icon + bold heading + optional pill-style severity badge.
    b.push_str(rendered.icon);
    b.push_str(" ");
    b.push_bold(&rendered.heading);
    if let Some(badge) = &rendered.severity_badge {
        b.push_str("  ");
        b.push_code(badge);
    }

    // Highlight summary inside a clean quote block.
    if let Some(summary) = &rendered.summary
        && !summary.trim().is_empty()
    {
        b.push_str("\n\n");
        b.push_blockquote(|q| q.push_str(summary.trim()));
    }

    // Visual progress bar with explicit label for capacity/queue alerts.
    if let Some(progress) = &rendered.progress {
        b.push_str("\n\n");
        b.push_bold(&progress.label);
        b.push_str("\n");
        b.push_str(&render_progress_bar(progress.ratio, 10));
        b.push_str(" ");
        b.push_code(&progress.caption);
    }

    let colon = if rendered.locale.starts_with("zh") {
        "："
    } else {
        ": "
    };

    // Structured fields: only pair genuinely compact inline fields so mobile
    // bubbles never wrap awkwardly mid-pair.
    if !rendered.fields.is_empty() {
        b.push_str("\n\n");
        let mut idx = 0;
        let mut first_line = true;
        while idx < rendered.fields.len() {
            if !first_line {
                b.push_str("\n");
            }
            first_line = false;

            let f1 = &rendered.fields[idx];
            if f1.inline
                && idx + 1 < rendered.fields.len()
                && rendered.fields[idx + 1].inline
                && is_compact_field(f1)
                && is_compact_field(&rendered.fields[idx + 1])
            {
                let f2 = &rendered.fields[idx + 1];
                push_field_item(&mut b, f1, colon, true);
                b.push_str(" · ");
                push_field_item(&mut b, f2, colon, false);
                idx += 2;
            } else {
                push_field_item(&mut b, f1, colon, true);
                idx += 1;
            }
        }
    }

    // Long diagnostics / troubleshooting: place the section title cleanly above
    // the expandable quote and avoid nesting a boxed `pre` inside it.
    if let Some(details) = &rendered.details
        && !details.body.trim().is_empty()
    {
        let body = details.body.trim();
        let collapsible = body.contains('\n') || body.chars().count() > 140;
        b.push_str("\n\n📄 ");
        b.push_bold(&details.label);
        b.push_str("\n");
        if collapsible {
            b.push_expandable_blockquote(|q| {
                if details.monospace {
                    q.push_str(body);
                } else {
                    q.push_backtick_prose(body);
                }
            });
        } else if details.monospace {
            b.push_code(body);
        } else {
            b.push_blockquote(|q| q.push_backtick_prose(body));
        }
    }

    // Clean localized footer with local time + searchable hashtag.
    b.push_str("\n\n");
    b.push_code(&rendered.formatted_time);
    b.push_str(" · ");
    b.push_italic(&rendered.event_label);
    b.push_str(" · #");
    b.push_str(rendered.hashtag);

    b.finish(limit, include_entities)
}

fn is_compact_field(field: &crate::events::RenderedField) -> bool {
    field.label.chars().count() + field.value.chars().count() <= 16
}

fn push_field_item(
    b: &mut TelegramMessageBuilder,
    field: &crate::events::RenderedField,
    colon: &str,
    bullet: bool,
) {
    if bullet {
        b.push_str("• ");
    }
    b.push_bold(&field.label);
    b.push_str(colon);
    if field.code {
        b.push_code(&field.value);
    } else {
        b.push_str(&field.value);
    }
}

fn render_compact(
    rendered: &RenderedEvent,
    limit: usize,
    include_entities: bool,
) -> (String, Vec<Value>) {
    let mut b = TelegramMessageBuilder::new();
    b.push_str(rendered.icon);
    b.push_str(" ");
    b.push_bold(&rendered.heading);
    if let Some(badge) = &rendered.severity_badge {
        b.push_str(" [");
        b.push_bold(badge);
        b.push_str("]");
    }

    if let Some(progress) = &rendered.progress {
        b.push_str("\n");
        b.push_str(&render_progress_bar(progress.ratio, 10));
        b.push_str(" ");
        b.push_code(&progress.caption);
    } else if let Some(summary) = &rendered.summary
        && !summary.trim().is_empty()
    {
        b.push_str("\n");
        b.push_str(summary.trim());
    } else if !rendered.fields.is_empty() {
        b.push_str("\n");
        for (i, f) in rendered.fields.iter().take(3).enumerate() {
            if i > 0 {
                b.push_str(" · ");
            }
            b.push_str(&f.label);
            b.push_str(": ");
            if f.code {
                b.push_code(&f.value);
            } else {
                b.push_str(&f.value);
            }
        }
    } else if let Some(details) = &rendered.details {
        let first_line = details.body.lines().next().unwrap_or("").trim();
        if !first_line.is_empty() {
            b.push_str("\n");
            b.push_str(first_line);
        }
    }

    b.push_str("\n");
    b.push_code(&rendered.formatted_time);
    b.push_str(" · #");
    b.push_str(rendered.hashtag);

    b.finish(limit, include_entities)
}

/// Build a Telegram `inline_keyboard` markup object from eligible URL actions.
///
/// Actions whose URLs Telegram rejects (such as `localhost` or `127.0.0.1`) are
/// skipped rather than causing the entire notification send to fail with 400.
pub(super) fn build_inline_keyboard(actions: &[RenderedAction]) -> Option<Value> {
    let row: Vec<Value> = actions
        .iter()
        .filter(|action| is_telegram_button_url(&action.url))
        .map(|action| {
            let icon = match action.kind {
                ActionKind::StreamRoom => "🔴",
                ActionKind::Session => "📺",
                ActionKind::Job => "⚙️",
                ActionKind::Streamer => "👤",
                ActionKind::Health => "🩺",
                ActionKind::Settings => "🔐",
                ActionKind::Presets => "🧩",
                ActionKind::Console => "🔗",
            };
            json!({
                "text": format!("{icon} {}", action.label),
                "url": action.url,
            })
        })
        .collect();
    if row.is_empty() {
        None
    } else {
        Some(json!({ "inline_keyboard": [row] }))
    }
}

pub(super) fn prefix_utf16(text: &str, budget: usize) -> (&str, usize) {
    let mut used = 0;
    let mut end = 0;
    for (offset, ch) in text.char_indices() {
        if used + ch.len_utf16() > budget {
            break;
        }
        used += ch.len_utf16();
        end = offset + ch.len_utf8();
    }
    (&text[..end], used)
}

/// Return bounded plain text and the retained original-text length. Entities never include
/// the truncation suffix, and every offset/length stays on a complete Unicode scalar.
pub(super) fn truncate_message(text: &str, limit: usize) -> (String, usize) {
    let (prefix, units) = prefix_utf16(text, limit);
    if prefix.len() == text.len() {
        return (text.to_string(), units);
    }
    let (suffix, suffix_units) = prefix_utf16(TRUNCATION_SUFFIX, limit);
    let (prefix, retained_units) = prefix_utf16(text, limit - suffix_units);
    (format!("{prefix}{suffix}"), retained_units)
}
